//! Trakt Device OAuth, scrobble, and two-way sync (`B2`).

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;
use serde_json::json;

use super::TrackerProgress;
use crate::library::TitleKind;

const TRAKT_API: &str = "https://api.trakt.tv";

/// Resolves Trakt `client_id` from user override or `SAJILO_TRAKT_CLIENT_ID`.
#[must_use]
pub fn client_id(override_id: &str) -> Option<String> {
    let trimmed = override_id.trim();
    if !trimmed.is_empty() {
        return Some(trimmed.to_owned());
    }
    option_env!("SAJILO_TRAKT_CLIENT_ID")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Resolves Trakt `client_secret` from user override or `SAJILO_TRAKT_CLIENT_SECRET`.
#[must_use]
pub fn client_secret(override_secret: &str) -> String {
    let trimmed = override_secret.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    option_env!("SAJILO_TRAKT_CLIENT_SECRET")
        .map(str::trim)
        .unwrap_or("")
        .to_owned()
}

/// Device code returned by `POST /oauth/device/code`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct TraktDeviceCode {
    /// Device code used when polling `/oauth/device/token`.
    pub device_code: String,
    /// Short code the user enters at `verification_url`.
    pub user_code: String,
    /// URL to open (`https://trakt.tv/activate`).
    pub verification_url: String,
    /// Seconds until the code expires.
    pub expires_in: u64,
    /// Minimum polling interval in seconds.
    pub interval: u64,
}

/// Token payload returned by `POST /oauth/device/token`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct TraktToken {
    /// Bearer access token.
    pub access_token: String,
    /// Refresh token.
    pub refresh_token: String,
    /// Lifetime in seconds.
    pub expires_in: u64,
    /// Creation Unix timestamp.
    pub created_at: u64,
}

/// Account limits returned by `GET /users/settings`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TraktLimits {
    /// Watchlist item cap (250 on free accounts in 2026).
    pub watchlist_limit: u32,
    /// Collection / library item cap (100 on free accounts in 2026).
    pub collection_limit: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UsersSettingsResponse {
    limits: Option<UsersLimitsRaw>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UsersLimitsRaw {
    watchlist: Option<LimitCount>,
    collection: Option<LimitCount>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LimitCount {
    item_count: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TraktActivities {
    all: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TraktHistoryItem {
    watched_at: String,
    #[serde(rename = "type")]
    kind: String,
    movie: Option<TraktMediaWrap>,
    show: Option<TraktMediaWrap>,
    episode: Option<TraktEpWrap>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TraktPlaybackItem {
    progress: f64,
    paused_at: String,
    #[serde(rename = "type")]
    kind: String,
    movie: Option<TraktMediaWrap>,
    show: Option<TraktMediaWrap>,
    episode: Option<TraktEpWrap>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TraktMediaWrap {
    ids: TraktIds,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TraktIds {
    tmdb: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TraktEpWrap {
    season: u32,
    number: u32,
}

/// Parses `GET /users/settings` JSON into [`TraktLimits`].
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_limits_json(json: &str) -> anyhow::Result<TraktLimits> {
    let raw: UsersSettingsResponse =
        serde_json::from_str(json).context("parsing Trakt user settings")?;
    let limits = raw.limits.unwrap_or_default();
    Ok(TraktLimits {
        watchlist_limit: limits.watchlist.map_or(250, |l| l.item_count),
        collection_limit: limits.collection.map_or(100, |l| l.item_count),
    })
}

/// Parses `GET /sync/history` JSON into [`TrackerProgress`] records.
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_history_json(json: &str) -> anyhow::Result<Vec<TrackerProgress>> {
    let items: Vec<TraktHistoryItem> =
        serde_json::from_str(json).context("parsing Trakt history")?;
    let mut out = Vec::new();
    for item in items {
        let updated_at = crate::stremio_import::parse_last_watched_secs(Some(&item.watched_at));
        match item.kind.as_str() {
            "movie" => {
                if let Some(tmdb) = item.movie.and_then(|m| m.ids.tmdb) {
                    out.push(TrackerProgress {
                        tmdb_id: tmdb,
                        kind: TitleKind::Movie,
                        season: None,
                        episode: None,
                        watched: true,
                        position_secs: 0.0,
                        duration_secs: 0.0,
                        updated_at,
                    });
                }
            }
            "episode" => {
                if let (Some(tmdb), Some(ep)) = (item.show.and_then(|s| s.ids.tmdb), item.episode) {
                    out.push(TrackerProgress {
                        tmdb_id: tmdb,
                        kind: TitleKind::Series,
                        season: Some(ep.season),
                        episode: Some(ep.number),
                        watched: true,
                        position_secs: 0.0,
                        duration_secs: 0.0,
                        updated_at,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Parses `GET /sync/playback` JSON into [`TrackerProgress`] resume records.
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_playback_json(json: &str) -> anyhow::Result<Vec<TrackerProgress>> {
    let items: Vec<TraktPlaybackItem> =
        serde_json::from_str(json).context("parsing Trakt playback")?;
    let mut out = Vec::new();
    for item in items {
        let updated_at = crate::stremio_import::parse_last_watched_secs(Some(&item.paused_at));
        let frac = (item.progress / 100.0).clamp(0.0, 1.0);
        match item.kind.as_str() {
            "movie" => {
                if let Some(tmdb) = item.movie.and_then(|m| m.ids.tmdb) {
                    out.push(TrackerProgress {
                        tmdb_id: tmdb,
                        kind: TitleKind::Movie,
                        season: None,
                        episode: None,
                        watched: false,
                        position_secs: frac,
                        duration_secs: 1.0,
                        updated_at,
                    });
                }
            }
            "episode" => {
                if let (Some(tmdb), Some(ep)) = (item.show.and_then(|s| s.ids.tmdb), item.episode) {
                    out.push(TrackerProgress {
                        tmdb_id: tmdb,
                        kind: TitleKind::Series,
                        season: Some(ep.season),
                        episode: Some(ep.number),
                        watched: false,
                        position_secs: frac,
                        duration_secs: 1.0,
                        updated_at,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn http() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building Trakt HTTP client")
}

/// Formats calm user-facing errors for Trakt `420` (account limit) and `429` (`Retry-After`).
fn check_trakt_status(resp: &reqwest::Response) -> anyhow::Result<()> {
    let status = resp.status();
    if status.as_u16() == 420 {
        anyhow::bail!(
            "Trakt free-account item limit reached (HTTP 420); older items were not overwritten"
        );
    }
    if status.as_u16() == 429 {
        let retry = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("60");
        anyhow::bail!("Trakt asked Sajilo to slow down; try again in {retry}s");
    }
    if !status.is_success() {
        anyhow::bail!("Trakt returned HTTP {status}");
    }
    Ok(())
}

/// Starts Trakt device OAuth (`POST /oauth/device/code`).
///
/// # Errors
/// Fails when Trakt rejects the client id or the network fails.
pub async fn start_device_code(cid: &str) -> anyhow::Result<TraktDeviceCode> {
    let resp = http()?
        .post(format!("{TRAKT_API}/oauth/device/code"))
        .header("trakt-api-version", "2")
        .header("trakt-api-key", cid)
        .json(&json!({ "client_id": cid }))
        .send()
        .await
        .context("contacting Trakt")?;
    check_trakt_status(&resp)?;
    resp.json().await.context("parsing Trakt device code")
}

/// Polls `POST /oauth/device/token` once; returns `Ok(None)` while waiting for
/// the user to authorize.
///
/// # Errors
/// Fails when the code expired or was denied.
pub async fn poll_device_token(
    cid: &str,
    secret: &str,
    device_code: &str,
) -> anyhow::Result<Option<TraktToken>> {
    let resp = http()?
        .post(format!("{TRAKT_API}/oauth/device/token"))
        .header("trakt-api-version", "2")
        .header("trakt-api-key", cid)
        .json(&json!({
            "code": device_code,
            "client_id": cid,
            "client_secret": secret,
        }))
        .send()
        .await
        .context("polling Trakt token")?;
    if resp.status().as_u16() == 400 {
        return Ok(None);
    }
    check_trakt_status(&resp)?;
    let tok: TraktToken = resp.json().await.context("parsing Trakt token")?;
    Ok(Some(tok))
}

/// Syncs Trakt history + playback if `/sync/last_activities` changed, respecting
/// `/users/settings` dynamic account caps and HTTP 420 / 429 limits.
///
/// # Errors
/// Fails when Trakt rejects the token or hits a rate/account limit.
pub async fn sync_if_changed(
    cid: &str,
    token: &str,
    last_activity: &str,
) -> anyhow::Result<Option<(String, TraktLimits, Vec<TrackerProgress>)>> {
    let client = http()?;
    let act_resp = client
        .get(format!("{TRAKT_API}/sync/last_activities"))
        .header("trakt-api-version", "2")
        .header("trakt-api-key", cid)
        .bearer_auth(token)
        .send()
        .await
        .context("checking Trakt activities")?;
    check_trakt_status(&act_resp)?;
    let activities: TraktActivities = act_resp.json().await.context("parsing Trakt activities")?;
    if !last_activity.is_empty() && activities.all == last_activity {
        return Ok(None);
    }

    let settings_resp = client
        .get(format!("{TRAKT_API}/users/settings"))
        .header("trakt-api-version", "2")
        .header("trakt-api-key", cid)
        .bearer_auth(token)
        .send()
        .await
        .context("fetching Trakt limits")?;
    check_trakt_status(&settings_resp)?;
    let limits = parse_limits_json(&settings_resp.text().await?)?;

    let hist_resp = client
        .get(format!("{TRAKT_API}/sync/history?limit=100"))
        .header("trakt-api-version", "2")
        .header("trakt-api-key", cid)
        .bearer_auth(token)
        .send()
        .await
        .context("fetching Trakt history")?;
    check_trakt_status(&hist_resp)?;
    let mut items = parse_history_json(&hist_resp.text().await?)?;

    let pb_resp = client
        .get(format!("{TRAKT_API}/sync/playback"))
        .header("trakt-api-version", "2")
        .header("trakt-api-key", cid)
        .bearer_auth(token)
        .send()
        .await
        .context("fetching Trakt playback")?;
    check_trakt_status(&pb_resp)?;
    items.extend(parse_playback_json(&pb_resp.text().await?)?);

    Ok(Some((activities.all, limits, items)))
}

/// Scrobbles `start`, `pause`, or `stop` to Trakt.
///
/// # Errors
/// Fails when Trakt rejects the scrobble or hits HTTP 420 / 429.
pub async fn scrobble(
    cid: &str,
    token: &str,
    action: &str,
    tmdb_id: u64,
    kind: TitleKind,
    season_ep: Option<(u32, u32)>,
    progress_pct: f64,
) -> anyhow::Result<()> {
    let body = match (kind, season_ep) {
        (TitleKind::Series, Some((s, e))) => json!({
            "show": { "ids": { "tmdb": tmdb_id } },
            "episode": { "season": s, "number": e },
            "progress": progress_pct.clamp(0.0, 100.0),
        }),
        _ => json!({
            "movie": { "ids": { "tmdb": tmdb_id } },
            "progress": progress_pct.clamp(0.0, 100.0),
        }),
    };
    let resp = http()?
        .post(format!("{TRAKT_API}/scrobble/{action}"))
        .header("trakt-api-version", "2")
        .header("trakt-api-key", cid)
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .context("scrobbling to Trakt")?;
    check_trakt_status(&resp)
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_trakt_limits_history_and_playback() {
        let limits = parse_limits_json(
            r#"{"limits":{"watchlist":{"item_count":250},"collection":{"item_count":100}}}"#,
        )
        .expect("parse limits");
        assert_eq!(limits.watchlist_limit, 250);
        assert_eq!(limits.collection_limit, 100);

        let hist = parse_history_json(
            r#"[
                {"watched_at":"2025-05-01T10:00:00Z","type":"movie","movie":{"ids":{"tmdb":27205}}},
                {"watched_at":"2025-05-02T12:00:00Z","type":"episode","show":{"ids":{"tmdb":1399}},"episode":{"season":1,"number":3}}
            ]"#,
        )
        .expect("parse history");
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0].tmdb_id, 27205);
        assert!(hist[0].watched);
        assert_eq!(hist[1].season, Some(1));
        assert_eq!(hist[1].episode, Some(3));

        let pb = parse_playback_json(
            r#"[{"progress":42.5,"paused_at":"2025-05-03T08:00:00Z","type":"movie","movie":{"ids":{"tmdb":603}}}]"#,
        )
        .expect("parse playback");
        assert_eq!(pb.len(), 1);
        assert!(!pb[0].watched);
        assert!((pb[0].position_secs - 0.425).abs() < 1e-4);
    }
}
