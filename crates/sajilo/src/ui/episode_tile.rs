//! Episodes as a grid of large stills, the way streaming apps show them: the
//! picture with progress and marks, then the number and name, details, and two
//! lines of synopsis. Shared by the title page and the library page.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, MARGIN};

/// Narrowest a tile gets before the grid drops a column.
const MIN_WIDTH: f32 = 290.0;
/// Room under a tile's still for its name, details and synopsis.
const TEXT_HEIGHT: f32 = 104.0;
/// Space between tiles.
const GAP: f32 = 18.0;
const RADIUS: u8 = 10;

/// One episode as a tile shows it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent marks a tile draws"
)]
pub struct Tile<'a> {
    /// The episode's still, when there is one.
    pub still: Option<String>,
    /// The show's own artwork, for episodes without a still.
    pub artwork: Option<&'a str>,
    /// The show's name, for placeholder colours.
    pub show: &'a str,
    pub number: Option<u32>,
    pub name: String,
    /// Runtime, air date or position, joined with dots.
    pub details: Vec<String>,
    /// A coloured note after the details, such as `Downloaded`.
    pub state: Option<(String, Color32)>,
    pub overview: Option<&'a str>,
    /// How far into it the viewer is, 0–1; 0 shows no bar.
    pub progress: f32,
    pub watched: bool,
    pub playing: bool,
    pub up_next: bool,
    /// Its streams are listed on the page.
    pub selected: bool,
    /// Its file can be deleted from disk now.
    pub can_delete: bool,
    pub tip: Option<&'a str>,
    /// Blur/dim unwatched still and hide synopsis until revealed.
    pub spoiler_hidden: bool,
}

/// What a click on a tile asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Clicked {
    Nothing,
    Play,
    /// Right-click: the other ways to watch it.
    Streams,
    ToggleWatched,
    Delete,
}

/// Lays `items` out in rows at the page margin, as many columns as fit, and
/// draws each with `draw`, which gets the tile width.
pub fn grid<T>(ui: &mut Ui, items: &[T], mut draw: impl FnMut(&mut Ui, &T, f32)) {
    let full = 2.0f32.mul_add(-MARGIN, ui.available_width()).max(MIN_WIDTH);
    let columns = ((full + GAP) / (MIN_WIDTH + GAP)).floor().clamp(1.0, 6.0);
    let width = (columns - 1.0).mul_add(-GAP, full) / columns;
    let height = width * 9.0 / 16.0 + TEXT_HEIGHT;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "1 to 6 columns"
    )]
    let columns = columns as usize;
    for (row, chunk) in items.chunks(columns).enumerate() {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        if !ui.is_rect_visible(rect.expand2(vec2(0.0, height))) {
            ui.add_space(GAP);
            continue;
        }
        for (column, item) in chunk.iter().enumerate() {
            #[expect(clippy::cast_precision_loss, reason = "a few columns")]
            let left = (column as f32).mul_add(width + GAP, rect.left() + MARGIN);
            let cell = Rect::from_min_size(pos2(left, rect.top()), vec2(width, height));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(cell).id_salt((
                "episode-tile",
                row,
                column,
            )));
            draw(&mut child, item, width);
        }
        ui.add_space(GAP);
    }
}

/// Lays `items` out as full-width horizontal episode rows at the page margin.
pub fn list<T>(ui: &mut Ui, items: &[T], mut draw: impl FnMut(&mut Ui, &T, f32)) {
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).max(MIN_WIDTH);
    for (index, item) in items.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.push_id(("episode-row", index), |ui| draw(ui, item, width));
        });
        if index + 1 < items.len() {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().line_segment(
                [
                    pos2(line.left() + MARGIN, line.center().y),
                    pos2(line.right() - MARGIN, line.center().y),
                ],
                Stroke::new(1.0, theme::border().gamma_multiply(0.6)),
            );
        }
    }
}

/// Draws one episode as a horizontal list row `width` wide.
pub fn show_row(ui: &mut Ui, tile: &Tile<'_>, width: f32) -> Clicked {
    const ROW_HEIGHT: f32 = 122.0;
    const THUMB_W: f32 = 176.0;
    const THUMB_H: f32 = 99.0;

    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    let mut response = super::access::button(response, &tile_name(tile))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(tip) = tile.tip {
        response = response.on_hover_text(tip);
    }
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let from = theme::mark(ui);
    let painter = ui.painter();
    let active = tile.up_next || tile.playing || tile.selected;
    if active {
        painter.rect_filled(
            rect,
            theme::RADIUS_SM,
            theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
        );
    } else if hover > 0.0 {
        painter.rect_filled(
            rect,
            theme::RADIUS_SM,
            theme::surface().gamma_multiply(hover),
        );
    }

    let num_x = rect.left() + 20.0;
    if let Some(n) = tile.number {
        painter.text(
            pos2(num_x, rect.center().y),
            egui::Align2::CENTER_CENTER,
            n.to_string(),
            FontId::monospace(12.5),
            if tile.up_next || tile.playing {
                ACCENT
            } else {
                theme::muted()
            },
        );
    }

    let thumb = Rect::from_min_size(
        pos2(rect.left() + 44.0, rect.center().y - THUMB_H / 2.0),
        vec2(THUMB_W, THUMB_H),
    );
    if let Some(url) = tile.still.as_deref().or(tile.artwork) {
        theme::paint_cover(ui, url, thumb, 16.0 / 9.0, 8);
    } else {
        let (top, bottom) = theme::title_colors(tile.show);
        painter.rect_filled(thumb, theme::RADIUS_SM, bottom);
        theme::vertical_gradient(ui, thumb.shrink2(vec2(0.0, 8.0)), top, bottom);
    }
    let dim = if tile.spoiler_hidden {
        0.78
    } else if tile.watched && !tile.playing {
        0.35
    } else {
        0.10
    };
    painter.rect_filled(
        thumb,
        theme::RADIUS_SM,
        Color32::BLACK.gamma_multiply((dim - 0.10f32).mul_add(-hover, dim)),
    );
    if tile.spoiler_hidden && !tile.up_next && !tile.playing && hover <= 0.0 {
        draw_hidden_thumb_overlay(painter, thumb);
    }

    if tile.up_next || tile.playing {
        let center = thumb.center();
        painter.circle_filled(center, 17.0, ACCENT);
        painter.text(
            center + vec2(1.5, 0.0),
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::Play),
            FontId::proportional(15.0),
            Color32::WHITE,
        );
    } else if hover > 0.0 {
        let center = thumb.center();
        painter.circle_filled(center, 18.0, Color32::BLACK.gamma_multiply(0.55 * hover));
        painter.text(
            center + vec2(1.5, 0.0),
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::Play),
            FontId::proportional(15.0),
            Color32::WHITE.gamma_multiply(hover),
        );
    }

    let fill_frac = if tile.watched {
        1.0
    } else {
        tile.progress.clamp(0.0, 1.0)
    };
    if fill_frac > 0.0 {
        let bar = Rect::from_min_max(
            pos2(thumb.left(), thumb.bottom() - 3.5),
            pos2(thumb.right(), thumb.bottom()),
        );
        painter.rect_filled(bar, 0, Color32::from_white_alpha(45));
        painter.rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * fill_frac, bar.height())),
            0,
            ACCENT,
        );
    }

    let text_left = thumb.right() + 20.0;
    let text_right = rect.right() - 16.0;
    let text_width = (text_right - text_left).max(120.0);

    // Right-aligned metadata first so we know how much space the title has.
    let mut meta_parts = tile.details.clone();
    if let Some((state_text, _)) = &tile.state {
        meta_parts.push(state_text.clone());
    }
    let meta_str = meta_parts.join("  ·  ");
    let meta_color = if tile.up_next || tile.playing {
        ACCENT
    } else {
        theme::muted()
    };
    let meta_galley = painter.layout_no_wrap(meta_str, FontId::monospace(12.0), meta_color);
    let meta_w = meta_galley.size().x;
    let title_y = thumb.top() + 22.0;
    painter.galley(
        pos2(text_right - meta_w, title_y + 2.0),
        meta_galley,
        meta_color,
    );

    let title_max_w = (text_width - meta_w - 16.0).max(80.0);
    let mut title_job = egui::text::LayoutJob::simple(
        tile.name.clone(),
        FontId::proportional(15.0),
        theme::text(),
        title_max_w,
    );
    title_job.wrap.max_rows = 1;
    let title_galley = painter.layout_job(title_job);
    let title_w = title_galley.size().x;
    painter.galley(pos2(text_left, title_y), title_galley, theme::text());

    let row_tag = if tile.playing {
        Some(t("PLAYING"))
    } else if tile.progress > 0.0 && !tile.watched {
        Some("WATCHING")
    } else if tile.up_next {
        Some("UP NEXT")
    } else {
        None
    };
    if let Some(tag) = row_tag {
        theme::badge(
            ui,
            pos2(text_left + title_w + 10.0, title_y - 1.0),
            tag,
            ACCENT,
        );
    }

    if let Some(overview) = tile.overview.filter(|o| !o.is_empty()) {
        draw_synopsis(
            ui,
            tile,
            overview,
            pos2(text_left, title_y + 26.0),
            text_width.min(680.0),
            theme::muted(),
        );
    }

    theme::sink(ui, from, &response);
    if hover > 0.0 {
        let spot = |x: f32| Rect::from_center_size(pos2(x, thumb.top() + 18.0), vec2(26.0, 26.0));
        let tip = if tile.watched {
            t("Mark as not watched")
        } else {
            t("Mark as watched")
        };
        let right = thumb.right() - 18.0;
        if round_toggle(ui, spot(right), Icon::Check, tile.watched, tip).clicked() {
            return Clicked::ToggleWatched;
        }
        if tile.can_delete
            && round_toggle(
                ui,
                spot(right - 32.0),
                Icon::Trash2,
                false,
                t("Delete this file now"),
            )
            .clicked()
        {
            return Clicked::Delete;
        }
    }

    if response.clicked() {
        Clicked::Play
    } else if response.secondary_clicked() {
        Clicked::Streams
    } else {
        Clicked::Nothing
    }
}

/// What a screen reader says for an episode: "Episode 3, The Long Night, 52 min".
fn tile_name(tile: &Tile<'_>) -> String {
    let mut parts = Vec::new();
    if let Some(n) = tile.number {
        parts.push(tf(format!("Episode {n}")));
    }
    parts.push(tile.name.clone());
    parts.extend(tile.details.iter().cloned());
    if let Some((state, _)) = &tile.state {
        parts.push(state.clone());
    }
    parts.join(", ")
}

/// Draws one tile `width` wide and says what was clicked.
pub fn show(ui: &mut Ui, tile: &Tile<'_>, width: f32) -> Clicked {
    let still_height = width * 9.0 / 16.0;
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, still_height + TEXT_HEIGHT), Sense::click());
    let response = super::access::button(response, &tile_name(tile));
    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(tip) = tile.tip {
        response = response.on_hover_text(tip);
    }
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let thumb = Rect::from_min_size(rect.min, vec2(width, still_height));
    let from = theme::mark(ui);
    let painter = ui.painter();

    if let Some(url) = tile.still.as_deref().or(tile.artwork) {
        theme::paint_cover(ui, url, thumb, 16.0 / 9.0, RADIUS);
    } else {
        let (top, bottom) = theme::title_colors(tile.show);
        painter.rect_filled(thumb, RADIUS, bottom);
        theme::vertical_gradient(ui, thumb.shrink2(vec2(0.0, f32::from(RADIUS))), top, bottom);
    }
    // Watched ones step back; hovering lifts the picture.
    let dim = if tile.spoiler_hidden {
        0.80
    } else if tile.watched && !tile.playing {
        0.4
    } else {
        0.12
    };
    painter.rect_filled(
        thumb,
        RADIUS,
        Color32::BLACK.gamma_multiply((dim - 0.12f32).mul_add(-hover, dim)),
    );
    if tile.spoiler_hidden && !tile.playing && hover <= 0.0 {
        draw_hidden_thumb_overlay(painter, thumb);
    }
    let ring = if tile.playing || tile.selected {
        Some((ACCENT, 2.0))
    } else if hover > 0.0 {
        Some((Color32::WHITE.gamma_multiply(0.5 * hover), 1.5))
    } else {
        None
    };
    if let Some((color, stroke)) = ring {
        painter.rect_stroke(
            thumb,
            RADIUS,
            Stroke::new(stroke, color),
            egui::StrokeKind::Inside,
        );
    }

    // A tag for the playing, in-progress, or next episode; a check for watched ones.
    let tag = if tile.playing {
        Some((t("Playing"), ACCENT))
    } else if tile.progress > 0.0 && !tile.watched {
        Some((t("Watching"), ACCENT))
    } else if tile.up_next {
        Some((t("Up next"), Color32::from_black_alpha(190)))
    } else {
        None
    };
    if let Some((text, fill)) = tag {
        theme::badge(ui, thumb.min + vec2(10.0, 10.0), text, fill);
    }
    if tile.watched && hover < 0.5 {
        let center = pos2(thumb.right() - 20.0, thumb.top() + 20.0);
        painter.circle_filled(center, 11.0, theme::GOOD_DEEP);
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::Check),
            FontId::proportional(13.0),
            Color32::WHITE,
        );
    }
    if hover > 0.0 && !tile.playing {
        let center = thumb.center();
        painter.circle_filled(center, 24.0, Color32::BLACK.gamma_multiply(0.55 * hover));
        painter.circle_stroke(
            center,
            24.0,
            Stroke::new(1.5, Color32::WHITE.gamma_multiply(0.8 * hover)),
        );
        painter.text(
            center + vec2(2.0, 0.0),
            egui::Align2::CENTER_CENTER,
            icons::icon(Icon::Play),
            FontId::proportional(20.0),
            Color32::WHITE.gamma_multiply(hover),
        );
    }
    if tile.progress > 0.0 && !tile.watched {
        let line = Rect::from_min_max(
            pos2(thumb.left() + 10.0, thumb.bottom() - 9.0),
            pos2(thumb.right() - 10.0, thumb.bottom() - 5.0),
        );
        painter.rect_filled(line, 2, Color32::from_white_alpha(60));
        painter.rect_filled(
            Rect::from_min_size(
                line.min,
                vec2(line.width() * tile.progress.min(1.0), line.height()),
            ),
            2,
            ACCENT,
        );
    }

    // Number and name.
    let mut job = egui::text::LayoutJob::default();
    if let Some(n) = tile.number {
        job.append(
            &format!("{n}.  "),
            0.0,
            egui::TextFormat::simple(FontId::proportional(15.5), theme::muted()),
        );
    }
    job.append(
        &tile.name,
        0.0,
        egui::TextFormat::simple(FontId::proportional(15.5), theme::text()),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let top = thumb.bottom() + 12.0;
    painter.galley(
        pos2(rect.left(), top),
        painter.layout_job(job),
        theme::text(),
    );

    // Details, then the state in its colour.
    let mut job = egui::text::LayoutJob::default();
    let muted = egui::TextFormat::simple(FontId::proportional(12.5), theme::muted());
    job.append(&tile.details.join("  ·  "), 0.0, muted.clone());
    if let Some((text, color)) = &tile.state {
        if !tile.details.is_empty() {
            job.append("  ·  ", 0.0, muted);
        }
        job.append(
            text,
            0.0,
            egui::TextFormat::simple(FontId::proportional(12.5), *color),
        );
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.galley(
        pos2(rect.left(), top + 24.0),
        painter.layout_job(job),
        theme::muted(),
    );

    if let Some(overview) = tile.overview.filter(|o| !o.is_empty()) {
        draw_synopsis(
            ui,
            tile,
            overview,
            pos2(rect.left(), top + 46.0),
            width,
            theme::text_soft().gamma_multiply(0.85),
        );
    }

    theme::sink(ui, from, &response);
    // Quick actions on the still while hovered. Added after the tile, so they
    // take clicks first.
    if hover > 0.0 {
        let spot = |x: f32| Rect::from_center_size(pos2(x, thumb.top() + 24.0), vec2(32.0, 32.0));
        let tip = if tile.watched {
            t("Mark as not watched")
        } else {
            t("Mark as watched")
        };
        let right = thumb.right() - 24.0;
        if round_toggle(ui, spot(right), Icon::Check, tile.watched, tip).clicked() {
            return Clicked::ToggleWatched;
        }
        if tile.can_delete
            && round_toggle(
                ui,
                spot(right - 40.0),
                Icon::Trash2,
                false,
                t("Delete this file now"),
            )
            .clicked()
        {
            return Clicked::Delete;
        }
    }
    if response.clicked() {
        Clicked::Play
    } else if response.secondary_clicked() {
        Clicked::Streams
    } else {
        Clicked::Nothing
    }
}

fn draw_hidden_thumb_overlay(painter: &egui::Painter, thumb: Rect) {
    let text = t("Hidden until you watch");
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        FontId::proportional(11.5),
        theme::text_soft(),
    );
    let pad = vec2(14.0, 8.0);
    let pill = Rect::from_center_size(thumb.center(), galley.size() + pad);
    painter.rect_filled(pill, 99, Color32::from_black_alpha(190));
    painter.galley(
        pill.center() - galley.size() / 2.0,
        galley,
        theme::text_soft(),
    );
}

fn draw_synopsis(
    ui: &Ui,
    tile: &Tile<'_>,
    overview: &str,
    pos: egui::Pos2,
    width: f32,
    color: Color32,
) {
    let reveal_id = ui
        .scope_id()
        .with(("spoiler-reveal", tile.show, tile.number, &tile.name));
    let revealed =
        !tile.spoiler_hidden || ui.data(|d| d.get_temp::<bool>(reveal_id).unwrap_or(false));
    if revealed {
        let mut job = egui::text::LayoutJob::simple(
            overview.to_owned(),
            FontId::proportional(13.0),
            color,
            width,
        );
        job.wrap.max_rows = 2;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(pos, galley, color);
    } else {
        let label_rect = Rect::from_min_size(pos, vec2(width.min(200.0), 22.0));
        let resp = ui.interact(label_rect, reveal_id, Sense::click());
        let text_color = if resp.hovered() {
            theme::text()
        } else {
            theme::muted()
        };
        ui.painter().text(
            pos,
            egui::Align2::LEFT_TOP,
            t("Synopsis hidden · Click to show"),
            FontId::proportional(12.5),
            text_color,
        );
        if resp.clicked() {
            ui.data_mut(|d| d.insert_temp(reveal_id, true));
        }
    }
}

/// A small round icon button; `on` fills it with the accent colour.
pub fn round_toggle(ui: &Ui, rect: Rect, icon: Icon, on: bool, tip: &str) -> egui::Response {
    let response = ui
        .interact(
            rect,
            ui.scope_id()
                .with((tip, rect.min.x.to_bits(), rect.min.y.to_bits())),
            Sense::click(),
        )
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = super::access::name(response, egui::Role::Button, tip);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    let fill = if on {
        theme::good().gamma_multiply(0.15f32.mul_add(hover, 0.85))
    } else {
        Color32::BLACK.gamma_multiply(0.15f32.mul_add(hover, 0.55))
    };
    let from = theme::mark(ui);
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, fill);
    let color = if on {
        Color32::WHITE
    } else {
        theme::text().gamma_multiply(0.3f32.mul_add(hover, 0.7))
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(16.0),
        color,
    );
    theme::sink(ui, from, &response);
    theme::pop(ui, from, &response, on);
    response
}

/// "41 min" or "1 h 52 min".
pub fn runtime(minutes: u32) -> Option<String> {
    (minutes > 0).then(|| {
        if minutes >= 60 {
            tf(format!("{} h {} min", minutes / 60, minutes % 60))
        } else {
            tf(format!("{minutes} min"))
        }
    })
}

/// Whole minutes in `secs`.
pub fn minutes(secs: f64) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a video's length in minutes"
    )]
    let minutes = (secs.max(0.0) / 60.0).round() as u32;
    minutes
}

/// `Coming Fri 1 Jan`, for an episode that comes out on `day`.
pub fn coming(day: i64) -> String {
    let when = torrent::calendar::label(day, torrent::calendar::today());
    tf(format!("Coming {when}"))
}

/// `2015-08-05` as `5 Aug 2015`.
pub fn aired(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = date.get(..10)?.split('-');
    let year: u16 = parts.next()?.parse().ok()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    let name = MONTHS.get(month.checked_sub(1)?)?;
    Some(format!("{day} {name} {year}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_air_dates_out() {
        assert_eq!(aired("2015-08-05").as_deref(), Some("5 Aug 2015"));
        assert_eq!(
            aired("2011-12-31T00:00:00Z").as_deref(),
            Some("31 Dec 2011")
        );
        assert_eq!(aired("2015-13-05"), None);
        assert_eq!(aired("soon"), None);
    }

    #[test]
    fn writes_runtimes_out() {
        assert_eq!(runtime(41).as_deref(), Some("41 min"));
        assert_eq!(runtime(112).as_deref(), Some("1 h 52 min"));
        assert_eq!(runtime(0), None);
    }
}
