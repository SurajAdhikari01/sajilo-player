//! Indexer templates: Sajilo's own versioned JSON format for sharing how to talk
//! to an indexer, without anyone's keys.
//!
//! A template file holds one or more indexers. Exporting replaces the API key
//! wherever it appears with the `{apikey}` placeholder, empties credential
//! headers that don't use the placeholder, and drops key-like parameters from
//! the URL. Importing never turns on [`Indexer::allow_local`]: reaching this
//! computer or the local network stays the viewer's own choice.

use serde::{Deserialize, Serialize};

use super::{Indexer, Kind, json::JsonApi};

/// The template format this version writes, and the newest it reads.
pub const FORMAT: u32 = 1;

/// Header names that carry credentials.
const SECRET_HEADERS: [&str; 6] = [
    "authorization",
    "cookie",
    "x-api-key",
    "api-key",
    "apikey",
    "x-auth-token",
];

/// URL parameters that carry credentials.
const SECRET_PARAMS: [&str; 7] = [
    "apikey", "api_key", "key", "token", "passkey", "auth", "secret",
];

/// A template file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateFile {
    /// Format version; see [`FORMAT`].
    pub sajilo_indexer_template: u32,
    /// The indexers it describes.
    pub indexers: Vec<Template>,
}

/// One indexer, without its key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Template {
    /// Name shown next to its results.
    pub name: String,
    /// What kind of source it is.
    pub kind: Kind,
    /// Base URL, or the feed's URL.
    pub url: String,
    /// Path of the Torznab API under `url`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_path: String,
    /// Whether it needs an API key to work.
    pub needs_api_key: bool,
    /// Torznab categories the feed holds (RSS only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<u32>,
    /// How to talk to a JSON API (JSON only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub json: Option<JsonApi>,
}

impl Template {
    /// The template of `indexer`, its key and credentials taken out.
    #[must_use]
    pub fn of(indexer: &Indexer) -> Self {
        let key = indexer.api_key.trim();
        let scrub = |text: &str| {
            // A key this short would match ordinary text too.
            if key.len() < 4 {
                text.to_owned()
            } else {
                text.replace(key, "{apikey}")
            }
        };
        let json = (indexer.kind == Kind::Json).then(|| {
            let mut api = indexer.json.clone();
            api.path = scrub(&api.path);
            for param in &mut api.params {
                param.value = scrub(&param.value);
                if is_secret(&param.name, &SECRET_PARAMS) && !param.value.contains("{apikey}") {
                    param.value.clear();
                }
            }
            for header in &mut api.headers {
                header.value = scrub(&header.value);
                if is_secret(&header.name, &SECRET_HEADERS) && !header.value.contains("{apikey}") {
                    header.value.clear();
                }
            }
            api
        });
        let uses_placeholder = json.as_ref().is_some_and(|api| {
            api.path.contains("{apikey}")
                || api
                    .params
                    .iter()
                    .chain(&api.headers)
                    .any(|p| p.value.contains("{apikey}"))
        });
        Self {
            name: indexer.name.trim().to_owned(),
            kind: indexer.kind,
            url: strip_secret_params(&scrub(indexer.url.trim())),
            api_path: indexer.api_path.trim().to_owned(),
            needs_api_key: !key.is_empty() || uses_placeholder,
            categories: indexer.categories.clone(),
            json,
        }
    }

    /// A new, enabled indexer from the template; its key is left for the viewer.
    #[must_use]
    pub fn to_indexer(&self) -> Indexer {
        Indexer {
            name: self.name.clone(),
            kind: self.kind,
            url: self.url.clone(),
            api_path: self.api_path.clone(),
            api_key: String::new(),
            enabled: true,
            categories: self.categories.clone(),
            allow_local: false,
            json: self.json.clone().unwrap_or_default(),
        }
    }
}

/// The template file for `indexers`, as pretty JSON.
///
/// # Errors
/// Fails only if serialising fails, which it doesn't for these types.
pub fn export(indexers: &[Indexer]) -> anyhow::Result<String> {
    let file = TemplateFile {
        sajilo_indexer_template: FORMAT,
        indexers: indexers.iter().map(Template::of).collect(),
    };
    Ok(serde_json::to_string_pretty(&file)?)
}

/// The indexers in a template file: new and enabled, without keys.
///
/// # Errors
/// Fails when the text isn't a template file, or one made by a newer version.
pub fn import(text: &str) -> anyhow::Result<Vec<Indexer>> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| anyhow::anyhow!("not a JSON file: {e}"))?;
    let format = value
        .get("sajilo_indexer_template")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("not a Sajilo indexer template"))?;
    if format > u64::from(FORMAT) {
        anyhow::bail!(
            "this template is format {format}, made by a newer Sajilo; update to import it"
        );
    }
    let file: TemplateFile = serde_json::from_value(value)
        .map_err(|e| anyhow::anyhow!("the template is damaged: {e}"))?;
    if file.indexers.is_empty() {
        anyhow::bail!("the template has no indexers");
    }
    Ok(file.indexers.iter().map(Template::to_indexer).collect())
}

fn is_secret(name: &str, names: &[&str]) -> bool {
    let name = name.trim().to_ascii_lowercase();
    names.contains(&name.as_str())
}

/// `url` without query parameters that look like credentials.
fn strip_secret_params(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_owned();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let name = pair.split_once('=').map_or(*pair, |(name, _)| name);
            !is_secret(name, &SECRET_PARAMS)
        })
        .collect();
    if kept.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{}", kept.join("&"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::json::Pair;

    fn json_indexer() -> Indexer {
        let mut indexer = Indexer::new(Kind::Json);
        indexer.name = "Example".to_owned();
        indexer.url = "https://example.org/api?passkey=s3cr3t&lang=en".to_owned();
        indexer.api_key = "s3cr3t".to_owned();
        indexer.allow_local = true;
        indexer.json.params = vec![Pair::new("q", "{query}"), Pair::new("token", "s3cr3t")];
        indexer.json.headers = vec![
            Pair::new("Authorization", "Bearer s3cr3t"),
            Pair::new("Cookie", "session=abc"),
            Pair::new("Accept", "application/json"),
        ];
        indexer
    }

    #[test]
    fn exports_without_secrets() -> anyhow::Result<()> {
        let text = export(&[json_indexer()])?;
        assert!(!text.contains("s3cr3t"), "{text}");
        assert!(!text.contains("abc"), "{text}");
        assert!(!text.contains("allow_local"), "{text}");
        let template = Template::of(&json_indexer());
        assert_eq!(template.url, "https://example.org/api?lang=en");
        assert!(template.needs_api_key);
        let api = template.json.as_ref().map(|a| (&a.params, &a.headers));
        let (params, headers) = api.ok_or_else(|| anyhow::anyhow!("no JSON API"))?;
        assert_eq!(params[1].value, "{apikey}");
        assert_eq!(headers[0].value, "Bearer {apikey}");
        assert_eq!(headers[1].value, "");
        assert_eq!(headers[2].value, "application/json");
        Ok(())
    }

    #[test]
    fn imports_what_it_exports() -> anyhow::Result<()> {
        let mut rss = Indexer::new(Kind::Rss);
        rss.url = "https://example.org/feed.xml".to_owned();
        rss.categories = vec![5000];
        let imported = import(&export(&[json_indexer(), rss.clone()])?)?;
        assert_eq!(imported.len(), 2);
        assert_eq!(imported[1], rss);
        let json = &imported[0];
        assert!(json.enabled && !json.allow_local && json.api_key.is_empty());
        assert_eq!(json.json.params[0].value, "{query}");
        Ok(())
    }

    #[test]
    fn refuses_other_files_and_newer_formats() {
        let error = |text: &str| import(text).err().map(|e| e.to_string());
        assert_eq!(
            error(r#"{"name": "x"}"#).as_deref(),
            Some("not a Sajilo indexer template")
        );
        assert!(
            error(r#"{"sajilo_indexer_template": 2, "indexers": []}"#)
                .is_some_and(|e| e.contains("newer Sajilo"))
        );
        assert!(error("nope").is_some_and(|e| e.starts_with("not a JSON file")));
        assert_eq!(
            error(r#"{"sajilo_indexer_template": 1, "indexers": []}"#).as_deref(),
            Some("the template has no indexers")
        );
    }
}
