//! The controls of a page's header and filter rows, all one height.

use eframe::egui::{self, Color32, CornerRadius, Rect, pos2, vec2};

use super::{ACCENT, RADIUS_MD, muted, surface, surface_highest, text};
use crate::ui::i18n::t;

/// Height of every control in a page header: tabs, menus, buttons.
pub const CONTROL_H: f32 = 40.0;
/// Corner radius of those controls.
pub const CONTROL_RADIUS: u8 = RADIUS_MD;

/// Sizes menus and buttons in `ui` to the header controls' height and corners.
pub fn control_style(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size.y = CONTROL_H;
    ui.spacing_mut().button_padding = vec2(14.0, 6.0);
    let widgets = &mut ui.visuals_mut().widgets;
    for w in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(CONTROL_RADIUS);
    }
}

/// A page header: the heading on the left and the controls in one row on the
/// right, centred on the heading. Narrower than `wide_from`, the controls wrap
/// under the heading.
pub fn header_row(
    ui: &mut egui::Ui,
    wide_from: f32,
    heading: impl FnOnce(&mut egui::Ui),
    controls: impl FnOnce(&mut egui::Ui),
) {
    if ui.available_width() < wide_from {
        heading(ui);
        ui.add_space(16.0);
        ui.horizontal_wrapped(|ui| {
            control_style(ui);
            ui.spacing_mut().item_spacing.x = 8.0;
            controls(ui);
        });
        return;
    }
    ui.horizontal_top(|ui| {
        let heading_h = ui.scope(heading).response.rect.height();
        // Pushed to the right edge by last frame's width, in a row exactly as tall
        // as the controls: a taller row stretched the tabs' box with it.
        let width_id = ui.scope_id().with("header-controls-width");
        let controls_w: f32 = ui.data(|d| d.get_temp(width_id)).unwrap_or(420.0);
        ui.add_space((ui.available_width() - controls_w).max(0.0));
        ui.vertical(|ui| {
            ui.add_space(((heading_h - CONTROL_H) / 2.0).max(0.0));
            let row = ui.allocate_ui_with_layout(
                vec2(ui.available_width(), CONTROL_H),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    control_style(ui);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    controls(ui);
                    ui.min_rect().width()
                },
            );
            ui.data_mut(|d| d.insert_temp(width_id, row.inner));
        });
    });
}

/// A tab's name in the language chosen; a count after two spaces stays.
fn tab_name(label: &str) -> String {
    label.rsplit_once("  ").map_or_else(
        || t(label).to_owned(),
        |(name, count)| format!("{}  {count}", t(name)),
    )
}

/// Renders a segmented tab bar with a smooth sliding active pill, returning the
/// newly clicked index if the user switched tabs. `height` is the whole bar's,
/// frame and all, so it lines up with a button of the same height.
#[expect(
    clippy::too_many_arguments,
    reason = "shared segmented tab styling parameters"
)]
pub fn segmented_tabs(
    ui: &mut egui::Ui,
    id: egui::Id,
    labels: &[String],
    selected: usize,
    accent: bool,
    border: bool,
    min_tab_width: f32,
    height: f32,
) -> Option<usize> {
    let mut clicked = None;
    let large = height >= CONTROL_H;
    let tab_height = height - if border { 8.0 } else { 6.0 };
    let mut frame = egui::Frame::new()
        .fill(surface())
        .corner_radius(if large { CONTROL_RADIUS } else { 8 })
        .inner_margin(vec2(3.0, 3.0));
    if border {
        frame = frame.stroke(egui::Stroke::new(1.0, super::border()));
    }
    frame.show(ui, |ui| {
        let origin_x = ui.cursor().min.x;
        let pill_slot = ui.painter().add(egui::Shape::Noop);
        ui.spacing_mut().item_spacing.x = 2.0;
        // Either would make the tabs taller than asked for.
        ui.spacing_mut().interact_size.y = 0.0;
        ui.spacing_mut().button_padding.y = 0.0;
        let mut target_rect = None;
        for (idx, label) in labels.iter().enumerate() {
            let active = idx == selected;
            let t = ui
                .ctx()
                .animate_bool_with_time(id.with(("tab-text", idx)), active, 0.14);
            let active_color = if accent { Color32::WHITE } else { text() };
            let color = muted().lerp_to_gamma(active_color, t);
            let resp = ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(tab_name(label))
                            .size(if large { 14.0 } else { 12.5 })
                            .color(color),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(egui::Stroke::NONE)
                    .corner_radius(if large { 8 } else { 6 })
                    .min_size(vec2(min_tab_width, tab_height)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if active {
                target_rect = Some(resp.rect);
            }
            if resp.clicked() && !active {
                clicked = Some(idx);
            }
        }
        if let Some(target) = target_rect {
            let rel_x = ui.ctx().animate_value_with_time(
                id.with("pill-rel-x"),
                target.min.x - origin_x,
                0.16,
            );
            let w = ui
                .ctx()
                .animate_value_with_time(id.with("pill-w"), target.width(), 0.16);
            let sliding = Rect::from_min_size(
                pos2(origin_x + rel_x, target.min.y),
                vec2(w, target.height()),
            );
            let fill = if accent { ACCENT } else { surface_highest() };
            ui.painter().set(
                pill_slot,
                egui::Shape::rect_filled(sliding, if large { 8.0 } else { 6.0 }, fill),
            );
        }
    });
    clicked
}

#[cfg(test)]
mod tests {
    use super::super::{apply, control_pill};
    use super::*;

    #[test]
    fn tabs_menus_and_buttons_in_a_row_are_one_height() {
        let ctx = egui::Context::default();
        crate::ui::icons::install(&ctx);
        apply(&ctx, false, false);
        let mut heights = Vec::new();
        // Added fonts are there from the second frame on.
        for _ in 0..3 {
            heights.clear();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.horizontal(|ui| {
                    control_style(ui);
                    for border in [true, false] {
                        let labels = ["All  6".to_owned(), "Movies  2".to_owned()];
                        let id = ui.scope_id().with(("tabs", border));
                        let tabs = ui.scope(|ui| {
                            segmented_tabs(ui, id, &labels, 0, false, border, 0.0, CONTROL_H)
                        });
                        heights.push(tabs.response.rect.height());
                    }
                    let menu = egui::ComboBox::from_id_salt("menu")
                        .selected_text(egui::RichText::new("Any genre").size(14.0))
                        .show_ui(ui, |_| {});
                    heights.push(menu.response.rect.height());
                    heights.push(control_pill(ui, "Close", false).rect.height());
                });
            });
            output.textures_delta.clear();
        }
        assert_eq!(heights.len(), 4);
        for height in &heights {
            assert!((height - CONTROL_H).abs() < 0.6, "{heights:?}");
        }
    }
}
