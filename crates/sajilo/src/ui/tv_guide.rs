//! The Live TV guide: channels down the side, the day across, and a line at now.

use crate::ui::i18n::{t, tf};
use eframe::egui::{
    self, Align2, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use torrent::controller::{Command, Snapshot, TvChannelView};
use torrent::iptv::epg::Programme;

use super::Action;
use super::access;
use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

const ROW: f32 = 62.0;
const GAP: f32 = 6.0;
const HEAD: f32 = 30.0;
/// Width of the channel names.
const NAMES: f32 = 190.0;
/// Width of an hour.
const HOUR: f32 = 260.0;
const HALF_HOUR: u64 = 1800;
/// Hours that can be looked at, from the half hour before now.
const HOURS: u8 = 30;

/// The stretch of time on screen.
#[derive(Clone, Copy)]
struct Window {
    /// Unix time at the left edge of the whole guide.
    from: u64,
    /// Points it is scrolled by.
    scrolled: f32,
    /// Where times are drawn.
    area: Rect,
}

impl Window {
    fn x(&self, at: u64) -> f32 {
        self.area.left() + points(self.from, at) - self.scrolled
    }
}

/// Points between two times, which are at most days apart.
fn points(from: u64, at: u64) -> f32 {
    let secs = i32::try_from(at.cast_signed() - from.cast_signed()).unwrap_or(i32::MAX);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a few days of seconds in points"
    )]
    let hours = (f64::from(secs) / 3600.0) as f32;
    hours * HOUR
}

/// The half hour before the one `now` is in.
const fn first_half_hour(now: u64) -> u64 {
    (now - now % HALF_HOUR).saturating_sub(HALF_HOUR)
}

pub fn clock(at: u64) -> String {
    i64::try_from(at)
        .ok()
        .and_then(torrent::calendar::local_time)
        .map_or_else(String::new, |(_, time)| time)
}

/// How much of `programme` has passed, 0 to 1.
pub fn passed(programme: &Programme, now: u64) -> f32 {
    theme::ratio(
        now.saturating_sub(programme.start),
        programme.stop.saturating_sub(programme.start),
    )
    .min(1.0)
}

/// Shows the guide for `channels` (places in the channel list) that it knows
/// something about.
pub fn show(ui: &mut Ui, snap: &Snapshot, channels: &[usize], actions: &mut Vec<Action>) {
    let now = torrent::library::now_secs();
    let rows: Vec<&TvChannelView> = channels
        .iter()
        .filter_map(|i| snap.tv.channels.get(*i))
        .filter(|c| snap.guide.channels.contains_key(&c.id))
        .collect();
    if rows.is_empty() {
        nothing(ui, snap, actions);
        return;
    }
    let from = first_half_hour(now);
    let id = ui.scope_id().with("tv-guide-scrolled");
    let full = ui.available_rect_before_wrap();
    let area = Rect::from_min_max(
        pos2(full.left() + MARGIN + NAMES, full.top()),
        pos2(full.right() - MARGIN, full.bottom()),
    );
    let most = f32::from(HOURS).mul_add(HOUR, -area.width()).max(0.0);
    let mut scrolled = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    if ui.rect_contains_pointer(full) {
        // Sideways only: up and down moves through the channels.
        scrolled -= ui.input(|i| i.smooth_scroll_delta().x);
    }
    scrolled += buttons(ui, full);
    scrolled = scrolled.clamp(0.0, most);
    ui.data_mut(|d| d.insert_temp(id, scrolled));
    let window = Window {
        from,
        scrolled,
        area,
    };
    times(ui, &window);
    egui::ScrollArea::vertical()
        .id_salt("tv-guide-rows")
        .auto_shrink([false, false])
        .show_rows(
            ui,
            ROW + GAP - ui.spacing().item_spacing.y,
            rows.len(),
            |ui, range| {
                for channel in &rows[range] {
                    let (row, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                    name_cell(ui, channel, row, actions);
                    let programmes = snap
                        .guide
                        .channels
                        .get(&channel.id)
                        .map_or(&[][..], Vec::as_slice);
                    for programme in programmes {
                        block(ui, channel, programme, row, &window, now, actions);
                    }
                    ui.add_space(GAP - ui.spacing().item_spacing.y);
                }
            },
        );
    let x = window.x(now);
    ui.painter()
        .with_clip_rect(window.area.intersect(ui.clip_rect()))
        .line_segment(
            [
                pos2(x, window.area.top() + HEAD),
                pos2(x, window.area.bottom()),
            ],
            Stroke::new(2.0, ACCENT),
        );
    // On time to the half minute.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(30));
}

/// Earlier, Now and Later. Returns how far to scroll.
fn buttons(ui: &mut Ui, full: Rect) -> f32 {
    let at = Rect::from_min_size(pos2(full.left() + MARGIN, full.top()), vec2(NAMES, HEAD));
    let mut by = 0.0;
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(at)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    ui.spacing_mut().item_spacing.x = 6.0;
    let mut small = |icon: Icon, tip: &str| {
        let button = theme::Btn::new(&icons::icon(icon), theme::Kind::Chip)
            .size(theme::Size::Small)
            .min_width(30.0)
            .show(&mut ui)
            .on_hover_text(tip);
        access::button(button, tip).clicked()
    };
    if small(Icon::ChevronLeft, t("Earlier")) {
        by = HOUR.mul_add(-2.0, by);
    }
    if small(Icon::Clock, t("Back to now")) {
        by = f32::NEG_INFINITY;
    }
    if small(Icon::ChevronRight, t("Later")) {
        by = HOUR.mul_add(2.0, by);
    }
    by
}

/// The half hours along the top.
fn times(ui: &mut Ui, window: &Window) {
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD), Sense::hover());
    let painter = ui.painter().with_clip_rect(window.area);
    for half in 0..u64::from(HOURS) * 2 {
        let at = window.from + half * HALF_HOUR;
        let x = window.x(at);
        if x < window.area.left() - 80.0 || x > window.area.right() {
            continue;
        }
        painter.text(
            pos2(x + 4.0, head.center().y),
            Align2::LEFT_CENTER,
            clock(at),
            FontId::proportional(12.0),
            theme::muted(),
        );
    }
}

fn name_cell(ui: &mut Ui, channel: &TvChannelView, row: Rect, actions: &mut Vec<Action>) {
    let cell = Rect::from_min_size(pos2(row.left() + MARGIN, row.top()), vec2(NAMES - GAP, ROW));
    let response = access::button(
        ui.interact(
            cell,
            ui.scope_id().with(("tv-guide-name", &channel.id)),
            Sense::click(),
        ),
        &tf(format!("Watch {}", channel.name)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if response.hovered() {
        theme::surface_hover()
    } else {
        theme::surface()
    };
    ui.painter().rect_filled(cell, theme::RADIUS_SM, fill);
    let logo = Rect::from_min_size(cell.min + vec2(10.0, 13.0), vec2(36.0, 36.0));
    if let Some(url) = channel.logo.as_deref().filter(|u| !u.is_empty()) {
        theme::paint_logo(ui, url, logo);
    } else {
        ui.painter().text(
            logo.center(),
            Align2::CENTER_CENTER,
            icons::icon(Icon::Tv),
            FontId::proportional(18.0),
            theme::muted(),
        );
    }
    let text = Rect::from_min_max(
        pos2(logo.right() + 10.0, cell.top()),
        cell.max - vec2(8.0, 0.0),
    );
    label(ui, text, &channel.name, 13.5, theme::text());
    if response.clicked() {
        actions.push(Action::Send(Command::PlayChannel(channel.id.clone())));
    }
}

/// One line of text in the middle of `rect`, cut short when it doesn't fit.
fn label(ui: &mut Ui, rect: Rect, text: &str, size: f32, color: egui::Color32) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.add(
        egui::Label::new(RichText::new(text).size(size).color(color))
            .truncate()
            .selectable(false),
    );
}

fn block(
    ui: &mut Ui,
    channel: &TvChannelView,
    programme: &Programme,
    row: Rect,
    window: &Window,
    now: u64,
    actions: &mut Vec<Action>,
) {
    let whole = Rect::from_min_max(
        pos2(window.x(programme.start) + 1.5, row.top()),
        pos2(window.x(programme.stop) - 1.5, row.bottom()),
    );
    // The part on screen, so the name of a long film stays in view.
    let shown = whole.intersect(Rect::from_x_y_ranges(window.area.x_range(), row.y_range()));
    if shown.width() < 3.0 {
        return;
    }
    let on = programme.start <= now && now < programme.stop;
    let response = access::button(
        ui.interact(
            shown,
            ui.scope_id()
                .with(("tv-guide", &channel.id, programme.start)),
            Sense::click(),
        ),
        &tf(format!(
            "{}, {} on {}",
            programme.title,
            clock(programme.start),
            channel.name
        )),
    );
    let fill = match (response.hovered(), on) {
        (true, _) => theme::surface_hover(),
        (false, true) => theme::surface_highest(),
        (false, false) => theme::surface(),
    };
    ui.painter().rect_filled(shown, theme::RADIUS_SM, fill);
    if on {
        ui.painter().rect_stroke(
            shown,
            theme::RADIUS_SM,
            Stroke::new(1.0, theme::border()),
            StrokeKind::Inside,
        );
    }
    let inner = shown.shrink2(vec2(10.0, 9.0));
    if inner.width() > 24.0 {
        let ink = if programme.stop <= now {
            theme::muted()
        } else {
            theme::text()
        };
        let (top, bottom) = inner.split_top_bottom_at_fraction(0.55);
        label(ui, top, &programme.title, 13.5, ink);
        label(ui, bottom, &clock(programme.start), 11.5, theme::muted());
    }
    if response.clicked() && on {
        actions.push(Action::Send(Command::PlayChannel(channel.id.clone())));
    }
    let response = if on {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.on_hover_ui(|ui| about(ui, programme, on));
}

/// What a programme is, for the card at the pointer.
fn about(ui: &mut Ui, programme: &Programme, on: bool) {
    ui.set_max_width(320.0);
    ui.label(RichText::new(&programme.title).size(15.0).strong());
    if !programme.episode.is_empty() {
        ui.label(RichText::new(&programme.episode).size(13.0));
    }
    ui.label(
        RichText::new(format!(
            "{} to {}{}",
            clock(programme.start),
            clock(programme.stop),
            if on { " · on now" } else { "" }
        ))
        .size(12.0)
        .color(theme::muted()),
    );
    if !programme.about.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(&programme.about).size(13.0));
    }
}

fn nothing(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(480.0);
        ui.label(icons::sized(Icon::Calendar, 40.0).color(theme::muted()));
        ui.add_space(12.0);
        let (title, text) = if snap.guide.channels.is_empty() {
            (
                t("No TV guide yet"),
                t("Many playlists bring their own guide. If yours doesn't, add the address of an XMLTV guide in Settings."),
            )
        } else {
            (
                t("Nothing in the guide for these channels"),
                t("Try another country or category, or clear the search."),
            )
        };
        ui.label(RichText::new(title).size(20.0).strong());
        ui.add_space(6.0);
        ui.label(RichText::new(text).size(14.0).color(theme::muted()));
        if snap.guide.channels.is_empty() {
            ui.add_space(16.0);
            if theme::primary_button(ui, t("Add a guide")).clicked() {
                actions.push(Action::OpenSettings("guide".to_owned()));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_line_up() {
        let from = first_half_hour(1_767_292_500);
        assert_eq!(from % HALF_HOUR, 0);
        assert_eq!(from, 1_767_290_400);
        assert!((points(from, from + 3600) - HOUR).abs() < 0.01);
        assert!((points(from + 3600, from) + HOUR).abs() < 0.01);
    }

    #[test]
    fn a_programme_passes() {
        let programme = Programme {
            start: 100,
            stop: 200,
            ..Programme::default()
        };
        assert!(passed(&programme, 50) < 0.01);
        assert!((passed(&programme, 150) - 0.5).abs() < 0.01);
        assert!((passed(&programme, 900) - 1.0).abs() < 0.01);
    }
}
