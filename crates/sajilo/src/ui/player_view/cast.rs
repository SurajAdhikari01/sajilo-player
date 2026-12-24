//! The cast menu: TVs on the Wi-Fi, the phone QR card, and the remote
//! while a TV plays.

use super::{
    ACCENT, Align2, Color32, FontId, Icon, PlayerAction, Rect, Sense, Ui, VideoFrame, back_button,
    capsule, egui, icon_button, icons, menu_card, menu_heading, menu_row, pos2, season_button,
    theme, vec2,
};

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
                    "Looking for TVs…",
                    "Chromecast and DLNA TVs on this network",
                )
            } else {
                ("No TVs found", NO_TVS_HINT)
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
        menu_heading(ui, "Phone or tablet");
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
        "Cast",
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
        season_button(ui, button, Icon::RefreshCw, "Search for TVs again", true).clicked()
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
                egui::RichText::new("Watch on your phone")
                    .size(14.0)
                    .color(Color32::WHITE),
            );
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new("Scan with the camera. Your phone must be on the same Wi-Fi.")
                    .size(12.0)
                    .color(theme::muted()),
            );
            ui.add_space(8.0);
            let now = ui.input(|i| i.time);
            let copied = ui
                .data(|d| d.get_temp::<f64>(copied_id))
                .is_some_and(|at| now - at < 1.5);
            let label = if copied {
                icons::with_label(Icon::Check, "Copied")
            } else {
                icons::with_label(Icon::Copy, "Copy link")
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

pub(super) fn cast_remote_controls(
    ui: &mut Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    device: &torrent::controller::CastDeviceView,
    fullscreen: bool,
    actions: &mut Vec<PlayerAction>,
) {
    use torrent::controller::CastControlAction;
    let cast = video.cast;
    ui.painter()
        .rect_filled(rect, 0.0, Color32::from_rgb(16, 18, 22));
    let top = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 84.0));
    theme::vertical_gradient(
        ui,
        top,
        Color32::from_black_alpha(170),
        Color32::TRANSPARENT,
    );
    if back_button(ui, rect.left_top() + vec2(18.0, 14.0), fullscreen).clicked() {
        actions.push(PlayerAction::Back);
    }

    ui.painter().text(
        rect.center() - vec2(0.0, 26.0),
        Align2::CENTER_CENTER,
        icons::with_label(Icon::Tv, &format!("Casting to {}", device.friendly_name)),
        FontId::proportional(20.0),
        Color32::WHITE,
    );
    let back_btn_rect = Rect::from_center_size(rect.center() + vec2(0.0, 14.0), vec2(210.0, 38.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(back_btn_rect));
    child.centered_and_justified(|ui| {
        if theme::primary_button(ui, &icons::with_label(Icon::Monitor, "Move back to Laptop"))
            .clicked()
        {
            actions.push(PlayerAction::StopCast);
        }
    });

    let row: f32 = 48.0;
    let row_top = rect.bottom() - row - 16.0;
    let y = row_top + row / 2.0;
    let track = Rect::from_min_max(
        pos2(rect.left() + 20.0, row_top - 22.0),
        pos2(rect.right() - 20.0, row_top - 18.0),
    );
    let duration = cast.duration_secs.max(1.0);
    #[expect(clippy::cast_possible_truncation, reason = "seek fraction")]
    let frac = (cast.position_secs / duration).clamp(0.0, 1.0) as f32;
    theme::progress_line(ui, track, frac, ACCENT);
    let seek_resp = ui
        .interact(
            track.expand2(vec2(0.0, 10.0)),
            ui.scope_id().with("cast-seek"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if seek_resp.clicked()
        && let Some(pos) = seek_resp.interact_pointer_pos()
    {
        let ratio = f64::from(((pos.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0));
        actions.push(PlayerAction::CastControl(CastControlAction::Seek(
            ratio * duration,
        )));
    }

    let play = Rect::from_min_size(pos2(rect.left() + 16.0, row_top), vec2(row, row));
    capsule(ui, play);
    let (icon, tip, next_action) = if cast.paused {
        (Icon::Play, "Play on TV", CastControlAction::Play)
    } else {
        (Icon::Pause, "Pause on TV", CastControlAction::Pause)
    };
    if icon_button(ui, play, icon, tip).clicked() {
        actions.push(PlayerAction::CastControl(next_action));
    }

    let stop = Rect::from_min_size(pos2(play.right() + 8.0, row_top), vec2(row, row));
    capsule(ui, stop);
    if icon_button(ui, stop, Icon::Square, "Stop casting").clicked() {
        actions.push(PlayerAction::CastControl(CastControlAction::Stop));
    }

    let time_text = format!(
        "{} / {}",
        theme::format_time(cast.position_secs),
        theme::format_time(cast.duration_secs)
    );
    ui.painter().text(
        pos2(stop.right() + 16.0, y),
        Align2::LEFT_CENTER,
        time_text,
        FontId::proportional(13.5),
        Color32::WHITE,
    );
}
