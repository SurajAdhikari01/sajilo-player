//! Prefetch experiments: one record per playback, and summaries per strategy.
//!
//! Every time something is played, Sajilo notes which prefetch strategy was active,
//! how much of the file was already on disk, how long it took until the first frame,
//! and how often playback stalled waiting for data. Records are appended to a JSON
//! Lines file so they survive restarts and can be analysed elsewhere.

use std::io::Write as _;
use std::path::Path;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

/// Playback counts as instant when the first frame appears this quickly.
pub const INSTANT_MS: u64 = 1500;

/// What happened during one playback.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayRecord {
    /// When Play was pressed (Unix seconds).
    pub at: u64,
    /// Title of the show or movie.
    pub title: String,
    /// Episode label such as `S01E03`.
    pub episode: String,
    /// Prefetch strategy that was active, e.g. `Next 2`.
    pub strategy: String,
    /// File size in bytes.
    pub file_size: u64,
    /// Share of the file (0–1) already downloaded when Play was pressed.
    pub ready_fraction: f32,
    /// Download speed for the torrent when Play was pressed, in MiB/s.
    pub down_mibps_at_start: f64,
    /// Milliseconds from Play to the first frame; `None` if it never started.
    pub startup_ms: Option<u64>,
    /// Times playback stopped to wait for data.
    pub stalls: u32,
    /// Total seconds spent waiting for data after the first frame.
    pub stall_secs: f64,
    /// Seconds of video played.
    pub watched_secs: f64,
    /// The torrent was fetched while the viewer hovered the card or opened its
    /// page, before the click.
    pub hover_prefetched: bool,
    /// A stalled source handed over to the start-up race's runner-up, kept on
    /// standby.
    pub standby_used: bool,
    /// Playback started part-way in, at a saved position.
    pub resumed: bool,
    /// Milliseconds the start-up race ran before this source was played; `None`
    /// when there was no race (a downloaded copy, a direct link, a manual pick).
    pub race_ms: Option<u64>,
    /// Peers connected to the torrent when Play was pressed.
    pub peers_at_start: u32,
    /// The torrent's piece size in bytes; a whole piece must arrive before any
    /// of it can be played.
    pub piece_len: u32,
    /// Most torrent streams open at once during this playback.
    pub open_streams_peak: u32,
    /// Longest wait, in milliseconds, for the torrent engine to open a stream
    /// during this playback.
    pub stream_wait_ms: u64,
    /// Milliseconds from the start of the start-up race until a source sent
    /// its file list; `None` when there was no race.
    pub metadata_ms: Option<u64>,
    /// Stalled sources Sajilo switched away from before this one played.
    pub failovers: u32,
}

/// Human name for a prefetch setting.
#[must_use]
pub fn strategy_label(lookahead: usize, whole_show: bool) -> String {
    match (whole_show, lookahead) {
        (true, _) => "Whole show".to_owned(),
        (false, 0) => "On demand".to_owned(),
        (false, n) => format!("Next {n}"),
    }
}

/// Aggregated results for one strategy.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StrategySummary {
    /// Strategy label.
    pub strategy: String,
    /// Number of playbacks.
    pub plays: usize,
    /// Median time to first frame, over playbacks that started.
    pub median_startup_ms: Option<u64>,
    /// 90th percentile time to first frame.
    pub p90_startup_ms: Option<u64>,
    /// Share of playbacks (0–1) that started within [`INSTANT_MS`].
    pub instant_share: f32,
    /// Average share of the file already on disk at Play.
    pub mean_ready_fraction: f32,
    /// Stalls per hour of video watched.
    pub stalls_per_hour: f64,
}

/// Groups records by strategy, ordered: on demand, then by lookahead, then whole show.
#[must_use]
pub fn summarize(records: &[PlayRecord]) -> Vec<StrategySummary> {
    let mut names: Vec<&str> = records.iter().map(|r| r.strategy.as_str()).collect();
    names.sort_by_key(|n| strategy_order(n));
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            let group: Vec<&PlayRecord> = records.iter().filter(|r| r.strategy == name).collect();
            let mut startups: Vec<u64> = group.iter().filter_map(|r| r.startup_ms).collect();
            startups.sort_unstable();
            let watched_hours: f64 = group.iter().map(|r| r.watched_secs).sum::<f64>() / 3600.0;
            let stalls: u32 = group.iter().map(|r| r.stalls).sum();
            StrategySummary {
                strategy: name.to_owned(),
                plays: group.len(),
                median_startup_ms: percentile(&startups, 50),
                p90_startup_ms: percentile(&startups, 90),
                instant_share: share(
                    group
                        .iter()
                        .filter(|r| r.startup_ms.is_some_and(|ms| ms <= INSTANT_MS))
                        .count(),
                    group.len(),
                ),
                mean_ready_fraction: mean_f32(group.iter().map(|r| r.ready_fraction)),
                stalls_per_hour: if watched_hours > 0.0 {
                    f64::from(stalls) / watched_hours
                } else {
                    0.0
                },
            }
        })
        .collect()
}

fn strategy_order(name: &str) -> (u8, usize) {
    match name {
        "On demand" => (0, 0),
        "Whole show" => (2, 0),
        other => (
            1,
            other
                .trim_start_matches("Next ")
                .parse()
                .unwrap_or(usize::MAX),
        ),
    }
}

/// Nearest-rank percentile of sorted values.
fn percentile(sorted: &[u64], pct: usize) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (pct * sorted.len()).div_ceil(100).max(1);
    sorted.get(rank - 1).copied()
}

#[expect(clippy::cast_precision_loss, reason = "counts of playbacks are small")]
fn share(part: usize, whole: usize) -> f32 {
    if whole == 0 {
        0.0
    } else {
        part as f32 / whole as f32
    }
}

#[expect(clippy::cast_precision_loss, reason = "counts of playbacks are small")]
fn mean_f32(values: impl Iterator<Item = f32>) -> f32 {
    let (sum, count) = values.fold((0.0, 0usize), |(s, c), v| (s + v, c + 1));
    if count == 0 { 0.0 } else { sum / count as f32 }
}

/// Reads all records from a JSON Lines file, skipping lines that do not parse.
///
/// # Errors
/// Fails when the file exists but cannot be read.
pub fn load(path: &Path) -> anyhow::Result<Vec<PlayRecord>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Appends one record as a line.
///
/// # Errors
/// Fails when the file cannot be opened or written.
pub fn append(path: &Path, record: &PlayRecord) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    let mut line = serde_json::to_vec(record)?;
    line.push(b'\n');
    file.write_all(&line)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        strategy: &str,
        startup_ms: Option<u64>,
        stalls: u32,
        watched_secs: f64,
    ) -> PlayRecord {
        PlayRecord {
            strategy: strategy.into(),
            startup_ms,
            stalls,
            watched_secs,
            ready_fraction: 0.5,
            ..Default::default()
        }
    }

    #[test]
    fn labels_strategies() {
        assert_eq!(strategy_label(0, false), "On demand");
        assert_eq!(strategy_label(3, false), "Next 3");
        assert_eq!(strategy_label(3, true), "Whole show");
    }

    #[test]
    fn percentiles_use_nearest_rank() {
        let v = [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000];
        assert_eq!(percentile(&v, 50), Some(500));
        assert_eq!(percentile(&v, 90), Some(900));
        assert_eq!(percentile(&[42], 90), Some(42));
        assert_eq!(percentile(&[], 50), None);
    }

    #[test]
    fn summarizes_per_strategy_in_order() {
        let records = vec![
            record("Next 2", Some(400), 0, 1800.0),
            record("On demand", Some(6000), 2, 1800.0),
            record("Next 2", Some(900), 1, 1800.0),
            record("Whole show", None, 0, 0.0),
            record("Next 10", Some(300), 0, 600.0),
        ];
        let summary = summarize(&records);
        let names: Vec<&str> = summary.iter().map(|s| s.strategy.as_str()).collect();
        assert_eq!(names, vec!["On demand", "Next 2", "Next 10", "Whole show"]);

        let next2 = &summary[1];
        assert_eq!(next2.plays, 2);
        assert_eq!(next2.median_startup_ms, Some(400));
        assert!((next2.instant_share - 1.0).abs() < f32::EPSILON);
        assert!((next2.stalls_per_hour - 1.0).abs() < 1e-9);

        let on_demand = &summary[0];
        assert!(on_demand.instant_share.abs() < f32::EPSILON);
        assert!((on_demand.stalls_per_hour - 4.0).abs() < 1e-9);

        assert_eq!(summary[3].median_startup_ms, None);
    }

    #[test]
    fn appends_and_loads_lines() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("lab/plays.jsonl");
        append(&path, &record("Next 1", Some(10), 0, 1.0))?;
        append(&path, &record("Next 2", None, 1, 2.0))?;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"not json\n")?;
        let loaded = load(&path)?;
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[1].strategy, "Next 2");
        Ok(())
    }
}

/// Tracks one playback from the Play press until it ends, producing a [`PlayRecord`].
#[derive(Debug, Clone)]
pub struct Measurement {
    record: PlayRecord,
    pressed: std::time::Instant,
    start_pos: f64,
    last_pos: f64,
    started: bool,
    stall_since: Option<std::time::Instant>,
}

impl Measurement {
    /// Starts measuring. `record` carries the context known at Play time;
    /// `start_pos` is where playback resumes from, in seconds.
    #[must_use]
    pub const fn new(record: PlayRecord, pressed: std::time::Instant, start_pos: f64) -> Self {
        Self {
            record,
            pressed,
            start_pos,
            last_pos: start_pos,
            started: false,
            stall_since: None,
        }
    }

    /// The player showed a frame. Only the first one sets the startup time.
    pub fn on_started(&mut self, now: std::time::Instant) {
        if !self.started {
            self.started = true;
            let ms = now.saturating_duration_since(self.pressed).as_millis();
            self.record.startup_ms = Some(u64::try_from(ms).unwrap_or(u64::MAX));
        }
    }

    /// The playback position moved. Ignored before the first frame: until then
    /// the player may still report the previous file's position.
    pub const fn on_position(&mut self, secs: f64) {
        if self.started {
            self.last_pos = secs;
        }
    }

    /// The player started or stopped waiting for data. Waiting before the first
    /// frame is part of startup, not a stall.
    pub fn on_buffering(&mut self, stalled: bool, now: std::time::Instant) {
        if !self.started {
            return;
        }
        match (stalled, self.stall_since) {
            (true, None) => {
                self.record.stalls += 1;
                self.stall_since = Some(now);
            }
            (false, Some(since)) => {
                self.record.stall_secs += now.saturating_duration_since(since).as_secs_f64();
                self.stall_since = None;
            }
            _ => {}
        }
    }

    /// Notes the torrent engine's stream peaks over this playback.
    pub fn on_stream_peaks(&mut self, open: usize, wait_ms: u64) {
        let open = u32::try_from(open).unwrap_or(u32::MAX);
        self.record.open_streams_peak = self.record.open_streams_peak.max(open);
        self.record.stream_wait_ms = self.record.stream_wait_ms.max(wait_ms);
    }

    /// Ends the measurement.
    #[must_use]
    pub fn finish(mut self, now: std::time::Instant) -> PlayRecord {
        self.on_buffering(false, now);
        self.record.watched_secs = (self.last_pos - self.start_pos).max(0.0);
        self.record
    }

    /// Which show and episode this measures, for matching player events.
    #[must_use]
    pub const fn record(&self) -> &PlayRecord {
        &self.record
    }
}

#[cfg(test)]
mod measurement_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn measures_startup_stalls_and_watch_time() {
        let t0 = Instant::now();
        let mut m = Measurement::new(PlayRecord::default(), t0, 60.0);
        m.on_buffering(true, t0 + Duration::from_millis(100)); // before first frame: ignored
        m.on_started(t0 + Duration::from_millis(800));
        m.on_started(t0 + Duration::from_secs(30)); // seeks don't change startup
        m.on_buffering(true, t0 + Duration::from_secs(10));
        m.on_buffering(true, t0 + Duration::from_secs(11)); // still the same stall
        m.on_buffering(false, t0 + Duration::from_secs(13));
        m.on_buffering(true, t0 + Duration::from_secs(20));
        m.on_position(180.0);
        let r = m.finish(t0 + Duration::from_secs(21));
        assert_eq!(r.startup_ms, Some(800));
        assert_eq!(r.stalls, 2);
        assert!((r.stall_secs - 4.0).abs() < 1e-6);
        assert!((r.watched_secs - 120.0).abs() < 1e-9);
    }

    #[test]
    fn positions_before_the_first_frame_are_not_watch_time() {
        let t0 = Instant::now();
        let mut m = Measurement::new(PlayRecord::default(), t0, 0.0);
        m.on_position(580.0); // the previous file, still reported while loading
        let r = m.finish(t0 + Duration::from_secs(5));
        assert_eq!(r.startup_ms, None);
        assert!(r.watched_secs.abs() < 1e-9);
    }

    #[test]
    fn keeps_the_largest_stream_peaks() {
        let t0 = Instant::now();
        let mut m = Measurement::new(PlayRecord::default(), t0, 0.0);
        m.on_stream_peaks(9, 40_000);
        m.on_stream_peaks(3, 10);
        let r = m.finish(t0);
        assert_eq!(r.open_streams_peak, 9);
        assert_eq!(r.stream_wait_ms, 40_000);
    }

    #[test]
    fn never_started_has_no_startup_time() {
        let t0 = Instant::now();
        let r =
            Measurement::new(PlayRecord::default(), t0, 0.0).finish(t0 + Duration::from_secs(5));
        assert_eq!(r.startup_ms, None);
        assert_eq!(r.stalls, 0);
    }
}
