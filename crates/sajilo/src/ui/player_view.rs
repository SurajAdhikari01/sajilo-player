//! The in-window video player: the video itself plus transport controls.
//!
//! Controls talk to mpv directly (pause, seek, volume, tracks); everything that
//! affects downloading goes through the controller.

use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use libmpv2::Mpv;
use std::fmt::Write as _;

use super::icons::{self, Icon};
use super::theme::{self, ACCENT};

/// What the viewer asked the player to do that the app must handle.
pub enum PlayerAction {
    Close,
    ToggleFullscreen,
    /// Open the title page of what is playing (from the mini player).
    Expand,
    /// Open the online subtitle search.
    SearchSubtitles,
    /// Play the next episode of the series.
    NextEpisode,
}

/// The video texture for this frame and the pixel size it should be rendered at next.
pub struct VideoFrame<'a> {
    pub mpv: &'static Mpv,
    pub texture: Option<egui::TextureId>,
    pub render_px: &'a mut [i32; 2],
    /// Seek-bar preview frames.
    pub thumbnails: &'a crate::thumbnails::Thumbnailer,
    /// Piece map of the playing file (0–255 per cell), to know what is downloaded.
    pub pieces: &'a [u8],
    /// A next episode exists, so show the skip button.
    pub has_next: bool,
}

/// Playback state read from mpv each frame.
struct Status {
    paused: bool,
    position: f64,
    duration: f64,
    cached_until: f64,
    volume: f64,
    muted: bool,
    waiting: bool,
}

impl Status {
    fn read(mpv: &Mpv) -> Self {
        let position = mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
        Self {
            paused: mpv.get_property("pause").unwrap_or(false),
            position,
            duration: mpv.get_property("duration").unwrap_or(0.0),
            cached_until: position
                + mpv
                    .get_property::<f64>("demuxer-cache-duration")
                    .unwrap_or(0.0),
            volume: mpv.get_property("volume").unwrap_or(100.0),
            muted: mpv.get_property("mute").unwrap_or(false),
            waiting: mpv.get_property("paused-for-cache").unwrap_or(false)
                || mpv.get_property::<f64>("time-pos").is_err(),
        }
    }
}

/// Draws the video in `size` and its controls. `compact` is the corner mini player.
pub fn show(
    ui: &mut Ui,
    video: &mut VideoFrame<'_>,
    size: Vec2,
    compact: bool,
    fullscreen: bool,
) -> Vec<PlayerAction> {
    let mut actions = Vec::new();
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let ppp = ui.ctx().pixels_per_point();
    *video.render_px = [px(rect.width() * ppp), px(rect.height() * ppp)];

    let radius = if fullscreen {
        0
    } else if compact {
        12
    } else {
        18
    };
    ui.painter().rect_filled(rect, radius, Color32::BLACK);
    if let Some(texture) = video.texture {
        egui::Image::new((texture, rect.size()))
            .corner_radius(radius)
            .paint_at(ui, rect);
    }

    let mpv = video.mpv;
    let status = Status::read(mpv);
    if status.waiting {
        let spinner = Rect::from_center_size(rect.center(), vec2(44.0, 44.0));
        ui.place(
            spinner,
            egui::Spinner::new().size(44.0).color(Color32::WHITE),
        );
    }

    if response.double_clicked() {
        actions.push(if compact {
            PlayerAction::Expand
        } else {
            PlayerAction::ToggleFullscreen
        });
    } else if response.clicked() && !compact {
        toggle_pause(mpv, status.paused);
    }

    // Keep the controls (and so any open menu) up while a menu is open, even when the
    // pointer moves onto the part of the menu that sticks out above the video.
    // Otherwise they hide after a short rest of the mouse, unless it is on the bar itself.
    let show_controls = status.paused
        || egui::Popup::is_any_open(ui.ctx())
        || (ui.rect_contains_pointer(rect) && !pointer_resting(ui, rect));
    if !show_controls {
        if fullscreen {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }
        return actions;
    }

    if compact {
        compact_controls(ui, rect, mpv, &status, &mut actions);
    } else {
        full_controls(ui, rect, video, &status, fullscreen, &mut actions);
    }
    actions
}

/// Seconds without mouse movement before the controls hide.
const HIDE_AFTER_SECS: f64 = 2.5;

/// Whether the mouse has been still over the video (but not on its control bar) for
/// `HIDE_AFTER_SECS`.
fn pointer_resting(ui: &Ui, rect: Rect) -> bool {
    let id = ui.scope_id().with("pointer-last-moved");
    let (now, moved) = ui.input(|i| {
        (
            i.time,
            i.pointer.delta() != Vec2::ZERO || i.pointer.any_down(),
        )
    });
    let last = if moved {
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
        now
    } else {
        ui.ctx().data_mut(|d| *d.get_temp_mut_or(id, now))
    };
    let on_bar = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|p| p.y >= rect.bottom() - 96.0);
    let idle = now - last;
    if idle < HIDE_AFTER_SECS {
        #[expect(clippy::cast_possible_truncation, reason = "a few seconds")]
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f32(
                (HIDE_AFTER_SECS - idle) as f32,
            ));
    }
    !on_bar && idle >= HIDE_AFTER_SECS
}

fn full_controls(
    ui: &mut Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    status: &Status,
    fullscreen: bool,
    actions: &mut Vec<PlayerAction>,
) {
    let mpv = video.mpv;
    let bar_height = 96.0;
    let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - bar_height), rect.max);
    theme::vertical_gradient(
        ui,
        bar,
        Color32::TRANSPARENT,
        Color32::from_black_alpha(220),
    );

    // Close in the top-right corner.
    let close = Rect::from_min_size(rect.right_top() + vec2(-52.0, 14.0), vec2(38.0, 38.0));
    if round_button(ui, close, Icon::X, "Close video").clicked() {
        actions.push(PlayerAction::Close);
    }

    // Seek bar with buffered range.
    let track = Rect::from_min_max(
        pos2(rect.left() + 24.0, bar.top() + 30.0),
        pos2(rect.right() - 24.0, bar.top() + 36.0),
    );
    seek_bar(ui, track, video, status);

    // Buttons row.
    let y = rect.bottom() - 30.0;
    let mut x = rect.left() + 20.0;
    let button = |ui: &mut Ui, x: &mut f32, icon: Icon, tip: &str| {
        let r = Rect::from_center_size(pos2(*x + 18.0, y), vec2(36.0, 36.0));
        *x += 42.0;
        icon_button(ui, r, icon, tip).clicked()
    };
    let play_icon = if status.paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    if button(ui, &mut x, play_icon, "Play / pause (Space)") {
        toggle_pause(mpv, status.paused);
    }
    if button(ui, &mut x, Icon::RotateCcw, "Back 10 seconds (←)") {
        seek_relative(mpv, -10.0);
    }
    if button(ui, &mut x, Icon::RotateCw, "Forward 10 seconds (→)") {
        seek_relative(mpv, 10.0);
    }
    if video.has_next && button(ui, &mut x, Icon::SkipForward, "Next episode") {
        actions.push(PlayerAction::NextEpisode);
    }
    let volume_icon = if status.muted || status.volume <= 0.0 {
        Icon::VolumeX
    } else {
        Icon::Volume2
    };
    if button(ui, &mut x, volume_icon, "Mute (M)") {
        let _ignored = mpv.set_property("mute", !status.muted);
    }
    let slider = Rect::from_min_size(pos2(x, y - 10.0), vec2(90.0, 20.0));
    let mut volume = status.volume;
    if ui
        .place(
            slider,
            egui::Slider::new(&mut volume, 0.0..=100.0).show_value(false),
        )
        .changed()
    {
        let _ignored = mpv.set_property("volume", volume);
    }
    x += 104.0;
    let time = format!(
        "{} / {}",
        theme::format_time(status.position),
        theme::format_time(status.duration)
    );
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        time,
        FontId::proportional(14.0),
        Color32::WHITE,
    );

    let mut x = rect.right() - 20.0;
    let right_button = |ui: &mut Ui, x: &mut f32, icon: Icon, tip: &str| {
        let r = Rect::from_center_size(pos2(*x - 18.0, y), vec2(36.0, 36.0));
        *x -= 42.0;
        icon_button(ui, r, icon, tip).clicked()
    };
    let fullscreen_icon = if fullscreen {
        Icon::Minimize
    } else {
        Icon::Maximize
    };
    if right_button(ui, &mut x, fullscreen_icon, "Full screen (F)") {
        actions.push(PlayerAction::ToggleFullscreen);
    }
    let subs_rect = Rect::from_center_size(pos2(x - 18.0, y), vec2(36.0, 36.0));
    let subs = icon_button(ui, subs_rect, Icon::Captions, "Subtitles");
    // Stays open while adjusting timing or sliders; closes on a click outside or Esc.
    let keep_open = egui::PopupCloseBehavior::CloseOnClickOutside;
    let menu_height = (rect.height() - 120.0).max(160.0);
    egui::Popup::menu(&subs)
        .align(egui::RectAlign::TOP_END)
        .width(340.0)
        .close_behavior(keep_open)
        .show(|ui| {
            egui::ScrollArea::vertical()
                .max_height(menu_height)
                .show(ui, |ui| {
                    track_menu(ui, mpv, "sub", "Subtitles");
                    ui.separator();
                    subtitle_adjustments(ui, mpv);
                    ui.separator();
                    if ui
                        .button(icons::with_label(Icon::Search, "Search online…"))
                        .clicked()
                    {
                        actions.push(PlayerAction::SearchSubtitles);
                        ui.close();
                    }
                    if ui
                        .button(icons::with_label(Icon::FolderOpen, "Load from file…"))
                        .clicked()
                    {
                        ui.close();
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Subtitles", &["srt", "vtt", "ass", "ssa", "sub"])
                            .pick_file()
                        {
                            let _ignored =
                                mpv.command("sub-add", &[&path.to_string_lossy(), "select"]);
                        }
                    }
                });
        });
    let audio_rect = Rect::from_center_size(pos2(x - 60.0, y), vec2(36.0, 36.0));
    let audio = icon_button(ui, audio_rect, Icon::AudioLines, "Audio track");
    egui::Popup::menu(&audio)
        .align(egui::RectAlign::TOP_END)
        .width(300.0)
        .show(|ui| {
            egui::ScrollArea::vertical()
                .max_height(menu_height)
                .show(ui, |ui| track_menu(ui, mpv, "audio", "Audio"));
        });

    let speed = mpv.get_property::<f64>("speed").unwrap_or(1.0);
    let speed_rect = Rect::from_center_size(pos2(x - 108.0, y), vec2(48.0, 32.0));
    let speed_button = ui
        .interact(speed_rect, ui.scope_id().with("speed"), Sense::click())
        .on_hover_text("Playback speed ([ and ])");
    if speed_button.hovered() {
        ui.painter()
            .rect_filled(speed_rect, 8.0, Color32::from_white_alpha(30));
    }
    ui.painter().text(
        speed_rect.center(),
        Align2::CENTER_CENTER,
        format_speed(speed),
        FontId::proportional(14.0),
        Color32::WHITE,
    );
    egui::Popup::menu(&speed_button)
        .align(egui::RectAlign::TOP)
        .width(110.0)
        .show(|ui| {
            ui.label(egui::RichText::new("Speed").strong());
            for option in [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0] {
                if ui
                    .selectable_label((speed - option).abs() < 0.01, format_speed(option))
                    .clicked()
                {
                    let _ignored = mpv.set_property("speed", option);
                }
            }
        });

    let shot_rect = Rect::from_center_size(pos2(x - 156.0, y), vec2(36.0, 36.0));
    if icon_button(ui, shot_rect, Icon::Camera, "Screenshot to Pictures/Sajilo").clicked() {
        screenshot(mpv);
    }
}

/// Timing offset, vertical position and size of the subtitles.
fn subtitle_adjustments(ui: &mut Ui, mpv: &Mpv) {
    let delay = mpv.get_property::<f64>("sub-delay").unwrap_or(0.0);
    ui.label(egui::RichText::new("Timing").strong());
    ui.horizontal(|ui| {
        for (label, step) in [("−1s", -1.0), ("−0.1s", -0.1)] {
            if ui.small_button(label).clicked() {
                let _ignored = mpv.set_property("sub-delay", delay + step);
            }
        }
        let mut ms = (delay * 1000.0).round();
        let field = egui::DragValue::new(&mut ms)
            .speed(10.0)
            .suffix(" ms")
            .custom_formatter(|v, _| format!("{v:+.0}"));
        if ui.add(field).changed() {
            let _ignored = mpv.set_property("sub-delay", ms / 1000.0);
        }
        for (label, step) in [("+0.1s", 0.1), ("+1s", 1.0)] {
            if ui.small_button(label).clicked() {
                let _ignored = mpv.set_property("sub-delay", delay + step);
            }
        }
        if ui.small_button("Reset").clicked() {
            let _ignored = mpv.set_property("sub-delay", 0.0);
        }
    });
    ui.label(
        egui::RichText::new("Positive shows subtitles later, negative earlier. Shortcut: Z / X.")
            .size(11.0)
            .color(theme::MUTED),
    );

    let mut position = mpv.get_property::<f64>("sub-pos").unwrap_or(100.0);
    ui.horizontal(|ui| {
        ui.label("Position");
        if ui
            .add(egui::Slider::new(&mut position, 50.0..=100.0).show_value(false))
            .changed()
        {
            let _ignored = mpv.set_property("sub-pos", position.round());
        }
    });
    let mut scale = mpv.get_property::<f64>("sub-scale").unwrap_or(1.0);
    ui.horizontal(|ui| {
        ui.label("Size");
        if ui
            .add(
                egui::Slider::new(&mut scale, 0.5..=2.0)
                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
            )
            .changed()
        {
            let _ignored = mpv.set_property("sub-scale", scale);
        }
    });
}

/// One audio or subtitle track as mpv lists it.
struct Track {
    id: i64,
    title: String,
    lang: String,
    codec: String,
    external: bool,
    selected: bool,
}

fn tracks(mpv: &Mpv, kind: &str) -> Vec<Track> {
    let count = mpv.get_property::<i64>("track-list/count").unwrap_or(0);
    (0..count)
        .filter_map(|i| {
            let prop = |name: &str| {
                mpv.get_property::<String>(&format!("track-list/{i}/{name}"))
                    .unwrap_or_default()
            };
            (prop("type") == kind).then(|| Track {
                id: mpv.get_property(&format!("track-list/{i}/id")).unwrap_or(0),
                title: prop("title"),
                lang: prop("lang"),
                codec: prop("codec"),
                external: mpv
                    .get_property(&format!("track-list/{i}/external"))
                    .unwrap_or(false),
                selected: mpv
                    .get_property(&format!("track-list/{i}/selected"))
                    .unwrap_or(false),
            })
        })
        .collect()
}

/// A radio list of tracks of one kind (`sub` or `audio`), with Off for subtitles.
fn track_menu(ui: &mut Ui, mpv: &Mpv, kind: &str, heading: &str) {
    ui.label(egui::RichText::new(heading).strong());
    let list = tracks(mpv, kind);
    let property = if kind == "sub" { "sid" } else { "aid" };
    if kind == "sub"
        && ui
            .selectable_label(!list.iter().any(|t| t.selected), "Off")
            .clicked()
    {
        let _ignored = mpv.set_property(property, "no");
    }
    if list.is_empty() {
        ui.label(
            egui::RichText::new(if kind == "sub" {
                "No subtitles in this video yet."
            } else {
                "No audio tracks."
            })
            .color(theme::MUTED),
        );
    }
    for track in &list {
        if ui
            .selectable_label(track.selected, track_label(track))
            .clicked()
        {
            let _ignored = mpv.set_property(property, track.id);
        }
    }
}

fn track_label(track: &Track) -> String {
    let language = language_name(&track.lang);
    let mut label = match (language, track.title.is_empty()) {
        (Some(language), false) if !track.title.eq_ignore_ascii_case(language) => {
            format!("{language} · {}", track.title)
        }
        (Some(language), _) => language.to_owned(),
        (None, false) => track.title.clone(),
        (None, true) if !track.lang.is_empty() => track.lang.clone(),
        (None, true) => format!("Track {}", track.id),
    };
    if !track.codec.is_empty() {
        let _infallible = write!(label, "  ({})", track.codec.to_uppercase());
    }
    if track.external {
        label.push_str("  · file");
    }
    label
}

/// English names for common ISO 639 codes (two- or three-letter).
fn language_name(code: &str) -> Option<&'static str> {
    let name = match code.to_ascii_lowercase().as_str() {
        "en" | "eng" => "English",
        "es" | "spa" => "Spanish",
        "fr" | "fre" | "fra" => "French",
        "de" | "ger" | "deu" => "German",
        "it" | "ita" => "Italian",
        "pt" | "por" => "Portuguese",
        "pb" => "Portuguese (Brazil)",
        "ru" | "rus" => "Russian",
        "ja" | "jpn" => "Japanese",
        "ko" | "kor" => "Korean",
        "zh" | "chi" | "zho" => "Chinese",
        "ar" | "ara" => "Arabic",
        "hi" | "hin" => "Hindi",
        "ne" | "nep" => "Nepali",
        "nl" | "dut" | "nld" => "Dutch",
        "sv" | "swe" => "Swedish",
        "no" | "nor" => "Norwegian",
        "da" | "dan" => "Danish",
        "fi" | "fin" => "Finnish",
        "pl" | "pol" => "Polish",
        "tr" | "tur" => "Turkish",
        "el" | "gre" | "ell" => "Greek",
        "he" | "heb" => "Hebrew",
        "cs" | "cze" | "ces" => "Czech",
        "hu" | "hun" => "Hungarian",
        "ro" | "rum" | "ron" => "Romanian",
        "uk" | "ukr" => "Ukrainian",
        "id" | "ind" => "Indonesian",
        "th" | "tha" => "Thai",
        "vi" | "vie" => "Vietnamese",
        "bn" | "ben" => "Bengali",
        "ta" | "tam" => "Tamil",
        _ => return None,
    };
    Some(name)
}

fn compact_controls(
    ui: &Ui,
    rect: Rect,
    mpv: &Mpv,
    status: &Status,
    actions: &mut Vec<PlayerAction>,
) {
    ui.painter()
        .rect_filled(rect, 12, Color32::from_black_alpha(90));
    let center = Rect::from_center_size(rect.center(), vec2(52.0, 52.0));
    let play_icon = if status.paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    if round_button(ui, center, play_icon, "Play / pause").clicked() {
        toggle_pause(mpv, status.paused);
    }
    let close = Rect::from_min_size(rect.right_top() + vec2(-40.0, 8.0), vec2(32.0, 32.0));
    if round_button(ui, close, Icon::X, "Close video").clicked() {
        actions.push(PlayerAction::Close);
    }
    let expand = Rect::from_min_size(rect.left_top() + vec2(8.0, 8.0), vec2(32.0, 32.0));
    if round_button(ui, expand, Icon::Maximize2, "Back to the title page").clicked() {
        actions.push(PlayerAction::Expand);
    }
    let line = Rect::from_min_max(
        pos2(rect.left() + 12.0, rect.bottom() - 10.0),
        pos2(rect.right() - 12.0, rect.bottom() - 7.0),
    );
    theme::progress_line(ui, line, fraction(status.position, status.duration), ACCENT);
}

/// Saves the current frame (without subtitles) to `~/Pictures/Sajilo`.
fn screenshot(mpv: &Mpv) {
    let home = std::env::var_os("HOME")
        .map_or_else(|| std::path::PathBuf::from("."), std::path::PathBuf::from);
    let dir = home.join("Pictures").join("Sajilo");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = dir.join(format!("Sajilo-{stamp}.png"));
    let _ignored = mpv.command("screenshot-to-file", &[&path.to_string_lossy(), "video"]);
}

fn format_speed(speed: f64) -> String {
    let text = format!("{speed:.2}");
    format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
}

/// Chapter start times and titles, if the file has chapters.
fn chapters(mpv: &Mpv) -> Vec<(f64, String)> {
    let count = mpv.get_property::<i64>("chapter-list/count").unwrap_or(0);
    (0..count)
        .filter_map(|i| {
            let time = mpv
                .get_property::<f64>(&format!("chapter-list/{i}/time"))
                .ok()?;
            let title = mpv
                .get_property::<String>(&format!("chapter-list/{i}/title"))
                .unwrap_or_default();
            Some((time, title))
        })
        .collect()
}

/// Whether the moment at `fraction` of the file is already on disk or in mpv's cache,
/// so a preview can be grabbed without new downloading.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "cell index of a fraction in 0..=1, checked non-negative"
)]
fn is_loaded(fraction: f32, at: f64, status: &Status, pieces: &[u8]) -> bool {
    let cached = at >= status.position - 2.0 && at <= status.cached_until;
    let cell = (fraction * pieces.len() as f32).floor();
    let on_disk = !pieces.is_empty()
        && cell >= 0.0
        && pieces
            .get(cell as usize)
            .is_some_and(|&fill| fill == u8::MAX);
    cached || on_disk
}

fn seek_bar(ui: &Ui, track: Rect, video: &VideoFrame<'_>, status: &Status) {
    let mpv = video.mpv;
    let hit = track.expand2(vec2(0.0, 8.0));
    let response = ui.interact(hit, ui.scope_id().with("seek"), Sense::click_and_drag());
    let hovered = response.hovered() || response.dragged();
    let track = if hovered {
        track.expand2(vec2(0.0, 1.5))
    } else {
        track
    };
    ui.painter()
        .rect_filled(track, 3.0, Color32::from_white_alpha(50));
    let cached = Rect::from_min_size(
        track.min,
        vec2(
            track.width() * fraction(status.cached_until, status.duration),
            track.height(),
        ),
    );
    ui.painter()
        .rect_filled(cached, 3.0, Color32::from_white_alpha(90));
    let played = Rect::from_min_size(
        track.min,
        vec2(
            track.width() * fraction(status.position, status.duration),
            track.height(),
        ),
    );
    ui.painter().rect_filled(played, 3.0, ACCENT);
    if hovered {
        ui.painter()
            .circle_filled(pos2(played.right(), track.center().y), 8.0, Color32::WHITE);
    }
    if let Some(pointer) = response
        .interact_pointer_pos()
        .filter(|_| response.clicked() || response.dragged())
        && status.duration > 0.0
    {
        let target = f64::from(((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0))
            * status.duration;
        let _ignored = mpv.command("seek", &[&format!("{target:.1}"), "absolute"]);
    }
    // Downloaded parts of the file, from the piece map, as a faint layer under the cache.
    if !video.pieces.is_empty() {
        let cell_width = track.width() / video.pieces.len() as f32;
        for (i, _) in video
            .pieces
            .iter()
            .enumerate()
            .filter(|(_, fill)| **fill == u8::MAX)
        {
            let x = cell_width.mul_add(i as f32, track.left());
            let cell = Rect::from_min_max(
                pos2(x, track.top()),
                pos2((x + cell_width).min(track.right()), track.bottom()),
            );
            ui.painter()
                .rect_filled(cell, 0.0, Color32::from_white_alpha(35));
        }
    }

    let chapters = if status.duration > 0.0 {
        chapters(mpv)
    } else {
        Vec::new()
    };
    for (time, _) in chapters.iter().filter(|(t, _)| *t > 0.0) {
        let x = f32::mul_add(
            track.width(),
            fraction(*time, status.duration),
            track.left(),
        );
        ui.painter().line_segment(
            [pos2(x, track.top()), pos2(x, track.bottom())],
            Stroke::new(2.0, Color32::BLACK),
        );
    }

    if let Some(pointer) = response.hover_pos()
        && status.duration > 0.0
    {
        let along = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let at = f64::from(along) * status.duration;
        let chapter = chapters
            .iter()
            .rev()
            .find(|(t, _)| *t <= at)
            .map(|(_, title)| title.as_str())
            .filter(|t| !t.is_empty());
        let loaded = is_loaded(along, at, status, video.pieces);
        let thumbnail = if loaded {
            mpv.get_property::<String>("path")
                .ok()
                .and_then(|url| video.thumbnails.request(&url, at, ui.ctx()))
        } else {
            None
        };
        preview(
            ui,
            pointer.x,
            track,
            at,
            loaded,
            thumbnail.as_deref(),
            chapter,
        );
    }
}

/// The floating preview above the seek bar: a frame from that moment when it is
/// loaded, its time, and the chapter name.
fn preview(
    ui: &Ui,
    x: f32,
    track: Rect,
    at: f64,
    loaded: bool,
    thumbnail: Option<&std::path::Path>,
    chapter: Option<&str>,
) {
    const SIZE: Vec2 = Vec2::new(208.0, 117.0);
    let left = (x - SIZE.x / 2.0).clamp(track.left(), track.right() - SIZE.x);
    let height = if loaded { SIZE.y + 30.0 } else { 34.0 };
    let pos = pos2(left, track.top() - height - 14.0);
    egui::Area::new(ui.scope_id().with("seek-preview"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos)
        .interactable(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(Color32::from_black_alpha(230))
                .corner_radius(10)
                .inner_margin(5)
                .stroke((1.0, Color32::from_white_alpha(40)))
                .show(ui, |ui| {
                    ui.set_width(SIZE.x);
                    if loaded {
                        let (rect, _) = ui.allocate_exact_size(SIZE, Sense::hover());
                        ui.painter().rect_filled(rect, 6, Color32::from_gray(20));
                        match thumbnail {
                            Some(path) => egui::Image::new(format!("file://{}", path.display()))
                                .corner_radius(6)
                                .paint_at(ui, rect),
                            None => {
                                ui.put(
                                    Rect::from_center_size(rect.center(), vec2(22.0, 22.0)),
                                    egui::Spinner::new().size(22.0),
                                );
                            }
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(theme::format_time(at))
                                .strong()
                                .color(Color32::WHITE),
                        );
                        if let Some(chapter) = chapter {
                            ui.add(
                                egui::Label::new(egui::RichText::new(chapter).color(theme::MUTED))
                                    .truncate(),
                            );
                        } else if !loaded {
                            ui.label(
                                egui::RichText::new("not loaded yet")
                                    .size(12.0)
                                    .color(theme::MUTED),
                            );
                        }
                    });
                });
        });
}

fn icon_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(tip), Sense::click())
        .on_hover_text(tip);
    if response.hovered() {
        ui.painter().circle_filled(
            rect.center(),
            rect.width() / 2.0,
            Color32::from_white_alpha(30),
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(20.0),
        Color32::WHITE,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn round_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(("round", tip)), Sense::click())
        .on_hover_text(tip);
    let fill = if response.hovered() {
        ACCENT
    } else {
        Color32::from_black_alpha(160)
    };
    ui.painter()
        .circle(rect.center(), rect.width() / 2.0, fill, Stroke::NONE);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(rect.width() * 0.45),
        Color32::WHITE,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn toggle_pause(mpv: &Mpv, paused: bool) {
    let _ignored = mpv.set_property("pause", !paused);
}

pub fn seek_relative(mpv: &Mpv, secs: f64) {
    let _ignored = mpv.command("seek", &[&format!("{secs}"), "relative"]);
}

/// Keyboard shortcuts while a video is playing. Returns true when F was pressed.
pub fn handle_keys(ctx: &egui::Context, mpv: &Mpv) -> bool {
    if ctx.egui_wants_keyboard_input() {
        return false;
    }
    ctx.input(|i| {
        if i.key_pressed(egui::Key::Space) {
            toggle_pause(mpv, mpv.get_property("pause").unwrap_or(false));
        }
        if i.key_pressed(egui::Key::ArrowLeft) {
            seek_relative(mpv, -10.0);
        }
        if i.key_pressed(egui::Key::ArrowRight) {
            seek_relative(mpv, 10.0);
        }
        if i.key_pressed(egui::Key::ArrowUp) {
            let _ignored = mpv.command("add", &["volume", "5"]);
        }
        if i.key_pressed(egui::Key::ArrowDown) {
            let _ignored = mpv.command("add", &["volume", "-5"]);
        }
        if i.key_pressed(egui::Key::Comma) {
            let _ignored = mpv.command("frame-back-step", &[]);
        }
        if i.key_pressed(egui::Key::Period) {
            let _ignored = mpv.command("frame-step", &[]);
        }
        if i.key_pressed(egui::Key::OpenBracket) {
            let _ignored = mpv.command("multiply", &["speed", "0.9"]);
        }
        if i.key_pressed(egui::Key::CloseBracket) {
            let _ignored = mpv.command("multiply", &["speed", "1.1111"]);
        }
        if i.key_pressed(egui::Key::Z) {
            let _ignored = mpv.command("add", &["sub-delay", "-0.1"]);
        }
        if i.key_pressed(egui::Key::X) {
            let _ignored = mpv.command("add", &["sub-delay", "0.1"]);
        }
        if i.key_pressed(egui::Key::M) {
            let _ignored = mpv.command("cycle", &["mute"]);
        }
        i.key_pressed(egui::Key::F)
    })
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a 0–1 fraction for drawing"
)]
fn fraction(part: f64, whole: f64) -> f32 {
    if whole > 0.0 {
        (part / whole).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "window sizes in pixels fit in i32"
)]
fn px(value: f32) -> i32 {
    value.round().clamp(1.0, 8192.0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(lang: &str, title: &str, external: bool) -> Track {
        Track {
            id: 3,
            title: title.into(),
            lang: lang.into(),
            codec: "subrip".into(),
            external,
            selected: false,
        }
    }

    #[test]
    fn labels_tracks_readably() {
        assert_eq!(track_label(&track("eng", "", false)), "English  (SUBRIP)");
        assert_eq!(
            track_label(&track("fr", "Forced", true)),
            "French · Forced  (SUBRIP)  · file"
        );
        assert_eq!(track_label(&track("", "", false)), "Track 3  (SUBRIP)");
        assert_eq!(track_label(&track("xx", "", false)), "xx  (SUBRIP)");
    }
}
