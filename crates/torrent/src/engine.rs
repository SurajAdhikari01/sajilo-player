//! A thin layer over librqbit: adding torrents, choosing files, reading stats.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context as _;
use librqbit::api::TorrentIdOrHash;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, Api, ConnectionOptions, DhtSessionConfig,
    ListenerMode, ListenerOptions, ManagedTorrent, Session, SessionOptions,
    SessionPersistenceConfig, TorrentStatsState,
};

use crate::episode::{VideoFile, order_episodes};

/// Bytes fetched early from the start of a video: headers, an MP4's `moov` atom
/// when it comes first, an MKV's segment info and tracks.
pub const PRIME_HEAD: u64 = 4 * 1024 * 1024;
/// Bytes fetched early from the end of a video: an MP4's `moov` atom when it comes
/// last, an MKV's cues (its seek index).
pub const PRIME_TAIL: u64 = 2 * 1024 * 1024;
/// Longest a priming read may wait for its pieces before giving up. Each read
/// holds one of the session's stream permits while it waits.
const PRIME_TIMEOUT: Duration = Duration::from_secs(60);

/// Permits librqbit hands out to streams, torrent adds, piece-map writes and
/// upload reads, shared by the whole session (its `runtime_worker_threads`).
///
/// A stream holds its permit for as long as it is open, so librqbit's default
/// of 8 ran out during a start-up race with pre-warms: the player's own request
/// and new torrents then waited for priming reads to finish or time out.
pub const STREAM_PERMITS: usize = 64;

/// Opening a stream that waits longer than this for a permit is logged.
const SLOW_STREAM_OPEN: Duration = Duration::from_secs(1);

/// Public trackers added to every torrent that isn't private.
///
/// Long-lived ones that answer quickly. A magnet from an indexer often names few trackers, or
/// dead ones. These find peers, and the file list, sooner than the DHT alone.
pub const PUBLIC_TRACKERS: &[&str] = &[
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.demonii.com:1337/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://exodus.desync.com:6969/announce",
    "udp://explodie.org:6969/announce",
    "udp://tracker.dler.org:6969/announce",
    "udp://opentracker.io:6969/announce",
    "udp://tracker.tiny-vps.com:6969/announce",
    "http://tracker.opentrackr.org:1337/announce",
];

/// How peers connect, in and out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerTransport {
    /// TCP and uTP: outgoing connections try both and keep the first to answer,
    /// and peers can reach Sajilo over either.
    #[default]
    TcpAndUtp,
    /// TCP only.
    Tcp,
}

/// How the torrent session reaches the network.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Network {
    /// Network interface to bind all torrent traffic to (a VPN's, say).
    pub bind_device: Option<String>,
    /// `socks5://` proxy for peers and trackers. With one set, Sajilo doesn't
    /// listen for incoming peers: they would arrive around the proxy.
    pub socks5_proxy: Option<String>,
    /// How peers connect.
    pub transport: PeerTransport,
    /// Add [`PUBLIC_TRACKERS`] to torrents that aren't private.
    pub public_trackers: bool,
}

/// The listeners to try in turn: the saved port, any port, TCP alone, then none
/// at all. A port another app holds, or a network that refuses UDP, never stops
/// the session from starting.
fn listener_attempts(
    transport: PeerTransport,
    saved_port: Option<u16>,
) -> Vec<Option<ListenerOptions>> {
    let listen = |mode: ListenerMode, port: u16| {
        Some(ListenerOptions {
            mode,
            listen_addr: (std::net::Ipv6Addr::UNSPECIFIED, port).into(),
            enable_upnp_port_forwarding: true,
            ..ListenerOptions::default()
        })
    };
    let mode = match transport {
        PeerTransport::TcpAndUtp => ListenerMode::TcpAndUtp,
        PeerTransport::Tcp => ListenerMode::TcpOnly,
    };
    let mut attempts = Vec::new();
    if let Some(port) = saved_port.filter(|&p| p != 0) {
        attempts.push(listen(mode, port));
    }
    attempts.push(listen(mode, 0));
    if !matches!(mode, ListenerMode::TcpOnly) {
        attempts.push(listen(ListenerMode::TcpOnly, 0));
    }
    attempts.push(None);
    attempts
}

/// The port peers reached Sajilo on last time, so the DHT and trackers keep
/// pointing at it across restarts.
async fn saved_listen_port(state_dir: &Path) -> Option<u16> {
    tokio::fs::read_to_string(state_dir.join(LISTEN_PORT_FILE))
        .await
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Drops the files Sajilo deleted from the saved piece maps, so librqbit's
/// sample check doesn't find them missing and re-check whole torrents.
async fn forget_deleted(state_dir: &Path, deleted: &HashMap<String, BTreeSet<usize>>) {
    for (info_hash, files) in deleted.iter().filter(|(_, f)| !f.is_empty()) {
        if let Err(e) = forget_saved_pieces(state_dir, info_hash, files).await {
            tracing::warn!(
                info_hash,
                error = format!("{e:#}"),
                "updating a saved piece map"
            );
        }
    }
}

/// Where [`saved_listen_port`] is kept, in the session's state folder.
const LISTEN_PORT_FILE: &str = "listen-port";

/// A torrent that is loaded in the session.
pub type TorrentHandle = Arc<ManagedTorrent>;

/// Transfer numbers for one torrent at a moment in time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TransferStats {
    /// Bytes downloaded and verified for each file, indexed by file id.
    pub file_progress: Vec<u64>,
    /// Download speed in MiB/s.
    pub down_mibps: f64,
    /// Upload speed in MiB/s.
    pub up_mibps: f64,
    /// Peers currently connected.
    pub peers: u32,
    /// Connected peers that have the whole torrent.
    pub seeders: u32,
    /// Peers being connected to right now.
    pub connecting: u32,
    /// Peers known from trackers, DHT and other peers.
    pub seen: u32,
    /// Error reported by librqbit, if the torrent stopped on one.
    pub error: Option<String>,
    /// Total bytes uploaded by this torrent.
    pub uploaded_bytes: u64,
    /// Total bytes downloaded and verified by this torrent.
    pub downloaded_bytes: u64,
    /// True when librqbit reports all selected files finished.
    pub finished: bool,
}

/// Which pieces of one file are on disk, squeezed into a fixed number of cells.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PieceMap {
    /// How full each cell is, 0 (nothing) to 255 (every piece in the cell).
    pub cells: Vec<u8>,
    /// Number of pieces the file spans.
    pub pieces: u32,
    /// Size of one piece in bytes.
    pub piece_len: u32,
}

/// The torrent session that downloads and serves everything.
#[derive(Clone)]
pub struct Engine {
    session: Arc<Session>,
    /// Latest byte offset the player read, per (torrent id, file id).
    read_heads: Arc<Mutex<HashMap<(usize, usize), u64>>>,
    /// Files whose start and end are being or were fetched early, per (torrent id,
    /// file id), with the reads still running.
    primed: Arc<Mutex<HashMap<(usize, usize), Vec<tokio::task::AbortHandle>>>>,
    /// Where the session keeps its torrents and their piece maps.
    state_dir: PathBuf,
    /// Torrents added only to try them (start-up races, pre-warms), which
    /// [`Engine::discard`] may delete.
    speculative: Arc<Mutex<Speculative>>,
    /// How many streams are open and how long opening them waited.
    streams: Arc<StreamCounters>,
    /// The VPN guard paused everything: nothing may start until it is over.
    held: Arc<std::sync::atomic::AtomicBool>,
    /// People known to have a torrent, by its info hash, to ask right away.
    known: Arc<Mutex<HashMap<String, Vec<SocketAddr>>>>,
}

/// The most people kept in mind for one torrent.
const MOST_KNOWN: usize = 12;

/// The info hash a magnet link names, as 40 lowercase hex characters.
fn magnet_hash(source: &str) -> Option<String> {
    let lower = source.to_ascii_lowercase();
    let hash = lower
        .strip_prefix("magnet:")?
        .split_once("btih:")?
        .1
        .get(..40)?;
    hash.bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then(|| hash.to_owned())
}

/// Why nothing starts while the VPN guard holds the engine.
const HELD: &str =
    "Your VPN is off, so Sajilo is not connecting to anyone. Turn it on and try again.";

/// Streams open in the session, for diagnosing waits on librqbit's permits.
#[derive(Debug, Default)]
struct StreamCounters {
    open: std::sync::atomic::AtomicUsize,
    peak_open: std::sync::atomic::AtomicUsize,
    peak_wait_ms: std::sync::atomic::AtomicU64,
}

/// The most streams open at once and the longest wait to open one, since the
/// last [`Engine::take_stream_peaks`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamPeaks {
    /// Most streams open at the same time.
    pub open: usize,
    /// Longest wait, in milliseconds, for librqbit to open a stream.
    pub wait_ms: u64,
}

/// What a librqbit file stream can do; its type isn't exported.
trait ReadSeek: tokio::io::AsyncRead + tokio::io::AsyncSeek + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncSeek + Send> ReadSeek for T {}

/// A file stream of a torrent, counted while it is open.
///
/// librqbit downloads the pieces ahead of where it reads first. It holds one
/// of the session's [`STREAM_PERMITS`] until dropped.
pub struct EngineStream {
    inner: std::pin::Pin<Box<dyn ReadSeek>>,
    len: u64,
    counters: Arc<StreamCounters>,
}

impl EngineStream {
    /// The file's length in bytes.
    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    /// Whether the file is empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Drop for EngineStream {
    fn drop(&mut self) {
        self.counters
            .open
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl tokio::io::AsyncRead for EngineStream {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        self.inner.as_mut().poll_read(cx, buf)
    }
}

impl tokio::io::AsyncSeek for EngineStream {
    fn start_seek(
        mut self: std::pin::Pin<&mut Self>,
        position: std::io::SeekFrom,
    ) -> std::io::Result<()> {
        self.inner.as_mut().start_seek(position)
    }

    fn poll_complete(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<u64>> {
        self.inner.as_mut().poll_complete(cx)
    }
}

/// Opens a counted stream of `file_id` that queues `readahead` bytes past its
/// read position, logging when librqbit made it wait. A `background` stream's
/// pieces come after every player stream's next bytes.
async fn open_stream(
    counters: &Arc<StreamCounters>,
    handle: TorrentHandle,
    file_id: usize,
    readahead: u64,
    background: bool,
) -> anyhow::Result<EngineStream> {
    use std::sync::atomic::Ordering;
    let asked = std::time::Instant::now();
    let torrent_id = handle.id();
    let stream = if background {
        handle.stream_in_background(file_id, readahead).await?
    } else {
        handle.stream_with_readahead(file_id, readahead).await?
    };
    let len = stream.len();
    let inner: std::pin::Pin<Box<dyn ReadSeek>> = Box::pin(stream);
    let waited = asked.elapsed();
    let open = counters.open.fetch_add(1, Ordering::Relaxed) + 1;
    counters.peak_open.fetch_max(open, Ordering::Relaxed);
    counters.peak_wait_ms.fetch_max(
        u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
        Ordering::Relaxed,
    );
    if waited >= SLOW_STREAM_OPEN {
        tracing::warn!(
            torrent_id,
            file_id,
            waited_ms = waited.as_millis(),
            open,
            "opening a stream waited"
        );
    }
    Ok(EngineStream {
        inner,
        len,
        counters: Arc::clone(counters),
    })
}

/// Who owns the torrents that races and pre-warms add. librqbit hands back the
/// existing torrent when one is added twice, so a race candidate can be the very
/// torrent a library download uses: deleting the loser must not delete that.
#[derive(Debug, Default)]
struct Speculative {
    /// Torrent id to who holds it.
    held: HashMap<usize, Held>,
    /// Torrents the library took over: never deleted as speculative.
    adopted: HashSet<usize>,
}

/// How races and pre-warms hold one torrent.
#[derive(Debug, Default)]
struct Held {
    /// How many of them hold it.
    count: usize,
    /// One of them brought it into the session, so it is theirs to delete.
    ours: bool,
}

impl Speculative {
    /// A race or pre-warm got torrent `id`; `fresh` when the session didn't
    /// have it before. One it already had belongs to someone else, unless
    /// another race or pre-warm brought it (which may only be reported later:
    /// the one that found it there can hear back first).
    fn added(&mut self, id: usize, fresh: bool) {
        if self.adopted.contains(&id) {
            return;
        }
        let held = self.held.entry(id).or_default();
        held.count += 1;
        held.ours |= fresh;
    }

    /// The library took torrent `id` over: it is never deleted as speculative.
    fn adopt(&mut self, id: usize) {
        self.held.remove(&id);
        self.adopted.insert(id);
    }

    /// Torrent `id` left the session.
    fn removed(&mut self, id: usize) {
        self.held.remove(&id);
        self.adopted.remove(&id);
    }

    /// A race or pre-warm let go of torrent `id`: true when that was the last
    /// holder and nothing adopted it, so its files can go.
    fn release(&mut self, id: usize) -> bool {
        let Some(held) = self.held.get_mut(&id) else {
            return false;
        };
        held.count = held.count.saturating_sub(1);
        if held.count > 0 {
            return false;
        }
        self.held.remove(&id).is_some_and(|h| h.ours)
    }
}

impl Engine {
    /// Starts a session writing into `download_dir`, remembering its torrents and
    /// which pieces they have in `state_dir`.
    ///
    /// With that state (fast resume), torrents come back on the next start without
    /// re-hashing everything on disk: only a sample of pieces is checked, and a
    /// full check runs only when that sample finds data missing.
    ///
    /// `deleted` lists, per info hash, the files Sajilo removed from disk. Their
    /// pieces are dropped from the saved piece maps first: a map that still claims
    /// them fails librqbit's sample check and costs a full re-check of the torrent.
    ///
    /// # Errors
    /// Fails when a folder cannot be created or the session cannot start (for
    /// example when no port can be bound).
    pub async fn start(
        download_dir: PathBuf,
        state_dir: PathBuf,
        deleted: &HashMap<String, BTreeSet<usize>>,
    ) -> anyhow::Result<Self> {
        let network = Network {
            public_trackers: true,
            ..Network::default()
        };
        Self::start_with_vpn(download_dir, state_dir, deleted, network).await
    }

    /// Starts a torrent session reaching the network as `network` says: bound
    /// to an interface and/or through a `socks5h://` proxy, listening for peers
    /// when there is no proxy.
    ///
    /// # Errors
    /// Fails when a folder cannot be created or the session cannot start (for
    /// example when the bound device does not exist).
    #[expect(clippy::too_many_lines, reason = "one flat list of session options")]
    pub async fn start_with_vpn(
        download_dir: PathBuf,
        state_dir: PathBuf,
        deleted: &HashMap<String, BTreeSet<usize>>,
        network: Network,
    ) -> anyhow::Result<Self> {
        let Network {
            bind_device: bind_device_name,
            socks5_proxy,
            transport,
            public_trackers,
        } = network;
        // macOS starts apps with room for 256 open files. Torrents keep every
        // file of theirs open, so a few seasons use that up: then torrents
        // stop loading and the session can't be saved.
        match librqbit::try_increase_nofile_limit() {
            Ok(limit) => tracing::debug!(limit, "open files allowed"),
            Err(e) => tracing::warn!(error = %e, "raising the open-file limit"),
        }
        for dir in [&download_dir, &state_dir] {
            tokio::fs::create_dir_all(dir)
                .await
                .with_context(|| format!("creating {}", dir.display()))?;
        }
        forget_deleted(&state_dir, deleted).await;
        let proxy_url = socks5_proxy
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let device = bind_device_name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let trackers: HashSet<reqwest::Url> = if public_trackers {
            PUBLIC_TRACKERS
                .iter()
                .filter_map(|t| t.parse().ok())
                .collect()
        } else {
            HashSet::new()
        };
        let options = |dht_port: Option<u16>, listen: Option<ListenerOptions>| SessionOptions {
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json {
                folder: Some(state_dir.clone()),
            }),
            dht: Some(dht_options(&state_dir, dht_port)),
            bind_device_name: device.clone(),
            connect: proxy_url.clone().map(|url| ConnectionOptions {
                proxy_url: Some(url),
                ..ConnectionOptions::default()
            }),
            runtime_worker_threads: Some(STREAM_PERMITS),
            listen,
            trackers: trackers.clone(),
            ..SessionOptions::default()
        };
        // Through a proxy, peers can't reach Sajilo, and must not try.
        let listeners = if proxy_url.is_some() {
            vec![None]
        } else {
            listener_attempts(transport, saved_listen_port(&state_dir).await)
        };
        let mut dht_port = None;
        let mut listeners = listeners.into_iter().peekable();
        let session = loop {
            let listen = listeners.next().flatten();
            let last = listeners.peek().is_none();
            match Session::new_with_opts(download_dir.clone(), options(dht_port, listen.clone()))
                .await
            {
                Ok(session) => break session,
                // The saved DHT port is taken (another copy or another torrent
                // app): take any free port rather than not starting at all.
                Err(e) if dht_port.is_none() && format!("{e:#}").contains("DHT") => {
                    tracing::warn!(error = format!("{e:#}"), "DHT port busy, using another");
                    dht_port = Some(0);
                    // Try the same listener again with the new DHT port.
                    listeners = std::iter::once(listen)
                        .chain(listeners)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .peekable();
                }
                Err(e) if !last && format!("{e:#}").contains("listen") => {
                    tracing::warn!(
                        error = format!("{e:#}"),
                        "can't listen for peers that way; trying the next"
                    );
                }
                Err(e) => return Err(e).context("starting torrent session"),
            }
        };
        if let Some(port) = session.announce_port()
            && let Err(e) =
                tokio::fs::write(state_dir.join(LISTEN_PORT_FILE), port.to_string()).await
        {
            tracing::warn!(error = %e, "saving the listen port");
        }
        tracing::info!(
            listen = ?session.listen_addr(),
            trackers = trackers.len(),
            "torrent session started"
        );
        Ok(Self {
            session,
            read_heads: Arc::default(),
            primed: Arc::default(),
            state_dir,
            speculative: Arc::default(),
            held: Arc::default(),
            streams: Arc::default(),
            known: Arc::default(),
        })
    }

    /// The port other people's torrent apps, and the viewer's other devices,
    /// reach this one at.
    #[must_use]
    pub fn listen_port(&self) -> Option<u16> {
        self.session.listen_addr().map(|at| at.port())
    }

    /// Says who is known to have the torrent `info_hash`. They are asked first:
    /// at once when it runs, else as soon as it is added.
    pub fn introduce(&self, info_hash: &str, peers: &[SocketAddr]) {
        let hash = info_hash.to_ascii_lowercase();
        if let Ok(mut known) = self.known.lock() {
            let list = known.entry(hash.clone()).or_default();
            list.retain(|at| !peers.contains(at));
            list.splice(0..0, peers.iter().copied());
            list.truncate(MOST_KNOWN);
        }
        let live = TorrentIdOrHash::parse(&hash)
            .ok()
            .and_then(|id| self.session.get(id))
            .and_then(|handle| handle.live());
        for peer in live.iter().flat_map(|_| peers) {
            if let Some(Err(e)) = live.as_ref().map(|live| live.meet_peer(*peer)) {
                tracing::debug!(error = %e, "asking a known peer");
            }
        }
    }

    /// Who is known to have the torrent of a magnet link.
    fn known_for(&self, source: &str) -> Option<Vec<SocketAddr>> {
        let hash = magnet_hash(source)?;
        self.known.lock().ok()?.get(&hash).cloned()
    }

    /// A magnet link to a loaded torrent, with its trackers.
    #[must_use]
    pub fn magnet(handle: &TorrentHandle) -> String {
        let mut link = format!("magnet:?xt=urn:btih:{}", handle.info_hash().as_string());
        for tracker in &handle.shared().trackers {
            link.push_str("&tr=");
            link.push_str(&crate::deeplink::encode(tracker.as_str()));
        }
        link
    }

    /// The people who sent the most of a torrent and are still there.
    #[must_use]
    pub fn best_peers(handle: &TorrentHandle) -> Vec<SocketAddr> {
        let mut peers = handle
            .live()
            .map(|live| live.working_peers())
            .unwrap_or_default();
        peers.retain(|(at, sent)| *sent > 0 && !crate::linked::is_home(at.ip()));
        peers.sort_by_key(|(_, sent)| std::cmp::Reverse(*sent));
        peers
            .into_iter()
            .take(MOST_KNOWN)
            .map(|(at, _)| at)
            .collect()
    }

    /// Opens a stream of `file_id` that reads it as it downloads, for playback.
    /// librqbit fetches the pieces ahead of the read position first, about
    /// [`planner::READAHEAD_SECS`](crate::planner::READAHEAD_SECS) of video.
    ///
    /// # Errors
    /// Fails when the torrent has no such file or isn't loaded.
    pub async fn stream(
        &self,
        handle: &TorrentHandle,
        file_id: usize,
    ) -> anyhow::Result<EngineStream> {
        let len = handle
            .with_metadata(|m| m.file_infos.get(file_id).map(|f| f.len))
            .ok()
            .flatten()
            .unwrap_or(0);
        let readahead = crate::planner::play_readahead(len);
        open_stream(&self.streams, Arc::clone(handle), file_id, readahead, false).await
    }

    /// Opens a stream of `file_id` to read about `len` bytes, such as a header,
    /// that queues no more than that ahead.
    ///
    /// # Errors
    /// Fails when the torrent has no such file or isn't loaded.
    pub async fn stream_range(
        &self,
        handle: &TorrentHandle,
        file_id: usize,
        len: u64,
    ) -> anyhow::Result<EngineStream> {
        let readahead = crate::planner::range_readahead(len);
        open_stream(&self.streams, Arc::clone(handle), file_id, readahead, false).await
    }

    /// Streams open right now.
    #[must_use]
    pub fn open_streams(&self) -> usize {
        self.streams.open.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The peaks since the last call, then starts counting again from now.
    #[must_use]
    pub fn take_stream_peaks(&self) -> StreamPeaks {
        use std::sync::atomic::Ordering;
        let open = self.streams.open.load(Ordering::Relaxed);
        StreamPeaks {
            open: self.streams.peak_open.swap(open, Ordering::Relaxed),
            wait_ms: self.streams.peak_wait_ms.swap(0, Ordering::Relaxed),
        }
    }

    /// Stops the priming reads of a torrent, which then free their stream
    /// permits. Files stay marked as primed, so they aren't primed again.
    pub fn stop_priming(&self, torrent_id: usize) {
        if let Ok(mut primed) = self.primed.lock() {
            for (_, reads) in primed.iter_mut().filter(|((t, _), _)| *t == torrent_id) {
                reads.drain(..).for_each(|r| r.abort());
            }
        }
    }

    /// Adds a torrent from a magnet link, an http(s) URL or a local `.torrent` path.
    ///
    /// The torrent starts paused with nothing selected and is returned once its file
    /// list is known and existing data has been checked, so the caller can choose
    /// files before anything downloads. For a magnet link this waits for peers to
    /// send the metadata.
    ///
    /// # Errors
    /// Fails when the source cannot be read or parsed, or metadata never arrives.
    pub async fn add(&self, source: &str) -> anyhow::Result<TorrentHandle> {
        // A magnet asks other people for its file list.
        anyhow::ensure!(!(self.is_held() && source.starts_with("magnet:")), HELD);
        let add = if source.starts_with("magnet:")
            || source.starts_with("http://")
            || source.starts_with("https://")
        {
            AddTorrent::from_url(source)
        } else {
            AddTorrent::from_bytes(
                tokio::fs::read(source)
                    .await
                    .with_context(|| format!("reading {source}"))?,
            )
        };
        let opts = AddTorrentOptions {
            paused: true,
            overwrite: true,
            only_files: Some(Vec::new()),
            initial_peers: self.known_for(source),
            ..Default::default()
        };
        let handle = self
            .session
            .add_torrent(add, Some(opts))
            .await?
            .into_handle()
            .context("the torrent couldn't be added. Try another version")?;
        self.adopt(&handle);
        handle.wait_until_initialized().await?;
        Ok(handle)
    }

    /// Adds a torrent unpaused with no files selected, returning immediately so
    /// a startup race can track peer discovery and metadata in real time.
    ///
    /// # Errors
    /// Fails when the source cannot be read or parsed.
    pub async fn add_for_race(&self, source: &str) -> anyhow::Result<TorrentHandle> {
        anyhow::ensure!(!self.is_held(), HELD);
        let add = if source.starts_with("magnet:")
            || source.starts_with("http://")
            || source.starts_with("https://")
        {
            AddTorrent::from_url(source)
        } else {
            AddTorrent::from_bytes(
                tokio::fs::read(source)
                    .await
                    .with_context(|| format!("reading {source}"))?,
            )
        };
        let opts = AddTorrentOptions {
            paused: false,
            overwrite: true,
            only_files: Some(Vec::new()),
            initial_peers: self.known_for(source),
            ..Default::default()
        };
        let (handle, fresh) = match self.session.add_torrent(add, Some(opts)).await? {
            AddTorrentResponse::Added(_, handle) => (handle, true),
            AddTorrentResponse::AlreadyManaged(_, handle) => (handle, false),
            AddTorrentResponse::ListOnly(_) => {
                anyhow::bail!("the torrent couldn't be added. Try another version")
            }
        };
        self.speculative().added(handle.id(), fresh);
        Ok(handle)
    }

    /// Whether the VPN guard holds the engine.
    fn is_held(&self) -> bool {
        self.held.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Keeps every torrent from starting until [`Self::release_hold`].
    pub fn hold(&self) {
        self.held.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Lets torrents start again.
    pub fn release_hold(&self) {
        self.held.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    fn speculative(&self) -> std::sync::MutexGuard<'_, Speculative> {
        self.speculative
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Marks a torrent a race or pre-warm added as kept (it won, or the library
    /// uses it), so [`Self::discard`] never deletes it.
    pub fn adopt(&self, handle: &TorrentHandle) {
        self.speculative().adopt(handle.id());
    }

    /// Lets go of a torrent a race or pre-warm added: removes it with its files
    /// once no other race or pre-warm holds it, and leaves it alone when the
    /// library uses it.
    ///
    /// # Errors
    /// Fails when librqbit cannot remove it.
    pub async fn discard(&self, handle: &TorrentHandle) -> anyhow::Result<()> {
        let id = handle.id();
        let (last, still_held) = {
            let mut speculative = self.speculative();
            let last = speculative.release(id);
            (last, speculative.held.contains_key(&id))
        };
        if last {
            self.remove(handle, true).await
        } else {
            if !still_held {
                // The library's torrent: the race's priming reads aren't wanted.
                self.stop_priming(id);
            }
            Ok(())
        }
    }

    /// How much of the torrent `info_hash` has been checked against the files on
    /// disk, from 0 to 1, while it starts up; `None` when it is not being checked
    /// (not in the session yet, still fetching its metadata, or running).
    #[must_use]
    pub fn check_progress(&self, info_hash: &str) -> Option<f32> {
        let id = TorrentIdOrHash::parse(info_hash).ok()?;
        let stats = self.session.get(id)?.stats();
        if !matches!(stats.state, TorrentStatsState::Initializing { .. }) || stats.total_bytes == 0
        {
            return None;
        }
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            reason = "a share for display"
        )]
        let share = (stats.progress_bytes as f64 / stats.total_bytes as f64).clamp(0.0, 1.0) as f32;
        Some(share)
    }

    /// Removes a torrent from the session, optionally deleting its files.
    ///
    /// # Errors
    /// Fails when librqbit cannot remove it.
    pub async fn remove(&self, handle: &TorrentHandle, delete_files: bool) -> anyhow::Result<()> {
        self.forget_reads(handle.id());
        self.speculative().removed(handle.id());
        self.session
            .delete(TorrentIdOrHash::Id(handle.id()), delete_files)
            .await
    }

    /// Removes a torrent from the session, keeping its files and its saved piece map
    /// less the pieces of `forget`, so adding it back checks only a sample of
    /// pieces and downloads `forget` again.
    ///
    /// # Errors
    /// Fails when librqbit cannot remove it.
    pub async fn remove_keeping_state(
        &self,
        handle: &TorrentHandle,
        forget: &BTreeSet<usize>,
    ) -> anyhow::Result<()> {
        let path = self.bitv_path(&handle.info_hash().as_string());
        // Read while live: librqbit keeps the file current, and deletes it on removal.
        let saved = tokio::fs::read(&path).await.ok();
        let ranges: Vec<Range<u32>> = handle
            .with_metadata(|meta| {
                forget
                    .iter()
                    .filter_map(|&f| meta.file_infos.get(f).map(|i| i.piece_range.clone()))
                    .collect()
            })
            .unwrap_or_default();
        self.remove(handle, false).await?;
        if let Some(mut bits) = saved {
            forget_pieces(&mut bits, ranges);
            if let Err(e) = tokio::fs::write(&path, &bits).await {
                tracing::warn!(path = %path.display(), error = %e, "keeping a piece map; the torrent will be fully re-checked");
            }
        }
        Ok(())
    }

    fn bitv_path(&self, info_hash: &str) -> PathBuf {
        self.state_dir.join(format!("{info_hash}.bitv"))
    }

    /// Drops what the engine tracks for a torrent's files: read positions, and
    /// priming reads, which are stopped.
    fn forget_reads(&self, torrent_id: usize) {
        if let Ok(mut heads) = self.read_heads.lock() {
            heads.retain(|&(t, _), _| t != torrent_id);
        }
        if let Ok(mut primed) = self.primed.lock() {
            primed.retain(|&(t, _), reads| {
                if t == torrent_id {
                    reads.iter().for_each(tokio::task::AbortHandle::abort);
                }
                t != torrent_id
            });
        }
    }

    /// Fetches the start and end of a video ahead of the player, once per file, so
    /// an MP4 whose `moov` atom is at the end, or an MKV's cues, are on disk by the
    /// time the player asks for them instead of stalling startup and first seeks.
    ///
    /// Each range is read through its own short-lived stream, which librqbit
    /// downloads first, then dropped. Must be called inside a Tokio runtime.
    pub fn prime(&self, handle: &TorrentHandle, file_id: usize) {
        let Ok(Some(len)) = handle.with_metadata(|m| m.file_infos.get(file_id).map(|f| f.len))
        else {
            return;
        };
        let Ok(mut primed) = self.primed.lock() else {
            return;
        };
        let key = (handle.id(), file_id);
        if primed.contains_key(&key) {
            return;
        }
        let reads = prime_ranges(len)
            .into_iter()
            .map(|range| {
                let handle = Arc::clone(handle);
                let primed_map = Arc::clone(&self.primed);
                let counters = Arc::clone(&self.streams);
                tokio::spawn(async move {
                    let what = format!("{}..{}", range.start, range.end);
                    match tokio::time::timeout(
                        PRIME_TIMEOUT,
                        read_range(&counters, handle, file_id, range),
                    )
                    .await
                    {
                        Ok(Ok(())) => tracing::debug!(file_id, range = what, "primed"),
                        Ok(Err(e)) => {
                            tracing::debug!(file_id, range = what, error = %e, "priming failed");
                            if let Ok(mut primed) = primed_map.lock() {
                                primed.remove(&key);
                            }
                        }
                        Err(_) => {
                            tracing::debug!(file_id, range = what, "priming timed out");
                            if let Ok(mut primed) = primed_map.lock() {
                                primed.remove(&key);
                            }
                        }
                    }
                })
                .abort_handle()
            })
            .collect();
        primed.insert(key, reads);
    }

    /// Prioritizes the head (~2%) and tail (~1%) of `file_id` for a startup race
    /// candidate so container headers (`moov` / `Cues`) and initial playable buffer
    /// arrive first.
    /// `resume`, when playback starts part-way in, is fetched alongside.
    pub fn prime_for_race(
        &self,
        handle: &TorrentHandle,
        file_id: usize,
        resume: Option<Range<u64>>,
    ) {
        let Ok(Some(len)) = handle.with_metadata(|m| m.file_infos.get(file_id).map(|f| f.len))
        else {
            return;
        };
        let Ok(mut primed) = self.primed.lock() else {
            return;
        };
        let key = (handle.id(), file_id);
        if primed.contains_key(&key) {
            return;
        }
        let (head, tail) = crate::planner::head_tail_bytes(len);
        let mut ranges = Vec::new();
        if head > 0 {
            ranges.push(0..head);
        }
        if tail > 0 && head + tail <= len {
            ranges.push((len - tail)..len);
        }
        ranges.extend(resume.filter(|r| r.start >= head && r.end <= len));
        let reads = ranges
            .into_iter()
            .map(|range| {
                let handle = Arc::clone(handle);
                let counters = Arc::clone(&self.streams);
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(
                        PRIME_TIMEOUT,
                        read_range(&counters, handle, file_id, range),
                    )
                    .await;
                })
                .abort_handle()
            })
            .collect();
        primed.insert(key, reads);
    }

    /// Starts a torrent again after it stopped on an error (such as a full disk):
    /// its data on disk is checked, then it carries on.
    ///
    /// # Errors
    /// Fails when librqbit cannot restart it.
    pub async fn resume(&self, handle: &TorrentHandle) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_held(), HELD);
        self.session.unpause(handle).await
    }

    /// Pauses an active torrent (used when pre-warming reaches its buffer cap).
    ///
    /// # Errors
    /// Fails when librqbit cannot pause it.
    pub async fn pause(&self, handle: &TorrentHandle) -> anyhow::Result<()> {
        // A paused torrent's priming reads would hold their permits until they
        // time out.
        self.stop_priming(handle.id());
        self.session.pause(handle).await
    }

    /// Pauses every active torrent and keeps all from starting (the VPN guard).
    /// Returns the ids of the ones it paused, for [`Self::resume_ids`].
    pub async fn pause_all(&self) -> Vec<usize> {
        self.hold();
        let active: Vec<(usize, TorrentHandle)> = self.session.with_torrents(|torrents| {
            torrents
                .filter(|(_, t)| !t.is_paused())
                .map(|(id, t)| (id, t.clone()))
                .collect()
        });
        let mut paused_ids = Vec::with_capacity(active.len());
        for (id, handle) in active {
            if let Err(e) = self.session.pause(&handle).await {
                tracing::warn!(torrent_id = id, error = %e, "pausing torrent for VPN guard");
            } else {
                paused_ids.push(id);
            }
        }
        paused_ids
    }

    /// Resumes torrents in `ids` that are still paused and have at least one selected file.
    pub async fn resume_ids(&self, ids: &[usize]) {
        self.release_hold();
        for &id in ids {
            let Some(handle) = self.get(id) else {
                continue;
            };
            let has_files = handle.only_files().is_none_or(|files| !files.is_empty());
            if handle.is_paused()
                && has_files
                && let Err(e) = self.session.unpause(&handle).await
            {
                tracing::warn!(torrent_id = id, error = %e, "resuming torrent after VPN return");
            }
        }
    }

    /// Removes torrents the session restored from its saved state that `keep`
    /// (info hashes) doesn't list, such as ones only opened to look inside. Their
    /// files stay on disk.
    pub async fn forget_others(&self, keep: &HashSet<String>) {
        let others: Vec<TorrentHandle> = self.session.with_torrents(|torrents| {
            torrents
                .filter(|(_, t)| !keep.contains(&t.info_hash().as_string()))
                .map(|(_, t)| t.clone())
                .collect()
        });
        for handle in others {
            if let Err(e) = self.remove(&handle, false).await {
                tracing::warn!(error = %e, "forgetting a torrent not in the library");
            }
        }
    }

    /// Whether `handle` is still in the session. One that was removed can never
    /// start again; its torrent has to be added anew.
    #[must_use]
    pub fn holds(&self, handle: &TorrentHandle) -> bool {
        self.get(handle.id())
            .is_some_and(|current| Arc::ptr_eq(&current, handle))
    }

    /// Looks up a loaded torrent by its session id.
    #[must_use]
    pub fn get(&self, id: usize) -> Option<TorrentHandle> {
        self.session.get(TorrentIdOrHash::Id(id))
    }

    /// Selects exactly `files` for download, pausing the torrent when the set is empty.
    ///
    /// # Errors
    /// Fails when librqbit rejects the change, such as while it is still checking data.
    pub async fn select_files(
        &self,
        handle: &TorrentHandle,
        files: &HashSet<usize>,
    ) -> anyhow::Result<()> {
        self.settle(handle, files, false).await
    }

    /// Whether [`Engine::settle`] would change anything.
    #[must_use]
    pub fn needs_settling(
        &self,
        handle: &TorrentHandle,
        files: &HashSet<usize>,
        rest: bool,
    ) -> bool {
        let files = with_rar_volumes(files, &Self::files(handle).unwrap_or_default());
        let current: HashSet<usize> = handle
            .only_files()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let pause = files.is_empty() || rest;
        current != files || (pause != handle.is_paused() && (pause || !self.is_held()))
    }

    /// Downloads just `files`, pausing the torrent when there are none or it is to
    /// `rest` (it seeded enough). Can wait on the drive.
    ///
    /// # Errors
    /// Fails when librqbit cannot change the selection or pause state.
    pub async fn settle(
        &self,
        handle: &TorrentHandle,
        files: &HashSet<usize>,
        rest: bool,
    ) -> anyhow::Result<()> {
        let files = &with_rar_volumes(files, &Self::files(handle).unwrap_or_default());
        let current: HashSet<usize> = handle
            .only_files()
            .unwrap_or_default()
            .into_iter()
            .collect();
        if &current != files {
            self.session.update_only_files(handle, files).await?;
        }
        match (files.is_empty() || rest, handle.is_paused()) {
            (true, false) => self.session.pause(handle).await?,
            (false, true) if !self.is_held() => self.session.unpause(handle).await?,
            _ => {}
        }
        Ok(())
    }

    /// Lists the torrent's playable videos in watch order.
    ///
    /// # Errors
    /// Fails when the torrent's metadata is not known yet.
    pub fn videos(handle: &TorrentHandle) -> anyhow::Result<Vec<VideoFile>> {
        Ok(order_episodes(Self::files(handle)?))
    }

    /// The bencoded info dictionary, once the metadata is known.
    #[must_use]
    pub fn info_bytes(handle: &TorrentHandle) -> Option<Vec<u8>> {
        handle
            .with_metadata(|m| m.info_bytes.to_vec())
            .ok()
            .filter(|b| !b.is_empty())
    }

    /// Every file in the torrent as (file id, path with `/` separators, size).
    ///
    /// # Errors
    /// Fails when the torrent's metadata is not known yet.
    pub fn files(handle: &TorrentHandle) -> anyhow::Result<Vec<(usize, String, u64)>> {
        handle.with_metadata(|meta| {
            meta.file_infos
                .iter()
                .enumerate()
                .map(|(id, f)| {
                    let path = f
                        .relative_filename
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/");
                    (id, path, f.len)
                })
                .collect()
        })
    }

    /// On-disk path of `file_id` inside `handle`'s output folder, if metadata is available.
    #[must_use]
    pub fn file_path(handle: &TorrentHandle, file_id: usize) -> Option<PathBuf> {
        let relative = handle
            .with_metadata(|meta| {
                meta.file_infos
                    .get(file_id)
                    .map(|f| f.relative_filename.clone())
            })
            .ok()??;
        Some(handle.output_folder().join(relative))
    }

    /// Deletes one file of a torrent from disk. A file that is already gone is fine.
    ///
    /// # Errors
    /// Fails when the file exists but cannot be removed.
    pub async fn delete_file(handle: &TorrentHandle, file_id: usize) -> anyhow::Result<()> {
        let relative = handle
            .with_metadata(|meta| {
                meta.file_infos
                    .get(file_id)
                    .map(|f| f.relative_filename.clone())
            })?
            .with_context(|| format!("no file {file_id} in torrent"))?;
        let path = handle.output_folder().join(relative);
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("deleting {}", path.display())),
        }
    }

    /// Remembers where the player last read in a file (until the torrent is removed).
    pub fn record_read(&self, torrent_id: usize, file_id: usize, offset: u64) {
        if let Ok(mut heads) = self.read_heads.lock() {
            heads.insert((torrent_id, file_id), offset);
        }
    }

    /// The pieces holding `file_id`, as a half-open range.
    #[must_use]
    pub fn piece_range(handle: &TorrentHandle, file_id: usize) -> Option<(u32, u32)> {
        handle
            .with_metadata(|meta| {
                let range = meta.file_infos.get(file_id)?.piece_range.clone();
                Some((range.start, range.end))
            })
            .ok()
            .flatten()
    }

    /// The torrent's piece size in bytes, once its metadata is known.
    #[must_use]
    pub fn piece_len(handle: &TorrentHandle) -> Option<u32> {
        handle
            .with_metadata(|meta| meta.info.lengths().default_piece_length())
            .ok()
    }

    /// Where the player last read in a file, in bytes from its start.
    #[must_use]
    pub fn read_head(&self, torrent_id: usize, file_id: usize) -> Option<u64> {
        self.read_heads
            .lock()
            .ok()?
            .get(&(torrent_id, file_id))
            .copied()
    }

    /// Piece maps for the given files, each squeezed into at most `cells` cells.
    /// Empty while the torrent is paused, since librqbit only tracks pieces when live.
    #[must_use]
    pub fn piece_maps(
        &self,
        handle: &TorrentHandle,
        files: &[usize],
        cells: usize,
    ) -> HashMap<usize, PieceMap> {
        let api = Api::new(self.session.clone(), None);
        let Ok((have, _)) = api.api_dump_haves(TorrentIdOrHash::Id(handle.id())) else {
            return HashMap::new();
        };
        let bits = have.as_raw_slice();
        handle
            .with_metadata(|meta| {
                let piece_len = meta.info.lengths().default_piece_length();
                files
                    .iter()
                    .filter_map(|&id| {
                        let range = meta.file_infos.get(id)?.piece_range.clone();
                        Some((
                            id,
                            PieceMap {
                                pieces: range.len().try_into().unwrap_or(u32::MAX),
                                piece_len,
                                cells: bucketize(bits, range, cells),
                            },
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Bytes of `file_id` held without a gap from `offset` in it: how far a
    /// reader starting there gets before it waits. 0 while the torrent is paused.
    #[must_use]
    pub fn contiguous_from(&self, handle: &TorrentHandle, file_id: usize, offset: u64) -> u64 {
        let api = Api::new(self.session.clone(), None);
        let Ok((have, _)) = api.api_dump_haves(TorrentIdOrHash::Id(handle.id())) else {
            return 0;
        };
        let bits = have.as_raw_slice();
        handle
            .with_metadata(|meta| {
                let file = meta.file_infos.get(file_id)?;
                let piece_len = u64::from(meta.info.lengths().default_piece_length());
                Some(contiguous_run(
                    bits,
                    piece_len,
                    file.offset_in_torrent..file.offset_in_torrent + file.len,
                    offset,
                ))
            })
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    /// Where in one file, from byte `from` on, the first piece is that neither
    /// this computer nor anyone connected has. `None` when there is none, or
    /// nobody connected has said what they hold.
    #[must_use]
    pub fn missing_from_everyone(handle: &TorrentHandle, file_id: usize, from: u64) -> Option<u64> {
        let live = handle.live()?;
        let (offset, len, piece_len) = handle
            .with_metadata(|meta| {
                let file = meta.file_infos.get(file_id)?;
                let piece_len = u64::from(meta.info.lengths().default_piece_length());
                Some((file.offset_in_torrent, file.len, piece_len))
            })
            .ok()
            .flatten()?;
        if len == 0 || piece_len == 0 {
            return None;
        }
        let first = u32::try_from((offset + from.min(len - 1)) / piece_len).ok()?;
        let last = u32::try_from((offset + len - 1) / piece_len).ok()?;
        let piece = live.first_unavailable(first..=last)?;
        Some((u64::from(piece) * piece_len).saturating_sub(offset))
    }

    /// HTTP mirrors of one file, from the torrent's web seeds (BEP 19).
    #[must_use]
    pub fn web_seed_urls(handle: &TorrentHandle, file_id: usize) -> Vec<String> {
        let name = handle.name().unwrap_or_default();
        handle
            .with_metadata(|meta| {
                let Some(file) = meta.file_infos.get(file_id) else {
                    return Vec::new();
                };
                let path: Vec<String> = file
                    .relative_filename
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                let multi_file = meta.file_infos.len() > 1;
                crate::webseed::url_list(&meta.torrent_bytes)
                    .iter()
                    .map(|base| crate::webseed::file_url(base, &name, &path, multi_file))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether everything wanted of a torrent is on disk.
    #[must_use]
    pub fn finished(handle: &TorrentHandle) -> bool {
        handle.stats().finished
    }

    /// Current transfer numbers for a torrent.
    #[must_use]
    pub fn stats(handle: &TorrentHandle) -> TransferStats {
        let stats = handle.stats();
        let mut out = TransferStats {
            file_progress: stats.file_progress,
            error: stats.error,
            uploaded_bytes: stats.uploaded_bytes,
            downloaded_bytes: stats.progress_bytes,
            finished: stats.finished,
            ..TransferStats::default()
        };
        if let Some(live) = &stats.live {
            let peers = &live.snapshot.peer_stats;
            out.down_mibps = live.download_speed.mbps;
            out.up_mibps = live.upload_speed.mbps;
            out.peers = peers.live;
            out.seeders = peers.live_seeders;
            out.connecting = peers.connecting;
            out.seen = peers.seen;
        }
        out
    }
}

/// Drops the pieces of `files` from the piece map saved for `info_hash` in
/// `state_dir`, reading the file layout from the `.torrent` saved beside it.
/// Nothing to do when either file is missing.
async fn forget_saved_pieces(
    state_dir: &Path,
    info_hash: &str,
    files: &BTreeSet<usize>,
) -> anyhow::Result<()> {
    let map_path = state_dir.join(format!("{info_hash}.bitv"));
    let (Ok(torrent), Ok(mut bits)) = (
        tokio::fs::read(state_dir.join(format!("{info_hash}.torrent"))).await,
        tokio::fs::read(&map_path).await,
    ) else {
        return Ok(());
    };
    let (spans, piece_len) = file_spans(&torrent)?;
    let folder = output_folder(state_dir, info_hash).await;
    let mut on_disk = Vec::with_capacity(spans.len());
    for span in &spans {
        let len = match &folder {
            Some(folder) => tokio::fs::metadata(folder.join(&span.path))
                .await
                .map_or(0, |m| m.len()),
            None => 0,
        };
        on_disk.push(len);
    }
    let forget = pieces_to_forget(&spans, piece_len, files, &on_disk);
    if forget_pieces(&mut bits, forget.into_iter().map(|p| p..p + 1)) {
        tokio::fs::write(&map_path, &bits)
            .await
            .with_context(|| format!("writing {}", map_path.display()))?;
        tracing::debug!(
            info_hash,
            ?files,
            "dropped deleted files from the piece map"
        );
    }
    Ok(())
}

/// Where a torrent's files are, from librqbit's saved session.
async fn output_folder(state_dir: &Path, info_hash: &str) -> Option<PathBuf> {
    let json = tokio::fs::read(state_dir.join("session.json")).await.ok()?;
    let session: serde_json::Value = serde_json::from_slice(&json).ok()?;
    session
        .get("torrents")?
        .as_object()?
        .values()
        .find(|t| t.get("info_hash").and_then(|h| h.as_str()) == Some(info_hash))?
        .get("output_folder")?
        .as_str()
        .map(PathBuf::from)
}

/// One file of a torrent laid out in its pieces.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileSpan {
    /// Relative to the torrent's folder.
    path: PathBuf,
    /// Byte offset in the torrent seen as one blob.
    offset: u64,
    len: u64,
    pieces: Range<u32>,
}

/// Every file of a `.torrent` (from its bytes) and its piece length.
fn file_spans(torrent: &[u8]) -> anyhow::Result<(Vec<FileSpan>, u64)> {
    let meta = librqbit::torrent_from_bytes(torrent)
        .map_err(|e| anyhow::anyhow!("reading the .torrent: {e}"))?;
    let piece_len = u64::from(meta.info.data.piece_length);
    let info = meta
        .info
        .data
        .validate()
        .map_err(|e| anyhow::anyhow!("reading the .torrent's files: {e}"))?;
    let spans = info
        .iter_file_details_ext()
        .map(|f| FileSpan {
            path: f.details.filename.to_pathbuf(),
            offset: f.offset,
            len: f.details.len,
            pieces: f.pieces,
        })
        .collect();
    Ok((spans, piece_len))
}

/// The pieces of the `deleted` files whose bytes are gone, given each file's
/// length on disk (`on_disk`, by file index).
///
/// A piece a deleted file shares with a kept one stays when the deleted file
/// still holds its part of it: that happens when the piece was downloaded
/// again for the kept file after the deletion. Clearing it every start made
/// the kept episode fetch its first megabytes from peers each launch, and
/// stream instead of playing from disk.
fn pieces_to_forget(
    spans: &[FileSpan],
    piece_len: u64,
    deleted: &BTreeSet<usize>,
    on_disk: &[u64],
) -> BTreeSet<u32> {
    let mut forget = BTreeSet::new();
    for (index, span) in spans.iter().enumerate() {
        if !deleted.contains(&index) {
            continue;
        }
        let have = on_disk.get(index).copied().unwrap_or(0);
        for piece in span.pieces.clone() {
            let shared = spans.iter().enumerate().any(|(other, s)| {
                other != index && !deleted.contains(&other) && s.pieces.contains(&piece)
            });
            // This file's part of the piece ends here, counted from its start.
            let piece_end = (u64::from(piece) + 1) * piece_len;
            let part_end = piece_end.min(span.offset + span.len) - span.offset;
            if !(shared && have >= part_end) {
                forget.insert(piece);
            }
        }
    }
    forget
}

/// Clears `ranges` of pieces in a most-significant-bit-first bitfield. Pieces a
/// deleted file shares with its neighbours go too: their bytes on disk no longer
/// hash right. Returns whether any bit changed.
fn forget_pieces(bits: &mut [u8], ranges: impl IntoIterator<Item = Range<u32>>) -> bool {
    let mut changed = false;
    for piece in ranges.into_iter().flatten() {
        let index = piece as usize;
        if let Some(byte) = bits.get_mut(index / 8) {
            let mask = 0x80 >> (index % 8);
            changed |= *byte & mask != 0;
            *byte &= !mask;
        }
    }
    changed
}

/// Whether piece `index` is set in a most-significant-bit-first bitfield.
fn has_piece(bits: &[u8], index: u32) -> bool {
    let index = index as usize;
    bits.get(index / 8)
        .is_some_and(|byte| byte & (0x80 >> (index % 8)) != 0)
}

/// Bytes of the file at `file` (byte offsets in the torrent) held without a gap
/// from `offset` into it, given the have-bits of `piece_len` byte pieces.
fn contiguous_run(bits: &[u8], piece_len: u64, file: Range<u64>, offset: u64) -> u64 {
    let len = file.end.saturating_sub(file.start);
    if piece_len == 0 || offset >= len {
        return 0;
    }
    let from = file.start + offset;
    let mut piece = from / piece_len;
    while u32::try_from(piece).is_ok_and(|p| has_piece(bits, p)) {
        piece += 1;
        if piece * piece_len >= file.end {
            return len - offset;
        }
    }
    (piece * piece_len).saturating_sub(from)
}

/// Squeezes the pieces in `range` into at most `cells` cells, each holding how
/// many of its pieces are present, scaled to 0–255.
fn bucketize(bits: &[u8], range: Range<u32>, cells: usize) -> Vec<u8> {
    let total = range.len();
    let cells = cells.min(total).max(1);
    if total == 0 {
        return Vec::new();
    }
    (0..cells)
        .map(|cell| {
            let from = range.start as usize + total * cell / cells;
            let to = range.start as usize + total * (cell + 1) / cells;
            let span = (to - from).max(1);
            let have = (from..to)
                .filter(|&i| u32::try_from(i).is_ok_and(|i| has_piece(bits, i)))
                .count();
            u8::try_from(have * 255 / span).unwrap_or(u8::MAX)
        })
        .collect()
}

/// `files` plus the other volumes of any RAR set whose first volume is in it,
/// so a stored set streams as one video.
fn with_rar_volumes(files: &HashSet<usize>, all: &[(usize, String, u64)]) -> HashSet<usize> {
    let paths: Vec<&str> = all.iter().map(|(_, p, _)| p.as_str()).collect();
    let mut out = files.clone();
    for (id, path, _) in all {
        if files.contains(id) && crate::rar::is_first_volume(path) {
            out.extend(
                crate::rar::volume_set(&paths, path)
                    .into_iter()
                    .filter_map(|i| all.get(i).map(|(v, _, _)| *v)),
            );
        }
    }
    out
}

/// The byte ranges [`Engine::prime`] fetches from a file of `len` bytes: its first
/// [`PRIME_HEAD`] and last [`PRIME_TAIL`] bytes, as one range when they meet.
#[must_use]
pub fn prime_ranges(len: u64) -> Vec<Range<u64>> {
    if len == 0 {
        return Vec::new();
    }
    let tail = len.saturating_sub(PRIME_TAIL);
    if tail <= PRIME_HEAD {
        return std::iter::once(0..len).collect();
    }
    vec![0..PRIME_HEAD, tail..len]
}

/// Reads `range` of a file through a librqbit stream, which makes the torrent
/// fetch those pieces first, and throws the bytes away.
async fn read_range(
    counters: &Arc<StreamCounters>,
    handle: TorrentHandle,
    file_id: usize,
    range: Range<u64>,
) -> anyhow::Result<()> {
    use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
    let readahead = crate::planner::range_readahead(range.end - range.start);
    // Priming is background: when the player needs these bytes it opens its own
    // stream, which then comes first.
    let mut stream = open_stream(counters, handle, file_id, readahead, true).await?;
    stream.seek(std::io::SeekFrom::Start(range.start)).await?;
    let mut left = range.end - range.start;
    let mut buf = vec![0_u8; 256 * 1024];
    while left > 0 {
        let want = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        let got = stream.read(&mut buf[..want]).await?;
        anyhow::ensure!(got > 0, "file ended early");
        left = left.saturating_sub(got as u64);
    }
    Ok(())
}

/// DHT settings: the routing table lives with Sajilo's own state, not in the
/// cache file every librqbit app shares (which also pins the same UDP port).
/// `port` overrides the saved port; `Some(0)` picks any free one.
fn dht_options(state_dir: &Path, port: Option<u16>) -> DhtSessionConfig {
    DhtSessionConfig {
        port,
        persistence: Some(librqbit::dht::DhtPersistenceConfig {
            config_filename: Some(state_dir.join("dht.json")),
            ..Default::default()
        }),
        ..DhtSessionConfig::default()
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test assertions")]
mod tests {
    #[test]
    fn listening_falls_back_to_any_port_then_tcp_then_nothing() {
        use super::{ListenerMode, PeerTransport, listener_attempts};
        let shape = |attempts: Vec<Option<super::ListenerOptions>>| {
            attempts
                .into_iter()
                .map(|a| {
                    a.map(|l| {
                        (
                            matches!(l.mode, ListenerMode::TcpAndUtp),
                            l.listen_addr.port(),
                            l.enable_upnp_port_forwarding,
                        )
                    })
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shape(listener_attempts(PeerTransport::TcpAndUtp, Some(51_413))),
            vec![
                Some((true, 51_413, true)),
                Some((true, 0, true)),
                Some((false, 0, true)),
                None
            ]
        );
        assert_eq!(
            shape(listener_attempts(PeerTransport::Tcp, None)),
            vec![Some((false, 0, true)), None],
            "TCP alone: no uTP step to drop"
        );
        assert_eq!(
            shape(listener_attempts(PeerTransport::Tcp, Some(0))).len(),
            2,
            "a saved 0 is no port"
        );
    }

    #[test]
    fn public_trackers_all_parse() {
        for tracker in super::PUBLIC_TRACKERS {
            assert!(tracker.parse::<reqwest::Url>().is_ok(), "{tracker}");
        }
    }

    #[test]
    fn never_deletes_a_torrent_someone_else_uses() {
        use super::Speculative;

        let mut own = Speculative::default();
        own.added(1, true);
        assert!(own.release(1), "a torrent only the race added goes");
        assert!(!own.release(1), "and only once");

        let mut library = Speculative::default();
        library.added(2, false);
        assert!(!library.release(2), "the library's torrent stays");

        let mut shared = Speculative::default();
        shared.added(3, true);
        shared.added(3, false);
        assert!(!shared.release(3), "a pre-warm still holds it");
        assert!(shared.release(3));

        let mut adopted = Speculative::default();
        adopted.added(4, true);
        adopted.adopt(4);
        assert!(!adopted.release(4), "the winner was kept");
        adopted.added(4, true);
        assert!(!adopted.release(4), "even when a race reports it late");
        adopted.removed(4);
        assert!(!adopted.release(4), "gone from the session");

        // Two candidates turned out to be one torrent, and the one that found it
        // already there heard back first. Dropping the loser once deleted the
        // film that had just started.
        let mut twice = Speculative::default();
        twice.added(5, false);
        twice.added(5, true);
        assert!(!twice.release(5), "the winner still holds it");
        assert!(twice.release(5));
    }

    use super::*;

    #[test]
    fn selecting_a_rar_first_volume_selects_its_set() {
        let all: Vec<(usize, String, u64)> = [
            "Rel/rel.r00",
            "Rel/rel.rar",
            "Rel/rel.nfo",
            "Rel/rel.r01",
            "Other/x.mkv",
        ]
        .iter()
        .enumerate()
        .map(|(i, p)| (i, (*p).to_owned(), 1))
        .collect();
        let picked = with_rar_volumes(&HashSet::from([1, 4]), &all);
        assert_eq!(picked, HashSet::from([0, 1, 3, 4]));
    }

    #[test]
    fn forgets_the_pieces_of_deleted_files() {
        let mut bits = vec![0xFF, 0xFF, 0x0F];
        // Pieces 3..=9 and 20 (past the end of the map is ignored).
        assert!(forget_pieces(&mut bits, [3..10, 20..21, 30..31]));
        assert_eq!(bits, [0b1110_0000, 0b0011_1111, 0b0000_0111]);
        // Already clear: nothing changes.
        assert!(!forget_pieces(&mut bits, std::iter::once(4..8)));
        assert!(!forget_pieces(&mut bits, std::iter::empty()));
    }

    #[test]
    fn keeps_a_shared_piece_downloaded_again_after_its_file_was_deleted() {
        // Three 25-byte files in 10-byte pieces: 0 is 0..3, 1 is 2..5, 2 is 5..8.
        let span = |offset: u64| FileSpan {
            path: PathBuf::new(),
            offset,
            len: 25,
            pieces: u32::try_from(offset / 10).unwrap_or(0)
                ..u32::try_from((offset + 25).div_ceil(10)).unwrap_or(0),
        };
        let spans = [span(0), span(25), span(50)];
        let deleted: BTreeSet<usize> = [0].into();
        // File 0 emptied: all its pieces go, the one shared with 1 too.
        assert_eq!(
            pieces_to_forget(&spans, 10, &deleted, &[0, 25, 25]),
            [0, 1, 2].into()
        );
        // File 0 refilled up to its end by downloading piece 2 again for file 1:
        // piece 2 stays.
        assert_eq!(
            pieces_to_forget(&spans, 10, &deleted, &[25, 25, 25]),
            [0, 1].into()
        );
        // Both neighbours deleted: nothing left to keep a piece for.
        let both: BTreeSet<usize> = [0, 1].into();
        assert_eq!(
            pieces_to_forget(&spans, 10, &both, &[25, 25, 25]),
            [0, 1, 2, 3, 4].into()
        );
    }

    #[test]
    fn primes_the_start_and_end_of_a_file() {
        let mib = 1024 * 1024;
        assert_eq!(
            prime_ranges(1000 * mib),
            vec![0..4 * mib, 998 * mib..1000 * mib]
        );
        // Small files are fetched whole, in one range.
        assert_eq!(prime_ranges(6 * mib), vec![0..6 * mib]);
        assert_eq!(prime_ranges(5 * mib), vec![0..5 * mib]);
        assert_eq!(
            prime_ranges(6 * mib + 1),
            vec![0..4 * mib, 4 * mib + 1..6 * mib + 1]
        );
        assert_eq!(prime_ranges(10), vec![0..10]);
        assert_eq!(prime_ranges(0), Vec::<Range<u64>>::new());
    }

    #[test]
    fn reads_msb_first_bits() {
        let bits = [0b1000_0001, 0b0100_0000];
        assert!(has_piece(&bits, 0));
        assert!(!has_piece(&bits, 1));
        assert!(has_piece(&bits, 7));
        assert!(has_piece(&bits, 9));
        assert!(!has_piece(&bits, 100));
    }

    #[test]
    fn counts_bytes_held_without_a_gap() {
        // Pieces of 100 bytes: 0–2 held, 3 missing, 4 held.
        let bits = [0b1110_1000];
        // A file from byte 50 to 480.
        let file = 50..480;
        assert_eq!(contiguous_run(&bits, 100, file.clone(), 0), 250);
        assert_eq!(contiguous_run(&bits, 100, file.clone(), 100), 150);
        // Starting in the missing piece.
        assert_eq!(contiguous_run(&bits, 100, file.clone(), 260), 0);
        // Starting in the last piece, held to the file's end.
        assert_eq!(contiguous_run(&bits, 100, file.clone(), 360), 70);
        assert_eq!(contiguous_run(&bits, 100, file.clone(), 430), 0);
        assert_eq!(contiguous_run(&bits, 0, file, 0), 0);
        // All held.
        assert_eq!(contiguous_run(&[0xFF], 100, 0..250, 0), 250);
    }

    #[test]
    fn bucketizes_a_file_range() {
        // Pieces 0..8 all present, 8..16 none.
        let bits = [0xFF, 0x00];
        assert_eq!(bucketize(&bits, 0..16, 2), vec![255, 0]);
        assert_eq!(bucketize(&bits, 4..12, 2), vec![255, 0]);
        assert_eq!(bucketize(&bits, 6..10, 1), vec![127]);
        // More cells than pieces: one cell per piece.
        assert_eq!(bucketize(&bits, 7..9, 10), vec![255, 0]);
        assert_eq!(bucketize(&bits, 3..3, 10).len(), 0);
    }

    /// Two versions prepared side by side were given one id, and the second got
    /// the first one's torrent. Letting the loser go then deleted the film that
    /// had just started ("torrent is in empty state").
    #[tokio::test(flavor = "multi_thread")]
    async fn torrents_added_side_by_side_stay_apart() {
        let dir = tempfile::tempdir().expect("temp dir");
        let network = Network {
            public_trackers: false,
            ..Network::default()
        };
        let engine = Engine::start_with_vpn(
            dir.path().join("downloads"),
            dir.path().join("session"),
            &HashMap::new(),
            network,
        )
        .await
        .expect("session");
        let mut sources = Vec::new();
        for n in 0..4_u8 {
            let mut info = format!("d6:lengthi5e4:name5:{n}.mkv12:piece lengthi16384e6:pieces20:")
                .into_bytes();
            info.extend_from_slice(&[n; 20]);
            info.push(b'e');
            let path = dir.path().join(format!("{n}.torrent"));
            std::fs::write(&path, crate::webseed::torrent_file(&info, &[])).expect("torrent");
            sources.push(path.to_string_lossy().into_owned());
        }
        let added = tokio::join!(
            engine.add_for_race(&sources[0]),
            engine.add_for_race(&sources[1]),
            engine.add_for_race(&sources[2]),
            engine.add_for_race(&sources[3]),
        );
        let handles: Vec<TorrentHandle> = [added.0, added.1, added.2, added.3]
            .into_iter()
            .map(|handle| handle.expect("added"))
            .collect();
        let ids: HashSet<usize> = handles.iter().map(|h| h.id()).collect();
        assert_eq!(ids.len(), 4, "every torrent has its own id");
        for (n, handle) in handles.iter().enumerate() {
            let files = Engine::files(handle).expect("files");
            assert_eq!(files[0].1, format!("{n}.mkv"), "and is the one asked for");
        }

        engine.hold();
        assert!(engine.add_for_race(&sources[0]).await.is_err());
        assert!(engine.resume(&handles[0]).await.is_err());
        engine.release_hold();

        engine.adopt(&handles[0]);
        for loser in &handles {
            engine.discard(loser).await.expect("discard");
        }
        assert!(engine.holds(&handles[0]), "the winner stays");
        assert!(!engine.holds(&handles[1]));

        // The highest ids are free again now; a new torrent still gets a new one.
        let again = engine.add_for_race(&sources[1]).await.expect("again");
        assert!(!ids.contains(&again.id()));
        assert!(!engine.holds(&handles[1]), "the old handle stays dead");
        assert!(engine.holds(&again));
    }
}
