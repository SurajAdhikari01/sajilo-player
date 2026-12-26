//! A local HTTP server that streams torrent files to the player as they download.
//!
//! mpv opens `http://127.0.0.1:<port>/stream/<torrent id>/<file id>` and seeks with
//! `Range` requests. librqbit's `FileStream` moves the download to wherever the
//! player is reading, so playback can start before the file is complete. The
//! first request for an unfinished file also has the engine fetch its start and end
//! early ([`Engine::prime`]), where MP4 and MKV keep what the player reads first.
//!
//! ## LAN streaming & casting
//!
//! When opt-in LAN streaming is enabled (or while casting), [`start_lan`] binds a
//! separate listener on the active LAN IPv4 address with a random per-session
//! token (`/stream/{token}/...` and `/subtitles/{token}/...`).
//! - **Torrent-backed streams** are served from this LAN listener with `HEAD`,
//!   `Range`, `transferMode.dlna.org: Streaming`, and `CaptionInfo.sec` headers.
//! - **Direct HTTP / Stremio add-on streams** are external URLs passed directly
//!   to the DLNA TV or LAN web player without proxying through the torrent server.

use std::collections::HashMap;
use std::io::SeekFrom;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};

use anyhow::Context as _;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncSeekExt as _, ReadBuf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::io::ReaderStream;

use crate::cast::web_player::{ProgressUpdate, WebPlayerParams, render_html};
use crate::engine::{Engine, TorrentHandle};
use crate::rar;
use crate::read_ahead::{self, ReadAhead};

/// Starts the server on a free localhost port and returns its address.
///
/// # Errors
/// Fails when no localhost port can be bound.
pub async fn start(engine: Engine) -> anyhow::Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .context("binding stream server")?;
    let addr = listener.local_addr()?;
    let app = Router::new()
        .route("/stream/{torrent}/{file}", get(stream_file))
        .route("/stream/{torrent}/{file}/{name}", get(stream_named_file))
        .with_state(engine);
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!(error = %e, "stream server stopped");
        }
    });
    Ok(addr)
}

/// The URL the player should open for a file. It ends in the file's name so the
/// player can tell the format and, for subtitles, the language (`Show.en.srt`).
#[must_use]
pub fn url(addr: SocketAddr, torrent_id: usize, file_id: usize, path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    format!(
        "http://{addr}/stream/{torrent_id}/{file_id}/{}",
        crate::webseed::encode_segment(name)
    )
}

async fn stream_named_file(
    State(engine): State<Engine>,
    Path((torrent_id, file_id, _name)): Path<(usize, usize, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    stream_file(State(engine), Path((torrent_id, file_id)), method, headers).await
}

/// Parses a single `bytes=start-end` range against a file of `len` bytes into an
/// inclusive `(start, end)` pair. Suffix ranges (`bytes=-500`) are supported.
fn parse_range(value: &str, len: u64) -> Option<(u64, u64)> {
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') || len == 0 {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    let (start, end) = match (start.trim(), end.trim()) {
        ("", suffix) => {
            let n: u64 = suffix.parse().ok()?;
            (len.saturating_sub(n), len - 1)
        }
        (start, "") => (start.parse().ok()?, len - 1),
        (start, end) => (start.parse().ok()?, end.parse::<u64>().ok()?.min(len - 1)),
    };
    (start <= end && start < len).then_some((start, end))
}

fn content_type(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mkv") => "video/x-matroska",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("avi") => "video/x-msvideo",
        Some("mov") => "video/quicktime",
        Some("ts") => "video/mp2t",
        _ => "application/octet-stream",
    }
}

async fn stream_file(
    State(engine): State<Engine>,
    Path((torrent_id, file_id)): Path<(usize, usize)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    match serve(
        &engine,
        torrent_id,
        file_id,
        method == Method::HEAD,
        &headers,
        None,
        false,
    )
    .await
    {
        Ok(response) => response,
        Err(e) => {
            tracing::warn!(torrent_id, file_id, error = %e, "stream request failed");
            (StatusCode::NOT_FOUND, e.to_string()).into_response()
        }
    }
}

async fn serve(
    engine: &Engine,
    torrent_id: usize,
    file_id: usize,
    head_only: bool,
    headers: &HeaderMap,
    dlna_caption: Option<&str>,
    for_device: bool,
) -> anyhow::Result<Response> {
    let handle = engine.get(torrent_id).context("unknown torrent")?;
    let name = handle
        .with_metadata(|m| {
            m.file_infos
                .get(file_id)
                .map(|f| f.relative_filename.to_string_lossy().into_owned())
        })?
        .context("unknown file")?;
    if rar::is_first_volume(&name) {
        return serve_rar(engine, &handle, file_id, head_only, headers).await;
    }
    let stats = Engine::stats(&handle);
    let complete = handle
        .with_metadata(|m| m.file_infos.get(file_id).map(|f| f.len))?
        .is_some_and(|len| {
            stats
                .file_progress
                .get(file_id)
                .is_some_and(|&have| have >= len)
        });
    if stats.peers == 0
        && !complete
        && let Some(url) = Engine::web_seed_urls(&handle, file_id).into_iter().next()
    {
        tracing::debug!(
            torrent_id,
            file_id,
            url,
            "no peers; streaming from web seed"
        );
        return proxy(&url, headers).await;
    }

    if !complete && !head_only {
        engine.prime(&handle, file_id);
    }
    let mut stream = engine.stream(&handle, file_id).await?;
    let len = stream.len();

    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|v| parse_range(v, len));

    let mut builder = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_TYPE,
            HeaderValue::from_static(content_type(&name)),
        );
    if let Some(caption) = dlna_caption {
        builder = builder
            .header(
                HeaderName::from_static("transfermode.dlna.org"),
                HeaderValue::from_static("Streaming"),
            )
            .header(HeaderName::from_static("captioninfo.sec"), caption);
    } else if dlna_caption.is_none() && headers.contains_key("getcontentfeatures.dlna.org") {
        builder = builder.header(
            HeaderName::from_static("transfermode.dlna.org"),
            HeaderValue::from_static("Streaming"),
        );
    }

    let (start, end) = match range {
        None => (0, len.saturating_sub(1)),
        Some(Some((start, end))) => {
            builder = builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
            (start, end)
        }
        Some(None) => {
            return Ok(Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Body::empty())?);
        }
    };

    let body_len = if len == 0 { 0 } else { end - start + 1 };
    if head_only {
        return Ok(builder
            .header(header::CONTENT_LENGTH, body_len)
            .body(Body::empty())?);
    }
    stream.seek(SeekFrom::Start(start)).await?;
    engine.record_read(torrent_id, file_id, start);
    let tracked = TrackedRead {
        inner: Box::pin(stream),
        engine: engine.clone(),
        torrent_id,
        file_id,
        offset: start,
    };
    let part = tracked.take(body_len);
    let body = body_for(part, for_device, complete);
    Ok(builder
        .header(header::CONTENT_LENGTH, body_len)
        .body(body)?)
}

/// A RAR set's joined-file layout and the file ids of its volumes, in order.
type RarSet = (Arc<rar::Layout>, Vec<usize>);

/// Layouts already read, by (torrent id, first volume's file id).
static RAR_SETS: std::sync::LazyLock<std::sync::Mutex<HashMap<(usize, usize), RarSet>>> =
    std::sync::LazyLock::new(Default::default);

/// Reads the headers of every volume in the set `first` starts (concurrently,
/// [`rar::HEAD_BYTES`] each) and joins them into the stored file's layout.
async fn rar_set(engine: &Engine, handle: &TorrentHandle, first: usize) -> anyhow::Result<RarSet> {
    let key = (handle.id(), first);
    if let Some(set) = RAR_SETS.lock().ok().and_then(|m| m.get(&key).cloned()) {
        return Ok(set);
    }
    let files = Engine::files(handle)?;
    let paths: Vec<&str> = files.iter().map(|(_, p, _)| p.as_str()).collect();
    let first_path = files
        .iter()
        .find(|(id, _, _)| *id == first)
        .map(|(_, p, _)| p.as_str())
        .context("unknown file")?;
    let volumes: Vec<usize> = rar::volume_set(&paths, first_path)
        .into_iter()
        .filter_map(|i| files.get(i).map(|(id, _, _)| *id))
        .collect();
    let reads: Vec<_> = volumes
        .iter()
        .map(|&file_id| {
            let handle = Arc::clone(handle);
            let engine = engine.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                engine
                    .stream_range(&handle, file_id, rar::HEAD_BYTES)
                    .await?
                    .take(rar::HEAD_BYTES)
                    .read_to_end(&mut head)
                    .await?;
                rar::parse_volume(&head)
            })
        })
        .collect();
    let mut entries = Vec::with_capacity(reads.len());
    for read in reads {
        entries.push(read.await??);
    }
    let set = (Arc::new(rar::layout(&entries)?), volumes);
    if let Ok(mut sets) = RAR_SETS.lock() {
        sets.insert(key, set.clone());
    }
    Ok(set)
}

/// Serves the file stored in the RAR set that `first` starts as if it were
/// one plain file: `Range` requests are mapped onto the volumes' slices.
async fn serve_rar(
    engine: &Engine,
    handle: &TorrentHandle,
    first: usize,
    head_only: bool,
    headers: &HeaderMap,
) -> anyhow::Result<Response> {
    let (layout, volumes) = rar_set(engine, handle, first).await?;
    let len = layout.len;
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|v| parse_range(v, len));
    let mut builder = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, content_type(&layout.name));
    let (start, end) = match range {
        None => (0, len.saturating_sub(1)),
        Some(Some((start, end))) => {
            builder = builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
            (start, end)
        }
        Some(None) => {
            return Ok(Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Body::empty())?);
        }
    };
    let body_len = if len == 0 { 0 } else { end - start + 1 };
    builder = builder.header(header::CONTENT_LENGTH, body_len);
    if head_only || body_len == 0 {
        return Ok(builder.body(Body::empty())?);
    }
    let slices: Vec<(usize, u64, u64)> = rar::slices(&layout, start, end)
        .into_iter()
        .filter_map(|(v, off, n)| volumes.get(v).map(|&file_id| (file_id, off, n)))
        .collect();
    let (mut writer, reader) = tokio::io::duplex(256 * 1024);
    let engine = engine.clone();
    let handle = Arc::clone(handle);
    let torrent_id = handle.id();
    tokio::spawn(async move {
        for (file_id, offset, n) in slices {
            let copied = async {
                let mut stream = engine.stream(&handle, file_id).await?;
                stream.seek(SeekFrom::Start(offset)).await?;
                engine.record_read(torrent_id, file_id, offset);
                let mut tracked = TrackedRead {
                    inner: Box::pin(stream),
                    engine: engine.clone(),
                    torrent_id,
                    file_id,
                    offset,
                }
                .take(n);
                tokio::io::copy(&mut tracked, &mut writer).await?;
                anyhow::Ok(())
            };
            // Stops when the player hangs up (the write fails) or a read fails.
            if let Err(e) = copied.await {
                tracing::debug!(file_id, error = %e, "RAR slice stopped");
                return;
            }
        }
    });
    Ok(builder.body(Body::from_stream(ReaderStream::with_capacity(
        reader,
        64 * 1024,
    )))?)
}

/// Forwards the request (with its `Range`) to an HTTP mirror and streams the answer back.
async fn proxy(url: &str, headers: &HeaderMap) -> anyhow::Result<Response> {
    static CLIENT: std::sync::LazyLock<reqwest::Client> =
        std::sync::LazyLock::new(reqwest::Client::new);
    let mut request = CLIENT.get(url);
    if let Some(range) = headers.get(header::RANGE) {
        request = request.header(reqwest::header::RANGE, range.as_bytes());
    }
    let upstream = request
        .send()
        .await
        .with_context(|| format!("fetching {url}"))?;
    let mut builder = Response::builder().status(StatusCode::from_u16(upstream.status().as_u16())?);
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(value) = upstream.headers().get(name.as_str()) {
            builder = builder.header(name, value.as_bytes());
        }
    }
    Ok(builder.body(Body::from_stream(upstream.bytes_stream()))?)
}

/// Passes reads through while recording how far into the file the player has read,
/// which is where librqbit focuses its downloading.
struct TrackedRead<R> {
    inner: Pin<Box<R>>,
    engine: Engine,
    torrent_id: usize,
    file_id: usize,
    offset: u64,
}

impl<R: AsyncRead> AsyncRead for TrackedRead<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let this = &mut *self;
        let result = this.inner.as_mut().poll_read(cx, buf);
        if matches!(result, Poll::Ready(Ok(()))) {
            this.offset += (buf.filled().len() - before) as u64;
            this.engine
                .record_read(this.torrent_id, this.file_id, this.offset);
        }
        result
    }
}

/// Running opt-in LAN HTTP server for casting to TVs and mobile browsers.
pub struct LanServer {
    /// Port the LAN listener is bound to, on every interface.
    port: u16,
    /// Per-session random token required on every LAN URL.
    pub token: String,
    subtitles: Arc<RwLock<HashMap<String, String>>>,
    media: Arc<RwLock<Vec<String>>>,
    caption_url: Arc<RwLock<Option<String>>>,
    watch_params: Arc<RwLock<Option<WebPlayerParams>>>,
    progress_tx: Arc<RwLock<Option<mpsc::UnboundedSender<ProgressUpdate>>>>,
    /// Home sharing: who's signed in, the library they see, conversions.
    pub home: Arc<crate::home::routes::HomeShared>,
    task: JoinHandle<()>,
}

impl Drop for LanServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl LanServer {
    /// Serves the video at `source`, a file or an address, to devices that
    /// can't open it themselves, and returns its LAN URL.
    #[must_use]
    pub fn register_media(&self, source: &str) -> String {
        let index = self.media.write().map_or(0, |mut media| {
            media.iter().position(|m| m == source).unwrap_or_else(|| {
                media.push(source.to_owned());
                media.len() - 1
            })
        });
        let name = source.split(['?', '#']).next().unwrap_or(source);
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
        format!(
            "http://{}/media/{}/{index}/{}",
            self.addr(),
            self.token,
            crate::webseed::encode_segment(name)
        )
    }

    /// Sets the subtitles named in the headers of videos, which Samsung TVs
    /// read.
    pub fn set_caption(&self, srt_url: Option<String>) {
        if let Ok(mut caption) = self.caption_url.write() {
            *caption = srt_url;
        }
    }

    /// Registers a subtitle file or address under `id` and returns its LAN
    /// SRT and VTT URLs.
    #[must_use]
    pub fn register_subtitle(&self, id: &str, source: &str) -> (String, String) {
        if let Ok(mut map) = self.subtitles.write() {
            map.insert(id.to_owned(), source.to_owned());
        }
        let srt = format!("http://{}/subtitles/{}/{id}.srt", self.addr(), self.token);
        let vtt = format!("http://{}/subtitles/{}/{id}.vtt", self.addr(), self.token);
        (srt, vtt)
    }

    /// Builds the tokenized LAN stream URL for a torrent file.
    #[must_use]
    pub fn stream_url(&self, torrent_id: usize, file_id: usize, path: &str) -> String {
        let name = path.rsplit('/').next().unwrap_or(path);
        format!(
            "http://{}/stream/{}/{torrent_id}/{file_id}/{}",
            self.addr(),
            self.token,
            crate::webseed::encode_segment(name)
        )
    }

    /// Returns the tokenized LAN web player URL (`GET /watch/{token}`).
    #[must_use]
    pub fn watch_url(&self) -> String {
        format!("http://{}/watch/{}", self.addr(), self.token)
    }

    /// Where other devices reach the server. Looked up each time: joining
    /// another Wi-Fi or turning a VPN on changes it while Sajilo is open.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        SocketAddr::new(
            lan_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            self.port,
        )
    }

    /// The address to open on a device.
    #[must_use]
    pub fn ip_url(&self) -> String {
        crate::home::discovery::ip_url(self.addr().ip(), self.port)
    }

    /// The link in the computer's code: it signs a phone in as the profile in
    /// use, then opens `play` (an item key) at `at` seconds, if given.
    #[must_use]
    pub fn pair_url(&self, play: Option<(&str, f64)>) -> String {
        let code = self.home.pair_code();
        let base = format!("{}/pair/{code}", self.ip_url());
        match play {
            Some((key, at)) => format!("{base}?play={key}&at={at:.0}"),
            None => base,
        }
    }

    /// A code that signs a device in and drops it into watch party `party`,
    /// watching `key`. Many devices may scan it while it's shown.
    #[must_use]
    pub fn party_url(&self, key: &str, party: &str) -> String {
        let code = self.home.pair_code();
        format!("{}/pair/{code}?play={key}&party={party}", self.ip_url())
    }

    /// Returns the tokenized progress endpoint (`POST /api/progress/{token}`).
    #[must_use]
    pub fn progress_url(&self) -> String {
        format!("http://{}/api/progress/{}", self.addr(), self.token)
    }

    /// Updates the active web player parameters and progress channel.
    pub fn set_watch_session(
        &self,
        params: Option<WebPlayerParams>,
        tx: Option<mpsc::UnboundedSender<ProgressUpdate>>,
    ) {
        if let Ok(mut w) = self.watch_params.write() {
            *w = params;
        }
        if let Ok(mut p) = self.progress_tx.write() {
            *p = tx;
        }
    }
}

#[derive(Clone)]
struct LanState {
    engine: Option<Engine>,
    token: String,
    subtitles: Arc<RwLock<HashMap<String, String>>>,
    media: Arc<RwLock<Vec<String>>>,
    caption_url: Arc<RwLock<Option<String>>>,
    watch_params: Arc<RwLock<Option<WebPlayerParams>>>,
    progress_tx: Arc<RwLock<Option<mpsc::UnboundedSender<ProgressUpdate>>>>,
}

/// This computer's address on the home network, never a VPN's.
#[must_use]
pub fn lan_ip() -> Option<IpAddr> {
    let interfaces: Vec<(String, Ipv4Addr)> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            IpAddr::V4(ip) => Some((i.name, ip)),
            IpAddr::V6(_) => None,
        })
        .collect();
    crate::home::discovery::home_address(route_ip(), &interfaces).map(IpAddr::V4)
}

/// The address this computer reaches the internet from. Nothing is sent.
fn route_ip() -> Option<Ipv4Addr> {
    let sock = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((Ipv4Addr::new(192, 0, 2, 1), 80)).ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

/// Ports the LAN server tries, in order.
///
/// 80 keeps the address
/// short: just the computer's IP. If something else holds it,
/// 28483 stays the same between runs, so bookmarks keep working; nothing well
/// known uses it, and it sits below every system's range of temporary ports
/// (32768 and up). 0 is any free port, as a last resort.
pub const LAN_PORTS: [u16; 3] = [80, 28483, 0];

/// Starts the LAN HTTP server (casting, the web player and home sharing) on
/// every interface, with a fresh per-session token for casting.
///
/// # Errors
/// Fails when no port can be bound.
pub async fn start_lan(
    engine: Engine,
    home_sessions: Option<PathBuf>,
    home_reports: mpsc::UnboundedSender<crate::home::routes::HomeReport>,
) -> anyhow::Result<LanServer> {
    let mut bound = None;
    for port in LAN_PORTS {
        match tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            Ok(listener) => {
                bound = Some(listener);
                break;
            }
            Err(e) => tracing::debug!(port, error = %e, "LAN port taken"),
        }
    }
    let listener = bound.context("binding LAN stream server")?;
    let port = listener.local_addr()?.port();
    let token = crate::torznab_server::new_api_key();
    let subtitles = Arc::new(RwLock::new(HashMap::new()));
    let media = Arc::new(RwLock::new(Vec::new()));
    let caption_url = Arc::new(RwLock::new(None));
    let watch_params = Arc::new(RwLock::new(None));
    let progress_tx = Arc::new(RwLock::new(None));
    let state = LanState {
        engine: Some(engine),
        token: token.clone(),
        subtitles: Arc::clone(&subtitles),
        media: Arc::clone(&media),
        caption_url: Arc::clone(&caption_url),
        watch_params: Arc::clone(&watch_params),
        progress_tx: Arc::clone(&progress_tx),
    };
    let home = Arc::new(crate::home::routes::HomeShared::new(
        home_sessions,
        home_reports,
    ));
    let app = lan_app(state, Arc::clone(&home));
    let task = tokio::spawn(async move {
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        if let Err(e) = axum::serve(listener, service).await {
            tracing::error!(error = %e, "LAN stream server stopped");
        }
    });
    Ok(LanServer {
        port,
        token,
        subtitles,
        media,
        caption_url,
        watch_params,
        progress_tx,
        home,
        task,
    })
}

/// Casting's routes and home sharing's, on one server.
fn lan_app(state: LanState, home: Arc<crate::home::routes::HomeShared>) -> Router {
    lan_router(state).merge(crate::home::routes::router(home))
}

fn lan_router(state: LanState) -> Router {
    Router::new()
        .route("/stream/{token}/{torrent}/{file}", get(lan_stream_file))
        .route(
            "/stream/{token}/{torrent}/{file}/{name}",
            get(lan_stream_named_file),
        )
        .route("/subtitles/{token}/{id}", get(lan_subtitle))
        .route("/media/{token}/{index}/{name}", get(lan_media))
        // Chromecast's player fetches subtitles (and some media) cross-origin.
        .route_layer(axum::middleware::map_response(allow_any_origin))
        .route("/watch/{token}", get(lan_watch))
        .route("/api/progress/{token}", post(lan_progress))
        .with_state(state)
}

async fn allow_any_origin(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    response
}

async fn lan_watch(State(state): State<LanState>, Path(token): Path<String>) -> Response {
    if !token_matches(&token, &state.token) {
        return (StatusCode::FORBIDDEN, "invalid token").into_response();
    }
    let params = state.watch_params.read().ok().and_then(|w| w.clone());
    let Some(params) = params else {
        return (StatusCode::NOT_FOUND, "nothing is playing").into_response();
    };
    Html(render_html(&params)).into_response()
}

async fn lan_progress(
    State(state): State<LanState>,
    Path(token): Path<String>,
    body: Bytes,
) -> Response {
    if !token_matches(&token, &state.token) {
        return (StatusCode::FORBIDDEN, "invalid token").into_response();
    }
    if body.len() > 4096 {
        return (StatusCode::PAYLOAD_TOO_LARGE, "payload too large").into_response();
    }
    let Ok(update) = serde_json::from_slice::<ProgressUpdate>(&body) else {
        return (StatusCode::BAD_REQUEST, "invalid progress json").into_response();
    };
    if let Ok(guard) = state.progress_tx.read()
        && let Some(tx) = guard.as_ref()
    {
        let _closed = tx.send(update);
    }
    StatusCode::NO_CONTENT.into_response()
}

fn token_matches(given: &str, expected: &str) -> bool {
    let a = given.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn apply_dlna_headers(headers: &mut HeaderMap, caption_url: Option<&str>) {
    headers.insert(
        HeaderName::from_static("contentfeatures.dlna.org"),
        HeaderValue::from_static(crate::cast::dlna::FEATURES),
    );
    headers.insert(
        HeaderName::from_static("transfermode.dlna.org"),
        HeaderValue::from_static("Streaming"),
    );
    if let Some(url) = caption_url
        && let Ok(val) = HeaderValue::from_str(url)
    {
        headers.insert(HeaderName::from_static("captioninfo.sec"), val);
    }
}

async fn lan_stream_named_file(
    State(state): State<LanState>,
    Path((token, torrent_id, file_id, _name)): Path<(String, usize, usize, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    lan_stream_file(
        State(state),
        Path((token, torrent_id, file_id)),
        method,
        headers,
    )
    .await
}

async fn lan_stream_file(
    State(state): State<LanState>,
    Path((token, torrent_id, file_id)): Path<(String, usize, usize)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if !token_matches(&token, &state.token) {
        return (StatusCode::FORBIDDEN, "invalid token").into_response();
    }
    let Some(engine) = &state.engine else {
        return (StatusCode::SERVICE_UNAVAILABLE, "engine unavailable").into_response();
    };
    let caption = state.caption_url.read().ok().and_then(|c| c.clone());
    match serve(
        engine,
        torrent_id,
        file_id,
        method == Method::HEAD,
        &headers,
        caption.as_deref(),
        true,
    )
    .await
    {
        Ok(mut response) => {
            apply_dlna_headers(response.headers_mut(), caption.as_deref());
            response
        }
        Err(e) => {
            tracing::warn!(torrent_id, file_id, error = %e, "LAN stream request failed");
            (StatusCode::NOT_FOUND, e.to_string()).into_response()
        }
    }
}

async fn read_subtitle(source: &str) -> anyhow::Result<String> {
    let bytes = if source.starts_with("http://") || source.starts_with("https://") {
        let response = reqwest::get(source).await?.error_for_status()?;
        response.bytes().await?.to_vec()
    } else {
        tokio::fs::read(source).await?
    };
    Ok(crate::cast::subtitle::decode(&bytes))
}

/// A video registered with [`LanServer::register_media`].
async fn lan_media(
    State(state): State<LanState>,
    Path((token, index, name)): Path<(String, usize, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if !token_matches(&token, &state.token) {
        return (StatusCode::FORBIDDEN, "invalid token").into_response();
    }
    let source = state.media.read().ok().and_then(|m| m.get(index).cloned());
    let Some(source) = source else {
        return (StatusCode::NOT_FOUND, "video not found").into_response();
    };
    let caption = state.caption_url.read().ok().and_then(|c| c.clone());
    let served = if source.starts_with("http://") || source.starts_with("https://") {
        proxy(&source, &headers).await
    } else {
        serve_path(&source, &name, method == Method::HEAD, &headers).await
    };
    match served {
        Ok(mut response) => {
            apply_dlna_headers(response.headers_mut(), caption.as_deref());
            response
        }
        Err(e) => {
            tracing::warn!(error = format!("{e:#}"), "a video for a device");
            (StatusCode::NOT_FOUND, "video unreadable").into_response()
        }
    }
}

/// Serves a file of the viewer's, or the part of it asked for.
async fn serve_path(
    path: &str,
    name: &str,
    head: bool,
    headers: &HeaderMap,
) -> anyhow::Result<Response> {
    use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
    let mut file = tokio::fs::File::open(path).await?;
    let len = file.metadata().await?.len();
    let asked = headers.get(header::RANGE).and_then(|r| r.to_str().ok());
    let range = asked.map(|r| parse_range(r, len));
    if range == Some(None) {
        return Ok(Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{len}"))
            .body(Body::empty())?);
    }
    let (start, end) = range
        .flatten()
        .unwrap_or_else(|| (0, len.saturating_sub(1)));
    let size = if len == 0 { 0 } else { end - start + 1 };
    let mut builder = Response::builder()
        .header(header::CONTENT_TYPE, content_type(name))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, size);
    if asked.is_some() {
        builder = builder
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
    }
    if head {
        return Ok(builder.body(Body::empty())?);
    }
    file.seek(std::io::SeekFrom::Start(start)).await?;
    file.set_max_buf_size(1024 * 1024);
    Ok(builder.body(device_body(file.take(size), true))?)
}

/// A TV or phone keeps little itself, so Sajilo reads ahead for it.
fn device_body(reader: impl AsyncRead + Send + Unpin + 'static, complete: bool) -> Body {
    let ready = if complete {
        read_ahead::COMPLETE
    } else {
        read_ahead::DOWNLOADING
    };
    body_of(ReadAhead::new(reader, ready))
}

/// mpv reads ahead by itself; a device needs it done here.
fn body_for(
    reader: impl AsyncRead + Send + Unpin + 'static,
    for_device: bool,
    complete: bool,
) -> Body {
    if for_device {
        device_body(reader, complete)
    } else {
        body_of(reader)
    }
}

fn body_of(reader: impl AsyncRead + Send + 'static) -> Body {
    Body::from_stream(ReaderStream::with_capacity(reader, 64 * 1024))
}

async fn lan_subtitle(
    State(state): State<LanState>,
    Path((token, id)): Path<(String, String)>,
) -> Response {
    if !token_matches(&token, &state.token) {
        return (StatusCode::FORBIDDEN, "invalid token").into_response();
    }
    let want_vtt = std::path::Path::new(&id)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vtt"));
    let key = id
        .strip_suffix(".vtt")
        .or_else(|| id.strip_suffix(".srt"))
        .unwrap_or(&id);
    let path = state
        .subtitles
        .read()
        .ok()
        .and_then(|map| map.get(key).cloned());
    let Some(path) = path else {
        return (StatusCode::NOT_FOUND, "subtitle not found").into_response();
    };
    let raw = match read_subtitle(&path).await {
        Ok(raw) => raw,
        Err(e) => {
            tracing::warn!(error = format!("{e:#}"), "subtitles for a device");
            return (StatusCode::NOT_FOUND, "subtitle unreadable").into_response();
        }
    };
    if want_vtt {
        let vtt = if raw.trim_start().starts_with("WEBVTT") {
            raw
        } else {
            srt_to_vtt(&raw)
        };
        ([(header::CONTENT_TYPE, "text/vtt; charset=utf-8")], vtt).into_response()
    } else {
        (
            [(header::CONTENT_TYPE, "application/x-subrip; charset=utf-8")],
            raw,
        )
            .into_response()
    }
}

/// Converts `SubRip` (`.srt`) subtitle text into `WebVTT` (`.vtt`) for HTML5 `<track>`.
#[must_use]
pub fn srt_to_vtt(srt: &str) -> String {
    let cleaned = srt.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut out = String::with_capacity(cleaned.len() + 16);
    out.push_str("WEBVTT\n\n");
    for line in cleaned.lines() {
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn casting_and_home_sharing_routes_fit_on_one_server() {
        let state = super::LanState {
            engine: None,
            token: "t".to_owned(),
            subtitles: std::sync::Arc::default(),
            media: std::sync::Arc::default(),
            caption_url: std::sync::Arc::default(),
            watch_params: std::sync::Arc::default(),
            progress_tx: std::sync::Arc::default(),
        };
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let home = std::sync::Arc::new(crate::home::routes::HomeShared::new(None, tx));
        // Overlapping routes panic here, as they would when the app starts.
        let _app = super::lan_app(state, home);
    }

    use super::*;

    #[test]
    fn parses_ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
    }

    #[test]
    fn rejects_unsatisfiable_or_multi_ranges() {
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=20-10", 100), None);
        assert_eq!(parse_range("bytes=0-1,5-6", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
    }

    #[test]
    fn picks_video_content_types() {
        assert_eq!(content_type("a/b.MKV"), "video/x-matroska");
        assert_eq!(content_type("a.mp4"), "video/mp4");
        assert_eq!(content_type("a.bin"), "application/octet-stream");
    }

    #[test]
    fn converts_srt_to_vtt() {
        let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:03,250\r\nHello, world!\r\n\r\n2\r\n00:01:02,000 --> 00:01:04,000\r\nSecond line\r\n";
        let vtt = srt_to_vtt(srt);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.500 --> 00:00:03.250"));
        assert!(vtt.contains("00:01:02.000 --> 00:01:04.000"));
        assert!(vtt.contains("Hello, world!"));
    }

    #[test]
    fn validates_tokens_in_constant_time() {
        assert!(token_matches("abc123", "abc123"));
        assert!(!token_matches("abc123", "abc124"));
        assert!(!token_matches("abc123", "abc12"));
    }

    #[tokio::test]
    async fn a_file_here_plays_on_a_tv() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let film = dir.path().join("My film.mkv");
        std::fs::write(&film, b"0123456789")?;
        let state = LanState {
            engine: None,
            token: "secret".to_owned(),
            subtitles: std::sync::Arc::default(),
            media: Arc::new(RwLock::new(vec![film.to_string_lossy().into_owned()])),
            caption_url: std::sync::Arc::default(),
            watch_params: std::sync::Arc::default(),
            progress_tx: std::sync::Arc::default(),
        };
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move { axum::serve(listener, lan_router(state)).await });
        let client = reqwest::Client::new();
        let url = format!("http://{addr}/media/secret/0/My%20film.mkv");

        let whole = client.get(&url).send().await?;
        assert_eq!(whole.status(), 200);
        assert_eq!(whole.bytes().await?.as_ref(), b"0123456789");
        let part = client.get(&url).header("Range", "bytes=3-5").send().await?;
        assert_eq!(part.status(), 206);
        assert_eq!(part.headers()["content-range"], "bytes 3-5/10");
        assert_eq!(part.bytes().await?.as_ref(), b"345");
        let head = client.head(&url).send().await?;
        assert_eq!(head.headers()["content-length"], "10");
        for wrong in ["wrong/0", "secret/7"] {
            let url = format!("http://{addr}/media/{wrong}/a.mkv");
            assert!(client.get(url).send().await?.status().is_client_error());
        }
        Ok(())
    }

    #[tokio::test]
    async fn lan_routes_enforce_token_and_serve_subtitles_and_dlna_headers() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let srt_path = dir.path().join("en.srt");
        std::fs::write(&srt_path, "1\n00:00:01,000 --> 00:00:02,000\nHi\n")?;

        let state = LanState {
            engine: None,
            token: "secret-token".to_owned(),
            subtitles: Arc::new(RwLock::new(HashMap::from([(
                "en".to_owned(),
                srt_path.to_string_lossy().into_owned(),
            )]))),
            media: Arc::default(),
            caption_url: Arc::new(RwLock::new(None)),
            watch_params: Arc::new(RwLock::new(None)),
            progress_tx: Arc::new(RwLock::new(None)),
        };
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let app = lan_router(state);
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let bad = client
            .get(format!("http://{addr}/subtitles/wrong/en.vtt"))
            .send()
            .await?;
        assert_eq!(bad.status(), StatusCode::FORBIDDEN);

        let vtt = client
            .get(format!("http://{addr}/subtitles/secret-token/en.vtt"))
            .send()
            .await?;
        assert_eq!(vtt.status(), StatusCode::OK);
        assert_eq!(
            vtt.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("text/vtt; charset=utf-8")
        );
        assert_eq!(
            vtt.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some("*")
        );
        let body = vtt.text().await?;
        assert!(body.starts_with("WEBVTT\n\n"));
        assert!(body.contains("00:00:01.000 --> 00:00:02.000"));

        let srt = client
            .get(format!("http://{addr}/subtitles/secret-token/en.srt"))
            .send()
            .await?;
        assert_eq!(srt.status(), StatusCode::OK);
        assert_eq!(
            srt.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/x-subrip; charset=utf-8")
        );

        let mut headers = HeaderMap::new();
        apply_dlna_headers(
            &mut headers,
            Some("http://192.168.1.10:9000/subtitles/t/en.srt"),
        );
        assert_eq!(
            headers
                .get("transferMode.dlna.org")
                .and_then(|v| v.to_str().ok()),
            Some("Streaming")
        );
        let features = headers.get("contentFeatures.dlna.org");
        assert!(
            features
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("DLNA.ORG_OP=01")),
            "without it a Samsung TV can't jump"
        );
        assert_eq!(
            headers.get("CaptionInfo.sec").and_then(|v| v.to_str().ok()),
            Some("http://192.168.1.10:9000/subtitles/t/en.srt")
        );

        task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn lan_watch_and_progress_routes_work_and_enforce_token() -> anyhow::Result<()> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let params = WebPlayerParams {
            title: "Test Show".to_owned(),
            subtitle_label: Some("English".to_owned()),
            stream_url: "http://192.168.1.10:9000/stream/secret/0/0/ep.mp4".to_owned(),
            vtt_url: Some("http://192.168.1.10:9000/subtitles/secret/en.vtt".to_owned()),
            progress_url: "http://192.168.1.10:9000/api/progress/secret".to_owned(),
            start_secs: 42.0,
        };
        let state = LanState {
            engine: None,
            token: "secret".to_owned(),
            subtitles: Arc::new(RwLock::new(HashMap::new())),
            media: Arc::default(),
            caption_url: Arc::new(RwLock::new(None)),
            watch_params: Arc::new(RwLock::new(Some(params))),
            progress_tx: Arc::new(RwLock::new(Some(tx))),
        };
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let app = lan_router(state);
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let bad_watch = client
            .get(format!("http://{addr}/watch/nope"))
            .send()
            .await?;
        assert_eq!(bad_watch.status(), StatusCode::FORBIDDEN);

        let watch = client
            .get(format!("http://{addr}/watch/secret"))
            .send()
            .await?;
        assert_eq!(watch.status(), StatusCode::OK);
        let html = watch.text().await?;
        assert!(html.contains("Test Show"));
        assert!(html.contains("sendBeacon"));

        let post = client
            .post(format!("http://{addr}/api/progress/secret"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(r#"{"position_secs":123.5,"duration_secs":1400.0,"paused":true}"#)
            .send()
            .await?;
        assert_eq!(post.status(), StatusCode::NO_CONTENT);
        let update = rx.recv().await.context("missing progress update")?;
        assert_eq!(
            update,
            ProgressUpdate {
                position_secs: 123.5,
                duration_secs: 1400.0,
                paused: true,
            }
        );

        task.abort();
        Ok(())
    }
}
