//! 2:3 poster cards with the title written underneath, for search results and
//! add-on rows. Nothing plays on hover; the card lifts slightly.

use eframe::egui::{self, Color32, FontId, Rect, Response, Sense, Ui, pos2, vec2};
use torrent::discovery::TitleCard;
use torrent::library::TitleKind;

use super::theme::{self, MUTED, TEXT};

/// Width of a poster card.
pub const WIDTH: f32 = 168.0;
const RADIUS: u8 = 8;

/// A poster card for `card`; clicking it opens the title.
pub fn card(ui: &mut Ui, row: &str, card: &TitleCard) -> Response {
    let height = WIDTH * 1.5;
    let (outer, response) = ui.allocate_exact_size(vec2(WIDTH, height + 54.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with((row, &card.id)),
        response.hovered(),
        0.14,
    );
    let image = Rect::from_min_size(outer.min, vec2(WIDTH, height));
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
            TEXT,
            inner.width(),
        );
    }
    if hover > 0.0 {
        ui.painter().rect_stroke(
            image,
            RADIUS,
            egui::Stroke::new(1.0, Color32::WHITE.gamma_multiply(hover * 0.35)),
            egui::StrokeKind::Outside,
        );
    }
    let text = Rect::from_min_size(pos2(outer.left(), image.bottom() + 12.0), vec2(WIDTH, 40.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text));
    child.add(egui::Label::new(egui::RichText::new(&card.name).size(13.5).color(TEXT)).truncate());
    let kind = match card.kind {
        TitleKind::Movie => "Film",
        TitleKind::Series => "Series",
    };
    let line = card
        .year
        .map_or_else(|| kind.to_owned(), |y| format!("{y} · {kind}"));
    ui.painter().text(
        pos2(text.left(), text.top() + 24.0),
        egui::Align2::LEFT_TOP,
        line,
        FontId::proportional(12.0),
        MUTED,
    );
    if let Some(rating) = card.rating {
        ui.painter().text(
            pos2(text.right(), text.top() + 24.0),
            egui::Align2::RIGHT_TOP,
            format!("★ {}.{}", rating / 10, rating % 10),
            FontId::proportional(12.0),
            super::theme::WARN,
        );
    }
    response.on_hover_text(if card.overview.is_empty() {
        format!("{} · from {}", card.name, card.source)
    } else {
        format!("{}\n\n{}", card.name, truncate(&card.overview, 280))
    })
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

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}
