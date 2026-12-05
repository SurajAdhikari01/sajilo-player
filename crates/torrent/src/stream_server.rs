//! A local HTTP server that streams torrent files to the player as they download.
//!
//! mpv opens `http://127.0.0.1:<port>/stream/<torrent id>/<file id>` and seeks with
//! `Range` requests. librqbit's `FileStream` moves the download to wherever the
//! player is reading, so playback can start before the file is complete. The
//! first request for an unfinished file also has the engine fetch its start and end
//! early ([`Engine::prime`]), where MP4 and MKV keep what the player reads first.

use std::io::SeekFrom;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};

use anyhow::Context as _;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncSeekExt as _, ReadBuf};
use tokio_util::io::ReaderStream;

use crate::engine::Engine;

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
    headers: HeaderMap,
) -> Response {
    stream_file(State(engine), Path((torrent_id, file_id)), headers).await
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
    headers: HeaderMap,
) -> Response {
    match serve(&engine, torrent_id, file_id, &headers).await {
        Ok(response) => response,
        Err(e) => {
            tracing::warn!(torrent_id, file_id, error = %e, "stream request failed");
            (StatusCode::NOT_FOUND, e.to_string()).into_response()
        }
    }
}

#[expect(
    clippy::significant_drop_tightening,
    reason = "the stream becomes the response body, so it must live to the end"
)]
async fn serve(
    engine: &Engine,
    torrent_id: usize,
    file_id: usize,
    headers: &HeaderMap,
) -> anyhow::Result<Response> {
    let handle = engine.get(torrent_id).context("unknown torrent")?;
    let name = handle
        .with_metadata(|m| {
            m.file_infos
                .get(file_id)
                .map(|f| f.relative_filename.to_string_lossy().into_owned())
        })?
        .context("unknown file")?;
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

    if !complete {
        engine.prime(&handle, file_id);
    }
    let mut stream = handle.stream(file_id).await?;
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
    stream.seek(SeekFrom::Start(start)).await?;
    engine.record_read(torrent_id, file_id, start);
    let tracked = TrackedRead {
        inner: Box::pin(stream),
        engine: engine.clone(),
        torrent_id,
        file_id,
        offset: start,
    };
    let body = Body::from_stream(ReaderStream::with_capacity(
        tracked.take(body_len),
        64 * 1024,
    ));
    Ok(builder
        .header(header::CONTENT_LENGTH, body_len)
        .body(body)?)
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

#[cfg(test)]
mod tests {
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
}
