//! The player's control bars: full, compact and floating, and how the
//! full bar folds its buttons to fit.

use super::{
    ACCENT, Align2, BACK_SIDE, Color32, EPISODE_HEADING, EPISODE_MENU_WIDTH, EPISODE_ROW, FontId,
    Icon, PHONE_START_WAIT, PlayerAction, Rect, Remote, Sense, Status, Ui, VideoFrame, access,
    alpha, back_button, capsule, cast_menu, cast_status_row, default_season, egui, ends_at,
    episode_heading, episode_list, episode_scroll_index, fraction, icon_button, icons, jump_secs,
    menu_card, menu_row, menu_scroll, menu_settled, next_download_ring, note_skip, phone_card,
    phone_handoff_url, player_heading, player_menu, popup, pos2, round_button, seek_bar,
    seek_relative, theme, toggle_pause, up_next, vec2, volume_slider,
};
use crate::ui::i18n::{t, tf};

pub(super) fn full_controls(
    ui: &Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    status: &Status,
    fullscreen: bool,
    actions: &mut Vec<PlayerAction>,
) {
    let mpv = video.mpv;
    let bar_height = 150.0;
    let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - bar_height), rect.max);
    theme::vertical_gradient(
        ui,
        bar,
        Color32::TRANSPARENT,
        Color32::from_black_alpha(220),
    );

    // Top bar: a soft shade with Back on the left; it fades with the other controls.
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

    // Close in the top-right corner.
    let close = Rect::from_min_size(rect.right_top() + vec2(-52.0, 14.0), vec2(38.0, 38.0));
    let heading_left = rect.left() + 18.0 + BACK_SIDE + 14.0;
    let heading_right = close.left()
        - if status.hdr.badge().is_some() {
            80.0
        } else {
            16.0
        };
    player_heading(
        ui,
        heading_left..=heading_right,
        rect.top() + 33.0,
        video.heading,
    );
    if round_button(ui, close, Icon::X, t("Close video")).clicked() {
        actions.push(PlayerAction::Close);
    }
    if let Some(badge) = status.hdr.badge() {
        hdr_badge(ui, pos2(close.left() - 10.0, close.center().y), badge);
    }

    // Layout: a full-width seek bar, then a row of dark capsules: play on its own,
    // then volume and time on the left, and every other control grouped on the right.
    let row: f32 = 48.0;
    let row_top = rect.bottom() - row - 16.0;
    let y = row_top + row / 2.0;
    let track = Rect::from_min_max(
        pos2(rect.left() + 20.0, row_top - 22.0),
        pos2(rect.right() - 20.0, row_top - 18.0),
    );
    if video.live.is_none() {
        seek_bar(ui, track, video, status);
    }

    // Decide what fits before drawing: on a narrow window the less-used buttons fold
    // into a More menu, then the end time, the volume slider and the total go, so
    // nothing ever overlaps.
    let has_episodes = video.episodes.len() > 1;
    let has_live_channels = video.live.is_some_and(|(_, chs)| !chs.is_empty());
    let list_slots = if has_episodes || has_live_channels {
        1.0
    } else {
        0.0
    };
    let time_texts = time_texts(video, status);
    let time_widths: Vec<f32> = time_texts
        .iter()
        .map(|text| {
            ui.painter()
                .layout_no_wrap(text.clone(), FontId::proportional(15.0), Color32::WHITE)
                .size()
                .x
                .min(LIVE_BADGE_MAX)
                + 32.0
        })
        .collect();
    let mut x = rect.left() + 16.0;
    let left_fixed = PLAY_GROUP + 8.0 + if video.has_next { row + 8.0 } else { 0.0 };
    // Live TV can't be handed to a TV or phone: the LAN server only serves
    // torrents and direct streams, so cast and phone are left out.
    let can_cast = video.live.is_none();
    let cast_slots = if can_cast { 0.0 } else { -2.0 };
    let fit = fit_bar(
        rect.width() - 32.0 - left_fixed,
        6.0 + list_slots + cast_slots,
        4.0 + list_slots + cast_slots.max(-1.0),
        &time_widths,
    );

    // Play / pause between back and forward 10 seconds, in one capsule.
    let transport = Rect::from_min_size(pos2(x, row_top), vec2(PLAY_GROUP, row));
    capsule(ui, transport);
    let back = Rect::from_center_size(pos2(transport.left() + 26.0, y), vec2(40.0, 40.0));
    let play = Rect::from_center_size(transport.center(), vec2(row, row));
    let forward = Rect::from_center_size(pos2(transport.right() - 26.0, y), vec2(40.0, 40.0));
    let now = ui.input(|i| i.time);
    let jump = jump_secs(ui.ctx());
    for (rect, icon, tip, secs) in [
        (
            back,
            Icon::RotateCcw,
            tf(format!("Back {jump} seconds (J)")),
            -jump,
        ),
        (
            forward,
            Icon::RotateCw,
            tf(format!("Forward {jump} seconds (L)")),
            jump,
        ),
    ] {
        if jump_button(ui, rect, icon, &tip, jump).clicked() {
            seek_relative(mpv, secs);
            note_skip(ui.ctx(), secs > 0.0, secs.abs(), now);
        }
    }
    let play_icon = if status.paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    if icon_button(ui, play, play_icon, t("Play / pause (Space or K)")).clicked() {
        toggle_pause(mpv, status.paused);
    }
    x += PLAY_GROUP + 8.0;

    if video.has_next {
        let next = Rect::from_min_size(pos2(x, row_top), vec2(row, row));
        capsule(ui, next);
        if icon_button(ui, next, Icon::SkipForward, t("Next episode")).clicked() {
            actions.push(PlayerAction::NextEpisode);
        }
        x += row + 8.0;
    }

    // Volume: icon plus slider in one capsule (just the icon when space is short).
    let volume_width = if fit.slider { VOLUME_WIDTH } else { row };
    let volume = Rect::from_min_size(pos2(x, row_top), vec2(volume_width, row));
    capsule(ui, volume);
    let volume_icon = if status.muted || status.volume <= 0.0 {
        Icon::VolumeX
    } else {
        Icon::Volume2
    };
    if icon_button(
        ui,
        Rect::from_min_size(volume.min, vec2(row, row)),
        volume_icon,
        t("Mute (M)"),
    )
    .clicked()
    {
        mpv.set_property("mute", !status.muted);
    }
    if fit.slider {
        volume_slider(
            ui,
            Rect::from_min_size(pos2(volume.left() + row - 4.0, y - 12.0), vec2(96.0, 24.0)),
            mpv,
            status,
        );
    }
    x = volume.right() + 8.0;

    // Time (or the LIVE badge for Live TV), in the longest form that fits.
    if let Some(index) = fit.time
        && let (Some(text), Some(&width)) = (time_texts.get(index), time_widths.get(index))
    {
        let time_rect = Rect::from_min_size(pos2(x, row_top), vec2(width, row));
        capsule(ui, time_rect);
        if video.live.is_some() {
            ui.painter().text(
                pos2(time_rect.left() + 16.0, time_rect.center().y),
                Align2::LEFT_CENTER,
                "●",
                FontId::proportional(11.0),
                ACCENT,
            );
            let mut job = egui::text::LayoutJob::simple_singleline(
                text.trim_start_matches("●  ").to_owned(),
                FontId::proportional(14.5),
                Color32::WHITE,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(time_rect.width() - 46.0);
            let galley = ui.painter().layout_job(job);
            ui.painter().galley(
                pos2(
                    time_rect.left() + 30.0,
                    time_rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                Color32::WHITE,
            );
        } else {
            let galley = ui.painter().layout_no_wrap(
                text.clone(),
                FontId::proportional(15.0),
                Color32::WHITE,
            );
            ui.painter().galley(
                time_rect.center() - galley.size() / 2.0,
                galley,
                Color32::WHITE,
            );
        }
    }

    // Right group, laid out from the right edge: full screen, Settings, the
    // mini-player (folded into Settings when narrow), Audio & subtitles, cast,
    // then the episodes or channels.
    let slots = if fit.fold {
        4.0 + cast_slots.max(-1.0)
    } else {
        6.0 + cast_slots
    } + list_slots;
    let group = Rect::from_min_size(
        pos2(slots.mul_add(-SLOT, rect.right() - 16.0) - 8.0, row_top),
        vec2(slots.mul_add(SLOT, 8.0), row),
    );
    capsule(ui, group);
    let mut index = 0.0_f32;
    let mut next_slot = || {
        let slot = Rect::from_center_size(
            pos2(index.mul_add(-SLOT, group.right() - 26.0), y),
            vec2(40.0, 40.0),
        );
        index += 1.0;
        slot
    };

    let fullscreen_icon = if fullscreen {
        Icon::Minimize
    } else {
        Icon::Maximize
    };
    if icon_button(ui, next_slot(), fullscreen_icon, t("Full screen (F)")).clicked() {
        actions.push(PlayerAction::ToggleFullscreen);
    }

    let menu_height = (rect.height() - 160.0).max(160.0);
    // Settings: speed, picture, audio sync, sleep timer, intro, and the window
    // actions (with the mini-player too when the bar is narrow).
    let settings = icon_button(ui, next_slot(), Icon::Settings, t("Settings"));
    let settings_page = settings.id.with("page");
    let shown = popup(&settings, player_menu::PANEL_WIDTH)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            menu_scroll(ui, menu_height).show(ui, |ui| {
                player_menu::settings_menu(ui, settings_page, video, status, fit.fold, actions);
            });
        });
    menu_settled(ui.ctx(), shown.as_ref());
    if shown.is_none() {
        player_menu::reset(ui, settings_page);
    }

    if !fit.fold {
        let pip = icon_button(
            ui,
            next_slot(),
            Icon::PictureInPicture2,
            "Mini-player (P)\nShift-click to float on top (Shift P)",
        );
        if pip.clicked() {
            if ui.input(|i| i.modifiers.shift) {
                actions.push(PlayerAction::TogglePopOut);
            } else {
                actions.push(PlayerAction::TogglePip);
            }
        }
    }

    // Audio & subtitles: tracks, then timing and style pages.
    let subs = icon_button(ui, next_slot(), Icon::Captions, t("Audio & subtitles"));
    let subs_page = subs.id.with("page");
    let shown = popup(&subs, player_menu::PANEL_WIDTH)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            menu_scroll(ui, menu_height).show(ui, |ui| {
                player_menu::subtitles_menu(ui, subs_page, video, actions);
            });
        });
    menu_settled(ui.ctx(), shown.as_ref());
    if shown.is_none() {
        player_menu::reset(ui, subs_page);
    }

    if can_cast {
        let cast_label = if fit.fold {
            t("Cast to TV or phone")
        } else {
            t("Cast to TV")
        };
        let cast_btn = icon_button(ui, next_slot(), Icon::Cast, cast_label);
        let cast_open_id = cast_btn.id.with("cast-open");
        let cast_shown = popup(&cast_btn, player_menu::PANEL_WIDTH)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let was_open = ui.data(|d| d.get_temp::<bool>(cast_open_id).unwrap_or(false));
                if !was_open {
                    ui.data_mut(|d| d.insert_temp(cast_open_id, true));
                    actions.push(PlayerAction::DiscoverCastDevices);
                }
                // The phone has its own button unless the bar folded it away.
                cast_menu(
                    ui,
                    video.cast,
                    video.phone_link,
                    status.position,
                    fit.fold,
                    actions,
                );
            });
        menu_settled(ui.ctx(), cast_shown.as_ref());
        if cast_shown.is_none() {
            ui.data_mut(|d| d.remove::<bool>(cast_open_id));
        }

        if !fit.fold {
            let phone_btn = icon_button(ui, next_slot(), Icon::Smartphone, t("Continue on phone"));
            let phone_open_id = phone_btn.id.with("phone-open");
            let phone_shown = popup(&phone_btn, player_menu::PANEL_WIDTH)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    // When the popup opened (or Try again was pressed).
                    let now = ui.input(|i| i.time);
                    let opened = ui.data(|d| d.get_temp::<f64>(phone_open_id));
                    let opened = opened.unwrap_or_else(|| {
                        ui.data_mut(|d| d.insert_temp(phone_open_id, now));
                        actions.push(PlayerAction::DiscoverCastDevices);
                        actions.push(PlayerAction::OpenPhone);
                        now
                    });
                    if let Some(url) = video.phone_link {
                        let handoff = phone_handoff_url(url, status.position);
                        menu_card(ui, |ui| phone_card(ui, &handoff));
                    } else if now - opened < PHONE_START_WAIT {
                        menu_card(ui, |ui| {
                            cast_status_row(
                                ui,
                                true,
                                t("Preparing phone handoff…"),
                                t("Starting local stream on this Wi-Fi"),
                            );
                        });
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                    } else {
                        // Never spin for ever: say so, and offer another go.
                        menu_card(ui, |ui| {
                            cast_status_row(
                                ui,
                                false,
                                t("Couldn't start phone sharing"),
                                t("Another app may be using the network port, or the firewall blocked it. Try again, or restart Sajilo."),
                            );
                            if theme::primary_button(ui, t("Try again")).clicked() {
                                ui.data_mut(|d| d.insert_temp(phone_open_id, now));
                                actions.push(PlayerAction::OpenPhone);
                            }
                        });
                    }
                });
            menu_settled(ui.ctx(), phone_shown.as_ref());
            if phone_shown.is_none() {
                ui.data_mut(|d| d.remove::<f64>(phone_open_id));
            }
        }
    }

    if has_episodes {
        let list_rect = next_slot();
        let list = icon_button(ui, list_rect, Icon::ListVideo, t("Episodes"));
        next_download_ring(ui, list_rect, up_next(video.episodes));
        if video.episode_panel {
            if list.clicked() {
                actions.push(PlayerAction::ToggleEpisodePanel);
            }
        } else {
            let scrolled = list.id.with("scrolled");
            let season_id = scrolled.with("season");
            let shown = popup(&list, EPISODE_MENU_WIDTH).show(|ui| {
                let mut season = ui
                    .data(|d| d.get_temp::<Option<u32>>(season_id))
                    .unwrap_or_else(|| default_season(video.episodes));
                let first = !ui.data(|d| d.get_temp::<bool>(scrolled).unwrap_or(false));
                ui.data_mut(|d| d.insert_temp(scrolled, true));
                let changed = episode_heading(ui, video.episodes, &mut season);
                ui.data_mut(|d| d.insert_temp(season_id, season));
                // The list gets its own area under the heading, so rows never scroll
                // beneath it.
                let list_height = (menu_height - EPISODE_HEADING).max(120.0);
                let width = ui.available_width();
                ui.allocate_ui(vec2(width, list_height), |ui| {
                    let mut scroll = egui::ScrollArea::vertical()
                        .id_salt(("episodes", season))
                        .max_height(list_height);
                    // Open on the episode playing, or the first one not watched, in the
                    // middle of the list.
                    if (first || changed)
                        && let Some(index) = episode_scroll_index(video.episodes, season)
                    {
                        #[expect(clippy::cast_precision_loss, reason = "a season is short")]
                        let top = index as f32 * (EPISODE_ROW + 2.0);
                        let offset = top - (list_height - EPISODE_ROW) / 2.0;
                        scroll = scroll.vertical_scroll_offset(offset.max(0.0));
                    }
                    menu_card(ui, |ui| {
                        scroll.show(ui, |ui| episode_list(ui, video.episodes, season, actions));
                    });
                });
            });
            menu_settled(ui.ctx(), shown.as_ref());
            if shown.is_none() {
                ui.data_mut(|d| {
                    d.remove::<bool>(scrolled);
                    d.remove::<Option<u32>>(season_id);
                });
            }
        }
    } else if let Some((current_ch, channels)) = video.live
        && !channels.is_empty()
    {
        let ch_btn = icon_button(ui, next_slot(), Icon::Tv, t("Switch channel"));
        popup(&ch_btn, player_menu::PANEL_WIDTH).show(|ui| {
            player_menu::header(ui, t("Channels"), false);
            menu_scroll(ui, menu_height).show(ui, |ui| {
                menu_card(ui, |ui| {
                    for ch in channels.iter().filter(|c| !c.offline).take(100) {
                        let detail = if ch.country_code.is_empty() {
                            ch.categories.first().cloned().unwrap_or_default()
                        } else {
                            ch.country_code.clone()
                        };
                        if menu_row(ui, ch.id == current_ch.id, None, &ch.name, &detail).clicked() {
                            actions.push(PlayerAction::PlayChannel(ch.id.clone()));
                            ui.close();
                        }
                    }
                });
            });
        });
    }
}

/// Width of the capsule holding jump back, play and jump forward.
pub(super) const PLAY_GROUP: f32 = 136.0;

/// A circular-arrow button with the jump length inside it, for jumping back or
/// forward.
/// A small outlined format badge (HDR, HLG, DV), right-aligned to `right_center`.
pub(super) fn hdr_badge(ui: &Ui, right_center: egui::Pos2, text: &str) {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(12.0), Color32::WHITE);
    let size = galley.size() + vec2(14.0, 6.0);
    let rect = Rect::from_min_size(
        pos2(right_center.x - size.x, right_center.y - size.y / 2.0),
        size,
    );
    ui.painter()
        .rect_filled(rect, theme::RADIUS_XS, Color32::from_black_alpha(140));
    ui.painter().rect_stroke(
        rect,
        theme::RADIUS_XS,
        egui::Stroke::new(1.0, Color32::from_white_alpha(170)),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

pub(super) fn jump_button(ui: &Ui, rect: Rect, icon: Icon, tip: &str, secs: f64) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with(tip), Sense::click())
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = access::button(response, tip);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let from = theme::mark(ui);
    if hover > 0.0 {
        ui.painter().circle_filled(
            rect.center(),
            rect.width() / 2.0 - 2.0,
            Color32::from_white_alpha(alpha(28.0 * hover)),
        );
    }
    // The arrow goes once around the way it jumps.
    let around = theme::since_click(ui, &response, 0.35)
        .map_or(0.0, |t| (1.0 - (1.0 - t).powi(3)) * std::f32::consts::TAU);
    theme::turned(
        ui,
        rect.center(),
        &icons::icon(icon),
        26.0,
        Color32::WHITE,
        if matches!(icon, Icon::RotateCcw) {
            -around
        } else {
            around
        },
    );
    ui.painter().text(
        rect.center() + vec2(0.0, 0.5),
        Align2::CENTER_CENTER,
        format!("{secs}"),
        FontId::proportional(8.5),
        Color32::WHITE,
    );
    theme::sink(ui, from, &response);
    response
}

/// Width of one button in the right-hand group.
pub(super) const SLOT: f32 = 44.0;
/// Width of the volume capsule with its slider.
pub(super) const VOLUME_WIDTH: f32 = 152.0;
/// The widest the Live TV badge gets.
pub(super) const LIVE_BADGE_MAX: f32 = 340.0;

/// What the bottom bar shows, from most to least: whether the less-used buttons
/// fold into More, whether volume keeps its slider, and which time text (an index
/// into the forms from longest to shortest) shows, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BarFit {
    pub(super) fold: bool,
    pub(super) slider: bool,
    pub(super) time: Option<usize>,
}

/// The fullest bar that fits in `free` pixels (the width after play and next):
/// first fold the buttons, then shorten the time, then drop the volume slider,
/// then shorten the time further, then drop it.
pub(super) fn fit_bar(free: f32, full_slots: f32, folded_slots: f32, times: &[f32]) -> BarFit {
    let candidates = [
        (false, true, Some(0)),
        (true, true, Some(0)),
        (true, true, Some(1)),
        (true, false, Some(1)),
        (true, false, Some(2)),
        (true, false, None),
    ];
    for (fold, slider, time) in candidates {
        let time_width = match time {
            Some(index) => match times.get(index) {
                Some(width) => width + 8.0,
                None => continue,
            },
            None => 0.0,
        };
        let slots = if fold { folded_slots } else { full_slots };
        let volume = if slider { VOLUME_WIDTH } else { 48.0 };
        let need = volume + 8.0 + time_width + slots.mul_add(SLOT, 8.0) + 8.0;
        if need <= free {
            return BarFit { fold, slider, time };
        }
    }
    BarFit {
        fold: true,
        slider: false,
        time: None,
    }
}

/// The time text from longest to shortest: elapsed / total · ends at, elapsed /
/// total, elapsed. For Live TV: the badge with the channel, then just LIVE.
pub(super) fn time_texts(video: &VideoFrame<'_>, status: &Status) -> Vec<String> {
    if let Some((channel, _)) = video.live {
        return vec![
            tf(format!("●  LIVE  ·  {}", channel.name)),
            "●  LIVE".to_owned(),
        ];
    }
    let position = theme::format_time(status.position);
    let both = format!("{position} / {}", theme::format_time(status.duration));
    let mut texts = Vec::with_capacity(3);
    if let Some(ends) = ends_at(status.duration - status.position, status.speed) {
        texts.push(tf(format!("{both}   ·   Ends at {ends}")));
    }
    texts.push(both);
    texts.push(position);
    texts
}

pub(super) fn compact_controls(
    ui: &Ui,
    rect: Rect,
    mpv: &Remote,
    status: &Status,
    actions: &mut Vec<PlayerAction>,
) {
    ui.painter()
        .rect_filled(rect, theme::RADIUS_LG, Color32::from_black_alpha(90));
    let center = Rect::from_center_size(rect.center(), vec2(52.0, 52.0));
    let play_icon = if status.paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    if round_button(ui, center, play_icon, t("Play / pause")).clicked() {
        toggle_pause(mpv, status.paused);
    }
    let close = Rect::from_min_size(rect.right_top() + vec2(-40.0, 8.0), vec2(32.0, 32.0));
    if round_button(ui, close, Icon::X, t("Close video")).clicked() {
        actions.push(PlayerAction::Close);
    }
    let expand = Rect::from_min_size(rect.left_top() + vec2(8.0, 8.0), vec2(32.0, 32.0));
    if round_button(ui, expand, Icon::Maximize2, t("Back to the title page")).clicked() {
        actions.push(PlayerAction::Expand);
    }
    let full = Rect::from_min_size(rect.left_top() + vec2(46.0, 8.0), vec2(32.0, 32.0));
    if round_button(ui, full, Icon::Maximize, t("Full screen (F)")).clicked() {
        actions.push(PlayerAction::ToggleFullscreen);
    }
    let line = Rect::from_min_max(
        pos2(rect.left() + 12.0, rect.bottom() - 10.0),
        pos2(rect.right() - 12.0, rect.bottom() - 7.0),
    );
    theme::progress_line(ui, line, fraction(status.position, status.duration), ACCENT);
}

/// Height of the floating window's bottom controls.
pub(super) const FLOAT_BAR: f32 = 64.0;

/// The floating window's controls: back to the window and close at the top,
/// jump back, play and jump forward in the middle, the seek bar and times at the
/// bottom. Everything else is a click away in the full window.
pub(super) fn float_controls(
    ui: &Ui,
    rect: Rect,
    video: &VideoFrame<'_>,
    status: &Status,
    actions: &mut Vec<PlayerAction>,
) {
    let mpv = video.mpv;
    ui.painter()
        .rect_filled(rect, 0, Color32::from_black_alpha(70));
    let top = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 56.0));
    theme::vertical_gradient(
        ui,
        top,
        Color32::from_black_alpha(150),
        Color32::TRANSPARENT,
    );
    let bottom = Rect::from_min_max(
        pos2(rect.left(), rect.bottom() - FLOAT_BAR - 16.0),
        rect.max,
    );
    theme::vertical_gradient(
        ui,
        bottom,
        Color32::TRANSPARENT,
        Color32::from_black_alpha(200),
    );

    let back = Rect::from_min_size(rect.left_top() + vec2(10.0, 10.0), vec2(32.0, 32.0));
    if round_button(ui, back, Icon::Maximize2, t("Back to the window (Shift P)")).clicked() {
        actions.push(PlayerAction::TogglePopOut);
    }
    let close = Rect::from_min_size(rect.right_top() + vec2(-42.0, 10.0), vec2(32.0, 32.0));
    if round_button(ui, close, Icon::X, t("Close video")).clicked() {
        actions.push(PlayerAction::Close);
    }

    // Jump back, play and jump forward across the middle.
    let middle = rect.center() - vec2(0.0, 8.0);
    let jump = jump_secs(ui.ctx());
    let now = ui.input(|i| i.time);
    for (offset, icon, tip, secs) in [
        (
            -64.0,
            Icon::RotateCcw,
            tf(format!("Back {jump} seconds (J)")),
            -jump,
        ),
        (
            64.0,
            Icon::RotateCw,
            tf(format!("Forward {jump} seconds (L)")),
            jump,
        ),
    ] {
        let at = Rect::from_center_size(middle + vec2(offset, 0.0), vec2(40.0, 40.0));
        if jump_button(ui, at, icon, &tip, jump).clicked() {
            seek_relative(mpv, secs);
            note_skip(ui.ctx(), secs > 0.0, secs.abs(), now);
        }
    }
    let play_icon = if status.paused {
        Icon::Play
    } else {
        Icon::Pause
    };
    let play = Rect::from_center_size(middle, vec2(52.0, 52.0));
    if round_button(ui, play, play_icon, t("Play / pause (Space)")).clicked() {
        toggle_pause(mpv, status.paused);
    }

    // Seek bar with the time on either side above it.
    let track = Rect::from_min_max(
        pos2(rect.left() + 14.0, rect.bottom() - 18.0),
        pos2(rect.right() - 14.0, rect.bottom() - 14.0),
    );
    if video.live.is_none() {
        seek_bar(ui, track, video, status);
        let font = FontId::proportional(12.5);
        let y = track.top() - 14.0;
        ui.painter().text(
            pos2(track.left(), y),
            Align2::LEFT_CENTER,
            theme::format_time(status.position),
            font.clone(),
            Color32::WHITE,
        );
        if status.duration > 0.0 {
            ui.painter().text(
                pos2(track.right(), y),
                Align2::RIGHT_CENTER,
                format!(
                    "-{}",
                    theme::format_time((status.duration - status.position).max(0.0))
                ),
                font,
                Color32::from_white_alpha(200),
            );
        }
    }
}
