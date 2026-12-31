//! The viewer's library, saved as `library.json`: titles (films and series, keyed
//! by a canonical id), the torrents downloaded for them, watch progress per video,
//! and settings.
//!
//! - A **title** is keyed by its `IMDb` or TMDB id (`tt0944947`, `tmdb:tv:37680`), or
//!   `local:{info hash}` until one is known. Its progress is keyed by a video key
//!   that doesn't include the title id (`1:2` for season 1 episode 2, `movie` for a
//!   film, `f32` for a file with no episode number), so a title can get a better id
//!   later without touching its progress. The Stremio video id is the title's `IMDb`
//!   id followed by `:1:2`.
//! - A **download** is one torrent, linked to a title, with its file-to-episode map
//!   (worked out from file names, plus manual overrides that always win).
//!
//! Saving writes a temporary file, flushes it to disk and renames it over the old
//! one, so a crash mid-save leaves the previous library intact. Files from older
//! versions are migrated on load (see [`v1`]), after a one-time backup.

pub mod choices;
pub mod journal;
pub mod look;
pub mod profiles;
pub mod torrent_files;
pub mod v1;
pub mod watch;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::episode::VideoFile;
use crate::metadata::Metadata;

/// Maximum number of [`WatchEvent`]s kept in `Library.history`.
pub const MAX_HISTORY_ENTRIES: usize = 50_000;

/// One completed or stopped playback session recorded in `Library.history`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchEvent {
    /// Profile id. Empty in entries from before profiles were kept apart here.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// Title id (`tmdb:movie:123`, `tmdb:tv:456`, etc.).
    pub title: String,
    /// Video key (`1:2`, `movie`).
    pub key: String,
    /// Unix timestamp (seconds) when playback stopped or finished.
    pub at: u64,
    /// Seconds watched during this playback session.
    pub secs_watched: u64,
    /// Whether the video reached its end / was marked finished.
    pub finished: bool,
}

/// The format version this build writes.
pub const VERSION: u32 = 2;

/// One configured debrid account for automatic stream resolution and failover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DebridAccount {
    /// Debrid provider (`Real-Debrid`, `AllDebrid`, `Premiumize`, `TorBox`).
    pub service: crate::debrid::Service,
    /// API token for [`Self::service`].
    pub token: String,
}

impl Default for DebridAccount {
    fn default() -> Self {
        Self {
            service: crate::debrid::Service::RealDebrid,
            token: String::new(),
        }
    }
}

/// User-adjustable behaviour.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent on/off preferences saved as plain JSON fields"
)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where torrent data is written. Takes effect on the next start.
    pub download_dir: PathBuf,
    /// Number of upcoming episodes to download while watching.
    pub lookahead: usize,
    /// Download every remaining episode instead of only the next few.
    pub prefetch_whole_show: bool,
    /// Delete an episode from disk once it has been watched.
    pub delete_watched: bool,
    /// Fraction of an episode (0.5–1.0) after which it counts as watched.
    pub watched_threshold: f64,
    /// Start the next episode automatically when one ends.
    pub autoplay_next: bool,
    /// Quality profiles; the one with id [`crate::planner::DEFAULT_PROFILE`] is
    /// used for titles without their own.
    pub profiles: Vec<crate::planner::QualityProfile>,
    /// How subtitles look, unless a title has its own style.
    pub subtitle_style: crate::player::SubtitleStyle,
    /// Even out loud and quiet passages (mpv's `dynaudnorm`), for dialogue that is
    /// hard to hear between loud scenes.
    pub level_loudness: bool,
    /// Allow TVs and phones on the local network to stream from Sajilo.
    #[serde(default)]
    pub lan_streaming: bool,
    /// When a video has no subtitles in a preferred language, find and load some
    /// (from OpenSubtitles, with a key, and subtitle add-ons).
    pub auto_subtitles: bool,
    /// Which Discover rows to hide, and their order.
    pub discover_rows: crate::discovery::DiscoverRows,
    /// Titles left out of suggestions, by whom.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_interested: Vec<crate::discovery::NotInterested>,
    /// Show subtitles for ten seconds after a short jump back, when they are off.
    pub catch_up_subtitles: bool,
    /// How many seconds the sound waits on each output, by its name.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub output_delays: std::collections::BTreeMap<String, f64>,
    /// Optional TMDB API key for posters and descriptions. Empty means off.
    pub tmdb_api_key: String,
    /// Preferred subtitle languages in order, comma separated (e.g. `en,eng`).
    pub subtitle_languages: String,
    /// Preferred audio languages, comma separated; empty keeps the original audio.
    pub audio_languages: String,
    /// Optional OpenSubtitles API key for subtitle search. Empty means off.
    pub opensubtitles_api_key: String,
    /// Optional `SubDL` API key (2,000 req/day free) for subtitle search. Empty means off.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subdl_api_key: String,
    /// The debrid service asked for each release started, if any.
    pub debrid_service: Option<crate::debrid::Service>,
    /// The viewer's API token for [`Self::debrid_service`].
    pub debrid_token: String,
    /// Ordered list of debrid accounts tried in turn for automatic failover.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub debrid_accounts: Vec<DebridAccount>,
    /// Connected Jellyfin / Emby media servers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<crate::mediaserver::MediaServer>,
    /// Configured `WebDAV` network shares.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub webdav_shares: Vec<crate::webdav::WebDavShare>,
    /// Show what is being watched on the viewer's Discord profile.
    #[serde(default)]
    pub discord: bool,
    /// Trakt OAuth and sync state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trakt: Option<crate::trackers::TraktAuth>,
    /// Simkl OAuth and sync state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simkl: Option<crate::trackers::SimklAuth>,
    /// `AniList` sign-in (anime list sync).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anilist: Option<crate::anime::AniListAuth>,
    /// `MyAnimeList` sign-in (anime list sync).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mal: Option<crate::anime::MalAuth>,
    /// Use the Anime picture preset for anime when no preset is chosen.
    #[serde(default)]
    pub anime_upscale: bool,
    /// Speech model to make subtitles with (`E5`).
    #[serde(default)]
    pub whisper_model: crate::transcribe::WhisperModel,
    /// The viewer's own translation service for subtitles from speech.
    #[serde(default)]
    pub translator: crate::transcribe::Translator,
    /// Optional `MDBList` API key (free tier: 1,000 requests/day).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mdblist_api_key: String,
    /// Custom `MDBList` lists shown as Home/Discover rows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mdblist_lists: Vec<crate::mdblist::MdblistList>,
    /// Look for a new version on start and offer to install it.
    pub check_updates: bool,
    /// The viewer's own indexers for the Search page. None by default.
    pub indexers: Vec<crate::indexer::Indexer>,
    /// Folders of the viewer's own videos.
    pub folders: Vec<crate::local::Folder>,
    /// Sajilo's own Torznab API for other apps; off by default.
    pub torznab_server: crate::torznab_server::ServerSettings,
    /// Most space downloads may take, in GB; 0 for no limit. Past it, the least
    /// recently used downloads are deleted, except titles marked Keep downloaded.
    pub cache_limit_gb: u32,
    /// Minimum free disk space to preserve, in GB; 0 uses the built-in reserve.
    #[serde(default)]
    pub min_free_gb: u32,
    /// Hide unwatched episode stills and synopses until watched.
    #[serde(default = "default_spoiler_shield")]
    pub spoiler_shield: bool,
    /// Also mask unwatched episode titles when spoiler shield is on.
    #[serde(default)]
    pub spoiler_hide_titles: bool,
    /// Send an OS notification when a new episode of a followed series airs.
    #[serde(default = "default_on")]
    pub notify_new_episode: bool,
    /// Send an OS notification when a queued download finishes.
    #[serde(default = "default_on")]
    pub notify_ready_download: bool,
    /// Send an OS notification when an episode reminder comes due.
    #[serde(default = "default_on")]
    pub notify_reminders: bool,
    /// Notifications were switched on once for libraries from before they
    /// were on by default (0.6).
    #[serde(default)]
    pub notify_defaults_applied: bool,
    /// Network interface to bind torrent traffic to and watch (e.g. `utun4`, `wg0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn_interface: Option<String>,
    /// Optional `socks5://` or `socks5h://` proxy URL for torrent peer & tracker traffic.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub socks5_proxy: String,
    /// How peers connect: TCP and uTP, or TCP alone. Not shown in Settings;
    /// for measuring, and for networks where uTP misbehaves.
    pub peer_transport: crate::engine::PeerTransport,
    /// Add well-known public trackers to torrents that aren't private, so
    /// peers turn up sooner. Takes effect on the next start.
    pub public_trackers: bool,
    /// Optional time window (local hours `0..=23`) when background downloads are allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_schedule: Option<DownloadSchedule>,
    /// Pause background downloads when the OS reports a metered network connection.
    #[serde(default)]
    pub pause_on_metered: bool,
    /// When to stop seeding finished torrents.
    #[serde(default)]
    pub seeding_policy: SeedingPolicy,
    /// Size of everything on screen, 0.75–1.75.
    pub ui_scale: f32,
    /// Tighter spacing, to fit more on screen.
    pub compact: bool,
    /// Light colours instead of the dark default.
    #[serde(default)]
    pub light_theme: bool,
    /// Skip slides and fades: pages, posters and the player switch at once.
    #[serde(default)]
    pub reduce_motion: bool,
    /// For a TV across the room: full screen, larger, moved with the arrow
    /// keys or a game controller.
    #[serde(default)]
    pub big_screen: bool,
    /// Language of the interface, as a code (`ne`); empty for English.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    /// How the picture fills the player.
    pub video_fit: VideoFit,
    /// Bundled MIT shader preset (`Off`, `Sharp`, `Anime`) (`E1`).
    #[serde(default)]
    pub shader_preset: crate::player::ShaderPreset,
    /// Smooth Motion (`video-sync=display-resample`) (`E3`).
    #[serde(default)]
    pub smooth_motion: bool,
    /// Frame interpolation (`interpolation=yes`) when Smooth Motion is on (`E3`).
    #[serde(default)]
    pub smooth_motion_interpolation: bool,
    /// Play a muted clip in a card while the pointer rests on it.
    pub hover_previews: bool,
    /// Configured Live TV (IPTV) sources.
    #[serde(default)]
    pub iptv_sources: Vec<crate::iptv::IptvSource>,
    /// Whether to include NSFW channels from `iptv-org`.
    #[serde(default)]
    pub iptv_show_nsfw: bool,
    /// A TV guide (XMLTV) of the viewer's own, besides those playlists name.
    #[serde(default)]
    pub iptv_guide: String,
    /// Whether the first-run welcome wizard has been completed or skipped.
    #[serde(default)]
    pub onboarding_done: bool,
    /// Travel / Offline Mode: hide remote-only content and show locally playable files.
    #[serde(default)]
    pub offline_mode: bool,
    /// Preferred 2-letter country code for Live TV (e.g. `"NP"`, `"US"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tv_country: Option<String>,
    /// Scrolling over the video changes the volume.
    pub wheel_volume: bool,
    /// The black bars around a video glow softly with its colours.
    pub ambient_light: bool,
    /// Learning a language from subtitles.
    pub learning: Learning,
    /// Player volume, 0–130, as left last time.
    pub volume: f64,
    /// The player was muted last time.
    pub muted: bool,
    /// Which screen video full screen uses.
    pub fullscreen_screen: FullscreenScreen,
    /// Ask "Still watching?" after this many episodes start on their own with
    /// nobody touching anything; 0 never asks.
    pub still_there_after: u32,
    /// How many downloads transfer at once, first in the Downloads queue
    /// first; 0 for all of them.
    pub downloads_at_once: usize,
    /// Look up intro, recap and credits times online (`IntroDB`) for files
    /// whose chapters don't mark them.
    pub skip_lookup: bool,
    /// Skip intros and recaps without asking; otherwise a Skip button shows.
    pub auto_skip: bool,
    /// Show the Skip button over intros and recaps. Off hides it (S still skips).
    pub skip_button: bool,
    /// Seconds the "Next episode" card counts down once the credits start
    /// before playing it (with Autoplay on); 0 waits for the end.
    pub next_countdown: u32,
    /// Seconds J, L and the on-screen jump buttons move: 5, 10, 15 or 30.
    pub jump_secs: u32,
    /// Sharing the library with phones, tablets and TVs in the house.
    pub home_sharing: crate::home::HomeSharing,
}

/// Learning a language from subtitles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Learning {
    /// Words in the subtitles can be clicked for what they mean.
    pub on: bool,
    /// Playback pauses after each line.
    pub each_line: bool,
}

/// Which screen video full screen fills.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FullscreenScreen {
    /// The screen the window is on.
    #[default]
    Current,
    /// The main screen (the one with the menu bar or taskbar).
    Main,
}

/// How the picture fills the player when their shapes differ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoFit {
    /// The whole picture, with black bars.
    #[default]
    Fit,
    /// Fill the player, cropping the edges.
    Fill,
    /// Fill the player, stretching the picture.
    Stretch,
}

/// The user's home folder: `HOME`, or `USERPROFILE` on Windows, else the current folder.
#[must_use]
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

impl Default for Settings {
    fn default() -> Self {
        // Where each system's own video apps keep things: ~/Movies on a Mac,
        // Videos on Windows and Linux.
        let movies = home_dir().join(if cfg!(target_os = "macos") {
            "Movies"
        } else {
            "Videos"
        });
        Self {
            download_dir: movies.join("Sajilo"),
            lookahead: 2,
            prefetch_whole_show: false,
            delete_watched: true,
            watched_threshold: 0.9,
            autoplay_next: true,
            profiles: vec![crate::planner::QualityProfile::default()],
            subtitle_style: crate::player::SubtitleStyle::default(),
            level_loudness: false,
            lan_streaming: false,
            auto_subtitles: true,
            discover_rows: crate::discovery::DiscoverRows::default(),
            not_interested: Vec::new(),
            catch_up_subtitles: false,
            output_delays: std::collections::BTreeMap::new(),
            tmdb_api_key: String::new(),
            subtitle_languages: "en,eng,english".to_owned(),
            audio_languages: String::new(),
            opensubtitles_api_key: String::new(),
            subdl_api_key: String::new(),
            debrid_service: None,
            debrid_token: String::new(),
            debrid_accounts: Vec::new(),
            servers: Vec::new(),
            webdav_shares: Vec::new(),
            discord: false,
            trakt: None,
            simkl: None,
            anilist: None,
            mal: None,
            anime_upscale: false,
            whisper_model: crate::transcribe::WhisperModel::default(),
            translator: crate::transcribe::Translator::default(),
            mdblist_api_key: String::new(),
            mdblist_lists: Vec::new(),
            check_updates: true,
            indexers: Vec::new(),
            folders: Vec::new(),
            torznab_server: crate::torznab_server::ServerSettings::default(),
            cache_limit_gb: 0,
            min_free_gb: 0,
            spoiler_shield: true,
            spoiler_hide_titles: false,
            notify_new_episode: true,
            notify_ready_download: true,
            notify_reminders: true,
            notify_defaults_applied: true,
            vpn_interface: None,
            socks5_proxy: String::new(),
            peer_transport: crate::engine::PeerTransport::default(),
            public_trackers: true,
            download_schedule: None,
            pause_on_metered: false,
            seeding_policy: SeedingPolicy::Off,
            ui_scale: 1.0,
            compact: false,
            light_theme: false,
            reduce_motion: false,
            big_screen: false,
            language: String::new(),
            video_fit: VideoFit::Fit,
            shader_preset: crate::player::ShaderPreset::Off,
            smooth_motion: false,
            smooth_motion_interpolation: false,
            hover_previews: false,
            iptv_sources: Vec::new(),
            iptv_show_nsfw: false,
            iptv_guide: String::new(),
            onboarding_done: false,
            offline_mode: false,
            tv_country: None,
            wheel_volume: true,
            ambient_light: true,
            learning: Learning::default(),
            volume: 100.0,
            muted: false,
            fullscreen_screen: FullscreenScreen::Current,
            still_there_after: 3,
            downloads_at_once: 0,
            skip_lookup: true,
            auto_skip: false,
            skip_button: true,
            next_countdown: 10,
            jump_secs: 10,
            home_sharing: crate::home::HomeSharing::default(),
        }
    }
}

const fn default_spoiler_shield() -> bool {
    true
}

const fn default_on() -> bool {
    true
}

impl Settings {
    /// Turns notifications on once for a library saved while they were off by
    /// default; returns whether anything changed. Later choices stick.
    pub const fn apply_notify_defaults(&mut self) -> bool {
        if self.notify_defaults_applied {
            return false;
        }
        self.notify_defaults_applied = true;
        self.notify_new_episode = true;
        self.notify_ready_download = true;
        self.notify_reminders = true;
        true
    }
}

impl Settings {
    /// The debrid accounts to ask, in order: the one chosen in Settings, then
    /// its backups. None when debrid is off or the first has no token, which is
    /// when Settings doesn't show the backups either.
    #[must_use]
    pub fn active_debrid_accounts(&self) -> Vec<DebridAccount> {
        let first = self.debrid_service.map(|service| DebridAccount {
            service,
            token: self.debrid_token.trim().to_owned(),
        });
        let Some(first) = first.filter(|a| !a.token.is_empty()) else {
            return Vec::new();
        };
        // `debrid_accounts[0]` is a copy of the first.
        let backups = self.debrid_accounts.iter().skip(1).map(|a| DebridAccount {
            service: a.service,
            token: a.token.trim().to_owned(),
        });
        std::iter::once(first)
            .chain(backups.filter(|a| !a.token.is_empty()))
            .collect()
    }

    /// The quality profile `id`, else the default one (built in when missing).
    #[must_use]
    pub fn profile(&self, id: Option<&str>) -> crate::planner::QualityProfile {
        let find = |id: &str| self.profiles.iter().find(|p| p.id == id).cloned();
        id.and_then(find)
            .or_else(|| find(crate::planner::DEFAULT_PROFILE))
            .unwrap_or_default()
    }
}

/// Film or series.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleKind {
    /// A single film.
    Movie,
    /// A series with episodes.
    #[default]
    Series,
}

impl TitleKind {
    /// The Stremio type: `movie` or `series`.
    #[must_use]
    pub const fn stremio(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
        }
    }

    /// The TMDB type: `movie` or `tv`.
    #[must_use]
    pub const fn tmdb(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "tv",
        }
    }
}

/// Watch progress for one episode or film.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    /// Finished, or marked as watched.
    pub watched: bool,
    /// Last playback position, used to resume.
    pub position_secs: f64,
    /// Length reported by the player, once known.
    pub duration_secs: f64,
    /// When it was last played, in seconds since the Unix epoch; 0 if never.
    pub last_watched_at: u64,
    /// Subtitle timing and audio sync set while watching it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync: Option<SyncOffsets>,
    /// The tracking services that know it was watched
    /// ([`crate::trackers::Service::bit`]).
    #[serde(skip_serializing_if = "is_no_bits")]
    pub on_trackers: u8,
}

/// Subtitle timing and audio sync, in seconds (mpv's `sub-delay` and
/// `audio-delay`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncOffsets {
    /// Positive shows subtitles later.
    pub subtitle: f64,
    /// Positive plays the sound later.
    pub audio: f64,
}

/// The offsets last set for a title, and the release (download) they were set
/// in: other episodes of the same release usually need the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseSync {
    /// The download's id.
    pub source: String,
    /// The offsets.
    pub offsets: SyncOffsets,
}

/// The offsets to start a video with: its own if it has any, else the title's
/// last ones when they were set in the same release (`source`), else none.
#[must_use]
pub fn sync_for(
    progress: Option<&Progress>,
    release: Option<&ReleaseSync>,
    source: Option<&str>,
) -> SyncOffsets {
    progress
        .and_then(|p| p.sync)
        .or_else(|| {
            release
                .filter(|r| source.is_some_and(|s| s == r.source))
                .map(|r| r.offsets)
        })
        .unwrap_or_default()
}

impl Progress {
    /// Records a playback position. It never marks the video watched: that
    /// happens as the viewer leaves it (see [`crate::planner::watched_on_leaving`]).
    pub const fn record_position(&mut self, secs: f64, now: u64) {
        self.position_secs = secs;
        self.last_watched_at = now;
    }

    /// Where playback picks up again: 5 seconds before where the viewer left
    /// off, or `None` (the start) when it was finished, barely begun, or left
    /// in its last stretch: past `threshold` of the length, and always within
    /// the last 5%, so a video is never resumed in its credits.
    #[must_use]
    pub fn resume_from(&self, threshold: f64) -> Option<f64> {
        let near_end = self.duration_secs > 0.0
            && self.position_secs >= self.duration_secs * threshold.min(0.95);
        (!self.watched && !near_end && self.position_secs >= crate::planner::RESUME_MIN_SECS)
            .then_some(self.position_secs - 5.0)
    }

    /// Watched, or stopped in the last 5% (the credits): either way, what
    /// comes next is the next video.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.watched
            || (self.duration_secs > 0.0 && self.position_secs >= self.duration_secs * 0.95)
    }

    /// Started but not finished: what "Continue watching" shows.
    #[must_use]
    pub fn in_progress(&self) -> bool {
        !self.finished() && self.position_secs >= 15.0
    }

    /// Keeps whichever of the two was played more recently. Of the same date, or
    /// none, the one that is watched or has a place wins over an empty one.
    pub const fn merge(&mut self, other: Self) {
        let empty = !self.watched && self.position_secs <= 0.0;
        if other.last_watched_at > self.last_watched_at
            || (other.last_watched_at == self.last_watched_at
                && ((other.watched && !self.watched) || (empty && other.position_secs > 0.0)))
        {
            let before = (self.on_trackers, self.sync, self.duration_secs);
            *self = other;
            self.on_trackers |= before.0;
            // A server or service knows neither.
            if self.sync.is_none() {
                self.sync = before.1;
            }
            if self.duration_secs <= 0.0 {
                self.duration_secs = before.2;
            }
        } else {
            self.on_trackers |= other.on_trackers;
        }
    }
}

/// A film or series in the library.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags the viewer sets, saved as they are"
)]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Title {
    /// Canonical id: `tt…`, `tmdb:{movie|tv}:{id}`, or `local:{info hash}`.
    pub id: String,
    /// Film or series.
    pub kind: TitleKind,
    /// Display name.
    pub name: String,
    /// The `IMDb` id, used to ask add-ons for streams.
    pub imdb_id: Option<String>,
    /// Artwork, description and episode names, once looked up.
    pub metadata: Option<Metadata>,
    /// When it was added, in seconds since the Unix epoch.
    pub added_at: u64,
    /// When something in it was last played; 0 if never.
    pub last_watched_at: u64,
    /// Progress by video key (`1:2`, `movie`, `f32`).
    pub progress: BTreeMap<String, Progress>,
    /// Audio language to pick for this title, overriding Settings.
    pub preferred_audio_lang: Option<String>,
    /// Subtitle language to pick for this title, overriding Settings.
    pub preferred_subtitle_lang: Option<String>,
    /// The audio and subtitle tracks the viewer last switched to, picked again in
    /// each episode.
    #[serde(skip_serializing_if = "crate::player::TrackMemory::is_empty")]
    pub tracks: crate::player::TrackMemory,
    /// Episodes to download ahead, overriding Settings; `usize::MAX` for all.
    pub lookahead: Option<usize>,
    /// Id of its quality profile, overriding the default one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The release the viewer last chose to stream an episode in: episodes
    /// fetched ahead keep to its resolution, language and, when possible, group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binge: Option<crate::planner::Binge>,
    /// Its own subtitle look, overriding the one in Settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_style: Option<crate::player::SubtitleStyle>,
    /// Its own picture and sound, overriding the default look in Settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<look::Look>,
    /// The speed it plays at, when not normal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// Never clean up its downloaded files.
    pub keep_downloaded: bool,
    /// Optional Unix timestamp (seconds) after which offline protection expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_until: Option<u64>,
    /// On the viewer's Watchlist.
    pub watchlist: bool,
    /// The tracking services whose watchlist has it
    /// ([`crate::trackers::Service::bit`]).
    #[serde(skip_serializing_if = "is_no_bits")]
    pub listed_on: u8,
    /// One of the viewer's Favorites.
    pub favorite: bool,
    /// Followed: new episodes show in Upcoming and are fetched as they air.
    pub follow: bool,
    /// When it was followed, in seconds since the Unix epoch.
    #[serde(skip_serializing_if = "is_zero")]
    pub followed_at: u64,
    /// Episodes (video keys) the viewer asked to be told about once they air.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub reminders: BTreeSet<String>,
    /// When its episode list was last refreshed for following; 0 if never.
    #[serde(skip_serializing_if = "is_zero")]
    pub checked_at: u64,
    /// When the viewer took it off Continue watching; it comes back once
    /// something in it is played again. 0 if never.
    #[serde(skip_serializing_if = "is_zero")]
    pub continue_hidden_at: u64,
    /// Made from the viewer's own files, and TMDB's best answer wasn't
    /// clearly the same title: it waits for Fix match.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_match: bool,
    /// The opening, as (start, end) seconds, marked by the viewer for files
    /// whose chapters don't say. Used for each episode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intro_marker: Option<(f64, f64)>,
    /// Intro, recap and credits times looked up online, by video key.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub skip_segments: BTreeMap<String, crate::skipdb::Segments>,
    /// The subtitle timing and audio sync last set, for the rest of its release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_sync: Option<ReleaseSync>,
    /// Its `AniList` chain, once looked up (anime only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anime: Option<crate::anime::AnimeLink>,
    /// Sub or dub, chosen for this show (anime only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anime_audio: Option<crate::anime::AnimeAudio>,
}

impl Title {
    /// Taken off Continue watching, and not played since.
    #[must_use]
    pub const fn hidden_from_continue(&self) -> bool {
        self.continue_hidden_at > 0 && self.continue_hidden_at >= self.last_watched_at
    }
}

/// Every title's watch history at one moment: a private session puts it back
/// so nothing watched during it is remembered.
#[derive(Debug, Clone, Default)]
pub struct WatchHistory(Vec<(String, BTreeMap<String, Progress>, u64)>);

impl Library {
    /// The watch history as it is now.
    #[must_use]
    pub fn watch_history(&self) -> WatchHistory {
        WatchHistory(
            self.titles
                .iter()
                .map(|t| (t.id.clone(), t.progress.clone(), t.last_watched_at))
                .collect(),
        )
    }

    /// Puts back the watch history from `saved`. A title added since keeps no
    /// progress.
    pub fn restore_watch_history(&mut self, saved: &WatchHistory) {
        for title in &mut self.titles {
            if let Some((_, progress, last)) = saved.0.iter().find(|(id, _, _)| *id == title.id) {
                title.progress.clone_from(progress);
                title.last_watched_at = *last;
            } else {
                title.progress.clear();
                title.last_watched_at = 0;
            }
        }
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_no_bits(bits: &u8) -> bool {
    *bits == 0
}

/// Local-time hour window (`0..=23`) for background downloads (`C3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadSchedule {
    /// Hour of day (`0..=23`) when background downloads start.
    pub start_hour: u8,
    /// Hour of day (`0..=23`) when background downloads stop.
    pub end_hour: u8,
}

/// When to stop seeding a finished torrent (`C3`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum SeedingPolicy {
    /// Keep seeding (existing behavior).
    #[default]
    Off,
    /// Stop seeding once `uploaded / downloaded >= ratio`.
    UntilRatio(f32),
    /// Stop seeding after `hours` hours following download completion.
    ForHours(u32),
}

/// One torrent downloaded for a title.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Download {
    /// Info hash as 40 hex characters.
    pub id: String,
    /// The torrent's name.
    pub name: String,
    /// What to re-add on start: a magnet or http(s) link, or a saved `.torrent` path.
    pub source: String,
    /// The title it belongs to.
    pub title_id: String,
    /// When it was added.
    pub added_at: u64,
    /// When one of its files was last played.
    pub last_used_at: u64,
    /// Videos the viewer chose to keep; `None` means all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<BTreeSet<usize>>,
    /// Video key of each file, worked out from its name.
    pub episodes: BTreeMap<usize, String>,
    /// Video keys the viewer set by hand; these win over `episodes`.
    pub overrides: BTreeMap<usize, String>,
    /// Files removed from disk after watching.
    pub deleted: BTreeSet<usize>,
    /// Files the viewer asked to download, beyond the next few that come by
    /// themselves.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub asked: BTreeSet<usize>,
    /// Progress carried over from an older library by file index, waiting for the
    /// file list to know which episode each file is.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pending: BTreeMap<usize, Progress>,
    /// For a single episode the viewer streamed, the release to fetch the next
    /// episodes in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binge: Option<crate::planner::Binge>,
    /// The viewer paused it on the Downloads page.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// Unix timestamp when all selected files finished downloading, for seeding duration limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<u64>,
}

impl Download {
    /// The video key of `file_id`: a manual override, else the detected episode,
    /// else `f{file_id}`.
    #[must_use]
    pub fn video_key(&self, file_id: usize) -> String {
        self.overrides
            .get(&file_id)
            .or_else(|| self.episodes.get(&file_id))
            .cloned()
            .unwrap_or_else(|| file_key(file_id))
    }

    /// The file holding `key`, if any.
    #[must_use]
    pub fn file_for(&self, key: &str) -> Option<usize> {
        self.overrides
            .iter()
            .find(|(_, k)| *k == key)
            .or_else(|| {
                self.episodes
                    .iter()
                    .find(|(f, k)| *k == key && !self.overrides.contains_key(f))
            })
            .map(|(f, _)| *f)
    }

    /// The videos this download still holds, as (file id, video key): every
    /// video it was mapped to, less files deleted after watching and files the
    /// viewer chose not to keep.
    #[must_use]
    pub fn kept_videos(&self) -> Vec<(usize, String)> {
        self.chosen_videos(false)
    }

    /// The chosen videos that were deleted after watching, with their keys: the
    /// torrent can fetch them again.
    #[must_use]
    pub fn deleted_videos(&self) -> Vec<(usize, String)> {
        self.chosen_videos(true)
    }

    /// The chosen videos that were deleted (or not), with their keys.
    fn chosen_videos(&self, deleted: bool) -> Vec<(usize, String)> {
        self.episodes
            .keys()
            .chain(self.overrides.keys())
            .copied()
            .collect::<BTreeSet<usize>>()
            .into_iter()
            .filter(|f| self.deleted.contains(f) == deleted)
            .filter(|f| self.files.as_ref().is_none_or(|keep| keep.contains(f)))
            .map(|f| (f, self.video_key(f)))
            .collect()
    }
}

/// The key for a file with no episode number.
#[must_use]
pub fn file_key(file_id: usize) -> String {
    format!("f{file_id}")
}

/// The key for an episode.
#[must_use]
pub fn episode_key(season: u32, episode: u32) -> String {
    format!("{season}:{episode}")
}

/// The key for a film.
pub const MOVIE_KEY: &str = "movie";

/// Season and episode of a key like `1:2`.
#[must_use]
pub fn parse_episode_key(key: &str) -> Option<(u32, u32)> {
    let (season, episode) = key.split_once(':')?;
    Some((season.parse().ok()?, episode.parse().ok()?))
}

/// Film or series, judged from the files: a video without an episode number is a
/// film, alone or beside clips under a third of its size (trailers, interviews).
#[must_use]
pub fn kind_of(videos: &[VideoFile]) -> TitleKind {
    let mut sizes: Vec<u64> = videos.iter().map(|v| v.len).collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let one_film = match sizes.as_slice() {
        [] => false,
        [_] => true,
        [film, extra, ..] => extra.saturating_mul(3) < *film,
    };
    if one_film && videos.iter().all(|v| v.number.is_none()) {
        TitleKind::Movie
    } else {
        TitleKind::Series
    }
}

/// The film among a film torrent's videos: the largest.
#[must_use]
pub fn film_file(videos: &[VideoFile]) -> Option<usize> {
    // The first of equals: `max_by_key` alone would take the last.
    videos
        .iter()
        .max_by_key(|v| (v.len, std::cmp::Reverse(v.file_id)))
        .map(|v| v.file_id)
}

/// The detected video key of each file. A film's torrent holds the film and maybe
/// extras, never episodes, whatever numbers their names carry.
#[must_use]
pub fn detect_keys(videos: &[VideoFile], kind: TitleKind) -> BTreeMap<usize, String> {
    let film = film_file(videos);
    videos
        .iter()
        .map(|v| {
            let key = match (kind, v.number) {
                (TitleKind::Movie, _) if film == Some(v.file_id) => MOVIE_KEY.to_owned(),
                (TitleKind::Movie, _) => file_key(v.file_id),
                (_, Some(n)) => episode_key(n.season, n.episode),
                _ => file_key(v.file_id),
            };
            (v.file_id, key)
        })
        .collect()
}

/// Seconds since the Unix epoch, for ordering shows by recency.
#[must_use]
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Everything persisted between runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Format version; see [`VERSION`].
    pub version: u32,
    /// User settings.
    pub settings: Settings,
    /// Titles in the order they were added.
    pub titles: Vec<Title>,
    /// Torrents in the order they were added.
    pub downloads: Vec<Download>,
    /// Releases never to pick again for a title or one of its videos.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocklist: Vec<Blocked>,
    /// Favorite Live TV channel IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub iptv_favorites: Vec<String>,
    /// Recently watched Live TV channel IDs (most recent first).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub iptv_recent: Vec<String>,
    /// Local household profiles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<profiles::HouseholdProfile>,
    /// Total bytes freed by automatic cleanup and watched-episode deletion.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bytes_freed: u64,
    /// Chronological watch-history log (capped at [`MAX_HISTORY_ENTRIES`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<WatchEvent>,
    /// Active household profile id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub active_profile: String,
    /// Releases Sajilo added to a debrid account, to take back out later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub debrid_added: Vec<DebridAdded>,
    /// The viewer's own video files, from the folders in Settings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<LocalFile>,
    /// Words kept while learning a language from subtitles, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<crate::words::SavedWord>,
    /// The torrents videos were last watched from, here or on a linked device,
    /// to carry on with the same one; the latest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<Origin>,
}

/// The torrent a video was last watched from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    /// The title, by its id here.
    pub title_id: String,
    /// `movie`, or `season:episode`.
    pub video_key: String,
    /// The torrent's info hash.
    pub hash: String,
    /// Its name.
    pub name: String,
    /// A magnet link to it, with its trackers.
    pub link: String,
    /// The video's file in it.
    pub file: usize,
    /// People who sent the most of it, to ask first.
    pub peers: Vec<std::net::SocketAddr>,
}

/// The most [`Origin`]s kept.
const MAX_ORIGINS: usize = 60;

/// Where a [`LocalFile`] lives: on disk or on a media server / `WebDAV` share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Location {
    /// A file on the local filesystem.
    Path(std::path::PathBuf),
    /// A direct-play HTTP(S) URL.
    Url(String),
}

/// One of the viewer's own video files, indexed from a folder or media server.
/// Sajilo never changes or deletes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalFile {
    /// The folder from Settings it was found in.
    pub root: std::path::PathBuf,
    /// Where it is (local path).
    pub path: std::path::PathBuf,
    /// Generalized location (`Path` or `Url`), overriding `path` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    /// Media server id if this file came from a Jellyfin/Emby/WebDAV source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// Media server item id for progress sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    /// The title it belongs to.
    pub title_id: String,
    /// Its video key (`1:2`, `movie`).
    pub key: String,
    /// Size in bytes.
    pub size: u64,
}

impl LocalFile {
    /// Returns the file's location (`Path` or `Url`).
    #[must_use]
    pub fn location(&self) -> Location {
        self.location
            .clone()
            .unwrap_or_else(|| Location::Path(self.path.clone()))
    }
}

/// A release Sajilo added to the viewer's debrid account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebridAdded {
    /// The service.
    pub service: crate::debrid::Service,
    /// The service's id for it.
    pub id: String,
    /// When it was added (Unix seconds).
    pub added_at: u64,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: VERSION,
            settings: Settings::default(),
            titles: Vec::new(),
            downloads: Vec::new(),
            blocklist: Vec::new(),
            iptv_favorites: Vec::new(),
            iptv_recent: Vec::new(),
            profiles: Vec::new(),
            bytes_freed: 0,
            history: Vec::new(),
            active_profile: String::new(),
            debrid_added: Vec::new(),
            files: Vec::new(),
            words: Vec::new(),
            origins: Vec::new(),
        }
    }
}

/// A release blocked for a title: it stalled, or the viewer turned it down.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blocked {
    /// The title it is blocked for.
    pub title_id: String,
    /// The video it is blocked for; `None` for every video (a season pack).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_key: Option<String>,
    /// The release: an info hash, else its link.
    pub key: String,
    /// The release's name, to show.
    pub name: String,
    /// Why it was blocked.
    pub reason: String,
    /// When, in seconds since the Unix epoch.
    pub at: u64,
    /// When the block lifts, in seconds since the Unix epoch; `None` never (the
    /// viewer blocked it, or it predates expiring blocks).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// It only ranks the release last instead of skipping it: its swarm was
    /// slow, not dead.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub demoted: bool,
}

impl Blocked {
    /// Whether it still holds at `now`, in seconds since the Unix epoch.
    #[must_use]
    pub fn live(&self, now: u64) -> bool {
        self.expires_at.is_none_or(|at| at > now)
    }

    fn covers(&self, title_id: &str, video_key: &str, key: &str) -> bool {
        self.title_id == title_id
            && self.key == key
            && self.video_key.as_deref().is_none_or(|v| v == video_key)
    }
}

/// What loading found.
#[derive(Debug)]
pub struct Loaded {
    /// The library.
    pub library: Library,
    /// What a migration did, when the file was from an older version.
    pub migrated: Option<v1::Report>,
}

impl Library {
    /// The torrent video `key` of `title` was last watched from.
    #[must_use]
    pub fn origin(&self, title: &str, key: &str) -> Option<&Origin> {
        self.origins
            .iter()
            .find(|o| o.title_id == title && o.video_key == key)
    }

    /// Remembers `origin`, in place of the video's last one. Returns whether
    /// that is news.
    pub fn set_origin(&mut self, origin: Origin) -> bool {
        if self.origins.contains(&origin) {
            return false;
        }
        self.origins
            .retain(|o| o.title_id != origin.title_id || o.video_key != origin.video_key);
        self.origins.push(origin);
        let excess = self.origins.len().saturating_sub(MAX_ORIGINS);
        self.origins.drain(..excess);
        true
    }

    /// Appends a watch event to `history`, capping at [`MAX_HISTORY_ENTRIES`]
    /// and ignoring events during a private session.
    pub fn record_watch_event(&mut self, event: WatchEvent, is_private: bool) {
        if is_private {
            return;
        }
        self.history.push(event);
        if self.history.len() > MAX_HISTORY_ENTRIES {
            let excess = self.history.len() - MAX_HISTORY_ENTRIES;
            self.history.drain(..excess);
        }
    }

    /// Reads the library from `path`, migrating an older file. An empty library
    /// when the file does not exist.
    ///
    /// A migrated library is saved straight away, after the original was copied to
    /// `library.v1.json` (only if no such backup exists yet).
    ///
    /// # Errors
    /// Fails when the file exists but can't be read or parsed, or the backup or the
    /// migrated library can't be written.
    pub fn load(path: &Path) -> anyhow::Result<Loaded> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Loaded {
                    library: Self::default(),
                    migrated: None,
                });
            }
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let version = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v.get("version").and_then(serde_json::Value::as_u64))
            .unwrap_or(1);
        let (library, report) = Self::parse(&bytes, torrent_files::from_source)
            .with_context(|| format!("parsing {}", path.display()))?;
        if version > u64::from(VERSION) {
            let backup = path.with_file_name(format!("library.v{version}.json"));
            if backup.exists() {
                tracing::info!(backup = %backup.display(), "keeping the existing newer-version backup");
            } else {
                write_atomically(&backup, &bytes)?;
                tracing::info!(backup = %backup.display(), version, "backed up newer library before downgrading");
            }
        }
        if let Some(report) = &report {
            let backup = path.with_file_name("library.v1.json");
            if backup.exists() {
                tracing::info!(backup = %backup.display(), "keeping the existing backup");
            } else {
                write_atomically(&backup, &bytes)?;
            }
            library.save(path)?;
            tracing::info!(%report, "migrated the library");
        }
        Ok(Loaded {
            library,
            migrated: report,
        })
    }

    /// Reads library JSON of any version; an older one is migrated, using
    /// `files_of` to read the file list of a saved torrent.
    ///
    /// # Errors
    /// Fails when it isn't library JSON.
    pub fn parse(
        bytes: &[u8],
        files_of: impl Fn(&str) -> Option<Vec<(usize, String, u64)>>,
    ) -> anyhow::Result<(Self, Option<v1::Report>)> {
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let version = value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        if version >= u64::from(VERSION) {
            if version > u64::from(VERSION) {
                tracing::warn!(
                    version,
                    "library is from a newer Sajilo; unknown parts are ignored"
                );
            }
            let mut library: Self = serde_json::from_value(value)?;
            library.version = VERSION;
            return Ok((library, None));
        }
        let old: v1::Library = serde_json::from_value(value)?;
        let (library, report) = v1::migrate(old, files_of);
        Ok((library, Some(report)))
    }

    /// Writes the library to `path` atomically.
    ///
    /// # Errors
    /// Fails when the folder can't be created or the file can't be written.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_atomically(path, &serde_json::to_vec_pretty(self)?)
    }

    /// A title by id.
    #[must_use]
    pub fn title(&self, id: &str) -> Option<&Title> {
        self.titles.iter().find(|t| t.id == id)
    }

    /// The quality profile for title `id`: its own, else the default one.
    #[must_use]
    pub fn profile_for(&self, id: &str) -> crate::planner::QualityProfile {
        self.settings
            .profile(self.title(id).and_then(|t| t.profile.as_deref()))
    }

    /// Why release `key` is blocked for `video_key` of title `title_id`, if it is.
    #[must_use]
    pub fn blocked(&self, title_id: &str, video_key: &str, key: &str) -> Option<&Blocked> {
        let now = now_secs();
        self.blocklist
            .iter()
            .find(|b| !b.demoted && b.live(now) && b.covers(title_id, video_key, key))
    }

    /// Whether release `key` is ranked last for `video_key` of title `title_id`
    /// after its swarm proved slow.
    #[must_use]
    pub fn demoted(&self, title_id: &str, video_key: &str, key: &str) -> bool {
        let now = now_secs();
        self.blocklist
            .iter()
            .any(|b| b.demoted && b.live(now) && b.covers(title_id, video_key, key))
    }

    /// Forgets blocks that lifted by `now`; true if there were any.
    pub fn drop_expired_blocks(&mut self, now: u64) -> bool {
        let before = self.blocklist.len();
        self.blocklist.retain(|b| b.live(now));
        self.blocklist.len() != before
    }

    /// Blocks a release, replacing an earlier block of it for the same title.
    pub fn block(&mut self, blocked: Blocked) {
        self.unblock(&blocked.title_id, &blocked.key);
        self.blocklist.push(blocked);
    }

    /// Lifts every block of release `key` for title `title_id`; true if there was one.
    pub fn unblock(&mut self, title_id: &str, key: &str) -> bool {
        let before = self.blocklist.len();
        self.blocklist
            .retain(|b| b.title_id != title_id || b.key != key);
        self.blocklist.len() != before
    }

    /// How subtitles look for title `id`: its own style, else the default one.
    #[must_use]
    pub fn subtitle_style_for(&self, id: Option<&str>) -> crate::player::SubtitleStyle {
        id.and_then(|id| self.title(id))
            .and_then(|t| t.subtitle_style)
            .unwrap_or(self.settings.subtitle_style)
    }

    /// How title `id` looks and sounds: its own look, else the default one.
    #[must_use]
    pub fn look_for(&self, id: Option<&str>) -> look::Look {
        id.and_then(|id| self.title(id))
            .and_then(|t| t.look)
            .unwrap_or_else(|| look::Look::of(&self.settings))
    }

    /// A title by id, for changing it.
    pub fn title_mut(&mut self, id: &str) -> Option<&mut Title> {
        self.titles.iter_mut().find(|t| t.id == id)
    }

    /// A download by info hash.
    #[must_use]
    pub fn download(&self, id: &str) -> Option<&Download> {
        self.downloads.iter().find(|d| d.id == id)
    }

    /// A download by info hash, for changing it.
    pub fn download_mut(&mut self, id: &str) -> Option<&mut Download> {
        self.downloads.iter_mut().find(|d| d.id == id)
    }

    /// The title a download belongs to.
    #[must_use]
    pub fn title_of(&self, download_id: &str) -> Option<&Title> {
        self.title(&self.download(download_id)?.title_id)
    }

    /// The title a download belongs to, for changing it.
    pub fn title_of_mut(&mut self, download_id: &str) -> Option<&mut Title> {
        let title_id = self.download(download_id)?.title_id.clone();
        self.title_mut(&title_id)
    }

    /// Progress of a file of a download.
    #[must_use]
    pub fn progress(&self, download_id: &str, file_id: usize) -> Option<&Progress> {
        let download = self.download(download_id)?;
        self.title(&download.title_id)?
            .progress
            .get(&download.video_key(file_id))
    }

    /// Progress of a file of a download, created when missing.
    pub fn progress_mut(&mut self, download_id: &str, file_id: usize) -> Option<&mut Progress> {
        let download = self.download(download_id)?;
        let key = download.video_key(file_id);
        let title_id = download.title_id.clone();
        Some(self.title_mut(&title_id)?.progress.entry(key).or_default())
    }

    /// Whether a file was removed from disk.
    #[must_use]
    pub fn is_deleted(&self, download_id: &str, file_id: usize) -> bool {
        self.download(download_id)
            .is_some_and(|d| d.deleted.contains(&file_id))
    }

    /// Adds a new torrent, under a new `local:` title unless it belongs to `title`.
    pub fn add_download(&mut self, download: Download, title: Option<Title>) {
        let title = title.unwrap_or_else(|| Title {
            id: format!("local:{}", download.id),
            name: download.name.clone(),
            added_at: download.added_at,
            ..Title::default()
        });
        let mut download = download;
        download.title_id.clone_from(&title.id);
        if self.title(&title.id).is_none() {
            self.titles.push(title);
        }
        self.downloads.push(download);
    }

    /// Records which episode each file of a download is, now that its files are
    /// known, and moves progress carried over by file index onto those episodes.
    /// Returns true when something changed.
    pub fn map_files(&mut self, download_id: &str, videos: &[VideoFile]) -> bool {
        let Some(title_id) = self.download(download_id).map(|d| d.title_id.clone()) else {
            return false;
        };
        let kind = if title_id.starts_with("local:") {
            kind_of(videos)
        } else {
            self.title(&title_id)
                .map_or_else(|| kind_of(videos), |t| t.kind)
        };
        let keys = detect_keys(videos, kind);
        let Some(download) = self.download_mut(download_id) else {
            return false;
        };
        let pending = std::mem::take(&mut download.pending);
        let changed = download.episodes != keys || !pending.is_empty();
        // Before 0.8 a film beside extras was kept under its file number.
        let film = keys
            .iter()
            .find(|(file, key)| {
                *key == MOVIE_KEY && download.episodes.get(file) == Some(&file_key(**file))
            })
            .map(|(file, _)| file_key(*file));
        download.episodes = keys;
        let moved: Vec<(String, Progress)> = pending
            .into_iter()
            .map(|(file_id, progress)| (download.video_key(file_id), progress))
            .collect();
        if let Some(title) = self.title_mut(&title_id) {
            if title_id.starts_with("local:") {
                title.kind = kind;
            }
            if let Some(progress) = film.and_then(|key| title.progress.remove(&key)) {
                title
                    .progress
                    .entry(MOVIE_KEY.to_owned())
                    .or_default()
                    .merge(progress);
            }
            for (key, progress) in moved {
                title.progress.entry(key).or_default().merge(progress);
            }
        }
        changed
    }

    /// Moves a download's title to `new_id` (e.g. once TMDB knows it), merging into
    /// a title that already has that id. Returns the title id now in use.
    pub fn rekey_title(
        &mut self,
        download_id: &str,
        new_id: &str,
        kind: TitleKind,
    ) -> Option<String> {
        let old_id = self.download(download_id)?.title_id.clone();
        if old_id == new_id {
            return Some(old_id);
        }
        let index = self.titles.iter().position(|t| t.id == old_id)?;
        if let Some(target) = self.titles.iter().position(|t| t.id == new_id) {
            // Another torrent of the same title: fold this one into it.
            let old = self.titles.remove(index);
            let target = if target > index { target - 1 } else { target };
            let merged = &mut self.titles[target];
            for (key, progress) in old.progress {
                merged.progress.entry(key).or_default().merge(progress);
            }
            merged.last_watched_at = merged.last_watched_at.max(old.last_watched_at);
            merged.added_at = merged.added_at.min(old.added_at);
            if merged.metadata.is_none() {
                merged.metadata = old.metadata;
            }
        } else {
            let title = &mut self.titles[index];
            new_id.clone_into(&mut title.id);
            title.kind = kind;
        }
        for download in &mut self.downloads {
            if download.title_id == old_id {
                new_id.clone_into(&mut download.title_id);
            }
        }
        Some(new_id.to_owned())
    }

    /// Adds a title with nothing downloaded, such as one streamed from an add-on;
    /// returns false when it is already in the library.
    pub fn add_title(&mut self, title: Title) -> bool {
        if self.title(&title.id).is_some() {
            return false;
        }
        self.titles.push(title);
        true
    }

    /// The downloads of a title.
    pub fn downloads_of<'a>(&'a self, title_id: &'a str) -> impl Iterator<Item = &'a Download> {
        self.downloads
            .iter()
            .filter(move |d| d.title_id == title_id)
    }

    /// Removes a download but keeps its title and progress, for a cache cleanup.
    pub fn evict_download(&mut self, download_id: &str) -> Option<Download> {
        let index = self.downloads.iter().position(|d| d.id == download_id)?;
        Some(self.downloads.remove(index))
    }

    /// Removes a title with all its downloads; returns the downloads.
    pub fn remove_title(&mut self, title_id: &str) -> Vec<Download> {
        self.titles.retain(|t| t.id != title_id);
        let (gone, kept) = std::mem::take(&mut self.downloads)
            .into_iter()
            .partition(|d| d.title_id == title_id);
        self.downloads = kept;
        gone
    }

    /// Moves a download to place `to` in the queue (clamped to its length).
    pub fn move_download(&mut self, download_id: &str, to: usize) {
        if let Some(from) = self.downloads.iter().position(|d| d.id == download_id) {
            let download = self.downloads.remove(from);
            let to = to.min(self.downloads.len());
            self.downloads.insert(to, download);
        }
    }

    /// Removes a download; its title goes too when no other download is left.
    /// Returns the removed download.
    pub fn remove_download(&mut self, download_id: &str) -> Option<Download> {
        let index = self.downloads.iter().position(|d| d.id == download_id)?;
        let download = self.downloads.remove(index);
        if !self
            .downloads
            .iter()
            .any(|d| d.title_id == download.title_id)
        {
            self.titles.retain(|t| t.id != download.title_id);
        }
        Some(download)
    }
}

/// Writes `bytes` to `path` without ever leaving a half-written file: a temporary
/// file next to it is written, flushed to disk, then renamed over `path`.
///
/// # Errors
/// Fails when the folder can't be created or the file can't be written.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file =
        std::fs::File::create(&tmp).with_context(|| format!("writing {}", tmp.display()))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .with_context(|| format!("writing {}", tmp.display()))?;
    drop(file);
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_a_little_before_the_stop_but_never_in_the_credits() {
        let at = |position_secs: f64, watched: bool| Progress {
            watched,
            position_secs,
            duration_secs: 1_000.0,
            ..Progress::default()
        };
        assert_eq!(at(400.0, false).resume_from(0.9), Some(395.0));
        assert_eq!(at(10.0, false).resume_from(0.9), None);
        assert_eq!(at(400.0, true).resume_from(0.9), None);
        assert_eq!(at(905.0, false).resume_from(0.9), None);
        // A high threshold still never resumes in the last 5%.
        assert_eq!(at(960.0, false).resume_from(0.99), None);
        assert_eq!(at(940.0, false).resume_from(0.99), Some(935.0));
        // Length unknown: trust the position.
        let unknown = Progress {
            position_secs: 400.0,
            ..Progress::default()
        };
        assert_eq!(unknown.resume_from(0.9), Some(395.0));
    }

    #[test]
    fn sync_offsets_come_from_the_video_then_the_same_release() {
        let own = Progress {
            sync: Some(SyncOffsets {
                subtitle: 1.5,
                audio: 0.0,
            }),
            ..Progress::default()
        };
        let release = ReleaseSync {
            source: "abc".to_owned(),
            offsets: SyncOffsets {
                subtitle: -0.4,
                audio: 0.2,
            },
        };
        assert_eq!(
            sync_for(Some(&own), Some(&release), Some("abc")).subtitle,
            1.5
        );
        let fresh = Progress::default();
        assert_eq!(
            sync_for(Some(&fresh), Some(&release), Some("abc")),
            release.offsets
        );
        assert_eq!(sync_for(None, Some(&release), Some("abc")), release.offsets);
        // Another release, or a direct stream, starts at zero.
        assert_eq!(
            sync_for(None, Some(&release), Some("xyz")),
            SyncOffsets::default()
        );
        assert_eq!(sync_for(None, Some(&release), None), SyncOffsets::default());
        assert_eq!(sync_for(None, None, Some("abc")), SyncOffsets::default());
    }

    #[test]
    fn downloads_move_in_the_queue_and_old_files_load() {
        let mut library = Library::default();
        for id in ["a", "b", "c"] {
            library.downloads.push(Download {
                id: id.to_owned(),
                ..Download::default()
            });
        }
        library.move_download("c", 0);
        library.move_download("a", 99);
        let order: Vec<&str> = library.downloads.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(order, ["c", "b", "a"]);
        // Files from before pausing and the queue existed.
        let old: Download = serde_json::from_str(r#"{"id":"x","name":"","source":"","title_id":"t","added_at":0,"last_used_at":0,"episodes":{},"overrides":{},"deleted":[]}"#).unwrap_or_default();
        assert_eq!(old.id, "x");
        assert!(!old.paused);
        let settings: Settings = serde_json::from_str("{}").unwrap_or_default();
        assert_eq!(settings.downloads_at_once, 0);
    }

    #[test]
    fn hiding_from_continue_lasts_until_played_again() {
        let mut title = Title {
            last_watched_at: 100,
            ..Title::default()
        };
        assert!(!title.hidden_from_continue());
        title.continue_hidden_at = 150;
        assert!(title.hidden_from_continue());
        title.last_watched_at = 200;
        assert!(!title.hidden_from_continue());
    }

    #[test]
    fn a_private_session_leaves_no_history() {
        let mut lib = Library::default();
        lib.titles.push(Title {
            id: "tt1".to_owned(),
            last_watched_at: 10,
            ..Title::default()
        });
        let saved = lib.watch_history();
        if let Some(t) = lib.title_mut("tt1") {
            t.last_watched_at = 99;
            t.progress.insert("1:1".to_owned(), Progress::default());
        }
        lib.titles.push(Title {
            id: "tt2".to_owned(),
            last_watched_at: 50,
            progress: BTreeMap::from([("movie".to_owned(), Progress::default())]),
            ..Title::default()
        });
        lib.restore_watch_history(&saved);
        let t1 = lib.title("tt1").cloned().unwrap_or_default();
        assert_eq!((t1.last_watched_at, t1.progress.len()), (10, 0));
        // Added during the session: stays, without what was watched.
        let t2 = lib.title("tt2").cloned().unwrap_or_default();
        assert_eq!((t2.last_watched_at, t2.progress.len()), (0, 0));
    }
    use crate::episode::order_episodes;

    fn videos(names: &[&str]) -> Vec<VideoFile> {
        order_episodes(
            names
                .iter()
                .enumerate()
                .map(|(i, n)| (i + 10, (*n).to_owned(), 1_000)),
        )
    }

    #[test]
    fn blocks_releases_per_video_or_title() {
        let mut library = Library::default();
        library.block(Blocked {
            title_id: "tt1".to_owned(),
            video_key: Some("1:2".to_owned()),
            key: "abc".to_owned(),
            ..Blocked::default()
        });
        library.block(Blocked {
            title_id: "tt1".to_owned(),
            key: "pack".to_owned(),
            ..Blocked::default()
        });
        assert!(library.blocked("tt1", "1:2", "abc").is_some());
        assert!(
            library.blocked("tt1", "1:3", "abc").is_none(),
            "another episode"
        );
        assert!(
            library.blocked("tt2", "1:2", "abc").is_none(),
            "another title"
        );
        assert!(
            library.blocked("tt1", "5:1", "pack").is_some(),
            "a pack, everywhere"
        );
        assert!(library.unblock("tt1", "abc"));
        assert!(!library.unblock("tt1", "abc"));
        assert!(library.blocked("tt1", "1:2", "abc").is_none());
    }

    #[test]
    fn stall_blocks_expire_and_slow_ones_only_demote() {
        let mut library = Library::default();
        let now = now_secs();
        library.block(Blocked {
            title_id: "tt1".to_owned(),
            key: "dead".to_owned(),
            expires_at: Some(now + 60),
            ..Blocked::default()
        });
        library.block(Blocked {
            title_id: "tt1".to_owned(),
            key: "old".to_owned(),
            expires_at: Some(now.saturating_sub(1)),
            ..Blocked::default()
        });
        library.block(Blocked {
            title_id: "tt1".to_owned(),
            key: "slow".to_owned(),
            expires_at: Some(now + 60),
            demoted: true,
            ..Blocked::default()
        });
        assert!(library.blocked("tt1", "1:1", "dead").is_some());
        assert!(library.blocked("tt1", "1:1", "old").is_none(), "expired");
        assert!(library.blocked("tt1", "1:1", "slow").is_none());
        assert!(library.demoted("tt1", "1:1", "slow"));
        assert!(!library.demoted("tt1", "1:1", "dead"));
        assert!(library.drop_expired_blocks(now));
        assert_eq!(library.blocklist.len(), 2);
        assert!(!library.drop_expired_blocks(now));
        // An old block, without an expiry, still loads and holds.
        let old: Blocked =
            serde_json::from_str(r#"{"title_id":"tt1","key":"k","name":"n","reason":"r","at":1}"#)
                .unwrap_or_default();
        assert_eq!(old.key, "k");
        assert!(old.live(u64::MAX) && !old.demoted);
    }

    #[test]
    fn debrid_accounts_follow_the_switch_in_settings() {
        use crate::debrid::Service;
        let account = |service, token: &str| DebridAccount {
            service,
            token: token.to_owned(),
        };
        let mut settings = Settings {
            debrid_service: Some(Service::RealDebrid),
            debrid_token: " rd ".to_owned(),
            debrid_accounts: vec![
                account(Service::RealDebrid, "rd"),
                account(Service::TorBox, "tb"),
                account(Service::AllDebrid, " "),
            ],
            ..Settings::default()
        };
        assert_eq!(
            settings.active_debrid_accounts(),
            [
                account(Service::RealDebrid, "rd"),
                account(Service::TorBox, "tb")
            ]
        );
        settings.debrid_token.clear();
        assert!(settings.active_debrid_accounts().is_empty(), "no token");
        settings.debrid_token = "rd".to_owned();
        settings.debrid_service = None;
        assert!(settings.active_debrid_accounts().is_empty(), "off");
    }

    fn library_with(download: &str) -> Library {
        let mut library = Library::default();
        library.add_download(
            Download {
                id: download.to_owned(),
                name: "Show.S01.1080p".to_owned(),
                added_at: 5,
                ..Download::default()
            },
            None,
        );
        library
    }

    #[test]
    fn missing_file_gives_empty_library() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let loaded = Library::load(&dir.path().join("none.json"))?;
        assert_eq!(loaded.library.titles.len(), 0);
        assert!(loaded.migrated.is_none());
        assert_eq!(loaded.library.settings.lookahead, 2);
        Ok(())
    }

    #[test]
    fn watch_history_caps_at_limit_and_skips_private_sessions() {
        let mut lib = Library::default();
        lib.record_watch_event(
            WatchEvent {
                profile: String::new(),
                title: "tmdb:movie:1".to_owned(),
                key: MOVIE_KEY.to_owned(),
                at: 100,
                secs_watched: 60,
                finished: false,
            },
            true,
        );
        assert!(lib.history.is_empty(), "private session must not record");

        for idx in 0..=MAX_HISTORY_ENTRIES {
            lib.record_watch_event(
                WatchEvent {
                    profile: String::new(),
                    title: format!("tmdb:movie:{idx}"),
                    key: MOVIE_KEY.to_owned(),
                    at: idx as u64,
                    secs_watched: 10,
                    finished: true,
                },
                false,
            );
        }
        assert_eq!(lib.history.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(lib.history[0].title, "tmdb:movie:1");
        assert_eq!(
            lib.history[MAX_HISTORY_ENTRIES - 1].title,
            format!("tmdb:movie:{MAX_HISTORY_ENTRIES}")
        );
    }

    #[test]
    fn saves_atomically_and_round_trips() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nested/library.json");
        let mut library = library_with("ab");
        library.map_files("ab", &videos(&["Show.S01E01.mkv", "Show.S01E02.mkv"]));
        library.save(&path)?;
        assert!(
            !path.with_extension("json.tmp").exists(),
            "no temporary file left"
        );
        let loaded = Library::load(&path)?;
        assert_eq!(loaded.library, library);
        assert!(loaded.migrated.is_none());
        Ok(())
    }

    #[test]
    fn maps_files_to_episodes_with_overrides() {
        let mut library = library_with("ab");
        assert!(library.map_files(
            "ab",
            &videos(&["Show - 01.mkv", "Show.S01E02.mkv", "Extras.mkv"])
        ));
        let download = library.download("ab").cloned().unwrap_or_default();
        assert_eq!(download.video_key(11), "1:2");
        assert_eq!(
            library.title_of("ab").map(|t| t.kind),
            Some(TitleKind::Series)
        );

        // A messy name fixed by hand, without another migration.
        if let Some(d) = library.download_mut("ab") {
            d.overrides.insert(12, episode_key(1, 3));
        }
        let download = library.download("ab").cloned().unwrap_or_default();
        assert_eq!(download.video_key(12), "1:3");
        assert_eq!(download.file_for("1:3"), Some(12));
        assert!(!library.map_files(
            "ab",
            &videos(&["Show - 01.mkv", "Show.S01E02.mkv", "Extras.mkv"])
        ));
        assert_eq!(
            library.download("ab").map(|d| d.video_key(12)).as_deref(),
            Some("1:3"),
            "overrides survive"
        );
    }

    #[test]
    fn single_files_are_films() {
        let mut library = library_with("cd");
        library.map_files("cd", &videos(&["Some.Film.2019.1080p.mkv"]));
        assert_eq!(
            library.download("cd").map(|d| d.video_key(10)).as_deref(),
            Some(MOVIE_KEY)
        );
        assert_eq!(
            library.title_of("cd").map(|t| t.kind),
            Some(TitleKind::Movie)
        );
    }

    #[test]
    fn a_film_beside_its_extras_is_still_a_film() {
        let mut files = videos(&["Dune.2021.mkv", "Extras/Interview.mkv"]);
        files[0].len = 9_000;
        files[1].len = 300;
        assert_eq!(kind_of(&files), TitleKind::Movie);
        let mut library = library_with("ef");
        let main = files[0].file_id;
        // The place kept by an older version, under the file's number.
        if let Some(d) = library.download_mut("ef") {
            d.episodes.insert(main, file_key(main));
        }
        if let Some(t) = library.titles.first_mut() {
            t.progress.insert(
                file_key(main),
                Progress {
                    position_secs: 600.0,
                    ..Progress::default()
                },
            );
        }
        library.map_files("ef", &files);
        assert_eq!(
            library.download("ef").map(|d| d.video_key(main)).as_deref(),
            Some(MOVIE_KEY)
        );
        let place = library
            .title_of("ef")
            .and_then(|t| t.progress.get(MOVIE_KEY))
            .map(|p| p.position_secs);
        assert_eq!(place, Some(600.0));
        // Two films of a size, or numbered files, are not one film.
        files[1].len = 8_000;
        assert_eq!(kind_of(&files), TitleKind::Series);
        let numbered = videos(&["Show.S01E01.mkv"]);
        assert_eq!(kind_of(&numbered), TitleKind::Series);
        // A film's number in its name is not an episode.
        assert_eq!(
            detect_keys(&numbered, TitleKind::Movie).values().next(),
            Some(&MOVIE_KEY.to_owned())
        );
    }

    #[test]
    fn tracks_time_without_marking_watched() {
        let mut progress = Progress {
            duration_secs: 100.0,
            ..Progress::default()
        };
        progress.record_position(50.0, 7);
        assert!(progress.in_progress());
        assert_eq!(progress.last_watched_at, 7);
        // Playing on never marks it watched: leaving it in the credits does.
        progress.record_position(97.0, 8);
        assert!(!progress.watched && !progress.in_progress());
    }

    #[test]
    fn kept_videos_skip_deleted_and_unchosen_files() {
        let download = Download {
            episodes: BTreeMap::from([
                (0, "1:1".to_owned()),
                (1, "1:2".to_owned()),
                (2, "1:3".to_owned()),
                (3, "1:4".to_owned()),
            ]),
            overrides: BTreeMap::from([(2, "1:9".to_owned())]),
            deleted: BTreeSet::from([0]),
            files: Some(BTreeSet::from([0, 1, 2])),
            ..Download::default()
        };
        assert_eq!(
            download.kept_videos(),
            vec![(1, "1:2".to_owned()), (2, "1:9".to_owned())],
            "file 0 was deleted, file 3 wasn't chosen, and file 2's override wins"
        );
    }

    #[test]
    fn merges_titles_when_a_second_torrent_is_identified() {
        let mut library = library_with("one");
        library.add_download(
            Download {
                id: "two".to_owned(),
                name: "Show.S02".to_owned(),
                ..Download::default()
            },
            None,
        );
        library.map_files("one", &videos(&["Show.S01E01.mkv", "Show.S01E02.mkv"]));
        library.map_files("two", &videos(&["Show.S02E01.mkv", "Show.S02E02.mkv"]));
        if let Some(p) = library.progress_mut("one", 10) {
            p.watched = true;
            p.last_watched_at = 3;
        }
        if let Some(p) = library.progress_mut("two", 10) {
            p.position_secs = 120.0;
            p.last_watched_at = 9;
        }
        library.rekey_title("one", "tmdb:tv:1", TitleKind::Series);
        library.rekey_title("two", "tmdb:tv:1", TitleKind::Series);
        assert_eq!(library.titles.len(), 1);
        let title = &library.titles[0];
        assert_eq!(title.id, "tmdb:tv:1");
        assert!(title.progress.get("1:1").is_some_and(|p| p.watched));
        assert!(
            title
                .progress
                .get("2:1")
                .is_some_and(|p| p.position_secs > 100.0)
        );
        assert!(library.downloads.iter().all(|d| d.title_id == "tmdb:tv:1"));

        library.remove_download("one");
        assert_eq!(library.titles.len(), 1, "the other torrent keeps the title");
        library.remove_download("two");
        assert_eq!(library.titles.len(), 0);
    }

    #[test]
    fn reads_newer_versions_without_failing() -> anyhow::Result<()> {
        let json = br#"{"version": 3, "titles": [], "downloads": [], "future": {"x": 1}}"#;
        let (library, report) = Library::parse(json, |_| None)?;
        assert!(report.is_none());
        assert_eq!(library.version, VERSION);
        Ok(())
    }

    #[test]
    fn load_backs_up_newer_library_before_downgrading() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.json");
        let newer = br#"{"version": 99, "titles": [], "downloads": [], "future": 42}"#;
        std::fs::write(&path, newer)?;
        let loaded = Library::load(&path)?;
        assert_eq!(loaded.library.version, VERSION);
        let backup = dir.path().join("library.v99.json");
        assert_eq!(std::fs::read(&backup)?, newer);
        Ok(())
    }

    #[test]
    fn eviction_keeps_the_title_and_removal_drops_everything() {
        let mut library = library_with("aa");
        let title_id = library.downloads[0].title_id.clone();
        library.add_download(
            Download {
                id: "bb".to_owned(),
                ..Download::default()
            },
            library.title(&title_id).cloned(),
        );
        assert!(library.evict_download("aa").is_some());
        assert!(library.title(&title_id).is_some());
        assert_eq!(library.downloads_of(&title_id).count(), 1);
        assert!(!library.add_title(Title {
            id: title_id.clone(),
            ..Title::default()
        }));
        assert_eq!(library.remove_title(&title_id).len(), 1);
        assert!(library.title(&title_id).is_none());
        assert_eq!(library.downloads.len(), 0);
    }
}
