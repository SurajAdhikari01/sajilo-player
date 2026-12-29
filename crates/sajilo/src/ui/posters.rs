//! 2:3 poster cards with the title written underneath, for search results and
//! add-on rows. Nothing plays on hover: the card lifts slightly, and resting
//! on it warms its stream up so a click starts fast.

use crate::ui::i18n::t;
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
/// How long before its details are fetched, so its page opens complete.
const LOOK_AFTER_SECS: f64 = 0.12;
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
        let looked: Option<String> = d.get_temp(look_id().with("last"));
        if now - since >= LOOK_AFTER_SECS && looked.as_ref() != Some(&card.id) {
            d.insert_temp(look_id().with("last"), card.id.clone());
            d.insert_temp(look_id(), card.clone());
        }
        d.insert_temp(hover_id(), (card.id.clone(), since, now, sent || warm));
        if warm {
            d.insert_temp(warm_id(), card.clone());
        }
        sent || warm
    });
    if !warm {
        // Wake up when the wait is over even if the pointer stays still.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(60));
    }
}

fn look_id() -> egui::Id {
    egui::Id::NULL.with("poster-look-request")
}

/// The poster the pointer stopped on since the last call, to fetch its details.
pub fn take_look(ctx: &egui::Context) -> Option<TitleCard> {
    ctx.data_mut(|d| {
        let card = d.get_temp::<TitleCard>(look_id());
        d.remove::<TitleCard>(look_id());
        card
    })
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
    if response.clicked()
        && let Some(url) = &card.poster
    {
        let poster = Rect::from_min_size(response.rect.min, vec2(width, height));
        super::flight::leaving(ui.ctx(), url, poster);
    }
    let hover = ui.ctx().animate_bool_with_time(
        ui.scope_id().with((row, &card.id)),
        response.hovered(),
        theme::HOVER_SECS,
    );
    let image = Rect::from_min_size(outer.min, vec2(width, height));
    let image = Rect::from_center_size(image.center(), image.size() * 0.03f32.mul_add(hover, 1.0));
    let from = theme::mark(ui);
    let (top, bottom) = theme::title_colors(&card.name);
    if let Some(url) = &card.poster {
        theme::cover_or_colors(ui, Some(url), image, 2.0 / 3.0, RADIUS, (top, bottom));
    } else {
        theme::rounded_gradient(ui, image, RADIUS, top, bottom);
        let inner = image.shrink(14.0);
        theme::paint_wrapped(
            ui,
            // Below the chips a poster can carry in its corners.
            inner.min + vec2(0.0, 26.0),
            &card.name,
            FontId::proportional(18.0),
            // On the title's own dark colours, in either look.
            Color32::WHITE,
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
    // From the top: a row that centres its cards would centre the name onto the year.
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.add(
        egui::Label::new(
            egui::RichText::new(&card.name)
                .size(13.5)
                .color(theme::text()),
        )
        .truncate(),
    );
    let kind = match card.kind {
        TitleKind::Movie => t("Movie"),
        TitleKind::Series => t("Series"),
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
    theme::sink(ui, from, &response);
    info_card(ui, row, card, image, response.hovered());
    response
}

/// How long the pointer rests on a poster before its info card shows.
const INFO_AFTER_SECS: f64 = 0.7;
const INFO_WIDTH: f32 = 320.0;

/// Whether the info card shows, `rested` seconds after the pointer came to
/// rest on a poster.
fn info_due(rested: Option<f64>) -> bool {
    rested.is_some_and(|secs| secs >= INFO_AFTER_SECS)
}

/// The card beside a poster the pointer rests on: the artwork as a banner
/// that melts into the card, the name over it, a row of chips and what it's
/// about.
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
    // Fades and slides in over a fifth of a second after it is due.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a fraction between 0 and 1"
    )]
    let shown = ((now - since - INFO_AFTER_SECS) / 0.2).clamp(0.0, 1.0) as f32;
    if shown < 1.0 {
        ui.ctx().request_repaint();
    }
    let ease = 1.0 - (1.0 - shown).powi(3);
    let screen = ui.ctx().content_rect();
    let (left, slide) = if poster.right() + INFO_GAP + INFO_WIDTH <= screen.right() {
        (poster.right() + INFO_GAP, -8.0_f32)
    } else {
        (poster.left() - INFO_GAP - INFO_WIDTH, 8.0)
    };
    let left = slide.mul_add(1.0 - ease, left);
    let pad: f32 = 16.0;
    let inner = pad.mul_add(-2.0, INFO_WIDTH);
    let overview = ui.painter().layout_job({
        let mut job = egui::text::LayoutJob::single_section(
            card.overview.trim().to_owned(),
            egui::TextFormat {
                line_height: Some(19.0),
                ..egui::TextFormat::simple(FontId::proportional(13.0), theme::text_soft())
            },
        );
        job.wrap = egui::text::TextWrapping {
            max_rows: 5,
            // `truncate_at_width` breaks inside words; whole words only.
            break_anywhere: false,
            ..egui::text::TextWrapping::truncate_at_width(inner)
        };
        job
    });
    let name = ui.painter().layout(
        card.name.clone(),
        FontId::new(19.0, theme::bold()),
        theme::text(),
        inner,
    );
    let banner_h = if card.poster.is_some() { 132.0 } else { 0.0 };
    // The name sits on the banner's lower edge, or at the top without one.
    let name_top = if banner_h > 0.0 {
        name.size().y.mul_add(-0.55, banner_h)
    } else {
        pad
    };
    let chips_top = name_top + name.size().y + 10.0;
    let chip_h = 22.0;
    let overview_top = chips_top + chip_h + 12.0;
    let height = overview_top + overview.size().y + pad;
    let top = poster
        .top()
        .min(screen.bottom() - height - 8.0)
        .max(screen.top() + 8.0);
    let alpha = ease;
    egui::Area::new(id.with("area"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos2(left, top))
        .interactable(false)
        .show(ui.ctx(), |ui| {
            ui.set_opacity(alpha);
            let (rect, _) = ui.allocate_exact_size(vec2(INFO_WIDTH, height), Sense::hover());
            let painter = ui.painter();
            let shadow = egui::Shadow {
                offset: [0, 10],
                blur: 28,
                spread: 0,
                color: Color32::from_black_alpha(70),
            };
            painter.add(shadow.as_shape(rect, INFO_RADIUS));
            painter.rect_filled(rect, INFO_RADIUS, theme::surface());
            if let Some(url) = &card.poster {
                let band = Rect::from_min_size(rect.min, vec2(INFO_WIDTH, banner_h));
                banner(ui, url, band);
                // Melts into the card from a third of the way down.
                let melt = Rect::from_min_max(
                    pos2(band.left(), banner_h.mul_add(0.3, band.top())),
                    band.max,
                );
                theme::vertical_gradient(
                    ui,
                    melt,
                    theme::surface().gamma_multiply(0.0),
                    theme::surface(),
                );
            }
            let painter = ui.painter();
            painter.galley(rect.min + vec2(pad, name_top), name, theme::text());
            // Chips: kind, year, rating.
            let mut x = rect.left() + pad;
            let y = rect.top() + chips_top;
            let kind = match card.kind {
                TitleKind::Movie => t("Movie"),
                TitleKind::Series => t("Series"),
            };
            x = chip(
                painter,
                pos2(x, y),
                chip_h,
                kind,
                theme::text_soft(),
                theme::wash(14),
            ) + 6.0;
            if let Some(year) = card.year {
                x = chip(
                    painter,
                    pos2(x, y),
                    chip_h,
                    &year.to_string(),
                    theme::text_soft(),
                    theme::wash(14),
                ) + 6.0;
            }
            if let Some(rating) = card.rating {
                chip(
                    painter,
                    pos2(x, y),
                    chip_h,
                    &format!("★ {}.{}", rating / 10, rating % 10),
                    theme::warn(),
                    theme::warn().gamma_multiply(0.16),
                );
            }
            painter.galley(
                rect.min + vec2(pad, overview_top),
                overview,
                theme::text_soft(),
            );
            painter.rect_stroke(
                rect,
                INFO_RADIUS,
                egui::Stroke::new(1.0, theme::border()),
                egui::StrokeKind::Inside,
            );
        });
}

const INFO_GAP: f32 = 14.0;
const INFO_RADIUS: u8 = 14;

/// The poster's upper part across the top of the info card: faces and the
/// title treatment sit there more often than in the middle.
fn banner(ui: &Ui, url: &str, band: Rect) {
    let Some(uri) = crate::artwork::uri(url) else {
        theme::vertical_gradient(ui, band, theme::wash(18), theme::wash(0));
        return;
    };
    // A 2:3 poster seen through a wide band: full width, a slice of height.
    let visible = (band.height() / band.width()) * (2.0 / 3.0);
    let from = 0.12_f32.min(1.0 - visible);
    egui::Image::new(uri)
        .uv(Rect::from_min_max(
            pos2(0.0, from),
            pos2(1.0, from + visible),
        ))
        .corner_radius(egui::CornerRadius {
            nw: INFO_RADIUS,
            ne: INFO_RADIUS,
            sw: 0,
            se: 0,
        })
        .show_loading_spinner(false)
        .paint_at(ui, band);
}

/// A small rounded label at `pos`; returns its right edge.
fn chip(
    painter: &egui::Painter,
    pos: egui::Pos2,
    h: f32,
    text: &str,
    color: Color32,
    fill: Color32,
) -> f32 {
    let galley =
        painter.layout_no_wrap(text.to_owned(), FontId::new(12.0, theme::semibold()), color);
    let rect = Rect::from_min_size(pos, vec2(galley.size().x + 18.0, h));
    painter.rect_filled(rect, h / 2.0, fill);
    painter.galley(
        pos2(rect.left() + 9.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    rect.right()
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
