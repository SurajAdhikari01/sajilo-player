//! Sajilo's own Torznab API: serves the merged search of the viewer's indexers, so
//! apps such as Sonarr, Radarr or Prowlarr can use Sajilo as one indexer.
//!
//! It listens on `127.0.0.1` only, is off until the viewer turns it on, and needs
//! the API key shown in Settings. Supported: `t=caps`, and `t=search`,
//! `t=tvsearch` and `t=movie` with `q`, `cat`, `season`, `ep`, `offset` and
//! `limit`. Results are passed on as the sources gave them: original links and
//! details pages, and only the attributes they reported.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::SocketAddr;

use anyhow::Context as _;
use axum::Router;
use axum::extract::{Query as Params, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use quick_xml::escape::escape;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::indexer::{self, Indexer, Query, SearchResult, aggregate};

/// Port used unless the viewer picks another.
pub const DEFAULT_PORT: u16 = 9118;

/// Most results one request may ask for.
pub const MAX_LIMIT: u32 = 100;

/// The viewer's choices for the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSettings {
    /// Serve the API.
    pub enabled: bool,
    /// Port on `127.0.0.1`.
    pub port: u16,
    /// Key clients must send as `apikey`; made when the server is first turned on.
    pub api_key: String,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            api_key: String::new(),
        }
    }
}

impl ServerSettings {
    /// The URL to give a client.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/api", self.port)
    }
}

/// A new random API key: 32 hex characters.
#[must_use]
pub fn new_api_key() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        use std::hash::{BuildHasher as _, Hasher as _};
        let mut key = String::with_capacity(32);
        for round in 0..2u8 {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u8(round);
            let _ = write!(key, "{:016x}", hasher.finish());
        }
        return key;
    }
    let mut key = String::with_capacity(32);
    for b in bytes {
        let _ = write!(key, "{b:02x}");
    }
    key
}

fn token_matches(expected: &str, provided: &str) -> bool {
    let a = expected.as_bytes();
    let b = provided.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// What the running server searches with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// The viewer's indexers.
    pub indexers: Vec<Indexer>,
    /// Key clients must send.
    pub api_key: String,
    /// The server's own port, so an indexer pointing back at it is skipped.
    pub port: u16,
}

/// A running server; dropping it doesn't stop it, [`Running::stop`] does.
pub struct Running {
    /// Where it listens.
    pub addr: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl Running {
    /// Stops serving.
    pub fn stop(&self) {
        self.task.abort();
    }
}

/// Starts serving on `127.0.0.1:port`.
///
/// # Errors
/// Fails when the port can't be bound (for example, it is in use).
pub async fn start(port: u16, config: watch::Receiver<Config>) -> anyhow::Result<Running> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .with_context(|| format!("port {port} is not available"))?;
    let addr = listener.local_addr()?;
    let app = Router::new()
        .route("/api", get(handle))
        .route("/api/", get(handle))
        .with_state(config);
    let task = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!(error = %e, "Torznab server stopped");
        }
    });
    tracing::info!(%addr, "Torznab server listening");
    Ok(Running { addr, task })
}

async fn handle(
    State(config): State<watch::Receiver<Config>>,
    Params(params): Params<HashMap<String, String>>,
) -> Response {
    let config = config.borrow().clone();
    let xml = answer(&config, &params).await;
    (
        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
        xml,
    )
        .into_response()
}

/// The XML answer to one request.
async fn answer(config: &Config, params: &HashMap<String, String>) -> String {
    let get = |name: &str| params.get(name).map(|v| v.trim()).unwrap_or_default();
    if config.api_key.is_empty() || !token_matches(&config.api_key, get("apikey")) {
        return error_xml(100, "Incorrect user credentials");
    }
    match get("t") {
        "caps" => caps_xml(),
        "search" | "tvsearch" | "tv-search" | "movie" | "movie-search" => {
            let query = match request_query(params) {
                Ok(query) => query,
                Err(message) => return error_xml(201, &message),
            };
            let sources = indexer::sources(&own_indexers_removed(&config.indexers, config.port));
            let answers = indexer::search(sources, &query, indexer::SOURCE_TIMEOUT).await;
            let combined = aggregate::combine(answers, &query.text, query.offset, query.limit);
            for (name, why) in &combined.failures {
                tracing::warn!(indexer = %name, error = %why, "indexer failed for a Torznab client");
            }
            let results: Vec<SearchResult> = combined
                .results
                .into_iter()
                .filter(|r| {
                    r.categories.is_empty()
                        || indexer::matches_categories(&r.categories, &query.categories)
                })
                .take(query.limit as usize)
                .collect();
            results_xml(&results, query.offset)
        }
        "" => error_xml(200, "Missing parameter (t)"),
        other => error_xml(202, &format!("No such function ({other})")),
    }
}

/// The search a request asks for.
///
/// # Errors
/// Fails with a message when a number can't be read.
pub fn request_query<S: std::hash::BuildHasher>(
    params: &HashMap<String, String, S>,
) -> Result<Query, String> {
    let get = |name: &str| params.get(name).map(|v| v.trim()).unwrap_or_default();
    let number = |name: &str| -> Result<Option<u32>, String> {
        let value = get(name);
        if value.is_empty() {
            return Ok(None);
        }
        value
            .parse()
            .map(Some)
            .map_err(|_| format!("Incorrect parameter ({name})"))
    };
    let mut text = get("q").to_owned();
    // Sonarr asks for an episode with `season` and `ep` next to the show's name,
    // and for a daily show's with `season=2026&ep=12/25`.
    if let Some((month, day)) = get("ep").split_once('/') {
        let text = format!("{text} {} {month} {day}", get("season"));
        let mut rest: HashMap<String, String> = params
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "q" | "season" | "ep"))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        rest.insert("q".to_owned(), text);
        return request_query(&rest);
    }
    match (number("season")?, number("ep")?) {
        (Some(season), Some(ep)) => text = format!("{text} S{season:02}E{ep:02}"),
        (Some(season), None) => text = format!("{text} S{season:02}"),
        _ => {}
    }
    let mut categories = Vec::new();
    for part in get("cat")
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        categories.push(
            part.parse()
                .map_err(|_| "Incorrect parameter (cat)".to_owned())?,
        );
    }
    Ok(Query {
        text: text.trim().to_owned(),
        categories,
        offset: number("offset")?.unwrap_or(0),
        limit: number("limit")?
            .unwrap_or(indexer::PAGE_SIZE)
            .clamp(1, MAX_LIMIT),
    })
}

/// The indexers without any that point back at this server.
fn own_indexers_removed(indexers: &[Indexer], port: u16) -> Vec<Indexer> {
    let own = [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ];
    indexers
        .iter()
        .filter(|i| {
            let endpoint = i.endpoint();
            !own.iter().any(|o| {
                endpoint.contains(&format!("://{o}/")) || endpoint.ends_with(&format!("://{o}"))
            })
        })
        .cloned()
        .collect()
}

/// The categories the server offers: Newznab's standard ones that Sajilo's
/// sources most often use.
const CATEGORIES: &[(u32, &str, &[(u32, &str)])] = &[
    (
        2000,
        "Movies",
        &[
            (2030, "Movies/SD"),
            (2040, "Movies/HD"),
            (2045, "Movies/UHD"),
        ],
    ),
    (3000, "Audio", &[]),
    (4000, "PC", &[]),
    (
        5000,
        "TV",
        &[(5030, "TV/SD"), (5040, "TV/HD"), (5045, "TV/UHD")],
    ),
    (7000, "Books", &[]),
    (8000, "Other", &[]),
];

/// The `t=caps` answer.
#[must_use]
pub fn caps_xml() -> String {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<caps>\n");
    let _ = writeln!(
        xml,
        "  <server version=\"{}\" title=\"Sajilo\" />",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(
        xml,
        "  <limits max=\"{MAX_LIMIT}\" default=\"{}\" />",
        indexer::PAGE_SIZE
    );
    xml.push_str(
        "  <searching>\n    <search available=\"yes\" supportedParams=\"q\" />\n    <tv-search available=\"yes\" supportedParams=\"q,season,ep\" />\n    <movie-search available=\"yes\" supportedParams=\"q\" />\n  </searching>\n  <categories>\n",
    );
    for (id, name, subcats) in CATEGORIES {
        if subcats.is_empty() {
            let _ = writeln!(xml, "    <category id=\"{id}\" name=\"{name}\" />");
            continue;
        }
        let _ = writeln!(xml, "    <category id=\"{id}\" name=\"{name}\">");
        for (sub, sub_name) in *subcats {
            let _ = writeln!(xml, "      <subcat id=\"{sub}\" name=\"{sub_name}\" />");
        }
        xml.push_str("    </category>\n");
    }
    xml.push_str("  </categories>\n</caps>\n");
    xml
}

/// A Torznab error document.
#[must_use]
pub fn error_xml(code: u32, description: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<error code=\"{code}\" description=\"{}\" />\n",
        escape(description)
    )
}

/// The RSS answer for one page of results.
#[must_use]
pub fn results_xml(results: &[SearchResult], offset: u32) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\" xmlns:torznab=\"http://torznab.com/schemas/2015/feed\">\n<channel>\n  <title>Sajilo</title>\n  <description>Merged search of your indexers</description>\n",
    );
    let _ = writeln!(
        xml,
        "  <torznab:response offset=\"{offset}\" total=\"{}\" />",
        u64::from(offset) + results.len() as u64
    );
    for result in results {
        item_xml(&mut xml, result);
    }
    xml.push_str("</channel>\n</rss>\n");
    xml
}

fn item_xml(xml: &mut String, r: &SearchResult) {
    let sources: Vec<&str> = r.origins.iter().map(|o| o.indexer.as_str()).collect();
    let attribution = if sources.is_empty() {
        r.indexer.clone()
    } else {
        sources.join(", ")
    };
    xml.push_str("  <item>\n");
    let _ = writeln!(xml, "    <title>{}</title>", escape(&r.title));
    let _ = writeln!(
        xml,
        "    <guid isPermaLink=\"false\">{}</guid>",
        escape(r.infohash.as_deref().unwrap_or(&r.link))
    );
    let _ = writeln!(
        xml,
        "    <jackettindexer>{}</jackettindexer>",
        escape(&r.indexer)
    );
    let _ = writeln!(
        xml,
        "    <description>Found by {}</description>",
        escape(&attribution)
    );
    let _ = writeln!(xml, "    <link>{}</link>", escape(&r.link));
    if let Some(details) = &r.details {
        let _ = writeln!(xml, "    <comments>{}</comments>", escape(details));
    }
    if !r.published.is_empty() {
        let _ = writeln!(xml, "    <pubDate>{}</pubDate>", escape(&r.published));
    }
    if let Some(size) = r.size {
        let _ = writeln!(xml, "    <size>{size}</size>");
    }
    for category in &r.categories {
        let _ = writeln!(xml, "    <category>{category}</category>");
    }
    let length = r.size.unwrap_or(0);
    let _ = writeln!(
        xml,
        "    <enclosure url=\"{}\" length=\"{length}\" type=\"application/x-bittorrent\" />",
        escape(&r.link)
    );
    let mut attr = |name: &str, value: &str| {
        let _ = writeln!(
            xml,
            "    <torznab:attr name=\"{name}\" value=\"{}\" />",
            escape(value)
        );
    };
    for category in &r.categories {
        attr("category", &category.to_string());
    }
    if let Some(size) = r.size {
        attr("size", &size.to_string());
    }
    if let Some(seeders) = r.seeders {
        attr("seeders", &seeders.to_string());
        if let Some(leechers) = r.leechers {
            attr("peers", &(seeders + leechers).to_string());
        }
    }
    if let Some(hash) = &r.infohash {
        attr("infohash", hash);
    }
    if r.link.starts_with("magnet:") {
        attr("magneturl", &r.link);
    }
    xml.push_str("  </item>\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::torznab::{parse_caps, parse_feed};
    use crate::indexer::{Kind, Origin, SourceError};

    fn params(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn results_read_back_as_the_same_feed() -> anyhow::Result<()> {
        let result = SearchResult {
            title: "Night of the Living Dead (1968) <restored> & more".to_owned(),
            indexer: "Mine".to_owned(),
            size: Some(1_400_000_000),
            seeders: Some(12),
            leechers: Some(3),
            published: "Mon, 01 Dec 2026 10:00:00 +0000".to_owned(),
            link: "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01&dn=a&tr=b"
                .to_owned(),
            details: Some("https://example.org/details?id=1&x=2".to_owned()),
            categories: vec![2040],
            infohash: Some("abcdef0123456789abcdef0123456789abcdef01".to_owned()),
            origins: vec![Origin {
                indexer: "Mine".to_owned(),
                ..Origin::default()
            }],
            usenet: false,
        };
        let plain = SearchResult {
            title: "Sintel".to_owned(),
            indexer: "Feed".to_owned(),
            link: "https://example.org/sintel.torrent".to_owned(),
            ..SearchResult::default()
        };
        let xml = results_xml(&[result.clone(), plain], 50);
        let page = parse_feed(&xml, "Mine")?;
        assert_eq!(page.total, Some(52));
        assert_eq!(page.results.len(), 2);
        let back = &page.results[0];
        assert_eq!(back.title, result.title);
        assert_eq!(back.link, result.link);
        assert_eq!(back.size, result.size);
        assert_eq!((back.seeders, back.leechers), (Some(12), Some(3)));
        assert_eq!(back.details, result.details);
        assert_eq!(back.categories, vec![2040]);
        assert_eq!(back.infohash, result.infohash);
        let sintel = &page.results[1];
        assert_eq!(
            (sintel.seeders, sintel.size),
            (None, None),
            "nothing invented"
        );
        assert!(!xml.contains("name=\"seeders\" value=\"0\""));
        Ok(())
    }

    #[test]
    fn caps_and_errors_are_valid_torznab() -> anyhow::Result<()> {
        let caps = parse_caps(&caps_xml())?;
        assert_eq!(caps.title.as_deref(), Some("Sajilo"));
        assert!(caps.search);
        assert_eq!(caps.categories, 12);

        let error = error_xml(100, "Bad \"key\" <here>");
        assert_eq!(
            parse_feed(&error, "x"),
            Err(SourceError::Rejected("Bad \"key\" <here>".to_owned()))
        );
        Ok(())
    }

    #[tokio::test]
    async fn checks_the_key_and_the_function() {
        let config = Config {
            api_key: "secret".to_owned(),
            port: DEFAULT_PORT,
            ..Config::default()
        };
        let denied = answer(&config, &params(&[("t", "caps"), ("apikey", "nope")])).await;
        assert!(denied.contains("code=\"100\""));
        let caps = answer(&config, &params(&[("t", "caps"), ("apikey", "secret")])).await;
        assert!(caps.contains("<caps>"));
        let unknown = answer(&config, &params(&[("t", "music"), ("apikey", "secret")])).await;
        assert!(unknown.contains("code=\"202\""));
        let bad = answer(
            &config,
            &params(&[("t", "search"), ("apikey", "secret"), ("limit", "lots")]),
        )
        .await;
        assert!(bad.contains("code=\"201\""));
        // No indexers: an empty but valid feed.
        let empty = answer(
            &config,
            &params(&[("t", "search"), ("q", "x"), ("apikey", "secret")]),
        )
        .await;
        assert_eq!(parse_feed(&empty, "x").map(|p| p.results.len()), Ok(0));

        let keyless = Config::default();
        let open = answer(&keyless, &params(&[("t", "caps")])).await;
        assert!(open.contains("code=\"100\""), "no key set means no access");
    }

    #[test]
    fn reads_search_parameters() -> Result<(), String> {
        let query = request_query(&params(&[
            ("q", "Some Show"),
            ("season", "2"),
            ("ep", "5"),
            ("cat", "5000, 5040"),
            ("offset", "100"),
            ("limit", "500"),
        ]))?;
        assert_eq!(query.text, "Some Show S02E05");
        assert_eq!(query.categories, vec![5000, 5040]);
        assert_eq!((query.offset, query.limit), (100, MAX_LIMIT));

        let daily = request_query(&params(&[
            ("q", "The Show"),
            ("season", "2026"),
            ("ep", "12/25"),
        ]))?;
        assert_eq!(daily.text, "The Show 2026 12 25");
        let plain = request_query(&params(&[("q", "x")]))?;
        assert_eq!((plain.offset, plain.limit), (0, indexer::PAGE_SIZE));
        assert!(request_query(&params(&[("cat", "tv")])).is_err());
        Ok(())
    }

    #[test]
    fn skips_indexers_that_point_back_at_itself() {
        let own = Indexer {
            url: format!("http://127.0.0.1:{DEFAULT_PORT}"),
            ..Indexer::new(Kind::Torznab)
        };
        let other = Indexer {
            url: "http://127.0.0.1:9696/1".to_owned(),
            ..Indexer::new(Kind::Torznab)
        };
        let kept = own_indexers_removed(&[own, other.clone()], DEFAULT_PORT);
        assert_eq!(kept, vec![other]);
    }

    /// A stand-in indexer on a free local port: `/good/api` answers a feed,
    /// `/locked/api` a 401 and `/html/api` a web page.
    async fn upstream() -> anyhow::Result<SocketAddr> {
        let feed = r#"<?xml version="1.0"?><rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>
            <item><title>debian-13.1.0-amd64-netinst.iso</title><link>https://example.org/debian.torrent</link>
            <size>700</size><torznab:attr name="seeders" value="9" /><torznab:attr name="category" value="4000" /></item>
            </channel></rss>"#;
        let app = Router::new()
            .route("/good/api", get(move || async move { feed }))
            .route(
                "/locked/api",
                get(|| async { (axum::http::StatusCode::UNAUTHORIZED, "no") }),
            )
            .route(
                "/html/api",
                get(|| async { "<html><body>sign in</body></html>" }),
            );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(addr)
    }

    fn at(addr: SocketAddr, path: &str) -> Indexer {
        Indexer {
            name: path.to_owned(),
            url: format!("http://{addr}/{path}"),
            ..Indexer::new(Kind::Torznab)
        }
    }

    #[tokio::test]
    async fn adapters_report_what_went_wrong() -> anyhow::Result<()> {
        let addr = upstream().await?;
        let query = Query::new("debian", Vec::new());
        let sources = indexer::sources(&[
            at(addr, "good"),
            at(addr, "locked"),
            at(addr, "html"),
            Indexer {
                url: "http://127.0.0.1:9/".to_owned(),
                ..at(addr, "gone")
            },
        ]);
        let answers = indexer::search(sources, &query, indexer::SOURCE_TIMEOUT).await;
        assert_eq!(answers[0].results.as_ref().map(|p| p.results.len()), Ok(1));
        assert!(matches!(answers[1].results, Err(SourceError::Rejected(_))));
        assert!(matches!(answers[2].results, Err(SourceError::Malformed(_))));
        assert!(matches!(
            answers[3].results,
            Err(SourceError::Unreachable(_))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn serves_the_merged_search_to_other_apps() -> anyhow::Result<()> {
        let addr = upstream().await?;
        let config = Config {
            indexers: vec![at(addr, "good"), at(addr, "locked")],
            api_key: "secret".to_owned(),
            port: 0,
        };
        let (_tx, rx) = watch::channel(config);
        let server = start(0, rx).await?;
        let base = format!("http://{}/api", server.addr);
        let client = reqwest::Client::new();

        let feed = client
            .get(&base)
            .query(&[
                ("t", "search"),
                ("q", "debian"),
                ("cat", "4000"),
                ("apikey", "secret"),
            ])
            .send()
            .await?
            .text()
            .await?;
        let page = parse_feed(&feed, "Sajilo")?;
        assert_eq!(page.results.len(), 1, "{feed}");
        assert_eq!(page.results[0].link, "https://example.org/debian.torrent");
        assert_eq!(page.results[0].seeders, Some(9));
        assert!(feed.contains("Found by good"), "the source is credited");

        let movies = client
            .get(&base)
            .query(&[
                ("t", "movie"),
                ("q", "debian"),
                ("cat", "2000"),
                ("apikey", "secret"),
            ])
            .send()
            .await?
            .text()
            .await?;
        assert_eq!(
            parse_feed(&movies, "Sajilo")?.results.len(),
            0,
            "filtered by category"
        );

        let caps = client
            .get(&base)
            .query(&[("t", "caps"), ("apikey", "secret")])
            .send()
            .await?
            .text()
            .await?;
        assert!(parse_caps(&caps)?.search);
        server.stop();
        Ok(())
    }

    #[test]
    fn makes_distinct_keys() {
        let (a, b) = (new_api_key(), new_api_key());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }
}
