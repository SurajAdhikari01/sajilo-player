//! Building blocks of the player's menus, the delay and subtitle look
//! rows, and the audio and subtitle track lists.

use super::{
    ACCENT, Align2, FontId, Icon, PlayerAction, Rect, Remote, Sense, Stroke, Ui, Vec2, access,
    alpha, egui, icons, player_menu, pos2, theme, vec2,
};
use crate::ui::i18n::{t, tf};

/// A menu's scrolling body, up to `height` tall.
///
/// The popup lends its content only last frame's size, so after a short page
/// the menu stayed short, and a longer page then spilled down over the control
/// bar. The body claims its full height every frame instead, and when the menu
/// changes size the frame is drawn again, placed for the new size.
pub(super) fn menu_scroll(ui: &mut Ui, height: f32) -> egui::ScrollArea {
    ui.set_max_height(height);
    egui::ScrollArea::vertical().max_height(height)
}

/// Draws a frame again when a menu `shown` changed size, so it is placed above
/// its button at its new size instead of last frame's.
pub(super) fn menu_settled<T>(ctx: &egui::Context, shown: Option<&egui::InnerResponse<T>>) {
    let Some(shown) = shown else {
        return;
    };
    let id = shown.response.id.with("menu-size");
    let size = shown.response.rect.size();
    let last = ctx.data(|d| d.get_temp::<Vec2>(id));
    ctx.data_mut(|d| d.insert_temp(id, size));
    if last.is_some_and(|last| (last - size).length() > 0.5) {
        ctx.request_discard("player menu changed size");
    }
}

/// Every player menu opens above its button in the same panel, and stays above
/// it (it never flips down over the control bar).
pub(super) fn popup(button: &egui::Response, width: f32) -> Menu {
    Menu(
        egui::Popup::menu(button)
            .align(egui::RectAlign::TOP_END)
            .align_alternatives(&[])
            .gap(10.0)
            .width(width),
    )
}

/// A player menu. It has the look chosen for the app, light or dark, unlike the
/// controls it opens from.
pub(super) struct Menu(egui::Popup<'static>);

impl Menu {
    pub(super) fn close_behavior(self, close: egui::PopupCloseBehavior) -> Self {
        Self(self.0.close_behavior(close))
    }

    pub(super) fn show<R>(self, add: impl FnOnce(&mut Ui) -> R) -> Option<egui::InnerResponse<R>> {
        theme::in_page_look(|| self.0.frame(player_menu::panel_frame()).show(add))
    }
}

/// `42 min`, or `1 h 5 min`.
pub(in crate::ui) fn format_minutes(secs: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an episode's length in minutes is small and not negative"
    )]
    let minutes = (secs / 60.0).round().max(1.0) as u32;
    if minutes < 60 {
        tf(format!("{minutes} min"))
    } else {
        tf(format!("{} h {} min", minutes / 60, minutes % 60))
    }
}

/// The dark translucent pill behind a group of controls.
pub(super) fn capsule(ui: &Ui, rect: Rect) {
    ui.painter()
        .rect_filled(rect, rect.height() / 2.0, theme::glass(170));
}

/// A rounded card that groups a menu's rows, as Settings groups its own.
pub(in crate::ui) fn menu_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::panel_card())
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(theme::RADIUS_MD)
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            add(ui);
        });
}

/// A small uppercase section title.
pub(in crate::ui) fn menu_heading(ui: &mut Ui, text: &str) {
    let text = crate::ui::i18n::t(text);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(text.to_uppercase())
                .size(11.0)
                .strong()
                .extra_letter_spacing(0.8)
                .color(theme::muted()),
        );
    });
    ui.add_space(4.0);
}

/// A faint line between groups of rows.
pub(in crate::ui) fn menu_divider(ui: &mut Ui) {
    ui.add_space(4.0);
    let rect = ui.available_rect_before_wrap();
    ui.painter().hline(
        rect.x_range().shrink(8.0),
        rect.top(),
        Stroke::new(1.0, theme::ink(14)),
    );
    ui.add_space(5.0);
}

/// One row in a menu. A choice (no icon) gets a radio mark on the left, filled
/// with the accent when chosen; an action gets its icon in a small tile.
pub(in crate::ui) fn menu_row(
    ui: &mut Ui,
    selected: bool,
    icon: Option<Icon>,
    title: &str,
    detail: &str,
) -> egui::Response {
    let title = crate::ui::i18n::t(title);
    let detail = crate::ui::i18n::t(detail);
    let height = if detail.is_empty() { 36.0 } else { 46.0 };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let response = crate::ui::access::button(response, title);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let chosen =
        ui.ctx()
            .animate_bool_with_time(response.id.with("chosen"), selected, theme::HOVER_SECS);
    if selected {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_SM, ACCENT.gamma_multiply(0.12));
    }
    if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_SM, theme::ink(alpha(14.0 * hover)));
    }
    let mark = pos2(rect.left() + 20.0, rect.center().y);
    if let Some(icon) = icon {
        let icon_tile = Rect::from_center_size(mark, vec2(28.0, 28.0));
        ui.painter()
            .rect_filled(icon_tile, theme::RADIUS_SM, theme::ink(12));
        ui.painter().text(
            mark,
            Align2::CENTER_CENTER,
            icons::icon(icon),
            FontId::proportional(14.0),
            theme::ink(220),
        );
    } else {
        ui.painter().circle_stroke(
            mark,
            7.5,
            Stroke::new(1.5, theme::ink(70).lerp_to_gamma(ACCENT, chosen)),
        );
        if chosen > 0.0 {
            ui.painter().circle_filled(mark, 4.0 * chosen, ACCENT);
        }
    }
    let left = rect.left() + 42.0;
    let max_width = rect.right() - left - 10.0;
    let title_color = if selected {
        theme::ink(255)
    } else {
        theme::ink(225)
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.to_owned(),
        FontId::proportional(14.0),
        title_color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    let title_galley = ui.painter().layout_job(job);
    if detail.is_empty() {
        ui.painter().galley(
            pos2(left, rect.center().y - title_galley.size().y / 2.0),
            title_galley,
            title_color,
        );
    } else {
        ui.painter()
            .galley(pos2(left, rect.top() + 6.0), title_galley, title_color);
        let mut job = egui::text::LayoutJob::simple_singleline(
            detail.to_owned(),
            FontId::proportional(11.5),
            theme::muted(),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
        let detail_galley = ui.painter().layout_job(job);
        ui.painter().galley(
            pos2(left, rect.bottom() - 8.0 - detail_galley.size().y),
            detail_galley,
            theme::muted(),
        );
    }
    response
}

/// A setting with a switch on the right; the whole row flips it. Returns whether
/// it was flipped.
pub(in crate::ui) fn switch_row(ui: &mut Ui, on: bool, title: &str, detail: &str) -> bool {
    let title = crate::ui::i18n::t(title);
    let detail = crate::ui::i18n::t(detail);
    // What it does may take a second line; it is never cut short in the first.
    let max_width = ui.available_width() - 70.0;
    let mut job = egui::text::LayoutJob::simple(
        detail.to_owned(),
        FontId::proportional(11.5),
        theme::muted(),
        max_width,
    );
    job.wrap.max_rows = 2;
    let detail = ui.painter().layout_job(job);
    let more = if detail.rows.len() > 1 {
        detail.size().y / 2.0
    } else {
        0.0
    };
    let size = vec2(ui.available_width(), 46.0 + more);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response =
        access::switch(response, title, on).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, theme::RADIUS_SM, theme::ink(alpha(14.0 * hover)));
    }
    let knob = Rect::from_center_size(pos2(rect.right() - 29.0, rect.center().y), vec2(38.0, 22.0));
    theme::paint_switch(ui, knob, response.id, on);
    let left = rect.left() + 12.0;
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.to_owned(),
        FontId::proportional(14.0),
        theme::text(),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    let title = ui.painter().layout_job(job);
    ui.painter()
        .galley(pos2(left, rect.top() + 6.0), title, theme::text());
    let top = rect.bottom() - 8.0 - detail.size().y;
    ui.painter().galley(pos2(left, top), detail, theme::muted());
    response.clicked()
}

/// A small round button with an icon, for the timing stepper.
pub(in crate::ui) fn mini_button(ui: &mut Ui, icon: Icon, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let response = access::button(response, tip)
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    ui.painter().circle_filled(
        rect.center(),
        15.0,
        theme::ink(alpha(22.0f32.mul_add(hover, 14.0))),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(14.0),
        theme::ink(255),
    );
    response
}

/// A label on the left with its control filling the rest of the row.
pub(super) fn adjust_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(38.0);
        ui.add_space(12.0);
        let (rect, _) = ui.allocate_exact_size(vec2(70.0, 30.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.5),
            theme::ink(225),
        );
        add(ui);
    });
}

/// A timing stepper for an mpv delay property (`sub-delay`, `audio-delay`):
/// earlier, the offset in words, later, and back in sync.
pub(in crate::ui) fn adjust_delay(
    ui: &mut Ui,
    mpv: &Remote,
    property: &str,
    delay: f64,
    what: &str,
) {
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(8.0);
        if mini_button(ui, Icon::Minus, &tf(format!("{what} earlier by 0.1 s"))).clicked() {
            mpv.set_property(property, delay - 0.1);
        }
        let (value, _) = ui.allocate_exact_size(vec2(110.0, 30.0), Sense::hover());
        let color = if delay.abs() < 0.05 {
            theme::text_soft()
        } else {
            theme::ink(255)
        };
        ui.painter().text(
            value.center(),
            Align2::CENTER_CENTER,
            player_menu::delay_label(delay),
            FontId::proportional(13.5),
            color,
        );
        if mini_button(ui, Icon::Plus, &tf(format!("{what} later by 0.1 s"))).clicked() {
            mpv.set_property(property, delay + 0.1);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            if delay.abs() >= 0.05 && mini_button(ui, Icon::RotateCcw, t("Back in sync")).clicked()
            {
                mpv.set_property(property, 0.0);
            }
        });
    });
}

/// The title's subtitle look: position, size, backdrop, outline, colours and
/// ASS styling, saved for every title or this one only.
pub(in crate::ui) fn subtitle_look(
    ui: &mut Ui,
    style: torrent::player::SubtitleStyle,
    own: bool,
    actions: &mut Vec<PlayerAction>,
) {
    let mut changed = style;
    menu_card(ui, |ui| {
        let width = |ui: &Ui| (ui.available_width() - 56.0).max(80.0);
        let slider = |ui: &mut Ui, label: &str, value: &mut u32, range, text: String| {
            adjust_row(ui, label, |ui| {
                ui.spacing_mut().slider_width = width(ui);
                ui.add(egui::Slider::new(value, range).show_value(false));
                ui.label(egui::RichText::new(text).size(12.5).color(theme::muted()));
            });
        };
        let height = 100 - style.position.clamp(50, 100);
        slider(
            ui,
            t("Position"),
            &mut changed.position,
            50..=100,
            if height == 0 {
                t("Low").to_owned()
            } else {
                format!("{height}%")
            },
        );
        slider(
            ui,
            t("Size"),
            &mut changed.size,
            50..=200,
            format!("{}%", style.size),
        );
        slider(
            ui,
            t("Backdrop"),
            &mut changed.background,
            0..=100,
            if style.background == 0 {
                t("Off").to_owned()
            } else {
                format!("{}%", style.background)
            },
        );
        slider(
            ui,
            t("Outline"),
            &mut changed.outline,
            0..=60,
            if style.outline == 0 {
                t("Off").to_owned()
            } else {
                format!("{:.1}", f64::from(style.outline) / 10.0)
            },
        );
        adjust_row(ui, t("Colour"), |ui| {
            if let Some(c) =
                theme::color_swatches(ui, style.color, &torrent::player::SUBTITLE_COLORS)
            {
                changed.color = c;
            }
        });
        adjust_row(ui, t("Edge"), |ui| {
            if let Some(c) =
                theme::color_swatches(ui, style.outline_color, &torrent::player::OUTLINE_COLORS)
            {
                changed.outline_color = c;
            }
        });
        menu_divider(ui);
        if switch_row(
            ui,
            style.native_ass,
            t("Keep styled subtitles' look"),
            t("Anime .ass fonts, colours and signs"),
        ) {
            changed.native_ass = !style.native_ass;
        }
        if switch_row(
            ui,
            own,
            t("Only for this title"),
            if own {
                t("Other titles keep the default look")
            } else {
                t("Changes apply to every title")
            },
        ) {
            actions.push(PlayerAction::SetSubtitleStyle {
                style: (!own).then_some(style),
                own: true,
            });
        }
    });
    if changed != style {
        actions.push(PlayerAction::SetSubtitleStyle {
            style: Some(changed),
            own,
        });
    }
}

/// One audio or subtitle track as mpv lists it.
pub(super) struct Track {
    pub(super) id: i64,
    pub(super) title: String,
    pub(super) lang: String,
    pub(super) codec: String,
    pub(super) external: bool,
    pub(super) selected: bool,
}

/// The tracks of one `kind`, marked selected when `property` (`aid`, `sid` or
/// `secondary-sid`) shows them.
pub(super) fn tracks(
    state: &torrent::player::PlayerState,
    kind: &str,
    property: &str,
) -> Vec<Track> {
    let want = match kind {
        "audio" => torrent::player::TrackKind::Audio,
        "sub" => torrent::player::TrackKind::Subtitle,
        _ => return Vec::new(),
    };
    let showing = match property {
        "aid" => state.aid,
        "sid" => state.sid,
        "secondary-sid" => state.secondary_sid,
        _ => None,
    };
    state
        .tracks
        .iter()
        .filter(|t| t.kind == want)
        .map(|t| Track {
            id: t.id,
            title: t.title.clone(),
            lang: t.lang.clone(),
            codec: t.codec.clone(),
            external: t.external,
            selected: showing == Some(t.id),
        })
        .collect()
}

/// The name of the track `property` shows, if any.
pub(in crate::ui) fn showing_track(
    state: &torrent::player::PlayerState,
    kind: &str,
    property: &str,
) -> Option<String> {
    tracks(state, kind, property)
        .iter()
        .find(|t| t.selected)
        .map(|t| track_text(t).0)
}

/// The tracks of one kind (`sub` or `audio`) that `property` (`aid`, `sid` or
/// `secondary-sid`) picks from, with Off for subtitles.
pub(in crate::ui) fn track_menu(
    ui: &mut Ui,
    mpv: &Remote,
    state: &torrent::player::PlayerState,
    kind: &str,
    property: &str,
) {
    menu_card(ui, |ui| {
        let list = tracks(state, kind, property);
        if kind == "sub"
            && menu_row(ui, !list.iter().any(|t| t.selected), None, t("Off"), "").clicked()
        {
            mpv.set_property(property, "no");
        }
        if list.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(40.0);
                ui.label(
                    egui::RichText::new(if kind == "sub" {
                        t("None in this video yet")
                    } else {
                        t("No audio tracks")
                    })
                    .size(12.5)
                    .color(theme::muted()),
                );
            });
        }
        let texts: Vec<(String, String)> = list.iter().map(track_text).collect();
        for (track, (title, detail)) in list.iter().zip(&texts) {
            // Two tracks that would read the same get their number, so they can be told apart.
            let twin = texts
                .iter()
                .filter(|t| t.0 == *title && t.1 == *detail)
                .count()
                > 1;
            let detail = if twin {
                format!("{detail} · #{}", track.id)
            } else {
                detail.clone()
            };
            if menu_row(ui, track.selected, None, title, &detail).clicked() {
                mpv.set_property(property, track.id);
            }
        }
    });
}

/// A track's name (its language, else its title) and a detail line: the rest of the
/// title (such as "SDH"), the kind of track, and whether it came from a file.
pub(super) fn track_text(track: &Track) -> (String, String) {
    let language = language_name(&track.lang);
    // Loaded files are often titled after their extension; that says nothing.
    let title = Some(track.title.trim()).filter(|t| {
        !t.is_empty() && !["sub", "srt", "idx"].contains(&t.to_ascii_lowercase().as_str())
    });
    let mut detail = Vec::new();
    let name = match (language, title) {
        (Some(language), Some(title)) if !title.eq_ignore_ascii_case(language) => {
            detail.push(title.to_owned());
            language.to_owned()
        }
        (Some(language), _) => language.to_owned(),
        (None, Some(title)) => title.to_owned(),
        (None, None) if !track.lang.is_empty() => track.lang.clone(),
        (None, None) if track.external => t("Loaded subtitles").to_owned(),
        (None, None) => {
            detail.push(tf(format!("Track {}", track.id)));
            t("Unknown language").to_owned()
        }
    };
    if let Some(kind) = codec_name(&track.codec) {
        detail.push(kind);
    }
    if track.external {
        detail.push(t("From file").to_owned());
    }
    (name, detail.join(" · "))
}

/// A readable name for a track's codec.
pub(super) fn codec_name(codec: &str) -> Option<String> {
    let name = match codec.to_ascii_lowercase().as_str() {
        "" => return None,
        "subrip" | "srt" | "webvtt" | "mov_text" | "text" => t("Text"),
        "ass" | "ssa" => t("Styled text"),
        "dvd_subtitle" | "dvdsub" | "vobsub" => t("Image · DVD"),
        "hdmv_pgs_subtitle" | "pgs" | "pgssub" => t("Image · Blu-ray"),
        "ac3" => "Dolby Digital",
        "eac3" => "Dolby Digital Plus",
        "truehd" => "Dolby TrueHD",
        "dts" => "DTS",
        other => return Some(other.to_uppercase()),
    };
    Some(name.to_owned())
}

/// English names for common ISO 639 codes (two- or three-letter).
pub(super) fn language_name(code: &str) -> Option<&'static str> {
    let name = match code.to_ascii_lowercase().as_str() {
        "en" | "eng" => t("English"),
        "es" | "spa" => t("Spanish"),
        "fr" | "fre" | "fra" => t("French"),
        "de" | "ger" | "deu" => t("German"),
        "it" | "ita" => t("Italian"),
        "pt" | "por" => t("Portuguese"),
        "pb" => t("Portuguese (Brazil)"),
        "ru" | "rus" => t("Russian"),
        "ja" | "jpn" => t("Japanese"),
        "ko" | "kor" => t("Korean"),
        "zh" | "chi" | "zho" => t("Chinese"),
        "ar" | "ara" => t("Arabic"),
        "hi" | "hin" => t("Hindi"),
        "ne" | "nep" => t("Nepali"),
        "nl" | "dut" | "nld" => t("Dutch"),
        "sv" | "swe" => t("Swedish"),
        "no" | "nor" => t("Norwegian"),
        "da" | "dan" => t("Danish"),
        "fi" | "fin" => t("Finnish"),
        "pl" | "pol" => t("Polish"),
        "tr" | "tur" => t("Turkish"),
        "el" | "gre" | "ell" => t("Greek"),
        "he" | "heb" => t("Hebrew"),
        "cs" | "cze" | "ces" => t("Czech"),
        "hu" | "hun" => t("Hungarian"),
        "ro" | "rum" | "ron" => t("Romanian"),
        "uk" | "ukr" => t("Ukrainian"),
        "id" | "ind" => t("Indonesian"),
        "th" | "tha" => t("Thai"),
        "vi" | "vie" => t("Vietnamese"),
        "bn" | "ben" => t("Bengali"),
        "ta" | "tam" => t("Tamil"),
        _ => return None,
    };
    Some(name)
}
