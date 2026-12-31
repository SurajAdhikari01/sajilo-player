//! Home sharing's web routes, merged into the LAN server.
//!
//! Pages and the JSON API need a signed-in session (a cookie); the sign-in
//! page and the code the computer shows (`/pair/{code}`) make one. A
//! conversion's files are reached by its random id alone, because iPhones
//! fetch them from their own video player.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

mod browse;
mod gate;
mod marks;
mod party;
mod subs;

pub use browse::{FIND_GRACE, Finder, Getting, Want};
pub use marks::{Listed, Marked};

use super::gate::{DEVICE_COOKIE, Door, Gate, Knock, Known, Verdict};
use super::hls::{self, HlsJobs, JobState, Request};
use super::media::{ItemProgress, MediaItem};
use super::sessions::{Activity, Lockout, Session, Sessions, Watching};
use super::{Directory, TitleAccess, Who, pages};
use crate::library::now_secs;

/// The cookie that holds a device's session.
const COOKIE: &str = "sajilo_home";

/// A code from the computer works for this long.
const PAIR_FOR: u64 = 15 * 60;

/// The library as the server last heard it from the controller.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    /// Every video, by title then episode.
    pub items: Vec<MediaItem>,
    /// Each profile's place in each video: profile id → item key → progress.
    pub progress: HashMap<String, HashMap<String, ItemProgress>>,
    /// The library's titles, by id, for their pages.
    pub titles: HashMap<String, crate::library::Title>,
    /// Each profile's Watchlist, by title id. Devices call it My list.
    pub lists: HashMap<String, HashSet<String>>,
}

/// What a device reported, for the controller.
#[derive(Debug, Clone, PartialEq)]
pub enum HomeReport {
    /// Where someone is in a video.
    Progress(Played),
    /// Someone signed in or out, asked to join, or started watching
    /// together: the device list changed.
    Devices,
    /// Someone asked the computer to get an episode.
    Get(Box<Getting>),
    /// Someone marked a video watched or not.
    Marked(Marked),
    /// Someone put a title on My list, or took it off.
    Listed(Box<Listed>),
}

/// Where someone is in a video.
#[derive(Debug, Clone, PartialEq)]
pub struct Played {
    /// Who.
    pub who: Who,
    /// The device's session id.
    pub session: String,
    /// The video's title.
    pub title_id: String,
    /// The video's key within the title.
    pub video_key: String,
    /// Its torrent and file, if it's a torrent's.
    pub download: Option<(String, usize)>,
    /// Where it is, in seconds.
    pub position_secs: f64,
    /// Its length, in seconds.
    pub duration_secs: f64,
    /// Paused rather than playing.
    pub paused: bool,
}

/// State shared by the routes and the controller.
pub struct HomeShared {
    directory: RwLock<Directory>,
    catalog: RwLock<Catalog>,
    sessions: Mutex<Sessions>,
    sessions_path: Option<PathBuf>,
    lockout: Mutex<Lockout>,
    pair: Mutex<Option<(String, u64)>>,
    hls: HlsJobs,
    reports: mpsc::UnboundedSender<HomeReport>,
    gate: Mutex<Gate>,
    gate_path: Option<PathBuf>,
    parties: Mutex<super::party::Parties>,
    finder: RwLock<Finder>,
    found: Mutex<browse::Found>,
    /// Episodes devices asked for: (title id, key) → how it goes.
    wants: Mutex<HashMap<(String, String), Want>>,
    /// Subtitles found online for a video, by its key, until one is picked.
    subtitle_hits: Mutex<HashMap<String, Vec<crate::subtitles::SubtitleHit>>>,
    /// Openings and credits looked up this run, by video key.
    skips: Mutex<HashMap<String, crate::skipdb::Segments>>,
}

impl HomeShared {
    /// Sessions are kept in `sessions_path` between runs, when given.
    #[must_use]
    pub fn new(sessions_path: Option<PathBuf>, reports: mpsc::UnboundedSender<HomeReport>) -> Self {
        let root = std::env::temp_dir().join(format!("sajilo-home-{}", std::process::id()));
        let gate_path = sessions_path
            .as_deref()
            .map(|p| p.with_file_name("home-allowed-devices.json"));
        let sessions: Sessions = load(sessions_path.as_deref()).unwrap_or_default();
        let gate: Gate = load(gate_path.as_deref()).unwrap_or_default();
        Self {
            directory: RwLock::new(Directory::default()),
            catalog: RwLock::new(Catalog::default()),
            sessions: Mutex::new(sessions),
            sessions_path,
            lockout: Mutex::new(Lockout::default()),
            pair: Mutex::new(None),
            hls: HlsJobs::new(root),
            reports,
            gate: Mutex::new(gate),
            gate_path,
            parties: Mutex::new(super::party::Parties::default()),
            finder: RwLock::new(Finder::default()),
            found: Mutex::new(browse::Found::default()),
            wants: Mutex::new(HashMap::new()),
            subtitle_hits: Mutex::new(HashMap::new()),
            skips: Mutex::new(HashMap::new()),
        }
    }

    /// What the computer searches with, from its settings.
    pub fn set_finder(&self, finder: Finder) {
        if let Ok(mut current) = self.finder.write() {
            *current = finder;
        }
    }

    /// Episodes devices asked for and still waiting: (title id, key, since).
    #[must_use]
    pub fn finding(&self) -> Vec<(String, String, u64)> {
        self.wants
            .lock()
            .map(|w| {
                w.iter()
                    .filter_map(|((t, k), w)| match w {
                        Want::Finding(since) => Some((t.clone(), k.clone(), *since)),
                        Want::Failed => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The computer has the asked-for episode now (`None`), or gave up on it.
    pub fn settle_want(&self, title_id: &str, key: &str, failed: bool) {
        if let Ok(mut wants) = self.wants.lock() {
            let id = (title_id.to_owned(), key.to_owned());
            if failed {
                wants.insert(id, Want::Failed);
            } else {
                wants.remove(&id);
            }
        }
    }

    /// Devices asking to join, oldest first.
    #[must_use]
    pub fn knocks(&self) -> Vec<Knock> {
        self.gate
            .lock()
            .map(|g| g.waiting(now_secs()))
            .unwrap_or_default()
    }

    /// Devices allowed or blocked, newest first.
    #[must_use]
    pub fn known_devices(&self) -> Vec<Known> {
        self.gate.lock().map(|g| g.known()).unwrap_or_default()
    }

    /// Allows, blocks or forgets a known device. Blocking signs it out.
    pub fn judge_device(&self, id: &str, verdict: Verdict) {
        let judged = self
            .gate
            .lock()
            .is_ok_and(|mut g| g.judge(id, verdict, now_secs()));
        if judged {
            self.save_gate();
            self.devices_changed();
        }
    }

    /// Lets in, or turns away, the device asking with id `id`.
    pub fn answer_knock(&self, id: &str, allow: bool) {
        let answered = self
            .gate
            .lock()
            .is_ok_and(|mut g| g.answer(id, allow, now_secs()));
        if answered {
            self.save_gate();
            self.devices_changed();
        }
    }

    /// Forgets every allowed device.
    pub fn forget_devices(&self) {
        if let Ok(mut g) = self.gate.lock() {
            g.forget_all();
        }
        self.save_gate();
    }

    /// What the computer offers to watch together, for the profile in use
    /// there (`owner`): one video per title, newest first.
    #[must_use]
    pub fn party_picks(&self, owner: Option<&str>) -> Vec<MediaItem> {
        let Ok(catalog) = self.catalog.read() else {
            return Vec::new();
        };
        let empty = HashMap::new();
        let progress = owner
            .and_then(|o| catalog.progress.get(o))
            .unwrap_or(&empty);
        super::party::picks(&catalog.items, progress)
            .into_iter()
            .cloned()
            .collect()
    }

    /// The computer starts a group watching `key` from `play` (paused at
    /// the start so people can join first, or where the computer's player
    /// is). Returns its code.
    pub fn start_party_here(&self, key: &str, play: super::party::Play) -> Option<String> {
        use super::party::{COMPUTER, Member, Start};
        let item = self.item(key)?;
        let now = super::party::now_ms();
        let start = Start {
            session: COMPUTER.to_owned(),
            member: Member {
                name: "This computer".to_owned(),
                device: "Sajilo".to_owned(),
                seen_ms: 0,
                joined_ms: 0,
            },
            key: item.key.clone(),
            title_id: item.title_id.clone(),
            label: item.label(),
            play,
            together: true,
        };
        let id = self.parties.lock().ok()?.start(start, now);
        self.devices_changed();
        id
    }

    /// The computer plays or pauses group `id` for everyone, where it is now.
    pub fn steer_party(&self, id: &str, paused: bool) {
        let now = super::party::now_ms();
        if let Ok(mut parties) = self.parties.lock() {
            let Some(at) = parties.get(id).map(|p| p.expected_secs(now)) else {
                return;
            };
            let play = super::party::Play {
                position_secs: at,
                paused,
            };
            let _ = parties.steer(id, play, now);
        }
    }

    /// The computer's own player paused, played or skipped in group `id`:
    /// the same rules as a phone's. Returns the group's version after.
    pub fn tell_party(&self, id: &str, play: super::party::Play) -> Option<u64> {
        let now = super::party::now_ms();
        let mut parties = self.parties.lock().ok()?;
        parties
            .set(id, super::party::COMPUTER, play, now)
            .map(|p| p.version)
    }

    /// The computer joins group `id` to watch along. Returns the group.
    pub fn join_party_here(&self, id: &str) -> Option<super::party::Party> {
        use super::party::{COMPUTER, Member};
        let now = super::party::now_ms();
        let member = Member {
            name: "This computer".to_owned(),
            device: "Sajilo".to_owned(),
            seen_ms: 0,
            joined_ms: 0,
        };
        let party = self
            .parties
            .lock()
            .ok()?
            .join(id, COMPUTER, member, now)
            .cloned();
        self.devices_changed();
        party
    }

    /// Group `id` as it is now.
    #[must_use]
    pub fn party(&self, id: &str) -> Option<super::party::Party> {
        self.parties.lock().ok()?.get(id).cloned()
    }

    /// Ends group `id` for everyone.
    pub fn end_party(&self, id: &str) {
        if let Ok(mut parties) = self.parties.lock() {
            parties.end(id);
        }
        self.devices_changed();
    }

    /// Groups watching together now.
    #[must_use]
    pub fn parties(&self) -> Vec<super::party::Party> {
        self.parties
            .lock()
            .map(|mut p| {
                p.prune(super::party::now_ms());
                p.all().into_iter().cloned().collect()
            })
            .unwrap_or_default()
    }

    fn devices_changed(&self) {
        let _closed = self.reports.send(HomeReport::Devices);
    }

    fn save_gate(&self) {
        let Some(path) = &self.gate_path else {
            return;
        };
        let Ok(text) = self.gate.lock().map(|g| serde_json::to_vec(&*g)) else {
            return;
        };
        if let Ok(text) = text
            && let Err(e) = crate::library::write_atomically(path, &text)
        {
            tracing::warn!(error = %e, "saving home sharing's allowed devices");
        }
    }

    fn library_title(&self, id: &str) -> Option<crate::library::Title> {
        self.catalog.read().ok()?.titles.get(id).cloned()
    }

    /// `auth`'s place in each video, by item key.
    fn progress_of(&self, auth: &Auth) -> HashMap<String, ItemProgress> {
        match &auth.who {
            Who::Profile(id) => self
                .catalog
                .read()
                .ok()
                .and_then(|c| c.progress.get(id).cloned())
                .unwrap_or_default(),
            Who::Guest => self
                .sessions
                .lock()
                .ok()
                .and_then(|sessions| {
                    sessions.by_token.get(&auth.token).map(|session| {
                        session
                            .guest_progress
                            .iter()
                            .map(|(key, &(position_secs, duration_secs, at))| {
                                (
                                    key.clone(),
                                    ItemProgress {
                                        position_secs,
                                        duration_secs,
                                        watched: false,
                                        last_watched_at: at,
                                    },
                                )
                            })
                            .collect()
                    })
                })
                .unwrap_or_default(),
        }
    }

    /// Replaces who may sign in, signing out devices that no longer may.
    pub fn set_directory(&self, directory: Directory) {
        let changed = self.sessions.lock().is_ok_and(|mut sessions| {
            sessions.prune(|who| directory.access(who).is_some(), now_secs())
        });
        if let Ok(mut current) = self.directory.write() {
            *current = directory;
        }
        if changed {
            self.save_sessions();
            let _closed = self.reports.send(HomeReport::Devices);
        }
    }

    /// Replaces the library devices see.
    pub fn set_catalog(&self, catalog: Catalog) {
        if let Ok(mut current) = self.catalog.write() {
            *current = catalog;
        }
    }

    /// A code for the computer to show: signing in with it becomes the
    /// profile in use there. The same code is given for a while, so the code
    /// on screen keeps working.
    pub fn pair_code(&self) -> String {
        let now = now_secs();
        let Ok(mut pair) = self.pair.lock() else {
            return String::new();
        };
        match pair.as_ref() {
            Some((code, made)) if now.saturating_sub(*made) < PAIR_FOR / 2 => code.clone(),
            _ => {
                let code = crate::torznab_server::new_api_key();
                *pair = Some((code.clone(), now));
                code
            }
        }
    }

    fn pair_ok(&self, given: &str) -> bool {
        let now = now_secs();
        self.pair.lock().is_ok_and(|pair| {
            pair.as_ref().is_some_and(|(code, made)| {
                now.saturating_sub(*made) < PAIR_FOR && same_secret(given, code)
            })
        })
    }

    /// Every signed-in device, connected ones first.
    #[must_use]
    pub fn sessions(&self) -> Vec<Session> {
        let now = now_secs();
        self.sessions
            .lock()
            .map(|s| s.listed(now).into_iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Signs out the device with short id `id`.
    pub fn sign_out(&self, id: &str) {
        let removed = self
            .sessions
            .lock()
            .is_ok_and(|mut sessions| sessions.sign_out_id(id));
        if removed {
            self.hls.stop_viewer(id);
            self.save_sessions();
            let _closed = self.reports.send(HomeReport::Devices);
        }
    }

    /// Stops conversions nobody watches any more, and drops old knocks.
    pub fn reap(&self) {
        self.hls.reap();
        let dropped = self.gate.lock().is_ok_and(|mut g| g.prune(now_secs()));
        if dropped {
            self.devices_changed();
        }
    }

    fn save_sessions(&self) {
        let Some(path) = &self.sessions_path else {
            return;
        };
        let Ok(text) = self.sessions.lock().map(|s| serde_json::to_vec(&*s)) else {
            return;
        };
        if let Ok(text) = text
            && let Err(e) = crate::library::write_atomically(path, &text)
        {
            tracing::warn!(error = %e, "saving home sharing devices");
        }
    }

    /// The first video that `wanted` picks.
    pub fn find_item(&self, wanted: impl Fn(&MediaItem) -> bool) -> Option<MediaItem> {
        self.catalog
            .read()
            .ok()
            .and_then(|c| c.items.iter().find(|i| wanted(i)).cloned())
    }

    /// The video devices know by `key`.
    #[must_use]
    pub fn item(&self, key: &str) -> Option<MediaItem> {
        self.catalog
            .read()
            .ok()
            .and_then(|c| c.items.iter().find(|i| i.key == key).cloned())
    }

    /// The signed-in session behind `headers`, marked as seen.
    fn auth(&self, headers: &HeaderMap, from: SocketAddr) -> Option<Auth> {
        let token = cookie(headers, COOKIE)?;
        if let Some(device) = cookie(headers, DEVICE_COOKIE)
            && self.gate.lock().is_ok_and(|g| g.is_blocked(&device))
        {
            return None;
        }
        let directory = self.directory.read().ok()?;
        let mut sessions = self.sessions.lock().ok()?;
        let session = sessions.touch(&token, &from.ip().to_string(), now_secs())?;
        let who = session.who.clone();
        let id = session.id.clone();
        drop(sessions);
        let access = directory.access(&who)?.clone();
        let name = directory.name_of(&who);
        let member = match &who {
            Who::Profile(p) => directory.member(p),
            Who::Guest => None,
        };
        let avatar = member.map(|m| m.avatar);
        let browse = member.is_some_and(|m| m.browse);
        let kids = member.is_some_and(|m| m.kids);
        drop(directory);
        Some(Auth {
            token,
            id,
            who,
            access,
            name,
            avatar,
            browse,
            kids,
        })
    }

    fn sign_in(&self, who: Who, headers: &HeaderMap, from: SocketAddr) -> String {
        let token = crate::torznab_server::new_api_key();
        let agent = headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.sign_in(
                token.clone(),
                who,
                agent,
                &from.ip().to_string(),
                now_secs(),
            );
        }
        self.save_sessions();
        let _closed = self.reports.send(HomeReport::Devices);
        token
    }

    fn set_activity(&self, token: &str, activity: Activity) {
        if let Ok(mut sessions) = self.sessions.lock()
            && let Some(session) = sessions.by_token.get_mut(token)
        {
            session.activity = activity;
        }
    }
}

/// What was saved at `path`, if anything readable was.
fn load<T: serde::de::DeserializeOwned>(path: Option<&std::path::Path>) -> Option<T> {
    path.and_then(|p| std::fs::read(p).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

/// A request's signed-in session.
struct Auth {
    token: String,
    id: String,
    who: Who,
    access: TitleAccess,
    name: String,
    avatar: Option<u8>,
    /// The profile may find new titles (see `Auth::can_browse`).
    browse: bool,
    /// A Kids profile.
    kids: bool,
}

type Shared = Arc<HomeShared>;
type From = ConnectInfo<SocketAddr>;

/// The routes, with their state applied, ready to merge.
pub fn router(shared: Shared) -> Router {
    Router::new()
        .route("/", get(app))
        .route("/t/{id}", get(app))
        .route("/discover", get(app))
        .route("/search", get(app))
        .route("/play/{key}", get(app))
        .route("/app.js", get(script))
        .route("/hls.js", get(hls_script))
        .route("/app.css", get(style))
        .route("/manifest.webmanifest", get(manifest))
        .route("/icon.png", get(icon))
        .route("/pair/{code}", get(pair))
        .route("/api/profiles", get(profiles))
        .route("/api/signin", post(sign_in))
        .route("/api/signout", post(sign_out))
        .route("/api/me", get(me))
        .route("/api/library", get(library))
        .route("/api/start/{key}", post(start))
        .route("/api/played/{key}", post(progress))
        .route("/api/watched/{key}", post(marks::watched))
        .route("/api/list/{id}", post(marks::list))
        .route("/api/ping", post(ping))
        .route("/api/knock", post(gate::knock))
        .route("/api/discover", get(browse::discover))
        .route("/api/search", get(browse::search))
        .route("/api/title/{id}", get(browse::title))
        .route("/api/get", post(browse::get_episode))
        .route("/api/want", get(browse::want))
        .route("/api/subs/{key}", get(subs::list).post(subs::add))
        .route("/api/subs/{key}/find", get(subs::find))
        .route("/api/subs/{key}/{id}", get(subs::file))
        .route("/api/skip/{key}", get(subs::skip))
        .route("/api/party", post(party::start))
        .route("/api/parties", get(party::list))
        .route("/api/party/{id}", get(party::check).post(party::set))
        .route("/api/party/{id}/join", post(party::join))
        .route("/api/party/{id}/leave", post(party::leave))
        .route("/hls/{job}/{name}", get(hls_file))
        .with_state(shared)
}

/// The value of cookie `name` in `headers`.
fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_owned())
        .filter(|v| !v.is_empty())
}

/// Same length and every byte compared, so timing says nothing.
fn same_secret(given: &str, secret: &str) -> bool {
    given.len() == secret.len()
        && given
            .bytes()
            .zip(secret.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn with_cookie(response: Response, token: &str, max_age: u64) -> Response {
    set_cookie(response, COOKIE, token, max_age)
}

fn set_cookie(mut response: Response, name: &str, token: &str, max_age: u64) -> Response {
    let value = format!("{name}={token}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Lax");
    if let Ok(value) = HeaderValue::from_str(&value) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

/// `value` as a JSON response.
fn json(value: &impl Serialize) -> Response {
    serde_json::to_string(value).map_or_else(
        |_| StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        |text| typed(text.into_response(), "application/json"),
    )
}

/// A JSON `{"error": message}` with `status`.
fn error(status: StatusCode, message: &str) -> Response {
    (status, json(&serde_json::json!({ "error": message }))).into_response()
}

fn signed_out() -> Response {
    error(StatusCode::UNAUTHORIZED, "Sign in again.")
}

fn typed(mut response: Response, kind: &'static str) -> Response {
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    response
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn app(State(s): State<Shared>) -> Response {
    let name = s
        .directory
        .read()
        .map(|d| d.name.clone())
        .unwrap_or_default();
    no_store(Html(pages::shell(&name)).into_response())
}

/// For working on the web app: with `SAJILO_WEB_DIR` set to its folder
/// (`crates/torrent/src/home/web`), files are read from there on every
/// request, so a reload shows a change without rebuilding Sajilo.
fn web_file(name: &str, built_in: &'static str) -> Response {
    if let Some(dir) = std::env::var_os("SAJILO_WEB_DIR")
        && let Ok(text) = std::fs::read_to_string(std::path::Path::new(&dir).join(name))
    {
        return text.into_response();
    }
    built_in.into_response()
}

async fn script() -> Response {
    no_store(typed(
        web_file("app.js", pages::SCRIPT),
        "text/javascript; charset=utf-8",
    ))
}

async fn hls_script() -> Response {
    let mut response = typed(
        pages::HLS_SCRIPT.into_response(),
        "text/javascript; charset=utf-8",
    );
    // The page asks for it by version, so it never has to be asked for twice.
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    response
}

async fn style() -> Response {
    no_store(typed(
        web_file("app.css", pages::STYLE),
        "text/css; charset=utf-8",
    ))
}

async fn manifest(State(s): State<Shared>) -> Response {
    let name = s
        .directory
        .read()
        .map(|d| d.name.clone())
        .unwrap_or_default();
    typed(
        pages::manifest(&name).into_response(),
        "application/manifest+json",
    )
}

async fn icon() -> Response {
    typed(pages::ICON.into_response(), "image/png")
}

#[derive(Deserialize)]
struct PairQuery {
    play: Option<String>,
    at: Option<f64>,
    /// A watch party to join.
    party: Option<String>,
}

async fn pair(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(code): Path<String>,
    Query(query): Query<PairQuery>,
    headers: HeaderMap,
) -> Response {
    let party = query
        .party
        .as_deref()
        .filter(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_digit()));
    let next = match (&query.play, query.at) {
        (Some(key), _) if super::media::is_key(key) && party.is_some() => {
            format!("/play/{key}?party={}", party.unwrap_or_default())
        }
        (Some(key), Some(at)) if super::media::is_key(key) && at.is_finite() => {
            format!("/play/{key}?at={at:.0}")
        }
        (Some(key), _) if super::media::is_key(key) => format!("/play/{key}"),
        _ => "/".to_owned(),
    };
    let (device, new_device) = gate::device_of(&headers);
    let signed_in = s.auth(&headers, from);
    if !s.pair_ok(&code) {
        // A device signed in already needs no code.
        let to = if signed_in.is_some() {
            next.as_str()
        } else {
            "/?expired=1"
        };
        return gate::with_device(Redirect::to(to).into_response(), &device, new_device);
    }
    // Only someone in the room can scan the code: this device may join.
    s.allow_device(&device, &headers, from);
    let owner = s
        .directory
        .read()
        .ok()
        .and_then(|d| d.owner().map(|m| m.id.clone()));
    let Some(owner) = owner else {
        return gate::with_device(Redirect::to("/").into_response(), &device, new_device);
    };
    // The phone becomes whoever is using the computer.
    let who = Who::Profile(owner);
    if let Some(auth) = signed_in {
        if auth.who == who {
            return gate::with_device(Redirect::to(&next).into_response(), &device, new_device);
        }
        s.sign_out(&auth.id);
    }
    let token = s.sign_in(who, &headers, from);
    gate::with_device(
        with_cookie(
            Redirect::to(&next).into_response(),
            &token,
            super::sessions::FORGOTTEN_AFTER,
        ),
        &device,
        new_device,
    )
}

#[derive(Serialize)]
struct ProfileCard {
    id: String,
    name: String,
    avatar: u8,
    pin: bool,
}

async fn profiles(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    headers: HeaderMap,
) -> Response {
    let (device, new_device) = gate::device_of(&headers);
    let door = if s.auth(&headers, from).is_some() {
        Door::Open
    } else {
        s.door(&device)
    };
    let Ok(directory) = s.directory.read() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let open = door == Door::Open;
    let cards: Vec<ProfileCard> = directory
        .members
        .iter()
        .filter(|m| m.listed && open)
        .map(|m| ProfileCard {
            id: m.id.clone(),
            name: m.name.clone(),
            avatar: m.avatar,
            pin: m.pin.is_some(),
        })
        .collect();
    let body = serde_json::json!({
        "server": directory.name,
        "door": door.as_str(),
        "guest": open && directory.guest.is_some(),
        "profiles": cards,
    });
    drop(directory);
    gate::with_device(no_store(json(&body)), &device, new_device)
}

#[derive(Deserialize)]
struct SignIn {
    profile: String,
    #[serde(default)]
    pin: String,
}

async fn sign_in(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(form) = serde_json::from_slice::<SignIn>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (device, _) = gate::device_of(&headers);
    if s.auth(&headers, from).is_none() && s.door(&device) != Door::Open {
        return error(
            StatusCode::FORBIDDEN,
            "Ask the computer to let this device in first.",
        );
    }
    let who = if form.profile == "guest" {
        let guests = s.directory.read().is_ok_and(|d| d.guest.is_some());
        if !guests {
            return error(StatusCode::FORBIDDEN, "Guests can't sign in here.");
        }
        Who::Guest
    } else {
        let now = now_secs();
        if let Some(wait) = s
            .lockout
            .lock()
            .ok()
            .and_then(|l| l.wait(&form.profile, now))
        {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("Too many wrong PINs. Try again in {wait} seconds."),
            );
        }
        let member = s.directory.read().ok().and_then(|d| {
            d.member(&form.profile)
                .filter(|m| m.listed)
                .map(|m| m.pin.clone())
        });
        let Some(pin) = member else {
            return error(StatusCode::NOT_FOUND, "That profile isn't here any more.");
        };
        if let Some(stored) = pin {
            let given = crate::library::profiles::pin_hash(&form.profile, form.pin.trim());
            if !same_secret(&given, &stored) {
                if let Ok(mut lockout) = s.lockout.lock() {
                    lockout.failed(&form.profile, now);
                }
                return error(StatusCode::UNAUTHORIZED, "That PIN isn't right.");
            }
        }
        if let Ok(mut lockout) = s.lockout.lock() {
            lockout.succeeded(&form.profile);
        }
        Who::Profile(form.profile)
    };
    s.allow_device(&device, &headers, from);
    let token = s.sign_in(who, &headers, from);
    with_cookie(
        StatusCode::NO_CONTENT.into_response(),
        &token,
        super::sessions::FORGOTTEN_AFTER,
    )
}

async fn sign_out(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    headers: HeaderMap,
) -> Response {
    if let Some(auth) = s.auth(&headers, from) {
        s.sign_out(&auth.id);
    }
    with_cookie(StatusCode::NO_CONTENT.into_response(), "", 0)
}

async fn me(State(s): State<Shared>, ConnectInfo(from): From, headers: HeaderMap) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let server = s
        .directory
        .read()
        .map(|d| d.name.clone())
        .unwrap_or_default();
    // Devices signed in before devices had to ask are let in from now on.
    let (device, new_device) = gate::device_of(&headers);
    if s.gate.lock().is_ok_and(|g| !g.is_allowed(&device)) {
        s.allow_device(&device, &headers, from);
    }
    gate::with_device(
        no_store(json(&serde_json::json!({
            "id": auth.id,
            "name": auth.name,
            "avatar": auth.avatar,
            "guest": auth.who == Who::Guest,
            "browse": auth.can_browse(),
            "kids": auth.kids,
            "server": server,
        }))),
        &device,
        new_device,
    )
}

/// One video with where this viewer is in it.
#[derive(Serialize)]
struct Entry<'a> {
    #[serde(flatten)]
    item: &'a MediaItem,
    progress: Option<ItemProgress>,
}

async fn library(State(s): State<Shared>, ConnectInfo(from): From, headers: HeaderMap) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    s.set_activity(&auth.token, Activity::Browsing);
    let mine = s.progress_of(&auth);
    let Ok(catalog) = s.catalog.read() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let entries: Vec<Entry<'_>> = catalog
        .items
        .iter()
        .filter(|item| auth.access.allows(&item.title_id))
        .map(|item| Entry {
            item,
            progress: mine.get(&item.key).copied(),
        })
        .collect();
    let list = catalog.lists.get(auth.who.profile().unwrap_or_default());
    let mut listed: Vec<&crate::library::Title> = list
        .into_iter()
        .flatten()
        .filter(|id| auth.access.allows(id))
        .filter_map(|id| catalog.titles.get(id))
        .collect();
    listed.sort_by(|a, b| b.added_at.cmp(&a.added_at).then(a.name.cmp(&b.name)));
    let listed: Vec<serde_json::Value> = listed.into_iter().map(browse::title_card).collect();
    let response = no_store(json(
        &serde_json::json!({ "items": entries, "list": listed }),
    ));
    drop(catalog);
    response
}

/// The video `key` if `auth` may see it.
#[expect(
    clippy::result_large_err,
    reason = "the error is the response the handler sends"
)]
fn allowed_item(s: &HomeShared, auth: &Auth, key: &str) -> Result<MediaItem, Response> {
    match s.item(key) {
        Some(item) if auth.access.allows(&item.title_id) => Ok(item),
        _ => Err(error(
            StatusCode::NOT_FOUND,
            "That video isn't on the computer any more.",
        )),
    }
}

async fn start(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let request: Request = serde_json::from_slice(&body).unwrap_or_default();
    let item = match allowed_item(&s, &auth, &key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    s.hls.reap();
    s.set_activity(
        &auth.token,
        Activity::Watching(Watching {
            key: key.clone(),
            label: item.label(),
            position_secs: request.at,
            duration_secs: 0.0,
            paused: false,
        }),
    );
    match s.hls.start(&auth.id, &item, request).await {
        Ok(started) => no_store(json(&started)),
        Err(e) => {
            tracing::warn!(error = format!("{e:#}"), "device video");
            error(StatusCode::INTERNAL_SERVER_ERROR, &format!("{e:#}"))
        }
    }
}

#[derive(Deserialize)]
struct Report {
    position_secs: f64,
    #[serde(default)]
    duration_secs: f64,
    #[serde(default)]
    paused: bool,
}

async fn progress(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    if body.len() > 4096 {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Ok(report) = serde_json::from_slice::<Report>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let item = match allowed_item(&s, &auth, &key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    if !report.position_secs.is_finite() || report.position_secs < 0.0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let duration = if report.duration_secs.is_finite() {
        report.duration_secs.max(0.0)
    } else {
        0.0
    };
    let now = now_secs();
    if let Ok(mut sessions) = s.sessions.lock()
        && let Some(session) = sessions.by_token.get_mut(&auth.token)
    {
        session.activity = Activity::Watching(Watching {
            key: key.clone(),
            label: item.label(),
            position_secs: report.position_secs,
            duration_secs: duration,
            paused: report.paused,
        });
        if auth.who == Who::Guest {
            session
                .guest_progress
                .insert(key.clone(), (report.position_secs, duration, now));
        }
    }
    if let Who::Profile(profile) = &auth.who {
        if let Ok(mut catalog) = s.catalog.write() {
            let entry = catalog
                .progress
                .entry(profile.clone())
                .or_default()
                .entry(key)
                .or_default();
            entry.position_secs = report.position_secs;
            if duration > 0.0 {
                entry.duration_secs = duration;
            }
            entry.last_watched_at = now;
        }
        let _closed = s.reports.send(HomeReport::Progress(Played {
            who: auth.who.clone(),
            session: auth.id.clone(),
            title_id: item.title_id.clone(),
            video_key: item.video_key.clone(),
            download: item.download,
            position_secs: report.position_secs,
            duration_secs: duration,
            paused: report.paused,
        }));
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn ping(State(s): State<Shared>, ConnectInfo(from): From, headers: HeaderMap) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    s.set_activity(&auth.token, Activity::Browsing);
    s.hls.stop_viewer(&auth.id);
    StatusCode::NO_CONTENT.into_response()
}

async fn hls_file(State(s): State<Shared>, Path((job, name)): Path<(String, String)>) -> Response {
    let Some(path) = s.hls.file(&job, &name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // The first piece can take a while: the torrent may still be fetching it.
    let wait = if name == "index.m3u8" {
        Duration::from_secs(90)
    } else {
        Duration::from_secs(30)
    };
    let failed = || matches!(s.hls.state(&job), JobState::Failed(_) | JobState::Gone);
    if !hls::wait_for(&path, wait, failed).await {
        return match s.hls.state(&job) {
            JobState::Failed(why) => {
                tracing::warn!(why, "device video conversion failed");
                error(StatusCode::INTERNAL_SERVER_ERROR, &why)
            }
            _ => error(StatusCode::NOT_FOUND, "The video isn't ready yet."),
        };
    }
    let Ok(bytes) = tokio::fs::read(&path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = super::media::content_type(&name);
    if name == "index.m3u8" {
        let text = start_at_beginning(&String::from_utf8_lossy(&bytes));
        return no_store(typed(text.into_response(), kind));
    }
    let response = typed(bytes.into_response(), kind);
    if std::path::Path::new(&name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("vtt"))
    {
        no_store(response)
    } else {
        response
    }
}

/// A growing playlist looks live, and players start live video near its end.
/// `EXT-X-START` makes them start at the beginning instead.
#[must_use]
pub fn start_at_beginning(playlist: &str) -> String {
    if playlist.contains("#EXT-X-START") {
        return playlist.to_owned();
    }
    playlist.replacen(
        "#EXTM3U\n",
        "#EXTM3U\n#EXT-X-START:TIME-OFFSET=0,PRECISE=YES\n",
        1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlists_start_at_the_beginning() {
        let out = start_at_beginning("#EXTM3U\n#EXT-X-VERSION:7\n");
        assert_eq!(
            out,
            "#EXTM3U\n#EXT-X-START:TIME-OFFSET=0,PRECISE=YES\n#EXT-X-VERSION:7\n"
        );
        assert_eq!(start_at_beginning(&out), out);
    }

    #[test]
    fn cookies_are_found_among_others() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; sajilo_home=abc; b=2"),
        );
        assert_eq!(cookie(&headers, COOKIE).as_deref(), Some("abc"));
        assert_eq!(cookie(&headers, "nope"), None);
        headers.insert(header::COOKIE, HeaderValue::from_static("sajilo_home="));
        assert_eq!(cookie(&headers, COOKIE), None);
    }

    #[test]
    fn secrets_compare_exactly() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abd", "abc"));
        assert!(!same_secret("ab", "abc"));
    }

    #[test]
    fn the_computers_code_lasts_a_while() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let shared = HomeShared::new(None, tx);
        let code = shared.pair_code();
        assert_eq!(shared.pair_code(), code);
        assert!(shared.pair_ok(&code));
        assert!(!shared.pair_ok("wrong"));
    }
}
