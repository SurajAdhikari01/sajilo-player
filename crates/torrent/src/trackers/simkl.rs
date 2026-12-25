//! Simkl: PIN sign-in and two-way sync (`B3`).

use anyhow::Context as _;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::{
    Ids, Outgoing, Pulled, RemoteTitle, SignedOut, TrackerProgress, body, http, iso, place_body,
    retry_after,
};
use crate::library::TitleKind;
use crate::stremio_import::parse_last_watched_secs;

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

/// What Simkl wants in every address.
const fn app(cid: &str) -> [(&'static str, &str); 3] {
    [
        ("client_id", cid),
        ("app-name", "sajilo"),
        ("app-version", env!("CARGO_PKG_VERSION")),
    ]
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

/// Answer of `GET /oauth/pin/{user_code}`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PinStatus {
    access_token: Option<String>,
    /// Only in the answer for a new code: the one asked about is gone.
    device_code: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Activities {
    all: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AllItems {
    #[serde(deserialize_with = "or_default")]
    movies: Vec<Entry>,
    #[serde(deserialize_with = "or_default")]
    shows: Vec<Entry>,
    #[serde(deserialize_with = "or_default")]
    anime: Vec<Entry>,
}

/// An entry of the library, or of the list of half-watched videos.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Entry {
    status: Option<String>,
    last_watched_at: Option<String>,
    paused_at: Option<String>,
    progress: f64,
    movie: Option<Media>,
    #[serde(alias = "anime")]
    show: Option<Media>,
    #[serde(deserialize_with = "or_default")]
    seasons: Vec<Season>,
    episode: Option<Episode>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Media {
    title: Option<String>,
    year: Option<u16>,
    runtime: Option<f64>,
    ids: Ids,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Season {
    number: u32,
    #[serde(deserialize_with = "or_default")]
    episodes: Vec<Episode>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Episode {
    season: Option<u32>,
    number: u32,
    watched_at: Option<String>,
    /// Its numbers on TMDB, which Sajilo goes by.
    tmdb: Option<Numbers>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
struct Numbers {
    season: u32,
    episode: u32,
}

/// Simkl writes `null` for some empty lists.
fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(
    from: D,
) -> Result<T, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

impl Media {
    fn title(self, kind: TitleKind) -> Option<RemoteTitle> {
        (!self.ids.is_empty()).then(|| RemoteTitle {
            kind,
            name: self.title.unwrap_or_default(),
            year: self.year,
            ids: self.ids,
        })
    }
}

/// Sorts Simkl's library into what was watched and what is planned.
fn sort_items(items: AllItems) -> (Vec<TrackerProgress>, Vec<RemoteTitle>) {
    let (mut progress, mut planned) = (Vec::new(), Vec::new());
    let series = items.shows.into_iter().chain(items.anime);
    for entry in items.movies.into_iter().chain(series) {
        let kind = if entry.movie.is_some() {
            TitleKind::Movie
        } else {
            TitleKind::Series
        };
        let Some(title) = entry.movie.or(entry.show).and_then(|m| m.title(kind)) else {
            continue;
        };
        let last = entry.last_watched_at.as_deref();
        let watched = |episode, at: Option<&str>| TrackerProgress {
            title: title.clone(),
            episode,
            watched: true,
            fraction: 0.0,
            runtime_secs: None,
            updated_at: parse_last_watched_secs(at.or(last)),
        };
        let status = entry.status.as_deref().unwrap_or_default();
        if status == "plantowatch" {
            planned.push(title);
            continue;
        }
        if kind == TitleKind::Movie && status == "completed" {
            progress.push(watched(None, None));
        }
        for season in &entry.seasons {
            for ep in &season.episodes {
                let numbers = ep
                    .tmdb
                    .map_or((season.number, ep.number), |n| (n.season, n.episode));
                progress.push(watched(Some(numbers), ep.watched_at.as_deref()));
            }
        }
    }
    (progress, planned)
}

/// A half-watched video. Simkl gives no length for episodes, so those are
/// only used when Sajilo already knows it.
fn paused(entry: Entry) -> Option<TrackerProgress> {
    let updated_at = parse_last_watched_secs(entry.paused_at.as_deref());
    let (media, kind, episode) = match (entry.movie, entry.show, entry.episode) {
        (Some(movie), _, _) => (movie, TitleKind::Movie, None),
        (None, Some(show), Some(ep)) => {
            let episode = Some((ep.season.unwrap_or(1), ep.number));
            (show, TitleKind::Series, episode)
        }
        _ => return None,
    };
    let minutes = media.runtime.filter(|m| *m > 0.0);
    Some(TrackerProgress {
        title: media.title(kind)?,
        episode,
        watched: false,
        fraction: entry.progress / 100.0,
        runtime_secs: minutes.map(|m| m * 60.0),
        updated_at,
    })
}

/// Turns an answer that isn't a success into what went wrong.
fn check(answer: reqwest::Response) -> anyhow::Result<reqwest::Response> {
    let status = answer.status();
    match status.as_u16() {
        _ if status.is_success() => Ok(answer),
        401 => Err(SignedOut.into()),
        412 => anyhow::bail!("Simkl doesn't accept this Client ID"),
        429 => Err(retry_after(&answer).into()),
        _ => anyhow::bail!("Simkl returned HTTP {status}"),
    }
}

/// Requests a new Simkl PIN for device sign-in.
///
/// # Errors
/// Fails when Simkl rejects the `client_id` or the network fails.
pub async fn start_pin(cid: &str) -> anyhow::Result<SimklPin> {
    let answer = http()?
        .get(crate::endpoint::at(&format!("{SIMKL_API}/oauth/pin")))
        .query(&app(cid))
        .send()
        .await
        .context("contacting Simkl")?;
    if matches!(answer.status().as_u16(), 400 | 401 | 403 | 412) {
        anyhow::bail!("Simkl doesn't accept this Client ID; check it for typing mistakes");
    }
    let answer = check(answer)?;
    answer.json().await.context("parsing Simkl PIN response")
}

/// Polls `/oauth/pin/{user_code}` once; returns `Some(access_token)` when approved.
///
/// # Errors
/// Fails when the code ran out or the network fails.
pub async fn poll_pin(cid: &str, user_code: &str) -> anyhow::Result<Option<String>> {
    let url = format!("{SIMKL_API}/oauth/pin/{user_code}");
    let answer = http()?
        .get(crate::endpoint::at(&url))
        .query(&app(cid))
        .send()
        .await
        .context("contacting Simkl")?;
    let answer = check(answer)?;
    let status: PinStatus = answer.json().await.context("parsing Simkl PIN status")?;
    if status.access_token.is_none() && status.device_code.is_some() {
        anyhow::bail!("the Simkl PIN ran out; connect again");
    }
    Ok(status.access_token.filter(|t| !t.is_empty()))
}

/// Simkl as one signed-in viewer.
#[derive(Debug)]
pub struct Session {
    client: reqwest::Client,
    cid: String,
    token: String,
}

impl Session {
    /// Opens a session.
    ///
    /// # Errors
    /// Fails when no HTTP client can be made.
    pub fn open(cid: String, token: String) -> anyhow::Result<Self> {
        Ok(Self {
            client: http()?,
            cid,
            token,
        })
    }

    async fn ask(
        &self,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> anyhow::Result<reqwest::Response> {
        let url = format!("{SIMKL_API}/{path}");
        let url = crate::endpoint::at(&url);
        let method = body.map_or(reqwest::Method::GET, |_| reqwest::Method::POST);
        let mut request = self.client.request(method, url);
        if let Some(body) = body {
            request = request.json(body);
        }
        request
            .query(&app(&self.cid))
            .query(query)
            .header("simkl-api-key", &self.cid)
            .bearer_auth(&self.token)
            .send()
            .await
            .context("contacting Simkl")
    }

    /// Reads what changed since `last`: `None` when nothing did. Simkl's rules
    /// ask for the activity check first, and for the whole library only once,
    /// so `full` is for the first time and for when the viewer asks.
    ///
    /// # Errors
    /// Fails when Simkl can't be reached, rejects the token or limits us.
    pub async fn pull(&self, last: &str, full: bool) -> anyhow::Result<Option<Pulled>> {
        let answer = check(self.ask("sync/activities", &[], None).await?)?;
        let activity: Activities = answer.json().await.context("parsing Simkl activities")?;
        let activity = activity.all.unwrap_or_default();
        if !full && !last.is_empty() && activity == last {
            return Ok(None);
        }
        let mut query = vec![
            ("extended", "full,full_seasons_tmdb"),
            ("episode_watched_at", "yes"),
            // Finished series list their episodes only with this; `yes` would
            // also make up episodes nobody recorded.
            ("include_all_episodes", "original"),
        ];
        if !full && !last.is_empty() {
            query.push(("date_from", last));
        }
        let answer = check(self.ask("sync/all-items/", &query, None).await?)?;
        let items: Option<AllItems> = answer.json().await.context("parsing Simkl's library")?;
        let (mut progress, watchlist) = sort_items(items.unwrap_or_default());
        let answer = check(self.ask("sync/playback", &[], None).await?)?;
        let half: Option<Vec<Entry>> = answer.json().await.context("parsing Simkl's list")?;
        progress.extend(half.unwrap_or_default().into_iter().filter_map(paused));
        Ok(Some(Pulled {
            activity,
            progress,
            watchlist,
        }))
    }

    /// Adds videos to the history, or takes them out of it.
    ///
    /// # Errors
    /// Fails when Simkl can't be reached, rejects the token or limits us.
    pub async fn history(&self, items: &[Outgoing], add: bool) -> anyhow::Result<()> {
        let (path, body) = if add {
            let when = |at| if at == 0 { None } else { iso(at) };
            ("sync/history", body(items, when, true))
        } else {
            ("sync/history/remove", body(items, |_| None, true))
        };
        check(self.ask(path, &[], Some(&body)).await?)?;
        Ok(())
    }

    /// Puts titles on "plan to watch".
    ///
    /// # Errors
    /// Fails when Simkl can't be reached, rejects the token or limits us.
    pub async fn plan_to_watch(&self, items: &[Outgoing]) -> anyhow::Result<()> {
        let mut body = body(items, |_| None, false);
        for list in ["movies", "shows"] {
            for entry in body[list].as_array_mut().into_iter().flatten() {
                entry["to"] = json!("plantowatch");
            }
        }
        check(self.ask("sync/add-to-list", &[], Some(&body)).await?)?;
        Ok(())
    }

    /// Saves where the viewer left a video, `percent` of the way in.
    ///
    /// # Errors
    /// Fails when Simkl can't be reached, rejects the token or limits us.
    pub async fn place(&self, item: &Outgoing, percent: f64) -> anyhow::Result<()> {
        let body = place_body(item, percent);
        let answer = self.ask("scrobble/pause", &[], Some(&body)).await?;
        if matches!(answer.status().as_u16(), 404 | 409) {
            return Ok(());
        }
        check(answer)?;
        Ok(())
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;
    use crate::endpoint::fake::Fake;

    fn library() -> Value {
        json!({
            "movies": [
                {"status": "completed", "last_watched_at": "2025-05-01T10:00:00Z",
                 "movie": {"title": "Inception", "year": 2010, "ids": {"simkl": 1, "tmdb": "27205"}}},
                {"status": "plantowatch", "last_watched_at": null,
                 "movie": {"title": "Heat", "year": 1995, "ids": {"tmdb": "949"}}}
            ],
            "shows": [
                {"status": "watching", "last_watched_at": "2025-05-02T12:00:00Z",
                 "show": {"title": "Game of Thrones", "year": 2011, "ids": {"tmdb": "1399"}},
                 "seasons": [{"number": 1, "episodes": [
                    {"number": 1, "watched_at": "2025-04-02T12:00:00Z"}, {"number": 2}]}]}
            ],
            "anime": [
                {"status": "watching", "last_watched_at": "2025-05-02T12:00:00Z",
                 "show": {"title": "Bleach", "year": 2004, "ids": {"tmdb": "30984", "mal": "269"}},
                 "seasons": [{"number": 1, "episodes": [
                    {"number": 47, "tmdb": {"season": 2, "episode": 27}}]}]}
            ]
        })
    }

    #[tokio::test]
    async fn reads_films_series_and_anime() {
        let fake = Fake::start(SIMKL_API, |asked| {
            if asked.line.contains("/sync/activities") {
                (200, json!({"all": "2025-05-03T08:00:00Z"}))
            } else if asked.line.contains("/sync/all-items") {
                (200, library())
            } else {
                (
                    200,
                    json!([{"progress": 63, "paused_at": "2026-10-28T05:22:13Z", "type": "episode",
                    "episode": {"season": 1, "number": 3},
                    "anime": {"title": "Frieren", "year": 2023, "ids": {"tmdb": "209867"}}}]),
                )
            }
        })
        .await;
        let session = Session::open("cid".to_owned(), "tok".to_owned()).expect("session");
        let pulled = session.pull("", false).await.expect("pull").expect("new");
        let episodes: Vec<_> = pulled.progress.iter().map(|p| p.episode).collect();
        assert_eq!(
            episodes,
            [
                None,
                Some((1, 1)),
                Some((1, 2)),
                Some((2, 27)),
                Some((1, 3))
            ]
        );
        assert_eq!(pulled.progress[1].updated_at, 1_743_595_200);
        assert!(!pulled.progress[4].watched);
        assert_eq!(pulled.watchlist.len(), 1);
        assert_eq!(pulled.watchlist[0].name, "Heat");
        let asked = fake.asked();
        assert!(asked.iter().all(|a| a.line.starts_with("GET ")
            && a.line.contains("client_id=cid")
            && a.line.contains("app-name=sajilo")
            && a.auth == "Bearer tok"));

        // Nothing new: the library isn't read again.
        let again = session.pull(&pulled.activity, false).await.expect("pull");
        assert_eq!(again, None);
        assert_eq!(fake.asked().len(), asked.len() + 1);
    }

    #[tokio::test]
    async fn sends_what_simkl_expects() {
        let fake = Fake::start(SIMKL_API, |_| (201, json!({}))).await;
        let session = Session::open("cid".to_owned(), "tok".to_owned()).expect("session");
        let ids = Ids {
            tmdb: Some(30984),
            imdb: None,
        };
        let episode = |n| Outgoing {
            kind: TitleKind::Series,
            ids: ids.clone(),
            episode: Some((2, n)),
            at: 1_743_595_200,
        };
        session
            .history(&[episode(27), episode(28)], true)
            .await
            .expect("history");
        let whole = Outgoing {
            episode: None,
            ..episode(1)
        };
        session.plan_to_watch(&[whole]).await.expect("list");
        let sent: Vec<Value> = fake
            .asked()
            .iter()
            .map(|a| serde_json::from_str(&a.body).expect("json"))
            .collect();
        let show = &sent[0]["shows"][0];
        assert_eq!(sent[0]["shows"].as_array().map(Vec::len), Some(1));
        assert_eq!(show["use_tmdb_seasons"], json!(true));
        assert_eq!(show["seasons"][0]["episodes"][1]["number"], json!(28));
        assert_eq!(
            show["seasons"][0]["episodes"][0]["watched_at"],
            json!("2025-04-02T12:00:00Z")
        );
        assert_eq!(sent[1]["shows"][0]["to"], json!("plantowatch"));
    }

    #[tokio::test]
    async fn a_pin_waits_then_signs_in_or_runs_out() {
        let _fake = Fake::start(SIMKL_API, |asked| {
            let answer = if asked.line.contains("/pin/WAIT") {
                json!({"result": "KO", "message": "Authorization pending"})
            } else if asked.line.contains("/pin/DONE") {
                json!({"result": "OK", "access_token": "tok"})
            } else {
                json!({"result": "OK", "device_code": "d", "user_code": "NEW12",
                    "verification_url": "https://simkl.com/pin", "expires_in": 900, "interval": 5})
            };
            (200, answer)
        })
        .await;
        assert_eq!(start_pin("cid").await.expect("pin").user_code, "NEW12");
        assert_eq!(poll_pin("cid", "WAIT").await.expect("waits"), None);
        let done = poll_pin("cid", "DONE").await.expect("signs in");
        assert_eq!(done.as_deref(), Some("tok"));
        assert!(poll_pin("cid", "GONE").await.is_err());
    }
}
