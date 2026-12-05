//! Stream URL liveness probing and TTL-backed status cache.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::indexer::guard;

/// How long a stream's live/offline probe status remains cached (24 hours).
pub const TTL_SECS: u64 = 24 * 3600;

/// Per-request timeout when probing a stream URL.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Maximum number of concurrent stream probes in [`probe_feeds`].
pub const MAX_CONCURRENT_PROBES: usize = 8;

/// Maximum number of HTTP redirects followed while probing a stream URL.
pub const MAX_REDIRECTS: usize = 3;

/// Persistent TTL cache of stream URLs recently probed as live or offline.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LivenessStore {
    /// Map of stream URL to Unix timestamp until which it is considered offline.
    pub offline_until: HashMap<String, u64>,
    /// Map of stream URL to Unix timestamp until which it is considered live.
    pub live_until: HashMap<String, u64>,
}

impl LivenessStore {
    /// Returns `true` if `url` is currently marked offline at timestamp `now`.
    #[must_use]
    pub fn is_offline(&self, url: &str, now: u64) -> bool {
        self.offline_until
            .get(url)
            .is_some_and(|&until| until > now)
    }

    /// Returns `true` if `url` is currently marked live at timestamp `now`.
    #[must_use]
    pub fn is_live(&self, url: &str, now: u64) -> bool {
        self.live_until.get(url).is_some_and(|&until| until > now)
    }

    /// Marks `url` as offline for [`TTL_SECS`] from `now`, removing any live entry.
    pub fn mark_offline(&mut self, url: &str, now: u64) {
        self.live_until.remove(url);
        self.offline_until
            .insert(url.to_owned(), now.saturating_add(TTL_SECS));
    }

    /// Marks `url` as live for [`TTL_SECS`] from `now`, removing any offline entry.
    pub fn mark_live(&mut self, url: &str, now: u64) {
        self.offline_until.remove(url);
        self.live_until
            .insert(url.to_owned(), now.saturating_add(TTL_SECS));
    }

    /// Clears all cached offline entries.
    pub fn clear_offline(&mut self) {
        self.offline_until.clear();
    }

    /// Removes all entries whose expiration timestamp is at or before `now`.
    pub fn prune(&mut self, now: u64) {
        self.offline_until.retain(|_, &mut until| until > now);
        self.live_until.retain(|_, &mut until| until > now);
    }

    /// Loads a [`LivenessStore`] from `path`, returning [`Self::default`] if missing or invalid.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes this [`LivenessStore`] atomically to `path`.
    ///
    /// # Errors
    /// Returns an error if serialization or atomic file writing fails.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let json = serde_json::to_string(self).context("serializing IPTV liveness store")?;
        crate::library::write_atomically(path, json.as_bytes())
    }
}

/// Probes whether a public stream `url` is reachable and returns a live status.
pub async fn probe_url(url: &str, referrer: Option<&str>, user_agent: Option<&str>) -> bool {
    probe_url_inner(url, referrer, user_agent, false).await
}

fn build_probe_request(
    client: &reqwest::Client,
    method: Method,
    url: &reqwest::Url,
    referrer: Option<&str>,
    user_agent: Option<&str>,
) -> reqwest::RequestBuilder {
    let mut req = client.request(method, url.clone());
    if let Some(referer) = referrer.filter(|r| !r.is_empty()) {
        req = req.header(reqwest::header::REFERER, referer);
    }
    if let Some(ua) = user_agent.filter(|u| !u.is_empty()) {
        req = req.header(reqwest::header::USER_AGENT, ua);
    }
    req
}

async fn probe_url_inner(
    url: &str,
    referrer: Option<&str>,
    user_agent: Option<&str>,
    allow_local: bool,
) -> bool {
    let mut current = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let Ok(parsed) = reqwest::Url::parse(&current) else {
            return false;
        };
        let Ok(addrs) = guard::check(&parsed, allow_local).await else {
            return false;
        };
        let Ok(client) = guard::pinned_client(&parsed, &addrs) else {
            return false;
        };

        let head_req = build_probe_request(&client, Method::HEAD, &parsed, referrer, user_agent);
        let Ok(Ok(resp)) = tokio::time::timeout(PROBE_TIMEOUT, head_req.send()).await else {
            return false;
        };
        let status = resp.status();

        if status.is_redirection() {
            let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return false;
            };
            let Ok(next) = parsed.join(loc) else {
                return false;
            };
            current = next.into();
            continue;
        }

        let is_m3u8 = parsed.path().to_ascii_lowercase().ends_with(".m3u8");
        let should_fallback_get = status == StatusCode::METHOD_NOT_ALLOWED
            || status == StatusCode::NOT_IMPLEMENTED
            || status == StatusCode::BAD_REQUEST
            || (is_m3u8
                && !status.is_success()
                && status != StatusCode::FORBIDDEN
                && status != StatusCode::NOT_FOUND);

        drop(resp);

        if should_fallback_get {
            let get_req = build_probe_request(&client, Method::GET, &parsed, referrer, user_agent)
                .header(reqwest::header::RANGE, "bytes=0-1023");
            let Ok(Ok(get_resp)) = tokio::time::timeout(PROBE_TIMEOUT, get_req.send()).await else {
                return false;
            };
            let get_status = get_resp.status();
            drop(get_resp);
            return get_status.is_success() || get_status == StatusCode::PARTIAL_CONTENT;
        }

        return status.is_success() || status == StatusCode::PARTIAL_CONTENT;
    }
    false
}

/// Probes `(url, referrer, user_agent)` tuples concurrently up to [`MAX_CONCURRENT_PROBES`].
pub async fn probe_feeds(
    feeds: Vec<(String, Option<String>, Option<String>)>,
) -> Vec<(String, bool)> {
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_PROBES));
    let mut set = JoinSet::new();
    for (url, referrer, user_agent) in feeds {
        let permit_sem = Arc::clone(&semaphore);
        set.spawn(async move {
            let Ok(permit) = permit_sem.acquire_owned().await else {
                return (url, false);
            };
            let ok = probe_url(&url, referrer.as_deref(), user_agent.as_deref()).await;
            drop(permit);
            (url, ok)
        });
    }
    let mut results = Vec::with_capacity(set.len());
    while let Some(res) = set.join_next().await {
        if let Ok(pair) = res {
            results.push(pair);
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liveness_store_ttl_and_prune() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("liveness.json");

        assert_eq!(LivenessStore::load(&path), LivenessStore::default());

        let mut store = LivenessStore::default();
        let now = 1_000;
        let live_url = "https://example.com/live.m3u8";
        let dead_url = "https://example.com/dead.m3u8";

        store.mark_live(live_url, now);
        assert!(store.is_live(live_url, now));
        assert!(store.is_live(live_url, now + TTL_SECS - 1));
        assert!(!store.is_live(live_url, now + TTL_SECS));
        assert!(!store.is_offline(live_url, now));

        store.mark_offline(live_url, now + 10);
        assert!(!store.is_live(live_url, now + 10));
        assert!(store.is_offline(live_url, now + 10));

        store.mark_live(live_url, now + 20);
        assert!(store.is_live(live_url, now + 20));
        assert!(!store.is_offline(live_url, now + 20));

        store.mark_offline(dead_url, now);
        store.save(&path)?;
        let loaded = LivenessStore::load(&path);
        assert_eq!(loaded, store);

        let mut pruned = loaded;
        pruned.prune(now + TTL_SECS);
        assert!(!pruned.is_offline(dead_url, now));
        assert!(pruned.offline_until.is_empty());
        assert!(pruned.is_live(live_url, now + TTL_SECS));

        pruned.mark_offline(dead_url, now + 50);
        assert!(!pruned.offline_until.is_empty());
        pruned.clear_offline();
        assert!(pruned.offline_until.is_empty());

        Ok(())
    }

    #[tokio::test]
    async fn probe_follows_up_to_three_redirects_and_handles_head_fallback() -> anyhow::Result<()> {
        use axum::Router;
        use axum::http::{HeaderMap, StatusCode, header};
        use axum::routing::{get, head};

        let app = Router::new()
            .route(
                "/r1",
                get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/r2")]) }),
            )
            .route(
                "/r2",
                get(|| async { (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, "/r3")]) }),
            )
            .route(
                "/r3",
                get(|| async { (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, "/ok")]) }),
            )
            .route("/ok", get(|| async { (StatusCode::OK, "ok") }))
            .route(
                "/too-many",
                get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/r1")]) }),
            )
            .route(
                "/head-405",
                head(|| async { StatusCode::METHOD_NOT_ALLOWED }).get(
                    |headers: HeaderMap| async move {
                        let has_range = headers.get(header::RANGE).and_then(|v| v.to_str().ok())
                            == Some("bytes=0-1023");
                        if has_range {
                            (StatusCode::PARTIAL_CONTENT, "data")
                        } else {
                            (StatusCode::BAD_REQUEST, "missing range")
                        }
                    },
                ),
            )
            .route(
                "/live.m3u8",
                head(|| async { StatusCode::INTERNAL_SERVER_ERROR })
                    .get(|| async { (StatusCode::OK, "#EXTM3U\n") }),
            )
            .route(
                "/dead.m3u8",
                head(|| async { StatusCode::NOT_FOUND }).get(|| async { StatusCode::OK }),
            )
            .route(
                "/forbidden.m3u8",
                head(|| async { StatusCode::FORBIDDEN }).get(|| async { StatusCode::OK }),
            )
            .route(
                "/headers",
                get(|headers: HeaderMap| async move {
                    let ref_ok = headers.get(header::REFERER).and_then(|v| v.to_str().ok())
                        == Some("https://ref.example.com/");
                    let ua_ok = headers
                        .get(header::USER_AGENT)
                        .and_then(|v| v.to_str().ok())
                        == Some("CustomUA/1.0");
                    if ref_ok && ua_ok {
                        StatusCode::OK
                    } else {
                        StatusCode::BAD_REQUEST
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base = format!("http://{addr}");
        assert!(probe_url_inner(&format!("{base}/r1"), None, None, true).await);
        assert!(!probe_url_inner(&format!("{base}/too-many"), None, None, true).await);
        assert!(probe_url_inner(&format!("{base}/head-405"), None, None, true).await);
        assert!(probe_url_inner(&format!("{base}/live.m3u8"), None, None, true).await);
        assert!(!probe_url_inner(&format!("{base}/dead.m3u8"), None, None, true).await);
        assert!(!probe_url_inner(&format!("{base}/forbidden.m3u8"), None, None, true).await);
        assert!(
            probe_url_inner(
                &format!("{base}/headers"),
                Some("https://ref.example.com/"),
                Some("CustomUA/1.0"),
                true,
            )
            .await
        );
        // Public probe_url blocks local addresses.
        assert!(!probe_url(&format!("{base}/ok"), None, None).await);

        Ok(())
    }
}
