//! The app's brain: one async loop that owns the torrents, the player and the library.
//!
//! The window sends [`Command`]s and reads the latest [`Snapshot`]. After every
//! command, player event and once a second, the controller re-runs the
//! [`planner`](crate::planner) for each show, so the download window follows what is
//! being watched and finished episodes are cleaned up.

mod addons;
mod anime;
mod audio;
mod auto_subtitles;
mod backup;
mod browse;
mod cast;
mod catalog;
mod debrid;
mod direct_watch;
mod downloads;
mod failover;
mod follow;
mod home;
mod iptv;
mod leave;
mod library;
mod local;
mod pace;
mod picks;
mod play_log;
mod playback;
mod prewarm;
mod race;
mod servers;
mod shuffle;
mod sitting;
mod skip;
mod slow;
mod streams;
mod subsync;
mod sync;
mod trackers;
mod undo;
mod view;
mod vpn;
mod whisper;
mod words;

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use tokio::sync::{mpsc, watch};

use crate::engine::{Engine, PieceMap, TorrentHandle};
use crate::episode::{SubtitleFile, VideoFile};
use crate::indexer;
use crate::lab::{self, Measurement, PlayRecord};
use crate::library::{Library, now_secs};
use crate::metadata::{self, Kind, Metadata};
use crate::player::{Player, PlayerEvent};
use crate::stream_server;
use crate::subtitles::{self, SubtitleHit};

pub use sync::SoundOutput;
pub use view::{
    AddingView, AddonView, AddonsView, CastControlAction, CastDeviceView, CastSubtitles, CastView,
    ChoiceFile, Command, DetailView, DeviceView, DiscoverView, EpisodeView, FileChoice, GenreView,
    HISTORY_SECS, HomeView, KnockView, KnownDeviceView, LabView, LoadingPhase, LoadingSnapshot,
    LocalVideo, Notice, PaceChoice, PaceView, PartyMemberView, PartyPickView, PartyView, PlayHere,
    ProfileView, ServerStatus, Shared, ShowView, Snapshot, StreamRequest, StreamsView,
    StremioImportView, SubtitleSearchView, SwarmSample, TitleList, TitleSearchView, TitleView,
    TrackersView, TvChannelView, TvView, Undo, UpcomingView, VideoRef, WhisperModelView,
    WhisperView,
};

/// A stream being added: which title and episode it is for.
#[derive(Debug, Clone)]
struct StreamTarget {
    title: crate::library::Title,
    video_key: String,
    file_idx: Option<usize>,
    /// The release to fetch later episodes in, for a single-episode stream.
    binge: Option<crate::planner::Binge>,
    /// Play it once loaded; false for an episode fetched ahead.
    play: bool,
    /// An episode of a followed series: fetch the best stream when none is from
    /// the same release.
    grab: bool,
    /// Which `play_stream` call it is from; a stream to play is dropped once a
    /// later one replaced it.
    attempt: u64,
    /// Its title was removed while it loaded: what arrives is thrown away.
    dropped: bool,
}

/// A stream just chosen, watched for stalling so another can take over.
#[derive(Debug, Clone)]
struct Failover {
    /// The `play_stream` call it is from.
    attempt: u64,
    /// The library held the torrent before this stream: failing over keeps it.
    keep: bool,
    request: StreamRequest,
    candidate: crate::streams::Candidate,
    started: Instant,
    /// Its torrent and video once loaded.
    loaded: Option<(String, usize)>,
    /// Bytes of the video on disk at the last check, and when that last grew.
    bytes: u64,
    grew_at: Instant,
    /// When the last check ran, for the download rate.
    checked_at: Instant,
    /// The video's download rate in bytes a second, smoothed.
    rate: f64,
    /// The most peers connected at once: none means a dead swarm.
    peers: u32,
    /// Peers connected at the last check.
    peers_now: u32,
    /// It downloads slower than it plays, with little buffered.
    behind: bool,
    /// What the player offers about it.
    pace: pace::Pace,
}

enum CatalogReply {
    /// An add-on manifest fetched to install (`None`) or update (`Some(id)`).
    AddonManifest {
        url: String,
        allow_local: bool,
        updating: Option<String>,
        result: Result<crate::addon::Manifest, String>,
    },
    AddonTested(String, Result<String, String>),
    StremioImport(anyhow::Result<crate::stremio_import::StremioImportResult>),
    MediaServerSync(Result<servers::ServerSyncOutcome, (String, anyhow::Error)>),
    PlexPin(Result<crate::mediaserver::plex::PlexPin, String>),
    PlexAuthed(Result<Vec<crate::mediaserver::MediaServer>, String>),
    Tracker(trackers::TrackerReply),
    Anime(anime::AnimeReply),
    /// The languages of a video on this computer: title id, video key, codes.
    Audio(String, String, Vec<String>),
    Whisper(whisper::WhisperReply),
    /// A word of a line, and what was found for it.
    Word(String, String, anyhow::Result<crate::words::Found>),
    MdblistRatings(String, Vec<crate::mdblist::MdblistRating>),
    MdblistLists(Vec<(String, Vec<crate::discovery::TitleCard>)>),
    /// One half of a stream search (add-ons, or indexers): title id, video key,
    /// the search's number, and what it found.
    Streams(String, String, u64, crate::streams::Found),
    Titles(String, crate::discovery::Found),
    TitleDetails(String, anyhow::Result<Box<crate::library::Title>>),
    /// A title's logo, looked up for the loading screen.
    Logo(String, String),
    /// A genre's films and series.
    Genre(
        String,
        anyhow::Result<(
            Vec<crate::discovery::TitleCard>,
            Vec<crate::discovery::TitleCard>,
        )>,
    ),
    /// A followed series' details, refreshed in the background.
    FollowRefresh(String, anyhow::Result<Box<crate::library::Title>>),
    /// The exact air times of a series' episodes.
    AirTimes(String, Vec<(u32, u32, i64)>),
    /// "Because you watched" rows, to take the place of the last ones.
    Because(Vec<(String, Vec<crate::discovery::TitleCard>)>),
    /// Details of a title looked up before its page was opened.
    Ahead(Box<crate::library::Title>),
    AddonShelves(Vec<(String, Vec<crate::discovery::TitleCard>)>),
    StreamLink(Box<StreamTarget>, anyhow::Result<indexer::Resolved>),
    /// Streams found for an episode to fetch ahead of a binge.
    BingeStreams(Box<StreamTarget>, crate::streams::Found),
    TmdbShelves(anyhow::Result<Vec<(String, Vec<crate::discovery::TitleCard>)>>),
    SubtitleSearch(anyhow::Result<Vec<SubtitleHit>>),
    /// A subtitle ready to load: a saved file's path or a checked link.
    SubtitleDownload(i64, anyhow::Result<String>),
    /// A subtitle found by itself for the video playing as the token says: a
    /// path or link and what it is, or nothing suitable.
    AutoSubtitle(String, anyhow::Result<Option<(String, SubtitleHit)>>),
    /// Intro, recap and credits times for a title's video key.
    SkipSegments(String, String, anyhow::Result<crate::skipdb::Segments>),
    IptvLoaded(crate::iptv::Catalog, Vec<(String, String)>),
    /// The TV guide, and what failed by address.
    IptvGuide(crate::iptv::epg::Guide, Vec<(String, String)>),
    IptvProbed(Vec<(String, bool)>),
    Cast(cast::CastReply),
    RaceHandle {
        race_id: u64,
        index: usize,
        result: anyhow::Result<(String, TorrentHandle)>,
    },
    /// A debrid service's answer for the release a race started with.
    Debrid {
        race_id: u64,
        candidate: Box<crate::streams::Candidate>,
        result: anyhow::Result<Option<crate::debrid::Ready>>,
    },
    /// The debrid accounts that were checked, and what Settings says of them.
    DebridAccount {
        accounts: Vec<(crate::debrid::Service, String)>,
        status: String,
    },
    /// The viewer's folders, looked through.
    Scanned(Vec<local::Scanned>),
    /// What TMDB says a title made from files is.
    LocalMetadata(Box<local::LocalMatch>),
    PrewarmStreams {
        title_id: String,
        video_key: String,
        found: crate::streams::Found,
    },
    PrewarmHandle {
        title_id: String,
        index: usize,
        result: anyhow::Result<(String, TorrentHandle)>,
    },
    BackupSync(Box<backup::BackupReply>),
    VpnStatus(bool),
    VpnInterfaces(Vec<crate::vpn::VpnInterface>),
    IpCheck(Result<crate::vpn::IpCheckResult, String>),
    MeteredStatus(bool),
    /// The speakers or headphones in use.
    SoundOutput(Option<String>),
    SubSync(anyhow::Result<subsync::SubSyncOutcome>),
    /// Bytes free on the drive downloads go to.
    FreeSpace(Option<u64>),
    /// A torrent's files were chosen.
    Picked(picks::Picked),
}

struct Loaded {
    handle: TorrentHandle,
    videos: Vec<VideoFile>,
    /// Subtitle files in the torrent, keyed by the video they belong to.
    subtitles: HashMap<usize, Vec<SubtitleFile>>,
}

struct Added {
    source: String,
    result: anyhow::Result<TorrentHandle>,
}

/// Runs the controller until the command channel closes.
///
/// Library and saved torrents live in `data_dir`.
///
/// # Errors
/// Fails when the library cannot be read, or the torrent session or stream server
/// cannot start.
pub async fn run(
    data_dir: PathBuf,
    commands: mpsc::Receiver<Command>,
    snapshot: watch::Sender<std::sync::Arc<Snapshot>>,
    player: Result<Player, String>,
    player_rx: mpsc::Receiver<PlayerEvent>,
) -> anyhow::Result<()> {
    let (mut controller, replies) = Box::pin(build(data_dir, snapshot, player)).await?;
    controller.sync_server().await;
    controller.load_saved();
    controller.check_debrid_account();
    controller.tidy_debrid();
    controller.scan_folders();
    Box::pin(controller.event_loop(commands, player_rx, replies)).await;
    controller.finish_measurement();
    controller.end_sittings(true);
    controller.close_trackers();
    controller.close_servers().await;
    controller.shutdown_speculative().await;
    controller.flush_save().await;
    controller.journal.settle();
    Ok(())
}

/// Where the controller's background tasks answer.
struct Replies {
    added: mpsc::Receiver<Added>,
    meta: mpsc::Receiver<(String, anyhow::Result<Option<Metadata>>)>,
    catalog: mpsc::Receiver<CatalogReply>,
}

/// Reads the library and starts the torrent session and the stream server.
#[expect(
    clippy::too_many_lines,
    reason = "wires controller dependencies, channels, and initial state"
)]
async fn build(
    data_dir: PathBuf,
    snapshot: watch::Sender<std::sync::Arc<Snapshot>>,
    player: Result<Player, String>,
) -> anyhow::Result<(Controller, Replies)> {
    let library_path = data_dir.join("library.json");
    let loaded = Library::load(&library_path)?;
    if let Some(report) = &loaded.migrated {
        tracing::info!("library migrated to version 2:\n{report}");
    }
    let mut library = loaded.library;
    let mut journal = crate::library::journal::Journal::beside(&library_path);
    let moved = journal.read_back(&mut library);
    if moved > 0 {
        tracing::info!(moved, "places read back after an unfinished save");
    }
    let notify_defaults = library.settings.apply_notify_defaults();
    if library.settings.notify_new_episode
        || library.settings.notify_ready_download
        || library.settings.notify_reminders
    {
        crate::notify::prepare();
    }
    // Home shows the saved library while the engine reloads its torrents,
    // which takes seconds on a slow drive. `ready` stays false until then.
    snapshot.send_modify(|s| {
        let s = std::sync::Arc::make_mut(s);
        s.titles = view::visible_titles(
            view::library_title_views(&library, |_| 0),
            library.is_kids_profile(),
        )
        .into();
        s.settings = std::sync::Arc::new(library.settings.clone());
    });
    let deleted = deleted_files(&library);
    let bind_device = library
        .settings
        .vpn_interface
        .clone()
        .filter(|s| !s.trim().is_empty());
    let socks5_proxy = (!library.settings.socks5_proxy.trim().is_empty())
        .then(|| library.settings.socks5_proxy.clone());
    let network = crate::engine::Network {
        bind_device: bind_device.clone(),
        socks5_proxy,
        transport: library.settings.peer_transport,
        public_trackers: library.settings.public_trackers,
    };
    let (engine, initial_vpn_state) = match Engine::start_with_vpn(
        library.settings.download_dir.clone(),
        data_dir.join("session"),
        &deleted,
        network.clone(),
    )
    .await
    {
        Ok(engine) => (engine, crate::planner::VpnState::Running),
        Err(err) if bind_device.is_some() => {
            tracing::warn!(
                error = format!("{err:#}"),
                interface = ?bind_device,
                "VPN interface unavailable at startup; starting paused"
            );
            let engine = Engine::start_with_vpn(
                library.settings.download_dir.clone(),
                data_dir.join("session"),
                &deleted,
                crate::engine::Network {
                    bind_device: None,
                    ..network
                },
            )
            .await?;
            (engine, crate::planner::VpnState::PausedByVpn)
        }
        Err(err) => return Err(err),
    };
    if initial_vpn_state == crate::planner::VpnState::PausedByVpn {
        engine.hold();
    }
    engine
        .forget_others(&library.downloads.iter().map(|d| d.id.clone()).collect())
        .await;
    prune_temp_torrents(&data_dir.join("torrents"), &library).await;
    let stream_addr = stream_server::start(engine.clone()).await?;
    let (added_tx, added_rx) = mpsc::channel(16);
    let (meta_tx, meta_rx) = mpsc::channel(16);
    let (catalog_tx, catalog_rx) = mpsc::channel(8);
    let lab_path = data_dir.join("lab").join("plays.jsonl");
    let lab_records = lab::load(&lab_path).unwrap_or_else(|e| {
        tracing::warn!(path = %lab_path.display(), error = %e, "reading playback measurements; starting over");
        Vec::new()
    });

    let iptv_cache_path = data_dir.join("iptv_cache.json");
    let iptv_guide_path = data_dir.join("iptv_guide.json");
    let iptv_liveness_path = data_dir.join("iptv_liveness.json");
    let iptv_liveness = crate::iptv::liveness::LivenessStore::load(&iptv_liveness_path);
    let (cast_progress_tx, cast_progress_rx) = mpsc::unbounded_channel();
    let (home_reports_tx, home_reports_rx) = mpsc::unbounded_channel();
    let controller = Controller {
        engine,
        stream_addr,
        library,
        library_path,
        journal,
        journal_written: Instant::now(),
        built: view::Built::default(),
        planned_at: None,
        torrents_dir: data_dir.join("torrents"),
        loaded: HashMap::new(),
        loading: HashSet::new(),
        load_errors: HashMap::new(),
        adding: Vec::new(),
        add_totals: HashMap::new(),
        last_error: player
            .as_ref()
            .err()
            .map(|e| format!("Video player unavailable: {e}")),
        player: player.ok(),
        playing: None,
        pending_play: None,
        sittings: Vec::new(),
        review: view::Shared::default(),
        private: None,
        shuffling: None,
        debrid_status: None,
        debrid_playing: None,
        scanning: false,
        last_scan: Instant::now(),
        offline_roots: HashSet::new(),
        dirty: notify_defaults,
        save_task: None,
        last_save: Instant::now(),
        snapshot,
        added_tx,
        meta_tx,
        meta_requested: HashSet::new(),
        catalog_tx,
        discover: DiscoverView::default(),
        history: HashMap::new(),
        piece_cache: HashMap::new(),
        lab_path,
        lab_records,
        measurement: None,
        last_publish: Instant::now(),
        last_cleanup: Instant::now(),
        last_revive: HashMap::new(),
        subtitles_dir: data_dir.join("subtitles"),
        models_dir: data_dir.join("models"),
        whisper_models_bytes: crate::transcribe::models_on_disk(&data_dir.join("models")),
        whisper_download: None,
        whisper_busy: false,
        whisper_status: None,
        lookup: None,
        shaders_dir: data_dir.join("shaders"),
        subtitle_search: SubtitleSearchView::default(),
        position_trusted: false,
        file: FileState::default(),
        inspecting: HashSet::new(),
        choosing: Vec::new(),
        addons: load_addons(&data_dir.join("addons.json")),
        addons_path: data_dir.join("addons.json"),
        streams: StreamsView::default(),
        title_search: TitleSearchView::default(),
        detail: DetailView::default(),
        genre: GenreView::default(),
        addon_shelves: Vec::new(),
        addon_shelves_loading: false,
        sync_status: None,
        settings_rev: 0,
        lan_sync: None,
        lan_sync_task: None,
        stream_targets: HashMap::new(),
        binge_pending: HashSet::new(),
        auto_play: None,
        streams_search: 0,
        streams_pending: 0,
        failover: None,
        holding: None,
        standby: None,
        link_rate_bps: None,
        warm_start: None,
        warmed_next: None,
        failovers_pending: 0,
        attempts: 0,
        notice: None,
        auto_subtitled: HashSet::new(),
        skip_asked: HashSet::new(),
        grab_tried: HashMap::new(),
        refreshing: None,
        timed: HashSet::new(),
        air_times_asked: HashSet::new(),
        logos_tried: HashSet::new(),
        last_grab_check: Instant::now(),
        planned: HashMap::new(),
        free_space: None,
        last_space_check: None,
        checking_space: false,
        picks: HashMap::new(),
        rested: HashMap::new(),
        expiry_warned: HashSet::new(),
        playing_direct: None,
        playing_live: None,
        iptv_cache_path,
        iptv_guide_path,
        iptv_guide: view::Shared::default(),
        iptv_guide_asked: None,
        iptv_guide_errors: Vec::new(),
        iptv_liveness_path,
        iptv_liveness,
        iptv_catalog: crate::iptv::Catalog::default(),
        iptv_errors: Vec::new(),
        iptv_loading: false,
        iptv_probing: false,
        playing_direct_url: None,
        lan_server: None,
        cast_devices: Vec::new(),
        chromecasts: Vec::new(),
        cast_active: None,
        cast_job: None,
        cast_round: 0,
        cast_volume: cast::VolumeLink::default(),
        cast_orders: std::sync::Arc::default(),
        cast_profile: None,
        cast: CastView::default(),
        last_cast_poll: Instant::now(),
        cast_progress_tx,
        cast_progress_rx,
        home_reports_tx,
        home_reports_rx,
        home_refreshed: Instant::now(),
        knocks_notified: std::collections::HashSet::new(),
        party_here: None,
        home: view::HomeView::default(),
        home_sessions_path: data_dir.join("home-devices.json"),
        addon_install: 0,
        addon_busy: Vec::new(),
        addon_message: None,
        addon_tests: HashMap::new(),
        stremio_import: StremioImportView::default(),
        servers_busy: false,
        servers_message: None,
        server_desk: servers::Desk::new(),
        plex_pending: None,
        trakt_pending: None,
        simkl_pending: None,
        anilist_client: None,
        anilist_url: None,
        mal_pending: None,
        anime_status: None,
        anime_busy: false,
        anime_linking: HashSet::new(),
        aniskip_asked: HashSet::new(),
        tracker_status: None,
        tracker_desk: trackers::Desk::new(),
        mdblist_cache: HashMap::new(),
        audio_known: HashMap::new(),
        mdblist_read: None,
        server: None,
        server_config: watch::Sender::new(crate::torznab_server::Config::default()),
        server_status: ServerStatus::default(),
        auto_offline: false,
        loading_race: None,
        vpn_state: initial_vpn_state,
        vpn_paused_ids: Vec::new(),
        last_vpn_poll: Instant::now(),
        vpn_interfaces: crate::vpn::list_interfaces(),
        ip_check: crate::vpn::IpCheckStatus::Idle,
        metered_connection: false,
        last_metered_check: Instant::now()
            .checked_sub(Duration::from_secs(30))
            .unwrap_or_else(Instant::now),
        subsync_busy: false,
        subsync_status: None,
        output: sync::Output::default(),
        race_seq: 0,
        pending_seek_after_start: None,
        mid_stall_since: None,
        false_end: None,
        stall_cleared_at: None,
        prefetch_yield: false,
        last_watched: None,
        comes_first: None,
        prewarms: Vec::new(),
        adopted: prewarm::Adopted::default(),
        streams_at: None,
        warm_search: None,
        details_kept: HashMap::new(),
        because_of: Vec::new(),
        play_log: None,
        direct_watch: None,
        prefer_release: None,
        debrid_warm: None,
        undoing: undo::Undoing::default(),
    };
    let replies = Replies {
        added: added_rx,
        meta: meta_rx,
        catalog: catalog_rx,
    };
    Ok((controller, replies))
}

/// Why a Kids profile can't play something.
const KIDS_BLOCKED: &str = "This title isn't rated for kids, so a Kids profile can't play it.";

/// Deletes the `.torrent` files a stream race, pre-warm or search saved for
/// torrents that never joined the library (the app quit or crashed first).
async fn prune_temp_torrents(dir: &std::path::Path, library: &Library) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    let in_use: HashSet<&str> = library
        .downloads
        .iter()
        .map(|d| d.source.as_str())
        .collect();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if is_temp_torrent(&name)
            && !in_use.contains(path.to_string_lossy().as_ref())
            && let Err(e) = tokio::fs::remove_file(&path).await
        {
            tracing::debug!(path = %path.display(), error = %e, "removing a leftover .torrent");
        }
    }
}

/// Whether `name` is a `.torrent` saved only to start a stream.
fn is_temp_torrent(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
        && ["race-", "prewarm-", "search-"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent in-flight and state flags of the event loop"
)]
struct Controller {
    title_search: TitleSearchView,
    detail: DetailView,
    genre: GenreView,
    addon_shelves: Vec<(String, Vec<crate::discovery::TitleCard>)>,
    addon_shelves_loading: bool,
    streams: StreamsView,
    /// Stream torrents being added, by source.
    stream_targets: HashMap<String, StreamTarget>,
    /// Episodes being looked for to continue a binge, as (title id, video key).
    binge_pending: HashSet<(String, String)>,
    /// A search whose best stream plays by itself as soon as one fits.
    auto_play: Option<StreamRequest>,
    /// Number of the current stream search, so late answers to an older one
    /// are dropped.
    streams_search: u64,
    /// Halves of the current stream search still out.
    streams_pending: usize,
    /// The torrent stream just chosen, until it plays through or is replaced.
    failover: Option<Failover>,
    /// Playback waits for a slow download to get ahead.
    holding: Option<pace::Holding>,
    /// A race's runner-up, kept for a minute to take over should the winner stall.
    standby: Option<race::Standby>,
    /// The torrent a pre-warm (`false`) or the standby (`true`) just handed to
    /// playback, for the next play record.
    warm_start: Option<(String, bool)>,
    /// The video whose next episode was last primed late in it.
    warmed_next: Option<(String, usize)>,
    /// Stalled sources switched away from since the last play started.
    failovers_pending: u32,
    /// The download rate the last stream settled at, in bytes a second, for
    /// ranking releases by whether they'd keep up. Not kept between runs.
    link_rate_bps: Option<f64>,
    /// `play_stream` calls so far.
    attempts: u64,
    /// What the window shows with an Undo button.
    notice: Option<Notice>,
    /// Videos subtitles were already looked for this run, by playing token.
    auto_subtitled: HashSet<String>,
    /// Videos whose skip times were asked for this run, by title id and key.
    skip_asked: HashSet<(String, String)>,
    /// Episodes of followed series looked for lately, by title id and video key.
    grab_tried: HashMap<(String, String), Instant>,
    /// The followed series whose episode list is being refreshed.
    refreshing: Option<String>,
    /// Followed series refreshed this session, so each gets its air times.
    timed: HashSet<String>,
    /// Series whose air times were asked for since the app started.
    air_times_asked: HashSet<String>,
    /// Titles whose logo was looked up this run.
    logos_tried: HashSet<String>,
    /// When followed series were last checked for episodes to fetch.
    last_grab_check: Instant,
    /// Bytes fetched and wanted of what the planner picked, by download id.
    planned: HashMap<String, (u64, u64)>,
    /// Free bytes on the download drive, when known.
    free_space: Option<u64>,
    /// When free space was last looked up.
    last_space_check: Option<Instant>,
    /// The drive was asked for its free space and hasn't answered.
    checking_space: bool,
    /// Torrents whose files are being chosen, with what to choose next.
    picks: HashMap<String, Option<picks::Pick>>,
    /// Torrents that shared enough, and the setting that said so.
    rested: HashMap<String, crate::library::SeedingPolicy>,
    /// Titles already warned that their offline time ends soon.
    expiry_warned: HashSet<String>,
    /// Title id and video key of a direct stream playing now.
    playing_direct: Option<(String, String)>,
    playing_live: Option<iptv::LiveSession>,
    iptv_cache_path: PathBuf,
    iptv_guide_path: PathBuf,
    iptv_guide: view::Shared<crate::iptv::epg::Guide>,
    /// When the guide was last asked for, and from where.
    iptv_guide_asked: Option<(Vec<String>, Instant)>,
    iptv_guide_errors: Vec<(String, String)>,
    iptv_liveness_path: PathBuf,
    iptv_liveness: crate::iptv::liveness::LivenessStore,
    iptv_catalog: crate::iptv::Catalog,
    iptv_errors: Vec<(String, String)>,
    iptv_loading: bool,
    iptv_probing: bool,
    playing_direct_url: Option<String>,
    lan_server: Option<stream_server::LanServer>,
    cast_devices: Vec<crate::cast::dlna::DlnaDevice>,
    chromecasts: Vec<crate::cast::chromecast::ChromecastDevice>,
    cast_active: Option<cast::ActiveCast>,
    cast_job: Option<cast::CastJob>,
    /// Counts what was sent to a TV (see [`cast::CastJob`]).
    cast_round: u64,
    /// Volume changes on their way to the TV.
    cast_volume: cast::VolumeLink,
    cast_orders: std::sync::Arc<crate::cast::orders::Orders>,
    /// The profile that chose the TV.
    cast_profile: Option<String>,
    cast: CastView,
    last_cast_poll: Instant,
    cast_progress_tx: mpsc::UnboundedSender<crate::cast::web_player::ProgressUpdate>,
    cast_progress_rx: mpsc::UnboundedReceiver<crate::cast::web_player::ProgressUpdate>,
    /// Where home sharing's devices report.
    home_reports_tx: mpsc::UnboundedSender<crate::home::routes::HomeReport>,
    home_reports_rx: mpsc::UnboundedReceiver<crate::home::routes::HomeReport>,
    /// When the library devices see was last rebuilt.
    home_refreshed: Instant,
    /// Join requests already announced with a system notification.
    knocks_notified: std::collections::HashSet<String>,
    /// The watch party the computer's player keeps in step with.
    party_here: Option<home::PartyHere>,
    /// Home sharing as the app shows it.
    home: view::HomeView,
    /// Where signed-in devices are kept between runs.
    home_sessions_path: PathBuf,
    addons: crate::addon::store::AddonStore,
    addons_path: PathBuf,
    /// Installs in flight.
    addon_install: usize,
    addon_busy: Vec<String>,
    addon_message: Option<(bool, String)>,
    addon_tests: HashMap<String, Result<String, String>>,
    stremio_import: StremioImportView,
    servers_busy: bool,
    servers_message: Option<String>,
    server_desk: servers::Desk,
    plex_pending: Option<crate::mediaserver::plex::PlexPin>,
    trakt_pending: Option<crate::trackers::trakt::TraktDeviceCode>,
    simkl_pending: Option<crate::trackers::simkl::SimklPin>,
    /// Rate-limited `AniList` client, made on first use.
    anilist_client: Option<crate::anime::anilist::Client>,
    /// `AniList` approval page while signing in.
    anilist_url: Option<String>,
    /// `MyAnimeList` sign-in in progress: PKCE values, client id, approval page.
    mal_pending: Option<(crate::anime::mal::Pending, String, String)>,
    anime_status: Option<String>,
    anime_busy: bool,
    /// Titles whose `AniList` chain is being looked up.
    anime_linking: HashSet<String>,
    /// Episodes `AniSkip` was asked about this run.
    aniskip_asked: HashSet<(String, String)>,
    tracker_status: Option<String>,
    tracker_desk: trackers::Desk,
    mdblist_cache: HashMap<String, crate::mdblist::MdblistCacheEntry>,
    /// Languages of the videos on this computer, by title id and video key.
    audio_known: HashMap<(String, String), Vec<String>>,
    /// The lists last read for Home, and when.
    mdblist_read: Option<(Vec<crate::mdblist::MdblistList>, Instant)>,
    sync_status: Option<String>,
    /// Counts settings changed other than on the Settings page.
    settings_rev: u32,
    lan_sync: Option<(String, u16)>,
    lan_sync_task: Option<tokio::task::JoinHandle<()>>,
    /// Sajilo's Torznab API while it runs.
    server: Option<crate::torznab_server::Running>,
    /// What the API searches with; follows Settings.
    server_config: watch::Sender<crate::torznab_server::Config>,
    server_status: ServerStatus,
    engine: Engine,
    stream_addr: SocketAddr,
    library: Library,
    library_path: PathBuf,
    /// Where videos are, between saves of the whole library.
    journal: crate::library::journal::Journal,
    journal_written: Instant,
    /// What the slow parts of the last snapshot were built from.
    built: view::Built,
    /// When every download was last planned.
    planned_at: Option<Instant>,
    torrents_dir: PathBuf,
    loaded: HashMap<String, Loaded>,
    /// Shows already in the library that are being (re)loaded.
    loading: HashSet<String>,
    /// Downloads whose torrent failed to load, with why.
    load_errors: HashMap<String, String>,
    /// New links being resolved; not in the library yet.
    adding: Vec<String>,
    /// How many videos were asked for of each title being added.
    add_totals: HashMap<String, usize>,
    player: Option<Player>,
    playing: Option<(String, usize)>,
    /// What is being watched, here and on a TV.
    sittings: Vec<sitting::Sitting>,
    /// The year in review last asked for.
    review: view::Shared<crate::review::Review>,
    /// A private session's starting watch history, put back when it ends and
    /// in every save meanwhile.
    private: Option<crate::library::WatchHistory>,
    /// The title whose episodes play in random order.
    shuffling: Option<String>,
    /// What the debrid service said about the account, for Settings.
    debrid_status: Option<String>,
    /// The debrid release playing, which tidying leaves alone.
    debrid_playing: Option<String>,
    /// The folders are being looked through.
    scanning: bool,
    /// When they were last looked through.
    last_scan: Instant,
    /// Folders that couldn't be read at the last scan.
    offline_roots: HashSet<std::path::PathBuf>,
    pending_play: Option<(String, usize)>,
    dirty: bool,
    save_task: Option<tokio::task::JoinHandle<anyhow::Result<()>>>,
    last_save: Instant,
    last_error: Option<String>,
    snapshot: watch::Sender<std::sync::Arc<Snapshot>>,
    added_tx: mpsc::Sender<Added>,
    meta_tx: mpsc::Sender<(String, anyhow::Result<Option<Metadata>>)>,
    meta_requested: HashSet<String>,
    catalog_tx: mpsc::Sender<CatalogReply>,
    discover: DiscoverView,
    history: HashMap<String, VecDeque<SwarmSample>>,
    /// Piece maps per show, refreshed once a second.
    piece_cache: HashMap<String, HashMap<usize, PieceMap>>,
    lab_path: PathBuf,
    lab_records: Vec<PlayRecord>,
    measurement: Option<(String, usize, Measurement)>,
    subtitles_dir: PathBuf,
    /// Downloaded speech models (`E5`).
    models_dir: PathBuf,
    /// Bytes the speech models take, for the storage meter.
    whisper_models_bytes: u64,
    /// A model downloading, with the bytes so far.
    whisper_download: Option<(crate::transcribe::WhisperModel, u64)>,
    /// Subtitles are being made from speech.
    whisper_busy: bool,
    whisper_status: Option<String>,
    /// The word being looked up, or shown.
    lookup: Option<crate::words::Lookup>,
    shaders_dir: PathBuf,
    subtitle_search: SubtitleSearchView,
    last_publish: Instant,
    /// When the download cache was last trimmed to its size limit.
    last_cleanup: Instant,
    /// Whether recent network requests failed (automatic offline detection).
    auto_offline: bool,
    /// When each failed torrent was last started again.
    last_revive: HashMap<String, (Instant, u32)>,
    /// Links the viewer added by hand, whose videos they get to pick once loaded.
    inspecting: HashSet<String>,
    /// Loaded torrents waiting on that pick.
    choosing: Vec<(FileChoice, TorrentHandle)>,
    /// The current file has shown its first frame, so positions are real (not the 0
    /// mpv reports before jumping to the resume point).
    position_trusted: bool,
    file: FileState,
    loading_race: Option<race::LoadingRace>,
    race_seq: u64,
    pending_seek_after_start: Option<f64>,
    mid_stall_since: Option<Instant>,
    /// The video that last ended too early: show, file, where, and how many
    /// times in a row it reloaded there.
    false_end: Option<(String, usize, f64, u32)>,
    /// When playback last recovered from a stall, to hold fetching ahead a little longer.
    stall_cleared_at: Option<Instant>,
    /// Downloads ahead are paused so the playing episode gets the bandwidth.
    prefetch_yield: bool,
    /// The torrent and file watched last, here or on a TV.
    last_watched: Option<(String, usize)>,
    /// The title and torrent of the video whose title waits for it (see
    /// `planner::watched_comes_first`).
    comes_first: Option<(String, String)>,
    prewarms: Vec<prewarm::PrewarmEntry>,
    /// Torrents a warm-up began, on their way into the race.
    adopted: prewarm::Adopted,
    /// When the streams shown last came in: pressing Play uses them while fresh.
    streams_at: Option<Instant>,
    /// The stream search a warm-up's own search still answers for.
    warm_search: Option<u64>,
    /// Details fetched before a page was opened, or kept from when it was.
    details_kept: HashMap<String, (crate::library::Title, Instant)>,
    /// The titles "Because you watched" rows were made from.
    because_of: Vec<String>,
    /// The play now starting, timed step by step.
    play_log: Option<play_log::PlayLog>,
    /// The direct link playing, watched for silence.
    direct_watch: Option<direct_watch::DirectWatch>,
    /// The release whose link went silent, taken first from the next search.
    prefer_release: Option<String>,
    /// A debrid link asked for while its title page was open.
    debrid_warm: Option<debrid::WarmLink>,
    undoing: undo::Undoing,
    vpn_state: crate::planner::VpnState,
    vpn_paused_ids: Vec<usize>,
    last_vpn_poll: Instant,
    vpn_interfaces: Vec<crate::vpn::VpnInterface>,
    ip_check: crate::vpn::IpCheckStatus,
    metered_connection: bool,
    last_metered_check: Instant,
    subsync_busy: bool,
    subsync_status: Option<String>,
    output: sync::Output,
}

/// What mpv told about the playing file.
#[derive(Default)]
struct FileState {
    /// Its tracks, as mpv last reported them.
    tracks: Vec<crate::player::Track>,
    /// The title's remembered tracks were applied, so later switches are the
    /// viewer's own.
    settled: bool,
    /// Its chapters.
    chapters: Vec<crate::player::Chapter>,
    /// Its length in seconds; 0 until known.
    duration: f64,
}

impl Controller {
    async fn event_loop(
        &mut self,
        mut commands: mpsc::Receiver<Command>,
        mut player_rx: mpsc::Receiver<PlayerEvent>,
        mut replies: Replies,
    ) {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut race_tick = tokio::time::interval(Duration::from_millis(250));
        race_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        self.apply_volume();
        if self.library.settings.lan_streaming {
            let _ = self.ensure_lan_server().await;
        }
        if let Err(e) = self.ensure_home().await {
            tracing::warn!(error = format!("{e:#}"), "starting home sharing");
        }
        self.apply_subtitle_style();
        self.apply_look();
        if self.vpn_state == crate::planner::VpnState::PausedByVpn {
            self.vpn_paused_ids = self.engine.pause_all().await;
        }
        self.maybe_poll_vpn();
        self.publish();
        loop {
            let result = tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else {
                        break;
                    };
                    let _step = slow::Step::new(&command);
                    self.handle_command(command).await
                }
                Some(event) = player_rx.recv() => {
                    let _step = slow::Step::new(&event);
                    self.handle_player(event).await
                }
                Some(added) = replies.added.recv() => {
                    let _step = slow::Step::named("Added");
                    self.handle_added(added).await
                }
                Some((id, found)) = replies.meta.recv() => self.handle_metadata(&id, found),
                Some(reply) = replies.catalog.recv() => {
                    let _step = slow::Step::named(format!("{:?}", std::mem::discriminant(&reply)));
                    self.handle_catalog(reply).await
                }
                Some(update) = self.cast_progress_rx.recv() => {
                    self.on_web_progress(&update);
                    Ok(())
                }
                Some(report) = self.home_reports_rx.recv() => {
                    self.on_home_report(report);
                    Ok(())
                }
                _ = tick.tick() => {
                    let _step = slow::Step::named("tick");
                    Box::pin(self.on_tick()).await
                }
                _ = race_tick.tick(), if self.loading_race.is_some() || !self.prewarms.is_empty() => {
                    let _step = slow::Step::named("race tick");
                    self.tick_prewarms().await;
                    self.tick_race().await
                }
            };
            if let Err(e) = result {
                tracing::warn!(error = format!("{e:#}"), "controller");
                self.last_error = Some(crate::plain::why(&e));
            }
            // mpv reports the position many times a second; four snapshots a second
            // are plenty for the window.
            if self.last_publish.elapsed() >= Duration::from_millis(250) {
                self.publish();
            }
        }
        if let Err(e) = self.finish_removal().await {
            tracing::warn!(error = format!("{e:#}"), "removing a title");
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one flat match arm per command reads better than splitting it"
    )]
    async fn handle_command(&mut self, command: Command) -> anyhow::Result<()> {
        match command {
            Command::Add(source) => {
                let source = source.trim().to_owned();
                if source.is_empty() {
                    return Ok(());
                }
                self.last_error = None;
                self.adding.push(source.clone());
                self.inspecting.insert(source.clone());
                self.spawn_add(source);
            }
            Command::ConfirmAdd { source, files } => {
                let Some(index) = self.choosing.iter().position(|(c, _)| c.source == source) else {
                    return Ok(());
                };
                let (_, handle) = self.choosing.remove(index);
                if files.is_empty() {
                    self.stream_targets.remove(&source);
                    return self.drop_unused(&handle).await;
                }
                // Picked by hand for a stream: that file is the episode.
                if let Some(target) = self.stream_targets.get_mut(&source) {
                    target.file_idx = files.first().copied();
                }
                self.register(&source, handle, Some(files.into_iter().collect()))
                    .await?;
            }
            Command::CancelAdd(source) => {
                self.stream_targets.remove(&source);
                if let Some(index) = self.choosing.iter().position(|(c, _)| c.source == source) {
                    let (_, handle) = self.choosing.remove(index);
                    self.drop_unused(&handle).await?;
                }
            }
            Command::StopAdding(title) => self.stop_adding(&title).await?,
            Command::Play { show, file_id } => {
                self.last_error = None;
                if self
                    .library
                    .title_of(&show)
                    .is_some_and(|t| self.kids_blocked(t))
                {
                    self.last_error = Some(KIDS_BLOCKED.to_owned());
                    return Ok(());
                }
                self.play(&show, file_id).await?;
            }
            Command::StartOver { title, key } => {
                if let Some(entry) = self
                    .library
                    .title_mut(&title)
                    .and_then(|t| t.progress.get_mut(&key))
                {
                    entry.position_secs = 0.0;
                    entry.last_watched_at = now_secs();
                    self.dirty = true;
                }
            }
            Command::SetWatched {
                show,
                file_id,
                watched,
            } => {
                let entry = self.progress_mut(&show, file_id)?;
                entry.watched = watched;
                entry.last_watched_at = now_secs();
                if !watched {
                    entry.position_secs = 0.0;
                    if self.private.is_none()
                        && let Some(id) = self.library.title_of(&show).map(|t| t.id.clone())
                        && let Some(key) =
                            self.library.download(&show).map(|d| d.video_key(file_id))
                    {
                        self.library.note_unwatched(&id, &key);
                    }
                }
                self.dirty = true;
                self.apply_plan(&show);
            }
            Command::DeleteEpisode { show, file_id } => {
                let handle = self
                    .loaded
                    .get(&show)
                    .context("it is still loading. Try again in a moment")?
                    .handle
                    .clone();
                Engine::delete_file(&handle, file_id).await?;
                let entry = self.progress_mut(&show, file_id)?;
                entry.watched = true;
                entry.last_watched_at = now_secs();
                if let Some(download) = self.library.download_mut(&show) {
                    download.deleted.insert(file_id);
                }
                self.dirty = true;
                self.apply_plan(&show);
            }
            Command::RetryLoad(show) => self.retry_load(&show),
            Command::RemoveShow { show, delete_files } => {
                self.remove_show(&show, delete_files).await?;
            }
            Command::PauseDownload { id, paused } => self.pause_download(&id, paused),
            Command::MoveDownload { id, to } => self.move_download(&id, to),
            Command::DeleteDownload(id) => self.delete_download(&id).await?,
            Command::OpenGenre(name) => self.open_genre(&name),
            Command::SetReminder { title, video, on } => self.set_reminder(&title, &video, on),
            Command::DownloadEpisodes { title, scope } => {
                self.download_episodes(&title, scope);
                self.last_space_check = None;
            }
            Command::DownloadChosen { title, keys, keep } => {
                self.download_chosen(&title, keys, keep);
                self.last_space_check = None;
            }
            Command::StopPlayback => self.stop_all().await?,
            Command::SetShowLookahead { show, lookahead } => {
                if let Some(title) = self.library.title_of_mut(&show) {
                    title.lookahead = lookahead;
                    self.dirty = true;
                }
                self.apply_plan(&show);
            }
            Command::SetVolume { volume, muted } => {
                let settings = &mut self.library.settings;
                if (settings.volume - volume).abs() > f64::EPSILON || settings.muted != muted {
                    settings.volume = volume;
                    settings.muted = muted;
                    self.dirty = true;
                    self.publish();
                }
            }
            Command::UpdateSettings(mut settings) => {
                // The Settings page edits a copy; the player's volume moves on its own.
                settings.volume = self.library.settings.volume;
                settings.muted = self.library.settings.muted;
                // Home sharing changes through its own commands (and the phone
                // button), never through the copy.
                settings
                    .home_sharing
                    .clone_from(&self.library.settings.home_sharing);
                // So do accounts and servers: an old copy would undo a sign-in
                // made, or renewed, since the page opened.
                let now = &self.library.settings;
                settings.trakt.clone_from(&now.trakt);
                settings.output_delays.clone_from(&now.output_delays);
                settings.simkl.clone_from(&now.simkl);
                settings.anilist.clone_from(&now.anilist);
                settings.mal.clone_from(&now.mal);
                settings.servers.clone_from(&now.servers);
                settings.webdav_shares.clone_from(&now.webdav_shares);
                settings.not_interested.clone_from(&now.not_interested);
                self.use_settings(settings).await?;
                self.publish();
            }
            Command::FindStreams(request) => {
                if self.kids_blocked(&request.title) {
                    self.streams = StreamsView {
                        title_id: request.title.id.clone(),
                        video_key: request.video_key.clone(),
                        message: Some(KIDS_BLOCKED.to_owned()),
                        ..StreamsView::default()
                    };
                    return Ok(());
                }
                self.find_streams(*request).await?;
            }
            Command::PrewarmTitle(card) => self.prewarm_title(&card),
            Command::ClearPrewarms => self.clear_prewarms(),
            Command::KeepWarm(title) => self.keep_warm(&title),
            Command::ChooseStream => self.give_up_start().await?,
            Command::KeepOutputDelay(keep) => self.keep_output_delay(keep),
            Command::SetTitleProfile { title, profile } => {
                if let Some(t) = self.library.title_mut(&title) {
                    t.profile = profile;
                    self.dirty = true;
                }
            }
            Command::SearchTitles(query) => self.search_titles(&query),
            Command::SetKeepDownloaded { title, keep } => {
                if let Some(t) = self.library.title_mut(&title) {
                    t.keep_downloaded = keep;
                    if !keep {
                        t.offline_until = None;
                    }
                    self.dirty = true;
                }
                let ids: Vec<String> = self
                    .library
                    .downloads_of(&title)
                    .map(|d| d.id.clone())
                    .collect();
                for id in ids {
                    self.apply_plan(&id);
                }
            }
            Command::SetOffline { title, expiry } => {
                let now = crate::library::now_secs();
                if let Some(t) = self.library.title_mut(&title) {
                    if let Some(exp) = expiry {
                        t.keep_downloaded = true;
                        t.offline_until = exp.until_secs(now);
                    } else {
                        t.keep_downloaded = false;
                        t.offline_until = None;
                    }
                    self.dirty = true;
                }
                let ids: Vec<String> = self
                    .library
                    .downloads_of(&title)
                    .map(|d| d.id.clone())
                    .collect();
                for id in ids {
                    self.apply_plan(&id);
                }
            }
            Command::SetOfflineMode(on) => {
                self.library.settings.offline_mode = on;
                self.dirty = true;
            }
            Command::SwitchProfile(id) => {
                let was_kids = self.library.is_kids_profile();
                self.leave_profile_for(&id)?;
                if self.library.switch_profile(&id) {
                    self.dirty = true;
                    self.apply_subtitle_style();
                    // Discover's rows differ for a Kids profile: load them again.
                    if was_kids != self.library.is_kids_profile() && !self.discover.loading {
                        self.discover = DiscoverView::default();
                        self.load_tmdb_shelves();
                    }
                    if !self.library.settings.iptv_sources.is_empty() {
                        self.load_iptv(false);
                    }
                }
            }
            Command::CreateProfile {
                name,
                kids_safe,
                avatar,
                pin,
            } => {
                let id = self.library.create_profile(&name, kids_safe);
                if let Some(avatar) = avatar
                    && let Some(profile) = self.library.profiles.iter_mut().find(|p| p.id == id)
                {
                    profile.avatar = avatar;
                }
                if pin.is_some() {
                    self.library.set_profile_pin(&id, pin.as_deref());
                }
                self.leave_profile_for(&id)?;
                self.library.switch_profile(&id);
                self.dirty = true;
                if !self.library.settings.iptv_sources.is_empty() {
                    self.load_iptv(false);
                }
            }
            Command::UpdateProfile {
                id,
                name,
                kids_safe,
                avatar,
            } => {
                if self.library.update_profile(&id, &name, kids_safe, avatar) {
                    self.dirty = true;
                }
            }
            Command::SetProfilePin { id, pin } => {
                if self.library.set_profile_pin(&id, pin.as_deref()) {
                    self.dirty = true;
                }
            }
            Command::DeleteProfile(id) => {
                if id == self.library.active_profile {
                    self.leave_profile_for(crate::library::profiles::DEFAULT_PROFILE_ID)?;
                }
                if self.library.delete_profile(&id) {
                    self.dirty = true;
                    if !self.library.settings.iptv_sources.is_empty() {
                        self.load_iptv(false);
                    }
                }
            }
            Command::Shuffle(title) => self.shuffle(&title).await?,
            Command::AddFolder(folder) => {
                let folders = &mut self.library.settings.folders;
                if !folders.iter().any(|f| f.path == folder.path) {
                    folders.push(folder);
                }
                self.dirty = true;
                self.scan_folders();
            }
            Command::RemoveFolder(path) => {
                self.library.settings.folders.retain(|f| f.path != path);
                self.dirty = true;
                self.scan_folders();
            }
            Command::ScanFolders => self.scan_folders(),
            Command::FixMatch {
                title,
                to,
                name,
                year,
            } => self.fix_match(&title, &to, &name, year),
            Command::ImportStremio { email, password } => {
                self.start_stremio_import(email, password);
            }
            Command::ImportStremioAddonsJson(json) => self.start_stremio_addons_json(json),
            Command::AddMediaServer {
                kind,
                url,
                username,
                password,
            } => self.add_media_server(kind, url, username, password),
            Command::RemoveMediaServer(id) => self.remove_media_server(&id),
            Command::SyncMediaServers => self.sync_media_servers(true),
            Command::StartPlexAuth => self.start_plex_auth(),
            Command::PollPlexAuth => self.poll_plex_auth(),
            Command::AddWebDavShare {
                name,
                url,
                username,
                password,
            } => self.add_webdav_share(&name, &url, &username, password),
            Command::RemoveWebDavShare(id) => self.remove_webdav_share(&id),
            Command::StartTraktAuth {
                client_id,
                client_secret,
            } => self.start_trakt_auth(&client_id, &client_secret),
            Command::PollTraktAuth => self.poll_trakt_auth(),
            Command::DisconnectTrakt => {
                self.library.settings.trakt = None;
                self.trakt_pending = None;
                self.tracker_status = None;
                self.dirty = true;
            }
            Command::StartSimklAuth { client_id } => self.start_simkl_auth(&client_id),
            Command::PollSimklAuth => self.poll_simkl_auth(),
            Command::DisconnectSimkl => {
                self.library.settings.simkl = None;
                self.simkl_pending = None;
                self.tracker_status = None;
                self.dirty = true;
            }
            Command::ExportBackup {
                path,
                include_secrets,
            } => self.export_backup(path, include_secrets),
            Command::ImportBackup(path) => self.import_backup(path),
            Command::CloudSyncPush {
                passphrase,
                gist_token,
                gist_id,
            } => self.cloud_sync_push(passphrase, gist_token, gist_id),
            Command::CloudSyncPull {
                passphrase,
                gist_token,
                gist_id,
            } => self.cloud_sync_pull(passphrase, gist_token, gist_id),
            Command::StartLanSync => self.start_lan_sync(),
            Command::StopLanSync => self.stop_lan_sync(),
            Command::TestNotification => crate::notify::send(
                "Notifications are on",
                "Sajilo will tell you about new episodes, finished downloads and reminders.",
            ),
            Command::PairLanSync { addr, pin } => self.pair_lan_sync(addr, pin),
            Command::SyncTrackers => self.sync_trackers(),
            Command::StartAniListAuth { client_id } => self.start_anilist_auth(&client_id),
            Command::FinishAniListAuth { pasted } => self.finish_anilist_auth(&pasted),
            Command::DisconnectAniList => self.disconnect_anime(true),
            Command::StartMalAuth { client_id } => self.start_mal_auth(&client_id),
            Command::FinishMalAuth { pasted } => self.finish_mal_auth(&pasted),
            Command::DisconnectMal => self.disconnect_anime(false),
            Command::SetTitleAudio { title, language } => {
                self.set_title_audio(&title, language.as_deref());
            }
            Command::FindAudio { title, key } => self.find_audio(title, key),
            Command::PlayFile { title, key } => self.play_file(&title, &key)?,
            Command::StopShuffle => self.shuffling = None,
            Command::HideFromContinue(id) => {
                if let Some(title) = self.library.title_mut(&id) {
                    title.continue_hidden_at = now_secs().max(title.last_watched_at);
                    self.dirty = true;
                }
            }
            Command::SetIntroMarker { title, intro } => {
                if let Some(title) = self.library.title_mut(&title) {
                    title.intro_marker = intro;
                    self.dirty = true;
                }
            }
            Command::SetPrivateSession(on) => match (on, self.private.take()) {
                (true, None) => {
                    // What moved so far belongs to the viewer, not the session.
                    self.end_sittings(true);
                    self.write_journal();
                    self.private = Some(self.library.watch_history());
                }
                (false, Some(saved)) => {
                    self.library.restore_watch_history(&saved);
                    self.dirty = true;
                }
                (_, kept) => self.private = kept,
            },
            Command::SetVideoWatched {
                title,
                video_key,
                watched,
            } => {
                if video_key.is_none() {
                    self.remember_places(&title, watched);
                }
                self.set_video_watched(&title, video_key.as_deref(), watched);
            }
            Command::RemoveTitle {
                title,
                delete_files,
            } => self.remove_title_soon(&title, delete_files).await?,
            Command::SetTitleList { title, list, on } => self.set_title_list(&title, list, on),
            Command::OpenTitle(card) => self.open_title(&card),
            Command::PlayStream { request, candidate } => {
                self.last_error = None;
                if self.kids_blocked(&request.title) {
                    self.last_error = Some(KIDS_BLOCKED.to_owned());
                    return Ok(());
                }
                self.clear_prewarms();
                self.play_stream(*request, *candidate).await?;
            }
            Command::BlockStream { request, candidate } => {
                self.block_stream(&request, &candidate, "Blocked by you", None);
            }
            Command::Unblock { title, key } => self.unblock_stream(&title, &key),
            Command::DismissNotice => {
                self.notice = None;
                self.finish_removal().await?;
            }
            Command::UndoLast => self.undo_last(),
            Command::NotInterested(card) => self.not_interested(&card),
            Command::ForgetNotInterested => {
                let profile = self.library.active_profile.clone();
                self.library
                    .settings
                    .not_interested
                    .retain(|n| n.profile != profile);
                self.dirty = true;
            }
            Command::SaveForLater(card) => self.save_for_later(&card),
            Command::LookAhead(card) => self.look_ahead(&card),
            Command::SetSubtitleStyle { title, style } => {
                match title {
                    Some(id) => {
                        if let Some(t) = self.library.title_mut(&id) {
                            t.subtitle_style = style;
                        }
                    }
                    None => self.library.settings.subtitle_style = style.unwrap_or_default(),
                }
                self.dirty = true;
                self.apply_subtitle_style();
            }
            Command::SetLook { title, look } => {
                match title {
                    Some(id) => {
                        if let Some(t) = self.library.title_mut(&id) {
                            t.look = look;
                        }
                    }
                    None => look.unwrap_or_default().apply(&mut self.library.settings),
                }
                self.dirty = true;
                self.apply_look();
            }
            Command::InstallAddon { url, allow_local } => match crate::addon::manifest_url(&url) {
                Ok(url) => {
                    self.addon_install += 1;
                    self.addon_message = None;
                    self.fetch_manifest(url, allow_local, None);
                }
                Err(why) => self.addon_message = Some((false, why)),
            },
            Command::UpdateAddon(id) => {
                if let Some(addon) = self.addons.get(&id) {
                    let (url, allow_local) = (addon.manifest_url.clone(), addon.allow_local);
                    self.addon_busy.push(id.clone());
                    self.fetch_manifest(url, allow_local, Some(id));
                }
            }
            Command::RemoveAddon(id) => {
                if self.addons.remove(&id) {
                    self.addon_tests.remove(&id);
                    self.addon_shelves.clear();
                    self.save_addons();
                }
            }
            Command::Review(period) => {
                self.review = crate::review::of(
                    &self.library,
                    period,
                    crate::calendar::today(),
                    crate::calendar::local_day_and_hour,
                )
                .into();
            }
            Command::LoadIptv { refresh } => self.load_iptv(refresh),
            Command::ProbeIptv(ids) => self.probe_iptv(&ids),
            Command::PlayChannel(id) => self.play_channel(&id)?,
            Command::ToggleFavoriteChannel(id) => self.toggle_favorite_channel(&id),
            Command::ClearIptvOffline => self.clear_iptv_offline(),
            Command::DiscoverCastDevices => self.discover_cast_devices().await?,
            Command::OpenPhoneLibrary => self.open_phone_library().await?,
            Command::SetHomeSharing {
                enabled,
                guest,
                name,
                ask_new_devices,
            } => {
                self.set_home_sharing(enabled, guest, name, ask_new_devices)
                    .await?;
            }
            Command::AnswerDevice { id, allow } => self.answer_device(&id, allow),
            Command::ForgetDevices => self.forget_devices(),
            Command::StartParty(key) => self.start_party(&key),
            Command::SteerParty { id, paused } => self.steer_party(&id, paused),
            Command::EndParty(id) => self.end_party(&id),
            Command::WatchPartyHere(id) => self.watch_party_here(&id),
            Command::StopPartyHere => self.stop_party_here(),
            Command::JudgeDevice { id, verdict } => self.judge_device(&id, verdict),
            Command::SetGuestAccess(access) => self.set_guest_access(access),
            Command::SetProfileSharing {
                id,
                hidden,
                access,
                browse,
            } => {
                self.set_profile_sharing(&id, hidden, access, browse);
            }
            Command::SignOutDevice(id) => self.sign_out_device(&id),
            Command::CastToDevice(udn) => self.cast_to_device(&udn).await?,
            Command::CastControl(action) => self.cast_control(action),
            Command::StopCast => self.stop_cast_and_resume_local().await?,
            Command::WatchHereToo => self.watch_here_too(),
            Command::ChoosePace(choice) => self.choose_pace(choice),
            Command::RefreshNetworkInterfaces => self.refresh_network_interfaces(),
            Command::CheckIpLeak => self.start_ip_leak_check(),
            Command::SyncSubtitles => self.start_subsync(),
            Command::DownloadWhisperModel(model) => self.download_whisper_model(model),
            Command::DeleteWhisperModel(model) => self.delete_whisper_model(model),
            Command::MakeSubtitles(output) => self.make_subtitles(output),
            Command::SetLearning(learning) => {
                self.library.settings.learning = learning;
                self.dirty = true;
            }
            Command::LookUpWord {
                word,
                line,
                language,
            } => self.look_up_word(word, line, language),
            Command::CloseLookup => self.close_lookup(),
            Command::KeepWord => self.keep_word(),
            Command::ForgetWord(word) => self.forget_word(&word),
            Command::SetShaderPreset(preset) => {
                self.library.settings.shader_preset = preset;
                self.dirty = true;
                self.apply_look();
            }
            Command::SetSmoothMotion {
                enabled,
                interpolation,
            } => {
                self.library.settings.smooth_motion = enabled;
                self.library.settings.smooth_motion_interpolation = interpolation;
                self.dirty = true;
                self.apply_look();
            }
            Command::SetAddonEnabled { id, enabled } => {
                if let Some(addon) = self.addons.get_mut(&id) {
                    addon.enabled = enabled;
                    self.addon_shelves.clear();
                    self.save_addons();
                }
            }
            Command::TestAddon(id) => {
                if let Some(addon) = self.addons.get(&id).cloned() {
                    self.addon_busy.push(id.clone());
                    let tx = self.catalog_tx.clone();
                    tokio::spawn(async move {
                        let result = test_addon(&addon).await;
                        let _closed_receiver_is_fine =
                            tx.send(CatalogReply::AddonTested(id, result)).await;
                    });
                }
            }
            Command::SearchSubtitles(mut query) => {
                self.know_what_plays(&mut query);
                let key = self
                    .library
                    .settings
                    .opensubtitles_api_key
                    .trim()
                    .to_owned();
                let subdl_key = self.library.settings.subdl_api_key.trim().to_owned();
                self.subtitle_search = SubtitleSearchView::default();
                // Add-ons that serve subtitles for what is playing are asked too.
                let addon_ask = self.playing_video().map(|(kind, video_id)| {
                    let addons: Vec<subtitles::AddonSource> = self
                        .addons
                        .serving("subtitles", kind.stremio(), &video_id)
                        .map(|a| subtitles::AddonSource {
                            name: a.manifest.name.clone(),
                            base: a.base(),
                            allow_local: a.allow_local,
                        })
                        .collect();
                    (kind, video_id, addons)
                });
                let has_addons = addon_ask.as_ref().is_some_and(|(_, _, a)| !a.is_empty());
                if key.is_empty() && subdl_key.is_empty() && !has_addons {
                    self.subtitle_search.error = Some(
                        "Add a free OpenSubtitles or SubDL API key in Settings, or install a subtitles add-on, to search subtitles."
                            .to_owned(),
                    );
                    return Ok(());
                }
                self.subtitle_search.loading = true;
                let tx = self.catalog_tx.clone();
                tokio::spawn(async move {
                    let online = async {
                        if key.is_empty() {
                            Ok(Vec::new())
                        } else {
                            auto_subtitles::search_by_id_then_words(&key, &query).await
                        }
                    };
                    let subdl = async {
                        if subdl_key.is_empty() {
                            Ok(Vec::new())
                        } else {
                            subtitles::search_subdl(&subdl_key, &query).await
                        }
                    };
                    let from_addons = async {
                        match addon_ask {
                            Some((kind, video_id, addons)) if !addons.is_empty() => {
                                subtitles::from_addons(
                                    addons,
                                    kind.stremio(),
                                    &video_id,
                                    &query.languages,
                                )
                                .await
                            }
                            _ => Vec::new(),
                        }
                    };
                    let (online, subdl, from_addons) = tokio::join!(online, subdl, from_addons);
                    let mut combined = Vec::new();
                    let mut err = None;
                    match online {
                        Ok(hits) => combined.extend(hits),
                        Err(e) => err = Some(e),
                    }
                    match subdl {
                        Ok(hits) => combined.extend(hits),
                        Err(e) => {
                            if err.is_none() {
                                err = Some(e);
                            }
                        }
                    }
                    combined.extend(from_addons);
                    let found = if combined.is_empty()
                        && let Some(e) = err
                    {
                        Err(e)
                    } else {
                        Ok(combined)
                    };
                    let _closed_receiver_is_fine =
                        tx.send(CatalogReply::SubtitleSearch(found)).await;
                });
            }
            Command::DownloadSubtitle(hit) => {
                let key = self
                    .library
                    .settings
                    .opensubtitles_api_key
                    .trim()
                    .to_owned();
                self.subtitle_search.loading = true;
                self.subtitle_search.error = None;
                let allow_local = hit.url.is_some()
                    && self
                        .addons
                        .addons
                        .iter()
                        .any(|a| a.allow_local && a.manifest.name == hit.source);
                let (tx, dir) = (self.catalog_tx.clone(), self.subtitles_dir.clone());
                tokio::spawn(async move {
                    let saved = match &hit.url {
                        Some(_) if hit.source == "SubDL" => subtitles::download_url(&hit, &dir)
                            .await
                            .map(|path| path.to_string_lossy().into_owned()),
                        // An add-on's subtitle, once its link is known to point
                        // somewhere allowed. When it can't be saved, mpv opens the
                        // link itself.
                        Some(url) => match reqwest::Url::parse(url) {
                            Ok(parsed) => {
                                match crate::indexer::guard::check(&parsed, allow_local).await {
                                    Ok(_) => {
                                        Ok(subtitles::download_url(&hit, &dir).await.map_or_else(
                                            |_| url.clone(),
                                            |path| path.to_string_lossy().into_owned(),
                                        ))
                                    }
                                    Err(e) => Err(anyhow::anyhow!("won't open that subtitle: {e}")),
                                }
                            }
                            Err(_) => Err(anyhow::anyhow!("the subtitle's link isn't valid")),
                        },
                        None => subtitles::download(&key, &hit, &dir)
                            .await
                            .map(|path| path.to_string_lossy().into_owned()),
                    };
                    let _closed_receiver_is_fine = tx
                        .send(CatalogReply::SubtitleDownload(hit.file_id, saved))
                        .await;
                });
            }
            Command::ClearWatchCache => {
                self.clean_cache_to(0).await?;
            }
            Command::LoadDiscover => {
                self.load_addon_shelves();
                self.load_tmdb_shelves();
            }
        }
        Ok(())
    }

    fn handle_title_search_reply(&mut self, query: &str, found: crate::discovery::Found) {
        if found.results.is_empty() && !found.failures.is_empty() {
            self.auto_offline = true;
        } else if !found.results.is_empty() {
            self.auto_offline = false;
        }
        if query == self.title_search.query {
            self.title_search.loading = false;
            self.title_search.results = found.results;
            self.title_search.failures = found.failures;
            self.title_search.people = found.people;
        }
    }

    /// Subtitle search results came in.
    fn on_subtitle_results(&mut self, found: anyhow::Result<Vec<crate::subtitles::SubtitleHit>>) {
        self.subtitle_search.loading = false;
        match found {
            Ok(results) if results.is_empty() => {
                self.subtitle_search.error = Some(
                    "No subtitles found. Try a shorter search or another language.".to_owned(),
                );
            }
            Ok(results) => self.subtitle_search.results = results,
            Err(e) => self.subtitle_search.error = Some(crate::plain::why(&e)),
        }
    }

    /// A subtitle the viewer picked from a search finished downloading: hands it
    /// to the player.
    fn on_subtitle_downloaded(&mut self, file_id: i64, saved: anyhow::Result<String>) {
        self.subtitle_search.loading = false;
        let language = self
            .subtitle_search
            .results
            .iter()
            .find(|hit| hit.file_id == file_id)
            .map(|hit| hit.language.clone())
            .unwrap_or_default();
        let added = saved.and_then(|path| {
            self.player.as_ref().map_or_else(
                || Err(anyhow::anyhow!("the video player isn't running")),
                |player| player.add_subtitle(&path),
            )?;
            self.keep_subtitles(&path, &language);
            Ok(())
        });
        match added {
            Ok(()) => self.subtitle_search.added = Some(file_id),
            Err(e) => self.subtitle_search.error = Some(crate::plain::why(&e)),
        }
    }

    /// Puts `settings` in place and has everything they touch follow.
    async fn use_settings(&mut self, settings: crate::library::Settings) -> anyhow::Result<()> {
        let before = std::mem::replace(&mut self.library.settings, settings);
        let now = &self.library.settings;
        let key_changed = now.tmdb_api_key != before.tmdb_api_key;
        let debrid_changed = now.debrid_service != before.debrid_service
            || now.debrid_token != before.debrid_token
            || now.debrid_accounts != before.debrid_accounts;
        let vpn_changed = now.vpn_interface != before.vpn_interface;
        let restyle = now.subtitle_style != before.subtitle_style;
        let video_changed = crate::library::look::Look::of(now)
            != crate::library::look::Look::of(&before)
            || now.anime_upscale != before.anime_upscale;
        if restyle {
            self.apply_subtitle_style();
        }
        if video_changed {
            self.apply_look();
        }
        if key_changed {
            self.discover = DiscoverView::default();
            self.meta_requested.clear();
            let ids: Vec<String> = self.loaded.keys().cloned().collect();
            for id in ids {
                self.request_metadata(&id);
            }
        }
        if debrid_changed {
            self.check_debrid_account();
        }
        if vpn_changed {
            let iface = self
                .library
                .settings
                .vpn_interface
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            self.poll_vpn_now(iface);
        }
        self.dirty = true;
        self.load_guide();
        self.sync_server().await;
        self.apply_all_plans();
        Ok(())
    }

    async fn handle_catalog(&mut self, reply: CatalogReply) -> anyhow::Result<()> {
        match reply {
            CatalogReply::AddonManifest {
                url,
                allow_local,
                updating,
                result,
            } => {
                self.addon_finished_manifest(url, allow_local, updating, result);
            }
            CatalogReply::Streams(title_id, video_key, search, found) => {
                return self
                    .streams_found(&title_id, &video_key, search, found)
                    .await;
            }
            CatalogReply::Titles(query, found) => {
                self.handle_title_search_reply(&query, found);
            }
            CatalogReply::TitleDetails(id, found) => {
                self.title_details(&id, found);
            }
            CatalogReply::Genre(name, found) => {
                self.genre_found(&name, found);
            }
            CatalogReply::AirTimes(id, stamps) => self.air_times_found(&id, &stamps),
            CatalogReply::FollowRefresh(id, found) => {
                self.follow_refreshed(&id, found);
            }
            CatalogReply::AddonShelves(rows) => {
                self.addon_shelves_loading = false;
                self.addon_shelves = rows;
            }
            CatalogReply::StreamLink(target, resolved) => {
                return self.stream_link(*target, resolved).await;
            }
            CatalogReply::BingeStreams(target, found) => {
                return self.binge_found(*target, found).await;
            }
            CatalogReply::AddonTested(id, result) => {
                self.addon_busy.retain(|b| *b != id);
                self.addon_tests.insert(id, result);
            }
            CatalogReply::StremioImport(result) => {
                self.finish_stremio_import(result);
            }
            CatalogReply::MediaServerSync(result) => {
                self.finish_media_server_sync(result);
            }
            CatalogReply::PlexPin(result) => {
                self.finish_plex_pin(result);
            }
            CatalogReply::PlexAuthed(result) => {
                self.finish_plex_authed(result);
            }
            CatalogReply::Tracker(reply) => {
                self.handle_tracker_reply(reply);
            }
            CatalogReply::Anime(reply) => {
                self.handle_anime_reply(reply);
            }
            CatalogReply::Audio(title, key, languages) => {
                self.on_audio_read(title, key, languages);
            }
            CatalogReply::Whisper(reply) => {
                self.handle_whisper_reply(reply);
            }
            CatalogReply::Word(word, line, found) => {
                self.on_word(&word, &line, found);
            }
            CatalogReply::MdblistRatings(id, ratings) => {
                self.mdblist_cache.insert(
                    id,
                    crate::mdblist::MdblistCacheEntry {
                        ratings,
                        fetched_at: now_secs(),
                    },
                );
            }
            CatalogReply::MdblistLists(rows) => {
                self.addon_shelves.extend(rows);
            }
            CatalogReply::BackupSync(reply) => {
                return self.handle_backup_reply(*reply).await;
            }
            rest => return self.handle_catalog_rest(rest).await,
        }
        Ok(())
    }

    async fn handle_catalog_rest(&mut self, reply: CatalogReply) -> anyhow::Result<()> {
        match reply {
            CatalogReply::VpnStatus(up) => self.on_vpn_status(up).await,
            CatalogReply::VpnInterfaces(list) => self.vpn_interfaces = list,
            CatalogReply::Logo(id, url) => self.logo_found(&id, url),
            CatalogReply::Because(rows) => self.show_because(rows),
            CatalogReply::Ahead(title) => self.keep_details(*title),
            CatalogReply::IpCheck(result) => {
                self.ip_check = match result {
                    Ok(res) => crate::vpn::IpCheckStatus::Done(res),
                    Err(err) => crate::vpn::IpCheckStatus::Error(err),
                };
            }
            CatalogReply::SoundOutput(name) => self.on_output(name),
            CatalogReply::FreeSpace(free) => {
                self.checking_space = false;
                self.free_space = free;
            }
            CatalogReply::Picked(picked) => return self.on_picked(picked).await,
            CatalogReply::MeteredStatus(metered) => {
                self.metered_connection = metered;
            }
            CatalogReply::SubSync(result) => self.on_subsync_reply(result),
            CatalogReply::TmdbShelves(Ok(shelves)) => {
                self.discover.loading = false;
                self.discover.shelves = shelves;
            }
            CatalogReply::TmdbShelves(Err(e)) => {
                self.discover.loading = false;
                self.discover.error = Some(format!(
                    "Couldn't load titles from TMDB: {}",
                    crate::plain::cause(&e)
                ));
            }
            CatalogReply::SubtitleSearch(found) => self.on_subtitle_results(found),
            CatalogReply::AutoSubtitle(token, found) => self.auto_subtitle_found(&token, found),
            CatalogReply::SkipSegments(title, key, found) => {
                self.on_skip_segments(&title, key, found);
            }
            CatalogReply::IptvLoaded(catalog, errors) => self.on_iptv_loaded(catalog, errors),
            CatalogReply::IptvGuide(guide, errors) => self.on_iptv_guide(guide, errors),
            reply @ (CatalogReply::RaceHandle { .. }
            | CatalogReply::Debrid { .. }
            | CatalogReply::DebridAccount { .. }) => self.on_race_reply(reply).await?,
            CatalogReply::Scanned(scanned) => self.on_scanned(scanned),
            CatalogReply::LocalMetadata(reply) => self.on_local_metadata(*reply),
            CatalogReply::PrewarmStreams {
                title_id,
                video_key,
                found,
            } => {
                let wanted =
                    self.streams.title_id == title_id && self.streams.video_key == video_key;
                if wanted && let Some(search) = self.warm_search.take() {
                    return self
                        .streams_found(&title_id, &video_key, search, found)
                        .await;
                }
                self.on_prewarm_streams(&title_id, &video_key, found);
            }
            CatalogReply::PrewarmHandle {
                title_id,
                index,
                result,
            } => self.on_prewarm_handle(&title_id, index, result),
            CatalogReply::IptvProbed(results) => self.on_iptv_probed(results),
            CatalogReply::Cast(reply) => self.on_cast_reply(reply),
            CatalogReply::SubtitleDownload(file_id, saved) => {
                self.on_subtitle_downloaded(file_id, saved);
            }
            // Handled above, or a search that is no longer current.
            CatalogReply::AddonManifest { .. }
            | CatalogReply::AddonTested(..)
            | CatalogReply::StremioImport(..)
            | CatalogReply::MediaServerSync(..)
            | CatalogReply::PlexPin(..)
            | CatalogReply::PlexAuthed(..)
            | CatalogReply::Tracker(..)
            | CatalogReply::Anime(..)
            | CatalogReply::Audio(..)
            | CatalogReply::Whisper(..)
            | CatalogReply::Word(..)
            | CatalogReply::MdblistRatings(..)
            | CatalogReply::MdblistLists(..)
            | CatalogReply::BackupSync(..)
            | CatalogReply::Streams(..)
            | CatalogReply::Titles(..)
            | CatalogReply::TitleDetails(..)
            | CatalogReply::Genre(..)
            | CatalogReply::FollowRefresh(..)
            | CatalogReply::AirTimes(..)
            | CatalogReply::AddonShelves(..)
            | CatalogReply::StreamLink(..)
            | CatalogReply::BingeStreams(..) => {}
        }
        Ok(())
    }

    async fn on_tick(&mut self) -> anyhow::Result<()> {
        {
            let _step = slow::Step::named("tick: swarms");
            self.sample_swarms();
        }
        self.check_live_timeout();
        self.poll_cast_position();
        self.tick_trackers();
        self.tick_servers();
        self.tick_home();
        self.follow_party();
        slow::watch("tick: prewarms", self.tick_prewarms()).await;
        slow::watch("tick: undo", self.tick_undo()).await?;
        Box::pin(slow::watch("tick: failover", self.check_failover())).await?;
        self.check_direct().await?;
        self.update_pace().await?;
        self.check_standby();
        self.warm_next_episode();
        self.check_follows();
        self.rescan_when_due();
        self.maybe_poll_vpn();
        self.maybe_check_metered();
        self.ask_output(false);
        self.update_prefetch_yield();
        self.update_comes_first();
        // One torrent that can't be planned mustn't hold up the rest of the tick.
        slow::watch("tick: revive", self.revive_failed(false)).await;
        // A finished torrent has nothing to choose until something is watched or
        // changed, and that plans it at once.
        let due = self
            .planned_at
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(10));
        if due || self.busy() {
            let _step = slow::Step::named("tick: plans");
            self.apply_all_plans();
        }
        self.check_free_space();
        if self.last_cleanup.elapsed() >= Duration::from_secs(60) {
            self.last_cleanup = Instant::now();
            self.load_guide();
            self.end_sittings(false);
            self.check_offline_expiry();
            if self.library.drop_expired_blocks(now_secs()) {
                self.dirty = true;
            }
            self.check_reminders();
            self.clean_cache().await?;
        }
        if self
            .save_task
            .as_ref()
            .is_some_and(tokio::task::JoinHandle::is_finished)
            && let Some(task) = self.save_task.take()
        {
            self.record_save_result(task.await);
        }
        self.write_places();
        if self.dirty
            && self.save_task.is_none()
            && self.last_save.elapsed() >= Duration::from_secs(2)
        {
            self.save();
        }
        self.publish();
        Ok(())
    }

    /// A Kids profile is on and `title` isn't rated (or, unrated, a genre)
    /// for children. The library's copy wins: it has the freshest details.
    fn kids_blocked(&self, title: &crate::library::Title) -> bool {
        if !self.library.is_kids_profile() {
            return false;
        }
        let title = self.library.title(&title.id).unwrap_or(title);
        !title
            .metadata
            .as_ref()
            .is_some_and(|m| metadata::kids_allowed(m.certification.as_deref(), &m.genres))
    }

    fn record_save_result(&mut self, result: Result<anyhow::Result<()>, tokio::task::JoinError>) {
        match result {
            Ok(Ok(())) => {
                // Left alone in a private session, whose places it must not hold.
                if self.private.is_none()
                    && let Err(e) = self.journal.saved(&self.library)
                {
                    tracing::warn!(error = format!("{e:#}"), "tidying saved places");
                }
            }
            Ok(Err(e)) => {
                self.last_error = Some(format!("couldn't save library: {}", crate::plain::why(&e)));
            }
            Err(e) => self.last_error = Some(format!("library save task failed: {e}")),
        }
    }

    /// Adds where videos are to the journal every few seconds, and has the whole
    /// library saved now and then so the journal stays short.
    fn write_places(&mut self) {
        const EVERY: Duration = Duration::from_secs(4);
        const SAVE_ALL: Duration = Duration::from_secs(300);
        if self.journal_written.elapsed() >= EVERY {
            self.journal_written = Instant::now();
            self.write_journal();
        }
        // Lines that couldn't be written: the whole library then keeps them.
        if self.journal.take_failure()
            || (self.journal.ahead() && self.last_save.elapsed() >= SAVE_ALL)
        {
            self.dirty = true;
        }
    }

    fn write_journal(&mut self) {
        // A private session leaves no places behind.
        if self.private.is_none()
            && let Err(e) = self.journal.write(&self.library)
        {
            tracing::warn!(error = format!("{e:#}"), "writing places");
            self.dirty = true;
        }
    }

    /// The active profile's place in a video moved.
    fn note_place(&mut self, title: String, key: String, secs: f64) {
        if self.private.is_none() {
            let profile = self.library.active_profile.clone();
            self.watching(&profile, &title, &key, secs);
            self.journal.moved(crate::library::journal::Video {
                profile,
                title,
                key,
            });
        }
    }

    /// As [`Self::note_place`], for a file of a download.
    fn note_download_place(&mut self, show: &str, file: usize, secs: f64) {
        let video = self
            .library
            .download(show)
            .map(|d| (d.title_id.clone(), d.video_key(file)));
        if let Some((title, key)) = video {
            self.note_place(title, key, secs);
        }
    }

    /// The library as it is saved: without a private session's watching.
    fn library_to_save(&self) -> Library {
        let mut library = self.library.clone();
        if let Some(saved) = &self.private {
            library.restore_watch_history(saved);
        }
        library
    }

    fn save(&mut self) {
        if self.save_task.is_some() {
            return;
        }
        let library = self.library_to_save();
        let path = self.library_path.clone();
        self.dirty = false;
        self.built.library_saved = true;
        self.journal.saving();
        self.last_save = Instant::now();
        self.save_task = Some(tokio::task::spawn_blocking(move || library.save(&path)));
    }

    async fn flush_save(&mut self) {
        if let Some(task) = self.save_task.take() {
            self.record_save_result(task.await);
        }
        if self.dirty || self.journal.ahead() {
            let library = self.library_to_save();
            let path = self.library_path.clone();
            self.dirty = false;
            self.journal.saving();
            let result = tokio::task::spawn_blocking(move || library.save(&path)).await;
            self.record_save_result(result);
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a 0–1 fraction for display"
)]
pub(crate) fn ratio(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64).clamp(0.0, 1.0) as f32
    }
}

/// Keeps long magnet links readable in messages.
fn shorten(source: &str) -> String {
    if let Some(name) = source
        .split(['?', '&'])
        .find_map(|part| part.strip_prefix("dn="))
    {
        return name.replace(['+', '.'], " ");
    }
    if source.chars().count() > 60 {
        format!("{}…", source.chars().take(60).collect::<String>())
    } else {
        source.to_owned()
    }
}

/// TMDB names episodes it has no title for "Episode 7"; that adds nothing.
fn is_placeholder_name(name: &str) -> bool {
    name.strip_prefix("Episode ")
        .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
}

/// TMDB first when there is a key (retrying without the year, then adding episode
/// names for a series), falling back to the key-free sources.
async fn find_metadata(
    key: Option<&str>,
    title: &str,
    year: Option<u16>,
    kind: Kind,
    seasons: &[u32],
) -> anyhow::Result<Option<Metadata>> {
    if let Some(key) = key {
        let mut found = metadata::lookup(key, title, year, kind).await;
        if matches!(found, Ok(None)) && year.is_some() {
            found = metadata::lookup(key, title, None, kind).await;
        }
        match found {
            Ok(Some(mut meta)) => {
                if let Some(id) = meta.tmdb_id {
                    match metadata::lookup_imdb_id(key, kind, id).await {
                        Ok(imdb) => meta.imdb_id = imdb,
                        Err(e) => tracing::warn!(error = %e, "TMDB external ids"),
                    }
                }
                if let (Kind::Tv, Some(id)) = (kind, meta.tmdb_id) {
                    match metadata::lookup_episodes(key, id, seasons).await {
                        Ok(episodes) => meta.episodes = episodes,
                        Err(e) => tracing::warn!(error = %e, "TMDB episode names"),
                    }
                }
                return Ok(Some(meta));
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "TMDB lookup failed; trying TVmaze/Wikipedia"),
        }
    }
    metadata::lookup_free(title, year, kind).await
}

/// Checks that an add-on still answers: its manifest, then its first browsable
/// catalog if it has one.
async fn test_addon(addon: &crate::addon::store::InstalledAddon) -> Result<String, String> {
    let manifest = crate::addon::client::manifest(&addon.manifest_url, addon.allow_local)
        .await
        .map_err(|e| e.to_string())?;
    let resources = manifest.resource_names().join(", ");
    let Some(catalog) = manifest.catalogs.iter().find(|c| c.browsable()) else {
        return Ok(format!("Manifest OK · serves {resources}"));
    };
    let base = addon.base();
    let target = crate::addon::client::Target {
        base: &base,
        allow_local: addon.allow_local,
    };
    let titles = target
        .catalog(&catalog.kind, &catalog.id, &[])
        .await
        .map_err(|e| {
            format!(
                "manifest OK, but the “{}” catalog failed: {e}",
                catalog.name
            )
        })?;
    Ok(format!(
        "OK · serves {resources} · “{}” has {} titles",
        catalog.name,
        titles.len()
    ))
}

/// `4:2` → `S04E02`; `movie` → `the film`; anything else as is.
#[must_use]
pub fn episode_label(video_key: &str) -> String {
    crate::library::parse_episode_key(video_key).map_or_else(
        || {
            if video_key == crate::library::MOVIE_KEY {
                "the film".to_owned()
            } else {
                video_key.to_owned()
            }
        },
        |(season, episode)| format!("S{season:02}E{episode:02}"),
    )
}

/// Deletes a `.torrent` Sajilo saved in its data folder. One that is already gone
/// is fine; any other failure is logged, since the file is left behind.
/// The files removed from disk after watching, per download.
fn deleted_files(library: &Library) -> HashMap<String, std::collections::BTreeSet<usize>> {
    library
        .downloads
        .iter()
        .map(|d| (d.id.clone(), d.deleted.clone()))
        .collect()
}

impl Controller {
    fn start_stremio_import(&mut self, email: String, password: String) {
        if self.stremio_import.busy {
            return;
        }
        self.stremio_import = StremioImportView {
            busy: true,
            summary: None,
            error: None,
        };
        let tmdb_key =
            crate::metadata::tmdb_key(&self.library.settings.tmdb_api_key).unwrap_or_default();
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let result = crate::stremio_import::import_account(&email, &password, &tmdb_key).await;
            let _ = tx.send(CatalogReply::StremioImport(result)).await;
        });
    }

    fn start_stremio_addons_json(&mut self, json: String) {
        if self.stremio_import.busy {
            return;
        }
        self.stremio_import = StremioImportView {
            busy: true,
            summary: None,
            error: None,
        };
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let result = crate::stremio_import::import_addon_urls(&json).await;
            let _ = tx.send(CatalogReply::StremioImport(result)).await;
        });
    }

    fn finish_stremio_import(
        &mut self,
        result: anyhow::Result<crate::stremio_import::StremioImportResult>,
    ) {
        self.stremio_import.busy = false;
        match result {
            Ok(imported) => {
                let mut addons_added = 0usize;
                for addon in imported.addons {
                    let exists = self.addons.addons.iter().any(|a| {
                        a.manifest.id == addon.manifest.id || a.manifest_url == addon.manifest_url
                    });
                    if !exists {
                        self.addons.upsert(addon);
                        addons_added += 1;
                    }
                }
                if addons_added > 0 {
                    self.addon_shelves.clear();
                    self.save_addons();
                }

                let mut titles_added = 0usize;
                let mut progress_updated = 0usize;
                for item in imported.titles {
                    let (new, progressed) = merge_imported(&mut self.library, item);
                    titles_added += usize::from(new);
                    progress_updated += usize::from(progressed);
                }
                if titles_added > 0 || progress_updated > 0 {
                    self.dirty = true;
                }
                self.stremio_import.error = None;
                let mut summary = format!(
                    "Added {}, {} and progress for {}.",
                    count(addons_added, "add-on", "add-ons"),
                    count(titles_added, "title", "titles"),
                    count(progress_updated, "title", "titles"),
                );
                if !imported.skipped.is_empty() {
                    summary = format!(
                        "{summary} Couldn't read {}: {}.",
                        count(imported.skipped.len(), "add-on", "add-ons"),
                        imported.skipped.join(", ")
                    );
                }
                self.stremio_import.summary = Some(summary);
            }
            Err(err) => {
                self.stremio_import.summary = None;
                self.stremio_import.error = Some(crate::plain::why(&err));
            }
        }
    }
}

/// Merges a title from Stremio into the library, into the same title when it is
/// there under another id. Returns whether it is new, and whether it changed
/// what was watched.
fn merge_imported(
    library: &mut Library,
    item: crate::stremio_import::ImportedTitle,
) -> (bool, bool) {
    let known = library
        .titles
        .iter()
        .position(|t| t.id == item.id || (item.imdb_id.is_some() && t.imdb_id == item.imdb_id));
    let is_new = known.is_none();
    let index = known.unwrap_or_else(|| {
        library.titles.push(crate::library::Title {
            id: item.id,
            kind: item.kind,
            name: item.name.clone(),
            imdb_id: item.imdb_id,
            // Its page fills in the rest when it is opened.
            metadata: item.poster.map(|poster| crate::metadata::Metadata {
                title: item.name,
                poster_url: Some(poster),
                ..crate::metadata::Metadata::default()
            }),
            watchlist: item.in_library,
            added_at: crate::library::now_secs(),
            ..crate::library::Title::default()
        });
        library.titles.len() - 1
    });
    let title = &mut library.titles[index];
    let mut progressed = false;
    for (key, incoming) in item.progress {
        let before = title.progress.get(&key).cloned();
        title
            .progress
            .entry(key.clone())
            .and_modify(|p| p.merge(incoming.clone()))
            .or_insert(incoming);
        progressed |= title.progress.get(&key) != before.as_ref();
    }
    (is_new, progressed)
}

/// "1 add-on", "3 add-ons".
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The installed add-ons, or none when the list can't be read.
fn load_addons(path: &std::path::Path) -> crate::addon::store::AddonStore {
    crate::addon::store::AddonStore::load(path).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "couldn't read the add-on list; starting empty");
        crate::addon::store::AddonStore::default()
    })
}

async fn remove_saved_torrent(path: &str) {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(path, error = %e, "deleting a saved .torrent"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_temporary_torrents_from_kept_ones() {
        assert!(super::is_temp_torrent("race-00ff.torrent"));
        assert!(super::is_temp_torrent("prewarm-1.TORRENT"));
        assert!(super::is_temp_torrent("search-abc.torrent"));
        assert!(!super::is_temp_torrent("0123abcd.torrent"));
        assert!(!super::is_temp_torrent("race-notes.txt"));
    }

    #[test]
    fn an_import_joins_the_title_already_there() {
        use crate::library::{Progress, Title, TitleKind};
        let mut library = Library::default();
        library.titles.push(Title {
            id: "tmdb:tv:1".to_owned(),
            imdb_id: Some("tt1".to_owned()),
            ..Title::default()
        });
        let item = |id: &str, imdb: &str| crate::stremio_import::ImportedTitle {
            id: id.to_owned(),
            imdb_id: Some(imdb.to_owned()),
            kind: TitleKind::Series,
            name: "A series".to_owned(),
            poster: Some("https://img.example/p.jpg".to_owned()),
            progress: vec![(
                "1:1".to_owned(),
                Progress {
                    watched: true,
                    last_watched_at: 5,
                    ..Progress::default()
                },
            )],
            in_library: false,
        };
        assert_eq!(
            merge_imported(&mut library, item("tt1", "tt1")),
            (false, true)
        );
        assert_eq!(library.titles.len(), 1);
        assert_eq!(library.titles[0].progress.len(), 1);
        // Importing again changes nothing.
        assert_eq!(
            merge_imported(&mut library, item("tt1", "tt1")),
            (false, false)
        );
        assert_eq!(
            merge_imported(&mut library, item("tt2", "tt2")),
            (true, true)
        );
        let added = &library.titles[1];
        assert!(!added.watchlist);
        assert!(
            added
                .metadata
                .as_ref()
                .is_some_and(|m| m.poster_url.is_some())
        );
    }

    #[test]
    fn shorten_prefers_magnet_display_name() {
        assert_eq!(
            shorten("magnet:?xt=urn:btih:abc&dn=My.Show.S01&tr=x"),
            "My Show S01"
        );
        assert_eq!(shorten("/tmp/a.torrent"), "/tmp/a.torrent");
        assert!(shorten(&"x".repeat(100)).ends_with('…'));
    }
}
