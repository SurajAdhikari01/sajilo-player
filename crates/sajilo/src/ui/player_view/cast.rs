//! The cast menu: TVs on the Wi-Fi, the phone QR card, and the remote
//! while a TV plays.

use super::{
    ACCENT, Align2, Color32, FontId, Icon, Place, PlayerAction, Rect, Sense, Ui, back_button,
    capsule, egui, icon_button, icons, menu_card, menu_heading, menu_row, menu_scroll,
    menu_settled, player_menu, popup, pos2, round_button, season_button, theme, vec2,
};
use crate::ui::i18n::{t, tf};
use torrent::controller::{CastControlAction, CastSubtitles, CastView};

/// The link the phone card shows: the one it had when it came on screen, kept
/// while it stays there, so the QR code doesn't redraw as playback moves on.
/// Shown again later, it picks up the position from then.
pub(super) fn steady_url(ui: &Ui, url: &str) -> String {
    let id = egui::Id::NULL.with("phone-card-url");
    let frame = ui.ctx().cumulative_frame_nr();
    let base = url.split(['?', '&']).next().unwrap_or(url).to_owned();
    let kept = ui.data(|d| d.get_temp::<(u64, String, String)>(id));
    let shown = match kept {
        Some((last, kept_base, kept_url)) if last + 1 >= frame && kept_base == base => kept_url,
        _ => url.to_owned(),
    };
    ui.data_mut(|d| d.insert_temp(id, (frame, base, shown.clone())));
    shown
}

pub(super) fn phone_handoff_url(base: &str, position_secs: f64) -> String {
    if position_secs.is_finite() && position_secs >= 1.0 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped positive playback seconds"
        )]
        let secs = position_secs.floor() as u64;
        let sep = if base.contains('?') { '&' } else { '?' };
        format!("{base}{sep}t={secs}")
    } else {
        base.to_owned()
    }
}

pub(super) fn cast_menu(
    ui: &mut Ui,
    cast: &torrent::controller::CastView,
    phone_link: Option<&str>,
    position_secs: f64,
    with_phone: bool,
    actions: &mut Vec<PlayerAction>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    if cast_header(ui, cast.discovering) {
        actions.push(PlayerAction::DiscoverCastDevices);
    }
    menu_card(ui, |ui| {
        for dev in &cast.devices {
            let active = cast
                .active_device
                .as_ref()
                .is_some_and(|a| a.udn == dev.udn);
            let kind = if dev.chromecast {
                "Chromecast"
            } else {
                "DLNA TV"
            };
            if menu_row(ui, active, Some(Icon::Tv), &dev.friendly_name, kind).clicked() {
                actions.push(PlayerAction::CastToDevice(dev.udn.clone()));
                ui.close();
            }
        }
        if cast.devices.is_empty() {
            let (title, detail) = if cast.discovering {
                (
                    t("Looking for TVs…"),
                    t("Chromecast and DLNA TVs on this network"),
                )
            } else {
                (t("No TVs found"), NO_TVS_HINT)
            };
            cast_status_row(ui, cast.discovering, title, detail);
        }
    });
    if let Some(err) = &cast.error {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(err).size(12.0).color(theme::error()));
        });
    }
    if let Some(url) = phone_link.filter(|_| with_phone) {
        let handoff = phone_handoff_url(url, position_secs);
        ui.add_space(6.0);
        menu_heading(ui, t("Phone or tablet"));
        menu_card(ui, |ui| phone_card(ui, &handoff));
    }
}

/// What to check when no TV turns up. macOS blocks the search until the app
/// is allowed on the local network, and then it looks just like no TV.
pub(super) const NO_TVS_HINT: &str = if cfg!(target_os = "macos") {
    "Check the TV is on and on the same Wi-Fi, and that Sajilo is allowed in \
     System Settings › Privacy & Security › Local Network"
} else {
    "Check the TV is on and on the same network"
};

/// The Cast title with a search-again button on the right, which turns into a
/// spinner while it looks. Returns whether the button was clicked.
pub(super) fn cast_header(ui: &mut Ui, discovering: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        t("Cast"),
        FontId::proportional(16.0),
        Color32::WHITE,
    );
    let button =
        Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(30.0, 30.0));
    let clicked = if discovering {
        // Painted, not placed: placing it moved everything below it down.
        egui::Spinner::new().color(theme::muted()).paint_at(
            ui,
            Rect::from_center_size(button.center(), vec2(18.0, 18.0)),
        );
        false
    } else {
        season_button(ui, button, Icon::RefreshCw, t("Search for TVs again"), true).clicked()
    };
    ui.add_space(6.0);
    clicked
}

/// A row in the TV card while there is no TV to pick: a spinner while looking,
/// else a faint TV.
/// How long the phone popup waits for sharing to start before saying it
/// couldn't (seconds).
pub(super) const PHONE_START_WAIT: f64 = 12.0;

pub(super) fn cast_status_row(ui: &mut Ui, looking: bool, title: &str, detail: &str) {
    let width = ui.available_width();
    let text_left = 26.0 + 16.0 + 12.0;
    // The detail wraps, and the row grows to fit it.
    let detail = ui.painter().layout(
        detail.to_owned(),
        FontId::proportional(12.0),
        theme::muted(),
        (width - text_left - 10.0).max(80.0),
    );
    let height = (detail.size().y + 40.0).max(52.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let icon_box = Rect::from_center_size(
        pos2(rect.left() + 26.0, rect.top() + 26.0),
        vec2(32.0, 32.0),
    );
    ui.painter()
        .rect_filled(icon_box, theme::RADIUS_SM, Color32::from_white_alpha(10));
    if looking {
        egui::Spinner::new().color(theme::muted()).paint_at(
            ui,
            Rect::from_center_size(icon_box.center(), vec2(20.0, 20.0)),
        );
    } else {
        ui.painter().text(
            icon_box.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Tv),
            FontId::proportional(16.0),
            theme::muted(),
        );
    }
    let left = icon_box.right() + 12.0;
    ui.painter().text(
        pos2(left, rect.top() + 17.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.0),
        theme::text_soft(),
    );
    ui.painter()
        .galley(pos2(left, rect.top() + 28.0), detail, theme::muted());
}

/// A QR code for `url`, big enough to scan from arm's length, with the
/// standard four-square white border. Placed by the surrounding layout.
pub(in crate::ui) fn qr_code(ui: &mut Ui, url: &str, max_side: f32) {
    let Ok(code) = qrcode::QrCode::new(url.as_bytes()) else {
        return;
    };
    let side = code.width();
    // Whole pixels per cell, as big as fits (the quiet zone is 4 cells a side,
    // at least 2 for a compact code), never under 4 so phones read it from
    // across a sofa.
    #[expect(clippy::cast_precision_loss, reason = "QR matrix side is small")]
    let cell = (max_side / (side as f32 + 6.0)).floor().max(4.0);
    let quiet = cell * 3.0;
    #[expect(clippy::cast_precision_loss, reason = "QR matrix side is small")]
    let px = (side as f32).mul_add(cell, quiet * 2.0);
    let (qr_rect, _) = ui.allocate_exact_size(vec2(px, px), Sense::hover());
    ui.painter().rect_filled(qr_rect, 6.0, Color32::WHITE);
    let origin = qr_rect.min + vec2(quiet, quiet);
    for y in 0..side {
        for x in 0..side {
            if code[(x, y)] == qrcode::Color::Dark {
                #[expect(clippy::cast_precision_loss, reason = "QR matrix side is small")]
                let r = Rect::from_min_size(
                    origin + vec2((x as f32) * cell, (y as f32) * cell),
                    vec2(cell, cell),
                );
                ui.painter().rect_filled(r, 0.0, Color32::BLACK);
            }
        }
    }
}

/// The phone card: a QR code above how to use it, and a button to copy the link.
pub(super) fn phone_card(ui: &mut Ui, url: &str) {
    let url = steady_url(ui, url);
    let url = url.as_str();
    let copied_id = egui::Id::NULL.with("cast-link-copied");
    // The code on top and the words under it: side by side, a code big enough
    // to scan left the words no room.
    ui.vertical_centered(|ui| {
        ui.add_space(6.0);
        qr_code(ui, url, (ui.available_width() - 16.0).min(300.0));
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(t("Watch on your phone"))
                    .size(14.0)
                    .color(Color32::WHITE),
            );
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(t(
                    "Scan with the camera. Your phone must be on the same Wi-Fi.",
                ))
                .size(12.0)
                .color(theme::muted()),
            );
            ui.add_space(8.0);
            let now = ui.input(|i| i.time);
            let copied = ui
                .data(|d| d.get_temp::<f64>(copied_id))
                .is_some_and(|at| now - at < 1.5);
            let label = if copied {
                icons::with_label(Icon::Check, t("Copied"))
            } else {
                icons::with_label(Icon::Copy, t("Copy link"))
            };
            let button = egui::Button::new(egui::RichText::new(label).size(12.5))
                .fill(Color32::from_white_alpha(14))
                .corner_radius(theme::RADIUS_SM);
            if ui.add(button).on_hover_text(url).clicked() {
                ui.ctx().copy_text(url.to_owned());
                ui.data_mut(|d| d.insert_temp(copied_id, now));
            }
            if copied {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(300));
            }
        });
    });
}

/// Quieter text on the remote, which is dark in either theme.
const MUTED: Color32 = theme::REMOTE_MUTED;

/// Seconds the remote's jump buttons move by.
const CAST_JUMP: f64 = 10.0;

/// Play or pause, whichever the TV isn't doing.
pub(in crate::ui) const fn cast_toggle(cast: &CastView) -> CastControlAction {
    if cast.paused {
        CastControlAction::Play
    } else {
        CastControlAction::Pause
    }
}

/// The TV `secs` further on, within the video.
pub(in crate::ui) fn cast_jump(cast: &CastView, secs: f64) -> CastControlAction {
    let end = if cast.duration_secs > 0.0 {
        cast.duration_secs
    } else {
        f64::MAX
    };
    CastControlAction::Seek((cast.position_secs + secs).clamp(0.0, end))
}

/// What the TV does with its subtitles, in a line.
fn cast_subtitle_line(subtitles: &CastSubtitles) -> String {
    match subtitles {
        CastSubtitles::Off => t("Subtitles off").to_owned(),
        CastSubtitles::Preparing(label) => tf(format!("Getting subtitles ready: {label}")),
        CastSubtitles::On(label) => tf(format!("Subtitles: {label}")),
        CastSubtitles::Waiting(label) => tf(format!(
            "{label} is inside the video, so the TV gets it once the download is done. \
             A file from Find subtitles works now."
        )),
        CastSubtitles::Failed(why) => format!("{why}. Try Find subtitles."),
    }
}

/// The player while a TV plays: a remote where the picture would be, always
/// in view. `subtitle_menu` fills the menu of the subtitles button.
pub(in crate::ui) fn cast_screen(
    ui: &mut Ui,
    rect: Rect,
    cast: &CastView,
    place: Place,
    subtitle_menu: &mut dyn FnMut(&mut Ui, egui::Id, &mut Vec<PlayerAction>),
    actions: &mut Vec<PlayerAction>,
) {
    let device = cast
        .active_device
        .as_ref()
        .map_or("the TV", |d| d.friendly_name.as_str());
    let small = matches!(place, Place::Mini | Place::Floating);
    let radius = if place == Place::Mini { 12 } else { 0 };
    cast_backdrop(ui, rect, radius, cast);
    if small {
        cast_small(ui, rect, cast, device, place, actions);
        return;
    }
    if back_button(ui, rect.left_top() + vec2(18.0, 14.0), place == Place::Full).clicked() {
        actions.push(PlayerAction::Back);
    }
    let close = Rect::from_min_size(rect.right_top() + vec2(-52.0, 14.0), vec2(38.0, 38.0));
    if round_button(ui, close, Icon::X, t("Close video")).clicked() {
        actions.push(PlayerAction::Close);
    }

    // The bottom rows first: what is left above them holds the rest.
    let row = 48.0;
    let row_top = rect.bottom() - row - 18.0;
    cast_seek(ui, rect, row_top - 26.0, cast, actions);
    cast_buttons(
        ui,
        rect,
        row_top + row / 2.0,
        cast,
        subtitle_menu,
        place,
        actions,
    );

    let middle = Rect::from_min_max(
        pos2(rect.left() + 32.0, rect.top() + 56.0),
        pos2(rect.right() - 32.0, row_top - 48.0),
    );
    cast_about(ui, middle, cast, device, actions);
    if !cast.paused {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
}

/// The artwork of what the TV plays, dark enough to read on.
fn cast_backdrop(ui: &Ui, rect: Rect, radius: u8, cast: &CastView) {
    ui.painter().rect_filled(rect, radius, theme::REMOTE_BG);
    if let Some(url) = &cast.backdrop_url {
        theme::paint_cover(ui, url, rect, 16.0 / 9.0, radius);
        ui.painter()
            .rect_filled(rect, radius, Color32::from_black_alpha(168));
    }
    if radius == 0 {
        let low = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 170.0), rect.max);
        theme::vertical_gradient(
            ui,
            low,
            Color32::TRANSPARENT,
            Color32::from_black_alpha(190),
        );
    }
}

/// What the TV is doing, in a few words.
fn cast_state(cast: &CastView, device: &str) -> String {
    if cast.duration_secs <= 0.0 {
        tf(format!("Starting on {device}…"))
    } else if cast.paused {
        tf(format!("Paused on {device}"))
    } else {
        tf(format!("Playing on {device}"))
    }
}

/// The middle of the remote: the poster, and beside it what plays, where, its
/// subtitles, and the ways to watch here.
fn cast_about(
    ui: &mut Ui,
    middle: Rect,
    cast: &CastView,
    device: &str,
    actions: &mut Vec<PlayerAction>,
) {
    let poster = cast
        .poster_url
        .as_ref()
        .filter(|_| middle.width() >= 560.0 && middle.height() >= 200.0);
    let poster_height = middle.height().min(300.0);
    let poster_size = vec2(poster_height / 1.5, poster_height);
    let gap = if poster.is_some() {
        poster_size.x + 32.0
    } else {
        0.0
    };
    let width = (middle.width() - gap).min(440.0);
    let left = middle.center().x - f32::midpoint(gap, width);
    if let Some(url) = poster {
        let at = Rect::from_min_size(
            pos2(left, middle.center().y - poster_size.y / 2.0),
            poster_size,
        );
        ui.painter()
            .rect_filled(at, theme::RADIUS_SM, Color32::from_white_alpha(12));
        theme::paint_cover(ui, url, at, 2.0 / 3.0, theme::RADIUS_SM);
    }
    // Centered up and down by the height it had last frame.
    let id = egui::Id::NULL.with("cast-about-height");
    let last: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(190.0);
    let top = (middle.center().y - last / 2.0).max(middle.top());
    let area = Rect::from_min_max(
        pos2(left + gap, top),
        pos2(left + gap + width, middle.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let drawn = child
        .vertical(|ui| cast_words(ui, middle.height() >= 200.0, cast, device, actions))
        .response
        .rect
        .height();
    child.data_mut(|d| d.insert_temp(id, drawn));
    if (drawn - last).abs() > 0.5 {
        ui.ctx().request_repaint();
    }
}

fn cast_words(
    ui: &mut Ui,
    roomy: bool,
    cast: &CastView,
    device: &str,
    actions: &mut Vec<PlayerAction>,
) {
    let line = |ui: &mut Ui, text: &str, size: f32, color: Color32, rows: usize| {
        let mut job = egui::text::LayoutJob::simple(
            text.to_owned(),
            FontId::proportional(size),
            color,
            ui.available_width(),
        );
        job.wrap.max_rows = rows;
        ui.label(job);
    };
    ui.spacing_mut().item_spacing.y = 6.0;
    let state = icons::with_label(Icon::Cast, &cast_state(cast, device));
    line(ui, &state, 13.5, ACCENT, 1);
    line(
        ui,
        &cast.title,
        if roomy { 28.0 } else { 20.0 },
        Color32::WHITE,
        if roomy { 2 } else { 1 },
    );
    if let Some(detail) = &cast.detail {
        line(ui, detail, 15.0, Color32::WHITE, 1);
    }
    let (note, color) = cast.error.as_ref().map_or_else(
        || (cast_subtitle_line(&cast.subtitles), MUTED),
        |e| (e.clone(), theme::WARN_ON_DARK),
    );
    line(ui, &note, 13.0, color, 3);
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
        let here = icons::with_label(Icon::Monitor, t("Watch here too"));
        if theme::secondary_button(ui, &here).clicked() {
            actions.push(PlayerAction::WatchHereToo);
        }
        let back = icons::with_label(Icon::Undo2, t("Back to this computer"));
        if theme::secondary_button(ui, &back).clicked() {
            actions.push(PlayerAction::StopCast);
        }
    });
    if roomy {
        ui.add_space(4.0);
        let hint = if crate::lid_hold::AVAILABLE {
            t("Browse, watch something else or close the lid: the TV keeps playing.")
        } else {
            t("Browse or watch something else: the TV keeps playing.")
        };
        line(ui, hint, 12.5, MUTED, 2);
    }
}

/// The TV `by` louder or quieter; unmutes it.
pub(super) fn cast_louder(volume: torrent::cast::Volume, by: i16) -> CastControlAction {
    let level = (i16::from(volume.level) + by).clamp(0, 100);
    CastControlAction::Volume(u8::try_from(level).unwrap_or(volume.level))
}

/// Mute and the volume of the TV itself, on the left.
fn cast_volume(ui: &Ui, rect: Rect, y: f32, cast: &CastView, actions: &mut Vec<PlayerAction>) {
    let Some(volume) = cast.volume else {
        return;
    };
    let mut push = |action| actions.push(PlayerAction::CastControl(action));
    let mute = Rect::from_center_size(pos2(rect.left() + 38.0, y), vec2(40.0, 40.0));
    let silent = volume.muted || volume.level == 0;
    let (icon, tip) = if silent {
        (Icon::VolumeX, t("Turn the TV's sound on (M)"))
    } else {
        (Icon::Volume2, t("Mute the TV (M)"))
    };
    if icon_button(ui, mute, icon, tip).clicked() {
        push(CastControlAction::Mute(!volume.muted));
    }
    // No room beside the buttons in the middle.
    if rect.width() < 620.0 {
        return;
    }
    let area = Rect::from_min_size(pos2(mute.right() + 4.0, y - 14.0), vec2(116.0, 28.0));
    let response = ui
        .interact(
            area,
            ui.scope_id().with("cast-volume"),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::access::slider(response, t("Volume"));
    let track = Rect::from_center_size(area.center(), vec2(area.width() - 12.0, 4.0));
    if let Some(at) = response
        .interact_pointer_pos()
        .filter(|_| response.is_pointer_button_down_on() || response.clicked())
    {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to 0..=100"
        )]
        let level = (((at.x - track.left()) / track.width()).clamp(0.0, 1.0) * 100.0).round() as u8;
        if level != volume.level || volume.muted {
            push(CastControlAction::Volume(level));
        }
    }
    let level = if volume.muted { 0 } else { volume.level };
    let shown = f32::from(level) / 100.0;
    let color = if response.hovered() || response.dragged() {
        ACCENT
    } else {
        Color32::WHITE
    };
    theme::progress_line(ui, track, shown, color);
    ui.painter().circle_filled(
        pos2(track.width().mul_add(shown, track.left()), y),
        5.0,
        Color32::WHITE,
    );
    ui.painter().text(
        pos2(area.right() + 6.0, y),
        Align2::LEFT_CENTER,
        level.to_string(),
        FontId::proportional(13.0),
        MUTED,
    );
    let _described = response.on_hover_text(t("The TV's volume (Up and Down)"));
}

/// The remote in the mini player and the floating window.
fn cast_small(
    ui: &Ui,
    rect: Rect,
    cast: &CastView,
    device: &str,
    place: Place,
    actions: &mut Vec<PlayerAction>,
) {
    let clip = rect.shrink(10.0);
    ui.painter().with_clip_rect(clip).text(
        clip.center_top() + vec2(0.0, 4.0),
        Align2::CENTER_TOP,
        icons::with_label(Icon::Cast, device),
        FontId::proportional(13.0),
        Color32::WHITE,
    );
    let play = Rect::from_center_size(rect.center() + vec2(0.0, 6.0), vec2(44.0, 44.0));
    let (icon, tip) = if cast.paused {
        (Icon::Play, t("Play on TV"))
    } else {
        (Icon::Pause, t("Pause on TV"))
    };
    if round_button(ui, play, icon, tip).clicked() {
        actions.push(PlayerAction::CastControl(cast_toggle(cast)));
    }
    let open = Rect::from_min_size(rect.right_top() + vec2(-40.0, 8.0), vec2(32.0, 32.0));
    if icon_button(ui, open, Icon::Maximize2, t("Open the remote")).clicked() {
        actions.push(if place == Place::Mini {
            PlayerAction::Expand
        } else {
            PlayerAction::TogglePopOut
        });
    }
}

/// The TV's seek bar, with where it is and how long the video is.
fn cast_seek(ui: &Ui, rect: Rect, y: f32, cast: &CastView, actions: &mut Vec<PlayerAction>) {
    let time = |secs: f64| {
        ui.painter().layout_no_wrap(
            theme::format_time(secs),
            FontId::proportional(13.0),
            Color32::WHITE,
        )
    };
    let (left, right) = (time(cast.position_secs), time(cast.duration_secs));
    let track = Rect::from_min_max(
        pos2(rect.left() + 24.0 + left.size().x + 14.0, y - 2.0),
        pos2(rect.right() - 24.0 - right.size().x - 14.0, y + 2.0),
    );
    let half = left.size().y / 2.0;
    let right_at = pos2(rect.right() - 24.0 - right.size().x, y - half);
    ui.painter()
        .galley(pos2(rect.left() + 24.0, y - half), left, Color32::WHITE);
    ui.painter().galley(right_at, right, Color32::WHITE);
    if cast.duration_secs <= 0.0 {
        theme::progress_line(ui, track, 0.0, ACCENT);
        return;
    }
    let response = ui
        .interact(
            track.expand2(vec2(0.0, 12.0)),
            ui.scope_id().with("cast-seek"),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::access::slider(response, t("Seek"));
    // While dragging, the bar follows the pointer; the TV jumps on release.
    let pointed = response
        .interact_pointer_pos()
        .map(|p| ((p.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0));
    #[expect(clippy::cast_possible_truncation, reason = "a 0..=1 fraction")]
    let at = (cast.position_secs / cast.duration_secs).clamp(0.0, 1.0) as f32;
    let shown = pointed.unwrap_or(at);
    theme::progress_line(ui, track, shown, ACCENT);
    ui.painter().circle_filled(
        pos2(track.width().mul_add(shown, track.left()), y),
        if response.hovered() || response.dragged() {
            7.0
        } else {
            5.0
        },
        Color32::WHITE,
    );
    let held = egui::Id::NULL.with("cast-seek-at");
    if let Some(at) = pointed {
        ui.data_mut(|d| d.insert_temp(held, at));
    }
    if response.clicked() || response.drag_stopped() {
        let at = ui.data(|d| d.get_temp::<f32>(held)).unwrap_or(shown);
        actions.push(PlayerAction::CastControl(CastControlAction::Seek(
            f64::from(at) * cast.duration_secs,
        )));
    }
}

/// The volume on the left; jump, play and next in the middle; subtitles, full screen and stop on the
/// right.
fn cast_buttons(
    ui: &Ui,
    rect: Rect,
    y: f32,
    cast: &CastView,
    subtitle_menu: &mut dyn FnMut(&mut Ui, egui::Id, &mut Vec<PlayerAction>),
    place: Place,
    actions: &mut Vec<PlayerAction>,
) {
    cast_volume(ui, rect, y, cast, actions);
    let slot = |x: f32, side: f32| Rect::from_center_size(pos2(x, y), vec2(side, side));
    let center = rect.center().x;
    let mut push = |action| actions.push(PlayerAction::CastControl(action));
    if icon_button(
        ui,
        slot(center - 58.0, 42.0),
        Icon::RotateCcw,
        t("Back 10 seconds"),
    )
    .clicked()
    {
        push(cast_jump(cast, -CAST_JUMP));
    }
    let play = slot(center, 52.0);
    ui.painter().circle_filled(play.center(), 26.0, ACCENT);
    let (icon, tip) = if cast.paused {
        (Icon::Play, t("Play on TV"))
    } else {
        (Icon::Pause, t("Pause on TV"))
    };
    if icon_button(ui, play, icon, tip).clicked() {
        push(cast_toggle(cast));
    }
    if icon_button(
        ui,
        slot(center + 58.0, 42.0),
        Icon::RotateCw,
        t("Forward 10 seconds"),
    )
    .clicked()
    {
        push(cast_jump(cast, CAST_JUMP));
    }
    if cast.has_next
        && icon_button(
            ui,
            slot(center + 108.0, 42.0),
            Icon::SkipForward,
            t("Next episode on TV"),
        )
        .clicked()
    {
        push(CastControlAction::Next);
    }

    let group = Rect::from_min_max(
        pos2(rect.right() - 16.0 - 140.0, y - 24.0),
        pos2(rect.right() - 16.0, y + 24.0),
    );
    capsule(ui, group);
    let at = |n: f32| slot(n.mul_add(44.0, group.left() + 26.0), 40.0);
    let subs = icon_button(ui, at(0.0), Icon::Captions, t("Audio & subtitles"));
    let page = subs.id.with("page");
    let height = (rect.height() - 160.0).max(160.0);
    let shown = popup(&subs, player_menu::PANEL_WIDTH)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            menu_scroll(ui, height).show(ui, |ui| subtitle_menu(ui, page, actions));
        });
    menu_settled(ui.ctx(), shown.as_ref());
    if shown.is_none() {
        player_menu::reset(ui, page);
    }
    let full = if place == Place::Full {
        Icon::Minimize
    } else {
        Icon::Maximize
    };
    if icon_button(ui, at(1.0), full, t("Full screen (F)")).clicked() {
        actions.push(PlayerAction::ToggleFullscreen);
    }
    if icon_button(ui, at(2.0), Icon::Square, t("Stop casting")).clicked() {
        actions.push(PlayerAction::CastControl(CastControlAction::Stop));
    }
}

#[cfg(test)]
mod cast_tests {
    use super::*;

    #[test]
    fn the_remote_stays_within_the_video() {
        let mut cast = CastView {
            position_secs: 5.0,
            duration_secs: 100.0,
            ..CastView::default()
        };
        assert_eq!(cast_jump(&cast, -10.0), CastControlAction::Seek(0.0));
        cast.position_secs = 95.0;
        assert_eq!(cast_jump(&cast, 10.0), CastControlAction::Seek(100.0));
        assert_eq!(cast_toggle(&cast), CastControlAction::Pause);
        cast.paused = true;
        assert_eq!(cast_toggle(&cast), CastControlAction::Play);
    }

    #[test]
    fn the_volume_keys_stay_within_the_range() {
        let at = |level| torrent::cast::Volume { level, muted: true };
        assert_eq!(cast_louder(at(98), 5), CastControlAction::Volume(100));
        assert_eq!(cast_louder(at(3), -5), CastControlAction::Volume(0));
        assert_eq!(cast_louder(at(40), 5), CastControlAction::Volume(45));
    }
}
