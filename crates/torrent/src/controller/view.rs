//! The commands the window sends and the snapshot it reads, and building that snapshot.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::engine::Engine;
use crate::lab::{self, PlayRecord, StrategySummary};
use crate::library::{Download, Settings, watch as titles};
use crate::stream_server;
use crate::subtitles::{SubtitleHit, SubtitleQuery};
use crate::title::parse_release_name;

use super::{Controller, episode_label, is_placeholder_name, ratio, shorten};

/// A request from the window.
#[derive(Debug, Clone, Deserialize)]
#[expect(
    clippy::large_enum_variant,
    reason = "UpdateSettings carries the full settings struct"
)]
pub enum Command {
    /// Add a magnet link, http(s) torrent URL or local `.torrent` path. When it holds
    /// more than one video, the viewer is asked which ones to keep (see `Snapshot::choosing`).
    Add(String),
    /// Finish adding a torrent from `Snapshot::choosing` with just these files.
    ConfirmAdd {
        /// The link being added.
        source: String,
        /// File ids of the videos to keep.
        files: Vec<usize>,
    },
    /// Drop a torrent from `Snapshot::choosing` without adding it.
    CancelAdd(String),
    /// Give up what is still being added for a title, by its id.
    StopAdding(String),
    /// Remember the player's volume and mute for the next start.
    SetVolume {
        /// 0–130.
        volume: f64,
        /// Muted.
        muted: bool,
    },
    /// Load a library download again after it failed (see `ShowView::load_error`).
    RetryLoad(String),
    /// Keep the stream picker open instead of playing the best stream by itself.
    ChooseStream,
    /// Give a title its own quality profile; `None` uses the default one.
    SetTitleProfile {
        /// Title id.
        title: String,
        /// Profile id.
        profile: Option<String>,
    },
    /// How many episodes to download ahead for one show; `None` follows Settings and
    /// `Some(usize::MAX)` downloads the whole show.
    SetShowLookahead {
        /// Show id.
        show: String,
        /// The override.
        lookahead: Option<usize>,
    },
    /// Play an episode in the mpv window.
    Play {
        /// Show id.
        show: String,
        /// File index of the episode.
        file_id: usize,
    },
    /// Forget the place in a video, so it plays from the beginning.
    StartOver {
        /// Title id.
        title: String,
        /// The video's key.
        key: String,
    },
    /// Mark an episode watched or unwatched.
    SetWatched {
        /// Show id.
        show: String,
        /// File index of the episode.
        file_id: usize,
        /// New value.
        watched: bool,
    },
    /// Delete an episode's file now and count it as watched.
    DeleteEpisode {
        /// Show id.
        show: String,
        /// File index of the episode.
        file_id: usize,
    },
    /// Remove a show from the library.
    RemoveShow {
        /// Show id.
        show: String,
        /// Also delete everything it downloaded.
        delete_files: bool,
    },
    /// Replace the settings.
    UpdateSettings(Settings),
    /// Stop the video and close the player.
    StopPlayback,
    /// Shows a code that links another of the viewer's devices to this one.
    ShowLinkCode {
        /// API keys and accounts go along too.
        sign_ins: bool,
    },
    /// Takes the code away again.
    HideLinkCode,
    /// Links to the device whose code holds this link.
    LinkWith(String),
    /// Links to the device on this network that shows this PIN.
    LinkWithPin(String),
    /// Unlinks the device with this link id.
    Unlink(String),
    /// Pauses what plays on this linked device and takes over its place.
    TakeOver(String),
    /// Keep the sound delay for the speakers or headphones in use (or not).
    KeepOutputDelay(bool),
    /// Load the Discover rows (add-on catalogs and TMDB), if they are not loaded yet.
    LoadDiscover,
    /// Search titles on TMDB and in add-on catalogs.
    SearchTitles(String),
    /// Protect a title's downloads from cleanup, or stop protecting them.
    SetKeepDownloaded {
        /// Title id.
        title: String,
        /// New value.
        keep: bool,
    },
    /// Download a title for offline use with an optional auto-expiry (`None` removes offline protection).
    SetOffline {
        /// Title id.
        title: String,
        /// Expiry window, or `None` to stop keeping offline.
        expiry: Option<crate::planner::OfflineExpiry>,
    },
    /// Toggle Travel / Offline Mode.
    SetOfflineMode(bool),
    /// Switch the active local household profile.
    SwitchProfile(String),
    /// Create a new local household profile.
    CreateProfile {
        /// Display name.
        name: String,
        /// Whether to enable Kids/NSFW filtering.
        kids_safe: bool,
        /// Avatar colour; `None` picks the next one.
        avatar: Option<u8>,
        /// A PIN to ask before switching to it.
        pin: Option<String>,
    },
    /// Change a household profile's name, Kids mode and avatar colour.
    UpdateProfile {
        /// Profile id.
        id: String,
        /// New name; empty keeps the old one.
        name: String,
        /// Whether to enable Kids/NSFW filtering.
        kids_safe: bool,
        /// Avatar colour.
        avatar: u8,
    },
    /// Set a household profile's PIN, or remove it with `None`.
    SetProfilePin {
        /// Profile id.
        id: String,
        /// The new PIN, or `None` to remove it.
        pin: Option<String>,
    },
    /// Delete a non-default local household profile.
    DeleteProfile(String),
    /// Take a title off Continue watching until something in it is played again.
    HideFromContinue(String),
    /// Play a random episode of a title, and keep shuffling after it.
    Shuffle(String),
    /// Add a folder of the viewer's own videos, and look through it.
    AddFolder(crate::local::Folder),
    /// Take a folder out; its files leave the library, nothing is deleted.
    RemoveFolder(std::path::PathBuf),
    /// Look through the folders again now.
    ScanFolders,
    /// Fix match: a title made from files is really this TMDB title.
    FixMatch {
        /// The title as it is now.
        title: String,
        /// The TMDB title id it is (`tmdb:tv:1399`).
        to: String,
        /// Its name on TMDB.
        name: String,
        /// Its year on TMDB.
        year: Option<u16>,
    },
    /// Import add-ons, library, and progress from a Stremio account (one-shot;
    /// credentials are never stored).
    ImportStremio {
        /// Stremio account email.
        email: String,
        /// Stremio account password.
        password: String,
    },
    /// Import add-ons from an exported Stremio JSON list of `transportUrl`s.
    ImportStremioAddonsJson(String),
    /// Connect and sync a Jellyfin or Emby media server.
    AddMediaServer {
        /// Server kind (`Jellyfin` or `Emby`).
        kind: crate::mediaserver::ServerKind,
        /// Base URL (`https://media.example.com`).
        url: String,
        /// Username (used once to authenticate; never stored).
        username: String,
        /// Password (used once to authenticate; never stored).
        password: String,
    },
    /// Disconnect and remove a media server by id.
    RemoveMediaServer(String),
    /// Re-sync all connected media servers now.
    SyncMediaServers,
    /// Start Plex.tv PIN OAuth.
    StartPlexAuth,
    /// Poll Plex.tv PIN OAuth once.
    PollPlexAuth,
    /// Connect and sync a `WebDAV` network share.
    AddWebDavShare {
        /// Display name.
        name: String,
        /// Base `WebDAV` URL.
        url: String,
        /// Optional username.
        username: String,
        /// Optional password.
        password: String,
    },
    /// Remove a `WebDAV` share by id.
    RemoveWebDavShare(String),
    /// Start Trakt device OAuth.
    StartTraktAuth {
        /// Optional user-supplied client id.
        client_id: String,
        /// Optional user-supplied client secret.
        client_secret: String,
    },
    /// Poll Trakt device token once.
    PollTraktAuth,
    /// Disconnect Trakt.
    DisconnectTrakt,
    /// Start Simkl PIN OAuth.
    StartSimklAuth {
        /// Optional user-supplied client id.
        client_id: String,
    },
    /// Poll Simkl PIN once.
    PollSimklAuth,
    /// Disconnect Simkl.
    DisconnectSimkl,
    /// Sync connected Trakt / Simkl trackers now.
    SyncTrackers,
    /// Start `AniList` sign-in: opens its approval page (optional own client id).
    StartAniListAuth {
        /// Optional client id override.
        client_id: String,
    },
    /// Finish `AniList` sign-in with the token (or address) the viewer pasted.
    FinishAniListAuth {
        /// What was pasted.
        pasted: String,
    },
    /// Disconnect `AniList`.
    DisconnectAniList,
    /// Start `MyAnimeList` sign-in (PKCE; optional own client id).
    StartMalAuth {
        /// Optional client id override.
        client_id: String,
    },
    /// Finish `MyAnimeList` sign-in with the address the viewer pasted.
    FinishMalAuth {
        /// What was pasted.
        pasted: String,
    },
    /// Disconnect `MyAnimeList`.
    DisconnectMal,
    /// Choose the language a title plays in (`None` follows Settings).
    SetTitleAudio {
        /// Title id.
        title: String,
        /// Its two-letter code.
        language: Option<String>,
    },
    /// Read which languages the copy of a video on this computer has.
    FindAudio {
        /// Title id.
        title: String,
        /// Video key.
        key: String,
    },
    /// Export library, add-ons, and settings into a `.sajilo-backup` file.
    ExportBackup {
        /// Destination file path.
        path: std::path::PathBuf,
        /// Whether to include API keys and tokens.
        include_secrets: bool,
    },
    /// Import and merge a `.sajilo-backup` file.
    ImportBackup(std::path::PathBuf),
    /// Encrypt and push a backup bundle to a `GitHub` Gist.
    CloudSyncPush {
        /// Client-side encryption passphrase.
        passphrase: String,
        /// `GitHub` personal access token (`gist` scope).
        gist_token: String,
        /// Existing Gist ID to update, or `None` to create a new secret Gist.
        gist_id: Option<String>,
    },
    /// Pull and decrypt a backup bundle from a `GitHub` Gist.
    CloudSyncPull {
        /// Client-side decryption passphrase.
        passphrase: String,
        /// `GitHub` personal access token (`gist` scope).
        gist_token: String,
        /// Gist ID to fetch.
        gist_id: String,
    },
    /// Start advertising this device on LAN Wi-Fi with a 6-digit PIN.
    StartLanSync,
    /// Stop the LAN Wi-Fi sync server.
    StopLanSync,
    /// Pair with another Sajilo device on LAN Wi-Fi and merge its library.
    PairLanSync {
        /// Host and port (`192.168.1.10:12345`).
        addr: String,
        /// 6-digit pairing PIN shown on the other device.
        pin: String,
    },
    /// Play one of the viewer's own files.
    PlayFile {
        /// Title id.
        title: String,
        /// Video key (`1:2`, `movie`).
        key: String,
    },
    /// Stop shuffling; the next episode is the following one again.
    StopShuffle,
    /// Mark where a title's opening runs, for files whose chapters don't say;
    /// `None` forgets it.
    SetIntroMarker {
        /// Title id.
        title: String,
        /// (start, end) seconds.
        intro: Option<(f64, f64)>,
    },
    /// Start or end a private session: nothing watched during it is remembered.
    SetPrivateSession(bool),
    /// Pause a download on the Downloads page, or let it go on.
    PauseDownload {
        /// Download id.
        id: String,
        /// Paused.
        paused: bool,
    },
    /// Move a download to place `to` in the Downloads queue.
    MoveDownload {
        /// Download id.
        id: String,
        /// Its new place, from 0.
        to: usize,
    },
    /// Delete a download and its files; its title and what was watched stay.
    DeleteDownload(String),
    /// Open a genre's page, fetching its popular films and series.
    OpenGenre(String),
    /// Ask to be told when an episode airs, or stop asking.
    SetReminder {
        /// Title id.
        title: String,
        /// Video key.
        video: String,
        /// On or off.
        on: bool,
    },
    /// Download a season, or the next few episodes, of a series.
    DownloadEpisodes {
        /// Title id.
        title: String,
        /// Which episodes.
        scope: crate::planner::GrabScope,
    },
    /// Download the episodes of a series the viewer picked.
    DownloadChosen {
        /// Title id.
        title: String,
        /// Their video keys, such as `1:4`.
        keys: Vec<String>,
        /// Keep the title's files for 30 days, even once watched.
        keep: bool,
    },
    /// Mark one video of a title watched or unwatched; `None` marks every known one.
    SetVideoWatched {
        /// Title id.
        title: String,
        /// Video key (`1:2`, `movie`), or `None` for the whole title.
        video_key: Option<String>,
        /// New value.
        watched: bool,
    },
    /// Put a title on the Watchlist or Favorites, or take it off. A title not yet in
    /// the library (the open title page's) is added.
    SetTitleList {
        /// Title id.
        title: String,
        /// Which list.
        list: TitleList,
        /// On or off.
        on: bool,
    },
    /// Remove a title and all its downloads from the library.
    RemoveTitle {
        /// Title id.
        title: String,
        /// Also delete the downloaded files.
        delete_files: bool,
    },
    /// Open a title's page, loading its details and episodes.
    OpenTitle(Box<crate::discovery::TitleCard>),
    /// Look for ways to watch a film or episode: streams from add-ons and releases
    /// from indexers, merged into `Snapshot::streams`.
    FindStreams(Box<StreamRequest>),
    /// Pre-buffer the opening seconds of a title on hover or detail open.
    PrewarmTitle(Box<crate::discovery::TitleCard>),
    /// Cancel and delete all unused speculative pre-warm handles.
    ClearPrewarms,
    /// The page of this title is still open: keep what was warmed up for it.
    KeepWarm(String),
    /// Play one of the found streams.
    PlayStream {
        /// The film or episode.
        request: Box<StreamRequest>,
        /// The chosen stream.
        candidate: Box<crate::streams::Candidate>,
    },
    /// Never pick this release again for the video (for the whole title, when it
    /// is a season pack).
    BlockStream {
        /// The film or episode.
        request: Box<StreamRequest>,
        /// The release.
        candidate: Box<crate::streams::Candidate>,
    },
    /// Lift a block: release `key` (see `Candidate::key`) for title `title`.
    Unblock {
        /// Title id.
        title: String,
        /// The release.
        key: String,
    },
    /// Hide the notice.
    DismissNotice,
    /// Take back the last removal, marking a whole title watched, or a title
    /// left out of suggestions.
    UndoLast,
    /// Leave a title out of suggestions.
    NotInterested(Box<crate::discovery::TitleCard>),
    /// Suggest this profile's left out titles again.
    ForgetNotInterested,
    /// Put a title seen while browsing on the Watchlist.
    SaveForLater(Box<crate::discovery::TitleCard>),
    /// The pointer stopped on this title: fetch its details, so its page opens
    /// complete.
    LookAhead(Box<crate::discovery::TitleCard>),
    /// Change how subtitles look: the default style (`title` `None`), or one
    /// title's own (`style` `None` drops it, so the default applies again).
    SetSubtitleStyle {
        /// Title id, for its own style.
        title: Option<String>,
        /// The style.
        style: Option<crate::player::SubtitleStyle>,
    },
    /// Change the picture and sound: the default look (`title` `None`), or one
    /// title's own (`look` `None` drops it, so the default applies again).
    SetLook {
        /// Title id, for its own look.
        title: Option<String>,
        /// The look.
        look: Option<crate::library::look::Look>,
    },
    /// Install a Stremio add-on from its manifest URL (`https://` or `stremio://`).
    InstallAddon {
        /// What the viewer pasted.
        url: String,
        /// Allow it to be on this computer or the local network.
        allow_local: bool,
    },
    /// Fetch an add-on's manifest again, picking up new versions and settings.
    UpdateAddon(String),
    /// Send a sample system notification (Settings → App → Notifications).
    TestNotification,
    /// Uninstall an add-on by id.
    RemoveAddon(String),
    /// Switch an add-on on or off.
    SetAddonEnabled {
        /// Add-on id.
        id: String,
        /// New state.
        enabled: bool,
    },
    /// Check that an add-on answers.
    TestAddon(String),
    /// Search OpenSubtitles for what is playing.
    SearchSubtitles(SubtitleQuery),
    /// Download a found subtitle and switch to it while the video keeps playing.
    DownloadSubtitle(SubtitleHit),
    /// Delete all unpinned cached downloads from disk while keeping watch progress.
    ClearWatchCache,
    /// Sum up what was watched (in the newest year when `None`).
    Review(Option<crate::review::Period>),
    /// Load or refresh the Live TV catalog.
    LoadIptv {
        /// Ignore the 24h disk cache and fetch fresh playlists.
        refresh: bool,
    },
    /// Lazily probe liveness for a visible slice of channel IDs.
    ProbeIptv(Vec<String>),
    /// Start playing a Live TV channel by ID.
    PlayChannel(String),
    /// Toggle a Live TV channel as a favorite.
    ToggleFavoriteChannel(String),
    /// Clear the 24h offline cache so failed channels can be retried.
    ClearIptvOffline,
    /// Scan the local network for DLNA TVs and ensure the LAN web player URL is ready.
    DiscoverCastDevices,
    /// Turn home sharing on (if it isn't) and make a fresh code for phones.
    OpenPhoneLibrary,
    /// Home sharing on or off, guests allowed or not, and the server's name.
    SetHomeSharing {
        /// Serve the library to the house.
        enabled: bool,
        /// Let anyone on the Wi-Fi continue as a guest.
        guest: bool,
        /// The name devices see; empty for "Sajilo".
        name: String,
        /// New devices must ask, and someone here allows them.
        ask_new_devices: bool,
    },
    /// Let in (or turn away) the device asking to join with this id.
    AnswerDevice {
        /// The knock's id.
        id: String,
        /// Let it in.
        allow: bool,
    },
    /// Forget every device allowed before: each must ask again.
    ForgetDevices,
    /// The computer starts a watch party for this video key.
    StartParty(String),
    /// The computer plays or pauses a watch party for everyone.
    SteerParty {
        /// Its code.
        id: String,
        /// Pause (else play).
        paused: bool,
    },
    /// The computer ends a watch party for everyone.
    EndParty(String),
    /// The computer joins a watch party and plays it here too, in step.
    /// Send it before the `Play` or `PlayFile` that starts the video.
    WatchPartyHere(String),
    /// The computer stops keeping its player in step with a watch party (it
    /// stays in the party).
    StopPartyHere,
    /// Allow, block or forget a device the computer knows.
    JudgeDevice {
        /// The device's id.
        id: String,
        /// What to do.
        verdict: crate::home::gate::Verdict,
    },
    /// What guests may see.
    SetGuestAccess(crate::home::TitleAccess),
    /// Whether a profile is offered on other devices, and what it may see.
    SetProfileSharing {
        /// Profile id.
        id: String,
        /// Only usable on this computer.
        hidden: bool,
        /// What it may see on other devices.
        access: crate::home::TitleAccess,
        /// May find new titles there and have this computer get them.
        browse: bool,
    },
    /// Sign out the device with this short id.
    SignOutDevice(String),
    /// Start casting the active video to the DLNA renderer with this UDN.
    CastToDevice(String),
    /// Control playback on the active DLNA renderer.
    CastControl(CastControlAction),
    /// Stop casting and resume playback locally on the laptop.
    StopCast,
    /// Play the video being cast here as well, while the TV goes on.
    WatchHereToo,
    /// Answers the offer to wait for a slow download.
    ChoosePace(PaceChoice),
    /// Refresh the list of local network interfaces for VPN Guard.
    RefreshNetworkInterfaces,
    /// Run an opt-in IP leak check against `api.ipify.org`.
    CheckIpLeak,
    /// Align the active subtitle track to the video's speech (`earshot` + `rustfft`).
    SyncSubtitles,
    /// Download a speech model; sent only from the viewer's click (`E5`).
    DownloadWhisperModel(crate::transcribe::WhisperModel),
    /// Delete a downloaded speech model.
    DeleteWhisperModel(crate::transcribe::WhisperModel),
    /// Make subtitles for the playing video from its speech.
    MakeSubtitles(crate::transcribe::Output),
    /// Turn learning from subtitles on or off, and pausing after each line.
    SetLearning(crate::library::Learning),
    /// Look up a word the viewer clicked in the subtitles.
    LookUpWord {
        /// The word.
        word: String,
        /// The line it is in.
        line: String,
        /// The subtitles' language, as the track gives it.
        language: String,
    },
    /// Hide the word looked up.
    CloseLookup,
    /// Keep the word looked up.
    KeepWord,
    /// Drop a kept word.
    ForgetWord(String),
    /// Set the active MIT shader preset live (`E1`).
    SetShaderPreset(crate::player::ShaderPreset),
    /// Toggle Smooth Motion (`video-sync=display-resample` + optional interpolation) live (`E3`).
    SetSmoothMotion {
        /// Enable `display-resample`.
        enabled: bool,
        /// Enable frame interpolation (`interpolation=yes`).
        interpolation: bool,
    },
}

/// Transport action sent to an active DLNA renderer.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub enum CastControlAction {
    /// Resume playback.
    Play,
    /// Pause playback.
    Pause,
    /// Seek to `secs` from the start.
    Seek(f64),
    /// Stop playback on the renderer without resuming locally.
    Stop,
    /// Go on to the next episode.
    Next,
    /// As loud as this, 0 to 100, and not muted.
    Volume(u8),
    /// Muted or not.
    Mute(bool),
}

/// A discovered DLNA renderer on the local network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CastDeviceView {
    /// Unique device name.
    pub udn: String,
    /// Human-friendly TV or speaker name.
    pub friendly_name: String,
    /// A Chromecast (Google Cast) rather than a DLNA TV.
    pub chromecast: bool,
}

/// Subtitles on the TV.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub enum CastSubtitles {
    /// None picked.
    #[default]
    Off,
    /// Being made ready for the TV.
    Preparing(String),
    /// Showing.
    On(String),
    /// Inside a video that is still downloading.
    Waiting(String),
    /// Why they can't be shown.
    Failed(String),
}

/// Current LAN casting and web-player state.
#[expect(clippy::struct_excessive_bools, reason = "independent facts")]
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CastView {
    /// Whether SSDP discovery is currently running.
    pub discovering: bool,
    /// Discovered DLNA renderers on the local network.
    pub devices: Vec<CastDeviceView>,
    /// The renderer currently being cast to, if any.
    pub active_device: Option<CastDeviceView>,
    /// The show or film on it.
    pub title: String,
    /// The episode, such as `S01E02 · Pilot`.
    pub detail: Option<String>,
    /// Wide artwork of what plays.
    pub backdrop_url: Option<String>,
    /// Its poster.
    pub poster_url: Option<String>,
    /// How loud the device is, once it said so; `None` if it can't be set.
    pub volume: Option<crate::cast::Volume>,
    /// The player here stands aside for the TV: it shows the remote. False
    /// once the viewer watches something here too.
    pub covers_player: bool,
    /// There is an episode after this one.
    pub has_next: bool,
    /// The subtitles on it.
    pub subtitles: CastSubtitles,
    /// Tokenized LAN web-player URL (`/watch/{token}`) while LAN streaming is active.
    pub watch_url: Option<String>,
    /// Latest synced playback position in seconds.
    pub position_secs: f64,
    /// Latest synced duration in seconds.
    pub duration_secs: f64,
    /// Whether the remote renderer is paused.
    pub paused: bool,
    /// Last casting error, if any.
    pub error: Option<String>,
    /// When the phone player last reported that it was playing (it reports
    /// every 5 s); `None` once it reports a pause.
    #[serde(skip)]
    pub phone_playing_at: Option<Instant>,
    /// The video the phone last reported a position for, and the position.
    pub phone_video: Option<String>,
    /// See [`Self::phone_video`].
    pub phone_secs: f64,
    /// Where the phone got to, if it was in the video open here.
    pub phone_here: Option<f64>,
}

/// Home sharing, for Settings and the phone button.
#[expect(clippy::struct_excessive_bools, reason = "independent switches")]
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct HomeView {
    /// Turned on in Settings.
    pub enabled: bool,
    /// The server is up and sharing.
    pub running: bool,
    /// Guests may sign in.
    pub guest: bool,
    /// The name set for it (empty: "Sajilo").
    pub name: String,
    /// The address to open on a device, such as `http://192.168.1.20`.
    pub ip_url: Option<String>,
    /// The code's link: it signs a phone in as the profile in use here.
    pub pair_url: Option<String>,
    /// The same, opening the video playing here.
    pub continue_url: Option<String>,
    /// ffmpeg isn't installed, so phones can't play most videos.
    pub ffmpeg_missing: bool,
    /// Signed-in devices, connected ones first.
    pub devices: Vec<DeviceView>,
    /// New devices must ask to join.
    pub ask_new_devices: bool,
    /// Devices asking to join now, oldest first.
    pub knocks: Vec<KnockView>,
    /// Devices allowed or blocked, newest first.
    pub known_devices: Vec<KnownDeviceView>,
    /// Groups watching together.
    pub parties: Vec<PartyView>,
    /// What the computer offers to watch together.
    pub party_picks: Vec<PartyPickView>,
}

/// A device asking to join.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct KnockView {
    /// Id to answer it by.
    pub id: String,
    /// What it is ("iPhone").
    pub device: String,
    /// Its address.
    pub address: String,
    /// When it asked (Unix seconds).
    pub at: u64,
}

/// A device allowed or blocked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct KnownDeviceView {
    /// Id to change it by.
    pub id: String,
    /// What it is ("iPhone").
    pub device: String,
    /// Its address then.
    pub address: String,
    /// When it was allowed or blocked (Unix seconds).
    pub at: u64,
    /// Turned away.
    pub blocked: bool,
}

/// A group watching together.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one party, shown as they are"
)]
pub struct PartyView {
    /// Its code.
    pub id: String,
    /// What they watch ("Show · S01E02").
    pub label: String,
    /// Who leads it ("This computer", or a person's name).
    pub host: String,
    /// Everyone pauses, plays and skips together (else the host leads).
    pub together: bool,
    /// Who's in it, the computer left out.
    pub members: Vec<PartyMemberView>,
    /// Paused.
    pub paused: bool,
    /// Where the video was at `clock_ms`, in seconds.
    pub position_secs: f64,
    /// When this was read (Unix ms), to run the clock on from.
    pub clock_ms: u64,
    /// The computer is in it (it started it here, or joined).
    pub hosted_here: bool,
    /// The computer's player is keeping in step with it now.
    pub watching_here: bool,
    /// How the computer plays its video, to watch along.
    pub play_here: Option<PlayHere>,
    /// The code to scan to join it.
    pub join_url: Option<String>,
    /// Its picture (backdrop, else poster).
    pub image: Option<String>,
    /// Its poster.
    pub poster: Option<String>,
}

impl PartyView {
    /// Where the video is at `now_ms`.
    #[must_use]
    pub fn position_at(&self, now_ms: u64) -> f64 {
        if self.paused {
            self.position_secs
        } else {
            #[expect(
                clippy::cast_precision_loss,
                reason = "milliseconds since the last read are small"
            )]
            let gone = now_ms.saturating_sub(self.clock_ms) as f64 / 1000.0;
            self.position_secs + gone
        }
    }
}

/// Someone in a watch party.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PartyMemberView {
    /// Their name.
    pub name: String,
    /// Their device ("iPhone").
    pub device: String,
}

/// How the computer plays a video it has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum PlayHere {
    /// A file of a download.
    Download {
        /// The download's id.
        show: String,
        /// The file.
        file_id: usize,
    },
    /// One of the viewer's own files.
    File {
        /// The title id.
        title: String,
        /// The video key.
        key: String,
    },
}

/// Something the computer offers to watch together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PartyPickView {
    /// The video's key.
    pub key: String,
    /// The title's name.
    pub title: String,
    /// "S1E2 · Pilot", or empty for a film.
    pub episode: String,
    /// Its poster.
    pub poster: Option<String>,
    /// Playing on the computer now: a party starts from where it is.
    pub playing: bool,
}

impl HomeView {
    /// Devices connected now.
    #[must_use]
    pub fn connected(&self) -> usize {
        self.devices.iter().filter(|d| d.connected).count()
    }

    /// Devices playing something now.
    #[must_use]
    pub fn watching(&self) -> usize {
        self.devices
            .iter()
            .filter(|d| d.connected && d.watching.is_some() && !d.paused)
            .count()
    }
}

/// A signed-in device.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DeviceView {
    /// Short id to sign it out by.
    pub id: String,
    /// The profile's name, or "Guest".
    pub name: String,
    /// Signed in as a guest.
    pub guest: bool,
    /// The profile's avatar colour.
    pub avatar: Option<u8>,
    /// "iPhone", "Android phone"…
    pub device: String,
    /// Its IP address.
    pub address: String,
    /// Heard from in the last few seconds.
    pub connected: bool,
    /// When it was last heard from (Unix seconds).
    pub last_seen: u64,
    /// What it's playing ("Title · S01E02"), if anything.
    pub watching: Option<String>,
    /// Where, in seconds.
    pub position_secs: f64,
    /// The video's length, in seconds.
    pub duration_secs: f64,
    /// Paused.
    pub paused: bool,
}

/// How long after the phone's last "playing" report it still counts as
/// playing: three missed reports.
const PHONE_GRACE: std::time::Duration = std::time::Duration::from_secs(15);

impl CastView {
    /// Whether a TV or a phone is playing what this computer serves, so the
    /// computer must stay awake even though its own player is paused.
    #[must_use]
    pub fn remote_playing(&self, now: Instant) -> bool {
        (self.active_device.is_some() && !self.paused)
            || self
                .phone_playing_at
                .is_some_and(|at| now.saturating_duration_since(at) < PHONE_GRACE)
    }
}

/// A torrent whose metadata is loaded, waiting for the viewer to pick its videos.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FileChoice {
    /// The link being added.
    pub source: String,
    /// Torrent name.
    pub name: String,
    /// Videos in watch order.
    pub files: Vec<ChoiceFile>,
    /// Files ticked to begin with: what the library already keeps, or every video.
    pub preselected: Vec<usize>,
}

/// One video in a `FileChoice`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ChoiceFile {
    /// File index in the torrent.
    pub file_id: usize,
    /// Path inside the torrent.
    pub path: String,
    /// Episode label such as `S01E02`, if the name has one.
    pub episode: Option<String>,
    /// Size in bytes.
    pub len: u64,
}

/// State of the subtitle search panel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SubtitleSearchView {
    /// A search or download is in flight.
    pub loading: bool,
    /// Results of the last search.
    pub results: Vec<SubtitleHit>,
    /// What went wrong, if anything.
    pub error: Option<String>,
    /// File id of the subtitle most recently added to the player.
    pub added: Option<i64>,
}

/// One second of swarm activity for a torrent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct SwarmSample {
    /// Download speed in MiB/s.
    pub down_mibps: f64,
    /// Upload speed in MiB/s.
    pub up_mibps: f64,
    /// Connected peers.
    pub peers: u32,
    /// Connected peers that have everything.
    pub seeders: u32,
    /// Peers being connected to.
    pub connecting: u32,
}

/// Seconds of swarm history kept per torrent.
pub const HISTORY_SECS: usize = 300;

/// TMDB's rows on the Discover page. Add-on rows are in `Snapshot::addon_shelves`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DiscoverView {
    /// TMDB rows are loading.
    pub loading: bool,
    /// Trending, popular and top rated rows from TMDB.
    pub shelves: Vec<(String, Vec<crate::discovery::TitleCard>)>,
    /// Problem talking to TMDB.
    pub error: Option<String>,
}

/// State of the title search.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TitleSearchView {
    /// Query of the last search.
    pub query: String,
    /// A search is in flight.
    pub loading: bool,
    /// Titles found.
    pub results: Vec<crate::discovery::TitleCard>,
    /// Sources that failed, with why.
    pub failures: Vec<(String, String)>,
    /// People whose name matches, with their films and series.
    pub people: Vec<crate::discovery::Person>,
    /// The genre the query names, for a link to its page.
    pub genre: Option<String>,
}

/// A genre's page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GenreView {
    /// Genre name; empty before one is opened.
    pub name: String,
    /// Its lists are being fetched.
    pub loading: bool,
    /// Popular films.
    pub films: Vec<crate::discovery::TitleCard>,
    /// Popular series.
    pub series: Vec<crate::discovery::TitleCard>,
    /// Why they couldn't be fetched.
    pub error: Option<String>,
}

/// The title page being shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DetailView {
    /// Title id.
    pub id: String,
    /// Details are being loaded.
    pub loading: bool,
    /// The title, with the viewer's progress when it is in the library.
    pub title: Option<crate::library::Title>,
    /// It is in the library.
    pub in_library: bool,
    /// Why details couldn't be loaded.
    pub error: Option<String>,
    /// Films and episodes of this title that its torrents hold, playable from disk.
    pub local: Vec<LocalVideo>,
    /// Languages those can be heard in, by video key, once read.
    pub audio: Vec<(String, Vec<String>)>,
    /// Aggregated ratings from `MDBList` (cached 7 days).
    pub ratings: Vec<crate::mdblist::MdblistRating>,
}

/// A film or episode of a title held by one of its torrents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalVideo {
    /// Video key (`1:2`, `movie`).
    pub key: String,
    /// The torrent (show id) holding it.
    pub show: String,
    /// Its file in that torrent.
    pub file_id: usize,
    /// Deleted after watching: playing it downloads it again from the torrent.
    pub deleted: bool,
    /// One of the viewer's own files (`show` and `file_id` unused).
    pub file: bool,
}

/// A film or episode to find streams for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamRequest {
    /// The title: added to the library when something is played, if it isn't yet.
    pub title: crate::library::Title,
    /// `movie`, or `season:episode` such as `4:2`.
    pub video_key: String,
    /// Play the best stream the title's profile accepts as soon as the search
    /// ends, rather than waiting for a pick.
    pub auto_play: bool,
}

/// State of the stream picker.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StreamsView {
    /// The title searched.
    pub title_id: String,
    /// The video searched.
    pub video_key: String,
    /// A search is in flight.
    pub loading: bool,
    /// Ways to watch, best first.
    pub candidates: Vec<crate::streams::Candidate>,
    /// Add-ons and indexers that failed, with why.
    pub failures: Vec<(String, String)>,
    /// What's happening with the chosen stream, or why it can't play.
    pub message: Option<String>,
    /// The best stream will play by itself when the search ends.
    pub auto_play: bool,
    /// Name of the quality profile streams are ranked by.
    pub profile: String,
}

/// An installed add-on as the window shows it. The manifest URL isn't included:
/// it can hold the add-on's settings and tokens. `share_url` has it only when it
/// can't (see [`crate::addon::shareable_url`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags shown as separate badges"
)]
pub struct AddonView {
    /// Manifest id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Version.
    pub version: String,
    /// Description.
    pub description: String,
    /// Logo URL.
    pub logo: Option<String>,
    /// Where it is hosted.
    pub host: String,
    /// Resources it serves.
    pub resources: Vec<String>,
    /// Content types it handles.
    pub types: Vec<String>,
    /// Number of catalogs.
    pub catalogs: usize,
    /// Switched on.
    pub enabled: bool,
    /// May be on the local network.
    pub allow_local: bool,
    /// Its settings page.
    pub configure_url: Option<String>,
    /// It needs configuring before it works.
    pub configuration_required: bool,
    /// It returns torrent streams.
    pub p2p: bool,
    /// Its content is for adults.
    pub adult: bool,
    /// Result of the last test.
    pub test: Option<Result<String, String>>,
    /// Its manifest URL, when it is safe to send to someone else.
    pub share_url: Option<String>,
}

/// State of the add-on list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AddonsView {
    /// Installed add-ons.
    pub installed: Vec<AddonView>,
    /// An install is in flight.
    pub installing: bool,
    /// Ids being updated or tested.
    pub busy: Vec<String>,
    /// Outcome of the last install or update: success, and what to say.
    pub message: Option<(bool, String)>,
}

/// State of Sajilo's own Torznab API.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ServerStatus {
    /// The URL it serves, while running.
    pub listening: Option<String>,
    /// Why it couldn't start.
    pub error: Option<String>,
}

/// State of the Lab page.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LabView {
    /// Results per prefetch strategy.
    pub summary: Vec<StrategySummary>,
    /// The most recent playbacks, newest first.
    pub recent: Vec<PlayRecord>,
    /// Strategy active now.
    pub current_strategy: String,
    /// Where the records are stored.
    pub log_path: String,
}

/// How one episode looks right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags the window reads directly"
)]
pub struct EpisodeView {
    /// File index of the episode.
    pub file_id: usize,
    /// Short label such as `S01E02`.
    pub label: String,
    /// File name without folders.
    pub file_name: String,
    /// File size in bytes.
    pub size: u64,
    /// Bytes downloaded and verified.
    pub downloaded: u64,
    /// Selected for download right now.
    pub wanted: bool,
    /// The viewer asked to download it.
    pub asked: bool,
    /// Watched, or marked watched.
    pub watched: bool,
    /// File was removed after watching.
    pub deleted: bool,
    /// Playing in the mpv window.
    pub playing: bool,
    /// Last position, for resuming.
    pub position_secs: f64,
    /// Length, once the player has reported it.
    pub duration_secs: f64,
    /// Season number parsed from the file name.
    pub season: Option<u32>,
    /// Episode number parsed from the file name.
    pub episode: Option<u32>,
    /// Pieces on disk, as cells from 0 (none) to 255 (all); empty when unknown.
    #[serde(skip)]
    pub pieces: Vec<u8>,
    /// Number of pieces the file spans.
    pub piece_count: u32,
    /// Piece size in bytes.
    pub piece_len: u32,
    /// Where the player last read, as a fraction (0–1) of the file.
    pub read_head: Option<f32>,
    /// Local HTTP address of the video, for preview frames.
    pub stream_url: String,
    /// The episode's name, from TMDB.
    pub title: Option<String>,
    /// A frame from the episode, from TMDB.
    pub still_url: Option<String>,
    /// What happens in it, when known.
    pub overview: Option<String>,
    /// Its length in minutes, when known.
    pub runtime_mins: Option<u32>,
    /// When it aired: `2024-03-01`.
    pub aired: Option<String>,
    /// The day it comes out (see [`crate::calendar`]), when it isn't out yet.
    pub coming: Option<i64>,
}

/// How one show looks right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one download, each shown on its own"
)]
pub struct ShowView {
    /// Show id (info hash).
    pub id: String,
    /// The library title it belongs to; several downloads (one per season, say)
    /// can share one.
    pub title_id: Option<String>,
    /// Torrent name, as published.
    pub name: String,
    /// Where the torrent came from (magnet, URL or saved file).
    pub source: String,
    /// Clean title for display, from TMDB or parsed from the name.
    pub title: String,
    /// Release year, if known.
    pub year: Option<u16>,
    /// Resolution tag such as `1080p`.
    pub quality: Option<String>,
    /// More than one episode.
    pub is_series: bool,
    /// Plot summary from TMDB; empty without a key.
    pub overview: String,
    /// Poster image URL from TMDB.
    pub poster_url: Option<String>,
    /// Backdrop image URL from TMDB.
    pub backdrop_url: Option<String>,
    /// TMDB rating out of 10.
    pub rating: Option<f32>,
    /// When it was added (Unix seconds).
    pub added_at: u64,
    /// When it was last played (Unix seconds), 0 if never.
    pub last_watched_at: u64,
    /// The episode the Play button should start: the one playing, else the first unwatched.
    pub next_up: Option<usize>,
    /// Still being loaded or re-checked; episodes are not available yet.
    pub loading: bool,
    /// Download speed in MiB/s.
    pub down_mibps: f64,
    /// Upload speed in MiB/s.
    pub up_mibps: f64,
    /// Connected peers.
    pub peers: u32,
    /// Connected peers that have everything.
    pub seeders: u32,
    /// Peers being connected to.
    pub connecting: u32,
    /// Peers known from trackers, DHT and other peers.
    pub seen: u32,
    /// Swarm activity over the last few minutes, oldest first.
    #[serde(skip)]
    pub history: Vec<SwarmSample>,
    /// Torrent error, if any.
    pub error: Option<String>,
    /// While `loading`, how much of the files on disk has been checked, 0 to 1;
    /// `None` while the torrent itself is still being fetched.
    pub check_progress: Option<f32>,
    /// Why loading the torrent failed; `Command::RetryLoad` tries again.
    pub load_error: Option<String>,
    /// Episodes in watch order.
    pub episodes: Vec<EpisodeView>,
    /// This show's own download-ahead count, if it overrides Settings.
    pub lookahead: Option<usize>,
    /// The viewer paused it.
    pub paused: bool,
    /// Waiting for an earlier download to finish (see Settings' downloads at once).
    pub queued: bool,
    /// Bytes fetched and wanted of the episodes it is set to download.
    pub planned: (u64, u64),
}

/// The viewer's own title lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TitleList {
    /// To watch later.
    Watchlist,
    /// Loved.
    Favorites,
    /// Followed: shown in Upcoming, new episodes fetched as they air.
    Follow,
}

/// An episode of a followed series airing soon or lately, for Upcoming.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UpcomingView {
    /// Title id.
    pub title_id: String,
    /// The series' name.
    pub title: String,
    /// The series' poster.
    pub poster_url: Option<String>,
    /// Video key (`2:5`).
    pub key: String,
    /// `S02E05`.
    pub label: String,
    /// The episode's own name, when known.
    pub name: Option<String>,
    /// The day it airs (see [`crate::calendar`]).
    pub day: i64,
    /// `Today`, `Tomorrow`, `Fri 12 Dec`.
    pub when: String,
    /// The viewer's clock time it airs at (`9:00 PM`), when known.
    pub time: Option<String>,
    /// When it airs, seconds since 1970, when the exact time is known.
    pub airstamp: Option<i64>,
    /// Aired already.
    pub aired: bool,
    /// Downloaded, or on its way.
    pub have: bool,
    /// Watched.
    pub watched: bool,
}

/// One film or episode of a library title, for Home rows.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct VideoRef {
    /// Video key (`1:2`, `movie`, `f3`).
    pub key: String,
    /// `S01E02`, or empty for a film.
    pub label: String,
    /// Episode name, when known.
    pub name: Option<String>,
    /// Episode still, when known.
    pub still_url: Option<String>,
    /// Where playback stopped.
    pub position_secs: f64,
    /// Length, once known.
    pub duration_secs: f64,
    /// Resume this one (rather than start it).
    pub resume: bool,
}

/// A title in the library, for Home and the Library page.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the title's own independent flags"
)]
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TitleView {
    /// Title id.
    pub id: String,
    /// Film or series.
    pub kind: crate::library::TitleKind,
    /// Display name.
    pub name: String,
    /// Year.
    pub year: Option<u16>,
    /// Description.
    pub overview: String,
    /// Poster image.
    pub poster_url: Option<String>,
    /// Backdrop image.
    pub backdrop_url: Option<String>,
    /// When it was added.
    pub added_at: u64,
    /// When something in it was last played; 0 if never.
    pub last_watched_at: u64,
    /// Protected from cleanup.
    pub keep_downloaded: bool,
    /// Optional Unix timestamp (seconds) when offline protection expires.
    pub offline_until: Option<u64>,
    /// On the Watchlist.
    pub watchlist: bool,
    /// One of the Favorites.
    pub favorite: bool,
    /// Followed.
    pub follow: bool,
    /// Rating out of 10 in tenths.
    pub rating: Option<u8>,
    /// Its newest download, whose page plays from disk.
    pub download: Option<String>,
    /// How many downloads it has.
    pub downloads: usize,
    /// Bytes its downloads take on disk.
    pub bytes_on_disk: u64,
    /// What to resume or play next.
    pub up_next: Option<VideoRef>,
    /// Minutes left of what plays next (or of the first video), when known.
    pub minutes_left: Option<u32>,
    /// Videos watched, of `total`.
    pub watched: usize,
    /// Videos known.
    pub total: usize,
    /// Taken off Continue watching.
    pub hidden_from_continue: bool,
    /// Rated (or, unrated, a genre) for children: a Kids profile shows it.
    pub kids_ok: bool,
    /// Video keys the viewer's own folders have a file for.
    pub file_keys: Vec<String>,
    /// Made from the viewer's files and not clearly matched: Fix match.
    pub needs_match: bool,
    /// At least one file exists in the viewer's local folders.
    pub has_local_file: bool,
    /// At least one file is available from a connected media server or `WebDAV` share.
    pub has_server: bool,
    /// Anime: syncs to `AniList` / `MyAnimeList`.
    pub is_anime: bool,
    /// Genres, by the names in [`crate::genres`].
    pub genres: Vec<&'static str>,
    /// What the files here offer: `4K`, `HDR`, `Atmos`.
    pub quality: Vec<&'static str>,
}

/// A title whose torrents are being added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AddingView {
    /// Its id; none for a link the viewer added.
    pub title: Option<String>,
    /// Its name; the release's for a link the viewer added.
    pub name: String,
    /// Its poster, when known.
    pub poster_url: Option<String>,
    /// How many of its videos are in.
    pub ready: usize,
    /// How many were asked for.
    pub total: usize,
}

/// A folder of the viewer's own videos, for Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FolderView {
    /// Where it is.
    pub path: std::path::PathBuf,
    /// What it holds.
    pub kind: crate::local::FolderKind,
    /// Videos found in it.
    pub videos: usize,
    /// Titles they make.
    pub titles: usize,
    /// It could be read at the last scan.
    pub connected: bool,
}

/// Status of Trakt and Simkl tracker connections.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TrackersView {
    /// Whether Trakt is connected.
    pub trakt_connected: bool,
    /// Whether Simkl is connected.
    pub simkl_connected: bool,
    /// Pending Trakt `(user_code, verification_url)`.
    pub trakt_code: Option<(String, String)>,
    /// Pending Simkl `(user_code, verification_url)`.
    pub simkl_code: Option<(String, String)>,
    /// Calm status or error message.
    pub status: Option<String>,
    /// True while a tracker request is in flight.
    pub busy: bool,
}

/// A speech model in Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WhisperModelView {
    /// Which.
    pub model: crate::transcribe::WhisperModel,
    /// Its name.
    pub label: &'static str,
    /// Its download size in bytes.
    pub size: u64,
    /// On disk.
    pub downloaded: bool,
}

/// Subtitles from speech: the models and what is happening (`E5`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WhisperView {
    /// This build includes speech-to-text.
    pub available: bool,
    /// The models.
    pub models: Vec<WhisperModelView>,
    /// A model downloading, and how far (0..1).
    pub downloading: Option<(crate::transcribe::WhisperModel, f32)>,
    /// Subtitles are being made.
    pub busy: bool,
    /// Calm status or error message.
    pub status: Option<String>,
    /// A translation service is set up.
    pub translator_ready: bool,
    /// Its target language.
    pub translate_target: String,
    /// Bytes the models take, for the storage meter.
    pub models_bytes: u64,
}

/// `AniList` and `MyAnimeList` sign-in state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AnimeView {
    /// Signed in to `AniList`.
    pub anilist_connected: bool,
    /// Signed in to `MyAnimeList`.
    pub mal_connected: bool,
    /// `AniList` approval page while signing in.
    pub anilist_url: Option<String>,
    /// `MyAnimeList` approval page while signing in.
    pub mal_url: Option<String>,
    /// Calm status or error message.
    pub status: Option<String>,
    /// True while a sign-in request is in flight.
    pub busy: bool,
}

/// Status of a one-click Stremio account or add-ons import.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StremioImportView {
    /// True while fetching from Stremio.
    pub busy: bool,
    /// Summary of the last completed import.
    pub summary: Option<String>,
    /// Error from the last failed import.
    pub error: Option<String>,
}

/// A part of the [`Snapshot`] kept from one to the next while nothing in it
/// changes, so a large library or channel list is neither copied nor compared.
#[derive(Debug, Default)]
pub struct Shared<T>(std::sync::Arc<T>);

impl<T> Shared<T> {
    /// Whether both are the very same copy: a quick way to see that nothing
    /// changed since what was worked out from `other`.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        self.same(other) || *self.0 == *other.0
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self {
        Self(std::sync::Arc::new(value))
    }
}

/// `new`, or `old` when nothing changed.
fn kept<T: PartialEq>(old: &Shared<T>, new: T) -> Shared<T> {
    if **old == new {
        old.clone()
    } else {
        new.into()
    }
}

/// What the parts of a [`Snapshot`] that are slow to build were built from.
#[derive(Debug, Default)]
pub(super) struct Built {
    /// The library was saved, so `dirty` no longer says that it changed.
    pub(super) library_saved: bool,
    library_at: Option<Instant>,
    tv: Option<TvFrom>,
}

/// Everything [`TvView`] depends on besides the library.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct TvFrom {
    pub(super) fetched_at: u64,
    pub(super) channels: usize,
    pub(super) loading: bool,
    pub(super) probing: bool,
    pub(super) errors: usize,
    pub(super) offline: usize,
    pub(super) live: usize,
    /// Marks run out by themselves.
    pub(super) minute: u64,
}

/// How often the library's part is built again though nothing said it changed:
/// for places in videos, sizes on disk and the clock.
const LIBRARY_AGAIN: std::time::Duration = std::time::Duration::from_secs(4);
const LIBRARY_AGAIN_IDLE: std::time::Duration = std::time::Duration::from_secs(30);

/// Everything the window draws.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent snapshot status flags for the UI"
)]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// Titles in the library.
    pub titles: Shared<Vec<TitleView>>,
    /// Episodes of followed series airing soon or lately, by day.
    pub upcoming: Shared<Vec<UpcomingView>>,
    /// Shows in the library.
    pub shows: Vec<ShowView>,
    /// Links still being resolved into torrents, one entry for each title.
    pub adding: Vec<AddingView>,
    /// Current settings.
    pub settings: std::sync::Arc<Settings>,
    /// Whether the video player started; when false, `last_error` says why.
    pub player_ready: bool,
    /// The show id and file id playing now.
    pub now_playing: Option<(String, usize)>,
    /// Most recent problem to show the viewer.
    pub last_error: Option<String>,
    /// Set once startup has finished.
    pub ready: bool,
    /// TMDB rows for Discover.
    pub discover: std::sync::Arc<DiscoverView>,
    /// Sajilo's own Torznab API.
    pub server: ServerStatus,
    /// Installed Stremio add-ons.
    pub addons: std::sync::Arc<AddonsView>,
    /// The stream picker.
    pub streams: StreamsView,
    /// Title search.
    pub title_search: TitleSearchView,
    /// The open title page.
    pub detail: DetailView,
    /// Rows from add-on catalogs, for Discover.
    pub addon_shelves: Vec<(String, Vec<crate::discovery::TitleCard>)>,
    /// Those rows are being fetched.
    pub addon_shelves_loading: bool,
    /// Title id and video key of a direct (HTTP) stream playing now.
    pub now_playing_direct: Option<(String, String)>,
    /// Prefetch experiment results.
    pub lab: LabView,
    /// Subtitle search results.
    pub subtitle_search: SubtitleSearchView,
    /// Live TV catalog and liveness state.
    pub tv: Shared<TvView>,
    /// The year in review last asked for.
    pub review: Shared<crate::review::Review>,
    /// What is on the Live TV channels.
    pub guide: Shared<crate::iptv::epg::Guide>,
    /// Currently playing Live TV channel, if any.
    pub now_playing_live: Option<TvChannelView>,
    /// LAN casting state (DLNA devices, active TV remote, and web player URL).
    pub cast: CastView,
    /// Home sharing: addresses, the code, and signed-in devices.
    pub home: HomeView,
    /// Torrents waiting for the viewer to choose which videos to add.
    pub choosing: Vec<FileChoice>,
    /// Free bytes on the download drive, when known.
    pub free_space: Option<u64>,
    /// Total bytes freed by automatic cleanup and watched-episode deletion.
    pub bytes_freed: u64,
    /// The genre page.
    pub genre: GenreView,
    /// The opening and end credits of what is playing, from its chapters.
    pub marks: crate::player::Marks,
    /// Something done for the viewer that they may want to undo.
    pub notice: Option<Notice>,
    /// Releases blocked for titles.
    pub blocklist: Vec<crate::library::Blocked>,
    /// How what is playing looks and sounds.
    pub look: crate::library::look::Look,
    /// What is playing has a look of its own.
    pub look_own: bool,
    /// How subtitles look for what is playing.
    pub subtitle_style: crate::player::SubtitleStyle,
    /// What is playing has a subtitle style of its own.
    pub subtitle_style_own: bool,
    /// True when recent network requests failed (automatic offline detection).
    pub auto_offline: bool,
    /// All local household profiles.
    pub household_profiles: Vec<ProfileView>,
    /// Currently active household profile.
    pub active_profile: ProfileView,
    /// Startup race progress for the in-player loading overlay.
    pub loading_state: Option<LoadingSnapshot>,
    /// A private session is on: watch history isn't kept.
    pub private_session: bool,
    /// The viewer's own intro marker for the title playing.
    pub intro_marker: Option<(f64, f64)>,
    /// Where the opening in `marks` came from.
    pub intro_source: Option<crate::player::IntroSource>,
    /// The title whose episodes play in random order, if any.
    pub shuffling: Option<String>,
    /// The debrid account as checked: "Signed in as …", or what went wrong.
    pub debrid_status: Option<String>,
    /// Folders of the viewer's own videos.
    pub folders: Vec<FolderView>,
    /// The folders are being looked through.
    pub scanning: bool,
    /// One-click Stremio migration status.
    pub stremio_import: StremioImportView,
    /// True while connecting or syncing a media server.
    pub servers_busy: bool,
    /// Status message from the last media server connect/sync.
    pub servers_message: Option<String>,
    /// Pending Plex.tv PIN `(code, auth_url)`.
    pub plex_pin: Option<(String, String)>,
    /// Trakt & Simkl tracker sync status.
    pub trackers: TrackersView,
    /// `AniList` & `MyAnimeList` sign-in status.
    pub anime: AnimeView,
    /// Speech-to-text models and progress (`E5`).
    pub whisper: WhisperView,
    /// The word looked up in the subtitles.
    pub lookup: Option<crate::words::Lookup>,
    /// Words kept, oldest first.
    pub words: Shared<Vec<crate::words::SavedWord>>,
    /// Status message from the last backup / cloud sync / LAN sync operation.
    pub sync_status: Option<String>,
    /// Goes up when settings change other than on the Settings page, whose
    /// copy is stale then.
    pub settings_rev: u32,
    /// Active LAN Wi-Fi sync `(pin, port)` while sharing.
    pub lan_sync: Option<(String, u16)>,
    /// True when the VPN Guard paused torrent downloads because the chosen interface is down.
    pub vpn_paused: bool,
    /// Local network interfaces discovered for the VPN Guard dropdown.
    pub vpn_interfaces: Vec<crate::vpn::VpnInterface>,
    /// Status of the opt-in IP leak check.
    pub ip_check: crate::vpn::IpCheckStatus,
    /// True while speech-to-subtitle alignment is running.
    pub subsync_busy: bool,
    /// Calm status from the last speech-to-subtitle alignment.
    pub subsync_status: Option<String>,
    /// Where the sound goes, once the system said.
    pub sound_output: Option<super::SoundOutput>,
    /// The download can't keep up with the video on screen.
    pub pace: Option<PaceView>,
    /// The viewer's other devices.
    pub linked: super::LinkedView,
}

/// What to do about a download slower than its video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum PaceChoice {
    /// Hold playback until the rest comes in in time.
    Wait,
    /// Play on (or end the wait), stops and all.
    PlayNow,
}

/// The offer the player makes while a download can't keep up.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PaceView {
    /// Playback is being held.
    pub waiting: bool,
    /// Seconds until it plays without stops, when that can be told.
    pub wait_secs: Option<u32>,
    /// A smaller version of the same video, to play instead.
    pub lighter: Option<Box<(StreamRequest, crate::streams::Candidate)>>,
}

/// High-level phase of the parallel stream startup race.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum LoadingPhase {
    /// Discovering peers and fetching metadata across top ranked candidates.
    RacingSources,
    /// Priming container headers and buffering playable data.
    Buffering,
    /// Silently promoting a fallback candidate after a stall.
    SwitchingSource,
    /// Handing the stream off to `libmpv` until frame 1 renders.
    StartingDecoder,
    /// Frame 1 rendered.
    Ready,
    /// Startup failed with a human-readable message.
    Failed(String),
}

/// Decoupled startup progress published on [`Snapshot`] for the video loading overlay.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoadingSnapshot {
    /// Title being started.
    pub title_id: String,
    /// Episode key (`"1:2"`) or movie key.
    pub video_key: String,
    /// The title's logo, when known.
    pub logo_url: Option<String>,
    /// Current loading phase.
    pub phase: LoadingPhase,
    /// Seconds elapsed since Play was clicked.
    pub elapsed_secs: f32,
    /// Strictly monotonic progress in `0.0..=1.0`, capped at `0.96` until frame 1.
    pub progress: f32,
    /// True when stalled `>= 12s` or failed.
    pub show_switch_button: bool,
    /// Debug-only: active source name (for Stats for Nerds).
    pub source_name: String,
    /// Peers connected right now.
    pub peers: usize,
    /// Current download speed, in MiB a second.
    pub speed_mibps: f64,
    /// Debug-only: startup buffer percentage `0.0..=100.0` (for Stats for Nerds).
    pub buffer_pct: f32,
    /// About how many seconds until it can play, once the speed is known.
    pub wait_secs: Option<u32>,
}

/// Summary of one local household profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProfileView {
    /// Profile identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Whether Kids/NSFW filtering is enabled.
    pub kids_safe: bool,
    /// Which avatar colour it shows.
    pub avatar: u8,
    /// Hash of its PIN, if it has one: see `library::profiles::pin_hash`.
    pub pin: Option<String>,
    /// Whether it's offered on phones, and what it may see there.
    pub sharing: crate::home::ProfileSharing,
}

/// A Live TV channel shown on the TV screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TvChannelView {
    /// Channel identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// ISO country code.
    pub country_code: String,
    /// Country name.
    pub country_name: String,
    /// Categories / groups.
    pub categories: Vec<String>,
    /// Optional logo URL.
    pub logo: Option<String>,
    /// Optional quality label.
    pub quality: Option<String>,
    /// Source label.
    pub source: String,
    /// Whether the user favorited this channel.
    pub favorite: bool,
    /// True when every stream URL for this channel is marked offline.
    pub offline: bool,
    /// True when at least one stream URL has been verified live recently.
    pub live_verified: bool,
    /// Number of stream URLs available for fallback.
    pub stream_count: usize,
}

/// Snapshot of the Live TV catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TvView {
    /// Whether a catalog refresh is in flight.
    pub loading: bool,
    /// Whether a lazy liveness probe batch is in flight.
    pub probing: bool,
    /// All channels in the catalog.
    pub channels: Vec<TvChannelView>,
    /// Recently watched channel IDs (most recent first).
    pub recent: Vec<String>,
    /// Source fetch errors as `(source_label, message)`.
    pub errors: Vec<(String, String)>,
    /// Unix timestamp of the loaded catalog, if any.
    pub last_updated: Option<u64>,
}

/// Something done for the viewer, such as failing over from a stalled stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Notice {
    /// Tells the window a new notice from an old one.
    pub id: u64,
    /// What happened.
    pub text: String,
    /// What its Undo button takes back.
    pub undo: Option<Undo>,
}

/// What a notice's Undo button takes back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Undo {
    /// The block of a release: title id and release key.
    Block(String, String),
    /// The last removal of a title, or marking all of it watched.
    Last,
}

struct LargeParts {
    titles: Shared<Vec<TitleView>>,
    upcoming: Shared<Vec<UpcomingView>>,
    tv: Shared<TvView>,
    words: Shared<Vec<crate::words::SavedWord>>,
}

impl Snapshot {
    /// The viewer said they aren't interested in `card`.
    #[must_use]
    pub fn not_interested(&self, card: &crate::discovery::TitleCard) -> bool {
        self.settings
            .not_interested
            .iter()
            .any(|n| n.profile == self.active_profile.id && n.is(card))
    }

    /// Nothing plays, here or on another device, and nothing is starting to.
    #[must_use]
    pub const fn quiet(&self) -> bool {
        self.now_playing.is_none()
            && self.now_playing_direct.is_none()
            && self.now_playing_live.is_none()
            && self.loading_state.is_none()
            && self.cast.active_device.is_none()
            && self.cast.phone_playing_at.is_none()
    }
}

impl Controller {
    /// The viewer's folders with what was found in each.
    fn folder_views(&self) -> Vec<FolderView> {
        self.library
            .settings
            .folders
            .iter()
            .map(|folder| {
                let files: Vec<_> = self
                    .library
                    .files
                    .iter()
                    .filter(|f| f.root == folder.path)
                    .collect();
                let mut titles: Vec<&str> = files.iter().map(|f| f.title_id.as_str()).collect();
                titles.sort_unstable();
                titles.dedup();
                FolderView {
                    path: folder.path.clone(),
                    kind: folder.kind,
                    videos: files.len(),
                    titles: titles.len(),
                    connected: !self.offline_roots.contains(&folder.path),
                }
            })
            .collect()
    }

    /// Library titles for Home and the Library page.
    pub(super) fn title_views(&self) -> Vec<TitleView> {
        let mut views = library_title_views(&self.library, |id| self.bytes_on_disk(id));
        views.retain(|t| !self.undoing.removes(&t.id));
        views
    }

    /// The active household profile and all of them, as the UI shows them.
    fn profile_views(&self) -> (ProfileView, Vec<ProfileView>) {
        let view = |p: crate::library::profiles::HouseholdProfile| ProfileView {
            id: p.id,
            name: p.name,
            kids_safe: p.kids_safe,
            avatar: p.avatar,
            pin: p.pin,
            sharing: p.sharing,
        };
        let active = view(self.library.active_profile_entry());
        let all = if self.library.profiles.is_empty() {
            vec![active.clone()]
        } else {
            self.library.profiles.iter().cloned().map(view).collect()
        };
        (active, all)
    }

    /// What to skip in the video playing, where its opening came from, and the
    /// viewer's own intro marker for its title.
    fn playing_marks(
        &self,
        title: Option<&str>,
    ) -> (
        crate::player::Marks,
        Option<crate::player::IntroSource>,
        Option<(f64, f64)>,
    ) {
        let intro_marker = title
            .and_then(|id| self.library.title(id))
            .and_then(|t| t.intro_marker);
        let (marks, source) = crate::skipdb::combine(
            crate::player::marks(&self.file.chapters, self.file.duration),
            self.playing_segments().as_ref(),
            intro_marker,
            self.file.duration,
        );
        (marks, source, intro_marker)
    }

    fn shared_snapshot_arcs(
        &self,
    ) -> (
        std::sync::Arc<Settings>,
        std::sync::Arc<DiscoverView>,
        std::sync::Arc<AddonsView>,
    ) {
        let addons = self.addons_view();
        let prev = self.snapshot.borrow();
        let settings_arc = if *prev.settings == self.library.settings {
            std::sync::Arc::clone(&prev.settings)
        } else {
            std::sync::Arc::new(self.library.settings.clone())
        };
        let discover_arc = if *prev.discover == self.discover {
            std::sync::Arc::clone(&prev.discover)
        } else {
            std::sync::Arc::new(self.discover.clone())
        };
        let addons_arc = if *prev.addons == addons {
            std::sync::Arc::clone(&prev.addons)
        } else {
            std::sync::Arc::new(addons)
        };
        (settings_arc, discover_arc, addons_arc)
    }

    /// The parts that grow with the library and the channel list, built again
    /// only when something they show may have changed.
    fn large_parts(&mut self) -> LargeParts {
        let (titles, upcoming, tv, words) = {
            let prev = self.snapshot.borrow();
            (
                prev.titles.clone(),
                prev.upcoming.clone(),
                prev.tv.clone(),
                prev.words.clone(),
            )
        };
        let again = if self.busy() {
            LIBRARY_AGAIN
        } else {
            LIBRARY_AGAIN_IDLE
        };
        let changed = self.dirty || std::mem::take(&mut self.built.library_saved);
        let (titles, upcoming) =
            if changed || self.built.library_at.is_none_or(|at| at.elapsed() >= again) {
                self.built.library_at = Some(Instant::now());
                (
                    kept(
                        &titles,
                        visible_titles(self.title_views(), self.library.is_kids_profile()),
                    ),
                    kept(&upcoming, self.upcoming()),
                )
            } else {
                (titles, upcoming)
            };
        let from = Some(self.tv_from());
        let tv = if changed || self.built.tv != from {
            self.built.tv = from;
            kept(&tv, self.tv_view())
        } else {
            tv
        };
        let words = if *words == self.library.words {
            words
        } else {
            self.library.words.clone().into()
        };
        LargeParts {
            titles,
            upcoming,
            tv,
            words,
        }
    }

    /// Something plays or downloads, so numbers move by themselves.
    pub(super) fn busy(&self) -> bool {
        self.playing.is_some()
            || self.playing_direct.is_some()
            || self.cast_active.is_some()
            || !self.loading.is_empty()
            || self.loaded.values().any(|l| !Engine::finished(&l.handle))
    }

    fn lab_view(&self) -> LabView {
        LabView {
            summary: lab::summarize(&self.lab_records),
            recent: self.lab_records.iter().rev().take(50).cloned().collect(),
            current_strategy: self.strategy(),
            log_path: self.lab_path.display().to_string(),
        }
    }

    /// Hands the window `next`, unless nothing changed: then there is nothing
    /// to redraw.
    fn show_snapshot(&self, next: Snapshot) {
        self.snapshot.send_if_modified(|shown| {
            let changed = **shown != next;
            if changed {
                *shown = std::sync::Arc::new(next);
            }
            changed
        });
    }

    /// Every download, but those of a title on its way out.
    fn show_views(&self) -> Vec<ShowView> {
        self.library
            .downloads
            .iter()
            .filter(|d| !self.undoing.removes(&d.title_id))
            .map(|show| self.show_view(show))
            .collect()
    }

    /// What is being added, by title: a season is one entry, not a row for each
    /// of its files.
    pub(super) fn adding_views(&self) -> Vec<AddingView> {
        let mut views: Vec<AddingView> = Vec::new();
        for source in &self.adding {
            let title = self.stream_targets.get(source).map(|t| &t.title);
            if title.is_some_and(|t| self.undoing.removes(&t.id)) {
                continue;
            }
            let id = title.map(|t| t.id.as_str());
            if id.is_some() && views.iter().any(|v| v.title.as_deref() == id) {
                continue;
            }
            let left = self
                .adding
                .iter()
                .filter(|s| id.is_some() && self.adds_for(s) == id)
                .count()
                .max(1);
            let total = id
                .and_then(|id| self.add_totals.get(id))
                .copied()
                .unwrap_or(left)
                .max(left);
            views.push(AddingView {
                title: title.map(|t| t.id.clone()),
                name: title.map_or_else(
                    || crate::webseed::percent_decode(&shorten(source)),
                    |t| t.name.clone(),
                ),
                poster_url: title
                    .and_then(|t| t.metadata.as_ref())
                    .and_then(|m| m.poster_url.clone()),
                ready: total - left,
                total,
            });
        }
        views
    }

    /// The title a torrent being added is for.
    fn adds_for(&self, source: &str) -> Option<&str> {
        self.stream_targets.get(source).map(|t| t.title.id.as_str())
    }

    /// Forgets how many were added of the titles that are done.
    fn settle_adds(&mut self) {
        if self.add_totals.is_empty() {
            return;
        }
        let going: std::collections::HashSet<String> = self
            .adding
            .iter()
            .filter_map(|s| self.adds_for(s).map(str::to_owned))
            .collect();
        self.add_totals.retain(|id, _| going.contains(id));
    }

    pub(super) fn publish(&mut self) {
        self.last_publish = Instant::now();
        self.settle_adds();
        self.settle_start();
        let shows = self.show_views();
        let adding = self.adding_views();
        let large = self.large_parts();
        let playing_title = self.playing_title_id();
        let (marks, intro_source, intro_marker) = self.playing_marks(playing_title.as_deref());
        let (settings_arc, discover_arc, addons_arc) = self.shared_snapshot_arcs();
        let (active_profile, household_profiles) = self.profile_views();
        let next = Snapshot {
            titles: large.titles,
            upcoming: large.upcoming,
            shows,
            adding,
            settings: settings_arc,
            player_ready: self.player.is_some(),
            now_playing: self.playing.clone(),
            last_error: self.last_error.clone(),
            ready: true,
            discover: discover_arc,
            server: self.server_status.clone(),
            addons: addons_arc,
            streams: self.streams.clone(),
            title_search: self.title_search.clone(),
            detail: self.detail_view(),
            // Add-on catalogs carry no age ratings: a Kids profile skips them.
            addon_shelves_loading: self.addon_shelves_loading,
            addon_shelves: if self.library.is_kids_profile() {
                Vec::new()
            } else {
                self.addon_shelves.clone()
            },
            now_playing_direct: self.playing_direct.clone(),
            marks,
            intro_source,
            intro_marker,
            private_session: self.private.is_some(),
            shuffling: self.shuffling.clone(),
            debrid_status: self.debrid_status.clone(),
            folders: self.folder_views(),
            scanning: self.scanning,
            lab: self.lab_view(),
            review: self.review.clone(),
            subtitle_search: self.subtitle_search.clone(),
            tv: large.tv,
            guide: self.iptv_guide.clone(),
            now_playing_live: self.now_playing_live_view(),
            cast: CastView {
                covers_player: self.cast_covers_player(),
                phone_here: self.phone_here(),
                ..self.cast.clone()
            },
            home: self.home.clone(),
            choosing: self.choosing.iter().map(|(c, _)| c.clone()).collect(),
            free_space: self.free_space,
            bytes_freed: self.library.bytes_freed,
            genre: self.genre.clone(),
            notice: self.notice.clone(),
            blocklist: self.library.blocklist.clone(),
            look: self.library.look_for(playing_title.as_deref()),
            look_own: playing_title
                .as_deref()
                .and_then(|id| self.library.title(id))
                .is_some_and(|t| t.look.is_some()),
            subtitle_style: self.library.subtitle_style_for(playing_title.as_deref()),
            subtitle_style_own: playing_title
                .as_deref()
                .and_then(|id| self.library.title(id))
                .is_some_and(|t| t.subtitle_style.is_some()),
            auto_offline: self.auto_offline,
            household_profiles,
            active_profile,
            loading_state: self.loading_snapshot(),
            stremio_import: self.stremio_import.clone(),
            servers_busy: self.servers_busy,
            servers_message: self.servers_message.clone(),
            plex_pin: self
                .plex_pending
                .as_ref()
                .map(|p| (p.code.clone(), p.auth_url.clone())),
            trackers: self.trackers_view(),
            anime: self.anime_view(),
            whisper: self.whisper_view(),
            lookup: self.lookup.clone(),
            words: large.words,
            sync_status: self.sync_status.clone(),
            settings_rev: self.settings_rev,
            lan_sync: self.lan_sync.clone(),
            vpn_paused: self.vpn_state == crate::planner::VpnState::PausedByVpn,
            vpn_interfaces: self.vpn_interfaces.clone(),
            ip_check: self.ip_check.clone(),
            subsync_busy: self.subsync_busy,
            subsync_status: self.subsync_status.clone(),
            sound_output: self.sound_output(),
            pace: self.pace_view(),
            linked: self.linked_view(),
        };
        self.show_snapshot(next);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "builds one view struct field by field"
    )]
    pub(super) fn show_view(&self, show: &Download) -> ShowView {
        let info = parse_release_name(&show.name);
        let title = self.library.title(&show.title_id);
        let meta = title.and_then(|t| t.metadata.clone()).unwrap_or_default();
        let mut view = ShowView {
            lookahead: title.and_then(|t| t.lookahead),
            title_id: title.map(|t| t.id.clone()),
            id: show.id.clone(),
            name: show.name.clone(),
            source: show.source.clone(),
            title: if meta.title.is_empty() {
                info.title
            } else {
                meta.title
            },
            year: meta.year.or(info.year),
            quality: info.quality,
            is_series: false,
            overview: meta.overview,
            poster_url: meta.poster_url,
            backdrop_url: meta.backdrop_url,
            rating: meta.rating,
            added_at: show.added_at,
            last_watched_at: title.map_or(show.last_used_at, |t| t.last_watched_at),
            next_up: None,
            loading: true,
            down_mibps: 0.0,
            up_mibps: 0.0,
            peers: 0,
            seeders: 0,
            connecting: 0,
            seen: 0,
            history: Vec::new(),
            error: None,
            check_progress: if self.loading.contains(&show.id) {
                self.engine.check_progress(&show.id)
            } else {
                None
            },
            load_error: self.load_errors.get(&show.id).cloned(),
            episodes: Vec::new(),
            paused: show.paused,
            queued: false,
            planned: self.planned.get(&show.id).copied().unwrap_or_default(),
        };
        view.queued = !show.paused && view.planned.0 < view.planned.1 && !self.queue_runs(&show.id);
        let Some(loaded) = self.loaded.get(&show.id) else {
            return view;
        };
        let stats = Engine::stats(&loaded.handle);
        let wanted: HashSet<usize> = loaded
            .handle
            .only_files()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let playing = self
            .playing
            .as_ref()
            .filter(|(s, _)| s == &show.id)
            .map(|(_, f)| *f);
        let maps = self.piece_cache.get(&show.id);
        let torrent_id = loaded.handle.id();
        let mut episodes = loaded
            .videos
            .iter()
            .map(|v| {
                let p = self
                    .library
                    .progress(&show.id, v.file_id)
                    .cloned()
                    .unwrap_or_default();
                let deleted = show.deleted.contains(&v.file_id);
                let map = maps
                    .and_then(|m| m.get(&v.file_id))
                    .cloned()
                    .unwrap_or_default();
                let episode_meta = v
                    .number
                    .and_then(|n| title?.metadata.as_ref()?.episode(n.season, n.episode));
                let read_head = self
                    .engine
                    .read_head(torrent_id, v.file_id)
                    .map(|offset| ratio(offset, v.len));
                EpisodeView {
                    file_id: v.file_id,
                    label: v.label(),
                    file_name: v.file_name().to_owned(),
                    size: v.len,
                    downloaded: if deleted {
                        0
                    } else {
                        stats.file_progress.get(v.file_id).copied().unwrap_or(0)
                    },
                    wanted: wanted.contains(&v.file_id) && !loaded.handle.is_paused(),
                    asked: show.asked.contains(&v.file_id),
                    watched: p.watched,
                    deleted,
                    playing: playing == Some(v.file_id),
                    position_secs: p.position_secs,
                    duration_secs: p.duration_secs,
                    season: v.number.map(|n| n.season),
                    episode: v.number.map(|n| n.episode),
                    pieces: if deleted { Vec::new() } else { map.cells },
                    piece_count: map.pieces,
                    piece_len: map.piece_len,
                    read_head,
                    stream_url: stream_server::url(
                        self.stream_addr,
                        torrent_id,
                        v.file_id,
                        &v.path,
                    ),
                    title: episode_meta
                        .map(|e| e.name.clone())
                        .filter(|n| !n.is_empty() && !is_placeholder_name(n)),
                    still_url: episode_meta.and_then(|e| e.still_url.clone()),
                    overview: episode_meta
                        .map(|e| e.overview.clone())
                        .filter(|o| !o.is_empty()),
                    runtime_mins: episode_meta.and_then(|e| e.runtime),
                    aired: episode_meta.and_then(|e| e.aired.clone()),
                    coming: episode_meta.and_then(crate::metadata::EpisodeMeta::coming),
                }
            })
            .collect::<Vec<EpisodeView>>();
        // The title says what it is: a film beside its extras stays a film, and a
        // series of one unnumbered file a series.
        view.is_series = title.map_or_else(|| crate::library::kind_of(&loaded.videos), |t| t.kind)
            == crate::library::TitleKind::Series;
        if !view.is_series {
            let film = crate::library::film_file(&loaded.videos);
            episodes.sort_by_key(|e| Some(e.file_id) != film);
            // An extra is never "up next".
            for extra in &mut episodes {
                extra.season = None;
                extra.episode = None;
            }
        }
        let up_next = if view.is_series { episodes.len() } else { 1 };
        view.next_up = episodes
            .iter()
            .find(|e| e.playing)
            .or_else(|| episodes.iter().take(up_next).find(|e| !e.watched))
            .map(|e| e.file_id);
        view.loading = self.loading.contains(&show.id);
        view.down_mibps = stats.down_mibps;
        view.up_mibps = stats.up_mibps;
        view.peers = stats.peers;
        view.seeders = stats.seeders;
        view.connecting = stats.connecting;
        view.seen = stats.seen;
        view.history = self
            .history
            .get(&show.id)
            .map(|h| h.iter().copied().collect())
            .unwrap_or_default();
        view.error = stats.error;
        view.episodes = episodes;
        view
    }
}

/// The titles a profile may see: a Kids profile keeps only those rated (or,
/// unrated, of a genre) for children. Runs once per publish, not every frame.
pub fn visible_titles(mut titles: Vec<TitleView>, kids_profile: bool) -> Vec<TitleView> {
    if kids_profile {
        titles.retain(|t| t.kids_ok);
    }
    titles
}

/// The video a title picks up at. With spoilers hidden, an episode not begun
/// keeps its picture to itself, and its name when names are hidden too.
fn next_view(
    title: &crate::library::Title,
    meta: &crate::metadata::Metadata,
    next: &titles::UpNext,
    settings: &crate::library::Settings,
) -> VideoRef {
    let key = next.key().to_owned();
    let progress = title.progress.get(&key).cloned().unwrap_or_default();
    let episode = crate::library::parse_episode_key(&key).and_then(|(s, e)| meta.episode(s, e));
    let resume = matches!(next, titles::UpNext::Resume(_));
    let hide = settings.spoiler_shield && !resume;
    VideoRef {
        label: if title.kind == crate::library::TitleKind::Movie {
            String::new()
        } else {
            episode_label(&key)
        },
        name: episode
            .map(|e| e.name.clone())
            .filter(|n| !n.is_empty() && !is_placeholder_name(n))
            .filter(|_| !(hide && settings.spoiler_hide_titles)),
        still_url: episode.and_then(|e| e.still_url.clone()).filter(|_| !hide),
        position_secs: progress.position_secs,
        duration_secs: progress.duration_secs,
        resume,
        key,
    }
}

/// Minutes left of what `title` plays next, else of its `first` video.
fn minutes_left(
    title: &crate::library::Title,
    meta: &crate::metadata::Metadata,
    next: Option<&VideoRef>,
    first: Option<&String>,
) -> Option<u32> {
    if let Some(next) = next.filter(|n| n.duration_secs > 0.0) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "minutes of a video, not negative"
        )]
        let left = ((next.duration_secs - next.position_secs).max(0.0) / 60.0).ceil() as u32;
        return Some(left);
    }
    if title.kind == crate::library::TitleKind::Movie {
        return meta.runtime;
    }
    let key = next.map(|n| &n.key).or(first)?;
    let (season, episode) = crate::library::parse_episode_key(key)?;
    meta.episode(season, episode)?.runtime
}

/// Library titles for Home and the Library page, from the saved library
/// alone; `bytes_on_disk` adds what the engine has downloaded so far.
pub fn library_title_views(
    library: &crate::library::Library,
    bytes_on_disk: impl Fn(&str) -> u64,
) -> Vec<TitleView> {
    // By title once, not a search through all of them for each title.
    let mut downloads_of: HashMap<&str, Vec<&Download>> = HashMap::new();
    for download in &library.downloads {
        downloads_of
            .entry(&download.title_id)
            .or_default()
            .push(download);
    }
    let mut files_of: HashMap<&str, Vec<&crate::library::LocalFile>> = HashMap::new();
    for file in &library.files {
        files_of.entry(&file.title_id).or_default().push(file);
    }
    library
        .titles
        .iter()
        .map(|title| {
            let downloads = downloads_of.remove(title.id.as_str()).unwrap_or_default();
            let files = files_of.remove(title.id.as_str()).unwrap_or_default();
            let order = titles::watch_order(title, downloads.iter().copied());
            let meta = title.metadata.clone().unwrap_or_default();
            let up_next = titles::up_next(title, &order)
                .map(|next| next_view(title, &meta, &next, &library.settings));
            TitleView {
                id: title.id.clone(),
                minutes_left: minutes_left(title, &meta, up_next.as_ref(), order.first()),
                kind: title.kind,
                name: if meta.title.is_empty() {
                    title.name.clone()
                } else {
                    meta.title.clone()
                },
                year: meta.year,
                overview: meta.overview.clone(),
                poster_url: meta.poster_url.clone(),
                backdrop_url: meta.backdrop_url,
                added_at: title.added_at,
                last_watched_at: title.last_watched_at,
                keep_downloaded: title.keep_downloaded,
                offline_until: title.offline_until,
                watchlist: title.watchlist,
                favorite: title.favorite,
                follow: title.follow,
                rating: meta
                    .rating
                    .and_then(|r| crate::addon::rating_tenths(&r.to_string())),
                download: downloads
                    .iter()
                    .max_by_key(|d| d.added_at)
                    .map(|d| d.id.clone()),
                downloads: downloads.len(),
                bytes_on_disk: downloads.iter().map(|d| bytes_on_disk(&d.id)).sum::<u64>()
                    + files.iter().map(|f| f.size).sum::<u64>(),
                up_next,
                watched: titles::watched_count(title, &order),
                total: order.len(),
                hidden_from_continue: title.hidden_from_continue(),
                kids_ok: crate::metadata::kids_allowed(meta.certification.as_deref(), &meta.genres),
                genres: crate::genres::from_names(&meta.genres),
                quality: crate::streams::quality_badges(
                    downloads
                        .iter()
                        .map(|d| std::borrow::Cow::from(d.name.as_str()))
                        .chain(files.iter().map(|f| f.path.to_string_lossy())),
                ),
                file_keys: files.iter().map(|f| f.key.clone()).collect(),
                needs_match: title.needs_match,
                has_local_file: files
                    .iter()
                    .any(|f| matches!(f.location(), crate::library::Location::Path(_))),
                has_server: files
                    .iter()
                    .any(|f| matches!(f.location(), crate::library::Location::Url(_))),
                is_anime: crate::anime::is_anime(
                    &title.id,
                    meta.original_language.as_deref(),
                    &meta.genres,
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod visible_titles_tests {
    use super::{TitleView, visible_titles};

    fn title(id: &str, kids_ok: bool) -> TitleView {
        TitleView {
            id: id.to_owned(),
            kids_ok,
            ..TitleView::default()
        }
    }

    #[test]
    fn a_kids_profile_sees_only_titles_for_children() {
        let all = vec![title("a", true), title("b", false), title("c", true)];
        let ids = |v: Vec<TitleView>| v.into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(visible_titles(all.clone(), true)), ["a", "c"]);
        assert_eq!(ids(visible_titles(all, false)), ["a", "b", "c"]);
    }

    #[test]
    fn the_saved_library_lists_its_titles_before_the_engine_starts() {
        let mut library = crate::library::Library::default();
        library.add_title(crate::library::Title {
            id: "tt0903747".to_owned(),
            ..crate::library::Title::default()
        });
        let views = super::library_title_views(&library, |_| 0);
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].id, "tt0903747");
        assert_eq!(views[0].bytes_on_disk, 0);
    }

    #[test]
    fn an_episode_not_begun_keeps_its_picture_and_name_to_itself() {
        use crate::library::{Progress, Title, TitleKind};
        use crate::metadata::{EpisodeMeta, Metadata};
        let episode = |number| EpisodeMeta {
            season: 1,
            episode: number,
            name: "The Pager".to_owned(),
            still_url: Some("https://example.com/still.jpg".to_owned()),
            ..EpisodeMeta::default()
        };
        let mut library = crate::library::Library::default();
        let place = |watched, position_secs| Progress {
            watched,
            position_secs,
            duration_secs: 3000.0,
            last_watched_at: 5,
            ..Progress::default()
        };
        library.add_title(Title {
            id: "tt0306414".to_owned(),
            kind: TitleKind::Series,
            metadata: Some(Metadata {
                episodes: vec![episode(1), episode(2)],
                ..Metadata::default()
            }),
            progress: [("1:1".to_owned(), place(true, 0.0))].into(),
            ..Title::default()
        });
        library.settings.spoiler_hide_titles = true;
        let next = |library: &crate::library::Library| {
            super::library_title_views(library, |_| 0)
                .remove(0)
                .up_next
                .unwrap_or_default()
        };
        assert_eq!(next(&library).key, "1:2");
        assert_eq!(
            (next(&library).still_url, next(&library).name),
            (None, None)
        );
        library.titles[0]
            .progress
            .insert("1:1".to_owned(), place(false, 900.0));
        assert!(next(&library).still_url.is_some(), "it was begun");
        library.titles[0]
            .progress
            .insert("1:1".to_owned(), place(true, 0.0));
        library.settings.spoiler_shield = false;
        assert!(next(&library).still_url.is_some());
    }
}

#[cfg(test)]
mod remote_playing_tests {
    use std::time::{Duration, Instant};

    use super::{CastDeviceView, CastView};

    #[test]
    fn tv_counts_while_it_plays() {
        let now = Instant::now();
        let mut cast = CastView {
            active_device: Some(CastDeviceView {
                udn: "tv".to_owned(),
                friendly_name: "Living room".to_owned(),
                chromecast: true,
            }),
            ..CastView::default()
        };
        assert!(cast.remote_playing(now));
        cast.paused = true;
        assert!(!cast.remote_playing(now));
    }

    #[test]
    fn phone_counts_until_its_reports_stop() {
        let start = Instant::now();
        let cast = CastView {
            phone_playing_at: Some(start),
            ..CastView::default()
        };
        assert!(cast.remote_playing(start + Duration::from_secs(10)));
        assert!(!cast.remote_playing(start + Duration::from_secs(20)));
        assert!(!CastView::default().remote_playing(start));
    }
}
