//! Horizontal rows of cards. They line up with the page margin, scroll with a
//! trackpad or Shift and the wheel, and show arrow buttons on hover that glide
//! a page at a time. Each scroll gesture over a row is locked to one direction,
//! so a sideways swipe never nudges the page and a vertical one never slides
//! the row.

use std::hash::Hash;

use eframe::egui::{
    self, Align2, Color32, FontId, Id, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2,
};

use super::icons::{self, Icon};
use super::theme::MARGIN;

/// How long a page glide takes, in seconds.
const GLIDE: f32 = 0.35;
/// Radius of the arrow buttons.
const ARROW: f32 = 20.0;

/// A row that scrolls sideways, `gap` apart, starting at the page margin.
/// `arrow_y` is how far below the row's top the arrows sit: the middle of the
/// cards' pictures, not of their captions.
pub fn show(
    ui: &mut Ui,
    id: impl Hash + std::fmt::Debug,
    gap: f32,
    arrow_y: f32,
    add: impl FnOnce(&mut Ui),
) {
    show_from(ui, id, gap, arrow_y, MARGIN, add);
}

/// As [`show`], with the cards starting `lead` in from the row's left edge:
/// for rows inside a column that already has its own margin.
pub fn show_from(
    ui: &mut Ui,
    id: impl Hash + std::fmt::Debug,
    gap: f32,
    arrow_y: f32,
    lead: f32,
    add: impl FnOnce(&mut Ui),
) {
    let id = ui.make_persistent_id(("carousel", id));
    let ctx = ui.ctx().clone();
    let glide = id.with("glide");
    let target: Option<f32> = ctx.data(|d| d.get_temp(id));
    let mut area = ScrollArea::horizontal()
        .id_salt(id)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some(target) = target {
        let x = ctx.animate_value_with_time(glide, target, GLIDE);
        area = area.horizontal_scroll_offset(x);
        if (x - target).abs() < 0.5 {
            ctx.data_mut(|d| d.remove::<f32>(id));
        }
    }
    let last_rect: Option<Rect> = ctx.data(|d| d.get_temp(id.with("rect")));
    lock_axis(
        ui,
        id,
        last_rect.is_some_and(|r| ui.rect_contains_pointer(r)),
    );
    let output = ui
        .scope(|ui| {
            // Left on, a vertical wheel would slide the row instead of the page.
            ui.style_mut().always_scroll_the_only_direction = false;
            area.show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.add_space(lead);
                    add(ui);
                    ui.add_space((lead - gap).max(0.0));
                });
            })
        })
        .inner;
    ctx.data_mut(|d| d.insert_temp(id.with("rect"), output.inner_rect));
    let offset = output.state.clamped_offset().x;
    if target.is_none() {
        // Follows the viewer's own scrolling, so the next glide starts here.
        ctx.animate_value_with_time(glide, offset, 0.0);
    }
    let view = output.inner_rect;
    let end = (output.content_size.x - view.width()).max(0.0);
    let page = 2.0f32
        .mul_add(-MARGIN, view.width())
        .max(view.width() * 0.5);
    let from = target.unwrap_or(offset);
    let hovered = ui.rect_contains_pointer(view);
    let y = (view.top() + arrow_y).min(view.bottom() - ARROW);
    for (back, can) in [(true, offset > 1.0), (false, offset < end - 1.0)] {
        let shown = ctx.animate_bool_with_time(
            id.with(("arrow", back)),
            hovered && can,
            super::theme::HOVER_SECS,
        );
        if shown <= 0.0 {
            continue;
        }
        let x = if back {
            view.left() + MARGIN / 2.0
        } else {
            view.right() - MARGIN / 2.0
        };
        if let Some(back) = arrow(ui, id.with(back), pos2(x, y), back, shown) {
            let to = if back { from - page } else { from + page };
            ctx.data_mut(|d| d.insert_temp(id, to.clamp(0.0, end)));
            ctx.request_repaint();
        }
    }
}

/// How long after the last scroll event a gesture keeps its direction, in
/// seconds; trackpad momentum keeps arriving well within it.
const GESTURE_GAP: f64 = 0.25;

/// Keeps only the main direction of a scroll gesture while the pointer is
/// `over` the row: sideways for the row, vertical for the page. The direction
/// is chosen when a gesture starts and kept until it ends, so a swipe that
/// drifts doesn't switch halfway.
fn lock_axis(ui: &Ui, id: Id, over: bool) {
    if !over {
        return;
    }
    let (delta, now) = ui.input(|i| (i.smooth_scroll_delta(), i.time));
    if delta == egui::Vec2::ZERO {
        return;
    }
    let key = id.with("axis");
    let last: Option<(bool, f64)> = ui.ctx().data(|d| d.get_temp(key));
    let sideways = match last {
        Some((sideways, at)) if now - at < GESTURE_GAP => sideways,
        _ => delta.x.abs() > delta.y.abs(),
    };
    ui.ctx().data_mut(|d| d.insert_temp(key, (sideways, now)));
    ui.ctx().input_mut(|i| {
        if sideways {
            i.smooth_scroll_delta.y = 0.0;
        } else {
            i.smooth_scroll_delta.x = 0.0;
        }
    });
}

/// A round arrow button at `center`, faded by `shown`; `Some(back)` when clicked.
fn arrow(ui: &Ui, id: Id, center: egui::Pos2, back: bool, shown: f32) -> Option<bool> {
    let rect = Rect::from_center_size(center, vec2(ARROW * 2.0, ARROW * 2.0));
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = super::access::button(response, if back { "Scroll back" } else { "Scroll on" });
    let fill = if response.hovered() { 235 } else { 200 };
    let painter = ui.painter();
    painter.circle(
        center,
        ARROW,
        Color32::from_black_alpha(fill).gamma_multiply(shown),
        Stroke::new(1.0, Color32::WHITE.gamma_multiply(0.25 * shown)),
    );
    painter.text(
        center,
        Align2::CENTER_CENTER,
        icons::icon(if back {
            Icon::ChevronLeft
        } else {
            Icon::ChevronRight
        }),
        FontId::proportional(18.0),
        Color32::WHITE.gamma_multiply(shown),
    );
    response.clicked().then_some(back)
}
