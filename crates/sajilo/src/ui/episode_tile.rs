//! Episodes as a grid of large stills, the way streaming apps show them: the
//! picture with progress and marks, then the number and name, details, and two
//! lines of synopsis. Shared by the title page and the library page.

use eframe::egui::{self, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, GOOD, MARGIN, MUTED, TEXT, TEXT_SOFT};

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

/// Draws one tile `width` wide and says what was clicked.
pub fn show(ui: &mut Ui, tile: &Tile<'_>, width: f32) -> Clicked {
    let still_height = width * 9.0 / 16.0;
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, still_height + TEXT_HEIGHT), Sense::click());
    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(tip) = tile.tip {
        response = response.on_hover_text(tip);
    }
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.15);
    let thumb = Rect::from_min_size(rect.min, vec2(width, still_height));
    let painter = ui.painter();

    if let Some(url) = tile.still.as_deref().or(tile.artwork) {
        theme::paint_cover(ui, url, thumb, 16.0 / 9.0, RADIUS);
    } else {
        let (top, bottom) = theme::title_colors(tile.show);
        painter.rect_filled(thumb, RADIUS, bottom);
        theme::vertical_gradient(ui, thumb.shrink2(vec2(0.0, f32::from(RADIUS))), top, bottom);
    }
    // Watched ones step back; hovering lifts the picture.
    let dim = if tile.watched && !tile.playing {
        0.4
    } else {
        0.12
    };
    painter.rect_filled(
        thumb,
        RADIUS,
        Color32::BLACK.gamma_multiply((dim - 0.12f32).mul_add(-hover, dim)),
    );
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

    // A tag for the playing or next episode; a check for watched ones.
    let tag = if tile.playing {
        Some(("Playing", ACCENT))
    } else if tile.up_next {
        Some(("Up next", Color32::from_black_alpha(190)))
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
            egui::TextFormat::simple(FontId::proportional(15.5), MUTED),
        );
    }
    job.append(
        &tile.name,
        0.0,
        egui::TextFormat::simple(FontId::proportional(15.5), TEXT),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let top = thumb.bottom() + 12.0;
    painter.galley(pos2(rect.left(), top), painter.layout_job(job), TEXT);

    // Details, then the state in its colour.
    let mut job = egui::text::LayoutJob::default();
    let muted = egui::TextFormat::simple(FontId::proportional(12.5), MUTED);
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
        MUTED,
    );

    if let Some(overview) = tile.overview.filter(|o| !o.is_empty()) {
        let mut job = egui::text::LayoutJob::simple(
            overview.to_owned(),
            FontId::proportional(13.0),
            TEXT_SOFT.gamma_multiply(0.85),
            width,
        );
        job.wrap.max_rows = 2;
        painter.galley(
            pos2(rect.left(), top + 46.0),
            painter.layout_job(job),
            TEXT_SOFT,
        );
    }

    // Quick actions on the still while hovered. Added after the tile, so they
    // take clicks first.
    if hover > 0.0 {
        let spot = |x: f32| Rect::from_center_size(pos2(x, thumb.top() + 24.0), vec2(32.0, 32.0));
        let tip = if tile.watched {
            "Mark as not watched"
        } else {
            "Mark as watched"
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
                "Delete this episode's file now",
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
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    let fill = if on {
        GOOD.gamma_multiply(0.15f32.mul_add(hover, 0.85))
    } else {
        Color32::BLACK.gamma_multiply(0.15f32.mul_add(hover, 0.55))
    };
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, fill);
    let color = if on {
        Color32::WHITE
    } else {
        TEXT.gamma_multiply(0.3f32.mul_add(hover, 0.7))
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::icon(icon),
        FontId::proportional(16.0),
        color,
    );
    response
}

/// "41 min" or "1 h 52 min".
pub fn runtime(minutes: u32) -> Option<String> {
    (minutes > 0).then(|| {
        if minutes >= 60 {
            format!("{} h {} min", minutes / 60, minutes % 60)
        } else {
            format!("{minutes} min")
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
