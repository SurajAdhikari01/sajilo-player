//! Media servers (Jellyfin, Emby, Plex) and `WebDAV` shares: signing in,
//! keeping their videos in the library, and telling a server where the viewer
//! is in one of its videos.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::library::{
    LocalFile, Location, MOVIE_KEY, Progress, Title, TitleKind, episode_key, now_secs,
};
use crate::mediaserver::{
    self, MediaServer, PlayState, ServerItem, ServerKind, ServerVideo, jellyfin, plex,
};

use super::local::{Lookup, local_id};
use super::{CatalogReply, Controller};

/// How often servers and shares are read again by themselves.
const SYNC_EVERY: Duration = Duration::from_secs(30 * 60);
/// The first time waits until the app has settled.
const FIRST_SYNC: Duration = Duration::from_secs(45);
/// How often a server hears where the viewer is.
const REPORT_EVERY: Duration = Duration::from_secs(10);

/// What was found on one server or share.
pub(super) struct ServerSyncOutcome {
    /// The server or share.
    source: String,
    /// Its name.
    name: String,
    /// The server as it answered: signed in, at the address that works.
    server: Option<MediaServer>,
    files: Vec<LocalFile>,
    titles: Vec<ServerSyncTitle>,
    /// Whether everything on it could be read; if not, videos missing from
    /// `files` stay.
    complete: bool,
}

struct ServerSyncTitle {
    id: String,
    kind: TitleKind,
    name: String,
    imdb_id: Option<String>,
    tmdb_id: Option<u64>,
    progress: Vec<(String, Progress)>,
    /// How to look it up, when only its files name it.
    lookup: Option<Lookup>,
}

/// A server's video that is playing.
#[derive(Clone)]
struct Reported {
    title: String,
    key: String,
    server: MediaServer,
    item: String,
    at: Instant,
}

/// What the controller remembers about servers between looks.
pub(super) struct Desk {
    next_sync: Instant,
    /// Syncs still running.
    running: usize,
    /// The last run was asked for, so its result is worth a message.
    by_hand: bool,
    /// What the message says at the end of a run.
    found: usize,
    failed: Vec<String>,
    playing: Option<Reported>,
}

impl Desk {
    pub(super) fn new() -> Self {
        Self {
            next_sync: Instant::now() + FIRST_SYNC,
            running: 0,
            by_hand: false,
            found: 0,
            failed: Vec::new(),
            playing: None,
        }
    }
}

impl Controller {
    pub(super) fn add_media_server(
        &mut self,
        kind: ServerKind,
        url: String,
        username: String,
        password: String,
    ) {
        if self.servers_busy {
            return;
        }
        self.servers_busy = true;
        self.servers_message = Some(format!("Connecting to {}…", kind.name()));
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = async {
                let server = match kind {
                    ServerKind::Jellyfin | ServerKind::Emby => {
                        jellyfin::authenticate(kind, &url, &username, &password).await?
                    }
                    ServerKind::Plex => {
                        let clean = url.trim().trim_end_matches('/').to_owned();
                        anyhow::ensure!(!clean.is_empty(), "Plex server URL is required");
                        anyhow::ensure!(!password.trim().is_empty(), "X-Plex-Token is required");
                        anyhow::ensure!(
                            clean.starts_with("http://") || clean.starts_with("https://"),
                            "server URL must start with http:// or https://"
                        );
                        MediaServer {
                            id: format!("plex:{clean}"),
                            kind: ServerKind::Plex,
                            name: if username.trim().is_empty() {
                                "Plex".to_owned()
                            } else {
                                username.trim().to_owned()
                            },
                            url: clean,
                            user_id: String::new(),
                            token: password.trim().to_owned(),
                            other_urls: Vec::new(),
                        }
                    }
                };
                sync_one(server).await
            }
            .await;
            let res = res.map_err(|e| (kind.name().to_owned(), e));
            let _ = tx.send(CatalogReply::MediaServerSync(res)).await;
        });
        self.start_sync(1, true);
    }

    fn start_sync(&mut self, count: usize, by_hand: bool) {
        self.servers_busy = true;
        self.server_desk.running = count;
        self.server_desk.by_hand = by_hand;
        self.server_desk.found = 0;
        self.server_desk.failed.clear();
        self.server_desk.next_sync = Instant::now() + SYNC_EVERY;
    }

    pub(super) fn start_plex_auth(&mut self) {
        if self.servers_busy {
            return;
        }
        self.servers_busy = true;
        self.servers_message = Some("Requesting Plex PIN…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = plex::start_pin_auth("sajilo-desktop")
                .await
                .map_err(|e| crate::plain::why(&e));
            let _ = tx.send(CatalogReply::PlexPin(res)).await;
        });
    }

    pub(super) fn poll_plex_auth(&mut self) {
        let Some(pin) = self.plex_pending.clone() else {
            return;
        };
        if self.servers_busy {
            return;
        }
        self.servers_busy = true;
        self.servers_message = Some("Checking Plex authorization…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = async {
                let Some(token) = plex::poll_pin_auth("sajilo-desktop", pin.id).await? else {
                    return Ok(Vec::new());
                };
                plex::discover_servers("sajilo-desktop", &token).await
            }
            .await
            .map_err(|e| crate::plain::why(&e));
            let _ = tx.send(CatalogReply::PlexAuthed(res)).await;
        });
    }

    pub(super) fn finish_plex_pin(&mut self, result: Result<plex::PlexPin, String>) {
        self.servers_busy = false;
        match result {
            Ok(pin) => {
                self.servers_message = Some(format!(
                    "Enter Plex PIN {} in your browser, then click Check.",
                    pin.code
                ));
                self.plex_pending = Some(pin);
            }
            Err(e) => self.servers_message = Some(format!("Plex sign-in failed: {e}")),
        }
    }

    pub(super) fn finish_plex_authed(&mut self, result: Result<Vec<MediaServer>, String>) {
        self.servers_busy = false;
        match result {
            Ok(servers) if servers.is_empty() => {
                self.servers_message = Some(
                    "Plex sign-in is still pending; complete it in your browser first.".to_owned(),
                );
            }
            Ok(servers) => {
                self.plex_pending = None;
                let count = servers.len();
                for srv in servers {
                    self.library.settings.servers.retain(|s| s.id != srv.id);
                    self.library.settings.servers.push(srv);
                }
                self.dirty = true;
                self.servers_message = Some(format!("Connected {count} Plex server(s); syncing…"));
                self.sync_media_servers(true);
            }
            Err(e) => self.servers_message = Some(format!("Plex sign-in failed: {e}")),
        }
    }

    pub(super) fn remove_media_server(&mut self, id: &str) {
        self.library.settings.servers.retain(|s| s.id != id);
        self.library
            .files
            .retain(|f| f.server_id.as_deref() != Some(id));
        self.servers_message = None;
        self.dirty = true;
    }

    pub(super) fn add_webdav_share(
        &mut self,
        name: &str,
        url: &str,
        username: &str,
        password: String,
    ) {
        if self.servers_busy {
            return;
        }
        let clean_url = url.trim().trim_end_matches('/').to_owned();
        let share = crate::webdav::WebDavShare {
            id: format!("webdav:{clean_url}"),
            name: if name.trim().is_empty() {
                clean_url.clone()
            } else {
                name.trim().to_owned()
            },
            url: clean_url,
            username: username.trim().to_owned(),
            password,
        };
        self.library
            .settings
            .webdav_shares
            .retain(|s| s.id != share.id);
        self.library.settings.webdav_shares.push(share.clone());
        self.dirty = true;
        self.servers_message = Some(format!("Scanning {}…", share.name));
        self.start_sync(1, true);
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = sync_webdav(&share)
                .await
                .map_err(|e| (share.name.clone(), e));
            let _ = tx.send(CatalogReply::MediaServerSync(res)).await;
        });
    }

    pub(super) fn remove_webdav_share(&mut self, id: &str) {
        self.library.settings.webdav_shares.retain(|s| s.id != id);
        self.library
            .files
            .retain(|f| f.server_id.as_deref() != Some(id));
        self.servers_message = None;
        self.dirty = true;
    }

    /// Reads every server and share again.
    pub(super) fn sync_media_servers(&mut self, by_hand: bool) {
        let settings = &self.library.settings;
        let count = settings.servers.len() + settings.webdav_shares.len();
        if self.servers_busy || count == 0 {
            return;
        }
        let tx = &self.catalog_tx;
        for server in settings.servers.clone() {
            let tx = tx.clone();
            tokio::spawn(async move {
                let name = server.name.clone();
                let res = sync_one(server).await.map_err(|e| (name, e));
                let _ = tx.send(CatalogReply::MediaServerSync(res)).await;
            });
        }
        for share in settings.webdav_shares.clone() {
            let tx = tx.clone();
            tokio::spawn(async move {
                let res = sync_webdav(&share)
                    .await
                    .map_err(|e| (share.name.clone(), e));
                let _ = tx.send(CatalogReply::MediaServerSync(res)).await;
            });
        }
        if by_hand {
            self.servers_message = Some("Syncing…".to_owned());
        }
        self.start_sync(count, by_hand);
    }

    pub(super) fn finish_media_server_sync(
        &mut self,
        result: Result<ServerSyncOutcome, (String, anyhow::Error)>,
    ) {
        let desk = &mut self.server_desk;
        desk.running = desk.running.saturating_sub(1);
        match result {
            Ok(outcome) => {
                desk.found += outcome.files.len();
                if !outcome.complete {
                    desk.failed
                        .push(format!("{}: some folders couldn't be read", outcome.name));
                }
                self.take_in(outcome);
            }
            Err((name, e)) => {
                tracing::warn!(name, error = format!("{e:#}"), "reading a media server");
                desk.failed.push(format!("{name}: {e:#}"));
            }
        }
        let desk = &self.server_desk;
        if desk.running == 0 {
            self.servers_busy = false;
            self.servers_message = if !desk.failed.is_empty() {
                Some(desk.failed.join(" · "))
            } else if desk.by_hand {
                Some(format!("Synced {} videos", desk.found))
            } else {
                None
            };
        }
    }

    /// Puts what a server or share has into the library.
    fn take_in(&mut self, outcome: ServerSyncOutcome) {
        let settings = &mut self.library.settings;
        if let Some(server) = outcome.server {
            if let Some(known) = settings.servers.iter_mut().find(|s| s.id == server.id) {
                *known = server;
            } else {
                settings.servers.push(server);
            }
        } else if !settings
            .webdav_shares
            .iter()
            .any(|s| s.id == outcome.source)
        {
            // Removed while it was being read.
            return;
        }
        let ours = |f: &LocalFile| f.server_id.as_deref() == Some(outcome.source.as_str());
        // A title found by its files' name may have been matched since: those
        // files stay with the title they were matched to.
        let matched: std::collections::HashMap<PathBuf, String> = self
            .library
            .files
            .iter()
            .filter(|f| ours(f) && self.library.title(&f.title_id).is_some())
            .map(|f| (f.path.clone(), f.title_id.clone()))
            .collect();
        let mut renamed = std::collections::HashMap::new();
        let mut files = outcome.files;
        for file in files.iter_mut().filter(|f| f.item_id.is_none()) {
            if let Some(id) = matched.get(&file.path) {
                renamed.insert(
                    std::mem::replace(&mut file.title_id, id.clone()),
                    id.clone(),
                );
            }
        }
        let found: HashSet<&PathBuf> = files.iter().map(|f| &f.path).collect();
        self.library
            .files
            .retain(|f| !ours(f) || (!outcome.complete && !found.contains(&f.path)));
        self.library.files.extend(files);

        let mut without_poster = Vec::new();
        for title in outcome.titles {
            let id = renamed.remove(&title.id).unwrap_or(title.id);
            if let Some((tmdb, kind)) = title.tmdb_id.map(|t| (t, title.kind))
                && self
                    .library
                    .title(&id)
                    .and_then(|t| t.metadata.as_ref()?.poster_url.as_ref())
                    .is_none()
            {
                without_poster.push((id.clone(), kind, tmdb));
            }
            join_title(
                &mut self.library.titles,
                &id,
                title.kind,
                title.name,
                title.imdb_id,
            );
            if let Some(known) = self.library.title_mut(&id) {
                for (key, progress) in title.progress {
                    let last = progress.last_watched_at;
                    let mine = known.progress.entry(key).or_default();
                    mine.merge(progress);
                    known.last_watched_at = known.last_watched_at.max(last);
                }
            }
            if let Some(lookup) = title.lookup {
                self.request_local_metadata(&id, lookup);
            }
        }
        self.fetch_posters(without_poster);
        self.dirty = true;
    }

    /// Once a second: tells a server where the viewer is in its video, and
    /// reads servers again when it is time.
    pub(super) fn tick_servers(&mut self) {
        let now = Instant::now();
        let playing = self.playing_key().filter(|_| self.private.is_none());
        let known = self.server_desk.playing.take();
        let same = known.as_ref().is_some_and(|r| {
            playing
                .as_ref()
                .is_some_and(|(title, key)| *title == r.title && *key == r.key)
        });
        if let Some(mut reported) = known {
            if !same {
                self.report_left(&reported);
            } else if now >= reported.at + REPORT_EVERY {
                reported.at = now;
                self.report_place(&reported, PlayState::Progress);
                self.server_desk.playing = Some(reported);
            } else {
                self.server_desk.playing = Some(reported);
            }
        }
        if !same && let Some((title, key)) = playing {
            self.server_desk.playing = self.on_a_server(title, key, now);
            if let Some(reported) = &self.server_desk.playing {
                self.report_place(reported, PlayState::Started);
            }
        }
        if now >= self.server_desk.next_sync && self.server_desk.playing.is_none() {
            self.server_desk.next_sync = now + SYNC_EVERY;
            self.sync_media_servers(false);
        }
    }

    /// The server that has the video playing, if one does.
    fn on_a_server(&self, title: String, key: String, at: Instant) -> Option<Reported> {
        let file = self
            .library
            .files
            .iter()
            .find(|f| f.item_id.is_some() && f.title_id == title && f.key == key)?;
        let server = self
            .library
            .settings
            .servers
            .iter()
            .find(|s| Some(&s.id) == file.server_id.as_ref())?
            .clone();
        let item = file.item_id.clone()?;
        Some(Reported {
            title,
            key,
            server,
            item,
            at,
        })
    }

    fn place_in(&self, reported: &Reported) -> Option<&Progress> {
        self.library
            .title(&reported.title)?
            .progress
            .get(&reported.key)
    }

    fn report_place(&self, reported: &Reported, state: PlayState) {
        let (position, duration) = self
            .place_in(reported)
            .map_or((0.0, 0.0), |p| (p.position_secs, p.duration_secs));
        let Reported { server, item, .. } = reported.clone();
        tokio::spawn(async move {
            if let Err(e) = mediaserver::report(&server, &item, state, position, duration).await {
                tracing::debug!(error = format!("{e:#}"), "telling a media server");
            }
        });
    }

    fn report_left(&self, reported: &Reported) {
        let task = left(reported.clone(), self.place_in(reported).cloned());
        tokio::spawn(task);
    }

    /// The app is closing: the server still hears where the viewer was.
    pub(super) async fn close_servers(&mut self) {
        if let Some(reported) = self.server_desk.playing.take() {
            let progress = self.place_in(&reported).cloned();
            let told = left(reported, progress);
            if tokio::time::timeout(Duration::from_secs(2), told)
                .await
                .is_err()
            {
                tracing::info!("closing before a media server answered");
            }
        }
    }
}

/// Tells a server that its video was left, and whether it was watched.
async fn left(reported: Reported, progress: Option<Progress>) {
    let progress = progress.unwrap_or_default();
    let Reported { server, item, .. } = &reported;
    let (place, length) = (progress.position_secs, progress.duration_secs);
    let stopped = mediaserver::report(server, item, PlayState::Stopped, place, length).await;
    let told = if progress.watched {
        // After "stopped", which would leave a place to resume.
        mediaserver::report(server, item, PlayState::Finished, place, length).await
    } else {
        stopped
    };
    if let Err(e) = told {
        tracing::warn!(error = format!("{e:#}"), "telling a media server");
    }
}

/// Adds the title when it is new.
fn join_title(
    titles: &mut Vec<Title>,
    id: &str,
    kind: TitleKind,
    name: String,
    imdb_id: Option<String>,
) {
    if !titles.iter().any(|t| t.id == id) {
        titles.push(Title {
            id: id.to_owned(),
            kind,
            name,
            imdb_id,
            added_at: now_secs(),
            ..Title::default()
        });
    }
}

/// What a server knows of the viewer's progress, when it knows anything. It
/// carries the server's own date, so an old place never beats a newer one here.
fn progress_of(video: &ServerVideo) -> Option<Progress> {
    (video.played || video.position_secs > 0.0).then(|| Progress {
        watched: video.played,
        position_secs: if video.played {
            0.0
        } else {
            video.position_secs
        },
        duration_secs: video.duration_secs,
        last_watched_at: video.seen_at,
        ..Progress::default()
    })
}

async fn sync_one(mut server: MediaServer) -> anyhow::Result<ServerSyncOutcome> {
    if server.kind == ServerKind::Plex {
        plex::reach(&mut server).await;
    }
    let items = mediaserver::list_items(&server).await?;
    let mut complete = true;
    let series: Vec<String> = items
        .iter()
        .filter(|i| i.kind == TitleKind::Series)
        .map(|i| i.item_id.clone())
        .collect();
    let asked = series.len();
    let episodes: std::collections::HashMap<_, _> =
        crate::stremio_import::look_up(series, |item| {
            let server = server.clone();
            async move {
                match mediaserver::list_episodes(&server, &item).await {
                    Ok(found) => Some((item, found)),
                    Err(e) => {
                        tracing::warn!(error = format!("{e:#}"), "listing a series");
                        None
                    }
                }
            }
        })
        .await
        .into_iter()
        .collect();
    complete &= episodes.len() == asked;

    let (mut files, mut titles) = (Vec::new(), Vec::new());
    for item in items {
        let ServerItem {
            item_id,
            title_id,
            tmdb_id,
            imdb_id,
            kind,
            name,
            video,
        } = item;
        let film = video.map(|v| (MOVIE_KEY.to_owned(), v));
        let numbered = episodes.get(&item_id).into_iter().flatten();
        let videos = numbered.map(|e| (episode_key(e.season, e.episode), e.video.clone()));
        let mut progress = Vec::new();
        for (key, video) in film.into_iter().chain(videos) {
            progress.extend(progress_of(&video).map(|p| (key.clone(), p)));
            files.push(LocalFile {
                root: PathBuf::from(&server.id),
                path: PathBuf::from(&video.item_id),
                location: Some(Location::Url(video.url)),
                server_id: Some(server.id.clone()),
                item_id: Some(video.item_id),
                title_id: title_id.clone(),
                key,
                size: 0,
            });
        }
        titles.push(ServerSyncTitle {
            id: title_id,
            kind,
            name,
            imdb_id,
            tmdb_id,
            progress,
            lookup: None,
        });
    }
    Ok(ServerSyncOutcome {
        source: server.id.clone(),
        name: server.name.clone(),
        server: Some(server),
        files,
        titles,
        complete,
    })
}

async fn sync_webdav(share: &crate::webdav::WebDavShare) -> anyhow::Result<ServerSyncOutcome> {
    let listing = crate::webdav::list_videos(share).await?;
    let mut found = Vec::new();
    let mut by_path = std::collections::HashMap::new();
    for video in &listing.videos {
        let relative = crate::local::title_path(&video.path).to_owned();
        by_path.entry(relative.clone()).or_insert(video);
        found.push(crate::local::Found {
            relative,
            size: video.size,
        });
    }
    let (mut files, mut titles) = (Vec::new(), Vec::new());
    for group in crate::local::group(crate::local::FolderKind::Mixed, &found) {
        let title_id = group.tmdb_id.map_or_else(
            || local_id(group.kind, &group.name, group.year),
            |tmdb| format!("tmdb:{}:{tmdb}", group.kind.tmdb()),
        );
        let mut seasons: Vec<u32> = Vec::new();
        for (key, relative, size) in group.videos {
            let Some(video) = by_path.get(&relative) else {
                continue;
            };
            seasons.extend(key.split_once(':').and_then(|(s, _)| s.parse::<u32>().ok()));
            files.push(LocalFile {
                root: PathBuf::from(&share.id),
                path: PathBuf::from(&video.path),
                location: Some(Location::Url(video.url.clone())),
                server_id: Some(share.id.clone()),
                item_id: None,
                title_id: title_id.clone(),
                key,
                size,
            });
        }
        titles.push(ServerSyncTitle {
            id: title_id,
            kind: group.kind,
            name: group.name.clone(),
            imdb_id: group.imdb_id,
            tmdb_id: None,
            progress: Vec::new(),
            lookup: Some(Lookup {
                kind: group.kind,
                name: group.name,
                year: group.year,
                hint: group.tmdb_id,
                seasons,
            }),
        });
    }
    Ok(ServerSyncOutcome {
        source: share.id.clone(),
        name: share.name.clone(),
        server: None,
        files,
        titles,
        complete: listing.complete,
    })
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;
    use crate::endpoint::fake::Fake;

    #[test]
    fn an_old_place_on_a_server_never_beats_a_newer_one_here() {
        let mut here = Progress {
            position_secs: 2400.0,
            duration_secs: 7200.0,
            last_watched_at: 500,
            ..Progress::default()
        };
        let mut there = ServerVideo {
            item_id: "1".to_owned(),
            url: String::new(),
            played: false,
            position_secs: 600.0,
            duration_secs: 0.0,
            seen_at: 400,
        };
        here.merge(progress_of(&there).expect("a place"));
        assert!((here.position_secs - 2400.0).abs() < 1e-9);
        there.seen_at = 600;
        here.merge(progress_of(&there).expect("a place"));
        assert!((here.position_secs - 600.0).abs() < 1e-9);
        assert!(
            (here.duration_secs - 7200.0).abs() < 1e-9,
            "the length is kept"
        );
        there.position_secs = 0.0;
        assert_eq!(progress_of(&there), None);
    }

    #[tokio::test]
    async fn a_series_that_cannot_be_read_makes_the_sync_incomplete() {
        let _fake = Fake::start("https://jellyfin.test", |asked| {
            if asked.line.contains("/Items") {
                (200, serde_json::json!({"Items": [
                    {"Id": "a", "Name": "Dark", "Type": "Series", "ProviderIds": {"Tmdb": "1"}},
                    {"Id": "b", "Name": "Lost", "Type": "Series", "ProviderIds": {"Tmdb": "2"}}
                ]}))
            } else if asked.line.contains("/Shows/a/") {
                (200, serde_json::json!({"Items": [
                    {"Id": "a1", "ParentIndexNumber": 1, "IndexNumber": 1, "UserData": {"Played": true}}
                ]}))
            } else {
                (500, serde_json::json!({}))
            }
        })
        .await;
        let server = MediaServer {
            id: "jellyfin:test".to_owned(),
            url: crate::endpoint::at("https://jellyfin.test"),
            user_id: "u".to_owned(),
            ..MediaServer::default()
        };
        let outcome = sync_one(server).await.expect("sync");
        assert!(!outcome.complete);
        assert_eq!(outcome.files.len(), 1);
        assert_eq!(outcome.titles[0].progress.len(), 1);
    }
}
