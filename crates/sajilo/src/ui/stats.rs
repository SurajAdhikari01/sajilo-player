//! The "Stats for nerds" overlay (I): what mpv decodes and how, how full its
//! cache is, and how the torrent behind it is doing. Also how long the app
//! itself takes to draw a frame (plan target: under 8 ms).

use super::theme;
use eframe::egui::{self, Color32, FontId, Rect, Ui, vec2};
use libmpv2::Mpv;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The frame budget: 120 frames a second.
pub const FRAME_BUDGET_MS: f32 = 8.0;
/// Frames kept for the readout, about two seconds at 120 fps.
const FRAMES_KEPT: usize = 240;

/// CPU time this thread has used so far. `None` where it can't be read.
#[cfg(unix)]
pub fn thread_cpu() -> Option<Duration> {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::try_from(now).ok()
}

/// CPU time this thread has used so far. `None` where it can't be read.
#[cfg(not(unix))]
pub const fn thread_cpu() -> Option<Duration> {
    None
}

/// How long the last frames took to lay out and paint, newest last.
#[derive(Debug, Clone, Default)]
pub struct FrameTimes {
    ms: Vec<f32>,
    next: usize,
}

/// The readout: average, the 95th percentile and the worst frame, in ms.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameSummary {
    pub average: f32,
    pub p95: f32,
    pub worst: f32,
}

impl FrameTimes {
    pub fn push(&mut self, took: Duration) {
        let ms = took.as_secs_f32() * 1000.0;
        if self.ms.len() < FRAMES_KEPT {
            self.ms.push(ms);
        } else {
            self.ms[self.next] = ms;
        }
        self.next = (self.next + 1) % FRAMES_KEPT;
    }

    #[must_use]
    pub fn summary(&self) -> Option<FrameSummary> {
        if self.ms.is_empty() {
            return None;
        }
        let mut sorted = self.ms.clone();
        sorted.sort_by(f32::total_cmp);
        #[expect(clippy::cast_precision_loss, reason = "at most FRAMES_KEPT frames")]
        let average = sorted.iter().sum::<f32>() / sorted.len() as f32;
        let at = (sorted.len() * 95).div_ceil(100).saturating_sub(1);
        Some(FrameSummary {
            average,
            p95: sorted[at.min(sorted.len() - 1)],
            worst: sorted[sorted.len() - 1],
        })
    }
}

impl FrameSummary {
    /// "3.1 ms · p95 5.8 · worst 12.0", for the overlay.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "{:.1} ms · p95 {:.1} · worst {:.1}",
            self.average, self.p95, self.worst
        )
    }
}

fn frames_id() -> egui::Id {
    egui::Id::NULL.with("stats-frame-times")
}

/// Records how long this frame took; read back with [`frame_summary`].
pub fn record_frame(ctx: &egui::Context, took: Duration) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<FrameTimes>(frames_id())
            .push(took);
    });
}

/// The recent frame times, once any were recorded.
#[must_use]
pub fn frame_summary(ctx: &egui::Context) -> Option<FrameSummary> {
    ctx.data(|d| d.get_temp::<FrameTimes>(frames_id()))
        .and_then(|f| f.summary())
}

/// A small frame-time readout in the window's bottom-right corner, for
/// debug builds (F12). Turns red when the p95 is over the budget.
pub fn paint_frame_readout(ctx: &egui::Context) {
    let Some(summary) = frame_summary(ctx) else {
        return;
    };
    let screen = ctx.content_rect();
    let size = vec2(250.0, 24.0);
    let rect = Rect::from_min_size(screen.right_bottom() - size - vec2(12.0, 40.0), size);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Debug,
        egui::Id::NULL.with("frame-readout"),
    ));
    painter.rect_filled(rect, theme::RADIUS_SM, Color32::from_black_alpha(190));
    let colour = if summary.p95 > FRAME_BUDGET_MS {
        theme::error()
    } else {
        theme::text_soft()
    };
    painter.text(
        rect.left_center() + vec2(10.0, 0.0),
        egui::Align2::LEFT_CENTER,
        format!("UI {}", summary.line()),
        FontId::monospace(11.0),
        colour,
    );
    ctx.request_repaint_after(Duration::from_millis(250));
}

/// How the torrent behind the video is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Transfer {
    pub down_mibps: f64,
    pub up_mibps: f64,
    pub peers: u32,
    pub seeders: u32,
}

/// What mpv says about the playing file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Playback {
    pub file_format: String,
    pub video_codec: String,
    pub width: i64,
    pub height: i64,
    /// The file's frame rate.
    pub fps: f64,
    pub display_fps: f64,
    pub hwdec: String,
    /// Bits per second.
    pub video_bitrate: f64,
    pub audio_codec: String,
    pub channels: i64,
    pub audio_bitrate: f64,
    pub dropped_frames: i64,
    /// Seconds of video read ahead.
    pub cache_secs: f64,
    /// Bytes per second flowing into the cache.
    pub cache_speed: f64,
    pub speed: f64,
}

impl Playback {
    pub fn read(mpv: &Mpv) -> Self {
        let text = |name: &str| mpv.get_property::<String>(name).unwrap_or_default();
        let int = |name: &str| mpv.get_property::<i64>(name).unwrap_or(0);
        let float = |name: &str| mpv.get_property::<f64>(name).unwrap_or(0.0);
        Self {
            file_format: text("file-format"),
            video_codec: text("video-format"),
            width: int("video-params/w"),
            height: int("video-params/h"),
            fps: float("container-fps"),
            display_fps: float("display-fps"),
            hwdec: text("hwdec-current"),
            video_bitrate: float("video-bitrate"),
            audio_codec: text("audio-codec-name"),
            channels: int("audio-params/channel-count"),
            audio_bitrate: float("audio-bitrate"),
            dropped_frames: int("frame-drop-count") + int("decoder-frame-drop-count"),
            cache_secs: float("demuxer-cache-duration"),
            cache_speed: float("cache-speed"),
            speed: float("speed"),
        }
    }
}

fn rate(bits_per_sec: f64) -> String {
    if bits_per_sec >= 1_000_000.0 {
        format!("{:.1} Mbps", bits_per_sec / 1_000_000.0)
    } else if bits_per_sec > 0.0 {
        format!("{:.0} kbps", bits_per_sec / 1000.0)
    } else {
        "—".to_owned()
    }
}

fn or_dash(text: &str) -> String {
    if text.is_empty() {
        "—".to_owned()
    } else {
        text.to_owned()
    }
}

/// The overlay's rows: label and value.
pub fn lines(
    p: &Playback,
    transfer: Option<Transfer>,
    frames: Option<FrameSummary>,
    first_frame: Option<Duration>,
) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        (
            "Video",
            if p.width > 0 {
                format!(
                    "{} · {}×{} · {:.3} fps",
                    or_dash(&p.video_codec),
                    p.width,
                    p.height,
                    p.fps
                )
            } else {
                or_dash(&p.video_codec)
            },
        ),
        ("Bitrate", rate(p.video_bitrate)),
        (
            "Decoder",
            if p.hwdec.is_empty() || p.hwdec == "no" {
                "Software".to_owned()
            } else {
                format!("Hardware ({})", p.hwdec)
            },
        ),
        (
            "Audio",
            format!(
                "{} · {} ch · {}",
                or_dash(&p.audio_codec),
                p.channels,
                rate(p.audio_bitrate)
            ),
        ),
        ("Container", or_dash(&p.file_format)),
        (
            "Frames",
            format!(
                "{} dropped · screen {:.0} Hz",
                p.dropped_frames, p.display_fps
            ),
        ),
        (
            "Buffer",
            format!(
                "{:.1} s ahead · {}",
                p.cache_secs,
                rate(p.cache_speed * 8.0)
            ),
        ),
    ];
    if (p.speed - 1.0).abs() > f64::EPSILON && p.speed > 0.0 {
        rows.push(("Speed", format!("{:.2}×", p.speed)));
    }
    if let Some(f) = frames {
        rows.push(("UI frame", f.line()));
    }
    if let Some(took) = first_frame {
        rows.push(("First frame", format!("{} ms after Play", took.as_millis())));
    }
    if let Some(t) = transfer {
        rows.push((
            "Torrent",
            format!(
                "↓ {} · ↑ {} · {} peers ({} seeds)",
                rate(t.down_mibps * 8.0 * 1_048_576.0),
                rate(t.up_mibps * 8.0 * 1_048_576.0),
                t.peers,
                t.seeders
            ),
        ));
    }
    rows
}

/// When the app process started, for the cold-start time.
static STARTED: OnceLock<Instant> = OnceLock::new();

/// Notes the moment the app started. Call first thing in `main`.
pub fn mark_process_start() {
    STARTED.get_or_init(Instant::now);
}

/// How long since `mark_process_start`, once.
#[must_use]
pub fn since_process_start() -> Option<Duration> {
    STARTED.get().map(Instant::elapsed)
}

/// Logs once how long the app took from launch to a usable Home (target under 1 s).
pub fn note_ready() {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Some(took) = since_process_start() {
        tracing::info!(ms = took.as_millis(), "cold start: home ready");
    }
}

fn first_frame_id() -> egui::Id {
    egui::Id::NULL.with("stats-first-frame")
}

/// Notes how long the video being played took from Play to its first frame.
pub fn record_first_frame(ctx: &egui::Context, took: Duration) {
    tracing::info!(ms = took.as_millis(), "first video frame");
    ctx.data_mut(|d| d.insert_temp(first_frame_id(), took));
}

fn first_frame(ctx: &egui::Context) -> Option<Duration> {
    ctx.data(|d| d.get_temp(first_frame_id()))
}

/// Paints the overlay in the video's top-left corner.
pub fn paint(ui: &Ui, rect: Rect, mpv: &Mpv, transfer: Option<Transfer>) {
    let rows = lines(
        &Playback::read(mpv),
        transfer,
        frame_summary(ui.ctx()),
        first_frame(ui.ctx()),
    );
    let line_height = 16.0;
    #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
    let height = (rows.len() as f32).mul_add(line_height, 20.0);
    let box_rect = Rect::from_min_size(rect.left_top() + vec2(16.0, 16.0), vec2(400.0, height));
    ui.painter()
        .rect_filled(box_rect, theme::RADIUS_SM, Color32::from_black_alpha(190));
    for (i, (label, value)) in rows.iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
        let y = (i as f32).mul_add(line_height, box_rect.top() + 10.0);
        ui.painter().text(
            egui::pos2(box_rect.left() + 10.0, y),
            egui::Align2::LEFT_TOP,
            *label,
            FontId::monospace(11.0),
            theme::muted(),
        );
        ui.painter().text(
            egui::pos2(box_rect.left() + 90.0, y),
            egui::Align2::LEFT_TOP,
            value,
            FontId::monospace(11.0),
            theme::text_soft(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_read_like_a_spec_sheet() {
        let playback = Playback {
            video_codec: "hevc".to_owned(),
            width: 1920,
            height: 1080,
            fps: 23.976,
            hwdec: "videotoolbox".to_owned(),
            video_bitrate: 4_200_000.0,
            audio_codec: "eac3".to_owned(),
            channels: 6,
            audio_bitrate: 640_000.0,
            cache_secs: 12.34,
            speed: 1.5,
            ..Playback::default()
        };
        let rows = lines(
            &playback,
            Some(Transfer {
                down_mibps: 1.0,
                peers: 12,
                seeders: 4,
                ..Transfer::default()
            }),
            Some(FrameSummary {
                average: 3.12,
                p95: 5.0,
                worst: 9.0,
            }),
            Some(Duration::from_millis(840)),
        );
        let get = |label| {
            rows.iter()
                .find(|(l, _)| *l == label)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        assert_eq!(get("Video"), "hevc · 1920×1080 · 23.976 fps");
        assert_eq!(get("Bitrate"), "4.2 Mbps");
        assert_eq!(get("Decoder"), "Hardware (videotoolbox)");
        assert_eq!(get("Audio"), "eac3 · 6 ch · 640 kbps");
        assert_eq!(get("Speed"), "1.50×");
        assert!(get("Torrent").contains("12 peers (4 seeds)"));
        assert!(get("Torrent").starts_with("↓ 8.4 Mbps"));
        assert_eq!(get("UI frame"), "3.1 ms · p95 5.0 · worst 9.0");
        assert_eq!(get("First frame"), "840 ms after Play");
        let plain = lines(&Playback::default(), None, None, None);
        assert!(plain.iter().all(|(l, _)| *l != "Torrent" && *l != "Speed"));
        assert!(
            plain
                .iter()
                .any(|(l, v)| *l == "Decoder" && v == "Software")
        );
    }

    /// The slow-frame log relies on waiting not counting as work.
    #[cfg(unix)]
    #[test]
    fn waiting_uses_no_cpu_time() {
        let before = thread_cpu();
        std::thread::sleep(Duration::from_millis(60));
        let used = before
            .zip(thread_cpu())
            .map(|(before, after)| after.saturating_sub(before));
        assert!(
            used.is_some_and(|used| used < Duration::from_millis(30)),
            "{used:?}"
        );
    }

    #[test]
    fn frame_times_keep_the_last_frames_only() {
        let mut frames = FrameTimes::default();
        assert_eq!(frames.summary(), None);
        for ms in 1..=100_u64 {
            frames.push(Duration::from_millis(ms));
        }
        let s = frames.summary().unwrap_or_default();
        assert!((s.average - 50.5).abs() < 0.01);
        assert!((s.p95 - 95.0).abs() < 0.01);
        assert!((s.worst - 100.0).abs() < 0.01);
        // Old frames roll out: after FRAMES_KEPT fast frames the slow ones are gone.
        for _ in 0..FRAMES_KEPT {
            frames.push(Duration::from_millis(2));
        }
        let s = frames.summary().unwrap_or_default();
        assert!((s.worst - 2.0).abs() < 0.01);
    }
}
