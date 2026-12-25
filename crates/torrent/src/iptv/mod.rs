//! Live TV (IPTV) catalogs: `iptv-org` directory, M3U/M3U8 playlists, and disk cache.

pub mod epg;
pub mod iptv_org;
pub mod liveness;
pub mod m3u;

use std::collections::HashMap;
use std::path::Path;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::indexer::guard;
use crate::library::now_secs;

/// Maximum response size for a single IPTV catalog/playlist fetch (32 MiB).
pub const MAX_CATALOG_BYTES: usize = 32 * 1024 * 1024;

/// How long a cached IPTV catalog stays fresh (24 hours).
pub const CACHE_TTL_SECS: u64 = 24 * 3600;

/// Configured Live TV source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IptvSource {
    /// Public `iptv-org` JSON directory (`https://iptv-org.github.io/api/`).
    IptvOrg,
    /// Custom M3U / M3U8 playlist URL or local `.m3u` file path.
    M3u {
        /// Display name.
        name: String,
        /// `http(s)://` URL or local filesystem path.
        location: String,
    },
}

impl IptvSource {
    /// Human-readable label for this source.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::IptvOrg => "iptv-org public directory",
            Self::M3u { name, location } => {
                if name.trim().is_empty() {
                    location.as_str()
                } else {
                    name.as_str()
                }
            }
        }
    }
}

/// The [`Channel::source`] of the public directory.
pub const PUBLIC_SOURCE: &str = "iptv-org";

/// Most redirects followed to a playlist.
const MAX_REDIRECTS: usize = 5;

impl Channel {
    /// Whether to check if it is on before anyone watches. Only channels from
    /// the public directory: a playlist of the viewer's own is often paid for,
    /// and many providers block an account that opens several streams at once.
    #[must_use]
    pub fn may_probe(&self) -> bool {
        self.source == PUBLIC_SOURCE
    }
}

/// One playable stream URL for a channel, with optional HTTP headers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamFeed {
    /// Stream URL (`http://` or `https://`).
    pub url: String,
    /// Optional quality label (e.g. `1080p`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Optional `Referer` header required by the stream host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
    /// Optional `User-Agent` header required by the stream host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
}

/// A Live TV channel with one or more fallback stream feeds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Channel {
    /// Stable channel identifier (`tvg-id` or `iptv-org` id).
    pub id: String,
    /// Display name.
    pub name: String,
    /// ISO 3166-1 alpha-2 country code (uppercase), if known.
    pub country_code: String,
    /// Country display name, if known.
    pub country_name: String,
    /// Categories / groups (e.g. `News`, `Sports`).
    pub categories: Vec<String>,
    /// Optional logo URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// Stream feeds in priority order (subsequent entries act as fallbacks).
    pub streams: Vec<StreamFeed>,
    /// Source label where this channel came from.
    pub source: String,
}

/// Cached IPTV channel catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    /// Unix timestamp when this catalog was fetched.
    pub fetched_at: u64,
    /// Whether NSFW channels were included when built.
    pub include_nsfw: bool,
    /// All channels with at least one stream URL.
    pub channels: Vec<Channel>,
    /// The TV guides the playlists name.
    pub guides: Vec<String>,
}

/// Returns whether `catalog` is still within [`CACHE_TTL_SECS`] and matches `include_nsfw`.
#[must_use]
pub const fn cache_fresh(catalog: &Catalog, now: u64, include_nsfw: bool) -> bool {
    catalog.include_nsfw == include_nsfw
        && !catalog.channels.is_empty()
        && now.saturating_sub(catalog.fetched_at) < CACHE_TTL_SECS
}

/// Loads a cached [`Catalog`] from `path`, returning `None` if missing or unreadable.
#[must_use]
pub fn load_cache(path: &Path) -> Option<Catalog> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Writes `catalog` atomically to `path`.
///
/// # Errors
/// Returns an error if serialization or file I/O fails.
pub fn save_cache(path: &Path, catalog: &Catalog) -> anyhow::Result<()> {
    let json = serde_json::to_string(catalog).context("serializing IPTV cache")?;
    crate::library::write_atomically(path, json.as_bytes())
}

/// Fetches text from an `http(s)://` URL through [`guard`] with a byte cap,
/// following redirects and checking each. `allow_local` is for an address the
/// viewer typed, which may be a tuner or proxy at home.
///
/// # Errors
/// Returns an error if the URL is invalid, blocked by SSRF rules, fails HTTP, or
/// exceeds `max_bytes`.
pub async fn fetch_text_guarded(
    url: &str,
    max_bytes: usize,
    allow_local: bool,
) -> anyhow::Result<String> {
    let bytes = fetch_bytes_guarded(url, max_bytes, allow_local).await?;
    // Some playlists are in an older encoding; a few odd letters beat no channels.
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// As [`fetch_text_guarded`], for what may not be text.
async fn fetch_bytes_guarded(
    url: &str,
    max_bytes: usize,
    allow_local: bool,
) -> anyhow::Result<Vec<u8>> {
    let mut parsed = reqwest::Url::parse(url).with_context(|| format!("invalid URL: {url}"))?;
    let mut redirects = 0;
    let mut response = loop {
        let client = guard::client_for(&parsed, allow_local)
            .await
            .map_err(|e| anyhow::anyhow!("blocked URL {url}: {e}"))?;
        let response = client
            .get(parsed.clone())
            .send()
            .await
            .with_context(|| format!("fetching {url}"))?;
        if !response.status().is_redirection() {
            break response;
        }
        redirects += 1;
        anyhow::ensure!(redirects <= MAX_REDIRECTS, "too many redirects from {url}");
        parsed = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|to| to.to_str().ok())
            .and_then(|to| parsed.join(to).ok())
            .with_context(|| format!("a redirect without a destination from {url}"))?;
    };
    if !response.status().is_success() {
        anyhow::bail!("HTTP {} from {url}", response.status().as_u16());
    }
    if let Some(len) = response.content_length()
        && usize::try_from(len).is_ok_and(|n| n > max_bytes)
    {
        anyhow::bail!("response from {url} exceeds {max_bytes} bytes");
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .with_context(|| format!("reading {url}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            anyhow::bail!("response from {url} exceeds {max_bytes} bytes");
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Fetches and merges all configured `sources` into a [`Catalog`], returning
/// per-source errors alongside the merged channels.
pub async fn fetch_catalog(
    sources: &[IptvSource],
    include_nsfw: bool,
) -> (Catalog, Vec<(String, String)>) {
    let mut channels = Vec::new();
    let mut guides = Vec::new();
    let mut failures = Vec::new();
    for source in sources {
        match fetch_one(source, include_nsfw).await {
            Ok((list, named)) => {
                channels.extend(list);
                guides.extend(named);
            }
            Err(e) => failures.push((source.label().to_owned(), format!("{e:#}"))),
        }
    }
    channels.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    let catalog = Catalog {
        fetched_at: now_secs(),
        include_nsfw,
        channels,
        guides,
    };
    (catalog, failures)
}

/// A source's channels, and the TV guides it names.
async fn fetch_one(
    source: &IptvSource,
    include_nsfw: bool,
) -> anyhow::Result<(Vec<Channel>, Vec<String>)> {
    match source {
        IptvSource::IptvOrg => Ok((fetch_iptv_org(include_nsfw).await?, Vec::new())),
        IptvSource::M3u { name, location } => fetch_m3u(name, location).await,
    }
}

async fn fetch_iptv_org(include_nsfw: bool) -> anyhow::Result<Vec<Channel>> {
    let base = iptv_org::BASE_URL;
    let channels_url = format!("{base}/channels.json");
    let streams_url = format!("{base}/streams.json");
    let logos_url = format!("{base}/logos.json");
    let countries_url = format!("{base}/countries.json");
    let (channels_json, streams_json, logos_json, countries_json) = tokio::try_join!(
        fetch_text_guarded(&channels_url, MAX_CATALOG_BYTES, false),
        fetch_text_guarded(&streams_url, MAX_CATALOG_BYTES, false),
        fetch_text_guarded(&logos_url, MAX_CATALOG_BYTES, false),
        fetch_text_guarded(&countries_url, MAX_CATALOG_BYTES, false),
    )?;
    let channels: Vec<iptv_org::RawChannel> =
        serde_json::from_str(&channels_json).context("parsing iptv-org channels.json")?;
    let streams: Vec<iptv_org::RawStream> =
        serde_json::from_str(&streams_json).context("parsing iptv-org streams.json")?;
    let logos: Vec<iptv_org::RawLogo> =
        serde_json::from_str(&logos_json).context("parsing iptv-org logos.json")?;
    let countries: Vec<iptv_org::RawCountry> =
        serde_json::from_str(&countries_json).context("parsing iptv-org countries.json")?;

    let joined = iptv_org::join_catalog(channels, streams, logos, countries, include_nsfw);
    Ok(joined
        .into_iter()
        .map(|c| Channel {
            id: c.id,
            name: c.name,
            country_code: c.country_code,
            country_name: c.country_name,
            categories: c.categories,
            logo: c.logo,
            streams: c
                .streams
                .into_iter()
                .map(|s| StreamFeed {
                    url: s.url,
                    quality: s.quality,
                    referrer: s.referrer,
                    user_agent: s.user_agent,
                })
                .collect(),
            source: PUBLIC_SOURCE.to_owned(),
        })
        .collect())
}

async fn fetch_m3u(name: &str, location: &str) -> anyhow::Result<(Vec<Channel>, Vec<String>)> {
    let loc = location.trim();
    let text = if loc.starts_with("http://") || loc.starts_with("https://") {
        fetch_text_guarded(loc, MAX_CATALOG_BYTES, true).await?
    } else {
        let bytes = tokio::fs::read(loc)
            .await
            .with_context(|| format!("reading M3U file {loc}"))?;
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let source_label = if name.trim().is_empty() {
        loc.to_owned()
    } else {
        name.trim().to_owned()
    };
    Ok((
        channels_from_m3u(&m3u::parse(&text), &source_label),
        m3u::guides(&text),
    ))
}

/// Groups parsed M3U entries into [`Channel`]s, keeping multiple URLs for the same
/// channel id/name as fallback streams.
#[must_use]
pub fn channels_from_m3u(entries: &[m3u::M3uEntry], source_label: &str) -> Vec<Channel> {
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Channel> = Vec::new();
    for entry in entries {
        let id = if entry.id.trim().is_empty() {
            format!("m3u:{}", entry.name.to_ascii_lowercase())
        } else {
            entry.id.trim().to_owned()
        };
        let feed = StreamFeed {
            url: entry.url.clone(),
            quality: None,
            referrer: entry.referrer.clone(),
            user_agent: entry.user_agent.clone(),
        };
        if let Some(&idx) = by_key.get(&id) {
            if !out[idx].streams.iter().any(|s| s.url == feed.url) {
                out[idx].streams.push(feed);
            }
            continue;
        }
        let categories = if entry.group.trim().is_empty() {
            Vec::new()
        } else {
            vec![entry.group.trim().to_owned()]
        };
        by_key.insert(id.clone(), out.len());
        out.push(Channel {
            id,
            name: entry.name.clone(),
            country_code: String::new(),
            country_name: String::new(),
            categories,
            logo: entry.logo.clone(),
            streams: vec![feed],
            source: source_label.to_owned(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_playlist_at_home_loads_through_a_redirect() -> anyhow::Result<()> {
        use axum::http::StatusCode;
        use axum::routing::get;
        let list = b"#EXTM3U url-tvg=\"http://192.168.1.9/guide.xml\"\n#EXTINF:-1,Caf\xe9 TV\nhttp://192.168.1.9/1.ts\n".to_vec();
        let app = axum::Router::new()
            .route(
                "/short",
                get(|| async { (StatusCode::FOUND, [("location", "/list.m3u")]) }),
            )
            .route("/list.m3u", get(move || async move { list }))
            .route(
                "/loop",
                get(|| async { (StatusCode::FOUND, [("location", "/loop")]) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move { axum::serve(listener, app).await });

        let (channels, guides) = fetch_m3u("Home", &format!("{base}/short")).await?;
        assert_eq!(guides, ["http://192.168.1.9/guide.xml"]);
        assert_eq!(channels.len(), 1);
        assert!(channels[0].name.ends_with("TV"));
        assert!(!channels[0].may_probe(), "a playlist of their own");
        assert!(fetch_m3u("", &format!("{base}/loop")).await.is_err());
        assert!(
            fetch_text_guarded(&format!("{base}/short"), 100, false)
                .await
                .is_err(),
            "the public directory never leads home"
        );
        Ok(())
    }

    #[test]
    fn groups_m3u_entries_into_channels_with_fallbacks() {
        let entries = vec![
            m3u::M3uEntry {
                id: "news.uk".to_owned(),
                name: "UK News".to_owned(),
                logo: Some("https://example.com/logo.png".to_owned()),
                group: "News".to_owned(),
                url: "https://cdn1.example.com/live.m3u8".to_owned(),
                referrer: None,
                user_agent: None,
            },
            m3u::M3uEntry {
                id: "news.uk".to_owned(),
                name: "UK News".to_owned(),
                logo: None,
                group: "News".to_owned(),
                url: "https://cdn2.example.com/live.m3u8".to_owned(),
                referrer: Some("https://ref.example.com".to_owned()),
                user_agent: None,
            },
        ];
        let channels = channels_from_m3u(&entries, "My Playlist");
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].streams.len(), 2);
        assert_eq!(channels[0].source, "My Playlist");
    }

    #[test]
    fn cache_round_trips_and_checks_ttl() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("iptv_cache.json");
        let catalog = Catalog {
            fetched_at: 1_000,
            include_nsfw: false,
            channels: vec![Channel {
                id: "ch1".to_owned(),
                name: "One".to_owned(),
                streams: vec![StreamFeed {
                    url: "https://example.com/1.m3u8".to_owned(),
                    ..StreamFeed::default()
                }],
                ..Channel::default()
            }],
            guides: Vec::new(),
        };
        save_cache(&path, &catalog)?;
        let loaded = load_cache(&path).context("missing cache")?;
        assert_eq!(loaded, catalog);
        assert!(cache_fresh(&loaded, 1_000 + CACHE_TTL_SECS - 1, false));
        assert!(!cache_fresh(&loaded, 1_000 + CACHE_TTL_SECS, false));
        assert!(!cache_fresh(&loaded, 1_500, true));
        Ok(())
    }
}
