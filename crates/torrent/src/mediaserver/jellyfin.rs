//! Jellyfin and Emby HTTP API client and pure JSON parsers.

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;
use serde_json::json;

use super::{MediaServer, ServerKind};
use crate::library::TitleKind;

/// Jellyfin/Emby ticks per second (100-nanosecond intervals).
pub const TICKS_PER_SEC: u64 = 10_000_000;

/// Converts Jellyfin/Emby ticks to seconds.
#[must_use]
pub fn ticks_to_secs(ticks: u64) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "media durations fit in f64")]
    {
        ticks as f64 / TICKS_PER_SEC as f64
    }
}

/// Converts seconds to Jellyfin/Emby ticks.
#[must_use]
pub fn secs_to_ticks(secs: f64) -> u64 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped positive media duration"
    )]
    {
        (secs * 10_000_000.0_f64).round() as u64
    }
}

/// A movie or series item returned by `/Users/{uid}/Items`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerItem {
    /// Jellyfin/Emby item id.
    pub item_id: String,
    /// Display name.
    pub name: String,
    /// Production year, if known.
    pub year: Option<u16>,
    /// Movie or Series.
    pub kind: TitleKind,
    /// Canonical Sajilo title id (`tmdb:movie:123`, `tmdb:tv:456`, or `server:...`).
    pub title_id: String,
    /// `IMDb` id, if present.
    pub imdb_id: Option<String>,
    /// Playback position in seconds.
    pub position_secs: f64,
    /// Whether marked played on the server.
    pub played: bool,
}

/// One episode returned by `/Shows/{id}/Episodes`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerEpisode {
    /// Episode item id.
    pub item_id: String,
    /// Season number.
    pub season: u32,
    /// Episode number.
    pub episode: u32,
    /// Playback position in seconds.
    pub position_secs: f64,
    /// Whether marked played on the server.
    pub played: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AuthResponse {
    access_token: String,
    user: AuthUser,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AuthUser {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ItemsResponse {
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawItem {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(rename = "Type", default)]
    kind: String,
    production_year: Option<u16>,
    #[serde(default)]
    provider_ids: ProviderIds,
    #[serde(default)]
    user_data: UserData,
    index_number: Option<u32>,
    parent_index_number: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ProviderIds {
    tmdb: Option<String>,
    imdb: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UserData {
    #[serde(default)]
    played: bool,
    #[serde(default)]
    playback_position_ticks: u64,
}

/// Builds the `MediaBrowser` authorization header for Jellyfin/Emby.
#[must_use]
pub fn auth_header(token: Option<&str>) -> String {
    let base = format!(
        "MediaBrowser Client=\"Sajilo\", Device=\"Desktop\", DeviceId=\"sajilo-desktop\", Version=\"{}\"",
        env!("CARGO_PKG_VERSION")
    );
    token.map_or_else(|| base.clone(), |tok| format!("{base}, Token=\"{tok}\""))
}

/// Normalizes a server base URL by trimming trailing slashes.
#[must_use]
pub fn normalize_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_owned()
}

/// Builds the direct-play stream URL for `item_id` on `server`.
#[must_use]
pub fn direct_play_url(server: &MediaServer, item_id: &str) -> String {
    let base = normalize_url(&server.url);
    let prefix = server.kind.api_prefix();
    format!(
        "{base}{prefix}/Videos/{item_id}/stream?static=true&MediaSourceId={item_id}&api_key={}",
        server.token
    )
}

/// Parses `/Users/{uid}/Items` JSON into [`ServerItem`]s.
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_items_json(server_id: &str, json: &str) -> anyhow::Result<Vec<ServerItem>> {
    let resp: ItemsResponse = serde_json::from_str(json).context("parsing media server items")?;
    Ok(resp
        .items
        .into_iter()
        .filter_map(|raw| {
            let kind = match raw.kind.as_str() {
                "Movie" => TitleKind::Movie,
                "Series" => TitleKind::Series,
                _ => return None,
            };
            let title_id = raw
                .provider_ids
                .tmdb
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map_or_else(
                    || format!("server:{server_id}:{}", raw.id),
                    |tmdb| format!("tmdb:{}:{tmdb}", kind.tmdb()),
                );
            Some(ServerItem {
                item_id: raw.id,
                name: raw.name,
                year: raw.production_year,
                kind,
                title_id,
                imdb_id: raw.provider_ids.imdb,
                position_secs: ticks_to_secs(raw.user_data.playback_position_ticks),
                played: raw.user_data.played,
            })
        })
        .collect())
}

/// Parses `/Shows/{id}/Episodes` JSON into [`ServerEpisode`]s.
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_episodes_json(json: &str) -> anyhow::Result<Vec<ServerEpisode>> {
    let resp: ItemsResponse =
        serde_json::from_str(json).context("parsing media server episodes")?;
    Ok(resp
        .items
        .into_iter()
        .filter_map(|raw| {
            let season = raw.parent_index_number?;
            let episode = raw.index_number?;
            if season == 0 || episode == 0 {
                return None;
            }
            Some(ServerEpisode {
                item_id: raw.id,
                season,
                episode,
                position_secs: ticks_to_secs(raw.user_data.playback_position_ticks),
                played: raw.user_data.played,
            })
        })
        .collect())
}

fn client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building media server HTTP client")
}

/// Authenticates against a Jellyfin or Emby server and returns a [`MediaServer`]
/// holding the `AccessToken` (never the password).
///
/// # Errors
/// Fails when the server is unreachable or rejects the credentials.
pub async fn authenticate(
    kind: ServerKind,
    url: &str,
    username: &str,
    password: &str,
) -> anyhow::Result<MediaServer> {
    let base = normalize_url(url);
    anyhow::ensure!(
        base.starts_with("http://") || base.starts_with("https://"),
        "server URL must start with http:// or https://"
    );
    let prefix = kind.api_prefix();
    let endpoint = format!("{base}{prefix}/Users/AuthenticateByName");
    let resp: AuthResponse = client()?
        .post(&endpoint)
        .header("Authorization", auth_header(None))
        .json(&json!({
            "Username": username.trim(),
            "Pw": password,
        }))
        .send()
        .await
        .with_context(|| format!("connecting to {}", kind.name()))?
        .error_for_status()
        .with_context(|| format!("{} rejected username or password", kind.name()))?
        .json()
        .await
        .context("reading authentication response")?;

    let host = reqwest::Url::parse(&base)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| kind.name().to_owned());
    Ok(MediaServer {
        id: format!("{}:{base}", kind.name().to_ascii_lowercase()),
        kind,
        name: format!("{} ({host})", kind.name()),
        url: base,
        user_id: resp.user.id,
        token: resp.access_token,
    })
}

/// Lists all movies and series on `server`.
///
/// # Errors
/// Fails when the server request or JSON parsing fails.
pub async fn list_items(server: &MediaServer) -> anyhow::Result<Vec<ServerItem>> {
    let base = normalize_url(&server.url);
    let prefix = server.kind.api_prefix();
    let url = format!(
        "{base}{prefix}/Users/{}/Items?Recursive=true&IncludeItemTypes=Movie,Series&Fields=ProviderIds,Path,UserData",
        server.user_id
    );
    let text = client()?
        .get(&url)
        .header("Authorization", auth_header(Some(&server.token)))
        .header("X-Emby-Token", &server.token)
        .send()
        .await
        .context("fetching media server library")?
        .error_for_status()
        .context("media server rejected library request")?
        .text()
        .await
        .context("reading media server library")?;
    parse_items_json(&server.id, &text)
}

/// Lists episodes of `series_item_id` on `server`.
///
/// # Errors
/// Fails when the server request or JSON parsing fails.
pub async fn list_episodes(
    server: &MediaServer,
    series_item_id: &str,
) -> anyhow::Result<Vec<ServerEpisode>> {
    let base = normalize_url(&server.url);
    let prefix = server.kind.api_prefix();
    let url = format!(
        "{base}{prefix}/Shows/{series_item_id}/Episodes?UserId={}&Fields=ProviderIds,UserData",
        server.user_id
    );
    let text = client()?
        .get(&url)
        .header("Authorization", auth_header(Some(&server.token)))
        .header("X-Emby-Token", &server.token)
        .send()
        .await
        .context("fetching series episodes")?
        .error_for_status()
        .context("media server rejected episodes request")?
        .text()
        .await
        .context("reading series episodes")?;
    parse_episodes_json(&text)
}

/// Playback lifecycle event to report to Jellyfin/Emby.
#[derive(Debug, Clone, Copy)]
pub enum PlayState {
    /// Playback started.
    Started,
    /// Periodic progress update.
    Progress,
    /// Playback stopped.
    Stopped,
}

/// Reports playback progress to `server`.
///
/// # Errors
/// Fails when the HTTP request fails.
pub async fn report_progress(
    server: &MediaServer,
    item_id: &str,
    state: PlayState,
    position_secs: f64,
) -> anyhow::Result<()> {
    let base = normalize_url(&server.url);
    let prefix = server.kind.api_prefix();
    let path = match state {
        PlayState::Started => "/Sessions/Playing",
        PlayState::Progress => "/Sessions/Playing/Progress",
        PlayState::Stopped => "/Sessions/Playing/Stopped",
    };
    let url = format!("{base}{prefix}{path}");
    client()?
        .post(&url)
        .header("Authorization", auth_header(Some(&server.token)))
        .header("X-Emby-Token", &server.token)
        .json(&json!({
            "ItemId": item_id,
            "PositionTicks": secs_to_ticks(position_secs),
        }))
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn converts_ticks_and_seconds() {
        assert_eq!(secs_to_ticks(12.5), 125_000_000);
        assert!((ticks_to_secs(125_000_000) - 12.5).abs() < 1e-6);
        assert_eq!(secs_to_ticks(-1.0), 0);
    }

    #[test]
    fn parses_items_and_maps_tmdb_provider_ids() {
        let sample = r#"{
            "Items": [
                {
                    "Id": "item-1",
                    "Name": "Inception",
                    "Type": "Movie",
                    "ProductionYear": 2010,
                    "ProviderIds": { "Tmdb": "27205", "Imdb": "tt1375666" },
                    "UserData": { "Played": false, "PlaybackPositionTicks": 6000000000 }
                },
                {
                    "Id": "item-2",
                    "Name": "Home Video",
                    "Type": "Movie",
                    "ProviderIds": {},
                    "UserData": { "Played": true, "PlaybackPositionTicks": 0 }
                }
            ]
        }"#;
        let items = parse_items_json("jf1", sample).expect("parse items");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title_id, "tmdb:movie:27205");
        assert!((items[0].position_secs - 600.0).abs() < 1e-3);
        assert!(!items[0].played);
        assert_eq!(items[1].title_id, "server:jf1:item-2");
        assert!(items[1].played);
    }

    #[test]
    fn parses_episodes_json() {
        let sample = r#"{
            "Items": [
                {
                    "Id": "ep-1",
                    "Name": "Pilot",
                    "Type": "Episode",
                    "ParentIndexNumber": 1,
                    "IndexNumber": 1,
                    "UserData": { "Played": true, "PlaybackPositionTicks": 0 }
                }
            ]
        }"#;
        let eps = parse_episodes_json(sample).expect("parse episodes");
        assert_eq!(eps.len(), 1);
        assert_eq!(eps[0].season, 1);
        assert_eq!(eps[0].episode, 1);
        assert!(eps[0].played);
    }
}
