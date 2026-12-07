//! Simkl PIN OAuth and activity-gated two-way sync (`B3`).

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;

use super::TrackerProgress;
use crate::library::TitleKind;

const SIMKL_API: &str = "https://api.simkl.com";

/// Resolves the Simkl `client_id` from user override or `SAJILO_SIMKL_CLIENT_ID`.
#[must_use]
pub fn client_id(override_id: &str) -> Option<String> {
    let trimmed = override_id.trim();
    if !trimmed.is_empty() {
        return Some(trimmed.to_owned());
    }
    option_env!("SAJILO_SIMKL_CLIENT_ID")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// PIN code returned by `GET /oauth/pin`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct SimklPin {
    /// Short code the user enters at `verification_url`.
    pub user_code: String,
    /// URL to open (`https://simkl.com/pin`).
    pub verification_url: String,
    /// Seconds until the PIN expires.
    #[serde(default)]
    pub expires_in: u64,
    /// Minimum polling interval in seconds.
    #[serde(default)]
    pub interval: u64,
}

/// Poll response from `GET /oauth/pin/{user_code}`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct SimklPinStatus {
    /// `"OK"` once authorized, `"KO"` while pending.
    pub result: String,
    /// OAuth access token when `result == "OK"`.
    pub access_token: Option<String>,
}

/// Activity summary from `POST /sync/activities`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SimklActivities {
    /// Global last-activity timestamp string.
    pub all: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SimklAllItems {
    movies: Vec<SimklMediaEntry>,
    shows: Vec<SimklMediaEntry>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SimklMediaEntry {
    status: String,
    last_watched_at: Option<String>,
    movie: Option<SimklIdsWrap>,
    show: Option<SimklIdsWrap>,
    seasons: Vec<SimklSeason>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SimklIdsWrap {
    ids: SimklIds,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SimklIds {
    tmdb: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SimklSeason {
    number: u32,
    episodes: Vec<SimklEpisode>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SimklEpisode {
    number: u32,
}

/// Parses `GET /oauth/pin` JSON.
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_pin_json(json: &str) -> anyhow::Result<SimklPin> {
    serde_json::from_str(json).context("parsing Simkl PIN response")
}

/// Parses `POST /sync/all-items` JSON into [`TrackerProgress`] items.
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_all_items_json(json: &str) -> anyhow::Result<Vec<TrackerProgress>> {
    let raw: SimklAllItems = serde_json::from_str(json).context("parsing Simkl all-items")?;
    let mut out = Vec::new();
    for m in raw.movies {
        if let Some(tmdb) = m.movie.and_then(|w| w.ids.tmdb) {
            let watched = m.status.eq_ignore_ascii_case("completed");
            let updated_at =
                crate::stremio_import::parse_last_watched_secs(m.last_watched_at.as_deref());
            out.push(TrackerProgress {
                tmdb_id: tmdb,
                kind: TitleKind::Movie,
                season: None,
                episode: None,
                watched,
                position_secs: 0.0,
                duration_secs: 0.0,
                updated_at,
            });
        }
    }
    for s in raw.shows {
        if let Some(tmdb) = s.show.and_then(|w| w.ids.tmdb) {
            let updated_at =
                crate::stremio_import::parse_last_watched_secs(s.last_watched_at.as_deref());
            for season in s.seasons {
                for ep in season.episodes {
                    out.push(TrackerProgress {
                        tmdb_id: tmdb,
                        kind: TitleKind::Series,
                        season: Some(season.number),
                        episode: Some(ep.number),
                        watched: true,
                        position_secs: 0.0,
                        duration_secs: 0.0,
                        updated_at,
                    });
                }
            }
        }
    }
    Ok(out)
}

fn http() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building Simkl HTTP client")
}

/// Requests a new Simkl PIN for device sign-in.
///
/// # Errors
/// Fails when Simkl rejects the `client_id` or the network fails.
pub async fn start_pin(cid: &str) -> anyhow::Result<SimklPin> {
    let text = http()?
        .get(format!("{SIMKL_API}/oauth/pin"))
        .query(&[("client_id", cid)])
        .send()
        .await
        .context("contacting Simkl")?
        .error_for_status()
        .context("Simkl rejected PIN request")?
        .text()
        .await?;
    parse_pin_json(&text)
}

/// Polls `/oauth/pin/{user_code}` once; returns `Some(access_token)` when approved.
///
/// # Errors
/// Fails when the network request fails or returns an error status.
pub async fn poll_pin(cid: &str, user_code: &str) -> anyhow::Result<Option<String>> {
    let status: SimklPinStatus = http()?
        .get(format!("{SIMKL_API}/oauth/pin/{user_code}"))
        .query(&[("client_id", cid)])
        .send()
        .await
        .context("polling Simkl PIN")?
        .error_for_status()?
        .json()
        .await
        .context("parsing Simkl PIN status")?;
    Ok((status.result == "OK")
        .then_some(status.access_token)
        .flatten())
}

/// Mandatory ToS-compliant sync: ALWAYS checks `/sync/activities` first and
/// only calls `/sync/all-items` when `activities.all != last_activity`.
///
/// # Errors
/// Fails when Simkl rejects the token or returns an HTTP error.
pub async fn sync_if_changed(
    cid: &str,
    token: &str,
    last_activity: &str,
) -> anyhow::Result<Option<(String, Vec<TrackerProgress>)>> {
    let client = http()?;
    let activities: SimklActivities = client
        .post(format!("{SIMKL_API}/sync/activities"))
        .header("simkl-api-key", cid)
        .bearer_auth(token)
        .send()
        .await
        .context("checking Simkl activities")?
        .error_for_status()
        .context("Simkl turned the token down")?
        .json()
        .await
        .context("parsing Simkl activities")?;

    if !last_activity.is_empty() && activities.all == last_activity {
        return Ok(None);
    }

    let text = client
        .post(format!("{SIMKL_API}/sync/all-items/"))
        .header("simkl-api-key", cid)
        .bearer_auth(token)
        .query(&[("extended", "full")])
        .send()
        .await
        .context("fetching Simkl library")?
        .error_for_status()
        .context("Simkl rejected library sync")?
        .text()
        .await?;
    let items = parse_all_items_json(&text)?;
    Ok(Some((activities.all, items)))
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_simkl_pin_and_all_items() {
        let pin = parse_pin_json(
            r#"{"result":"OK","device_code":"d1","user_code":"ABCD1","verification_url":"https://simkl.com/pin","expires_in":900,"interval":5}"#,
        )
        .expect("parse pin");
        assert_eq!(pin.user_code, "ABCD1");
        assert_eq!(pin.verification_url, "https://simkl.com/pin");

        let items = parse_all_items_json(
            r#"{
                "movies": [
                    {
                        "status": "completed",
                        "last_watched_at": "2025-05-01T10:00:00Z",
                        "movie": { "ids": { "tmdb": 27205 } }
                    }
                ],
                "shows": [
                    {
                        "status": "watching",
                        "last_watched_at": "2025-05-02T12:00:00Z",
                        "show": { "ids": { "tmdb": 1399 } },
                        "seasons": [
                            { "number": 1, "episodes": [ { "number": 1 }, { "number": 2 } ] }
                        ]
                    }
                ]
            }"#,
        )
        .expect("parse items");
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].tmdb_id, 27205);
        assert!(items[0].watched);
        assert_eq!(items[1].season, Some(1));
        assert_eq!(items[2].episode, Some(2));
    }
}
