//! Search the indexers the viewer added.
//!
//! Sajilo ships with no indexers and is tied to no tracker. The viewer adds the
//! ones they use in Settings: by hand, or by importing them from Prowlarr
//! ([`prowlarr_indexers`]). Each [`Indexer`] is turned into a [`Source`] adapter:
//!
//! - [`torznab::TorznabSource`] for a Torznab API (Jackett, Prowlarr, a tracker's
//!   own API), searched with `t=search&q=&cat=&offset=&limit=`;
//! - [`rss::RssSource`] for a plain torrent RSS feed a project publishes (a Linux
//!   distribution, a dataset archive), filtered by the query here;
//! - [`json::JsonSource`] for a JSON search API the viewer describes in Settings
//!   (endpoint, parameters, headers and field mappings), so new APIs need no code.
//!
//! A specialised adapter only has to implement [`Source`] and be returned by
//! [`source`]; searching, merging and the Torznab server don't change.
//!
//! [`search`] asks every source at once, each with its own timeout, and
//! [`aggregate::combine`] merges the answers: duplicates are folded together and
//! every source and original link is kept. Nothing logs in, scrapes web pages or
//! works around access controls: a source that rejects the request is reported.

pub mod aggregate;
pub mod guard;
pub mod json;
mod resolve;
pub mod rss;
pub mod template;
pub mod torznab;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use resolve::{Resolved, origins, resolve};

const USER_AGENT: &str = concat!("Sajilo/", env!("CARGO_PKG_VERSION"));

/// Largest answer read from a source; anything bigger is cut off and rejected.
pub const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// How long one source may take to answer a search.
pub const SOURCE_TIMEOUT: Duration = Duration::from_secs(25);

/// Results asked of each source per page.
pub const PAGE_SIZE: u32 = 50;

/// What kind of source an indexer is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A Torznab API.
    #[default]
    Torznab,
    /// A plain RSS feed of torrents.
    Rss,
    /// A JSON search API described by the viewer.
    Json,
}

/// One indexer the viewer added.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Indexer {
    /// Name shown next to its results.
    pub name: String,
    /// What kind of source it is.
    pub kind: Kind,
    /// Base URL, e.g. `http://localhost:9696/1`; for RSS, the feed's URL.
    pub url: String,
    /// Path of the Torznab API under `url`, usually `/api`. Empty when `url` is
    /// already the full endpoint (indexers saved by older versions).
    pub api_path: String,
    /// API key, when the indexer needs one.
    pub api_key: String,
    /// Included in searches.
    pub enabled: bool,
    /// Torznab categories the feed holds (RSS only; a Torznab API reports its own).
    pub categories: Vec<u32>,
    /// Let a JSON API live on this computer or the local network. Off by default,
    /// so a typed URL can't be used to reach private services.
    pub allow_local: bool,
    /// How to talk to a JSON API (JSON only).
    pub json: json::JsonApi,
}

/// Keys and header values stay out of logs and debug output.
impl fmt::Debug for Indexer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Indexer")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("url", &self.url)
            .field("api_path", &self.api_path)
            .field(
                "api_key",
                &if self.api_key.is_empty() {
                    ""
                } else {
                    "<hidden>"
                },
            )
            .field("enabled", &self.enabled)
            .field("categories", &self.categories)
            .field("allow_local", &self.allow_local)
            .field("json", &self.json)
            .finish()
    }
}

impl Indexer {
    /// A new, enabled indexer of `kind` with the usual API path.
    #[must_use]
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            api_path: if kind == Kind::Torznab {
                "/api".to_owned()
            } else {
                String::new()
            },
            enabled: true,
            ..Self::default()
        }
    }

    /// Whether it has enough to be searched.
    #[must_use]
    pub fn usable(&self) -> bool {
        self.enabled && self.url.trim().starts_with("http")
    }

    /// The URL requests go to: the base URL joined with the API path.
    #[must_use]
    pub fn endpoint(&self) -> String {
        let url = self.url.trim();
        let path = self.api_path.trim();
        if self.kind != Kind::Torznab || path.is_empty() {
            return url.to_owned();
        }
        format!(
            "{}/{}",
            url.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    /// The name to show: its own, else the URL's host.
    #[must_use]
    pub fn label(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().to_owned();
        }
        host_and_port(self.url.trim()).unwrap_or_else(|| self.url.trim().to_owned())
    }
}

/// `host:port` (or `host`) of a URL.
fn host_and_port(url: &str) -> Option<String> {
    url.split("://")
        .nth(1)
        .and_then(|rest| rest.split(['/', '?']).next())
        .filter(|host| !host.is_empty())
        .map(str::to_owned)
}

/// What kind of release to look for on the Search page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Category {
    /// Anything.
    #[default]
    All,
    /// TV episodes and seasons.
    Tv,
    /// Films.
    Movies,
}

impl Category {
    /// The Torznab category ids (Newznab standard) to ask for.
    #[must_use]
    pub fn ids(self) -> Vec<u32> {
        match self {
            Self::All => Vec::new(),
            Self::Tv => vec![TV],
            Self::Movies => vec![MOVIES],
        }
    }
}

/// Newznab's top-level Movies category.
pub const MOVIES: u32 = 2000;
/// Newznab's top-level TV category.
pub const TV: u32 = 5000;
/// Newznab's TV/Anime category, where anime trackers file films too.
pub const ANIME: u32 = 5070;

/// The top-level category of a Newznab id: 5040 → 5000.
#[must_use]
pub const fn parent(category: u32) -> u32 {
    category / 1000 * 1000
}

/// Whether a result in `have` matches a search for `wanted` (any, by parent).
#[must_use]
pub fn matches_categories(have: &[u32], wanted: &[u32]) -> bool {
    wanted.is_empty()
        || have
            .iter()
            .any(|h| wanted.iter().any(|w| h == w || parent(*h) == *w))
}

/// One search request.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Query {
    /// What to look for.
    pub text: String,
    /// Torznab categories; empty for all.
    pub categories: Vec<u32>,
    /// Results to skip.
    pub offset: u32,
    /// Results to return at most.
    pub limit: u32,
}

impl Query {
    /// The first page of a search for `text` in `categories`.
    #[must_use]
    pub fn new(text: &str, categories: Vec<u32>) -> Self {
        Self {
            text: text.trim().to_owned(),
            categories,
            offset: 0,
            limit: PAGE_SIZE,
        }
    }
}

/// Where a result was found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    /// The indexer's label.
    pub indexer: String,
    /// The link it gave: a magnet or a `.torrent` download URL.
    pub link: String,
    /// The release's page on that indexer, when given.
    pub details: Option<String>,
    /// Seeders it reported.
    pub seeders: Option<u32>,
}

/// One search hit, as the source described it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResult {
    /// Release name.
    pub title: String,
    /// Which indexer found it (for merged results, the best-seeded one).
    pub indexer: String,
    /// Size in bytes, when given.
    pub size: Option<u64>,
    /// Seeders, when given.
    pub seeders: Option<u32>,
    /// Leechers (peers that are not seeders), when given.
    pub leechers: Option<u32>,
    /// Publication date as the indexer wrote it.
    pub published: String,
    /// What to add: a magnet link or a `.torrent` download URL.
    pub link: String,
    /// The release's page on the indexer, when given.
    pub details: Option<String>,
    /// Torznab categories, when given.
    pub categories: Vec<u32>,
    /// BitTorrent info hash (40 hex characters), when known.
    pub infohash: Option<String>,
    /// Every indexer that returned it, with its own link; filled by
    /// [`aggregate::combine`].
    pub origins: Vec<Origin>,
    /// An NZB from a Newznab indexer rather than a torrent: played through
    /// `TorBox` ([`crate::usenet`]).
    pub usenet: bool,
}

/// One page of a source's results.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// The results.
    pub results: Vec<SearchResult>,
    /// How many results the source has in all, when it says.
    pub total: Option<u32>,
}

/// Why a source gave no results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// It could not be reached.
    Unreachable(String),
    /// It did not answer in time.
    TimedOut,
    /// It rejected the API key or the request.
    Rejected(String),
    /// It answered with an HTTP error.
    Status(u16),
    /// The answer was not a feed Sajilo can read.
    Malformed(String),
    /// Sajilo refused to connect, e.g. to a private address.
    Blocked(String),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(why) => write!(f, "couldn't reach it: {why}"),
            Self::TimedOut => write!(f, "it didn't answer in time"),
            Self::Rejected(why) => write!(f, "it refused the request: {why}"),
            Self::Status(code) => write!(f, "it answered HTTP {code}"),
            Self::Malformed(why) => write!(f, "its answer couldn't be read: {why}"),
            Self::Blocked(why) => write!(f, "not allowed: {why}"),
        }
    }
}

impl std::error::Error for SourceError {}

impl From<reqwest::Error> for SourceError {
    fn from(e: reqwest::Error) -> Self {
        // The URL can carry an API key in its query string.
        let e = e.without_url();
        if e.is_timeout() {
            Self::TimedOut
        } else if let Some(status) = e.status() {
            Self::Status(status.as_u16())
        } else {
            // The innermost cause says the most ("connection refused").
            let mut cause: &dyn std::error::Error = &e;
            while let Some(next) = cause.source() {
                cause = next;
            }
            Self::Unreachable(cause.to_string())
        }
    }
}

/// A future returned by a [`Source`].
pub type SourceFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, SourceError>> + Send + 'a>>;

/// An adapter for one kind of indexer.
pub trait Source: Send + Sync {
    /// The name shown next to its results.
    fn name(&self) -> &str;
    /// Stable cache key distinguishing this source (defaults to [`Self::name`]).
    fn cache_key(&self) -> &str {
        self.name()
    }
    /// One page of results for `query`.
    fn search<'a>(&'a self, query: &'a Query) -> SourceFuture<'a, Page>;
    /// Checks that it answers; returns a short description of what it is.
    fn test(&self) -> SourceFuture<'_, String>;
}

/// The adapter for an indexer.
#[must_use]
pub fn source(indexer: &Indexer) -> Arc<dyn Source> {
    match indexer.kind {
        Kind::Torznab => Arc::new(torznab::TorznabSource::new(indexer)),
        Kind::Rss => Arc::new(rss::RssSource::new(indexer)),
        Kind::Json => Arc::new(json::JsonSource::new(indexer)),
    }
}

/// The adapters for every usable indexer.
#[must_use]
pub fn sources(indexers: &[Indexer]) -> Vec<Arc<dyn Source>> {
    indexers.iter().filter(|i| i.usable()).map(source).collect()
}

/// The answer of one source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerAnswer {
    /// The source's name.
    pub indexer: String,
    /// Its page of results, or why it failed.
    pub results: Result<Page, SourceError>,
}

const SEARCH_CACHE_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
enum SearchCacheEntry {
    InFlight(tokio::sync::watch::Receiver<Option<Result<Page, SourceError>>>),
    Ready {
        fetched_at: std::time::Instant,
        page: Page,
    },
}

static SEARCH_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<(String, Query), SearchCacheEntry>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

async fn search_one(
    source: &Arc<dyn Source>,
    query: &Query,
    timeout: Duration,
) -> Result<Page, SourceError> {
    let key = (source.cache_key().to_owned(), query.clone());
    let lock = || {
        SEARCH_CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let mut rx = {
        let mut cache = lock();
        match cache.get(&key) {
            Some(SearchCacheEntry::Ready { fetched_at, page })
                if fetched_at.elapsed() < SEARCH_CACHE_TTL =>
            {
                return Ok(page.clone());
            }
            // Join a search still running; a closed channel means its task died.
            Some(SearchCacheEntry::InFlight(rx)) if rx.has_changed().is_ok() => rx.clone(),
            _ => {
                let (tx, rx) = tokio::sync::watch::channel(None);
                cache.insert(key.clone(), SearchCacheEntry::InFlight(rx.clone()));
                drop(cache);
                // On its own task: a caller that gives up (a new query, Esc, a
                // pre-warm replaced by the click) doesn't cancel the request,
                // so whoever asks next gets its answer.
                let (source, query) = (Arc::clone(source), query.clone());
                tokio::spawn(async move {
                    let result = tokio::time::timeout(timeout, source.search(&query))
                        .await
                        .unwrap_or(Err(SourceError::TimedOut));
                    store_search(key, &result);
                    let _receivers_may_be_gone = tx.send(Some(result));
                });
                rx
            }
        }
    };
    loop {
        if let Some(result) = rx.borrow().as_ref() {
            return result.clone();
        }
        if rx.changed().await.is_err() {
            break;
        }
    }
    // The task asking died before it answered: ask ourselves.
    tokio::time::timeout(timeout, source.search(query))
        .await
        .unwrap_or(Err(SourceError::TimedOut))
}

/// Keeps a successful answer for [`SEARCH_CACHE_TTL`]; forgets a failed one so
/// the next search asks again.
fn store_search(key: (String, Query), result: &Result<Page, SourceError>) {
    let mut cache = SEARCH_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match result {
        Ok(page) => {
            if cache.len() > 256 {
                cache.retain(|_, entry| match entry {
                    SearchCacheEntry::InFlight(_) => true,
                    SearchCacheEntry::Ready { fetched_at, .. } => {
                        fetched_at.elapsed() < SEARCH_CACHE_TTL
                    }
                });
            }
            cache.insert(
                key,
                SearchCacheEntry::Ready {
                    fetched_at: std::time::Instant::now(),
                    page: page.clone(),
                },
            );
        }
        Err(_) => {
            cache.remove(&key);
        }
    }
}

/// Searches every source at once, giving each `timeout`; answers come back in the
/// order the sources were given.
pub async fn search(
    sources: Vec<Arc<dyn Source>>,
    query: &Query,
    timeout: Duration,
) -> Vec<IndexerAnswer> {
    let mut jobs = tokio::task::JoinSet::new();
    for (index, source) in sources.into_iter().enumerate() {
        let query = query.clone();
        jobs.spawn(async move {
            let results = search_one(&source, &query, timeout).await;
            if let Err(e) = &results {
                tracing::warn!(indexer = source.name(), error = %e, "indexer search failed");
            }
            (
                index,
                IndexerAnswer {
                    indexer: source.name().to_owned(),
                    results,
                },
            )
        });
    }
    let mut answers = Vec::new();
    while let Some(joined) = jobs.join_next().await {
        match joined {
            Ok(answer) => answers.push(answer),
            Err(e) => tracing::error!(error = %e, "indexer search task failed"),
        }
    }
    answers.sort_by_key(|(index, _)| *index);
    answers.into_iter().map(|(_, answer)| answer).collect()
}

/// Checks that an indexer answers; returns a short description of it.
///
/// # Errors
/// Fails with why the indexer can't be used.
pub async fn test(indexer: &Indexer) -> Result<String, SourceError> {
    if !indexer.url.trim().starts_with("http") {
        return Err(SourceError::Unreachable(
            "the URL should start with http:// or https://".to_owned(),
        ));
    }
    let source = source(indexer);
    tokio::time::timeout(SOURCE_TIMEOUT, source.test())
        .await
        .unwrap_or(Err(SourceError::TimedOut))
}

static SHARED_CLIENT: std::sync::LazyLock<Result<reqwest::Client, String>> =
    std::sync::LazyLock::new(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(SOURCE_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())
    });

/// Returns the shared HTTP client with redirects disabled.
pub(crate) fn client() -> Result<reqwest::Client, SourceError> {
    SHARED_CLIENT
        .as_ref()
        .cloned()
        .map_err(|e| SourceError::Unreachable(format!("HTTP client failed to initialize: {e}")))
}

/// Reads a response body up to [`MAX_RESPONSE_BYTES`].
pub(crate) async fn read_capped_body(
    mut response: reqwest::Response,
) -> Result<Vec<u8>, SourceError> {
    if response
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
    {
        return Err(SourceError::Malformed("the answer is too large".to_owned()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(SourceError::Malformed("the answer is too large".to_owned()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Sends a request and returns the body of a successful answer, read up to
/// [`MAX_RESPONSE_BYTES`].
pub(crate) async fn fetch(request: reqwest::RequestBuilder) -> Result<String, SourceError> {
    read_answer(request.send().await?).await
}

/// The body of a successful answer, read up to [`MAX_RESPONSE_BYTES`].
pub(crate) async fn read_answer(response: reqwest::Response) -> Result<String, SourceError> {
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(SourceError::Rejected("check the API key".to_owned()));
    }
    if status.is_redirection() {
        return Err(SourceError::Blocked(
            "it redirected elsewhere; use the final address instead".to_owned(),
        ));
    }
    if !status.is_success() {
        return Err(SourceError::Status(status.as_u16()));
    }
    let body = read_capped_body(response).await?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// One indexer as Prowlarr lists it.
#[derive(Deserialize)]
struct ProwlarrIndexer {
    id: u64,
    name: String,
    #[serde(default)]
    enable: bool,
    #[serde(default)]
    protocol: String,
}

/// Reads the torrent indexers set up in a Prowlarr instance, each as its own
/// Torznab API (`{base}/{id}` + `/api`), so they can be switched on and off one by
/// one.
///
/// # Errors
/// Fails on network errors, a rejected key or an answer that is not Prowlarr's.
pub async fn prowlarr_indexers(base: &str, api_key: &str) -> anyhow::Result<Vec<Indexer>> {
    let base = base.trim().trim_end_matches('/');
    if !base.starts_with("http") {
        anyhow::bail!("the Prowlarr address should start with http:// or https://");
    }
    let endpoint = reqwest::Url::parse(&format!("{base}/api/v1/indexer"))
        .map_err(|e| anyhow::anyhow!("Prowlarr URL is invalid: {e}"))?;
    let client = guard::client_for(&endpoint, true)
        .await
        .map_err(|e| anyhow::anyhow!("Prowlarr: {e}"))?;
    let request = client.get(endpoint).header("X-Api-Key", api_key.trim());
    let body = fetch(request).await.map_err(|e| match e {
        SourceError::Rejected(_) => {
            anyhow::anyhow!("Prowlarr rejected the API key (Settings → General in Prowlarr)")
        }
        other => anyhow::anyhow!("Prowlarr: {other}"),
    })?;
    parse_prowlarr(&body, base, api_key.trim())
}

fn parse_prowlarr(body: &str, base: &str, api_key: &str) -> anyhow::Result<Vec<Indexer>> {
    use anyhow::Context as _;
    let listed: Vec<ProwlarrIndexer> =
        serde_json::from_str(body).context("that address doesn't look like Prowlarr")?;
    Ok(listed
        .into_iter()
        .filter(|i| i.protocol.is_empty() || i.protocol == "torrent")
        .map(|i| Indexer {
            name: i.name,
            url: format!("{base}/{}", i.id),
            api_key: api_key.to_owned(),
            enabled: i.enable,
            ..Indexer::new(Kind::Torznab)
        })
        .collect())
}

/// Adds the indexers in `found` that `list` doesn't have yet (same endpoint);
/// returns how many were added.
pub fn merge(list: &mut Vec<Indexer>, found: Vec<Indexer>) -> usize {
    let before = list.len();
    for indexer in found {
        if !list.iter().any(|i| i.endpoint() == indexer.endpoint()) {
            list.push(indexer);
        }
    }
    list.len() - before
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A source that answers from memory, after an optional delay.
    struct Fake {
        name: String,
        answer: Result<Page, SourceError>,
        delay: Duration,
        asked_offset: Arc<AtomicU32>,
    }

    impl Fake {
        fn new(name: &str, answer: Result<Page, SourceError>) -> Self {
            Self {
                name: name.to_owned(),
                answer,
                delay: Duration::ZERO,
                asked_offset: Arc::default(),
            }
        }
    }

    impl Source for Fake {
        fn name(&self) -> &str {
            &self.name
        }
        fn search<'a>(&'a self, query: &'a Query) -> SourceFuture<'a, Page> {
            Box::pin(async move {
                self.asked_offset.store(query.offset, Ordering::SeqCst);
                tokio::time::sleep(self.delay).await;
                self.answer.clone()
            })
        }
        fn test(&self) -> SourceFuture<'_, String> {
            Box::pin(async { Ok("fake".to_owned()) })
        }
    }

    fn hit(title: &str, indexer: &str) -> SearchResult {
        SearchResult {
            title: title.to_owned(),
            indexer: indexer.to_owned(),
            link: format!("https://{indexer}.example/{title}.torrent"),
            ..SearchResult::default()
        }
    }

    #[tokio::test]
    async fn searches_every_source_and_reports_failures() {
        let ok = Fake::new(
            "Good",
            Ok(Page {
                results: vec![hit("debian", "Good")],
                total: Some(1),
            }),
        );
        let offset = Arc::clone(&ok.asked_offset);
        let down = Fake::new("Down", Err(SourceError::Unreachable("refused".into())));
        let mut slow = Fake::new("Slow", Ok(Page::default()));
        slow.delay = Duration::from_secs(30);

        let mut query = Query::new("debian", Vec::new());
        query.offset = 50;
        let sources: Vec<Arc<dyn Source>> = vec![Arc::new(ok), Arc::new(down), Arc::new(slow)];
        let answers = search(sources, &query, Duration::from_millis(200)).await;

        assert_eq!(answers.len(), 3);
        assert_eq!(answers[0].indexer, "Good");
        assert_eq!(answers[0].results.as_ref().map(|p| p.results.len()), Ok(1));
        assert!(matches!(
            answers[1].results,
            Err(SourceError::Unreachable(_))
        ));
        assert_eq!(answers[2].results, Err(SourceError::TimedOut));
        assert_eq!(offset.load(Ordering::SeqCst), 50, "the page is passed on");
    }

    #[test]
    fn builds_endpoints() {
        let mut indexer = Indexer {
            url: "http://localhost:9696/3/".into(),
            ..Indexer::new(Kind::Torznab)
        };
        assert_eq!(indexer.endpoint(), "http://localhost:9696/3/api");
        indexer.api_path = String::new();
        assert_eq!(indexer.endpoint(), "http://localhost:9696/3/");
        let feed = Indexer {
            url: "https://example.org/torrents.xml".into(),
            api_path: "/api".into(),
            ..Indexer::new(Kind::Rss)
        };
        assert_eq!(feed.endpoint(), "https://example.org/torrents.xml");
    }

    #[test]
    fn reads_older_settings() -> anyhow::Result<()> {
        let old = r#"{"name":"Mine","url":"http://localhost:9117/api/v2.0/indexers/all/results/torznab/api","api_key":"k","enabled":true}"#;
        let indexer: Indexer = serde_json::from_str(old)?;
        assert_eq!(indexer.kind, Kind::Torznab);
        assert_eq!(
            indexer.endpoint(),
            "http://localhost:9117/api/v2.0/indexers/all/results/torznab/api"
        );
        Ok(())
    }

    #[test]
    fn imports_prowlarr_indexers() -> anyhow::Result<()> {
        let body = r#"[
            {"id": 1, "name": "Open Films", "enable": true, "protocol": "torrent"},
            {"id": 2, "name": "Usenet", "enable": true, "protocol": "usenet"},
            {"id": 7, "name": "Off", "enable": false, "protocol": "torrent"}
        ]"#;
        let found = parse_prowlarr(body, "http://localhost:9696", "key")?;
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].endpoint(), "http://localhost:9696/1/api");
        assert_eq!(found[0].api_key, "key");
        assert!(found[0].enabled && !found[1].enabled);
        assert!(parse_prowlarr("<html/>", "http://x", "k").is_err());

        let mut list = vec![found[0].clone()];
        assert_eq!(merge(&mut list, found), 1);
        assert_eq!(list.len(), 2);
        Ok(())
    }

    #[test]
    fn matches_categories_by_parent() {
        assert!(matches_categories(&[5040], &[TV]));
        assert!(matches_categories(&[], &[]));
        assert!(!matches_categories(&[2040], &[TV]));
        assert!(!matches_categories(&[], &[TV]));
        assert_eq!(Category::Movies.ids(), vec![MOVIES]);
        assert_eq!(Category::All.ids(), Vec::<u32>::new());
    }

    #[test]
    fn labels_indexers() {
        let named = Indexer {
            name: " Local ".into(),
            ..Indexer::default()
        };
        assert_eq!(named.label(), "Local");
        let unnamed = Indexer {
            url: "http://localhost:9696/1".into(),
            enabled: true,
            ..Indexer::default()
        };
        assert_eq!(unnamed.label(), "localhost:9696");
        assert!(unnamed.usable());
        assert!(!Indexer::default().usable());
    }

    #[tokio::test]
    async fn caches_and_deduplicates_identical_searches() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingSource {
            name: String,
            calls: Arc<AtomicUsize>,
        }

        impl Source for CountingSource {
            fn name(&self) -> &str {
                &self.name
            }

            fn search<'a>(&'a self, _query: &'a Query) -> SourceFuture<'a, Page> {
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    self.calls.fetch_add(1, Ordering::SeqCst);
                    Ok(Page::default())
                })
            }

            fn test(&self) -> SourceFuture<'_, String> {
                Box::pin(async { Ok("ok".to_owned()) })
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let source: Arc<dyn Source> = Arc::new(CountingSource {
            name: "counting-cache-test".to_owned(),
            calls: Arc::clone(&calls),
        });
        let query = Query::new("debian-cache-test", Vec::new());

        // Concurrent identical searches share a single in-flight call.
        let (a, b) = tokio::join!(
            search(vec![Arc::clone(&source)], &query, Duration::from_secs(2)),
            search(vec![Arc::clone(&source)], &query, Duration::from_secs(2)),
        );
        assert!(a[0].results.is_ok());
        assert!(b[0].results.is_ok());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Subsequent search within TTL hits the cache without calling the source.
        let c = search(vec![source], &query, Duration::from_secs(2)).await;
        assert!(c[0].results.is_ok());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn recovers_after_a_search_is_cancelled_mid_flight() {
        struct Slow;

        impl Source for Slow {
            fn name(&self) -> &'static str {
                "slow-cancel-test"
            }

            fn search<'a>(&'a self, _query: &'a Query) -> SourceFuture<'a, Page> {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    Ok(Page::default())
                })
            }

            fn test(&self) -> SourceFuture<'_, String> {
                Box::pin(async { Ok("ok".to_owned()) })
            }
        }

        let source: Arc<dyn Source> = Arc::new(Slow);
        let query = Query::new("cancelled-search-test", Vec::new());

        // A joiner waiting on a search whose owner is cancelled still gets an answer.
        let owner = {
            let (source, query) = (Arc::clone(&source), query.clone());
            tokio::spawn(async move { search_one(&source, &query, Duration::from_secs(2)).await })
        };
        tokio::time::sleep(Duration::from_millis(5)).await;
        let joiner = {
            let (source, query) = (Arc::clone(&source), query.clone());
            tokio::spawn(async move { search_one(&source, &query, Duration::from_secs(2)).await })
        };
        tokio::time::sleep(Duration::from_millis(5)).await;
        owner.abort();
        assert!(matches!(joiner.await, Ok(Ok(_))));

        // And the next search for the same query isn't stuck on the dead entry.
        let owner = {
            let (source, query) = (
                Arc::clone(&source),
                Query::new("cancelled-again", Vec::new()),
            );
            tokio::spawn(async move { search_one(&source, &query, Duration::from_secs(2)).await })
        };
        tokio::time::sleep(Duration::from_millis(5)).await;
        owner.abort();
        let _cancelled = owner.await;
        let again = search(
            vec![source],
            &Query::new("cancelled-again", Vec::new()),
            Duration::from_secs(2),
        )
        .await;
        assert!(again[0].results.is_ok());
    }
}
