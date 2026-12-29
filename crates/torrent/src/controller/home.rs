//! Home sharing from the controller's side: starting the server, keeping the
//! library and the profiles devices see current, saving where each profile
//! got to on another device, and listing the devices for the app.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::Controller;
use super::view::{
    DeviceView, HomeView, KnockView, KnownDeviceView, PartyMemberView, PartyPickView, PartyView,
    PlayHere,
};
use crate::home::media::{self, ItemProgress, MediaItem};
use crate::home::party::{self, COMPUTER, Followed, Local, Play, Step};
use crate::home::routes::{
    Catalog, FIND_GRACE, Finder, Getting, HomeReport, Listed, Marked, Played,
};
use crate::home::sessions::Activity;
use crate::home::{TitleAccess, Who};
use crate::library::{Location, now_secs};
use crate::stream_server;

/// How often the library devices see is rebuilt while the server runs.
const REFRESH_EVERY: Duration = Duration::from_secs(5);

/// How long the computer's player may take to start a party's video before
/// the computer stops waiting for it.
const START_GRACE: Duration = Duration::from_secs(120);

/// The watch party the computer's player keeps in step with.
pub(super) struct PartyHere {
    /// The party's code.
    id: String,
    /// Its video.
    item: MediaItem,
    /// When the computer joined.
    since: Instant,
    /// What the player last did; none until it plays the video.
    followed: Option<Followed>,
    /// The speed was changed to close a gap, so it goes back to normal after.
    nudged: bool,
}

impl PartyHere {
    fn new(id: String, item: MediaItem) -> Self {
        Self {
            id,
            item,
            since: Instant::now(),
            followed: None,
            nudged: false,
        }
    }
}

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

    /// Starts the server if home sharing is on.
    pub(super) async fn ensure_home(&mut self) -> anyhow::Result<()> {
        if !self.library.settings.home_sharing.enabled {
            return Ok(());
        }
        self.ensure_lan_server().await?;
        self.refresh_home();
        Ok(())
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
        sharing.enabled = enabled;
        sharing.guest = guest;
        sharing.ask_new_devices = ask_new_devices;
        name.trim().clone_into(&mut sharing.name);
        self.dirty = true;
        if enabled {
            self.ensure_home().await?;
        } else {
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

    /// The computer starts a watch party for video `key`. When the computer
    /// plays that video now, the party starts from there and the player
    /// keeps in step with it; otherwise it waits, paused at the start.
    pub(super) fn start_party(&mut self, key: &str) {
        let Some(server) = &self.lan_server else {
            return;
        };
        let item = server.home.item(key);
        let here = item
            .as_ref()
            .filter(|i| self.plays_item(i))
            .and(self.player.as_ref())
            .map(|player| {
                let state = player.state();
                let state = state.borrow();
                Play {
                    position_secs: if state.position_known {
                        state.position
                    } else {
                        0.0
                    },
                    paused: state.paused,
                }
            });
        let play = here.unwrap_or(Play {
            position_secs: 0.0,
            paused: true,
        });
        match (server.home.start_party_here(key, play), item) {
            (Some(id), Some(item)) => {
                self.stop_party_here();
                if here.is_some() {
                    self.party_here = Some(PartyHere::new(id, item));
                }
            }
            _ => self.set_notice("Couldn't start a watch party for that.".to_owned(), None),
        }
        self.refresh_home();
    }

    /// The computer plays or pauses a watch party for everyone.
    pub(super) fn steer_party(&mut self, id: &str, paused: bool) {
        if let Some(server) = &self.lan_server {
            server.home.steer_party(id, paused);
        }
        self.refresh_parties();
    }

    /// The computer ends a watch party for everyone.
    pub(super) fn end_party(&mut self, id: &str) {
        if let Some(server) = &self.lan_server {
            server.home.end_party(id);
        }
        if self.party_here.as_ref().is_some_and(|p| p.id == id) {
            self.stop_party_here();
        }
        self.refresh_home();
    }

    /// The computer joins watch party `id` to play it here, in step. The
    /// app starts the video itself right after.
    pub(super) fn watch_party_here(&mut self, id: &str) {
        let joined = self.lan_server.as_ref().and_then(|server| {
            let party = server.home.join_party_here(id)?;
            server.home.item(&party.key)
        });
        let Some(item) = joined else {
            self.set_notice("That watch party has ended.".to_owned(), None);
            return;
        };
        self.stop_party_here();
        self.party_here = Some(PartyHere::new(id.to_owned(), item));
        self.refresh_home();
    }

    /// The computer's player stops keeping in step; it stays in the party.
    pub(super) fn stop_party_here(&mut self) {
        let Some(here) = self.party_here.take() else {
            return;
        };
        if here.nudged
            && let Some(player) = &self.player
        {
            let _ = player.set_speed(1.0);
        }
        self.refresh_parties();
    }

    /// Whether the computer's player plays `item` now.
    fn plays_item(&self, item: &MediaItem) -> bool {
        item.download.as_ref().map_or_else(
            || {
                self.playing_direct
                    .as_ref()
                    .is_some_and(|(title, key)| *title == item.title_id && *key == item.video_key)
            },
            |download| self.playing.as_ref() == Some(download),
        )
    }

    /// Keeps the computer's player in step with its watch party: called
    /// every second.
    pub(super) fn follow_party(&mut self) {
        let Some(here) = &self.party_here else {
            return;
        };
        let party = self
            .lan_server
            .as_ref()
            .and_then(|server| server.home.party(&here.id))
            .filter(|p| p.members.contains_key(COMPUTER));
        let Some(party) = party else {
            self.stop_party_here();
            self.set_notice("The watch party ended.".to_owned(), None);
            return;
        };
        if !self.plays_item(&here.item) {
            // Still starting, or the person here moved on to something else.
            if here.followed.is_some() || here.since.elapsed() > START_GRACE {
                self.stop_party_here();
            }
            return;
        }
        let (Some(server), Some(player), Some(here)) =
            (&self.lan_server, &self.player, &mut self.party_here)
        else {
            return;
        };
        let (local, speed) = {
            let state = player.state();
            let state = state.borrow();
            if !state.position_known {
                return;
            }
            (
                Local {
                    position_secs: state.position,
                    paused: state.paused,
                    busy: state.paused_for_cache || state.seeking,
                },
                state.speed,
            )
        };
        let now = party::now_ms();
        let step = party::follow(&party, here.followed.as_ref(), local, now);
        let mut version = party.version;
        match step {
            Step::Move {
                paused,
                seek_to,
                speed: want,
            } => {
                if paused != local.paused {
                    let _ = player.set_paused(paused);
                }
                if let Some(at) = seek_to {
                    let _ = player.seek_to(at);
                }
                if (speed - want).abs() > 0.001 {
                    let _ = player.set_speed(want);
                    here.nudged = true;
                }
            }
            Step::Tell(play) => {
                if let Some(after) = server.home.tell_party(&here.id, play) {
                    version = after;
                }
            }
            Step::Wait => {}
        }
        here.followed = Followed::after(step, here.followed.as_ref(), local, version, now);
        if matches!(step, Step::Tell(_)) {
            self.refresh_parties();
        }
    }

    /// Rebuilds just the watch parties the app shows: cheap, so it runs
    /// every second while any party is on.
    pub(super) fn refresh_parties(&mut self) {
        if let Some(server) = &self.lan_server
            && self.library.settings.home_sharing.enabled
        {
            self.home.parties = self.party_views(server);
        }
    }

    /// The watch parties as the app shows them.
    fn party_views(&self, server: &stream_server::LanServer) -> Vec<PartyView> {
        let now = party::now_ms();
        let following = self.party_here.as_ref().map(|p| p.id.as_str());
        server
            .home
            .parties()
            .into_iter()
            .map(|p| {
                let hosted_here = p.members.contains_key(COMPUTER);
                let mut members: Vec<PartyMemberView> = p
                    .members
                    .iter()
                    .filter(|(session, _)| *session != COMPUTER)
                    .map(|(_, m)| PartyMemberView {
                        name: m.name.clone(),
                        device: m.device.clone(),
                    })
                    .collect();
                members.sort_by(|a, b| a.name.cmp(&b.name).then(a.device.cmp(&b.device)));
                let meta = self
                    .library
                    .title(&p.title_id)
                    .and_then(|t| t.metadata.as_ref());
                let item = server.home.item(&p.key);
                let play_here = item.as_ref().map(|i| match &i.download {
                    Some((show, file_id)) => PlayHere::Download {
                        show: show.clone(),
                        file_id: *file_id,
                    },
                    None => PlayHere::File {
                        title: i.title_id.clone(),
                        key: i.video_key.clone(),
                    },
                });
                PartyView {
                    position_secs: p.expected_secs(now),
                    clock_ms: now,
                    join_url: Some(server.party_url(&p.key, &p.id)),
                    watching_here: following == Some(p.id.as_str()),
                    host: p.host.clone(),
                    together: p.together,
                    id: p.id,
                    label: p.label,
                    members,
                    paused: p.paused,
                    hosted_here,
                    play_here,
                    image: meta
                        .and_then(|m| m.backdrop_url.clone().or_else(|| m.poster_url.clone())),
                    poster: meta
                        .and_then(|m| m.poster_url.clone())
                        .or_else(|| item.and_then(|i| i.poster)),
                }
            })
            .collect()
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
        if let Some(at) = self.not_coming(&title.id).remove(&video_key) {
            self.ask_for(&[at]);
            return;
        }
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
        } else if !self.home.parties.is_empty() {
            // A party's play and pause show here within a second.
            self.refresh_parties();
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
            view.ip_url = Some(server.ip_url());
            view.pair_url = Some(server.pair_url(None));
            view.continue_url = self
                .playing_item_key()
                .map(|key| server.pair_url(Some(&key)));
            server.home.set_directory(directory.clone());
            server.home.set_finder(Finder {
                tmdb_key: crate::metadata::tmdb_key(&self.library.settings.tmdb_api_key),
                addons: self.discovery_addons(),
                subtitles_dir: Some(self.subtitles_dir.clone()),
                subdl_key: self.library.settings.subdl_api_key.trim().to_owned(),
                subtitles_key: self
                    .library
                    .settings
                    .opensubtitles_api_key
                    .trim()
                    .to_owned(),
                subtitle_languages: self.library.settings.subtitle_languages.clone(),
                skip_lookup: self.library.settings.skip_lookup,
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
            view.parties = self.party_views(server);
            let owner = directory.owner().map(|m| m.id.clone());
            view.party_picks = server
                .home
                .party_picks(owner.as_deref())
                .into_iter()
                .map(|i| PartyPickView {
                    playing: false,
                    key: i.key,
                    title: i.title,
                    episode: i.episode,
                    poster: i.poster,
                })
                .collect();
            // What plays here now comes first, in place of its title's pick.
            if let Some(item) = self.playing_item(server) {
                view.party_picks.retain(|p| p.title != item.title);
                view.party_picks.insert(
                    0,
                    PartyPickView {
                        playing: true,
                        key: item.key,
                        title: item.title,
                        episode: item.episode,
                        poster: item.poster,
                    },
                );
            }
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

    /// The video playing on the computer, as devices know it.
    fn playing_item(&self, server: &stream_server::LanServer) -> Option<MediaItem> {
        if let Some(key) = self.playing_item_key() {
            return server.home.item(&key);
        }
        let (title, video_key) = self.playing_direct.as_ref()?;
        server.home.find_item(|i| {
            i.download.is_none() && i.title_id == *title && i.video_key == *video_key
        })
    }

    /// The key devices know the video playing on the computer by.
    fn playing_item_key(&self) -> Option<String> {
        if let Some((download_id, file_id)) = &self.playing {
            return Some(media::item_key(download_id, *file_id));
        }
        let (title, key) = self.playing_direct.as_ref()?;
        let file = self
            .library
            .files
            .iter()
            .find(|f| f.title_id == *title && f.key == *key)?;
        let source = match file.location() {
            Location::Path(path) => path.to_string_lossy().into_owned(),
            Location::Url(url) => url,
        };
        Some(media::item_key(&source, 0))
    }

    /// Every video the computer can serve, and each profile's place in it.
    /// The subtitle files that came with a video, the viewer's languages first.
    fn shipped_subtitles(&self, loaded: &super::Loaded, file_id: usize) -> Vec<(String, String)> {
        let languages = &self.library.settings.subtitle_languages;
        let mut subs: Vec<_> = loaded
            .subtitles
            .get(&file_id)
            .into_iter()
            .flatten()
            .collect();
        subs.sort_by_key(|s| crate::subtitles::bundled_rank(&s.path, languages));
        subs.into_iter()
            .map(|s| {
                let name = s.path.rsplit('/').next().unwrap_or(&s.path).to_owned();
                let torrent = loaded.handle.id();
                let url = stream_server::url(self.stream_addr, torrent, s.file_id, &s.path);
                (name, url)
            })
            .collect()
    }

    fn home_catalog(&self) -> Catalog {
        let mut items = Vec::new();
        for (download_id, loaded) in &self.loaded {
            let Some(download) = self.library.download(download_id) else {
                continue;
            };
            let title = self.library.title(&download.title_id);
            let torrent_id = loaded.handle.id();
            let film = title
                .is_some_and(|t| t.kind == crate::library::TitleKind::Movie)
                .then(|| crate::library::film_file(&loaded.videos))
                .flatten();
            let single = loaded.videos.len() == 1 || film.is_some();
            for video in &loaded.videos {
                if self.library.is_deleted(download_id, video.file_id) {
                    continue;
                }
                // A film's extras would show there as its episodes.
                if film.is_some_and(|film| film != video.file_id) {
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
                if single && (film.is_some() || video.number.is_none()) {
                    item.episode.clear();
                } else if let Some(number) = video.number {
                    item.season = Some(number.season);
                    item.number = Some(number.episode);
                    item.episode = video.label();
                }
                item.download = Some((download_id.clone(), video.file_id));
                item.subtitle_files = self.shipped_subtitles(loaded, video.file_id);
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
            lists: self.library.watchlists(),
        }
    }

    /// A device reported something.
    pub(super) fn on_home_report(&mut self, report: HomeReport) {
        match report {
            HomeReport::Devices => self.refresh_home(),
            HomeReport::Get(getting) => self.on_home_get(*getting),
            HomeReport::Progress(played) => self.on_home_progress(&played),
            HomeReport::Marked(marked) => self.on_home_marked(&marked),
            HomeReport::Listed(listed) => self.on_home_listed(*listed),
        }
    }

    /// Someone marked a video watched, or not, on a device.
    fn on_home_marked(&mut self, marked: &Marked) {
        // For who uses the computer it also decides what is kept and fetched.
        if marked.profile == self.library.active_profile
            && let Some((show, file_id)) = &marked.download
        {
            if let Err(e) = self.set_watched(show, *file_id, marked.watched) {
                tracing::warn!(error = format!("{e:#}"), "marking from a device");
            }
            return;
        }
        self.dirty |= self.library.set_watched_as(
            &marked.profile,
            &marked.title_id,
            &marked.video_key,
            marked.watched,
            now_secs(),
        );
    }

    /// Someone put a title on My list, or took it off, on a device.
    fn on_home_listed(&mut self, listed: Listed) {
        let Listed { profile, title, on } = listed;
        let id = title.id.clone();
        if on && self.library.title(&id).is_none() {
            self.library.titles.push(crate::library::Title {
                added_at: now_secs(),
                ..title
            });
            self.dirty = true;
        }
        if profile == self.library.active_profile {
            self.set_title_list(&id, super::TitleList::Watchlist, on);
        } else {
            self.dirty |= self.library.set_saved_watchlist(&profile, &id, on);
        }
        self.refresh_home();
    }

    /// Whether a device plays what is open in the player here: a download, or
    /// a file of the viewer's.
    fn is_open_here(&self, played: &Played) -> bool {
        match (&played.download, &self.playing_direct) {
            (Some(_), _) => played.download == self.playing,
            (None, Some((title, key))) => {
                self.playing.is_none() && *title == played.title_id && *key == played.video_key
            }
            (None, None) => false,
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
        // In a watch party the computer plays along on purpose.
        if mine && self.party_here.is_none() && self.is_open_here(played) {
            self.cast.phone_secs = played.position_secs;
            self.cast.phone_video = self.playing_token();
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
        subtitle_files: Vec::new(),
    }
}
