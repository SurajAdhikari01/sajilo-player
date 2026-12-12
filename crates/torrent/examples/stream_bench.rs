//! Measures how fast a torrent stream starts and keeps up, through the same
//! engine Sajilo plays from.
//!
//! `cargo run -p torrent --example stream_bench -- [--secs 60] [--extra-streams N]
//! [--tcp-only] [--no-trackers] [--proxy URL] [source ...]`
//!
//! For each source (a magnet link or a `.torrent` path; by default three public
//! test films from webtorrent.io), it prints:
//! - the time until the file list arrived;
//! - how long opening the stream waited for the engine;
//! - the time until the first 2 MiB of the largest video could be read, which
//!   is about when a player shows a first frame;
//! - the read rate over `--secs` seconds, and peers at the end.
//!
//! `--extra-streams N` first opens N other streams that wait near the end of
//! the file, as priming reads and pre-warms do, to show whether the player's
//! own stream then has to wait for one.
//!
//! `--tcp-only` turns uTP off and `--no-trackers` leaves out the bundled public
//! trackers, to compare against the defaults. `--proxy` goes through a SOCKS5
//! proxy, which also stops Sajilo listening for peers.
//!
//! Everything is downloaded into a temporary folder that is deleted at the end.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use torrent::engine::{Engine, Network, PeerTransport};

/// Public test films served by webtorrent.io (Blender Foundation, CC BY).
const DEFAULT_SOURCES: &[&str] = &[
    "magnet:?xt=urn:btih:08ada5a7a6183aae1e09d831df6748d566095a10&dn=Sintel&tr=udp%3A%2F%2Fexplodie.org%3A6969&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&tr=wss%3A%2F%2Ftracker.webtorrent.dev",
    "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny&tr=udp%3A%2F%2Fexplodie.org%3A6969&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&tr=wss%3A%2F%2Ftracker.webtorrent.dev",
    "magnet:?xt=urn:btih:c9e15763f722f23e98a29decdfae341b98d53056&dn=Cosmos+Laundromat&tr=udp%3A%2F%2Fexplodie.org%3A6969&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&tr=wss%3A%2F%2Ftracker.webtorrent.dev",
];

/// Bytes read before playback counts as started.
const FIRST_FRAME_BYTES: u64 = 2 * 1024 * 1024;

/// Longest wait for a file list or the first bytes before a source is skipped.
const GIVE_UP: Duration = Duration::from_secs(120);

struct Options {
    secs: u64,
    extra_streams: usize,
    network: Network,
    sources: Vec<String>,
}

fn parse_args() -> anyhow::Result<Options> {
    let mut options = Options {
        secs: 60,
        extra_streams: 0,
        network: Network {
            public_trackers: true,
            ..Network::default()
        },
        sources: Vec::new(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--tcp-only" => options.network.transport = PeerTransport::Tcp,
            "--no-trackers" => options.network.public_trackers = false,
            "--proxy" => {
                options.network.socks5_proxy = Some(args.next().context("--proxy needs a URL")?);
            }
            "--secs" => options.secs = args.next().context("--secs needs a number")?.parse()?,
            "--extra-streams" => {
                options.extra_streams = args
                    .next()
                    .context("--extra-streams needs a number")?
                    .parse()?;
            }
            _ => options.sources.push(arg),
        }
    }
    if options.sources.is_empty() {
        options.sources = DEFAULT_SOURCES.iter().map(|&s| s.to_owned()).collect();
    }
    Ok(options)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let options = parse_args()?;
    let dir = tempfile::tempdir()?;
    let engine = Engine::start_with_vpn(
        dir.path().join("downloads"),
        dir.path().join("session"),
        &HashMap::new(),
        options.network.clone(),
    )
    .await?;
    println!("source | file list | stream wait | first 2 MiB | read rate | peers | piece size");
    for source in &options.sources {
        let name = source
            .split("dn=")
            .nth(1)
            .and_then(|s| s.split('&').next())
            .unwrap_or(source);
        match bench(&engine, source, &options).await {
            Ok(line) => println!("{name} | {line}"),
            Err(e) => println!("{name} | failed: {e:#}"),
        }
    }
    Ok(())
}

async fn bench(engine: &Engine, source: &str, options: &Options) -> anyhow::Result<String> {
    let asked = Instant::now();
    let handle = tokio::time::timeout(GIVE_UP, engine.add(source))
        .await
        .context("no file list in time")??;
    let file_list = asked.elapsed();
    let video = Engine::videos(&handle)?
        .into_iter()
        .max_by_key(|v| v.len)
        .context("no video in the torrent")?;
    engine
        .select_files(&handle, &HashSet::from([video.file_id]))
        .await?;

    // Streams that wait near the end of the file, holding their permits.
    let mut waiting = Vec::new();
    for i in 0..options.extra_streams {
        let engine = engine.clone();
        let handle = handle.clone();
        let offset = video.len.saturating_sub(1024 * 1024 * (i as u64 + 1));
        waiting.push(tokio::spawn(async move {
            let mut stream = engine.stream(&handle, video.file_id).await?;
            stream.seek(std::io::SeekFrom::Start(offset)).await?;
            let mut byte = [0_u8; 1];
            stream.read_exact(&mut byte).await?;
            anyhow::Ok(())
        }));
    }
    tokio::time::sleep(Duration::from_millis(200)).await;

    let opening = Instant::now();
    let mut stream = tokio::time::timeout(GIVE_UP, engine.stream(&handle, video.file_id))
        .await
        .context("the stream never opened")??;
    let stream_wait = opening.elapsed();
    let mut buf = vec![0_u8; 256 * 1024];
    let mut read = 0_u64;
    while read < FIRST_FRAME_BYTES.min(video.len) {
        let n = tokio::time::timeout(GIVE_UP, stream.read(&mut buf))
            .await
            .context("the first bytes never came")??;
        anyhow::ensure!(n > 0, "the file ended early");
        read += n as u64;
    }
    let first_bytes = asked.elapsed();

    let rate_from = Instant::now();
    let rate_start = read;
    let until = rate_from + Duration::from_secs(options.secs);
    while read < video.len {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, stream.read(&mut buf)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => read += n as u64,
            Ok(Err(e)) => return Err(e.into()),
        }
    }
    #[expect(clippy::cast_precision_loss, reason = "a rate for display")]
    let rate = (read - rate_start) as f64 / rate_from.elapsed().as_secs_f64() / 1_048_576.0;
    let peers = Engine::stats(&handle).peers;
    let piece = Engine::piece_len(&handle).unwrap_or(0) / 1024;
    drop(stream);
    for task in waiting {
        task.abort();
    }
    engine.remove(&handle, true).await?;
    Ok(format!(
        "{:.1} s | {} ms | {:.1} s | {rate:.2} MiB/s | {peers} | {piece} KiB",
        file_list.as_secs_f64(),
        stream_wait.as_millis(),
        first_bytes.as_secs_f64(),
    ))
}
