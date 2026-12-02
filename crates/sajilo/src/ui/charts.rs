//! Small hand-drawn charts: line charts for swarm history and the piece map.

use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

use super::theme::{ACCENT, MUTED, SURFACE};

/// One line on a chart.
pub struct Series<'a> {
    pub name: &'a str,
    pub color: Color32,
    pub values: Vec<f64>,
}

/// A line chart with a shared y axis starting at zero. `capacity` is how many samples
/// fit across, so a short history grows in from the right.
pub fn line_chart(
    ui: &mut Ui,
    title: &str,
    width: f32,
    height: f32,
    capacity: usize,
    series: &[Series<'_>],
    unit: &str,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 10.0, SURFACE);
    let plot = Rect::from_min_max(rect.min + vec2(12.0, 30.0), rect.max - vec2(12.0, 22.0));

    painter.text(
        rect.min + vec2(12.0, 8.0),
        egui::Align2::LEFT_TOP,
        title,
        FontId::proportional(14.0),
        Color32::WHITE,
    );
    let mut legend_x = rect.right() - 12.0;
    for s in series.iter().rev() {
        let latest = s.values.last().copied().unwrap_or(0.0);
        let text = format!("{} {}", s.name, format_value(latest, unit));
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), s.color);
        legend_x -= galley.size().x;
        painter.galley(pos2(legend_x, rect.top() + 10.0), galley, s.color);
        legend_x -= 14.0;
    }

    let max = series
        .iter()
        .flat_map(|s| s.values.iter().copied())
        .fold(0.0_f64, f64::max);
    let top = nice_ceiling(max);
    for i in 0..=2 {
        let y = plot
            .height()
            .mul_add(-f32_from(f64::from(i) / 2.0), plot.bottom());
        painter.line_segment(
            [pos2(plot.left(), y), pos2(plot.right(), y)],
            Stroke::new(1.0, Color32::from_white_alpha(14)),
        );
    }
    painter.text(
        plot.left_top(),
        egui::Align2::LEFT_BOTTOM,
        format_value(top, unit),
        FontId::proportional(10.0),
        MUTED,
    );
    painter.text(
        pos2(plot.left(), rect.bottom() - 6.0),
        egui::Align2::LEFT_BOTTOM,
        format!("{} min ago", capacity / 60),
        FontId::proportional(10.0),
        MUTED,
    );
    painter.text(
        pos2(plot.right(), rect.bottom() - 6.0),
        egui::Align2::RIGHT_BOTTOM,
        "now",
        FontId::proportional(10.0),
        MUTED,
    );

    if top <= 0.0 {
        return;
    }
    let step = plot.width() / f32_from(capacity.saturating_sub(1).max(1) as f64);
    for s in series {
        let skip = s.values.len().saturating_sub(capacity);
        let offset = capacity.saturating_sub(s.values.len());
        let points: Vec<Pos2> = s.values[skip..]
            .iter()
            .enumerate()
            .map(|(i, v)| {
                pos2(
                    step.mul_add(f32_from((i + offset) as f64), plot.left()),
                    plot.height().mul_add(-f32_from(v / top), plot.bottom()),
                )
            })
            .collect();
        if points.len() >= 2 {
            painter.add(Shape::line(points, Stroke::new(2.0, s.color)));
        }
    }

    if let Some(pointer) = response.hover_pos().filter(|p| plot.contains(*p)) {
        let index = ((pointer.x - plot.left()) / step).round();
        painter.line_segment(
            [pos2(pointer.x, plot.top()), pos2(pointer.x, plot.bottom())],
            Stroke::new(1.0, Color32::from_white_alpha(40)),
        );
        let lines: Vec<String> = series
            .iter()
            .filter_map(|s| {
                let offset = capacity.saturating_sub(s.values.len());
                let i = usize_from(index)?.checked_sub(offset)?;
                s.values
                    .get(i + s.values.len().saturating_sub(capacity))
                    .map(|v| format!("{}: {}", s.name, format_value(*v, unit)))
            })
            .collect();
        if !lines.is_empty() {
            response.on_hover_text(lines.join("\n"));
        }
    }
}

/// The piece map of one file: a grid of cells coloured by how much is downloaded,
/// with the player's read position outlined.
pub fn piece_grid(ui: &mut Ui, cells: &[u8], read_head: Option<f32>, width: f32) {
    const SIZE: f32 = 11.0;
    const GAP: f32 = 2.0;
    let columns = ((width + GAP) / (SIZE + GAP)).floor().max(1.0);
    let columns_n = usize_from(columns).unwrap_or(1).max(1);
    let rows = cells.len().div_ceil(columns_n).max(1);
    let height = f32_from(rows as f64) * (SIZE + GAP);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    let head_cell = read_head.map(|f| {
        usize_from((f32_from(cells.len() as f64) * f).floor())
            .unwrap_or(0)
            .min(cells.len().saturating_sub(1))
    });

    for (i, &fill) in cells.iter().enumerate() {
        let (row, col) = (i / columns_n, i % columns_n);
        let min = rect.min
            + vec2(
                f32_from(col as f64) * (SIZE + GAP),
                f32_from(row as f64) * (SIZE + GAP),
            );
        let cell = Rect::from_min_size(min, vec2(SIZE, SIZE));
        let color = if fill == 0 {
            Color32::from_gray(40)
        } else {
            Color32::from_gray(40).lerp_to_gamma(ACCENT, f32::from(fill) / 255.0)
        };
        painter.rect_filled(cell, 2.0, color);
        if head_cell == Some(i) {
            painter.rect_stroke(
                cell.expand(1.5),
                3.0,
                Stroke::new(2.0, Color32::WHITE),
                egui::StrokeKind::Outside,
            );
        }
    }
}

/// A one-line strip version of the piece map, for episode cards.
pub fn piece_strip(ui: &Ui, rect: Rect, cells: &[u8], read_head: Option<f32>) {
    if cells.is_empty() {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 1.0, Color32::from_gray(40));
    let width = rect.width() / f32_from(cells.len() as f64);
    for (i, &fill) in cells.iter().enumerate().filter(|(_, f)| **f > 0) {
        let x = width.mul_add(f32_from(i as f64), rect.left());
        let cell = Rect::from_min_max(pos2(x, rect.top()), pos2(x + width + 0.5, rect.bottom()));
        painter.rect_filled(cell, 0.0, ACCENT.gamma_multiply(f32::from(fill) / 255.0));
    }
    if let Some(head) = read_head {
        let x = rect.width().mul_add(head, rect.left());
        painter.line_segment(
            [pos2(x, rect.top() - 2.0), pos2(x, rect.bottom() + 2.0)],
            Stroke::new(2.0, Color32::WHITE),
        );
    }
}

/// A horizontal bar chart: (label, value) pairs.
pub fn bar_chart(ui: &mut Ui, bars: &[(String, Option<f64>)], unit: &str, width: f32) {
    let max = bars
        .iter()
        .filter_map(|(_, v)| *v)
        .fold(0.0_f64, f64::max)
        .max(1.0);
    for (label, value) in bars {
        ui.horizontal(|ui| {
            ui.add_sized(
                [110.0, 22.0],
                egui::Label::new(egui::RichText::new(label).size(13.0)),
            );
            let (rect, _) = ui.allocate_exact_size(vec2(width - 220.0, 18.0), Sense::hover());
            ui.painter().rect_filled(rect, 4.0, Color32::from_gray(35));
            if let Some(v) = value {
                let filled = Rect::from_min_size(
                    rect.min,
                    vec2(rect.width() * f32_from(v / max), rect.height()),
                );
                ui.painter().rect_filled(filled, 4.0, ACCENT);
            }
            let text = value.map_or_else(|| "no data".to_owned(), |v| format_value(v, unit));
            ui.label(egui::RichText::new(text).size(13.0).color(MUTED));
        });
    }
}

fn format_value(value: f64, unit: &str) -> String {
    match unit {
        "MiB/s" => format!("{value:.1} MiB/s"),
        "ms" if value >= 1000.0 => format!("{:.1} s", value / 1000.0),
        "ms" => format!("{value:.0} ms"),
        _ => format!("{value:.0}"),
    }
}

/// Rounds up to 1, 2 or 5 times a power of ten, so axis labels stay readable.
fn nice_ceiling(value: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    let magnitude = 10_f64.powf(value.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .iter()
        .map(|m| m * magnitude)
        .find(|v| *v >= value)
        .unwrap_or(10.0 * magnitude)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "screen coordinates fit in f32"
)]
const fn f32_from(value: f64) -> f32 {
    value as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "checked non-negative; cell indices are small"
)]
fn usize_from(value: f32) -> Option<usize> {
    (value >= 0.0 && value.is_finite()).then_some(value as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_ceilings() {
        assert!((nice_ceiling(0.0)).abs() < f64::EPSILON);
        assert!((nice_ceiling(3.2) - 5.0).abs() < 1e-9);
        assert!((nice_ceiling(12.0) - 20.0).abs() < 1e-9);
        assert!((nice_ceiling(0.07) - 0.1).abs() < 1e-9);
        assert!((nice_ceiling(100.0) - 100.0).abs() < 1e-9);
    }

    #[test]
    fn formats_units() {
        assert_eq!(format_value(1.234, "MiB/s"), "1.2 MiB/s");
        assert_eq!(format_value(850.0, "ms"), "850 ms");
        assert_eq!(format_value(2300.0, "ms"), "2.3 s");
        assert_eq!(format_value(7.0, ""), "7");
    }
}
