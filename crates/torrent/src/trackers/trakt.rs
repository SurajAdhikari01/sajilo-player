//! Trakt: device sign-in, renewal, and two-way sync (`B2`).

use anyhow::Context as _;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Ids, Outgoing, Pulled, RemoteTitle, SignedOut, TrackerProgress, TraktAuth, body, http, iso,
    place_body, retry_after,
};
use crate::library::TitleKind;
use crate::stremio_import::parse_last_watched_secs;

const TRAKT_API: &str = "https://api.trakt.tv";
/// The most Trakt puts on a page.
const PAGE: usize = 250;
/// Stops a runaway sync; 50,000 plays are more than anyone's history.
const MAX_PAGES: usize = 200;
/// Tokens last from a day to a week; renew them an hour early.
const RENEW_BEFORE_SECS: u64 = 3600;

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

/// Token payload returned by `POST /oauth/device/token` and `/oauth/token`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct TraktToken {
    /// Bearer access token.
    pub access_token: String,
    /// Refresh token.
    pub refresh_token: String,
    /// Lifetime in seconds.
    pub expires_in: u64,
}

impl TraktToken {
    /// Puts the token into the saved account.
    pub fn store(self, auth: &mut TraktAuth, now: u64) {
        auth.access_token = self.access_token;
        auth.refresh_token = self.refresh_token;
        auth.expires_at = now.saturating_add(self.expires_in);
    }
}

/// Whether the token is about to run out and can be renewed.
#[must_use]
pub const fn needs_renewal(auth: &TraktAuth, now: u64) -> bool {
    !auth.refresh_token.is_empty() && now.saturating_add(RENEW_BEFORE_SECS) >= auth.expires_at
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Activities {
    all: String,
}

/// An entry of the history, the playback list or the watchlist.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Entry {
    watched_at: Option<String>,
    paused_at: Option<String>,
    progress: f64,
    movie: Option<Media>,
    show: Option<Media>,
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
struct Episode {
    season: u32,
    number: u32,
    runtime: Option<f64>,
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

impl Entry {
    fn listed(self) -> Option<RemoteTitle> {
        match (self.movie, self.show) {
            (Some(movie), _) => movie.title(TitleKind::Movie),
            (None, Some(show)) => show.title(TitleKind::Series),
            (None, None) => None,
        }
    }

    fn progress(self) -> Option<TrackerProgress> {
        let watched = self.watched_at.is_some();
        let at = self.watched_at.as_deref().or(self.paused_at.as_deref());
        let updated_at = parse_last_watched_secs(at);
        let fraction = self.progress / 100.0;
        let (title, episode, minutes) = match (self.movie, self.show, self.episode) {
            (Some(movie), _, _) => {
                let minutes = movie.runtime;
                (movie.title(TitleKind::Movie)?, None, minutes)
            }
            (None, Some(show), Some(ep)) => {
                let minutes = ep.runtime.or(show.runtime);
                let title = show.title(TitleKind::Series)?;
                (title, Some((ep.season, ep.number)), minutes)
            }
            _ => return None,
        };
        Some(TrackerProgress {
            title,
            episode,
            watched,
            fraction,
            runtime_secs: minutes.filter(|m| *m > 0.0).map(|m| m * 60.0),
            updated_at,
        })
    }
}

/// Turns an answer that isn't a success into what went wrong.
fn check(answer: reqwest::Response) -> anyhow::Result<reqwest::Response> {
    let status = answer.status();
    match status.as_u16() {
        _ if status.is_success() => Ok(answer),
        401 => Err(SignedOut.into()),
        420 => anyhow::bail!("your Trakt watchlist is full; Trakt limits free accounts"),
        429 => Err(retry_after(&answer).into()),
        _ => anyhow::bail!("Trakt returned HTTP {status}"),
    }
}

/// Starts Trakt device OAuth (`POST /oauth/device/code`).
///
/// # Errors
/// Fails when Trakt rejects the client id or the network fails.
pub async fn start_device_code(cid: &str) -> anyhow::Result<TraktDeviceCode> {
    let answer = oauth(cid, "device/code", &json!({ "client_id": cid })).await?;
    if answer.status().is_client_error() && answer.status().as_u16() != 429 {
        anyhow::bail!("Trakt doesn't know this Client ID; check it for typing mistakes");
    }
    let answer = check(answer)?;
    answer.json().await.context("parsing Trakt device code")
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
    let body = json!({ "code": device_code, "client_id": cid, "client_secret": secret });
    let answer = oauth(cid, "device/token", &body).await?;
    match answer.status().as_u16() {
        // Not entered yet, or asked too soon.
        400 | 429 => return Ok(None),
        401 | 403 => anyhow::bail!("Trakt turned the Client Secret down; check it"),
        404 | 409 | 410 => anyhow::bail!("the Trakt code ran out; connect again"),
        418 => anyhow::bail!("Sajilo was turned down on Trakt's page"),
        _ => {}
    }
    let answer = check(answer)?;
    Ok(Some(answer.json().await.context("parsing Trakt token")?))
}

async fn oauth(cid: &str, path: &str, body: &Value) -> anyhow::Result<reqwest::Response> {
    http()?
        .post(crate::endpoint::at(&format!("{TRAKT_API}/oauth/{path}")))
        .header("trakt-api-version", "2")
        .header("trakt-api-key", cid)
        .json(body)
        .send()
        .await
        .context("contacting Trakt")
}

/// Trakt as one signed-in viewer, renewing the sign-in when it runs out.
#[derive(Debug)]
pub struct Session {
    client: reqwest::Client,
    cid: String,
    auth: TraktAuth,
    /// The new sign-in, when it was renewed. It must be saved even when what
    /// followed failed: the old one no longer works.
    pub renewed: Option<TraktToken>,
}

impl Session {
    /// Opens a session, renewing a sign-in that is about to run out.
    ///
    /// # Errors
    /// Fails when Trakt can't be reached or ended the sign-in.
    pub async fn open(cid: String, auth: TraktAuth, now: u64) -> anyhow::Result<Self> {
        let mut session = Self {
            client: http()?,
            cid,
            auth,
            renewed: None,
        };
        if needs_renewal(&session.auth, now) {
            session.renew(now).await?;
        }
        Ok(session)
    }

    async fn renew(&mut self, now: u64) -> anyhow::Result<()> {
        let body = json!({
            "refresh_token": self.auth.refresh_token,
            "client_id": self.cid,
            "client_secret": client_secret(&self.auth.client_secret),
            "redirect_uri": "urn:ietf:wg:oauth:2.0:oob",
            "grant_type": "refresh_token",
        });
        let answer = oauth(&self.cid, "token", &body).await?;
        if matches!(answer.status().as_u16(), 400 | 401) {
            return Err(SignedOut.into());
        }
        let answer = check(answer)?;
        let token: TraktToken = answer.json().await.context("parsing Trakt token")?;
        token.clone().store(&mut self.auth, now);
        self.renewed = Some(token);
        Ok(())
    }

    /// Asks `path`, once more with a renewed sign-in if this one ended early.
    async fn ask(&mut self, path: &str, body: Option<&Value>) -> anyhow::Result<reqwest::Response> {
        let mut answer = self.send(path, body).await?;
        let renewable = self.renewed.is_none() && !self.auth.refresh_token.is_empty();
        if answer.status().as_u16() == 401 && renewable {
            self.renew(crate::library::now_secs()).await?;
            answer = self.send(path, body).await?;
        }
        Ok(answer)
    }

    async fn send(&self, path: &str, body: Option<&Value>) -> anyhow::Result<reqwest::Response> {
        let url = format!("{TRAKT_API}/{path}");
        let url = crate::endpoint::at(&url);
        let method = body.map_or(reqwest::Method::GET, |_| reqwest::Method::POST);
        let mut request = self.client.request(method, url);
        if let Some(body) = body {
            request = request.json(body);
        }
        request
            .header("trakt-api-version", "2")
            .header("trakt-api-key", &self.cid)
            .bearer_auth(&self.auth.access_token)
            .send()
            .await
            .context("contacting Trakt")
    }

    /// Every page of a list.
    async fn pages(&mut self, path: &str) -> anyhow::Result<Vec<Entry>> {
        let mut all = Vec::new();
        let sep = if path.contains('?') { '&' } else { '?' };
        for page in 1..=MAX_PAGES {
            let path = format!("{path}{sep}page={page}&limit={PAGE}");
            let answer = check(self.ask(&path, None).await?)?;
            let last = answer
                .headers()
                .get("x-pagination-page-count")
                .and_then(|v| v.to_str().ok()?.parse::<usize>().ok())
                .is_some_and(|count| page >= count);
            let found: Vec<Entry> = answer.json().await.context("parsing Trakt's list")?;
            let empty = found.is_empty();
            all.extend(found);
            if empty || last {
                break;
            }
        }
        Ok(all)
    }

    /// Reads what changed since the last sync: `None` when nothing did. `full`
    /// reads everything again, which also finds plays added with an old date.
    ///
    /// # Errors
    /// Fails when Trakt can't be reached, rejects the token or limits us.
    pub async fn pull(&mut self, full: bool) -> anyhow::Result<Option<Pulled>> {
        let answer = check(self.ask("sync/last_activities", None).await?)?;
        let activity: Activities = answer.json().await.context("parsing Trakt activities")?;
        let last = self.auth.last_activity.clone();
        if !full && !last.is_empty() && activity.all == last {
            return Ok(None);
        }
        let history = if full || last.is_empty() {
            "sync/history".to_owned()
        } else {
            format!("sync/history?start_at={last}")
        };
        let mut progress = self.pages(&history).await?;
        progress.extend(self.pages("sync/playback?extended=full").await?);
        let mut watchlist = self.pages("sync/watchlist/movies/added/asc").await?;
        watchlist.extend(self.pages("sync/watchlist/shows/added/asc").await?);
        Ok(Some(Pulled {
            activity: activity.all,
            progress: progress.into_iter().filter_map(Entry::progress).collect(),
            watchlist: watchlist.into_iter().filter_map(Entry::listed).collect(),
        }))
    }

    /// Adds videos to the history, or takes them out of it.
    ///
    /// # Errors
    /// Fails when Trakt can't be reached, rejects the token or limits us.
    pub async fn history(&mut self, items: &[Outgoing], add: bool) -> anyhow::Result<()> {
        let (path, body) = if add {
            let when = |at| if at == 0 { None } else { iso(at) };
            let when = |at| when(at).or_else(|| Some("unknown".to_owned()));
            ("sync/history", body(items, when, false))
        } else {
            ("sync/history/remove", body(items, |_| None, false))
        };
        check(self.ask(path, Some(&body)).await?)?;
        Ok(())
    }

    /// Adds titles to the watchlist, or takes them off it.
    ///
    /// # Errors
    /// Fails when Trakt can't be reached, rejects the token or the list is full.
    pub async fn watchlist(&mut self, items: &[Outgoing], add: bool) -> anyhow::Result<()> {
        let path = if add {
            "sync/watchlist"
        } else {
            "sync/watchlist/remove"
        };
        let body = body(items, |_| None, false);
        check(self.ask(path, Some(&body)).await?)?;
        Ok(())
    }

    /// Saves where the viewer left a video, `percent` of the way in.
    ///
    /// # Errors
    /// Fails when Trakt can't be reached, rejects the token or limits us.
    pub async fn place(&mut self, item: &Outgoing, percent: f64) -> anyhow::Result<()> {
        // From 80% on, `stop` counts as watched; Sajilo decides that itself.
        let action = if percent < 80.0 { "stop" } else { "pause" };
        let body = place_body(item, percent);
        let answer = self.ask(&format!("scrobble/{action}"), Some(&body)).await?;
        // Unknown to Trakt, just sent, or too early in the video to keep.
        if matches!(answer.status().as_u16(), 404 | 409 | 422) {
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

    fn auth(expires_at: u64) -> TraktAuth {
        TraktAuth {
            access_token: "old".to_owned(),
            refresh_token: "once".to_owned(),
            expires_at,
            client_secret: "secret".to_owned(),
            ..TraktAuth::default()
        }
    }

    fn answers(line: &str) -> (u16, Value) {
        let page_one = line.contains("page=1&");
        let list = if line.contains("/sync/history") && page_one {
            json!([
                {"watched_at": "2025-05-01T10:00:00.000Z", "type": "movie",
                 "movie": {"title": "Inception", "year": 2010, "ids": {"tmdb": 27205, "imdb": "tt1375666"}}},
                {"watched_at": "2025-05-02T12:00:00.000Z", "type": "episode",
                 "show": {"title": "Game of Thrones", "year": 2011, "ids": {"tmdb": 1399}},
                 "episode": {"season": 1, "number": 3}}
            ])
        } else if line.contains("/sync/playback") && page_one {
            json!([{"progress": 42.5, "paused_at": "2025-05-03T08:00:00.000Z", "type": "movie",
                "movie": {"title": "The Matrix", "year": 1999, "runtime": 136, "ids": {"tmdb": 603}}}])
        } else if line.contains("/sync/watchlist/movies") && page_one {
            json!([{"listed_at": "2025-05-03T08:00:00.000Z", "type": "movie",
                "movie": {"title": "Heat", "year": 1995, "ids": {"tmdb": 949}}}])
        } else {
            json!([])
        };
        (200, list)
    }

    #[tokio::test]
    async fn reads_everything_a_page_at_a_time() {
        let fake = Fake::start(TRAKT_API, |asked| {
            if asked.line.contains("last_activities") {
                return (200, json!({"all": "2025-05-03T08:00:00.000Z"}));
            }
            answers(&asked.line)
        })
        .await;
        let mut session = Session::open("cid".to_owned(), auth(u64::MAX), 0)
            .await
            .expect("session");
        let pulled = session.pull(false).await.expect("pull").expect("changes");
        assert_eq!(pulled.progress.len(), 3);
        assert_eq!(pulled.progress[0].title.name, "Inception");
        assert_eq!(pulled.progress[1].episode, Some((1, 3)));
        assert_eq!(pulled.progress[2].runtime_secs, Some(8160.0));
        assert!((pulled.progress[2].fraction - 0.425).abs() < 1e-9);
        assert_eq!(pulled.watchlist[0].name, "Heat");
        assert!(fake.was_asked("/sync/history?page=2&limit=250"));

        session.auth.last_activity = pulled.activity;
        assert_eq!(session.pull(false).await.expect("pull"), None);
    }

    #[tokio::test]
    async fn a_sign_in_that_runs_out_is_renewed_once() {
        let fake = Fake::start(TRAKT_API, |asked| {
            if asked.line.starts_with("POST /oauth/token") {
                return (
                    200,
                    json!({"access_token": "new", "refresh_token": "twice", "expires_in": 86400}),
                );
            }
            if asked.auth == "Bearer new" {
                (200, json!({}))
            } else {
                (401, json!({}))
            }
        })
        .await;
        // Trakt ended it early; the first request finds out.
        let mut session = Session::open("cid".to_owned(), auth(u64::MAX), 0)
            .await
            .expect("session");
        let film = Outgoing {
            kind: TitleKind::Movie,
            ids: Ids {
                tmdb: Some(603),
                imdb: None,
            },
            episode: None,
            at: 0,
        };
        session.history(&[film], true).await.expect("sent");
        let renewed = session.renewed.expect("renewed");
        assert_eq!(renewed.refresh_token, "twice");
        let asked = fake.asked();
        assert!(asked[1].body.contains("\"refresh_token\":\"once\""));
        assert!(asked[2].body.contains("\"watched_at\":\"unknown\""));

        // About to run out: renewed before anything is asked.
        let session = Session::open("cid".to_owned(), auth(1000), 500)
            .await
            .expect("session");
        assert_eq!(session.auth.expires_at, 86_900);
        assert!(!needs_renewal(&session.auth, 500));
    }

    #[tokio::test]
    async fn a_refused_renewal_ends_the_sign_in() {
        let _fake = Fake::start(TRAKT_API, |_| (400, json!({"error": "invalid_grant"}))).await;
        let failed = Session::open("cid".to_owned(), auth(1), 500)
            .await
            .expect_err("refused");
        assert!(failed.is::<SignedOut>());
    }
}
