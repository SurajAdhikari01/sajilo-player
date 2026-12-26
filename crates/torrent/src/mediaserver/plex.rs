//! Plex Media Server client (`A3`): PIN OAuth, resource discovery, library
//! sync, direct play URLs, and `/:/timeline` + `/:/scrobble` reporting.

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;

use crate::library::TitleKind;

use super::{MediaServer, PlayState, ServerEpisode, ServerItem, ServerKind, ServerVideo};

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

fn client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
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
        .post(crate::endpoint::at(&format!(
            "{PLEX_TV}/api/v2/pins?strong=true"
        )))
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
        .get(crate::endpoint::at(&format!(
            "{PLEX_TV}/api/v2/pins/{pin_id}"
        )))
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
        .get(crate::endpoint::at(&format!(
            "{PLEX_TV}/api/v2/resources?includeHttps=1&includeRelay=1"
        )))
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
pub async fn list_items(server: &MediaServer) -> anyhow::Result<Vec<ServerItem>> {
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
        out.extend(parse_items_response(server, &items_text)?);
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
) -> anyhow::Result<Vec<ServerEpisode>> {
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
    parse_episodes_response(server, &text)
}

/// Builds a direct-play HTTP/HTTPS stream URL for a Plex media part.
#[must_use]
pub fn direct_play_url(server: &MediaServer, part_key: &str) -> String {
    let base = server.url.trim_end_matches('/');
    let sep = if part_key.contains('?') { '&' } else { '?' };
    format!("{base}{part_key}{sep}X-Plex-Token={}", server.token)
}

/// Tells Plex where the viewer is in `rating_key`: `/:/timeline`, and
/// `/:/scrobble` once it was watched.
///
/// # Errors
/// Fails when the server can't be reached or turns it down.
pub async fn report(
    server: &MediaServer,
    rating_key: &str,
    state: PlayState,
    position_secs: f64,
    duration_secs: f64,
) -> anyhow::Result<()> {
    let base = server.url.trim_end_matches('/');
    let millis = |secs: f64| format!("{:.0}", secs.max(0.0) * 1000.0);
    let item = format!("/library/metadata/{rating_key}");
    let (path, query) = if state == PlayState::Finished {
        let library = "com.plexapp.plugins.library".to_owned();
        let query = vec![("identifier", library), ("key", rating_key.to_owned())];
        ("scrobble", query)
    } else {
        let state = if state == PlayState::Stopped {
            "stopped"
        } else {
            "playing"
        };
        let query = vec![
            ("ratingKey", rating_key.to_owned()),
            ("key", item),
            ("state", state.to_owned()),
            ("time", millis(position_secs)),
            ("duration", millis(duration_secs)),
        ];
        ("timeline", query)
    };
    client()?
        .get(format!("{base}/:/{path}"))
        .header("X-Plex-Token", &server.token)
        .header("X-Plex-Product", "Sajilo")
        .header("X-Plex-Client-Identifier", "sajilo-desktop")
        .query(&query)
        .send()
        .await
        .context("telling Plex where you are")?
        .error_for_status()
        .context("Plex turned the update down")?;
    Ok(())
}

/// Points `server` at the first of its addresses that answers: the one at home
/// doesn't from outside. Kept as it is when none does.
pub async fn reach(server: &mut MediaServer) {
    let Ok(http) = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
    else {
        return;
    };
    let mut addresses = vec![server.url.clone()];
    addresses.extend(server.other_urls.iter().cloned());
    addresses.dedup();
    let asked: Vec<_> = addresses
        .iter()
        .map(|url| {
            let url = format!("{}/identity", url.trim_end_matches('/'));
            tokio::spawn(http.get(url).send())
        })
        .collect();
    let mut found = None;
    for (address, answer) in addresses.iter().zip(asked) {
        // In order of preference: a slow answer at home beats the relay.
        if matches!(answer.await, Ok(Ok(a)) if a.status().is_success()) {
            found = Some(address.clone());
            break;
        }
    }
    if let Some(url) = found {
        addresses.retain(|a| *a != url);
        server.url = url;
        server.other_urls = addresses;
    }
}

#[expect(clippy::cast_precision_loss, reason = "a video's length in ms")]
fn secs(millis: u64) -> f64 {
    millis as f64 / 1000.0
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
        let mut connections = r.connections;
        connections.sort_by_key(|c| (c.relay, !c.local));
        let mut addresses = connections.into_iter().map(|c| c.uri);
        let Some(url) = addresses.next() else {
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
            other_urls: addresses.collect(),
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

fn parse_items_response(server: &MediaServer, json: &str) -> anyhow::Result<Vec<ServerItem>> {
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
        #[serde(default)]
        last_viewed_at: u64,
        #[serde(default)]
        duration: u64,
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
            .and_then(|id| id.parse::<u64>().ok());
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
        let video = part_key
            .filter(|_| kind == TitleKind::Movie)
            .map(|part| ServerVideo {
                item_id: m.rating_key.clone(),
                url: direct_play_url(server, &part),
                played: m.view_count > 0,
                position_secs: secs(m.view_offset),
                duration_secs: secs(m.duration),
                seen_at: m.last_viewed_at,
            });
        out.push(ServerItem {
            item_id: m.rating_key,
            title_id,
            tmdb_id,
            imdb_id,
            kind,
            name: m.title,
            video,
        });
    }
    Ok(out)
}

fn parse_episodes_response(server: &MediaServer, json: &str) -> anyhow::Result<Vec<ServerEpisode>> {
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
        #[serde(default)]
        last_viewed_at: u64,
        #[serde(default)]
        duration: u64,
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
        out.push(ServerEpisode {
            season: ep.parent_index,
            episode: ep.index,
            video: ServerVideo {
                item_id: ep.rating_key,
                url: direct_play_url(server, &part_key),
                played: ep.view_count > 0,
                position_secs: secs(ep.view_offset),
                duration_secs: secs(ep.duration),
                seen_at: ep.last_viewed_at,
            },
        });
    }
    Ok(out)
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;
    use crate::endpoint::fake::Fake;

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

        let server = MediaServer {
            url: "https://plex.local:32400/".to_owned(),
            token: "tok".to_owned(),
            ..MediaServer::default()
        };
        let items = r#"{
            "MediaContainer": {
                "Metadata": [{
                    "ratingKey": "901",
                    "title": "Inception",
                    "type": "movie",
                    "viewOffset": 90000,
                    "duration": 8880000,
                    "lastViewedAt": 1746093600,
                    "Guid": [{"id":"imdb://tt1375666"},{"id":"tmdb://27205"}],
                    "Media": [{"Part": [{"key": "/library/parts/55/1/Inception.mkv"}]}]
                }]
            }
        }"#;
        let parsed = parse_items_response(&server, items).expect("items");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title_id, "tmdb:movie:27205");
        assert_eq!(parsed[0].imdb_id.as_deref(), Some("tt1375666"));
        let film = parsed[0].video.as_ref().expect("a file");
        assert!((film.position_secs - 90.0).abs() < 0.01);
        assert_eq!(film.seen_at, 1_746_093_600);

        let eps = r#"{
            "MediaContainer": {
                "Metadata": [{
                    "ratingKey": "902",
                    "parentIndex": 1,
                    "index": 3,
                    "viewCount": 1,
                    "Media": [{"Part": [{"key": "/library/parts/77/1/S01E03.mkv"}]}]
                }]
            }
        }"#;
        let parsed = parse_episodes_response(&server, eps).expect("episodes");
        assert_eq!((parsed[0].season, parsed[0].episode), (1, 3));
        assert!(parsed[0].video.played);
        assert_eq!(
            parsed[0].video.url,
            "https://plex.local:32400/library/parts/77/1/S01E03.mkv?X-Plex-Token=tok"
        );
    }

    #[tokio::test]
    async fn uses_the_address_that_answers_and_reports() {
        let fake = Fake::start("https://away.test", |_| (200, serde_json::json!({}))).await;
        let away = crate::endpoint::at("https://away.test");
        let mut server = MediaServer {
            kind: ServerKind::Plex,
            url: "http://127.0.0.1:1".to_owned(),
            other_urls: vec![away.clone()],
            token: "tok".to_owned(),
            ..MediaServer::default()
        };
        reach(&mut server).await;
        assert_eq!(server.url, away);
        assert_eq!(server.other_urls, ["http://127.0.0.1:1"]);

        report(&server, "901", PlayState::Stopped, 90.0, 8880.0)
            .await
            .expect("stopped");
        report(&server, "901", PlayState::Finished, 0.0, 8880.0)
            .await
            .expect("finished");
        assert!(fake.was_asked("state=stopped&time=90000&duration=8880000"));
        assert!(fake.was_asked("/:/scrobble?identifier=com.plexapp.plugins.library&key=901"));
    }
}
