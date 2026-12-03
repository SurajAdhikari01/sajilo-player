//! The app's brain: one async loop that owns the torrents, the player and the library.
//!
//! The window sends [`Command`]s and reads the latest [`Snapshot`]. After every
//! command, player event and once a second, the controller re-runs the
//! [`planner`](crate::planner) for each show, so the download window follows what is
//! being watched and finished episodes are cleaned up.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use tokio::sync::{mpsc, watch};

use crate::catalog::{self, CatalogItem, Shelf};
use crate::engine::{Engine, PieceMap, TorrentHandle};
use crate::episode::{SubtitleFile, VideoFile, match_subtitles};
use crate::indexer;
use crate::lab::{self, Measurement, PlayRecord, StrategySummary};
use crate::library::{Download, Library, Settings, now_secs, watch as titles};
use crate::metadata::{self, Kind, Metadata};
use crate::planner::{self, EpisodeState, Policy};
use crate::player::{Languages, Player, PlayerEvent};
use crate::stream_server;
use crate::subtitles::{self, SubtitleHit, SubtitleQuery};
use crate::title::parse_release_name;

/// A request from the window.
#[derive(Debug, Clone)]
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
    /// Add an Internet Archive item, optionally playing it once it is ready.
    AddFromCatalog {
        /// The item to add.
        item: CatalogItem,
        /// Start playing as soon as the torrent is loaded.
        play: bool,
    },
    /// The viewer is hovering an Archive item: fetch its torrent and start downloading
    /// its video in the background, without adding it to the library yet.
    Preload(CatalogItem),
    /// Load the Discover rows, if they are not loaded yet.
    LoadDiscover,
    /// Search the Internet Archive's open collections.
    SearchCatalog(String),
    /// Search the viewer's indexers.
    SearchIndexers {
        /// What to look for.
        query: String,
        /// What kind of release.
        category: indexer::Category,
        /// Results to skip: 0 for the first page.
        offset: u32,
    },
    /// Add a search result by its link (magnet or `.torrent` URL).
    AddFromIndexer {
        /// The result's link.
        link: String,
        /// Start playing its first video (the one picked, for several) once loaded.
        play: bool,
    },
    /// Search titles on TMDB and in add-on catalogs.
    SearchTitles(String),
    /// Protect a title's downloads from cleanup, or stop protecting them.
    SetKeepDownloaded {
        /// Title id.
        title: String,
        /// New value.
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
    /// Play one of the found streams.
    PlayStream {
        /// The film or episode.
        request: Box<StreamRequest>,
        /// The chosen stream.
        candidate: Box<crate::streams::Candidate>,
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
}

/// A torrent whose metadata is loaded, waiting for the viewer to pick its videos.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
#[derive(Debug, Clone, Copy, Default, PartialEq)]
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

/// State of the Discover page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoverView {
    /// A request is in flight.
    pub loading: bool,
    /// Themed rows shown before searching.
    pub shelves: Vec<Shelf>,
    /// Query of the last search, empty when not searching.
    pub query: String,
    /// Results of the last search.
    pub results: Vec<CatalogItem>,
    /// Problem talking to the Archive.
    pub error: Option<String>,
}

/// State of the Search page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchView {
    /// Query of the last search.
    pub query: String,
    /// Category of the last search.
    pub category: indexer::Category,
    /// Results skipped: where this page starts.
    pub offset: u32,
    /// Whether an indexer has results past this page.
    pub more: bool,
    /// A search is in flight.
    pub loading: bool,
    /// Results from every indexer, duplicates merged, by relevance.
    pub results: Vec<indexer::SearchResult>,
    /// Indexers that failed, with why.
    pub failures: Vec<(String, String)>,
    /// Number of indexers that answered.
    pub answered: usize,
    /// Links being fetched to be added.
    pub resolving: Vec<String>,
}

/// State of the title search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleSearchView {
    /// Query of the last search.
    pub query: String,
    /// A search is in flight.
    pub loading: bool,
    /// Titles found.
    pub results: Vec<crate::discovery::TitleCard>,
    /// Sources that failed, with why.
    pub failures: Vec<(String, String)>,
}

/// The title page being shown.
#[derive(Debug, Clone, Default, PartialEq)]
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
}

/// A film or episode to find streams for.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamRequest {
    /// The title: added to the library when something is played, if it isn't yet.
    pub title: crate::library::Title,
    /// `movie`, or `season:episode` such as `4:2`.
    pub video_key: String,
}

/// State of the stream picker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
}

/// A stream being added: which title and episode it is for.
#[derive(Debug, Clone)]
struct StreamTarget {
    title: crate::library::Title,
    video_key: String,
    file_idx: Option<usize>,
}

/// An installed add-on as the window shows it. The manifest URL isn't included:
/// it can hold the add-on's settings and tokens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
}

/// State of the add-on list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerStatus {
    /// The URL it serves, while running.
    pub listening: Option<String>,
    /// Why it couldn't start.
    pub error: Option<String>,
}

/// State of the Lab page.
#[derive(Debug, Clone, Default, PartialEq)]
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
#[derive(Debug, Clone, PartialEq)]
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
}

/// How one show looks right now.
#[derive(Debug, Clone, PartialEq)]
pub struct ShowView {
    /// Show id (info hash).
    pub id: String,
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
    pub history: Vec<SwarmSample>,
    /// Torrent error, if any.
    pub error: Option<String>,
    /// Episodes in watch order.
    pub episodes: Vec<EpisodeView>,
    /// This show's own download-ahead count, if it overrides Settings.
    pub lookahead: Option<usize>,
}

/// The viewer's own title lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleList {
    /// To watch later.
    Watchlist,
    /// Loved.
    Favorites,
}

/// One film or episode of a library title, for Home rows.
#[derive(Debug, Clone, Default, PartialEq)]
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
#[derive(Debug, Clone, Default, PartialEq)]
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
    /// On the Watchlist.
    pub watchlist: bool,
    /// One of the Favorites.
    pub favorite: bool,
    /// Its newest download, whose page plays from disk.
    pub download: Option<String>,
    /// Bytes its downloads take on disk.
    pub bytes_on_disk: u64,
    /// What to resume or play next.
    pub up_next: Option<VideoRef>,
    /// Videos watched, of `total`.
    pub watched: usize,
    /// Videos known.
    pub total: usize,
}

/// Everything the window draws.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// Titles in the library.
    pub titles: Vec<TitleView>,
    /// Shows in the library.
    pub shows: Vec<ShowView>,
    /// Links still being resolved into torrents.
    pub adding: Vec<String>,
    /// Current settings.
    pub settings: Settings,
    /// Whether the video player started; when false, `last_error` says why.
    pub player_ready: bool,
    /// The show id and file id playing now.
    pub now_playing: Option<(String, usize)>,
    /// Most recent problem to show the viewer.
    pub last_error: Option<String>,
    /// Set once startup has finished.
    pub ready: bool,
    /// Internet Archive browsing.
    pub discover: DiscoverView,
    /// Indexer search.
    pub search: SearchView,
    /// Sajilo's own Torznab API.
    pub server: ServerStatus,
    /// Installed Stremio add-ons.
    pub addons: AddonsView,
    /// The stream picker.
    pub streams: StreamsView,
    /// Title search.
    pub title_search: TitleSearchView,
    /// The open title page.
    pub detail: DetailView,
    /// Rows from add-on catalogs, for Discover.
    pub addon_shelves: Vec<(String, Vec<crate::discovery::TitleCard>)>,
    /// Title id and video key of a direct (HTTP) stream playing now.
    pub now_playing_direct: Option<(String, String)>,
    /// Prefetch experiment results.
    pub lab: LabView,
    /// Subtitle search results.
    pub subtitle_search: SubtitleSearchView,
    /// Torrents waiting for the viewer to choose which videos to add.
    pub choosing: Vec<FileChoice>,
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
    Streams(String, String, crate::streams::Found),
    Titles(String, crate::discovery::Found),
    TitleDetails(String, anyhow::Result<crate::library::Title>),
    AddonShelves(Vec<(String, Vec<crate::discovery::TitleCard>)>),
    StreamLink(Box<StreamTarget>, anyhow::Result<indexer::Resolved>),
    Indexers(String, u32, indexer::aggregate::Combined),
    Resolved(String, bool, anyhow::Result<indexer::Resolved>),
    Shelves(anyhow::Result<Vec<Shelf>>),
    Search(String, anyhow::Result<Vec<CatalogItem>>),
    SubtitleSearch(anyhow::Result<Vec<SubtitleHit>>),
    /// A subtitle ready to load: a saved file's path or a checked link.
    SubtitleDownload(i64, anyhow::Result<String>),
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
    snapshot: watch::Sender<Snapshot>,
    player: Result<Player, String>,
    player_rx: mpsc::Receiver<PlayerEvent>,
) -> anyhow::Result<()> {
    let library_path = data_dir.join("library.json");
    let loaded = Library::load(&library_path)?;
    if let Some(report) = &loaded.migrated {
        tracing::info!("library migrated to version 2:\n{report}");
    }
    let library = loaded.library;
    let engine = Engine::start(library.settings.download_dir.clone()).await?;
    let stream_addr = stream_server::start(engine.clone()).await?;
    let (added_tx, added_rx) = mpsc::channel(16);
    let (meta_tx, meta_rx) = mpsc::channel(16);
    let (catalog_tx, catalog_rx) = mpsc::channel(8);
    let lab_path = data_dir.join("lab").join("plays.jsonl");
    let subtitles_dir = data_dir.join("subtitles");
    let lab_records = lab::load(&lab_path).unwrap_or_default();

    let mut controller = Controller {
        engine,
        stream_addr,
        library,
        library_path,
        torrents_dir: data_dir.join("torrents"),
        loaded: HashMap::new(),
        loading: HashSet::new(),
        adding: Vec::new(),
        last_error: player
            .as_ref()
            .err()
            .map(|e| format!("Video player unavailable: {e}")),
        player: player.ok(),
        playing: None,
        pending_play: None,
        dirty: false,
        snapshot,
        added_tx,
        meta_tx,
        meta_requested: HashSet::new(),
        catalog_tx,
        discover: DiscoverView::default(),
        search: SearchView::default(),
        pending_catalog: HashMap::new(),
        play_sources: HashSet::new(),
        history: HashMap::new(),
        piece_cache: HashMap::new(),
        lab_path,
        lab_records,
        measurement: None,
        last_publish: Instant::now(),
        last_cleanup: Instant::now(),
        preloading: HashSet::new(),
        preloaded: HashMap::new(),
        subtitles_dir,
        subtitle_search: SubtitleSearchView::default(),
        position_trusted: false,
        hover_prefetched: HashSet::new(),
        inspecting: HashSet::new(),
        choosing: Vec::new(),
        addons: crate::addon::store::AddonStore::load(&data_dir.join("addons.json"))
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "couldn't read the add-on list; starting empty");
                crate::addon::store::AddonStore::default()
            }),
        addons_path: data_dir.join("addons.json"),
        streams: StreamsView::default(),
        title_search: TitleSearchView::default(),
        detail: DetailView::default(),
        addon_shelves: Vec::new(),
        addon_shelves_loading: false,
        stream_targets: HashMap::new(),
        playing_direct: None,
        addon_install: false,
        addon_busy: Vec::new(),
        addon_message: None,
        addon_tests: HashMap::new(),
        server: None,
        server_config: watch::Sender::new(crate::torznab_server::Config::default()),
        server_status: ServerStatus::default(),
    };
    controller.sync_server().await;
    let saved: Vec<(String, String)> = controller
        .library
        .downloads
        .iter()
        .map(|s| (s.id.clone(), s.source.clone()))
        .collect();
    for (id, source) in saved {
        controller.loading.insert(id);
        controller.spawn_add(source);
    }
    controller
        .event_loop(commands, player_rx, added_rx, meta_rx, catalog_rx)
        .await;
    controller.finish_measurement();
    controller.save();
    Ok(())
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent in-flight and state flags of the event loop"
)]
struct Controller {
    title_search: TitleSearchView,
    detail: DetailView,
    addon_shelves: Vec<(String, Vec<crate::discovery::TitleCard>)>,
    addon_shelves_loading: bool,
    streams: StreamsView,
    /// Stream torrents being added, by source.
    stream_targets: HashMap<String, StreamTarget>,
    /// Title id and video key of a direct stream playing now.
    playing_direct: Option<(String, String)>,
    addons: crate::addon::store::AddonStore,
    addons_path: PathBuf,
    addon_install: bool,
    addon_busy: Vec<String>,
    addon_message: Option<(bool, String)>,
    addon_tests: HashMap<String, Result<String, String>>,
    /// Sajilo's Torznab API while it runs.
    server: Option<crate::torznab_server::Running>,
    /// What the API searches with; follows Settings.
    server_config: watch::Sender<crate::torznab_server::Config>,
    server_status: ServerStatus,
    engine: Engine,
    stream_addr: SocketAddr,
    library: Library,
    library_path: PathBuf,
    torrents_dir: PathBuf,
    loaded: HashMap<String, Loaded>,
    /// Shows already in the library that are being (re)loaded.
    loading: HashSet<String>,
    /// New links being resolved; not in the library yet.
    adding: Vec<String>,
    player: Option<Player>,
    playing: Option<(String, usize)>,
    pending_play: Option<(String, usize)>,
    dirty: bool,
    last_error: Option<String>,
    snapshot: watch::Sender<Snapshot>,
    added_tx: mpsc::Sender<Added>,
    meta_tx: mpsc::Sender<(String, anyhow::Result<Option<Metadata>>)>,
    meta_requested: HashSet<String>,
    catalog_tx: mpsc::Sender<CatalogReply>,
    discover: DiscoverView,
    search: SearchView,
    /// Archive items being added, keyed by torrent URL, with whether to play them.
    pending_catalog: HashMap<String, (CatalogItem, bool)>,
    /// Sources added from search with Play: played as soon as they are registered.
    play_sources: HashSet<String>,
    history: HashMap<String, VecDeque<SwarmSample>>,
    /// Piece maps per show, refreshed once a second.
    piece_cache: HashMap<String, HashMap<usize, PieceMap>>,
    lab_path: PathBuf,
    lab_records: Vec<PlayRecord>,
    measurement: Option<(String, usize, Measurement)>,
    /// Archive torrents being fetched because the viewer hovered them.
    preloading: HashSet<String>,
    /// Hover-fetched torrents not in the library yet, with when they arrived.
    preloaded: HashMap<String, (TorrentHandle, Instant)>,
    /// Shows that were promoted from a hover preload, for the Lab.
    hover_prefetched: HashSet<String>,
    subtitles_dir: PathBuf,
    subtitle_search: SubtitleSearchView,
    last_publish: Instant,
    /// When the download cache was last trimmed to its size limit.
    last_cleanup: Instant,
    /// Links the viewer added by hand, whose videos they get to pick once loaded.
    inspecting: HashSet<String>,
    /// Loaded torrents waiting on that pick.
    choosing: Vec<(FileChoice, TorrentHandle)>,
    /// The current file has shown its first frame, so positions are real (not the 0
    /// mpv reports before jumping to the resume point).
    position_trusted: bool,
}

impl Controller {
    async fn event_loop(
        &mut self,
        mut commands: mpsc::Receiver<Command>,
        mut player_rx: mpsc::Receiver<PlayerEvent>,
        mut added_rx: mpsc::Receiver<Added>,
        mut meta_rx: mpsc::Receiver<(String, anyhow::Result<Option<Metadata>>)>,
        mut catalog_rx: mpsc::Receiver<CatalogReply>,
    ) {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        self.publish();
        loop {
            let result = tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => self.handle_command(command).await,
                    None => break,
                },
                Some(event) = player_rx.recv() => self.handle_player(event).await,
                Some(added) = added_rx.recv() => self.handle_added(added).await,
                Some((id, found)) = meta_rx.recv() => self.handle_metadata(&id, found),
                Some(reply) = catalog_rx.recv() => self.handle_catalog(reply).await,
                _ = tick.tick() => self.on_tick().await,
            };
            if let Err(e) = result {
                tracing::warn!(error = format!("{e:#}"), "controller");
                self.last_error = Some(format!("{e:#}"));
            }
            // mpv reports the position many times a second; four snapshots a second
            // are plenty for the window.
            if self.last_publish.elapsed() >= Duration::from_millis(250) {
                self.publish();
            }
        }
    }

    fn spawn_add(&self, source: String) {
        let engine = self.engine.clone();
        let tx = self.added_tx.clone();
        tokio::spawn(async move {
            let result = engine.add(&source).await;
            let _closed_receiver_is_fine = tx.send(Added { source, result }).await;
        });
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
                    self.play_sources.remove(&source);
                    self.stream_targets.remove(&source);
                    return self.drop_unused(&handle).await;
                }
                // Picked by hand for a stream: that file is the episode.
                if let Some(target) = self.stream_targets.get_mut(&source) {
                    target.file_idx = files.first().copied();
                }
                self.register(&source, handle, None, Some(files.into_iter().collect()))
                    .await?;
            }
            Command::CancelAdd(source) => {
                self.play_sources.remove(&source);
                self.stream_targets.remove(&source);
                if let Some(index) = self.choosing.iter().position(|(c, _)| c.source == source) {
                    let (_, handle) = self.choosing.remove(index);
                    self.drop_unused(&handle).await?;
                }
            }
            Command::Play { show, file_id } => {
                self.last_error = None;
                self.play(&show, file_id).await?;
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
                }
                self.dirty = true;
                self.apply_plan(&show).await?;
            }
            Command::DeleteEpisode { show, file_id } => {
                let handle = self
                    .loaded
                    .get(&show)
                    .context("show is still loading")?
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
                self.apply_plan(&show).await?;
            }
            Command::RemoveShow { show, delete_files } => {
                self.remove_show(&show, delete_files).await?;
            }
            Command::StopPlayback => {
                if let Some(player) = &self.player {
                    player.stop()?;
                }
            }
            Command::SetShowLookahead { show, lookahead } => {
                if let Some(title) = self.library.title_of_mut(&show) {
                    title.lookahead = lookahead;
                    self.dirty = true;
                }
                self.apply_plan(&show).await?;
            }
            Command::UpdateSettings(settings) => {
                let key_changed = settings.tmdb_api_key != self.library.settings.tmdb_api_key;
                self.library.settings = settings;
                if key_changed {
                    self.meta_requested.clear();
                    let ids: Vec<String> = self.loaded.keys().cloned().collect();
                    for id in ids {
                        self.request_metadata(&id);
                    }
                }
                self.dirty = true;
                self.sync_server().await;
                self.apply_all_plans().await?;
            }
            Command::AddFromCatalog { item, play } => {
                self.last_error = None;
                if let Some(show) = self.show_for_source(&item.torrent_url) {
                    if play {
                        let first = self
                            .loaded
                            .get(&show)
                            .and_then(|l| l.videos.first().map(|v| v.file_id));
                        if let Some(file_id) = first {
                            self.play(&show, file_id).await?;
                        }
                    }
                    return Ok(());
                }
                let source = item.torrent_url.clone();
                if let Some((handle, _)) = self.preloaded.remove(&source) {
                    self.hover_prefetched.insert(handle.info_hash().as_string());
                    self.register(&source, handle, Some((item, play)), None)
                        .await?;
                    return Ok(());
                }
                let in_flight = self.preloading.remove(&source);
                self.pending_catalog.insert(source.clone(), (item, play));
                self.adding.push(source.clone());
                if !in_flight {
                    self.spawn_add(source);
                }
            }
            Command::FindStreams(request) => self.find_streams(*request),
            Command::SearchTitles(query) => self.search_titles(&query),
            Command::SetKeepDownloaded { title, keep } => {
                if let Some(t) = self.library.title_mut(&title) {
                    t.keep_downloaded = keep;
                    self.dirty = true;
                }
                let ids: Vec<String> = self
                    .library
                    .downloads_of(&title)
                    .map(|d| d.id.clone())
                    .collect();
                for id in ids {
                    self.apply_plan(&id).await?;
                }
            }
            Command::SetVideoWatched {
                title,
                video_key,
                watched,
            } => {
                self.set_video_watched(&title, video_key.as_deref(), watched)
                    .await?;
            }
            Command::RemoveTitle {
                title,
                delete_files,
            } => self.remove_title(&title, delete_files).await?,
            Command::SetTitleList { title, list, on } => self.set_title_list(&title, list, on),
            Command::OpenTitle(card) => self.open_title(&card),
            Command::PlayStream { request, candidate } => {
                self.last_error = None;
                self.play_stream(*request, *candidate).await?;
            }
            Command::InstallAddon { url, allow_local } => match crate::addon::manifest_url(&url) {
                Ok(url) => {
                    self.addon_install = true;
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
            Command::SearchSubtitles(query) => {
                let key = self
                    .library
                    .settings
                    .opensubtitles_api_key
                    .trim()
                    .to_owned();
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
                if key.is_empty() && !has_addons {
                    self.subtitle_search.error = Some(
                        "Add a free OpenSubtitles API key in Settings, or install a subtitles add-on, to search subtitles."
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
                            subtitles::search(&key, &query).await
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
                    let (online, from_addons) = tokio::join!(online, from_addons);
                    // OpenSubtitles first (sorted by downloads), then add-ons; an
                    // OpenSubtitles failure only matters when add-ons found nothing.
                    let found = match online {
                        Ok(mut hits) => {
                            hits.extend(from_addons);
                            Ok(hits)
                        }
                        Err(_) if !from_addons.is_empty() => Ok(from_addons),
                        Err(e) => Err(e),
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
                        // An add-on's subtitle: mpv fetches the link itself, once it is
                        // known to point somewhere allowed.
                        Some(url) => match reqwest::Url::parse(url) {
                            Ok(parsed) => crate::indexer::guard::check(&parsed, allow_local)
                                .await
                                .map(|_| url.clone())
                                .map_err(|e| anyhow::anyhow!("won't open that subtitle: {e}")),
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
            Command::Preload(item) => {
                let source = item.torrent_url;
                let known = self.show_for_source(&source).is_some()
                    || self.preloading.contains(&source)
                    || self.preloaded.contains_key(&source)
                    || self.pending_catalog.contains_key(&source);
                if !known {
                    self.preloading.insert(source.clone());
                    self.spawn_add(source);
                }
            }
            Command::LoadDiscover => {
                self.load_addon_shelves();
                if self.discover.shelves.is_empty() && !self.discover.loading {
                    self.discover.loading = true;
                    self.discover.error = None;
                    let tx = self.catalog_tx.clone();
                    tokio::spawn(async move {
                        let _closed_receiver_is_fine = tx
                            .send(CatalogReply::Shelves(catalog::shelves().await))
                            .await;
                    });
                }
            }
            Command::SearchIndexers {
                query,
                category,
                offset,
            } => {
                let query = query.trim().to_owned();
                self.search = SearchView {
                    query: query.clone(),
                    category,
                    offset,
                    loading: !query.is_empty(),
                    resolving: std::mem::take(&mut self.search.resolving),
                    ..SearchView::default()
                };
                if !query.is_empty() {
                    let (tx, indexers) = (
                        self.catalog_tx.clone(),
                        self.library.settings.indexers.clone(),
                    );
                    tokio::spawn(async move {
                        let request = indexer::Query {
                            offset,
                            ..indexer::Query::new(&query, category.ids())
                        };
                        let answers = indexer::search(
                            indexer::sources(&indexers),
                            &request,
                            indexer::SOURCE_TIMEOUT,
                        )
                        .await;
                        let combined =
                            indexer::aggregate::combine(answers, &query, offset, request.limit);
                        let _closed_receiver_is_fine = tx
                            .send(CatalogReply::Indexers(query, offset, combined))
                            .await;
                    });
                }
            }
            Command::AddFromIndexer { link, play } => {
                if !self.search.resolving.contains(&link) {
                    self.last_error = None;
                    self.search.resolving.push(link.clone());
                    let tx = self.catalog_tx.clone();
                    tokio::spawn(async move {
                        let resolved = indexer::resolve(&link).await;
                        let _closed_receiver_is_fine =
                            tx.send(CatalogReply::Resolved(link, play, resolved)).await;
                    });
                }
            }
            Command::SearchCatalog(query) => {
                let query = query.trim().to_owned();
                self.discover.query.clone_from(&query);
                self.discover.results.clear();
                self.discover.error = None;
                if !query.is_empty() {
                    self.discover.loading = true;
                    let tx = self.catalog_tx.clone();
                    tokio::spawn(async move {
                        let found = catalog::search(&query).await;
                        let _closed_receiver_is_fine =
                            tx.send(CatalogReply::Search(query, found)).await;
                    });
                }
            }
        }
        Ok(())
    }

    /// Starts, stops or restarts Sajilo's Torznab API to match Settings, and hands it
    /// the current indexers.
    async fn sync_server(&mut self) {
        let wanted = self.library.settings.torznab_server.clone();
        if wanted.enabled && wanted.api_key.is_empty() {
            self.library.settings.torznab_server.api_key = crate::torznab_server::new_api_key();
            self.dirty = true;
        }
        let wanted = self.library.settings.torznab_server.clone();
        self.server_config
            .send_replace(crate::torznab_server::Config {
                indexers: self.library.settings.indexers.clone(),
                api_key: wanted.api_key.clone(),
                port: wanted.port,
            });
        let running_port = self.server.as_ref().map(|s| s.addr.port());
        if wanted.enabled && running_port == Some(wanted.port) {
            return;
        }
        if let Some(server) = self.server.take() {
            server.stop();
        }
        self.server_status = ServerStatus::default();
        if !wanted.enabled {
            return;
        }
        match crate::torznab_server::start(wanted.port, self.server_config.subscribe()).await {
            Ok(server) => {
                self.server_status.listening = Some(wanted.url());
                self.server = Some(server);
            }
            Err(e) => {
                tracing::warn!(error = %e, "Torznab server");
                self.server_status.error = Some(format!("{e:#}"));
            }
        }
    }

    fn fetch_manifest(&self, url: String, allow_local: bool, updating: Option<String>) {
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let result = crate::addon::client::manifest(&url, allow_local)
                .await
                .map_err(|e| e.to_string());
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::AddonManifest {
                    url,
                    allow_local,
                    updating,
                    result,
                })
                .await;
        });
    }

    fn addon_finished_manifest(
        &mut self,
        url: String,
        allow_local: bool,
        updating: Option<String>,
        result: Result<crate::addon::Manifest, String>,
    ) {
        if let Some(id) = &updating {
            self.addon_busy.retain(|b| b != id);
        } else {
            self.addon_install = false;
        }
        let manifest = match result {
            Ok(manifest) => manifest,
            Err(why) => {
                tracing::warn!(error = %why, "add-on manifest");
                self.addon_message = Some((false, format!("Couldn't load the add-on: {why}")));
                return;
            }
        };
        if let Some(id) = updating.filter(|id| *id != manifest.id) {
            self.addon_message = Some((
                false,
                format!(
                    "That URL now serves a different add-on ({}), not {id}.",
                    manifest.id
                ),
            ));
            return;
        }
        let name = manifest.name.clone();
        let version = manifest.version.clone();
        self.addon_shelves.clear();
        let replaced = self.addons.upsert(crate::addon::store::InstalledAddon {
            manifest_url: url,
            manifest,
            enabled: true,
            allow_local,
        });
        self.addon_message = Some((
            true,
            if replaced {
                format!("{name} is up to date ({version}).")
            } else {
                format!("Installed {name} {version}.")
            },
        ));
        self.save_addons();
    }

    fn save_addons(&mut self) {
        if let Err(e) = self.addons.save(&self.addons_path) {
            self.last_error = Some(format!("couldn't save the add-on list: {e:#}"));
        }
    }

    fn addons_view(&self) -> AddonsView {
        AddonsView {
            installed: self
                .addons
                .addons
                .iter()
                .map(|a| AddonView {
                    id: a.manifest.id.clone(),
                    name: a.manifest.name.clone(),
                    version: a.manifest.version.clone(),
                    description: a.manifest.description.clone(),
                    logo: a.manifest.logo.clone(),
                    host: a.host(),
                    resources: a.manifest.resource_names(),
                    types: a.manifest.types.clone(),
                    catalogs: a.manifest.catalogs.len(),
                    enabled: a.enabled,
                    allow_local: a.allow_local,
                    configure_url: a.configure_url(),
                    configuration_required: a.manifest.behavior_hints.configuration_required,
                    p2p: a.manifest.behavior_hints.p2p,
                    adult: a.manifest.behavior_hints.adult,
                    test: self.addon_tests.get(&a.manifest.id).cloned(),
                })
                .collect(),
            installing: self.addon_install,
            busy: self.addon_busy.clone(),
            message: self.addon_message.clone(),
        }
    }

    /// Subtitle and audio languages for a title: its own choice, else Settings.
    fn languages_for(&self, title: Option<&crate::library::Title>) -> (String, String) {
        let settings = &self.library.settings;
        let pick = |own: Option<&String>, fallback: &String| {
            own.filter(|l| !l.trim().is_empty())
                .unwrap_or(fallback)
                .clone()
        };
        (
            pick(
                title.and_then(|t| t.preferred_subtitle_lang.as_ref()),
                &settings.subtitle_languages,
            ),
            pick(
                title.and_then(|t| t.preferred_audio_lang.as_ref()),
                &settings.audio_languages,
            ),
        )
    }

    fn find_streams(&mut self, request: StreamRequest) {
        let title = self
            .library
            .title(&request.title.id)
            .cloned()
            .unwrap_or(request.title);
        let imdb_id = title
            .imdb_id
            .clone()
            .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()));
        let target = crate::streams::Target {
            kind: title.kind,
            name: title.name.clone(),
            year: title.metadata.as_ref().and_then(|m| m.year),
            imdb_id,
            episode: crate::library::parse_episode_key(&request.video_key),
        };
        let video_id = target.video_id().unwrap_or_default();
        let addons: Vec<crate::streams::AddonTarget> = self
            .addons
            .serving("stream", title.kind.stremio(), &video_id)
            .map(|a| crate::streams::AddonTarget {
                name: a.manifest.name.clone(),
                base: a.base(),
                allow_local: a.allow_local,
            })
            .collect();
        let indexers = indexer::sources(&self.library.settings.indexers);
        self.streams = StreamsView {
            title_id: title.id.clone(),
            video_key: request.video_key.clone(),
            loading: true,
            candidates: self.local_candidates(&title.id, &request.video_key),
            ..StreamsView::default()
        };
        let (tx, title_id, key) = (self.catalog_tx.clone(), title.id, request.video_key);
        tokio::spawn(async move {
            let found = crate::streams::find(&target, addons, indexers).await;
            let _closed_receiver_is_fine =
                tx.send(CatalogReply::Streams(title_id, key, found)).await;
        });
    }

    /// Torrents already in the library that hold this video.
    fn local_candidates(&self, title_id: &str, video_key: &str) -> Vec<crate::streams::Candidate> {
        self.library
            .downloads
            .iter()
            .filter(|d| d.title_id == title_id)
            .filter_map(|d| {
                let file = d.file_for(video_key)?;
                (!d.deleted.contains(&file)).then(|| crate::streams::Candidate {
                    title: d.name.clone(),
                    detail: String::new(),
                    sources: vec!["My Library".to_owned()],
                    source: crate::streams::Source::Torrent {
                        infohash: Some(d.id.clone()),
                        link: d.source.clone(),
                        file_idx: Some(file),
                        trackers: Vec::new(),
                        season_pack: false,
                    },
                    quality: crate::streams::quality_of(&d.name),
                    size: None,
                    seeders: None,
                    local: true,
                    from_addon: false,
                    from_indexer: false,
                })
            })
            .collect()
    }

    async fn play_stream(
        &mut self,
        request: StreamRequest,
        candidate: crate::streams::Candidate,
    ) -> anyhow::Result<()> {
        if self.library.title(&request.title.id).is_none() {
            self.library.titles.push(crate::library::Title {
                added_at: now_secs(),
                ..request.title.clone()
            });
            self.dirty = true;
        }
        let title = self
            .library
            .title(&request.title.id)
            .cloned()
            .unwrap_or_else(|| request.title.clone());
        match candidate.source {
            crate::streams::Source::Http { url } => {
                let allow_local = self
                    .addons
                    .addons
                    .iter()
                    .any(|a| a.allow_local && candidate.sources.contains(&a.manifest.name));
                self.play_direct(&title, &request.video_key, &url, allow_local)
                    .await
            }
            crate::streams::Source::Torrent {
                infohash,
                link,
                file_idx,
                ..
            } => {
                let target = StreamTarget {
                    title,
                    video_key: request.video_key,
                    file_idx,
                };
                self.streams.message = Some("Loading the torrent…".to_owned());
                // Already in the library: play from it.
                if let Some(hash) = infohash
                    && let Some(download) = self.library.download(&hash)
                {
                    let source = download.source.clone();
                    if self.loaded.contains_key(&hash) {
                        return self.finish_stream(&hash, &source, target).await;
                    }
                    self.stream_targets.insert(source, target);
                    return Ok(());
                }
                if link.starts_with("magnet:") {
                    self.add_stream_source(link, target);
                } else {
                    let tx = self.catalog_tx.clone();
                    tokio::spawn(async move {
                        let resolved = indexer::resolve(&link).await;
                        let _closed_receiver_is_fine = tx
                            .send(CatalogReply::StreamLink(Box::new(target), resolved))
                            .await;
                    });
                }
                Ok(())
            }
        }
    }

    /// Adds a stream's torrent; once it loads, `register` hands it to
    /// `finish_stream`.
    /// Adds a stream's torrent once its link has been followed.
    async fn stream_link(
        &mut self,
        target: StreamTarget,
        resolved: anyhow::Result<indexer::Resolved>,
    ) -> anyhow::Result<()> {
        let source = match resolved {
            Ok(indexer::Resolved::Magnet(magnet)) => magnet,
            Ok(indexer::Resolved::Torrent(bytes)) => self.save_torrent(&bytes).await?,
            Err(e) => {
                self.streams.message = Some(format!("Couldn't load that stream: {e:#}"));
                return Ok(());
            }
        };
        self.add_stream_source(source, target);
        Ok(())
    }

    /// The enabled add-ons, for discovery.
    fn discovery_addons(&self) -> Vec<crate::discovery::Addon> {
        self.addons
            .addons
            .iter()
            .filter(|a| a.enabled)
            .map(|a| crate::discovery::Addon {
                name: a.manifest.name.clone(),
                base: a.base(),
                allow_local: a.allow_local,
                manifest: a.manifest.clone(),
            })
            .collect()
    }

    fn search_titles(&mut self, query: &str) {
        let query = query.trim().to_owned();
        self.title_search = TitleSearchView {
            query: query.clone(),
            loading: !query.is_empty(),
            ..TitleSearchView::default()
        };
        if query.is_empty() {
            return;
        }
        let key = metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let (tx, addons) = (self.catalog_tx.clone(), self.discovery_addons());
        tokio::spawn(async move {
            let found = crate::discovery::search(key, addons, &query).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::Titles(query, found)).await;
        });
    }

    fn open_title(&mut self, card: &crate::discovery::TitleCard) {
        let base = self
            .library
            .title(&card.id)
            .cloned()
            .unwrap_or_else(|| card.to_title());
        self.detail = DetailView {
            id: card.id.clone(),
            loading: true,
            title: Some(base.clone()),
            ..DetailView::default()
        };
        let key = metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let (tx, addons, id) = (
            self.catalog_tx.clone(),
            self.discovery_addons(),
            card.id.clone(),
        );
        tokio::spawn(async move {
            let found = crate::discovery::details(base, key, addons).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::TitleDetails(id, found)).await;
        });
    }

    /// Details arrived: show them, and fill in the library's copy of the title.
    fn title_details(&mut self, id: &str, found: anyhow::Result<crate::library::Title>) {
        if self.detail.id != id {
            return;
        }
        self.detail.loading = false;
        match found {
            Ok(title) => {
                if let Some(saved) = self.library.title_mut(id) {
                    let richer = title.metadata.as_ref().is_some_and(|m| {
                        saved
                            .metadata
                            .as_ref()
                            .is_none_or(|s| m.episodes.len() >= s.episodes.len())
                    });
                    if richer {
                        saved.metadata.clone_from(&title.metadata);
                    }
                    if saved.imdb_id.is_none() {
                        saved.imdb_id.clone_from(&title.imdb_id);
                    }
                    self.dirty = true;
                }
                self.detail.title = Some(title);
            }
            Err(e) => {
                tracing::warn!(error = %e, "title details");
                self.detail.error = Some(format!("{e:#}"));
            }
        }
    }

    /// The open title, with the viewer's progress from the library.
    fn detail_view(&self) -> DetailView {
        let mut view = self.detail.clone();
        if let (Some(title), Some(saved)) = (view.title.as_mut(), self.library.title(&view.id)) {
            title.progress.clone_from(&saved.progress);
            title.last_watched_at = saved.last_watched_at;
            title.keep_downloaded = saved.keep_downloaded;
            title.watchlist = saved.watchlist;
            title.favorite = saved.favorite;
            view.in_library = true;
        }
        view
    }

    fn load_addon_shelves(&mut self) {
        if self.addon_shelves_loading || !self.addon_shelves.is_empty() {
            return;
        }
        let addons = self.discovery_addons();
        if addons.is_empty() {
            return;
        }
        self.addon_shelves_loading = true;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let rows = crate::discovery::shelves(addons).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::AddonShelves(rows)).await;
        });
    }

    /// Shows what a stream search found, with the library's own copies first.
    fn streams_found(&mut self, title_id: &str, video_key: &str, found: crate::streams::Found) {
        if self.streams.title_id != title_id || self.streams.video_key != video_key {
            return;
        }
        let mut candidates = self.local_candidates(title_id, video_key);
        candidates.extend(found.candidates);
        let mut candidates = crate::streams::merge(candidates);
        crate::streams::rank(&mut candidates);
        self.streams.candidates = candidates;
        self.streams.failures = found.failures;
        self.streams.loading = false;
    }

    fn add_stream_source(&mut self, source: String, target: StreamTarget) {
        let known = self.show_for_source(&source).is_some();
        self.stream_targets.insert(source.clone(), target);
        if !known {
            self.adding.push(source.clone());
            self.spawn_add(source);
        }
    }

    /// Saves a downloaded `.torrent` in the data folder and returns its path.
    async fn save_torrent(&self, bytes: &[u8]) -> anyhow::Result<String> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(bytes, &mut hasher);
        let id = std::hash::Hasher::finish(&hasher);
        tokio::fs::create_dir_all(&self.torrents_dir).await?;
        let path = self.torrents_dir.join(format!("search-{id:016x}.torrent"));
        tokio::fs::write(&path, bytes).await?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// Plays the stream's video from a loaded torrent: the file the source named,
    /// else the one whose name matches the episode, else the viewer picks it. The
    /// choice is remembered as the file's episode.
    async fn finish_stream(
        &mut self,
        download_id: &str,
        source: &str,
        target: StreamTarget,
    ) -> anyhow::Result<()> {
        let Some(handle) = self.loaded.get(download_id).map(|l| l.handle.clone()) else {
            return Ok(());
        };
        let all = Engine::videos(&handle)?;
        let file = target
            .file_idx
            .filter(|f| all.iter().any(|v| v.file_id == *f))
            .or_else(|| {
                self.library
                    .download(download_id)
                    .and_then(|d| d.file_for(&target.video_key))
            });
        let Some(file) = file else {
            // Messy names: ask which file it is.
            self.streams.message = Some(format!(
                "Couldn't tell which file is {}; pick it.",
                episode_label(&target.video_key)
            ));
            let choice = FileChoice {
                source: source.to_owned(),
                name: handle.name().unwrap_or_else(|| download_id.to_owned()),
                preselected: Vec::new(),
                files: all
                    .iter()
                    .map(|v| ChoiceFile {
                        file_id: v.file_id,
                        path: v.path.clone(),
                        episode: v.number.map(|_| v.label()),
                        len: v.len,
                    })
                    .collect(),
            };
            self.choosing.retain(|(c, _)| c.source != source);
            self.choosing.push((choice, handle));
            self.stream_targets.insert(source.to_owned(), target);
            return Ok(());
        };
        if let Some(download) = self.library.download_mut(download_id) {
            if download.video_key(file) != target.video_key {
                download.overrides.insert(file, target.video_key.clone());
            }
            if let Some(kept) = download.files.as_mut() {
                kept.insert(file);
            }
            self.dirty = true;
        }
        // The kept videos may have changed.
        let kept = self
            .library
            .download(download_id)
            .and_then(|d| d.files.clone());
        if let Some(loaded) = self.loaded.get_mut(download_id) {
            loaded.videos = all
                .into_iter()
                .filter(|v| kept.as_ref().is_none_or(|k| k.contains(&v.file_id)))
                .collect();
        }
        self.streams.message = None;
        self.play(download_id, file).await
    }

    async fn play_direct(
        &mut self,
        title: &crate::library::Title,
        video_key: &str,
        url: &str,
        allow_local: bool,
    ) -> anyhow::Result<()> {
        let parsed = reqwest::Url::parse(url).context("the stream's link isn't valid")?;
        // Only http(s) to an allowed address, never a local file; mpv follows the
        // redirects that CDNs and debrid links use.
        crate::indexer::guard::check(&parsed, allow_local)
            .await
            .map_err(|e| anyhow::anyhow!("won't open that stream: {e}"))?;
        let Some(player) = &self.player else {
            anyhow::bail!("the video player didn't start; check that mpv is installed");
        };
        let start = title.progress.get(video_key).map_or(0.0, |p| {
            if p.watched || p.position_secs < 15.0 {
                0.0
            } else {
                p.position_secs - 5.0
            }
        });
        let label = format!("{} — {}", title.name, episode_label(video_key));
        let (subtitles, audio) = self.languages_for(Some(title));
        player.load(
            url,
            start,
            &label,
            &[],
            &Languages {
                subtitles: &subtitles,
                audio: &audio,
            },
        )?;
        self.finish_measurement();
        self.playing = None;
        self.playing_direct = Some((title.id.clone(), video_key.to_owned()));
        self.position_trusted = false;
        self.streams.message = None;
        // A streamed title joins the library so its progress is kept.
        let mut saved = title.clone();
        saved.added_at = now_secs();
        self.library.add_title(saved);
        if let Some(title) = self.library.title_mut(&title.id) {
            title.last_watched_at = now_secs();
        }
        self.dirty = true;
        Ok(())
    }

    /// Progress for a direct stream goes straight onto its title's episode.
    fn handle_direct_player(&mut self, event: &PlayerEvent) {
        let Some((title_id, key)) = self.playing_direct.clone() else {
            return;
        };
        if matches!(event, PlayerEvent::Started) {
            self.position_trusted = true;
            return;
        }
        let threshold = self.library.settings.watched_threshold;
        let trusted = self.position_trusted;
        let Some(title) = self.library.title_mut(&title_id) else {
            return;
        };
        let progress = title.progress.entry(key).or_default();
        match *event {
            PlayerEvent::Position { secs } if trusted => {
                progress.record_position(secs, threshold, now_secs());
                self.dirty = true;
            }
            PlayerEvent::Duration { secs } => {
                progress.duration_secs = secs;
                self.dirty = true;
            }
            PlayerEvent::Finished => {
                progress.watched = true;
                progress.position_secs = 0.0;
                progress.last_watched_at = now_secs();
                self.playing_direct = None;
                self.dirty = true;
            }
            _ => {}
        }
    }

    /// The title's name, else the torrent's.
    fn display_name(&self, download_id: &str) -> Option<String> {
        self.library
            .title_of(download_id)
            .map(|t| t.name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| self.library.download(download_id).map(|d| d.name.clone()))
    }

    fn show_for_source(&self, source: &str) -> Option<String> {
        self.library
            .downloads
            .iter()
            .find(|s| s.source == source)
            .map(|s| s.id.clone())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one short arm per kind of background answer"
    )]
    async fn handle_catalog(&mut self, reply: CatalogReply) -> anyhow::Result<()> {
        match reply {
            CatalogReply::AddonManifest {
                url,
                allow_local,
                updating,
                result,
            } => {
                self.addon_finished_manifest(url, allow_local, updating, result);
                return Ok(());
            }
            CatalogReply::Streams(title_id, video_key, found) => {
                self.streams_found(&title_id, &video_key, found);
                return Ok(());
            }
            CatalogReply::Titles(query, found) => {
                if query == self.title_search.query {
                    self.title_search.loading = false;
                    self.title_search.results = found.results;
                    self.title_search.failures = found.failures;
                }
                return Ok(());
            }
            CatalogReply::TitleDetails(id, found) => {
                self.title_details(&id, found);
                return Ok(());
            }
            CatalogReply::AddonShelves(rows) => {
                self.addon_shelves_loading = false;
                self.addon_shelves = rows;
                return Ok(());
            }
            CatalogReply::StreamLink(target, resolved) => {
                return self.stream_link(*target, resolved).await;
            }
            CatalogReply::AddonTested(id, result) => {
                self.addon_busy.retain(|b| *b != id);
                self.addon_tests.insert(id, result);
                return Ok(());
            }
            CatalogReply::Indexers(query, offset, combined) => {
                if query == self.search.query && offset == self.search.offset {
                    self.search.loading = false;
                    self.search.answered = combined.answered;
                    self.search.results = combined.results;
                    self.search.failures = combined.failures;
                    self.search.more = combined.more;
                }
                return Ok(());
            }
            CatalogReply::Resolved(link, play, resolved) => {
                self.search.resolving.retain(|l| *l != link);
                let source = match resolved {
                    Ok(indexer::Resolved::Magnet(magnet)) => magnet,
                    Ok(indexer::Resolved::Torrent(bytes)) => self.save_torrent(&bytes).await?,
                    Err(e) => {
                        self.last_error = Some(format!("Couldn't add that result: {e:#}"));
                        return Ok(());
                    }
                };
                if play {
                    self.play_sources.insert(source.clone());
                }
                return self.handle_command(Command::Add(source)).await;
            }
            _ => {}
        }
        self.discover.loading = false;
        match reply {
            CatalogReply::Shelves(Ok(shelves)) => self.discover.shelves = shelves,
            CatalogReply::Search(query, Ok(results)) if query == self.discover.query => {
                self.discover.results = results;
            }
            CatalogReply::Shelves(Err(e)) => {
                self.discover.error = Some(format!("Couldn't reach the Internet Archive: {e:#}"));
            }
            CatalogReply::SubtitleSearch(found) => {
                self.subtitle_search.loading = false;
                match found {
                    Ok(results) if results.is_empty() => {
                        self.subtitle_search.error = Some(
                            "No subtitles found. Try a shorter search or another language."
                                .to_owned(),
                        );
                    }
                    Ok(results) => self.subtitle_search.results = results,
                    Err(e) => self.subtitle_search.error = Some(format!("{e:#}")),
                }
            }
            CatalogReply::SubtitleDownload(file_id, saved) => {
                self.subtitle_search.loading = false;
                let added = saved.and_then(|path| {
                    self.player.as_ref().map_or_else(
                        || Err(anyhow::anyhow!("the video player isn't running")),
                        |player| player.add_subtitle(&path),
                    )
                });
                match added {
                    Ok(()) => self.subtitle_search.added = Some(file_id),
                    Err(e) => self.subtitle_search.error = Some(format!("{e:#}")),
                }
            }
            // Handled above, or a search that is no longer current.
            CatalogReply::Search(..)
            | CatalogReply::Indexers(..)
            | CatalogReply::Resolved(..)
            | CatalogReply::AddonManifest { .. }
            | CatalogReply::AddonTested(..)
            | CatalogReply::Streams(..)
            | CatalogReply::Titles(..)
            | CatalogReply::TitleDetails(..)
            | CatalogReply::AddonShelves(..)
            | CatalogReply::StreamLink(..) => {}
        }
        Ok(())
    }

    async fn handle_added(&mut self, added: Added) -> anyhow::Result<()> {
        if self.preloading.remove(&added.source) {
            // Hover preload: keep it out of the library and start on the first video.
            if let Ok(handle) = added.result {
                if let Some(first) = Engine::videos(&handle)?.first() {
                    self.engine
                        .select_files(&handle, &HashSet::from([first.file_id]))
                        .await?;
                }
                self.preloaded
                    .insert(added.source, (handle, Instant::now()));
            }
            return Ok(());
        }
        self.adding.retain(|s| s != &added.source);
        let catalog_item = self.pending_catalog.remove(&added.source);
        let handle = match added.result {
            Ok(handle) => handle,
            Err(e) => {
                let known = self
                    .library
                    .downloads
                    .iter()
                    .find(|s| s.source == added.source)
                    .map(|s| s.id.clone());
                if let Some(id) = known {
                    self.loading.remove(&id);
                }
                self.play_sources.remove(&added.source);
                return Err(e.context(format!("couldn't add {}", shorten(&added.source))));
            }
        };
        if self.inspecting.remove(&added.source) && catalog_item.is_none() {
            let videos = Engine::videos(&handle)?;
            if videos.len() > 1 {
                let id = handle.info_hash().as_string();
                let kept = self.library.download(&id).and_then(|s| s.files.clone());
                let choice = FileChoice {
                    source: added.source.clone(),
                    name: handle.name().unwrap_or_else(|| id.clone()),
                    preselected: kept.map_or_else(
                        || videos.iter().map(|v| v.file_id).collect(),
                        |k| k.into_iter().collect(),
                    ),
                    files: videos
                        .iter()
                        .map(|v| ChoiceFile {
                            file_id: v.file_id,
                            path: v.path.clone(),
                            episode: v.number.map(|_| v.label()),
                            len: v.len,
                        })
                        .collect(),
                };
                self.choosing.retain(|(c, _)| c.source != added.source);
                self.choosing.push((choice, handle));
                return Ok(());
            }
        }
        self.register(&added.source, handle, catalog_item, None)
            .await
    }

    /// Removes a torrent that was only loaded to look inside, unless something else uses it.
    async fn drop_unused(&self, handle: &TorrentHandle) -> anyhow::Result<()> {
        let id = handle.info_hash().as_string();
        let in_use = self.library.download(&id).is_some()
            || self
                .preloaded
                .values()
                .any(|(h, _)| h.info_hash() == handle.info_hash());
        if !in_use {
            self.engine.remove(handle, false).await?;
        }
        Ok(())
    }

    /// Puts a loaded torrent into the library (if new), plans its downloads and plays
    /// it when asked to.
    ///
    /// `files` replaces the show's chosen videos when given.
    async fn register(
        &mut self,
        source: &str,
        handle: TorrentHandle,
        catalog_item: Option<(CatalogItem, bool)>,
        files: Option<std::collections::BTreeSet<usize>>,
    ) -> anyhow::Result<()> {
        let id = handle.info_hash().as_string();
        self.loading.remove(&id);
        let mut videos = Engine::videos(&handle)?;
        let name = handle.name().unwrap_or_else(|| id.clone());

        // Magnets need peers just to learn the file list; keep a .torrent instead so
        // the show loads instantly on the next start, even with nobody online.
        if let Some(download) = self.library.download(&id)
            && download.source.starts_with("magnet:")
            && let Some(kept) = self
                .cache_magnet(&download.source.clone(), &handle, &id)
                .await
        {
            if let Some(download) = self.library.download_mut(&id) {
                download.source = kept;
            }
            self.dirty = true;
        }
        if self.library.download(&id).is_none() {
            let title = self.stream_targets.get(source).map(|t| t.title.clone());
            let mut source = self.keep_source(source, &id).await?;
            if source.starts_with("magnet:")
                && let Some(kept) = self.cache_magnet(&source, &handle, &id).await
            {
                source = kept;
            }
            self.library.add_download(
                Download {
                    id: id.clone(),
                    name,
                    source,
                    added_at: now_secs(),
                    ..Download::default()
                },
                title,
            );
            self.dirty = true;
        }
        if let (Some(files), Some(download)) = (files, self.library.download_mut(&id)) {
            download.files = Some(files);
            self.dirty = true;
        }
        // Which episode each file is, from all its videos (also moves progress an
        // older library kept by file index).
        if self.library.map_files(&id, &videos) {
            self.dirty = true;
        }
        if let Some(keep) = self.library.download(&id).and_then(|d| d.files.as_ref()) {
            videos.retain(|v| keep.contains(&v.file_id));
        }
        if let (Some((item, _)), Some(title)) = (&catalog_item, self.library.title_of_mut(&id))
            && title.metadata.is_none()
        {
            title.metadata = Some(Metadata {
                title: item.title.clone(),
                overview: item.description.clone(),
                poster_url: Some(item.poster_url.clone()),
                backdrop_url: None,
                year: item.year,
                ..Metadata::default()
            });
            item.title.clone_into(&mut title.name);
            self.dirty = true;
        }
        let first_video = videos.first().map(|v| v.file_id);
        let subtitles = match_subtitles(&videos, &Engine::files(&handle)?);
        self.loaded.insert(
            id.clone(),
            Loaded {
                handle,
                videos,
                subtitles,
            },
        );
        self.request_metadata(&id);
        self.apply_plan(&id).await?;
        if let Some(target) = self.stream_targets.remove(source) {
            return self.finish_stream(&id, source, target).await;
        }
        let play_now = matches!(catalog_item, Some((_, true))) | self.play_sources.remove(source);
        if let (true, Some(file_id)) = (play_now, first_video) {
            self.play(&id, file_id).await?;
        }

        if let Some((show, file_id)) = self.pending_play.take() {
            if show == id {
                self.play(&show, file_id).await?;
            } else {
                self.pending_play = Some((show, file_id));
            }
        }
        Ok(())
    }

    /// Local `.torrent` files are copied into the data folder so the show still loads
    /// after the original is moved or deleted.
    async fn keep_source(&self, source: &str, id: &str) -> anyhow::Result<String> {
        let path = Path::new(source);
        if source.contains("://")
            || source.starts_with("magnet:")
            || path.starts_with(&self.torrents_dir)
        {
            return Ok(source.to_owned());
        }
        tokio::fs::create_dir_all(&self.torrents_dir).await?;
        let kept = self.torrents_dir.join(format!("{id}.torrent"));
        tokio::fs::copy(path, &kept)
            .await
            .with_context(|| format!("saving a copy of {source}"))?;
        Ok(kept.to_string_lossy().into_owned())
    }

    /// Writes a `.torrent` for a magnet-added torrent (its info plus the magnet's
    /// trackers) and returns its path, or `None` when that is not possible.
    async fn cache_magnet(&self, magnet: &str, handle: &TorrentHandle, id: &str) -> Option<String> {
        let bytes = crate::webseed::torrent_file(
            &Engine::info_bytes(handle)?,
            &crate::webseed::magnet_trackers(magnet),
        );
        tokio::fs::create_dir_all(&self.torrents_dir).await.ok()?;
        let kept = self.torrents_dir.join(format!("{id}.torrent"));
        tokio::fs::write(&kept, bytes).await.ok()?;
        Some(kept.to_string_lossy().into_owned())
    }

    async fn handle_player(&mut self, event: PlayerEvent) -> anyhow::Result<()> {
        let Some((show, file_id)) = self.playing.clone() else {
            self.handle_direct_player(&event);
            return Ok(());
        };
        let threshold = self.library.settings.watched_threshold;
        if let Some((m_show, m_file, m)) = self.measurement.as_mut()
            && *m_show == show
            && *m_file == file_id
        {
            match event {
                PlayerEvent::Started => m.on_started(Instant::now()),
                PlayerEvent::Position { secs } => m.on_position(secs),
                PlayerEvent::Buffering { stalled } => m.on_buffering(stalled, Instant::now()),
                _ => {}
            }
        }
        match event {
            PlayerEvent::Started => self.position_trusted = true,
            PlayerEvent::Buffering { .. } => {}
            PlayerEvent::Position { .. } if !self.position_trusted => {}
            PlayerEvent::Position { secs } => {
                let crossed =
                    self.progress_mut(&show, file_id)?
                        .record_position(secs, threshold, now_secs());
                // Saved on the next tick (at most once a second), so the spot survives restarts.
                self.dirty = true;
                if crossed {
                    self.apply_plan(&show).await?;
                }
            }
            PlayerEvent::Duration { secs } => {
                self.progress_mut(&show, file_id)?.duration_secs = secs;
                self.dirty = true;
            }
            PlayerEvent::Finished => {
                self.finish_measurement();
                let entry = self.progress_mut(&show, file_id)?;
                entry.watched = true;
                entry.position_secs = 0.0;
                entry.last_watched_at = now_secs();
                self.dirty = true;
                let next = self.loaded.get(&show).and_then(|l| {
                    let index = l.videos.iter().position(|v| v.file_id == file_id)?;
                    l.videos.get(index + 1).map(|v| v.file_id)
                });
                match next {
                    Some(next) if self.library.settings.autoplay_next => {
                        self.play(&show, next).await?;
                    }
                    _ => {
                        self.playing = None;
                        self.apply_plan(&show).await?;
                    }
                }
            }
            PlayerEvent::Closed => {
                self.finish_measurement();
                self.playing = None;
                self.save();
                self.apply_plan(&show).await?;
            }
        }
        Ok(())
    }

    async fn on_tick(&mut self) -> anyhow::Result<()> {
        self.sample_swarms();
        self.expire_preloads().await;
        self.apply_all_plans().await?;
        if self.last_cleanup.elapsed() >= Duration::from_secs(60) {
            self.last_cleanup = Instant::now();
            self.clean_cache().await?;
        }
        if self.dirty {
            self.save();
        }
        self.publish();
        Ok(())
    }

    /// Records a second of swarm stats and refreshes piece maps for every loaded torrent.
    fn sample_swarms(&mut self) {
        for (id, loaded) in &self.loaded {
            let stats = Engine::stats(&loaded.handle);
            let history = self.history.entry(id.clone()).or_default();
            history.push_back(SwarmSample {
                down_mibps: stats.down_mibps,
                up_mibps: stats.up_mibps,
                peers: stats.peers,
                seeders: stats.seeders,
                connecting: stats.connecting,
            });
            while history.len() > HISTORY_SECS {
                history.pop_front();
            }
            let files: Vec<usize> = loaded.videos.iter().map(|v| v.file_id).collect();
            self.piece_cache.insert(
                id.clone(),
                self.engine.piece_maps(&loaded.handle, &files, 240),
            );
        }
        self.history.retain(|id, _| self.loaded.contains_key(id));
        self.piece_cache
            .retain(|id, _| self.loaded.contains_key(id));
    }

    /// Drops hover-fetched torrents the viewer did not open within two minutes,
    /// deleting what they downloaded.
    async fn expire_preloads(&mut self) {
        let expired: Vec<String> = self
            .preloaded
            .iter()
            .filter(|(_, (_, at))| at.elapsed() > Duration::from_secs(120))
            .map(|(source, _)| source.clone())
            .collect();
        for source in expired {
            if let Some((handle, _)) = self.preloaded.remove(&source)
                && let Err(e) = self.engine.remove(&handle, true).await
            {
                tracing::debug!(error = %e, "removing expired preload");
            }
        }
    }

    /// Closes the current playback measurement and logs it.
    fn finish_measurement(&mut self) {
        let Some((_, _, measurement)) = self.measurement.take() else {
            return;
        };
        let record = measurement.finish(Instant::now());
        if let Err(e) = lab::append(&self.lab_path, &record) {
            self.last_error = Some(format!("couldn't save lab record: {e:#}"));
        }
        self.lab_records.push(record);
    }

    fn strategy(&self) -> String {
        lab::strategy_label(
            self.library.settings.lookahead,
            self.library.settings.prefetch_whole_show,
        )
    }

    async fn play(&mut self, show: &str, file_id: usize) -> anyhow::Result<()> {
        if self.player.is_none() {
            anyhow::bail!(
                "the video player didn't start; check that mpv is installed (`brew install mpv`) and restart Sajilo"
            );
        }
        if self.loading.contains(show) {
            self.pending_play = Some((show.to_owned(), file_id));
            return Ok(());
        }
        let now = now_secs();
        if let Some(download) = self.library.download_mut(show) {
            download.last_used_at = now;
        }
        if let Some(title) = self.library.title_of_mut(show) {
            title.last_watched_at = now;
            self.dirty = true;
        }
        let was_deleted = self.library.is_deleted(show, file_id);
        if was_deleted && let Some(handle) = self.loaded.get(show).map(|l| l.handle.clone()) {
            // Bring the file back: re-add the torrent so librqbit re-checks it, then play.
            if let Some(player) = &self.player {
                player.stop()?;
            }
            self.playing = None;
            self.pending_play = Some((show.to_owned(), file_id));
            return self
                .reload_show(show, &handle, &BTreeSet::from([file_id]))
                .await;
        }
        self.playing_direct = None;
        let previous = self.playing.replace((show.to_owned(), file_id));
        self.apply_plan(show).await?;
        if let Some((previous_show, _)) = previous.filter(|(s, _)| s != show) {
            self.apply_plan(&previous_show).await?;
        }
        if !self.loaded.contains_key(show) {
            // Still loading; play once it is ready, and keep mpv silent meanwhile.
            if let Some(player) = &self.player {
                player.stop()?;
            }
            self.pending_play = self.playing.take();
            return Ok(());
        }

        let loaded = self.loaded.get(show).context("show is not loaded")?;
        let video = loaded
            .videos
            .iter()
            .find(|v| v.file_id == file_id)
            .context("no such episode")?;
        let torrent_id = loaded.handle.id();
        let url = stream_server::url(self.stream_addr, torrent_id, file_id, &video.path);
        let subtitle_urls: Vec<String> = loaded
            .subtitles
            .get(&file_id)
            .map(|subs| {
                subs.iter()
                    .map(|s| stream_server::url(self.stream_addr, torrent_id, s.file_id, &s.path))
                    .collect()
            })
            .unwrap_or_default();
        let name = self
            .display_name(show)
            .context("show is not in the library")?;
        let title = format!("{name} — {}", video.label());
        let start = self.library.progress(show, file_id).map_or(0.0, |p| {
            let near_end = p.duration_secs > 0.0
                && p.position_secs >= p.duration_secs * self.library.settings.watched_threshold;
            if p.watched || near_end || p.position_secs < 15.0 {
                0.0
            } else {
                p.position_secs - 5.0
            }
        });

        let stats = Engine::stats(&loaded.handle);
        let downloaded = stats.file_progress.get(file_id).copied().unwrap_or(0);
        let record = PlayRecord {
            at: now_secs(),
            title: name,
            episode: video.label(),
            strategy: self.strategy(),
            file_size: video.len,
            ready_fraction: ratio(downloaded, video.len),
            down_mibps_at_start: stats.down_mibps,
            hover_prefetched: self.hover_prefetched.remove(show),
            ..PlayRecord::default()
        };
        self.position_trusted = false;
        let measurement = Measurement::new(record, Instant::now(), start);
        self.finish_measurement();
        self.measurement = Some((show.to_owned(), file_id, measurement));

        let (subtitles, audio) = self.languages_for(self.library.title_of(show));
        if let Some(player) = &self.player {
            let languages = Languages {
                subtitles: &subtitles,
                audio: &audio,
            };
            player.load(&url, start, &title, &subtitle_urls, &languages)?;
        }
        Ok(())
    }

    /// Looks up artwork once per show, in the background: TMDB when a key is
    /// available (with episode names and stills for a series), else TVmaze or
    /// Wikipedia. Details found without TMDB are looked up again once a key exists.
    fn request_metadata(&mut self, show_id: &str) {
        let key = metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let (Some(show), Some(title)) = (
            self.library.download(show_id),
            self.library.title_of(show_id),
        ) else {
            return;
        };
        let complete = title
            .metadata
            .as_ref()
            .is_some_and(|m| key.is_none() || (m.tmdb_id.is_some() && m.imdb_id.is_some()));
        if complete || !self.meta_requested.insert(show_id.to_owned()) {
            return;
        }
        let previous = title.metadata.clone();
        let info = parse_release_name(&show.name);
        let is_series = self
            .loaded
            .get(show_id)
            .is_some_and(|l| l.videos.len() > 1 || l.videos.iter().any(|v| v.number.is_some()));
        let kind = if is_series || info.season.is_some() {
            Kind::Tv
        } else {
            Kind::Movie
        };
        let mut seasons: Vec<u32> = self
            .loaded
            .get(show_id)
            .map(|l| {
                l.videos
                    .iter()
                    .filter_map(|v| v.number.map(|n| n.season))
                    .collect()
            })
            .unwrap_or_default();
        seasons.sort_unstable();
        seasons.dedup();
        let (tx, id) = (self.meta_tx.clone(), show_id.to_owned());
        tokio::spawn(async move {
            let found = find_metadata(key.as_deref(), &info.title, info.year, kind, &seasons).await;
            // Keep what was already known when a fresh TMDB lookup finds nothing.
            let found = match found {
                Ok(None) => Ok(previous),
                other => other,
            };
            let _closed_receiver_is_fine = tx.send((id, found)).await;
        });
    }

    fn handle_metadata(
        &mut self,
        show_id: &str,
        found: anyhow::Result<Option<Metadata>>,
    ) -> anyhow::Result<()> {
        let found = found.with_context(|| format!("couldn't fetch artwork for {show_id}"))?;
        let Some(found) = found else {
            return Ok(());
        };
        let tmdb_id = found.tmdb_id;
        if let Some(title) = self.library.title_of_mut(show_id) {
            if !found.title.is_empty() {
                found.title.clone_into(&mut title.name);
            }
            if found.imdb_id.is_some() {
                title.imdb_id.clone_from(&found.imdb_id);
            }
            title.metadata = Some(found);
            self.dirty = true;
        }
        // Identified: give the title its canonical id, joining other torrents of it.
        // Only titles still known by their torrent: an IMDb id from an add-on stays.
        let local = self
            .library
            .title_of(show_id)
            .filter(|t| t.id.starts_with("local:"))
            .map(|t| t.kind);
        if let (Some(tmdb_id), Some(kind)) = (tmdb_id, local) {
            self.library
                .rekey_title(show_id, &format!("tmdb:{}:{tmdb_id}", kind.tmdb()), kind);
        }
        Ok(())
    }

    async fn apply_all_plans(&mut self) -> anyhow::Result<()> {
        let ids: Vec<String> = self.loaded.keys().cloned().collect();
        let mut first_error = None;
        for id in ids {
            if let Err(e) = self.apply_plan(&id).await {
                first_error.get_or_insert(e);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Selects the files the planner wants and deletes the ones it is done with.
    async fn apply_plan(&mut self, show_id: &str) -> anyhow::Result<()> {
        let (Some(loaded), Some(title)) =
            (self.loaded.get(show_id), self.library.title_of(show_id))
        else {
            return Ok(());
        };
        let states: Vec<EpisodeState> = loaded
            .videos
            .iter()
            .map(|v| EpisodeState {
                file_id: v.file_id,
                watched: self
                    .library
                    .progress(show_id, v.file_id)
                    .is_some_and(|p| p.watched),
                deleted: self.library.is_deleted(show_id, v.file_id),
            })
            .collect();
        // An episode waiting to play (its torrent is reloading) counts as playing, so
        // it is downloaded rather than cleaned up again.
        let playing = self
            .playing
            .as_ref()
            .or(self.pending_play.as_ref())
            .filter(|(s, _)| s == show_id)
            .map(|(_, f)| *f);
        let settings = &self.library.settings;
        let lookahead = title.lookahead.unwrap_or(if settings.prefetch_whole_show {
            usize::MAX
        } else {
            settings.lookahead
        });
        let plan = planner::plan(
            &states,
            playing,
            Policy {
                lookahead,
                delete_watched: settings.delete_watched && !title.keep_downloaded,
            },
        );
        let handle = loaded.handle.clone();

        // A cleaned-up episode only comes back when the viewer plays it (see `play`);
        // reviving it here re-added the torrent every tick and fought the cleanup.
        let deleted: HashSet<usize> = states
            .iter()
            .filter(|s| s.deleted)
            .map(|s| s.file_id)
            .collect();

        // Subtitle files are tiny; fetch them along with their episodes.
        let mut download: HashSet<usize> = plan
            .download
            .iter()
            .copied()
            .filter(|f| !deleted.contains(f))
            .collect();
        for file_id in &plan.download {
            if let Some(subs) = loaded.subtitles.get(file_id) {
                download.extend(subs.iter().map(|s| s.file_id));
            }
        }
        self.engine.select_files(&handle, &download).await?;
        for file_id in plan.delete {
            Engine::delete_file(&handle, file_id).await?;
            tracing::info!(show = show_id, file_id, "deleted watched episode");
            if let Some(download) = self.library.download_mut(show_id) {
                download.deleted.insert(file_id);
            }
            self.dirty = true;
        }
        Ok(())
    }

    /// librqbit still believes it has a deleted file's pieces, so to download it again
    /// the torrent is removed (keeping files) and added back, which re-checks the data.
    async fn reload_show(
        &mut self,
        show_id: &str,
        handle: &TorrentHandle,
        revive: &BTreeSet<usize>,
    ) -> anyhow::Result<()> {
        if let Some(download) = self.library.download_mut(show_id) {
            for file_id in revive {
                download.deleted.remove(file_id);
            }
        }
        self.dirty = true;
        self.loaded.remove(show_id);
        self.loading.insert(show_id.to_owned());
        self.engine.remove(handle, false).await?;
        let source = self
            .library
            .download(show_id)
            .context("show is not in the library")?
            .source
            .clone();
        self.spawn_add(source);
        Ok(())
    }

    /// Marks one video, or every known one, watched or unwatched.
    async fn set_video_watched(
        &mut self,
        title_id: &str,
        video_key: Option<&str>,
        watched: bool,
    ) -> anyhow::Result<()> {
        let Some(title) = self.library.title(title_id) else {
            return Ok(());
        };
        let keys = video_key.map_or_else(
            || titles::watch_order(title, self.library.downloads_of(title_id)),
            |k| vec![k.to_owned()],
        );
        let now = now_secs();
        if let Some(title) = self.library.title_mut(title_id) {
            for key in keys {
                let entry = title.progress.entry(key).or_default();
                entry.watched = watched;
                entry.position_secs = 0.0;
                entry.last_watched_at = now;
            }
            title.last_watched_at = now;
        }
        self.dirty = true;
        let ids: Vec<String> = self
            .library
            .downloads_of(title_id)
            .map(|d| d.id.clone())
            .collect();
        for id in ids {
            self.apply_plan(&id).await?;
        }
        Ok(())
    }

    /// What is playing, as a Stremio video id (`tt…` or `tt…:1:2`), when its title
    /// has an `IMDb` id.
    fn playing_video(&self) -> Option<(crate::library::TitleKind, String)> {
        let (title, key) = if let Some((download, file)) = &self.playing {
            let key = self.library.download(download)?.video_key(*file);
            (self.library.title_of(download)?, key)
        } else {
            let (title, key) = self.playing_direct.as_ref()?;
            (self.library.title(title)?, key.clone())
        };
        let imdb = title
            .imdb_id
            .clone()
            .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()))?;
        let video_id = match crate::library::parse_episode_key(&key) {
            Some((season, episode)) => format!("{imdb}:{season}:{episode}"),
            None => imdb,
        };
        Some((title.kind, video_id))
    }

    fn set_title_list(&mut self, title_id: &str, list: TitleList, on: bool) {
        if on
            && self.library.title(title_id).is_none()
            && let Some(title) = self
                .detail
                .title
                .as_ref()
                .filter(|_| self.detail.id == title_id)
        {
            let mut title = title.clone();
            title.added_at = now_secs();
            self.library.add_title(title);
        }
        let Some(title) = self.library.title_mut(title_id) else {
            return;
        };
        match list {
            TitleList::Watchlist => title.watchlist = on,
            TitleList::Favorites => title.favorite = on,
        }
        // A title kept only for a list leaves the library with it.
        let unused = !title.watchlist
            && !title.favorite
            && title.progress.is_empty()
            && self.library.downloads_of(title_id).next().is_none();
        if unused {
            self.library.remove_title(title_id);
        }
        self.dirty = true;
    }

    async fn remove_title(&mut self, title_id: &str, delete_files: bool) -> anyhow::Result<()> {
        let ids: Vec<String> = self
            .library
            .downloads_of(title_id)
            .map(|d| d.id.clone())
            .collect();
        for id in ids {
            self.remove_show(&id, delete_files).await?;
        }
        self.library.remove_title(title_id);
        if self
            .playing_direct
            .as_ref()
            .is_some_and(|(t, _)| t == title_id)
        {
            self.playing_direct = None;
        }
        self.dirty = true;
        Ok(())
    }

    /// Bytes a download's videos take on disk now.
    fn bytes_on_disk(&self, download_id: &str) -> u64 {
        let Some(loaded) = self.loaded.get(download_id) else {
            return 0;
        };
        let stats = Engine::stats(&loaded.handle);
        loaded
            .videos
            .iter()
            .filter(|v| !self.library.is_deleted(download_id, v.file_id))
            .map(|v| stats.file_progress.get(v.file_id).copied().unwrap_or(0))
            .sum()
    }

    /// Deletes the least recently used downloads once they pass the size limit in
    /// Settings. A title keeps its progress; only its files go.
    async fn clean_cache(&mut self) -> anyhow::Result<()> {
        let limit_gb = self.library.settings.cache_limit_gb;
        if limit_gb == 0 {
            return Ok(());
        }
        let busy: HashSet<&str> = self
            .playing
            .iter()
            .chain(self.pending_play.iter())
            .map(|(s, _)| s.as_str())
            .chain(self.loading.iter().map(String::as_str))
            .collect();
        let cached: Vec<planner::Cached<'_>> = self
            .library
            .downloads
            .iter()
            .map(|d| {
                let title = self.library.title(&d.title_id);
                planner::Cached {
                    id: &d.id,
                    bytes: self.bytes_on_disk(&d.id),
                    last_used_at: d
                        .last_used_at
                        .max(d.added_at)
                        .max(title.map_or(0, |t| t.last_watched_at)),
                    pinned: busy.contains(d.id.as_str())
                        || title.is_some_and(|t| t.keep_downloaded),
                }
            })
            .collect();
        let gone: Vec<String> = planner::evict(&cached, u64::from(limit_gb) * 1_000_000_000)
            .into_iter()
            .map(str::to_owned)
            .collect();
        for id in gone {
            tracing::info!(download = %id, "cache over its limit; deleting the least recently used download");
            if let Some(loaded) = self.loaded.remove(&id) {
                self.engine.remove(&loaded.handle, true).await?;
            }
            if let Some(download) = self.library.evict_download(&id)
                && Path::new(&download.source).starts_with(&self.torrents_dir)
            {
                let _already_gone_is_fine = tokio::fs::remove_file(&download.source).await;
            }
            self.dirty = true;
        }
        Ok(())
    }

    /// Library titles for Home and the Library page.
    fn title_views(&self) -> Vec<TitleView> {
        self.library
            .titles
            .iter()
            .map(|title| {
                let downloads: Vec<&Download> = self.library.downloads_of(&title.id).collect();
                let order = titles::watch_order(title, downloads.iter().copied());
                let meta = title.metadata.clone().unwrap_or_default();
                let up_next = titles::up_next(title, &order).map(|next| {
                    let key = next.key().to_owned();
                    let progress = title.progress.get(&key).cloned().unwrap_or_default();
                    let episode = crate::library::parse_episode_key(&key)
                        .and_then(|(s, e)| meta.episode(s, e));
                    VideoRef {
                        label: if title.kind == crate::library::TitleKind::Movie {
                            String::new()
                        } else {
                            episode_label(&key)
                        },
                        name: episode
                            .map(|e| e.name.clone())
                            .filter(|n| !n.is_empty() && !is_placeholder_name(n)),
                        still_url: episode.and_then(|e| e.still_url.clone()),
                        position_secs: progress.position_secs,
                        duration_secs: progress.duration_secs,
                        resume: matches!(next, titles::UpNext::Resume(_)),
                        key,
                    }
                });
                TitleView {
                    id: title.id.clone(),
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
                    watchlist: title.watchlist,
                    favorite: title.favorite,
                    download: downloads
                        .iter()
                        .max_by_key(|d| d.added_at)
                        .map(|d| d.id.clone()),
                    bytes_on_disk: downloads.iter().map(|d| self.bytes_on_disk(&d.id)).sum(),
                    up_next,
                    watched: titles::watched_count(title, &order),
                    total: order.len(),
                }
            })
            .collect()
    }

    async fn remove_show(&mut self, show_id: &str, delete_files: bool) -> anyhow::Result<()> {
        if self.playing.as_ref().is_some_and(|(s, _)| s == show_id) {
            self.playing = None;
        }
        if let Some(loaded) = self.loaded.remove(show_id) {
            self.engine.remove(&loaded.handle, delete_files).await?;
        }
        if let Some(show) = self.library.remove_download(show_id)
            && Path::new(&show.source).starts_with(&self.torrents_dir)
        {
            let _already_gone_is_fine = tokio::fs::remove_file(&show.source).await;
        }
        self.dirty = true;
        Ok(())
    }

    fn progress_mut(
        &mut self,
        show: &str,
        file_id: usize,
    ) -> anyhow::Result<&mut crate::library::Progress> {
        self.library
            .progress_mut(show, file_id)
            .context("show is not in the library")
    }

    fn save(&mut self) {
        match self.library.save(&self.library_path) {
            Ok(()) => self.dirty = false,
            Err(e) => self.last_error = Some(format!("couldn't save library: {e:#}")),
        }
    }

    fn publish(&mut self) {
        self.last_publish = Instant::now();
        let shows = self
            .library
            .downloads
            .iter()
            .map(|show| self.show_view(show))
            .collect();
        let adding = self
            .adding
            .iter()
            .map(|s| {
                self.pending_catalog
                    .get(s)
                    .map_or_else(|| shorten(s), |(item, _)| item.title.clone())
            })
            .collect();
        let lab = LabView {
            summary: lab::summarize(&self.lab_records),
            recent: self.lab_records.iter().rev().take(50).cloned().collect(),
            current_strategy: self.strategy(),
            log_path: self.lab_path.display().to_string(),
        };
        let titles = self.title_views();
        self.snapshot.send_replace(Snapshot {
            titles,
            shows,
            adding,
            settings: self.library.settings.clone(),
            player_ready: self.player.is_some(),
            now_playing: self.playing.clone(),
            last_error: self.last_error.clone(),
            ready: true,
            discover: self.discover.clone(),
            search: self.search.clone(),
            server: self.server_status.clone(),
            addons: self.addons_view(),
            streams: self.streams.clone(),
            title_search: self.title_search.clone(),
            detail: self.detail_view(),
            addon_shelves: self.addon_shelves.clone(),
            now_playing_direct: self.playing_direct.clone(),
            lab,
            subtitle_search: self.subtitle_search.clone(),
            choosing: self.choosing.iter().map(|(c, _)| c.clone()).collect(),
        });
    }

    #[expect(
        clippy::too_many_lines,
        reason = "builds one view struct field by field"
    )]
    fn show_view(&self, show: &Download) -> ShowView {
        let info = parse_release_name(&show.name);
        let title = self.library.title(&show.title_id);
        let meta = title.and_then(|t| t.metadata.clone()).unwrap_or_default();
        let mut view = ShowView {
            lookahead: title.and_then(|t| t.lookahead),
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
            episodes: Vec::new(),
        };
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
        let episodes = loaded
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
                }
            })
            .collect::<Vec<EpisodeView>>();
        view.next_up = episodes
            .iter()
            .find(|e| e.playing)
            .or_else(|| episodes.iter().find(|e| !e.watched))
            .map(|e| e.file_id);
        // Several videos, or even one whose name carries an episode number (a single
        // episode picked from a season pack), make it a series.
        view.is_series = episodes.len() > 1 || episodes.iter().any(|e| e.episode.is_some());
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

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a 0–1 fraction for display"
)]
fn ratio(part: u64, whole: u64) -> f32 {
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
fn episode_label(video_key: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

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
