//! Plex Media Server client (`A3`): PIN OAuth, resource discovery, library
//! sync, direct play URLs, and `/:/timeline` + `/:/scrobble` reporting.

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;

use crate::library::TitleKind;

use super::{MediaServer, ServerKind};

const PLEX_TV: &str = "https://plex.tv";

/// Pending Plex.tv PIN auth session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlexPin {
    /// Numeric PIN id used for polling.
    pub id: u64,
    /// Short 4-character user code shown at `plex.tv/link`.
    pub code: String,
    /// Direct browser URL for signing in.
    pub auth_url: String,
}

/// A movie or series synced from Plex.
#[derive(Debug, Clone, PartialEq)]
pub struct PlexItem {
    /// Plex `ratingKey`.
    pub rating_key: String,
    /// Canonical title id (`tmdb:movie:...`, `tmdb:tv:...`, or `plex:...`).
    pub title_id: String,
    /// Film or series.
    pub kind: TitleKind,
    /// Display title.
    pub name: String,
    /// Optional `IMDb` id.
    pub imdb_id: Option<String>,
    /// Direct play part path (`/library/parts/.../file.mkv`) for movies.
    pub part_key: Option<String>,
    /// Whether the movie is watched.
    pub played: bool,
    /// Resume position in seconds.
    pub position_secs: f64,
}

/// One episode of a Plex series.
#[derive(Debug, Clone, PartialEq)]
pub struct PlexEpisode {
    /// Plex `ratingKey`.
    pub rating_key: String,
    /// Season number.
    pub season: u32,
    /// Episode number.
    pub episode: u32,
    /// Direct play part path (`/library/parts/.../file.mkv`).
    pub part_key: String,
    /// Whether watched.
    pub played: bool,
    /// Resume position in seconds.
    pub position_secs: f64,
}

fn client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building Plex HTTP client")
}

/// Starts a Plex.tv PIN OAuth flow (`POST /api/v2/pins?strong=true`).
///
/// # Errors
/// Fails when Plex.tv cannot be reached or returns an invalid PIN payload.
pub async fn start_pin_auth(client_id: &str) -> anyhow::Result<PlexPin> {
    let resp = client()?
        .post(format!("{PLEX_TV}/api/v2/pins?strong=true"))
        .header("Accept", "application/json")
        .header("X-Plex-Product", "Sajilo")
        .header("X-Plex-Client-Identifier", client_id)
        .send()
        .await
        .context("starting Plex PIN auth")?
        .error_for_status()
        .context("Plex PIN auth rejected")?;
    let body = resp.text().await.context("reading Plex PIN body")?;
    parse_pin_response(&body, client_id)
}

/// Polls Plex.tv for an authorized `X-Plex-Token`. Returns `None` while pending.
///
/// # Errors
/// Fails when the network request fails or Plex.tv returns an HTTP error.
pub async fn poll_pin_auth(client_id: &str, pin_id: u64) -> anyhow::Result<Option<String>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PollResp {
        auth_token: Option<String>,
    }

    let resp = client()?
        .get(format!("{PLEX_TV}/api/v2/pins/{pin_id}"))
        .header("Accept", "application/json")
        .header("X-Plex-Product", "Sajilo")
        .header("X-Plex-Client-Identifier", client_id)
        .send()
        .await
        .context("polling Plex PIN")?
        .error_for_status()
        .context("Plex PIN poll rejected")?;
    let parsed: PollResp = resp.json().await.context("parsing Plex PIN poll")?;
    Ok(parsed.auth_token.filter(|t| !t.trim().is_empty()))
}

/// Discovers reachable Plex Media Servers for an authenticated `token`.
///
/// # Errors
/// Fails when Plex.tv rejects the token or returns malformed JSON.
pub async fn discover_servers(client_id: &str, token: &str) -> anyhow::Result<Vec<MediaServer>> {
    let resp = client()?
        .get(format!(
            "{PLEX_TV}/api/v2/resources?includeHttps=1&includeRelay=1"
        ))
        .header("Accept", "application/json")
        .header("X-Plex-Product", "Sajilo")
        .header("X-Plex-Client-Identifier", client_id)
        .header("X-Plex-Token", token.trim())
        .send()
        .await
        .context("discovering Plex servers")?
        .error_for_status()
        .context("Plex resource discovery rejected")?;
    let body = resp.text().await.context("reading Plex resources")?;
    parse_resources_response(&body, token.trim())
}

/// Lists movies and shows across all movie/show sections of a Plex server.
///
/// # Errors
/// Fails when the server is unreachable or returns an error status.
pub async fn list_items(server: &MediaServer) -> anyhow::Result<Vec<PlexItem>> {
    let base = server.url.trim_end_matches('/');
    let http = client()?;
    let sections_text = http
        .get(format!("{base}/library/sections"))
        .header("Accept", "application/json")
        .header("X-Plex-Token", &server.token)
        .send()
        .await
        .context("fetching Plex library sections")?
        .error_for_status()
        .context("Plex library sections rejected")?
        .text()
        .await?;
    let section_keys = parse_sections_response(&sections_text)?;
    let mut out = Vec::new();
    for key in section_keys {
        let items_text = http
            .get(format!("{base}/library/sections/{key}/all"))
            .header("Accept", "application/json")
            .header("X-Plex-Token", &server.token)
            .query(&[("includeGuids", "1")])
            .send()
            .await
            .with_context(|| format!("fetching Plex section {key}"))?
            .error_for_status()
            .with_context(|| format!("Plex section {key} rejected"))?
            .text()
            .await?;
        out.extend(parse_items_response(&items_text)?);
    }
    Ok(out)
}

/// Lists all episodes for a Plex show (`ratingKey`).
///
/// # Errors
/// Fails when the server is unreachable or returns malformed JSON.
pub async fn list_episodes(
    server: &MediaServer,
    show_rating_key: &str,
) -> anyhow::Result<Vec<PlexEpisode>> {
    let base = server.url.trim_end_matches('/');
    let text = client()?
        .get(format!(
            "{base}/library/metadata/{show_rating_key}/allLeaves"
        ))
        .header("Accept", "application/json")
        .header("X-Plex-Token", &server.token)
        .send()
        .await
        .context("fetching Plex episodes")?
        .error_for_status()
        .context("Plex episodes rejected")?
        .text()
        .await?;
    parse_episodes_response(&text)
}

/// Builds a direct-play HTTP/HTTPS stream URL for a Plex media part.
#[must_use]
pub fn direct_play_url(server: &MediaServer, part_key: &str) -> String {
    let base = server.url.trim_end_matches('/');
    let sep = if part_key.contains('?') { '&' } else { '?' };
    format!("{base}{part_key}{sep}X-Plex-Token={}", server.token)
}

/// Reports playback progress to Plex `/:/timeline`.
///
/// # Errors
/// Fails when the server rejects or fails the timeline update.
pub async fn report_timeline(
    server: &MediaServer,
    rating_key: &str,
    state: &str,
    position_secs: f64,
    duration_secs: f64,
) -> anyhow::Result<()> {
    let base = server.url.trim_end_matches('/');
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Plex timeline uses integer milliseconds"
    )]
    let time_ms = (position_secs.max(0.0) * 1000.0).round() as u64;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Plex timeline uses integer milliseconds"
    )]
    let dur_ms = (duration_secs.max(0.0) * 1000.0).round() as u64;
    client()?
        .get(format!("{base}/:/timeline"))
        .header("X-Plex-Token", &server.token)
        .query(&[
            ("ratingKey", rating_key),
            ("key", &format!("/library/metadata/{rating_key}")),
            ("state", state),
            ("time", &time_ms.to_string()),
            ("duration", &dur_ms.to_string()),
        ])
        .send()
        .await
        .context("reporting Plex timeline")?
        .error_for_status()
        .context("Plex timeline rejected")?;
    Ok(())
}

/// Marks a Plex item watched via `/:/scrobble`.
///
/// # Errors
/// Fails when the server rejects or fails the scrobble request.
pub async fn scrobble(server: &MediaServer, rating_key: &str) -> anyhow::Result<()> {
    let base = server.url.trim_end_matches('/');
    client()?
        .get(format!("{base}/:/scrobble"))
        .header("X-Plex-Token", &server.token)
        .query(&[
            ("identifier", "com.plexapp.plugins.library"),
            ("key", rating_key),
        ])
        .send()
        .await
        .context("scrobbling Plex item")?
        .error_for_status()
        .context("Plex scrobble rejected")?;
    Ok(())
}

fn parse_pin_response(json: &str, client_id: &str) -> anyhow::Result<PlexPin> {
    #[derive(Deserialize)]
    struct PinResp {
        id: u64,
        code: String,
    }
    let parsed: PinResp = serde_json::from_str(json).context("parsing Plex PIN JSON")?;
    let auth_url = format!(
        "https://app.plex.tv/auth#?clientID={client_id}&code={}&context%5Bdevice%5D%5Bproduct%5D=Sajilo",
        parsed.code
    );
    Ok(PlexPin {
        id: parsed.id,
        code: parsed.code,
        auth_url,
    })
}

fn parse_resources_response(json: &str, fallback_token: &str) -> anyhow::Result<Vec<MediaServer>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Resource {
        name: String,
        client_identifier: String,
        provides: Option<String>,
        access_token: Option<String>,
        #[serde(default)]
        connections: Vec<Connection>,
    }
    #[derive(Deserialize)]
    struct Connection {
        uri: String,
        #[serde(default)]
        local: bool,
        #[serde(default)]
        relay: bool,
    }

    let resources: Vec<Resource> =
        serde_json::from_str(json).context("parsing Plex resources JSON")?;
    let mut servers = Vec::new();
    for r in resources {
        if !r
            .provides
            .as_deref()
            .is_some_and(|p| p.split(',').any(|part| part.trim() == "server"))
        {
            continue;
        }
        let best = r
            .connections
            .iter()
            .min_by_key(|c| (u8::from(c.relay), u8::from(!c.local)))
            .map(|c| c.uri.clone());
        let Some(url) = best else {
            continue;
        };
        let token = r
            .access_token
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| fallback_token.to_owned());
        servers.push(MediaServer {
            id: format!("plex:{}", r.client_identifier),
            kind: ServerKind::Plex,
            name: r.name,
            url,
            user_id: String::new(),
            token,
        });
    }
    Ok(servers)
}

fn parse_sections_response(json: &str) -> anyhow::Result<Vec<String>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Wrap {
        media_container: Container,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Container {
        #[serde(default)]
        directory: Vec<Section>,
    }
    #[derive(Deserialize)]
    struct Section {
        key: String,
        #[serde(rename = "type")]
        kind: String,
    }

    let wrap: Wrap = serde_json::from_str(json).context("parsing Plex sections JSON")?;
    Ok(wrap
        .media_container
        .directory
        .into_iter()
        .filter(|s| s.kind == "movie" || s.kind == "show")
        .map(|s| s.key)
        .collect())
}

fn parse_items_response(json: &str) -> anyhow::Result<Vec<PlexItem>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Wrap {
        media_container: Container,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Container {
        #[serde(default)]
        metadata: Vec<Meta>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Meta {
        rating_key: String,
        title: String,
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        view_offset: u64,
        #[serde(default)]
        view_count: u32,
        #[serde(rename = "Guid", default)]
        guids: Vec<GuidEntry>,
        #[serde(rename = "Media", default)]
        media: Vec<MediaEntry>,
    }
    #[derive(Deserialize)]
    struct GuidEntry {
        id: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct MediaEntry {
        #[serde(default)]
        part: Vec<PartEntry>,
    }
    #[derive(Deserialize)]
    struct PartEntry {
        key: String,
    }

    let wrap: Wrap = serde_json::from_str(json).context("parsing Plex items JSON")?;
    let mut out = Vec::new();
    for m in wrap.media_container.metadata {
        let kind = match m.kind.as_str() {
            "movie" => TitleKind::Movie,
            "show" => TitleKind::Series,
            _ => continue,
        };
        let tmdb_id = m
            .guids
            .iter()
            .find_map(|g| g.id.strip_prefix("tmdb://"))
            .map(str::to_owned);
        let imdb_id = m
            .guids
            .iter()
            .find_map(|g| g.id.strip_prefix("imdb://"))
            .map(str::to_owned);
        let title_id = tmdb_id.map_or_else(
            || format!("plex:{}:{}", kind.tmdb(), m.rating_key),
            |tmdb| format!("tmdb:{}:{tmdb}", kind.tmdb()),
        );
        let part_key = m
            .media
            .into_iter()
            .flat_map(|me| me.part)
            .map(|p| p.key)
            .next();
        #[expect(clippy::cast_precision_loss, reason = "playback offset in ms")]
        let position_secs = m.view_offset as f64 / 1000.0;
        out.push(PlexItem {
            rating_key: m.rating_key,
            title_id,
            kind,
            name: m.title,
            imdb_id,
            part_key,
            played: m.view_count > 0,
            position_secs,
        });
    }
    Ok(out)
}

fn parse_episodes_response(json: &str) -> anyhow::Result<Vec<PlexEpisode>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Wrap {
        media_container: Container,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Container {
        #[serde(default)]
        metadata: Vec<EpMeta>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct EpMeta {
        rating_key: String,
        #[serde(default)]
        parent_index: u32,
        #[serde(default)]
        index: u32,
        #[serde(default)]
        view_offset: u64,
        #[serde(default)]
        view_count: u32,
        #[serde(rename = "Media", default)]
        media: Vec<MediaEntry>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct MediaEntry {
        #[serde(default)]
        part: Vec<PartEntry>,
    }
    #[derive(Deserialize)]
    struct PartEntry {
        key: String,
    }

    let wrap: Wrap = serde_json::from_str(json).context("parsing Plex episodes JSON")?;
    let mut out = Vec::new();
    for ep in wrap.media_container.metadata {
        let Some(part_key) = ep
            .media
            .into_iter()
            .flat_map(|me| me.part)
            .map(|p| p.key)
            .next()
        else {
            continue;
        };
        #[expect(clippy::cast_precision_loss, reason = "playback offset in ms")]
        let position_secs = ep.view_offset as f64 / 1000.0;
        out.push(PlexEpisode {
            rating_key: ep.rating_key,
            season: ep.parent_index,
            episode: ep.index,
            part_key,
            played: ep.view_count > 0,
            position_secs,
        });
    }
    Ok(out)
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_plex_pin_and_resources() {
        let pin = parse_pin_response(r#"{"id":42,"code":"WXYZ"}"#, "sajilo-1").expect("pin");
        assert_eq!(pin.id, 42);
        assert_eq!(pin.code, "WXYZ");
        assert!(pin.auth_url.contains("code=WXYZ"));

        let resources = r#"[
            {
                "name": "Home Plex",
                "clientIdentifier": "abc123",
                "provides": "server",
                "accessToken": "srv-tok",
                "connections": [
                    {"uri": "https://1-2-3.plex.direct:32400", "local": false, "relay": true},
                    {"uri": "https://192-168-1-5.plex.direct:32400", "local": true, "relay": false}
                ]
            }
        ]"#;
        let servers = parse_resources_response(resources, "user-tok").expect("resources");
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].id, "plex:abc123");
        assert_eq!(servers[0].kind, ServerKind::Plex);
        assert_eq!(servers[0].url, "https://192-168-1-5.plex.direct:32400");
        assert_eq!(servers[0].token, "srv-tok");
    }

    #[test]
    fn parses_plex_sections_items_and_episodes() {
        let sections = r#"{"MediaContainer":{"Directory":[{"key":"1","type":"movie"},{"key":"2","type":"artist"}]}}"#;
        assert_eq!(parse_sections_response(sections).expect("sections"), ["1"]);

        let items = r#"{
            "MediaContainer": {
                "Metadata": [{
                    "ratingKey": "901",
                    "title": "Inception",
                    "type": "movie",
                    "viewOffset": 90000,
                    "viewCount": 0,
                    "Guid": [{"id":"imdb://tt1375666"},{"id":"tmdb://27205"}],
                    "Media": [{"Part": [{"key": "/library/parts/55/1/Inception.mkv"}]}]
                }]
            }
        }"#;
        let parsed = parse_items_response(items).expect("items");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title_id, "tmdb:movie:27205");
        assert_eq!(parsed[0].imdb_id.as_deref(), Some("tt1375666"));
        assert!((parsed[0].position_secs - 90.0).abs() < 0.01);

        let eps = r#"{
            "MediaContainer": {
                "Metadata": [{
                    "ratingKey": "902",
                    "parentIndex": 1,
                    "index": 3,
                    "viewOffset": 0,
                    "viewCount": 1,
                    "Media": [{"Part": [{"key": "/library/parts/77/1/S01E03.mkv"}]}]
                }]
            }
        }"#;
        let parsed_eps = parse_episodes_response(eps).expect("episodes");
        assert_eq!(parsed_eps.len(), 1);
        assert_eq!((parsed_eps[0].season, parsed_eps[0].episode), (1, 3));
        assert!(parsed_eps[0].played);

        let srv = MediaServer {
            url: "https://plex.local:32400/".to_owned(),
            token: "tok".to_owned(),
            ..MediaServer::default()
        };
        assert_eq!(
            direct_play_url(&srv, "/library/parts/77/1/S01E03.mkv"),
            "https://plex.local:32400/library/parts/77/1/S01E03.mkv?X-Plex-Token=tok"
        );
    }
}
