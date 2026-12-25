//! Jellyfin and Emby HTTP API client and pure JSON parsers.

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;
use serde_json::json;

use super::{MediaServer, PlayState, ServerEpisode, ServerItem, ServerKind, ServerVideo};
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
    run_time_ticks: Option<u64>,
    #[serde(default)]
    provider_ids: ProviderIds,
    #[serde(default)]
    user_data: UserData,
    index_number: Option<u32>,
    parent_index_number: Option<u32>,
    location_type: Option<String>,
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
    last_played_date: Option<String>,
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

impl RawItem {
    fn video(&self, server: &MediaServer) -> ServerVideo {
        ServerVideo {
            url: direct_play_url(server, &self.id),
            item_id: self.id.clone(),
            played: self.user_data.played,
            position_secs: ticks_to_secs(self.user_data.playback_position_ticks),
            duration_secs: ticks_to_secs(self.run_time_ticks.unwrap_or_default()),
            seen_at: crate::stremio_import::parse_last_watched_secs(
                self.user_data.last_played_date.as_deref(),
            ),
        }
    }
}

fn parse_items(server: &MediaServer, json: &str) -> anyhow::Result<Vec<ServerItem>> {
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
            let tmdb_id = raw
                .provider_ids
                .tmdb
                .as_deref()
                .and_then(|id| id.trim().parse::<u64>().ok());
            Some(ServerItem {
                title_id: tmdb_id.map_or_else(
                    || format!("server:{}:{}", server.id, raw.id),
                    |tmdb| format!("tmdb:{}:{tmdb}", kind.tmdb()),
                ),
                tmdb_id,
                kind,
                video: (kind == TitleKind::Movie).then(|| raw.video(server)),
                item_id: raw.id,
                name: raw.name,
                imdb_id: raw.provider_ids.imdb,
            })
        })
        .collect())
}

fn parse_episodes(server: &MediaServer, json: &str) -> anyhow::Result<Vec<ServerEpisode>> {
    let resp: ItemsResponse =
        serde_json::from_str(json).context("parsing media server episodes")?;
    Ok(resp
        .items
        .into_iter()
        // Jellyfin also lists episodes nobody has a file for.
        .filter(|raw| raw.location_type.as_deref() != Some("Virtual"))
        .filter_map(|raw| {
            let episode = raw.index_number.filter(|e| *e > 0)?;
            Some(ServerEpisode {
                season: raw.parent_index_number?,
                episode,
                video: raw.video(server),
            })
        })
        .collect())
}

fn client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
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
        .map_err(|e| match e.status().map(|s| s.as_u16()) {
            Some(400 | 401 | 403) => {
                anyhow::anyhow!("{} turned the username or password down", kind.name())
            }
            Some(404) => anyhow::anyhow!("no {} server answers at this address", kind.name()),
            _ => anyhow::Error::new(e).context(format!("{} had a problem", kind.name())),
        })?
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
        other_urls: Vec::new(),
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
    parse_items(server, &text)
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
    parse_episodes(server, &text)
}

/// Tells `server` where the viewer is in `item_id`.
///
/// # Errors
/// Fails when the server can't be reached or turns it down.
pub async fn report(
    server: &MediaServer,
    item_id: &str,
    state: PlayState,
    position_secs: f64,
) -> anyhow::Result<()> {
    let base = normalize_url(&server.url);
    let prefix = server.kind.api_prefix();
    let path = match state {
        PlayState::Started => "/Sessions/Playing".to_owned(),
        PlayState::Progress => "/Sessions/Playing/Progress".to_owned(),
        PlayState::Stopped => "/Sessions/Playing/Stopped".to_owned(),
        PlayState::Finished => format!("/Users/{}/PlayedItems/{item_id}", server.user_id),
    };
    client()?
        .post(format!("{base}{prefix}{path}"))
        .header("Authorization", auth_header(Some(&server.token)))
        .header("X-Emby-Token", &server.token)
        .json(&json!({
            "ItemId": item_id,
            "MediaSourceId": item_id,
            "PositionTicks": secs_to_ticks(position_secs),
        }))
        .send()
        .await
        .context("telling the media server where you are")?
        .error_for_status()?;
    Ok(())
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;
    use crate::endpoint::fake::Fake;

    #[test]
    fn converts_ticks_and_seconds() {
        assert_eq!(secs_to_ticks(12.5), 125_000_000);
        assert!((ticks_to_secs(125_000_000) - 12.5).abs() < 1e-6);
        assert_eq!(secs_to_ticks(-1.0), 0);
    }

    #[tokio::test]
    async fn signs_in_lists_and_reports() {
        let fake = Fake::start("https://jellyfin.test", |asked| {
            let line = &asked.line;
            if line.contains("AuthenticateByName") {
                if asked.body.contains("\"Pw\":\"right\"") {
                    return (200, json!({"AccessToken": "tok", "User": {"Id": "u1"}}));
                }
                return (401, json!({}));
            }
            if line.contains("/Users/u1/Items") {
                return (200, json!({"Items": [
                    {"Id": "m1", "Name": "Inception", "Type": "Movie", "RunTimeTicks": 88_800_000_000_u64,
                     "ProviderIds": {"Tmdb": "27205", "Imdb": "tt1375666"},
                     "UserData": {"Played": false, "PlaybackPositionTicks": 6_000_000_000_u64,
                        "LastPlayedDate": "2025-05-01T10:00:00.0000000Z"}},
                    {"Id": "m2", "Name": "Home Video", "Type": "Movie", "ProviderIds": {},
                     "UserData": {"Played": true}},
                    {"Id": "s1", "Name": "Dark", "Type": "Series", "ProviderIds": {"Tmdb": "70523"}}
                ]}));
            }
            if line.contains("/Shows/s1/Episodes") {
                return (200, json!({"Items": [
                    {"Id": "e1", "ParentIndexNumber": 1, "IndexNumber": 1, "UserData": {"Played": true}},
                    {"Id": "e0", "ParentIndexNumber": 0, "IndexNumber": 1},
                    {"Id": "e9", "ParentIndexNumber": 1, "IndexNumber": 9, "LocationType": "Virtual"}
                ]}));
            }
            (204, json!(""))
        })
        .await;
        let base = crate::endpoint::at("https://jellyfin.test");
        let wrong = authenticate(ServerKind::Jellyfin, &base, "ann", "wrong").await;
        assert!(wrong.expect_err("refused").to_string().contains("password"));
        let server = authenticate(ServerKind::Jellyfin, &format!("{base}/"), "ann", "right")
            .await
            .expect("signs in");
        assert_eq!(
            (server.user_id.as_str(), server.token.as_str()),
            ("u1", "tok")
        );

        let items = list_items(&server).await.expect("items");
        assert_eq!(items[0].title_id, "tmdb:movie:27205");
        let film = items[0].video.as_ref().expect("a film has a file");
        assert!((film.position_secs - 600.0).abs() < 1e-3);
        assert!((film.duration_secs - 8880.0).abs() < 1e-3);
        assert_eq!(film.seen_at, 1_746_093_600);
        assert!(items[1].title_id.starts_with("server:jellyfin:"));
        assert!(items[2].video.is_none());

        let episodes = list_episodes(&server, "s1").await.expect("episodes");
        let numbers: Vec<_> = episodes.iter().map(|e| (e.season, e.episode)).collect();
        assert_eq!(numbers, [(1, 1), (0, 1)]);

        report(&server, "m1", PlayState::Stopped, 700.0)
            .await
            .expect("stopped");
        report(&server, "m1", PlayState::Finished, 0.0)
            .await
            .expect("finished");
        let asked = fake.asked();
        let stopped = &asked[asked.len() - 2];
        assert_eq!(stopped.line, "POST /Sessions/Playing/Stopped");
        assert!(stopped.body.contains("7000000000"));
        assert!(fake.was_asked("POST /Users/u1/PlayedItems/m1"));
    }
}
