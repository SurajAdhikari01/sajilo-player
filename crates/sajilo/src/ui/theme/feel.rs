//! The small answers controls give: they sink while held, pop when switched
//! on, and their icons turn. All of it is drawn over what is there already, so
//! nothing moves out from under the pointer, and all of it is off with
//! Settings → Reduce motion.

use eframe::egui::{self, Align2, Color32, Pos2, Response, Ui, emath::TSTransform, layers};

use super::{ACCENT, motion_secs, reduce_motion};

/// How far the edges of a held control move in, in points.
const SINK: f32 = 2.0;
/// Seconds a pop takes.
const POP_SECS: f32 = 0.36;

/// The place in what is painted from which [`sink`], [`pop`] and [`lift`] work.
pub fn mark(ui: &Ui) -> layers::ShapeIdx {
    ui.ctx().graphics(|g| {
        g.get(ui.layer_id())
            .map_or(layers::ShapeIdx(0), egui::layers::PaintList::next_idx)
    })
}

fn redraw(ui: &Ui, from: layers::ShapeIdx, transform: TSTransform) {
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(ui.layer_id());
        list.transform_range(from, list.next_idx(), transform);
    });
}

/// Draws what was painted since `from` at `scale` around `center`.
fn scale_since(ui: &Ui, from: layers::ShapeIdx, center: Pos2, scale: f32) {
    if (scale - 1.0).abs() > 0.0005 {
        let transform = TSTransform::new(center.to_vec2() * (1.0 - scale), scale);
        redraw(ui, from, transform);
    }
}

/// How small a control of this size is drawn while fully held.
fn held_scale(size: egui::Vec2) -> f32 {
    2.0f32
        .mul_add(-SINK / size.max_elem().max(1.0), 1.0)
        .max(0.9)
}

/// Draws the control painted since `from` a little smaller while it is held.
pub fn sink(ui: &Ui, from: layers::ShapeIdx, response: &Response) {
    if reduce_motion() {
        return;
    }
    let held = response.enabled() && response.is_pointer_button_down_on();
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id.with("held"), held, 0.08);
    let scale = t.mul_add(held_scale(response.rect.size()) - 1.0, 1.0);
    scale_since(ui, from, response.rect.center(), scale);
}

/// The size of a pop, `t` of the way through: out quickly, back past its own
/// size, then still.
fn pop_scale(t: f32) -> f32 {
    let swing = (t * std::f32::consts::TAU).sin() * (1.0 - t).powi(2);
    swing.mul_add(0.3, 1.0)
}

/// How far through its answer to a click `response` is, 0 to 1, if it is.
/// The clicked frame starts it.
pub fn since_click(ui: &Ui, response: &Response, secs: f32) -> Option<f32> {
    if reduce_motion() {
        return None;
    }
    let id = response.id.with("clicked-at");
    let now = ui.input(|i| i.time);
    if response.clicked() {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    let at: f64 = ui.data(|d| d.get_temp(id))?;
    #[expect(clippy::cast_possible_truncation, reason = "less than a second")]
    let t = ((now - at) as f32 / secs).max(0.0);
    if t >= 1.0 {
        ui.data_mut(|d| d.remove::<f64>(id));
        return None;
    }
    ui.ctx().request_repaint();
    Some(t)
}

/// Pops the control painted since `from` when it is clicked; one being switched
/// on (it was not `on` yet) sends out a ring too.
pub fn pop(ui: &Ui, from: layers::ShapeIdx, response: &Response, on: bool) {
    let ring_id = response.id.with("ring");
    if response.clicked() {
        ui.data_mut(|d| d.insert_temp(ring_id, !on));
    }
    let Some(t) = since_click(ui, response, POP_SECS) else {
        return;
    };
    let center = response.rect.center();
    scale_since(ui, from, center, pop_scale(t));
    if ui.data(|d| d.get_temp(ring_id)).unwrap_or(false) {
        let out = 1.0 - (1.0 - t).powi(3);
        let radius = response.rect.size().min_elem() * 0.35f32.mul_add(out, 0.4);
        ui.painter().circle_stroke(
            center,
            radius,
            egui::Stroke::new(2.5 * (1.0 - t), ACCENT.gamma_multiply(1.0 - t)),
        );
    }
}

/// Draws a whole page painted since `from` lower by `by` points.
pub fn lift(ui: &Ui, from: layers::ShapeIdx, by: f32) {
    if by > 0.01 {
        redraw(ui, from, TSTransform::from_translation(egui::vec2(0.0, by)));
    }
}

/// Paints a glyph turned by `angle` (radians) around its own middle.
pub fn turned(ui: &Ui, center: Pos2, glyph: &str, size: f32, color: Color32, angle: f32) {
    let galley =
        ui.painter()
            .layout_no_wrap(glyph.to_owned(), egui::FontId::proportional(size), color);
    let at = center - galley.size() / 2.0;
    ui.painter().add(
        egui::epaint::TextShape::new(at, galley, color)
            .with_angle_and_anchor(angle, Align2::CENTER_CENTER),
    );
}

/// 1 just after `value` changed, fading to 0 over a second; 0 the first time
/// it is seen.
pub fn fresh(ui: &Ui, id: egui::Id, value: usize) -> f32 {
    let now = ui.input(|i| i.time);
    let kept: Option<(usize, f64)> = ui.data(|d| d.get_temp(id));
    let since = match kept {
        Some((was, at)) if was == value => at,
        Some(_) => now,
        None => f64::NEG_INFINITY,
    };
    ui.data_mut(|d| d.insert_temp(id, (value, since)));
    let length = motion_secs(1.0);
    if length <= 0.0 || now - since >= f64::from(length) {
        return 0.0;
    }
    ui.ctx().request_repaint();
    #[expect(clippy::cast_possible_truncation, reason = "a 0..=1 fraction")]
    let left = 1.0 - (now - since) as f32;
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_control_sinks_the_same_few_points_at_any_size() {
        for width in [44.0, 120.0, 900.0] {
            let scale = held_scale(egui::vec2(width, 32.0));
            assert!(
                2.0f32.mul_add(-SINK, width * (1.0 - scale)).abs() < 0.01,
                "{width}"
            );
        }
        assert!(held_scale(egui::vec2(8.0, 8.0)) >= 0.9);
    }

    #[test]
    fn a_pop_starts_and_ends_at_its_own_size() {
        assert!((pop_scale(0.0) - 1.0).abs() < 1e-4);
        assert!((pop_scale(1.0) - 1.0).abs() < 1e-4);
        assert!(pop_scale(0.2) > 1.1);
    }

    #[test]
    fn a_count_glows_only_when_it_changes() {
        let ctx = egui::Context::default();
        let mut seen = Vec::new();
        for (time, value) in [(0.0, 3), (0.1, 3), (0.2, 4), (0.7, 4), (1.5, 4)] {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                seen.push(fresh(ui, egui::Id::NULL.with("count"), value));
            });
            output.textures_delta.clear();
        }
        assert!(seen.first().is_some_and(|f| *f <= 0.0), "{seen:?}");
        assert!(seen.iter().any(|f| *f > 0.9), "{seen:?}");
        assert!(seen.last().is_some_and(|f| *f <= 0.0), "{seen:?}");
    }
}
