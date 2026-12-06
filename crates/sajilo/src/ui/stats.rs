//! The "Stats for nerds" overlay (I): what mpv decodes and how, how full its
//! cache is, and how the torrent behind it is doing.

use eframe::egui::{self, Color32, FontId, Rect, Ui, vec2};
use libmpv2::Mpv;

use super::theme::{MUTED, TEXT_SOFT};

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
pub fn lines(p: &Playback, transfer: Option<Transfer>) -> Vec<(&'static str, String)> {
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

/// Paints the overlay in the video's top-left corner.
pub fn paint(ui: &Ui, rect: Rect, mpv: &Mpv, transfer: Option<Transfer>) {
    let rows = lines(&Playback::read(mpv), transfer);
    let line_height = 16.0;
    #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
    let height = (rows.len() as f32).mul_add(line_height, 20.0);
    let box_rect = Rect::from_min_size(rect.left_top() + vec2(16.0, 16.0), vec2(400.0, height));
    ui.painter()
        .rect_filled(box_rect, 8, Color32::from_black_alpha(190));
    for (i, (label, value)) in rows.iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
        let y = (i as f32).mul_add(line_height, box_rect.top() + 10.0);
        ui.painter().text(
            egui::pos2(box_rect.left() + 10.0, y),
            egui::Align2::LEFT_TOP,
            *label,
            FontId::monospace(11.0),
            MUTED,
        );
        ui.painter().text(
            egui::pos2(box_rect.left() + 90.0, y),
            egui::Align2::LEFT_TOP,
            value,
            FontId::monospace(11.0),
            TEXT_SOFT,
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
        let plain = lines(&Playback::default(), None);
        assert!(plain.iter().all(|(l, _)| *l != "Torrent" && *l != "Speed"));
        assert!(
            plain
                .iter()
                .any(|(l, v)| *l == "Decoder" && v == "Software")
        );
    }
}
