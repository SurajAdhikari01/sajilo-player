//! A configurable adapter for JSON search APIs.
//!
//! Instead of code per source, the viewer describes the API in Settings: where to
//! send a search ([`JsonApi::path`], [`JsonApi::method`], parameters and headers
//! with placeholders), where the list of results is in the answer
//! ([`JsonApi::results_path`]) and which field of each result holds what
//! ([`Fields`]). Nothing the viewer types is executed: placeholders are plain text
//! substitutions and paths are dotted field names.
//!
//! Placeholders, usable in the path, parameter values and header values:
//! `{query}`, `{category}` (the source's own values for the searched categories,
//! comma-separated), `{offset}`, `{limit}`, `{page}` (1-based) and `{apikey}`.
//!
//! Requests go through [`super::guard`]: public addresses only unless allowed, the
//! connection pinned to the checked address, no redirects, and a size limit on
//! the answer.

use std::fmt::{self, Write as _};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Indexer, Page, Query, SearchResult, Source, SourceError, SourceFuture, aggregate, guard,
};

/// HTTP method of the search request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    /// Parameters go in the query string.
    #[default]
    Get,
    /// Parameters go in a JSON object body.
    Post,
}

/// A name and a value, with placeholders allowed in the value.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pair {
    /// Parameter or header name.
    pub name: String,
    /// Its value.
    pub value: String,
}

impl Pair {
    /// A pair.
    #[must_use]
    pub fn new(name: &str, value: &str) -> Self {
        Self {
            name: name.to_owned(),
            value: value.to_owned(),
        }
    }
}

impl fmt::Debug for Pair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}=<{} chars>", self.name, self.value.len())
    }
}

/// How a Torznab category is written for this source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CategoryMap {
    /// Torznab category id, e.g. 5000 for TV.
    pub torznab: u32,
    /// The source's own value for it.
    pub value: String,
}

/// Where each piece of a result is, as a dotted path inside one result
/// (`name`, `files.0.size`). Empty means the API doesn't give it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fields {
    /// Release name (required).
    pub title: String,
    /// BitTorrent info hash, 40 hex or 32 base32 characters.
    pub infohash: String,
    /// A magnet link.
    pub magnet: String,
    /// A `.torrent` download URL.
    pub download: String,
    /// The release's web page.
    pub details: String,
    /// Seeders.
    pub seeders: String,
    /// Leechers.
    pub leechers: String,
    /// Size in bytes.
    pub size: String,
    /// The source's category value, mapped back with [`JsonApi::categories`].
    pub category: String,
    /// Publication date, shown as given.
    pub published: String,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            title: "title".to_owned(),
            infohash: "info_hash".to_owned(),
            magnet: "magnet".to_owned(),
            download: "download_url".to_owned(),
            details: String::new(),
            seeders: "seeders".to_owned(),
            leechers: "leechers".to_owned(),
            size: "size".to_owned(),
            category: String::new(),
            published: String::new(),
        }
    }
}

/// The viewer's description of a JSON search API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JsonApi {
    /// Search endpoint under the indexer's base URL, e.g. `/search`.
    pub path: String,
    /// GET or POST.
    pub method: Method,
    /// Query parameters (GET) or body fields (POST).
    pub params: Vec<Pair>,
    /// Request headers, e.g. `Authorization: Bearer {apikey}`.
    pub headers: Vec<Pair>,
    /// Torznab categories and the source's values for them.
    pub categories: Vec<CategoryMap>,
    /// Dotted path to the list of results; empty when the answer is the list.
    pub results_path: String,
    /// Dotted path to the total number of results, if the API gives it.
    pub total_path: String,
    /// Where each field is inside a result.
    pub fields: Fields,
}

impl Default for JsonApi {
    fn default() -> Self {
        Self {
            path: "/search".to_owned(),
            method: Method::Get,
            params: vec![Pair::new("q", "{query}")],
            headers: Vec::new(),
            categories: Vec::new(),
            results_path: String::new(),
            total_path: String::new(),
            fields: Fields::default(),
        }
    }
}

const PLACEHOLDERS: [&str; 6] = ["query", "category", "offset", "limit", "page", "apikey"];

impl JsonApi {
    /// Problems that would stop it from working, in words for the viewer.
    #[must_use]
    pub fn problems(&self, api_key: &str) -> Vec<String> {
        let mut problems = Vec::new();
        if self.fields.title.trim().is_empty() {
            problems.push("Map the title field.".to_owned());
        }
        if [
            &self.fields.infohash,
            &self.fields.magnet,
            &self.fields.download,
        ]
        .iter()
        .all(|f| f.trim().is_empty())
        {
            problems.push("Map an info hash, magnet or download URL field.".to_owned());
        }
        for header in &self.headers {
            if reqwest::header::HeaderName::from_bytes(header.name.trim().as_bytes()).is_err() {
                problems.push(format!("“{}” isn't a valid header name.", header.name));
            }
        }
        for text in self.templates() {
            for name in placeholders_in(text) {
                if !PLACEHOLDERS.contains(&name.as_str()) {
                    problems.push(format!(
                        "Unknown placeholder {{{name}}}; use {}.",
                        PLACEHOLDERS.map(|p| format!("{{{p}}}")).join(", ")
                    ));
                }
            }
        }
        if !api_key.trim().is_empty() && !self.templates().any(|t| t.contains("{apikey}")) {
            problems.push(
                "The API key isn't sent anywhere: put {apikey} in a parameter or header."
                    .to_owned(),
            );
        }
        if !self.templates().any(|t| t.contains("{query}")) {
            problems.push(
                "Put {query} in a parameter or the path, or every search is the same.".to_owned(),
            );
        }
        problems
    }

    /// Path, parameter values and header values: everything with placeholders.
    fn templates(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.path.as_str())
            .chain(self.params.iter().map(|p| p.value.as_str()))
            .chain(self.headers.iter().map(|h| h.value.as_str()))
    }

    /// Whether the API is told which page to send.
    fn pages_itself(&self) -> bool {
        self.templates()
            .any(|t| t.contains("{offset}") || t.contains("{page}"))
    }

    /// The source's values for the searched categories.
    fn category_values(&self, wanted: &[u32]) -> Vec<String> {
        let mut values = Vec::new();
        for map in &self.categories {
            // A mapping for TV also covers a search for TV/HD, and the other way round.
            let covers = wanted.iter().any(|w| {
                *w == map.torznab
                    || super::parent(*w) == map.torznab
                    || super::parent(map.torznab) == *w
            });
            if covers && !values.contains(&map.value) {
                values.push(map.value.clone());
            }
        }
        values
    }

    /// Torznab categories for a source's category value.
    fn torznab_categories(&self, value: &str) -> Vec<u32> {
        self.categories
            .iter()
            .filter(|m| m.value.trim() == value.trim())
            .map(|m| m.torznab)
            .collect()
    }
}

/// Names inside `{…}` in `text`.
fn placeholders_in(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else { break };
        names.push(after[..end].to_owned());
        rest = &after[end + 1..];
    }
    names
}

/// The values placeholders stand for in one request.
struct Values {
    query: String,
    category: String,
    offset: String,
    limit: String,
    page: String,
    apikey: String,
}

impl Values {
    fn new(query: &Query, api: &JsonApi, api_key: &str) -> Self {
        let limit = query.limit.max(1);
        Self {
            query: query.text.clone(),
            category: api.category_values(&query.categories).join(","),
            offset: query.offset.to_string(),
            limit: limit.to_string(),
            page: (query.offset / limit + 1).to_string(),
            apikey: api_key.trim().to_owned(),
        }
    }

    /// `text` with placeholders replaced; `encode` percent-encodes the values.
    fn fill(&self, text: &str, encode: bool) -> String {
        let mut out = text.to_owned();
        for (name, value) in [
            ("query", &self.query),
            ("category", &self.category),
            ("offset", &self.offset),
            ("limit", &self.limit),
            ("page", &self.page),
            ("apikey", &self.apikey),
        ] {
            let value = if encode {
                percent_encode(value)
            } else {
                value.clone()
            };
            out = out.replace(&format!("{{{name}}}"), &value);
        }
        out
    }
}

/// Percent-encodes everything but unreserved characters (RFC 3986).
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A user-described JSON API.
pub struct JsonSource {
    name: String,
    base: String,
    api_key: String,
    allow_local: bool,
    api: JsonApi,
}

impl JsonSource {
    /// The adapter for `indexer`.
    #[must_use]
    pub fn new(indexer: &Indexer) -> Self {
        Self {
            name: indexer.label(),
            base: indexer.url.trim().to_owned(),
            api_key: indexer.api_key.clone(),
            allow_local: indexer.allow_local,
            api: indexer.json.clone(),
        }
    }

    /// The URL of one search.
    fn url(&self, values: &Values) -> Result<reqwest::Url, SourceError> {
        let path = values.fill(self.api.path.trim(), true);
        let joined = if path.is_empty() {
            self.base.clone()
        } else {
            format!(
                "{}/{}",
                self.base.trim_end_matches('/'),
                path.trim_start_matches('/')
            )
        };
        reqwest::Url::parse(&joined)
            .map_err(|e| SourceError::Blocked(format!("the URL isn't valid ({e})")))
    }

    async fn request(&self, query: &Query) -> Result<Page, SourceError> {
        let problems = self.api.problems(&self.api_key);
        if let Some(first) = problems.first() {
            return Err(SourceError::Malformed(format!(
                "the API settings need fixing: {first}"
            )));
        }
        let values = Values::new(query, &self.api, &self.api_key);
        let url = self.url(&values)?;
        let client = guard::client_for(&url, self.allow_local).await?;
        let params: Vec<(String, String)> = self
            .api
            .params
            .iter()
            .filter(|p| !p.name.trim().is_empty())
            .map(|p| (p.name.trim().to_owned(), values.fill(&p.value, false)))
            .collect();
        let mut request = match self.api.method {
            Method::Get => client.get(url).query(&params),
            Method::Post => {
                let body: serde_json::Map<String, Value> = params
                    .into_iter()
                    .map(|(k, v)| (k, Value::String(v)))
                    .collect();
                client.post(url).json(&body)
            }
        };
        let mut headers = reqwest::header::HeaderMap::new();
        for header in &self.api.headers {
            let name = reqwest::header::HeaderName::from_bytes(header.name.trim().as_bytes())
                .map_err(|_| SourceError::Malformed(format!("bad header name {}", header.name)))?;
            let mut value =
                reqwest::header::HeaderValue::from_str(&values.fill(&header.value, false))
                    .map_err(|_| SourceError::Malformed(format!("bad value for header {name}")))?;
            // Keeps it out of debug output.
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        request = request
            .headers(headers)
            .header(reqwest::header::ACCEPT, "application/json");
        let body = super::fetch(request).await?;
        let mut page = parse_response(&body, &self.api, &self.name, self.allow_local)?;
        if !self.api.pages_itself() {
            // The API always sends everything: page through it here.
            let total = u32::try_from(page.results.len()).unwrap_or(u32::MAX);
            page.results = page
                .results
                .into_iter()
                .skip(query.offset as usize)
                .take(query.limit as usize)
                .collect();
            page.total = Some(total);
        }
        Ok(page)
    }
}

impl Source for JsonSource {
    fn name(&self) -> &str {
        &self.name
    }

    fn cache_key(&self) -> &str {
        &self.base
    }

    fn search<'a>(&'a self, query: &'a Query) -> SourceFuture<'a, Page> {
        Box::pin(self.request(query))
    }

    fn test(&self) -> SourceFuture<'_, String> {
        Box::pin(async move {
            let probe = Query {
                limit: 5,
                ..Query::new("test", Vec::new())
            };
            let page = self.request(&probe).await?;
            Ok(match page.results.len() {
                0 => "JSON API · answered; no results for “test”".to_owned(),
                n => format!("JSON API · {n} results for “test”"),
            })
        })
    }
}

/// Reads an answer with the viewer's mappings. Items without a title or anything
/// to download are skipped; if every item is skipped, the mappings are probably
/// wrong and that is reported.
///
/// # Errors
/// Fails when the answer isn't JSON, the results path doesn't lead to a list, or
/// no item matches the mappings.
pub fn parse_response(
    body: &str,
    api: &JsonApi,
    indexer: &str,
    allow_local: bool,
) -> Result<Page, SourceError> {
    let root: Value = serde_json::from_str(body)
        .map_err(|e| SourceError::Malformed(format!("not JSON ({e})")))?;
    let list = lookup(&root, &api.results_path).ok_or_else(|| {
        SourceError::Malformed(format!(
            "no “{}” in the answer; check the results path",
            api.results_path
        ))
    })?;
    let items = list.as_array().ok_or_else(|| {
        SourceError::Malformed(format!(
            "“{}” isn't a list; check the results path",
            if api.results_path.is_empty() {
                "the answer"
            } else {
                &api.results_path
            }
        ))
    })?;
    let results: Vec<SearchResult> = items
        .iter()
        .filter_map(|item| read_item(item, api, indexer, allow_local))
        .collect();
    if results.is_empty() && !items.is_empty() && !items.iter().all(is_placeholder_item) {
        return Err(SourceError::Malformed(format!(
            "none of the {} results had a title and a valid hash, magnet or link; check the field mappings",
            items.len()
        )));
    }
    let total = lookup(&root, &api.total_path)
        .filter(|_| !api.total_path.trim().is_empty())
        .and_then(number)
        .and_then(|n| u32::try_from(n).ok());
    Ok(Page { results, total })
}

/// An item some APIs send for "nothing found": all-zero ids or hashes.
fn is_placeholder_item(item: &Value) -> bool {
    item.as_object().is_some_and(|fields| {
        fields
            .values()
            .any(|v| text(v).is_some_and(|t| t.len() >= 32 && t.chars().all(|c| c == '0')))
    })
}

fn read_item(
    item: &Value,
    api: &JsonApi,
    indexer: &str,
    allow_local: bool,
) -> Option<SearchResult> {
    let field = |path: &str| -> Option<&Value> {
        (!path.trim().is_empty())
            .then(|| lookup(item, path))
            .flatten()
    };
    let title = field(&api.fields.title).and_then(text)?.trim().to_owned();
    if title.is_empty() {
        return None;
    }
    let infohash = field(&api.fields.infohash)
        .and_then(text)
        .and_then(|h| aggregate::normalize_infohash(&h));
    let magnet = field(&api.fields.magnet)
        .and_then(text)
        .filter(|m| m.starts_with("magnet:?"));
    let download = field(&api.fields.download)
        .and_then(text)
        .filter(|d| allow_local || guard::plausible_public_link(d))
        .filter(|d| d.starts_with("http://") || d.starts_with("https://"));
    let link = magnet
        .or(download)
        .or_else(|| infohash.as_ref().map(|h| magnet_for(h, &title)))?;
    let category = field(&api.fields.category).and_then(text);
    Some(SearchResult {
        indexer: indexer.to_owned(),
        size: field(&api.fields.size).and_then(number),
        seeders: field(&api.fields.seeders)
            .and_then(number)
            .and_then(|n| u32::try_from(n).ok()),
        leechers: field(&api.fields.leechers)
            .and_then(number)
            .and_then(|n| u32::try_from(n).ok()),
        published: field(&api.fields.published)
            .and_then(text)
            .unwrap_or_default(),
        details: field(&api.fields.details)
            .and_then(text)
            .filter(|d| d.starts_with("http://") || d.starts_with("https://")),
        categories: category
            .map(|c| api.torznab_categories(&c))
            .unwrap_or_default(),
        infohash,
        usenet: false,
        link,
        title,
        origins: Vec::new(),
    })
}

/// A magnet link for a verified info hash, named after the release.
#[must_use]
pub fn magnet_for(infohash: &str, title: &str) -> String {
    format!(
        "magnet:?xt=urn:btih:{infohash}&dn={}",
        percent_encode(title)
    )
}

/// The value at a dotted path (`data.items`, `files.0.size`); the empty path is
/// `value` itself.
#[must_use]
pub fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let path = path.trim().trim_start_matches('$').trim_start_matches('.');
    if path.is_empty() {
        return Some(value);
    }
    path.split('.')
        .try_fold(value, |current, key| match current {
            Value::Array(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
            Value::Object(fields) => fields.get(key),
            _ => None,
        })
}

/// A string, or a number written as text.
fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A whole number, given as a number or as text.
fn number(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
#[expect(
    clippy::literal_string_with_formatting_args,
    reason = "the adapter's placeholders look like format arguments"
)]
mod tests {
    use super::*;

    fn api() -> JsonApi {
        JsonApi {
            results_path: "data.torrents".to_owned(),
            total_path: "data.total".to_owned(),
            categories: vec![
                CategoryMap {
                    torznab: 5000,
                    value: "tv".to_owned(),
                },
                CategoryMap {
                    torznab: 4000,
                    value: "software".to_owned(),
                },
            ],
            fields: Fields {
                title: "name".to_owned(),
                infohash: "hash".to_owned(),
                magnet: String::new(),
                download: "links.torrent".to_owned(),
                details: "url".to_owned(),
                seeders: "stats.seeders".to_owned(),
                leechers: "stats.leechers".to_owned(),
                size: "bytes".to_owned(),
                category: "kind".to_owned(),
                published: "added".to_owned(),
            },
            ..JsonApi::default()
        }
    }

    const ANSWER: &str = r#"{"data": {"total": 87, "torrents": [
        {"name": "debian-13.1.0-amd64-netinst.iso", "hash": "ABCDEF0123456789ABCDEF0123456789ABCDEF01",
         "stats": {"seeders": "120", "leechers": 4}, "bytes": 700000000, "kind": "software",
         "url": "https://example.org/t/1", "added": "2026-11-30"},
        {"name": "Another release", "links": {"torrent": "https://example.org/2.torrent"}, "bytes": "5"},
        {"name": "Local link", "links": {"torrent": "http://192.168.1.5/x.torrent"}},
        {"name": "", "hash": "abcdef0123456789abcdef0123456789abcdef02"},
        {"name": "Bad hash", "hash": "xyz"}
    ]}}"#;

    #[test]
    fn maps_fields_from_nested_json() -> anyhow::Result<()> {
        let page = parse_response(ANSWER, &api(), "Mine", false)?;
        assert_eq!(page.total, Some(87));
        assert_eq!(page.results.len(), 2, "{:#?}", page.results);
        let debian = &page.results[0];
        assert_eq!(debian.title, "debian-13.1.0-amd64-netinst.iso");
        assert_eq!(
            debian.infohash.as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef01")
        );
        assert_eq!(
            debian.link,
            "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01&dn=debian-13.1.0-amd64-netinst.iso"
        );
        assert_eq!((debian.seeders, debian.leechers), (Some(120), Some(4)));
        assert_eq!(debian.size, Some(700_000_000));
        assert_eq!(debian.categories, vec![4000]);
        assert_eq!(debian.details.as_deref(), Some("https://example.org/t/1"));
        assert_eq!(debian.published, "2026-11-30");
        assert_eq!(debian.indexer, "Mine");

        let other = &page.results[1];
        assert_eq!(other.link, "https://example.org/2.torrent");
        assert_eq!(
            (other.seeders, other.size),
            (None, Some(5)),
            "nothing invented"
        );

        let with_local = parse_response(ANSWER, &api(), "Mine", true)?;
        assert_eq!(with_local.results.len(), 3, "local links only when allowed");
        Ok(())
    }

    #[test]
    fn reports_wrong_mappings_and_bad_answers() {
        let api = api();
        assert!(matches!(
            parse_response("<html>", &api, "x", false),
            Err(SourceError::Malformed(m)) if m.contains("not JSON")
        ));
        assert!(matches!(
            parse_response(r#"{"items": []}"#, &api, "x", false),
            Err(SourceError::Malformed(m)) if m.contains("data.torrents")
        ));
        assert!(matches!(
            parse_response(r#"{"data": {"torrents": {"a": 1}}}"#, &api, "x", false),
            Err(SourceError::Malformed(m)) if m.contains("isn't a list")
        ));
        assert!(matches!(
            parse_response(r#"{"data": {"torrents": [{"title": "x", "magnet": "magnet:?xt=urn:btih:1"}]}}"#, &api, "x", false),
            Err(SourceError::Malformed(m)) if m.contains("field mappings")
        ));
        let empty = parse_response(r#"{"data": {"torrents": []}}"#, &api, "x", false);
        assert_eq!(empty.map(|p| p.results.len()), Ok(0));
        // A "nothing found" stand-in item is an empty answer, not a mapping problem.
        let none = r#"{"data": {"torrents": [{"name": "No results", "hash": "0000000000000000000000000000000000000000"}]}}"#;
        assert_eq!(
            parse_response(none, &api, "x", false).map(|p| p.results.len()),
            Ok(0)
        );
    }

    #[test]
    fn reads_a_top_level_list_and_paths() {
        let root: Value =
            serde_json::from_str(r#"[{"a": {"b": [10, 20]}}]"#).unwrap_or(Value::Null);
        assert_eq!(lookup(&root, "0.a.b.1").and_then(number), Some(20));
        assert_eq!(lookup(&root, "$.0.a.b.0").and_then(number), Some(10));
        assert!(lookup(&root, "0.missing").is_none());
        assert_eq!(lookup(&root, ""), Some(&root));
    }

    #[test]
    fn fills_placeholders() {
        let mut api = api();
        api.path = "/search/{query}".to_owned();
        let query = Query {
            text: "two words & more".to_owned(),
            categories: vec![5040],
            offset: 100,
            limit: 50,
        };
        let values = Values::new(&query, &api, " key ");
        assert_eq!(
            values.fill(&api.path, true),
            "/search/two%20words%20%26%20more"
        );
        assert_eq!(
            values.fill("{query}|{category}|{offset}|{limit}|{page}|{apikey}", false),
            "two words & more|tv|100|50|3|key"
        );
    }

    #[test]
    fn explains_settings_problems() {
        let mut api = JsonApi::default();
        assert!(api.problems("").is_empty(), "{:?}", api.problems(""));
        assert!(
            api.problems("secret")
                .iter()
                .any(|p| p.contains("{apikey}"))
        );
        api.headers
            .push(Pair::new("Authorization", "Bearer {apikey}"));
        assert_eq!(api.problems("secret"), Vec::<String>::new());
        api.headers.push(Pair::new("bad header", "x"));
        api.params.push(Pair::new("p", "{pgae}"));
        api.fields.title = String::new();
        let problems = api.problems("secret");
        assert_eq!(problems.len(), 3, "{problems:?}");
    }

    mod over_http {
        use std::collections::HashMap;
        use std::net::SocketAddr;
        use std::sync::Arc;
        use std::time::Duration;

        use axum::Router;
        use axum::extract::Query as Params;
        use axum::http::{HeaderMap, StatusCode};
        use axum::routing::{get, post};

        use super::*;
        use crate::indexer::{self, Kind, Source};

        /// Twelve numbered releases, paged by `offset`/`limit` when asked.
        fn releases(offset: usize, limit: usize) -> Value {
            let items: Vec<Value> = (offset..12)
                .take(limit)
                .map(|i| {
                    serde_json::json!({
                        "title": format!("release {i}"),
                        "info_hash": format!("{:040x}", i + 1),
                        "seeders": i,
                    })
                })
                .collect();
            serde_json::json!({ "results": items, "total": 12 })
        }

        async fn stub() -> anyhow::Result<SocketAddr> {
            let app = Router::new()
                .route(
                    "/paged",
                    get(|Params(p): Params<HashMap<String, String>>, headers: HeaderMap| async move {
                        if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer secret") {
                            return (StatusCode::UNAUTHORIZED, Value::Null.to_string());
                        }
                        let num = |k: &str| p.get(k).and_then(|v| v.parse().ok()).unwrap_or(0);
                        (StatusCode::OK, releases(num("offset"), num("limit")).to_string())
                    }),
                )
                .route("/all", get(|| async { releases(0, 100).to_string() }))
                .route(
                    "/post",
                    post(|body: String| async move {
                        let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                        let q = body.get("query").and_then(Value::as_str).unwrap_or_default().to_owned();
                        serde_json::json!({ "results": [{ "title": q, "info_hash": format!("{:040x}", 7) }] }).to_string()
                    }),
                )
                .route(
                    "/slow",
                    get(|| async {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        Value::Null.to_string()
                    }),
                )
                .route(
                    "/huge",
                    get(|| async { "[".to_owned() + &"0,".repeat(indexer::MAX_RESPONSE_BYTES) + "0]" }),
                );
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
            let addr = listener.local_addr()?;
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            Ok(addr)
        }

        fn indexer(addr: SocketAddr, path: &str) -> Indexer {
            let mut indexer = Indexer {
                name: path.to_owned(),
                url: format!("http://{addr}"),
                allow_local: true,
                ..Indexer::new(Kind::Json)
            };
            indexer.json.path = format!("/{path}");
            indexer.json.results_path = "results".to_owned();
            indexer.json.total_path = "total".to_owned();
            indexer.json.fields.title = "title".to_owned();
            indexer
        }

        #[tokio::test]
        async fn sends_the_key_and_pages() -> anyhow::Result<()> {
            let addr = stub().await?;
            let mut paged = indexer(addr, "paged");
            paged.api_key = "secret".to_owned();
            paged.json.params = vec![
                Pair::new("q", "{query}"),
                Pair::new("offset", "{offset}"),
                Pair::new("limit", "{limit}"),
            ];
            paged.json.headers = vec![Pair::new("Authorization", "Bearer {apikey}")];
            let source = JsonSource::new(&paged);
            let query = Query {
                offset: 10,
                limit: 5,
                ..Query::new("release", Vec::new())
            };
            let page = source.search(&query).await?;
            assert_eq!(page.total, Some(12));
            let titles: Vec<_> = page.results.iter().map(|r| r.title.as_str()).collect();
            assert_eq!(titles, ["release 10", "release 11"]);

            paged.api_key = "wrong".to_owned();
            let refused = JsonSource::new(&paged).search(&query).await;
            assert!(matches!(refused, Err(SourceError::Rejected(_))));
            Ok(())
        }

        #[tokio::test]
        async fn pages_answers_that_send_everything() -> anyhow::Result<()> {
            let addr = stub().await?;
            let source = JsonSource::new(&indexer(addr, "all"));
            let query = Query {
                offset: 4,
                limit: 3,
                ..Query::new("release", Vec::new())
            };
            let page = source.search(&query).await?;
            let titles: Vec<_> = page.results.iter().map(|r| r.title.as_str()).collect();
            assert_eq!(titles, ["release 4", "release 5", "release 6"]);
            assert_eq!(page.total, Some(12));
            Ok(())
        }

        #[tokio::test]
        async fn posts_json_bodies() -> anyhow::Result<()> {
            let addr = stub().await?;
            let mut posting = indexer(addr, "post");
            posting.json.method = Method::Post;
            posting.json.params = vec![Pair::new("query", "{query}")];
            let page = JsonSource::new(&posting)
                .search(&Query::new("hello there", Vec::new()))
                .await?;
            assert_eq!(page.results[0].title, "hello there");
            Ok(())
        }

        #[tokio::test]
        async fn guards_time_size_and_address() -> anyhow::Result<()> {
            let addr = stub().await?;
            let query = Query::new("x", Vec::new());

            let slow: Vec<Arc<dyn Source>> =
                vec![Arc::new(JsonSource::new(&indexer(addr, "slow")))];
            let answers = indexer::search(slow, &query, Duration::from_millis(200)).await;
            assert_eq!(answers[0].results, Err(SourceError::TimedOut));

            let mut huge = indexer(addr, "huge");
            huge.json.results_path = String::new();
            let too_big = JsonSource::new(&huge).search(&query).await;
            assert!(matches!(too_big, Err(SourceError::Malformed(m)) if m.contains("too large")));

            let mut local = indexer(addr, "all");
            local.allow_local = false;
            let blocked = JsonSource::new(&local).search(&query).await;
            assert!(matches!(blocked, Err(SourceError::Blocked(_))));
            Ok(())
        }

        #[tokio::test]
        async fn merges_with_other_sources() -> anyhow::Result<()> {
            let addr = stub().await?;
            let json = JsonSource::new(&indexer(addr, "all"))
                .search(&Query::new("release", Vec::new()))
                .await?;
            let torznab = Page {
                results: vec![SearchResult {
                    title: "release 3 (mirror)".to_owned(),
                    indexer: "Other".to_owned(),
                    link: format!("magnet:?xt=urn:btih:{:040x}", 4),
                    seeders: Some(99),
                    ..SearchResult::default()
                }],
                total: None,
            };
            let combined = aggregate::combine(
                vec![
                    indexer::IndexerAnswer {
                        indexer: "all".to_owned(),
                        results: Ok(json),
                    },
                    indexer::IndexerAnswer {
                        indexer: "Other".to_owned(),
                        results: Ok(torznab),
                    },
                ],
                "release",
                0,
                50,
            );
            assert_eq!(combined.results.len(), 12);
            let three = combined.results.iter().find(|r| r.origins.len() == 2);
            assert_eq!(three.map(|r| r.seeders), Some(Some(99)));
            Ok(())
        }
    }

    #[test]
    fn keeps_secrets_out_of_debug_output() {
        let pair = Pair::new("Authorization", "Bearer secret-token");
        assert!(!format!("{pair:?}").contains("secret"));
    }
}
