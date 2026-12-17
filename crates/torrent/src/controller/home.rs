//! Home sharing from the controller's side: starting the server, keeping the
//! library and the profiles devices see current, saving where each profile
//! got to on another device, and listing the devices for the app.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::Controller;
use super::view::{DeviceView, HomeView, KnockView, KnownDeviceView, PartyPickView, PartyView};
use crate::home::media::{self, ItemProgress, MediaItem};
use crate::home::routes::{Catalog, FIND_GRACE, Finder, Getting, HomeReport, Played};
use crate::home::sessions::Activity;
use crate::home::{TitleAccess, Who};
use crate::library::{Location, now_secs};
use crate::stream_server;

/// How often the library devices see is rebuilt while the server runs.
const REFRESH_EVERY: Duration = Duration::from_secs(5);

impl Controller {
    /// Starts home sharing (turning it on for later runs too) and makes a
    /// fresh code for the computer to show.
    pub(super) async fn open_phone_library(&mut self) -> anyhow::Result<()> {
        if !self.library.settings.home_sharing.enabled {
            self.library.settings.home_sharing.enabled = true;
            self.dirty = true;
        }
        self.ensure_home().await
    }

    /// Starts the server and the announcement if home sharing is on.
    pub(super) async fn ensure_home(&mut self) -> anyhow::Result<()> {
        if !self.library.settings.home_sharing.enabled {
            return Ok(());
        }
        let fresh = self.lan_server.is_none();
        self.ensure_lan_server().await?;
        if fresh || !self.home_announced {
            self.announce_home();
        }
        self.refresh_home();
        Ok(())
    }

    fn announce_home(&mut self) {
        let name = self.library.settings.home_sharing.display_name().to_owned();
        let enabled = self.library.settings.home_sharing.enabled;
        if let Some(server) = &mut self.lan_server {
            server.announce(enabled.then_some(name.as_str()));
            self.home_announced = enabled;
        }
    }

    /// Turns home sharing on or off, renames it, or lets guests in or not.
    pub(super) async fn set_home_sharing(
        &mut self,
        enabled: bool,
        guest: bool,
        name: String,
        ask_new_devices: bool,
    ) -> anyhow::Result<()> {
        let sharing = &mut self.library.settings.home_sharing;
        let renamed = sharing.name.trim() != name.trim();
        sharing.enabled = enabled;
        sharing.guest = guest;
        sharing.ask_new_devices = ask_new_devices;
        name.trim().clone_into(&mut sharing.name);
        self.dirty = true;
        if enabled {
            if renamed {
                self.home_announced = false;
            }
            self.ensure_home().await?;
        } else {
            self.announce_home();
            // Casting still needs the server; otherwise it can stop.
            if self.cast.active_device.is_none() && self.cast.watch_url.is_none() {
                self.lan_server = None;
            }
            self.refresh_home();
        }
        Ok(())
    }

    /// What guests may see.
    pub(super) fn set_guest_access(&mut self, access: TitleAccess) {
        self.library.settings.home_sharing.guest_access = access;
        self.dirty = true;
        self.refresh_home();
    }

    /// Whether profile `id` is offered on other devices, and what it may see.
    pub(super) fn set_profile_sharing(
        &mut self,
        id: &str,
        hidden: bool,
        access: TitleAccess,
        browse: bool,
    ) {
        if let Some(profile) = self.library.profiles.iter_mut().find(|p| p.id == id) {
            profile.sharing.hidden = hidden;
            profile.sharing.access = access;
            profile.sharing.browse = browse;
            self.dirty = true;
        }
        self.refresh_home();
    }

    /// Signs out the device with short id `id`.
    pub(super) fn sign_out_device(&mut self, id: &str) {
        if let Some(server) = &self.lan_server {
            server.home.sign_out(id);
        }
        self.refresh_home();
    }

    /// Lets in, or turns away, the device asking to join with id `id`.
    pub(super) fn answer_device(&mut self, id: &str, allow: bool) {
        if let Some(server) = &self.lan_server {
            server.home.answer_knock(id, allow);
        }
        self.refresh_home();
    }

    /// Allows, blocks or forgets a device the computer knows.
    pub(super) fn judge_device(&mut self, id: &str, verdict: crate::home::gate::Verdict) {
        if let Some(server) = &self.lan_server {
            server.home.judge_device(id, verdict);
        }
        self.refresh_home();
    }

    /// The computer starts a watch party for video `key`.
    pub(super) fn start_party(&mut self, key: &str) {
        if let Some(server) = &self.lan_server
            && server.home.start_party_here(key).is_none()
        {
            self.set_notice("Couldn't start a watch party for that.".to_owned(), None);
        }
        self.refresh_home();
    }

    /// The computer plays or pauses a watch party for everyone.
    pub(super) fn steer_party(&mut self, id: &str, paused: bool) {
        if let Some(server) = &self.lan_server {
            server.home.steer_party(id, paused);
        }
        self.refresh_home();
    }

    /// The computer ends a watch party for everyone.
    pub(super) fn end_party(&mut self, id: &str) {
        if let Some(server) = &self.lan_server {
            server.home.end_party(id);
        }
        self.refresh_home();
    }

    /// Forgets every device allowed before.
    pub(super) fn forget_devices(&mut self) {
        if let Some(server) = &self.lan_server {
            server.home.forget_devices();
        }
        self.refresh_home();
    }

    /// A device asked for an episode: adds its title to the library and gets
    /// the episode the way the next one of a binge is got.
    fn on_home_get(&mut self, getting: Getting) {
        let Getting {
            who,
            title,
            video_key,
        } = getting;
        let Who::Profile(profile) = who else {
            return;
        };
        if self.library.title(&title.id).is_none() {
            tracing::info!(title = %title.name, profile, "added from another device");
            self.library.titles.push(crate::library::Title {
                added_at: now_secs(),
                ..title.clone()
            });
            self.dirty = true;
        } else {
            self.merge_details(&title.id, &title);
        }
        let Some(title) = self.library.title(&title.id).cloned() else {
            return;
        };
        if self.held_keys(&title.id).contains(&video_key) {
            return;
        }
        tracing::info!(title = %title.name, episode = %video_key, "getting it for another device");
        let binge = title.binge.clone();
        self.fetch_ahead(&title, video_key, binge, true);
        self.refresh_home();
    }

    /// Settles each episode devices asked for: here now, still coming, or
    /// not found.
    fn settle_wants(&self, catalog: &Catalog) {
        let Some(server) = &self.lan_server else {
            return;
        };
        let now = now_secs();
        for (title_id, key, since) in server.home.finding() {
            let here = catalog.items.iter().any(|i| {
                i.title_id == title_id
                    && (i.video_key == key
                        || (key == crate::library::MOVIE_KEY && i.episode.is_empty()))
            });
            if here {
                server.home.settle_want(&title_id, &key, false);
            } else if now.saturating_sub(since) > FIND_GRACE
                && !self.held_keys(&title_id).contains(&key)
            {
                server.home.settle_want(&title_id, &key, true);
            }
        }
    }

    /// Rebuilds what devices see, at most every few seconds.
    pub(super) fn tick_home(&mut self) {
        if self.lan_server.is_some() && self.home_refreshed.elapsed() >= REFRESH_EVERY {
            if let Some(server) = &self.lan_server {
                server.home.reap();
            }
            self.refresh_home();
        }
    }

    /// Pushes the profiles and library to the server and the device list to
    /// the app.
    #[expect(clippy::too_many_lines, reason = "fills the home view field by field")]
    pub(super) fn refresh_home(&mut self) {
        self.home_refreshed = Instant::now();
        let sharing = &self.library.settings.home_sharing;
        let mut view = HomeView {
            enabled: sharing.enabled,
            guest: sharing.guest,
            name: sharing.name.clone(),
            ..HomeView::default()
        };
        let Some(server) = &self.lan_server else {
            self.home = view;
            return;
        };
        let directory = crate::home::directory(&self.library);
        if sharing.enabled {
            view.running = true;
            view.local_url = Some(server.local_url());
            view.ip_url = Some(server.ip_url());
            view.pair_url = Some(server.pair_url(None));
            view.continue_url = self
                .playing_item_key()
                .map(|key| server.pair_url(Some((&key, 0.0))));
            server.home.set_directory(directory.clone());
            server.home.set_finder(Finder {
                tmdb_key: crate::metadata::tmdb_key(&self.library.settings.tmdb_api_key),
                addons: self.discovery_addons(),
            });
            let catalog = self.home_catalog();
            self.settle_wants(&catalog);
            server.home.set_catalog(catalog);
        } else {
            server.home.set_directory(crate::home::Directory::default());
            server.home.set_catalog(Catalog::default());
        }
        view.ffmpeg_missing = crate::tools::find("ffmpeg").is_none();
        view.ask_new_devices = sharing.ask_new_devices;
        view.known_devices = server
            .home
            .known_devices()
            .into_iter()
            .map(|k| KnownDeviceView {
                id: k.id,
                device: k.device.device,
                address: k.device.address,
                at: k.device.at,
                blocked: k.blocked,
            })
            .collect();
        if sharing.enabled {
            view.knocks = server
                .home
                .knocks()
                .into_iter()
                .map(|k| KnockView {
                    id: k.id,
                    device: k.device,
                    address: k.address,
                    at: k.at,
                })
                .collect();
            // Wherever the person is, even with Sajilo in the background.
            for knock in &view.knocks {
                if self.knocks_notified.insert(knock.id.clone()) {
                    crate::notify::send(
                        "A device wants to join",
                        &format!(
                            "{} ({}) asks to watch from this computer. Open Sajilo to allow or block it.",
                            knock.device, knock.address
                        ),
                    );
                }
            }
            let waiting: std::collections::HashSet<&str> =
                view.knocks.iter().map(|k| k.id.as_str()).collect();
            self.knocks_notified
                .retain(|id| waiting.contains(id.as_str()));
            view.parties = server
                .home
                .parties()
                .into_iter()
                .map(|p| {
                    let hosted_here = p.members.contains_key(crate::home::party::COMPUTER);
                    let mut members: Vec<String> = p
                        .members
                        .iter()
                        .filter(|(session, _)| *session != crate::home::party::COMPUTER)
                        .map(|(_, m)| m.name.clone())
                        .collect();
                    members.sort();
                    let image = self
                        .library
                        .title(&p.title_id)
                        .and_then(|t| t.metadata.as_ref())
                        .and_then(|m| m.backdrop_url.clone().or_else(|| m.poster_url.clone()));
                    PartyView {
                        position_secs: p.expected_secs(crate::home::party::now_ms()),
                        join_url: Some(server.party_url(&p.key, &p.id)),
                        id: p.id,
                        label: p.label,
                        members,
                        paused: p.paused,
                        hosted_here,
                        image,
                    }
                })
                .collect();
            let owner = directory.owner().map(|m| m.id.clone());
            view.party_picks = server
                .home
                .party_picks(owner.as_deref())
                .into_iter()
                .map(|i| PartyPickView {
                    key: i.key,
                    title: i.title,
                    episode: i.episode,
                    poster: i.poster,
                })
                .collect();
        }
        let now = now_secs();
        view.devices = server
            .home
            .sessions()
            .into_iter()
            .map(|session| {
                let avatar = match &session.who {
                    Who::Profile(id) => directory.member(id).map(|m| m.avatar),
                    Who::Guest => None,
                };
                let (watching, position_secs, duration_secs, paused) = match &session.activity {
                    Activity::Watching(w) => (
                        Some(w.label.clone()),
                        w.position_secs,
                        w.duration_secs,
                        w.paused,
                    ),
                    Activity::Browsing => (None, 0.0, 0.0, false),
                };
                DeviceView {
                    connected: session.connected(now),
                    name: directory.name_of(&session.who),
                    guest: session.who == Who::Guest,
                    avatar,
                    device: session.device.clone(),
                    address: session.address.clone(),
                    last_seen: session.last_seen,
                    watching,
                    position_secs,
                    duration_secs,
                    paused,
                    id: session.id,
                }
            })
            .collect();
        self.home = view;
    }

    /// The key devices know the video playing on the computer by.
    fn playing_item_key(&self) -> Option<String> {
        let (download_id, file_id) = self.playing.as_ref()?;
        Some(media::item_key(download_id, *file_id))
    }

    /// Every video the computer can serve, and each profile's place in it.
    fn home_catalog(&self) -> Catalog {
        let mut items = Vec::new();
        for (download_id, loaded) in &self.loaded {
            let Some(download) = self.library.download(download_id) else {
                continue;
            };
            let title = self.library.title(&download.title_id);
            let torrent_id = loaded.handle.id();
            let single = loaded.videos.len() == 1;
            for video in &loaded.videos {
                if self.library.is_deleted(download_id, video.file_id) {
                    continue;
                }
                let mut item = media_item(
                    &download.title_id,
                    title.map_or(download.name.as_str(), |t| t.name.as_str()),
                    title,
                    download.video_key(video.file_id),
                    stream_server::url(self.stream_addr, torrent_id, video.file_id, &video.path),
                    media::item_key(download_id, video.file_id),
                );
                if single && video.number.is_none() {
                    item.episode.clear();
                } else if let Some(number) = video.number {
                    item.season = Some(number.season);
                    item.number = Some(number.episode);
                    item.episode = video.label();
                }
                item.download = Some((download_id.clone(), video.file_id));
                items.push(item);
            }
        }
        for file in &self.library.files {
            let source = match file.location() {
                Location::Path(path) if path.is_file() => path.to_string_lossy().into_owned(),
                Location::Url(url) => url,
                Location::Path(_) => continue,
            };
            let title = self.library.title(&file.title_id);
            let Some(name) = title.map(|t| t.name.clone()) else {
                continue;
            };
            let key = media::item_key(&source, 0);
            if items.iter().any(|i| i.key == key) {
                continue;
            }
            items.push(media_item(
                &file.title_id,
                &name,
                title,
                file.key.clone(),
                source,
                key,
            ));
        }
        media::sort_items(&mut items);
        let mut progress: HashMap<String, HashMap<String, ItemProgress>> = HashMap::new();
        for profile in &self.library.profiles {
            let mine = progress.entry(profile.id.clone()).or_default();
            for item in &items {
                if let Some(p) =
                    self.library
                        .progress_as(&profile.id, &item.title_id, &item.video_key)
                    && (p.position_secs > 0.0 || p.watched)
                {
                    mine.insert(
                        item.key.clone(),
                        ItemProgress {
                            position_secs: p.position_secs,
                            duration_secs: p.duration_secs,
                            watched: p.watched,
                            last_watched_at: p.last_watched_at,
                        },
                    );
                }
            }
        }
        let titles = self
            .library
            .titles
            .iter()
            .map(|t| (t.id.clone(), t.clone()))
            .collect();
        Catalog {
            items,
            progress,
            titles,
        }
    }

    /// A device reported something.
    pub(super) fn on_home_report(&mut self, report: HomeReport) {
        match report {
            HomeReport::Devices => self.refresh_home(),
            HomeReport::Get(getting) => self.on_home_get(*getting),
            HomeReport::Progress(played) => self.on_home_progress(&played),
        }
    }

    /// Someone signed in on a device got to a point in a video.
    fn on_home_progress(&mut self, played: &Played) {
        let Who::Profile(profile) = &played.who else {
            return;
        };
        if played.position_secs >= 1.0
            && self.library.record_progress_as(
                profile,
                &played.title_id,
                &played.video_key,
                played.position_secs,
                played.duration_secs,
                now_secs(),
            )
        {
            self.dirty = true;
        }
        // While a device plays, the computer must stay awake to serve it.
        if !played.paused {
            self.cast.phone_playing_at = Some(Instant::now());
        }
        // The computer's own viewer moved to their phone: pause here, and
        // offer the phone's place when they come back.
        let mine = *profile == self.library.active_profile;
        if mine && played.download.is_some() && played.download == self.playing {
            self.cast.position_secs = played.position_secs;
            self.cast.phone_video.clone_from(&played.download);
            if !played.paused
                && self.cast.active_device.is_none()
                && let Some(player) = &self.player
            {
                let _ = player.set_paused(true);
            }
        }
    }
}

/// One video as devices see it.
fn media_item(
    title_id: &str,
    name: &str,
    title: Option<&crate::library::Title>,
    video_key: String,
    source: String,
    key: String,
) -> MediaItem {
    let meta = title.and_then(|t| t.metadata.as_ref());
    let episode_key = crate::library::parse_episode_key(&video_key);
    MediaItem {
        key,
        title_id: title_id.to_owned(),
        title: name.to_owned(),
        episode: episode_key
            .map(|(s, e)| format!("S{s:02}E{e:02}"))
            .unwrap_or_default(),
        season: episode_key.map(|(s, _)| s),
        number: episode_key.map(|(_, e)| e),
        poster: meta.and_then(|m| m.poster_url.clone()),
        backdrop: meta.and_then(|m| m.backdrop_url.clone()),
        overview: meta
            .map(|m| m.overview.trim().to_owned())
            .filter(|o| !o.is_empty()),
        year: meta.and_then(|m| m.year).map(u32::from),
        video_key,
        download: None,
        source,
    }
}
