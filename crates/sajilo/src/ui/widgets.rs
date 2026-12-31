//! The wide 16:9 card used in every row: image, badge, progress and two lines of text.

use eframe::egui::{
    self, Align, Color32, FontId, Label, Layout, Rect, Response, RichText, Sense, Ui, pos2, vec2,
};

use super::theme::{self, ACCENT};

pub const CARD_WIDTH: f32 = 320.0;
pub const CARD_IMAGE_HEIGHT: f32 = CARD_WIDTH * 9.0 / 16.0;
pub const RADIUS: u8 = theme::RADIUS_LG;

/// Artwork for a card.
pub struct CardImage<'a> {
    pub url: Option<&'a str>,
    /// Width / height of the source image, used to crop it to 16:9.
    pub aspect: f32,
}

pub struct Card<'a> {
    /// Unique within the row, for the hover animation.
    pub id: &'a str,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub image: CardImage<'a>,
    pub badge: Option<(String, Color32)>,
    pub progress: Option<f32>,
}

/// Draws a card and returns its response plus the image area, so callers can put
/// extra buttons on top.
pub fn card(ui: &mut Ui, row: &str, card: &Card<'_>) -> (Response, Rect) {
    let (outer, response) =
        ui.allocate_exact_size(vec2(CARD_WIDTH, CARD_IMAGE_HEIGHT + 62.0), Sense::click());
    let response = super::access::button(response, &format!("{}, {}", card.title, card.subtitle));
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with((row, card.id)),
        response.hovered(),
        theme::HOVER_SECS,
    );
    let image = Rect::from_min_size(outer.min, vec2(CARD_WIDTH, CARD_IMAGE_HEIGHT));
    // Hover grows the picture a little instead of outlining it.
    let image = Rect::from_center_size(image.center(), image.size() * 0.04f32.mul_add(hover, 1.0));

    let from = theme::mark(ui);
    let (top, bottom) = theme::title_colors(card.title);
    if let Some(url) = card.image.url {
        theme::cover_or_colors(
            ui,
            Some(url),
            image,
            card.image.aspect,
            RADIUS,
            (top, bottom),
        );
    } else {
        ui.painter().rect_filled(image, RADIUS, bottom);
        theme::vertical_gradient(ui, image.shrink2(vec2(0.0, f32::from(RADIUS))), top, bottom);
        ui.painter().rect_filled(
            Rect::from_min_size(image.min, vec2(image.width(), f32::from(RADIUS))),
            egui::CornerRadius {
                nw: RADIUS,
                ne: RADIUS,
                sw: 0,
                se: 0,
            },
            top,
        );
        theme::paint_wrapped(
            ui,
            image.left_bottom() + vec2(18.0, -58.0),
            card.title,
            FontId::proportional(24.0),
            Color32::from_white_alpha(230),
            image.width() - 36.0,
        );
    }

    if let Some((text, color)) = &card.badge {
        theme::badge(ui, image.min + vec2(14.0, 14.0), text, *color);
    }
    if let Some(fraction) = card.progress.filter(|f| *f > 0.0) {
        let line = Rect::from_min_max(
            pos2(image.left() + 14.0, image.bottom() - 12.0),
            pos2(image.right() - 14.0, image.bottom() - 8.0),
        );
        theme::progress_line(ui, line, fraction, ACCENT);
    }
    if hover > 0.0 {
        ui.painter().rect_filled(
            image,
            RADIUS,
            Color32::from_black_alpha(alpha(hover * 70.0)),
        );
        let circle = image.center();
        ui.painter().circle_filled(circle, 26.0 * hover, ACCENT);
        let play = super::icons::icon(super::icons::Icon::Play);
        ui.painter().text(
            circle,
            egui::Align2::CENTER_CENTER,
            play,
            FontId::proportional(22.0 * hover),
            Color32::WHITE,
        );
    }

    let text_rect = Rect::from_min_size(
        pos2(outer.left(), outer.top() + CARD_IMAGE_HEIGHT + 12.0),
        vec2(CARD_WIDTH, 48.0),
    );
    let mut text = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text.spacing_mut().item_spacing.y = 4.0;
    text.add(Label::new(RichText::new(card.title).size(16.0)).truncate());
    if !card.subtitle.is_empty() {
        text.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 9.0, top);
            let initial = card
                .title
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default();
            ui.painter().text(
                dot.center(),
                egui::Align2::CENTER_CENTER,
                initial,
                FontId::proportional(10.0),
                Color32::WHITE,
            );
            ui.add(
                Label::new(
                    RichText::new(card.subtitle)
                        .size(13.5)
                        .color(theme::muted()),
                )
                .truncate(),
            );
        });
    }
    theme::sink(ui, from, &response);
    (
        response.on_hover_cursor(egui::CursorIcon::PointingHand),
        image,
    )
}

/// A section heading with an optional pill button on the right ("View all").
pub fn section_header(ui: &mut Ui, title: &str, button: Option<&str>) -> bool {
    let title = crate::ui::i18n::t(title);
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.add_space(theme::MARGIN);
        ui.label(RichText::new(title).size(24.0));
        if let Some(label) = button {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(theme::MARGIN);
                clicked = theme::Btn::new(label, theme::Kind::Secondary)
                    .min_width(110.0)
                    .show(ui)
                    .clicked();
            });
        }
    });
    ui.add_space(10.0);
    clicked
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255"
)]
const fn alpha(value: f32) -> u8 {
    value.clamp(0.0, 255.0) as u8
}
