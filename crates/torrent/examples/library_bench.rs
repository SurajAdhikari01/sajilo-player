//! Measures what a large library costs: `cargo run --release -p torrent
//! --example library_bench -- [titles] [history entries]`.
//!
//! Makes up a library in a temporary folder and runs the real controller over
//! it, without a player. Prints the size of the saved file, how long loading
//! and saving take, the time until the first full snapshot, how many
//! snapshots and how much CPU an idle quarter of a minute takes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};
use torrent::controller::{self, Snapshot};
use torrent::library::{Library, MOVIE_KEY, Progress, Title, TitleKind, WatchEvent, episode_key};
use torrent::metadata::{EpisodeMeta, Metadata};

/// CPU seconds this process has used, from `ps`.
fn cpu_secs() -> anyhow::Result<f64> {
    let out = std::process::Command::new("ps")
        .args(["-o", "time=", "-p", &std::process::id().to_string()])
        .output()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    Ok(text
        .split([':', '-'])
        .filter_map(|part| part.parse::<f64>().ok())
        .fold(0.0, |total, part| total.mul_add(60.0, part)))
}

fn made_up(titles: usize, history: usize) -> Library {
    let mut library = Library::default();
    for n in 0..titles {
        let series = n % 3 == 0;
        let mut title = Title {
            id: format!("tmdb:{}:{n}", if series { "tv" } else { "movie" }),
            kind: if series {
                TitleKind::Series
            } else {
                TitleKind::Movie
            },
            name: format!("Title number {n}"),
            added_at: 1_700_000_000,
            ..Title::default()
        };
        let mut meta = Metadata {
            title: title.name.clone(),
            overview: "Something happens to somebody, and then it goes on. ".repeat(4),
            poster_url: Some(format!("https://image.example/w500/{n}.jpg")),
            backdrop_url: Some(format!("https://image.example/w1280/{n}.jpg")),
            ..Metadata::default()
        };
        let keys: Vec<String> = if series {
            (1..=20).map(|e| episode_key(1, e)).collect()
        } else {
            vec![MOVIE_KEY.to_owned()]
        };
        for (e, key) in (1..).zip(keys) {
            if series {
                meta.episodes.push(EpisodeMeta {
                    season: 1,
                    episode: e,
                    name: format!("Episode {e}"),
                    overview: "In this one, more happens. ".repeat(4),
                    ..EpisodeMeta::default()
                });
            }
            let progress = Progress {
                position_secs: 600.0,
                duration_secs: 3_000.0,
                watched: e % 2 == 0,
                last_watched_at: 1_700_000_000 + u64::from(e),
                ..Progress::default()
            };
            title.progress.insert(key, progress);
        }
        title.metadata = Some(meta);
        library.titles.push(title);
    }
    for (n, at) in (0..history).zip(1_700_000_000..) {
        library.history.push(WatchEvent {
            profile: String::new(),
            title: format!("tmdb:movie:{}", n % titles.max(1)),
            key: MOVIE_KEY.to_owned(),
            at,
            secs_watched: 1_200,
            finished: true,
        });
    }
    library
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1).filter_map(|a| a.parse().ok());
    let (titles, history) = (args.next().unwrap_or(5_000), args.next().unwrap_or(5_000));
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("library.json");
    let library = made_up(titles, history);

    let from = Instant::now();
    library.save(&path)?;
    let saved = from.elapsed();
    let from = Instant::now();
    let copy = library.clone();
    println!("{titles} titles, {history} history entries");
    println!("copy     {:>8.1} ms", from.elapsed().as_secs_f64() * 1e3);
    drop(copy);
    println!(
        "save     {:>8.1} ms, {:.1} MB",
        saved.as_secs_f64() * 1e3,
        f64::from(u32::try_from(std::fs::metadata(&path)?.len())?) / 1e6
    );
    let from = Instant::now();
    drop(Library::load(&path)?);
    println!("load     {:>8.1} ms", from.elapsed().as_secs_f64() * 1e3);

    let (_commands, command_rx) = mpsc::channel(8);
    let (_player, player_rx) = mpsc::channel(8);
    let (snapshot_tx, mut snapshots) = watch::channel(Arc::new(Snapshot::default()));
    let from = Instant::now();
    let data = folder.path().to_owned();
    let running = tokio::spawn(Box::pin(controller::run(
        data,
        command_rx,
        snapshot_tx,
        Err("no player here".to_owned()),
        player_rx,
    )));
    while !(snapshots.borrow().ready && snapshots.borrow().titles.len() >= titles) {
        snapshots.changed().await?;
    }
    println!("ready    {:>8.1} ms", from.elapsed().as_secs_f64() * 1e3);
    // What starting up began gets a moment to finish.
    tokio::time::sleep(Duration::from_secs(10)).await;

    let (cpu, until) = (cpu_secs()?, Instant::now() + Duration::from_secs(15));
    let mut published = 0_u32;
    while tokio::time::timeout_at(until.into(), snapshots.changed())
        .await
        .is_ok_and(|changed| changed.is_ok())
    {
        published += 1;
    }
    println!(
        "idle     {published} snapshots, {:.1}% of a core",
        (cpu_secs()? - cpu) / 15.0 * 100.0
    );
    running.abort();
    Ok(())
}
