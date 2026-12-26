//! `AniList` (<https://anilist.co>): find a show's chain of entries, and move
//! the viewer's list forward when they finish an episode (`D1`).
//!
//! One GraphQL endpoint. Reading needs no sign-in; list updates use a token
//! from the implicit grant, which the viewer pastes back (`AniList` shows it on
//! its "pin" page). Every request goes through one shared [`RateLimiter`] kept
//! under [`ANILIST_PER_MINUTE`].

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use serde::Deserialize;
use serde_json::json;

use super::{ANILIST_PER_MINUTE, Cour, ListUpdate, RateLimiter};

const API: &str = "https://graphql.anilist.co";
const AUTHORIZE: &str = "https://anilist.co/api/v2/oauth/authorize";
const USER_AGENT: &str = concat!("Sajilo v", env!("CARGO_PKG_VERSION"));

/// Most entries followed through sequels (long shows split into many cours).
const MAX_CHAIN: usize = 12;

/// Formats that count as the main run (not films, OVAs or music videos).
const SERIES_FORMATS: &[&str] = &["TV", "TV_SHORT", "ONA"];

const MEDIA_FIELDS: &str = "id idMal episodes format title { romaji english } \
    relations { edges { relationType node { id idMal episodes format type } } }";

/// Resolves the `AniList` client id: the viewer's own, else one built in.
#[must_use]
pub fn client_id(override_id: &str) -> Option<String> {
    let own = override_id.trim();
    if !own.is_empty() {
        return Some(own.to_owned());
    }
    option_env!("SAJILO_ANILIST_CLIENT_ID")
        .map(str::to_owned)
        .filter(|id| !id.is_empty())
}

/// The page where the viewer approves Sajilo and is shown a token to paste.
#[must_use]
pub fn authorize_url(client_id: &str) -> String {
    format!("{AUTHORIZE}?client_id={client_id}&response_type=token")
}

/// Pulls the token out of what the viewer pasted: the bare token, or the
/// whole redirect URL (`…#access_token=…&token_type=Bearer`).
#[must_use]
pub fn token_from_paste(pasted: &str) -> Option<String> {
    let text = pasted.trim();
    let token = text.split_once("access_token=").map_or(text, |(_, rest)| {
        rest.split(['&', '#']).next().unwrap_or_default()
    });
    (token.len() > 20 && !token.contains(char::is_whitespace)).then(|| token.to_owned())
}

/// A rate-limited `AniList` client; clone it freely, the budget is shared.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    limiter: Arc<Mutex<RateLimiter>>,
    epoch: Instant,
}

impl Client {
    /// A client with a fresh budget.
    ///
    /// # Errors
    /// Fails when the HTTP client can't be built.
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(Duration::from_secs(15))
                .build()?,
            limiter: Arc::new(Mutex::new(RateLimiter::new(ANILIST_PER_MINUTE, 60.0))),
            epoch: Instant::now(),
        })
    }

    async fn wait_turn(&self) {
        loop {
            let now = self.epoch.elapsed().as_secs_f64();
            // A poisoned lock only means another request panicked; go on.
            let wait = self
                .limiter
                .lock()
                .map_or(None, |mut limiter| limiter.try_acquire(now));
            match wait {
                None => return,
                Some(secs) => tokio::time::sleep(Duration::from_secs_f64(secs.max(0.05))).await,
            }
        }
    }

    async fn graphql(
        &self,
        query: &str,
        variables: serde_json::Value,
        token: Option<&str>,
    ) -> anyhow::Result<serde_json::Value> {
        for attempt in 0..2 {
            self.wait_turn().await;
            let mut request = self
                .http
                .post(crate::endpoint::at(API))
                .json(&json!({ "query": query, "variables": variables }));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.context("contacting AniList")?;
            if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS && attempt == 0 {
                let secs = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(60)
                    .min(120);
                tokio::time::sleep(Duration::from_secs(secs)).await;
                continue;
            }
            let body: serde_json::Value = response
                .error_for_status()?
                .json()
                .await
                .context("reading AniList's answer")?;
            return data_of(&body);
        }
        anyhow::bail!("AniList is busy; try again in a minute")
    }

    /// Finds a show's chain: the best match for `name` (first aired in `year`
    /// when known), then its sequels in order. Empty when nothing matches.
    ///
    /// # Errors
    /// Fails on network errors or an unreadable answer.
    pub async fn find_chain(&self, name: &str, year: Option<u16>) -> anyhow::Result<Vec<Cour>> {
        let query = format!(
            "query ($search: String, $year: Int) {{ Page(perPage: 5) {{ media(search: $search, \
             type: ANIME, seasonYear: $year, format_in: [TV, TV_SHORT, ONA], sort: SEARCH_MATCH) \
             {{ {MEDIA_FIELDS} }} }} }}"
        );
        let data = self
            .graphql(&query, json!({ "search": name, "year": year }), None)
            .await?;
        let Some(mut media) = first_search_hit(&data)? else {
            return Ok(Vec::new());
        };
        let mut chain = vec![media.cour()];
        let by_id =
            format!("query ($id: Int) {{ Media(id: $id, type: ANIME) {{ {MEDIA_FIELDS} }} }}");
        while chain.len() < MAX_CHAIN {
            let Some(next) = media.sequel() else { break };
            if chain.iter().any(|c| c.anilist_id == next) {
                break;
            }
            let data = self.graphql(&by_id, json!({ "id": next }), None).await?;
            media = serde_json::from_value(data.get("Media").cloned().unwrap_or_default())
                .context("reading an AniList entry")?;
            chain.push(media.cour());
        }
        Ok(chain)
    }

    /// Moves the viewer's list entry for `media_id` forward to `episode`.
    /// Returns what was done.
    ///
    /// # Errors
    /// Fails on network errors, a rejected token or an unreadable answer.
    pub async fn record_episode(
        &self,
        token: &str,
        media_id: u64,
        episode: u32,
    ) -> anyhow::Result<ListUpdate> {
        let data = self
            .graphql(
                "query ($id: Int) { Media(id: $id) { episodes mediaListEntry { progress } } }",
                json!({ "id": media_id }),
                Some(token),
            )
            .await?;
        let (progress, total) = list_state(&data);
        let update = super::list_update(progress, episode, total);
        let (progress, status) = match update {
            ListUpdate::Skip => return Ok(update),
            ListUpdate::Watching(n) => (n, "CURRENT"),
            ListUpdate::Completed(n) => (n, "COMPLETED"),
        };
        self.graphql(
            "mutation ($mediaId: Int, $progress: Int, $status: MediaListStatus) { \
             SaveMediaListEntry(mediaId: $mediaId, progress: $progress, status: $status) { id } }",
            json!({ "mediaId": media_id, "progress": progress, "status": status }),
            Some(token),
        )
        .await?;
        Ok(update)
    }
}

/// The `data` of a GraphQL answer, or its first error.
fn data_of(body: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    if let Some(message) = body
        .pointer("/errors/0/message")
        .and_then(serde_json::Value::as_str)
    {
        anyhow::bail!("AniList: {message}");
    }
    body.get("data")
        .cloned()
        .context("AniList's answer has no data")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Media {
    id: u64,
    id_mal: Option<u64>,
    episodes: Option<u32>,
    format: Option<String>,
    #[serde(default)]
    title: MediaTitle,
    #[serde(default)]
    relations: Relations,
}

#[derive(Debug, Default, Deserialize)]
struct MediaTitle {
    romaji: Option<String>,
    english: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Relations {
    #[serde(default)]
    edges: Vec<Edge>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Edge {
    relation_type: String,
    node: Node,
}

#[derive(Debug, Deserialize)]
struct Node {
    id: u64,
    format: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

impl Media {
    fn cour(&self) -> Cour {
        let mut names: Vec<String> = Vec::new();
        for name in [&self.title.romaji, &self.title.english]
            .into_iter()
            .flatten()
        {
            let name = name.trim();
            if !name.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                names.push(name.to_owned());
            }
        }
        Cour {
            anilist_id: self.id,
            mal_id: self.id_mal,
            episodes: self.episodes,
            names,
        }
    }

    /// The next season in the main run, if any.
    fn sequel(&self) -> Option<u64> {
        self.relations
            .edges
            .iter()
            .find(|e| {
                e.relation_type == "SEQUEL"
                    && e.node.kind.as_deref() == Some("ANIME")
                    && e.node
                        .format
                        .as_deref()
                        .is_some_and(|f| SERIES_FORMATS.contains(&f))
            })
            .map(|e| e.node.id)
    }
}

/// The search hit that starts the main run: not a side story (it has a
/// parent) and not a later season (it has a series prequel), TV first. Falls
/// back to the top hit.
fn first_search_hit(data: &serde_json::Value) -> anyhow::Result<Option<Media>> {
    let hits: Vec<Media> = serde_json::from_value(
        data.pointer("/Page/media")
            .cloned()
            .unwrap_or_else(|| serde_json::Value::Array(Vec::new())),
    )
    .context("reading AniList search hits")?;
    let is_root = |m: &Media| {
        !m.relations.edges.iter().any(|e| {
            e.relation_type == "PARENT"
                || (e.relation_type == "PREQUEL"
                    && e.node
                        .format
                        .as_deref()
                        .is_some_and(|f| SERIES_FORMATS.contains(&f)))
        })
    };
    let pick = hits
        .iter()
        .position(|m| is_root(m) && m.format.as_deref() == Some("TV"))
        .or_else(|| hits.iter().position(is_root))
        .or(if hits.is_empty() { None } else { Some(0) });
    Ok(pick.and_then(|i| hits.into_iter().nth(i)))
}

/// The viewer's progress on an entry (0 when it isn't on their list) and its
/// episode count.
fn list_state(data: &serde_json::Value) -> (u32, Option<u32>) {
    let read = |path: &str| {
        data.pointer(path)
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    (
        read("/Media/mediaListEntry/progress").unwrap_or(0),
        read("/Media/episodes"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn moves_the_list_forward_and_never_back() -> anyhow::Result<()> {
        let fake = crate::endpoint::fake::Fake::start(API, |asked| {
            let data = if asked.body.contains("mediaListEntry") {
                json!({"Media": {"episodes": 12, "mediaListEntry": {"progress": 4}}})
            } else {
                json!({"SaveMediaListEntry": {"id": 1}})
            };
            (200, json!({ "data": data }))
        })
        .await;
        let client = Client::new()?;
        assert_eq!(client.record_episode("tok", 9, 3).await?, ListUpdate::Skip);
        assert_eq!(fake.asked().len(), 1);
        assert_eq!(
            client.record_episode("tok", 9, 5).await?,
            ListUpdate::Watching(5)
        );
        let asked = fake.asked();
        assert_eq!(asked[2].auth, "Bearer tok");
        assert!(asked[2].body.contains("\"progress\":5"));
        Ok(())
    }

    #[test]
    fn reads_a_search_hit_and_its_sequel() -> anyhow::Result<()> {
        let body = json!({ "data": { "Page": { "media": [{
            "id": 16498, "idMal": 16498, "episodes": 25, "format": "TV",
            "title": { "romaji": "Shingeki no Kyojin", "english": "Attack on Titan" },
            "relations": { "edges": [
                { "relationType": "SIDE_STORY", "node": { "id": 1, "idMal": 2, "episodes": 1, "format": "OVA", "type": "ANIME" } },
                { "relationType": "SEQUEL", "node": { "id": 99, "idMal": 98, "episodes": 1, "format": "MOVIE", "type": "ANIME" } },
                { "relationType": "SEQUEL", "node": { "id": 20958, "idMal": 25777, "episodes": 12, "format": "TV", "type": "ANIME" } },
                { "relationType": "ADAPTATION", "node": { "id": 53390, "idMal": 23390, "episodes": null, "format": "MANGA", "type": "MANGA" } }
            ] }
        }] } } });
        let data = data_of(&body)?;
        let media = first_search_hit(&data)?.context("a hit")?;
        assert_eq!(
            media.cour(),
            Cour {
                anilist_id: 16498,
                mal_id: Some(16498),
                episodes: Some(25),
                names: vec![
                    "Shingeki no Kyojin".to_owned(),
                    "Attack on Titan".to_owned()
                ],
            }
        );
        assert_eq!(media.sequel(), Some(20958));
        Ok(())
    }

    #[test]
    fn skips_a_side_story_that_tops_the_search() -> anyhow::Result<()> {
        // Trimmed from a live answer for "Frieren": a spin-off ONA ranks first.
        let data = data_of(&json!({ "data": { "Page": { "media": [
            { "id": 170_068, "idMal": 56885, "episodes": 12, "format": "ONA", "relations": { "edges": [
                { "relationType": "PARENT", "node": { "id": 154_587, "idMal": 52991, "episodes": 28, "format": "TV", "type": "ANIME" } }
            ] } },
            { "id": 154_587, "idMal": 52991, "episodes": 28, "format": "TV", "relations": { "edges": [
                { "relationType": "SIDE_STORY", "node": { "id": 170_068, "idMal": 56885, "episodes": 12, "format": "ONA", "type": "ANIME" } },
                { "relationType": "SEQUEL", "node": { "id": 182_255, "idMal": 59978, "episodes": 10, "format": "TV", "type": "ANIME" } }
            ] } }
        ] } } }))?;
        let media = first_search_hit(&data)?.context("a hit")?;
        assert_eq!(media.id, 154_587);
        assert_eq!(media.sequel(), Some(182_255));
        Ok(())
    }

    #[test]
    fn no_hits_is_not_an_error() -> anyhow::Result<()> {
        let data = data_of(&json!({ "data": { "Page": { "media": [] } } }))?;
        assert!(first_search_hit(&data)?.is_none());
        Ok(())
    }

    #[test]
    fn surfaces_graphql_errors() {
        let body =
            json!({ "errors": [{ "message": "Invalid token", "status": 400 }], "data": null });
        let err = data_of(&body)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(err.contains("Invalid token"));
    }

    #[test]
    fn reads_list_state() {
        let on_list = json!({ "Media": { "episodes": 12, "mediaListEntry": { "progress": 4 } } });
        assert_eq!(list_state(&on_list), (4, Some(12)));
        let off_list = json!({ "Media": { "episodes": null, "mediaListEntry": null } });
        assert_eq!(list_state(&off_list), (0, None));
    }

    #[test]
    fn takes_a_token_from_a_paste() {
        let token = "def50200abcdefabcdefabcdefabcdef";
        assert_eq!(token_from_paste(token).as_deref(), Some(token));
        let url =
            format!("https://anilist.co/api/v2/oauth/pin#access_token={token}&token_type=Bearer");
        assert_eq!(token_from_paste(&url).as_deref(), Some(token));
        assert_eq!(token_from_paste("nope"), None);
    }

    #[test]
    fn builds_the_authorize_url() {
        assert_eq!(
            authorize_url("123"),
            "https://anilist.co/api/v2/oauth/authorize?client_id=123&response_type=token"
        );
    }
}
