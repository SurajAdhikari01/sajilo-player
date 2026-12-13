//! 2:3 poster cards with the title written underneath, for search results and
//! add-on rows. Nothing plays on hover: the card lifts slightly, and resting
//! on it warms its stream up so a click starts fast.

use eframe::egui::{self, Color32, FontId, Rect, Response, Sense, Ui, pos2, vec2};
use torrent::discovery::TitleCard;
use torrent::library::TitleKind;

use super::theme::{self, MARGIN};

/// Width of a poster card.
pub const WIDTH: f32 = 168.0;
const RADIUS: u8 = 8;

/// Height of the title and year under a poster.
pub const CAPTION: f32 = 58.0;

/// A poster card for `card`; clicking it opens the title.
pub fn card(ui: &mut Ui, row: &str, card: &TitleCard) -> Response {
    sized(ui, row, card, WIDTH)
}

/// How long the pointer rests on a poster before its stream is warmed up:
/// long enough to skip posters the pointer only passes over.
const WARM_AFTER_SECS: f64 = 0.45;
/// A pointer away from a poster this long has left it: coming back starts over.
const LEFT_AFTER_SECS: f64 = 0.25;

fn hover_id() -> egui::Id {
    egui::Id::NULL.with("poster-hover-dwell")
}

fn warm_id() -> egui::Id {
    egui::Id::NULL.with("poster-warm-request")
}

/// Counts how long the pointer has rested on `card`; once long enough, leaves
/// the card for [`take_warm`] (once per visit).
pub(super) fn note_hover(ui: &Ui, card: &TitleCard) {
    let now = ui.input(|i| i.time);
    let warm = ui.ctx().data_mut(|d| {
        let (id, since, seen, sent): (String, f64, f64, bool) =
            d.get_temp(hover_id()).unwrap_or_default();
        let (since, sent) = if id == card.id && now - seen < LEFT_AFTER_SECS {
            (since, sent)
        } else {
            (now, false)
        };
        let warm = !sent && now - since >= WARM_AFTER_SECS;
        d.insert_temp(hover_id(), (card.id.clone(), since, now, sent || warm));
        if warm {
            d.insert_temp(warm_id(), card.clone());
        }
        sent || warm
    });
    if !warm {
        // Wake up when the wait is over even if the pointer stays still.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
}

/// The poster the pointer rested on since the last call, to warm its stream up.
pub fn take_warm(ctx: &egui::Context) -> Option<TitleCard> {
    ctx.data_mut(|d| {
        let card = d.get_temp::<TitleCard>(warm_id());
        d.remove::<TitleCard>(warm_id());
        card
    })
}

/// Width of the posters in a row across `available`, `gap` apart: as many
/// whole cards as fit near [`WIDTH`], with a part of the next one showing so
/// the row reads as one that scrolls.
#[must_use]
pub fn row_width(available: f32, gap: f32) -> f32 {
    let visible = available - MARGIN;
    let count = (visible / (WIDTH + gap)).floor().max(2.0);
    (count.mul_add(-gap, visible) / (count + 0.35)).clamp(120.0, 220.0)
}

/// A poster card `width` wide for `card`; clicking it opens the title.
pub fn sized(ui: &mut Ui, row: &str, card: &TitleCard, width: f32) -> Response {
    let height = width * 1.5;
    let (outer, response) = ui.allocate_exact_size(vec2(width, height + CAPTION), Sense::click());
    let response =
        super::access::button(response, &card.name).on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.hovered() {
        note_hover(ui, card);
    }
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with((row, &card.id)),
        response.hovered(),
        theme::HOVER_SECS,
    );
    let image = Rect::from_min_size(outer.min, vec2(width, height));
    let image = Rect::from_center_size(image.center(), image.size() * 0.03f32.mul_add(hover, 1.0));
    let (top, bottom) = theme::title_colors(&card.name);
    ui.painter().rect_filled(image, RADIUS, bottom);
    if let Some(url) = &card.poster {
        theme::paint_cover(ui, url, image, 2.0 / 3.0, RADIUS);
    } else {
        theme::vertical_gradient(ui, image.shrink(f32::from(RADIUS)), top, bottom);
        let inner = image.shrink(14.0);
        theme::paint_wrapped(
            ui,
            inner.min,
            &card.name,
            FontId::proportional(18.0),
            theme::text(),
            inner.width(),
        );
    }
    if hover > 0.0 {
        ui.painter().rect_stroke(
            image,
            RADIUS,
            egui::Stroke::new(1.5, Color32::WHITE.gamma_multiply(hover * 0.45)),
            egui::StrokeKind::Inside,
        );
    }
    let text = Rect::from_min_size(
        pos2(outer.left(), outer.top() + height + 8.0),
        vec2(width, 50.0),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text));
    child.add(
        egui::Label::new(
            egui::RichText::new(&card.name)
                .size(13.5)
                .color(theme::text()),
        )
        .truncate(),
    );
    let kind = match card.kind {
        TitleKind::Movie => "Film",
        TitleKind::Series => "Series",
    };
    let line = card
        .year
        .map_or_else(|| kind.to_owned(), |y| format!("{y} · {kind}"));
    ui.painter().text(
        pos2(text.left(), text.top() + 30.0),
        egui::Align2::LEFT_TOP,
        line,
        FontId::proportional(12.0),
        theme::muted(),
    );
    if let Some(rating) = card.rating {
        ui.painter().text(
            pos2(text.right(), text.top() + 30.0),
            egui::Align2::RIGHT_TOP,
            format!("★ {}.{}", rating / 10, rating % 10),
            FontId::proportional(12.0),
            super::theme::warn(),
        );
    }
    info_card(ui, row, card, image, response.hovered());
    response
}

/// How long the pointer rests on a poster before its info card shows.
const INFO_AFTER_SECS: f64 = 0.7;
const INFO_WIDTH: f32 = 280.0;

/// Whether the info card shows, `rested` seconds after the pointer came to
/// rest on a poster.
fn info_due(rested: Option<f64>) -> bool {
    rested.is_some_and(|secs| secs >= INFO_AFTER_SECS)
}

/// The card beside a poster the pointer rests on: name, year, rating and
/// what it's about.
fn info_card(ui: &Ui, row: &str, card: &TitleCard, poster: Rect, hovered: bool) {
    let id = egui::Id::NULL.with(("poster-info-card", row, &card.id));
    let now = ui.input(|i| i.time);
    if !hovered {
        ui.data_mut(|d| d.remove::<f64>(id));
        return;
    }
    let since: f64 = ui.data_mut(|d| *d.get_temp_mut_or(id, now));
    if !info_due(Some(now - since)) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(120));
        return;
    }
    if card.overview.trim().is_empty() {
        return;
    }
    let screen = ui.ctx().content_rect();
    let left = if poster.right() + 12.0 + INFO_WIDTH <= screen.right() {
        poster.right() + 12.0
    } else {
        poster.left() - 12.0 - INFO_WIDTH
    };
    egui::Area::new(id.with("area"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos2(left, poster.top()))
        .interactable(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(theme::surface())
                .stroke(egui::Stroke::new(1.0, theme::border()))
                .corner_radius(10)
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_width(INFO_WIDTH - 24.0);
                    ui.label(
                        egui::RichText::new(&card.name)
                            .size(15.0)
                            .strong()
                            .color(theme::text()),
                    );
                    let mut line = Vec::new();
                    if let Some(year) = card.year {
                        line.push(year.to_string());
                    }
                    line.push(
                        match card.kind {
                            TitleKind::Movie => "Film",
                            TitleKind::Series => "Series",
                        }
                        .to_owned(),
                    );
                    if let Some(rating) = card.rating {
                        line.push(format!("★ {}.{}", rating / 10, rating % 10));
                    }
                    ui.label(
                        egui::RichText::new(line.join("  ·  "))
                            .size(12.0)
                            .color(theme::muted()),
                    );
                    ui.add_space(6.0);
                    let mut job = egui::text::LayoutJob::single_section(
                        card.overview.trim().to_owned(),
                        egui::TextFormat::simple(FontId::proportional(12.5), theme::text_soft()),
                    );
                    job.wrap = egui::text::TextWrapping {
                        max_rows: 6,
                        // `truncate_at_width` breaks inside words; whole words only.
                        break_anywhere: false,
                        ..egui::text::TextWrapping::truncate_at_width(INFO_WIDTH - 24.0)
                    };
                    ui.label(job);
                });
        });
}

/// How many cards fit across `width`, with `gap` between them.
#[must_use]
pub fn per_row(width: f32, gap: f32) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small positive count"
    )]
    let count = ((width + gap) / (WIDTH + gap)).floor().max(1.0) as usize;
    count
}

#[cfg(test)]
mod info_tests {
    use super::info_due;

    #[test]
    fn the_info_card_waits_for_the_pointer_to_rest() {
        assert!(!info_due(None));
        assert!(!info_due(Some(0.2)));
        assert!(info_due(Some(0.7)));
    }
}
