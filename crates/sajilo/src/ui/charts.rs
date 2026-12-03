//! Small hand-drawn charts: line charts for swarm history and the piece map.

use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

use super::theme::{ACCENT, MUTED, SURFACE};

/// One line on a chart.
pub struct Series<'a> {
    pub name: &'a str,
    pub color: Color32,
    pub values: Vec<f64>,
}

/// Colour of a piece that is not downloaded.
pub const EMPTY: Color32 = super::theme::BORDER;

/// A line chart with soft area fills and a shared y axis starting at zero.
/// `capacity` is how many samples fit across, so a short history grows in from the right.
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
    painter.rect_filled(rect, 14.0, SURFACE);
    let pad = 18.0;

    // Header: title on the left, latest values as dot + name + value on the right.
    painter.text(
        rect.min + vec2(pad, pad),
        egui::Align2::LEFT_TOP,
        title,
        FontId::proportional(14.0),
        Color32::WHITE,
    );
    let mut x = rect.right() - pad;
    for s in series.iter().rev() {
        let latest = s.values.last().copied().unwrap_or(0.0);
        let value = painter.layout_no_wrap(
            format_value(latest, unit),
            FontId::proportional(12.0),
            Color32::WHITE,
        );
        x -= value.size().x;
        let y = rect.top() + pad + 1.0;
        painter.galley(pos2(x, y), value, Color32::WHITE);
        let name = painter.layout_no_wrap(s.name.to_owned(), FontId::proportional(12.0), MUTED);
        x -= name.size().x + 5.0;
        painter.galley(pos2(x, y), name, MUTED);
        painter.circle_filled(pos2(x - 8.0, y + 7.5), 3.5, s.color);
        x -= 24.0;
    }

    let plot = Rect::from_min_max(
        rect.min + vec2(pad, pad + 34.0),
        rect.max - vec2(pad, pad + 14.0),
    );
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
            Stroke::new(1.0, Color32::from_white_alpha(10)),
        );
    }
    if top > 0.0 {
        painter.text(
            plot.right_top() + vec2(0.0, -4.0),
            egui::Align2::RIGHT_BOTTOM,
            format_value(top, unit),
            FontId::proportional(10.0),
            MUTED,
        );
    }
    let footer_y = rect.bottom() - pad + 4.0;
    painter.text(
        pos2(plot.left(), footer_y),
        egui::Align2::LEFT_BOTTOM,
        format!("{} min ago", capacity / 60),
        FontId::proportional(10.0),
        MUTED,
    );
    painter.text(
        pos2(plot.right(), footer_y),
        egui::Align2::RIGHT_BOTTOM,
        "now",
        FontId::proportional(10.0),
        MUTED,
    );

    if top <= 0.0 {
        painter.text(
            plot.center(),
            egui::Align2::CENTER_CENTER,
            "No activity yet",
            FontId::proportional(12.0),
            MUTED,
        );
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
            painter.add(area_fill(&points, plot.bottom(), s.color));
            painter.add(Shape::line(points, Stroke::new(1.75, s.color)));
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

/// A fill under a line that fades from the line's colour to transparent.
fn area_fill(points: &[Pos2], bottom: f32, color: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    let top_color = color.gamma_multiply(0.22);
    for pair in points.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let base = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
        mesh.colored_vertex(a, top_color);
        mesh.colored_vertex(b, top_color);
        mesh.colored_vertex(pos2(b.x, bottom), Color32::TRANSPARENT);
        mesh.colored_vertex(pos2(a.x, bottom), Color32::TRANSPARENT);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    Shape::mesh(mesh)
}

/// The piece map of one file: small cells coloured by how much is downloaded, with
/// the player's position marked.
pub fn piece_grid(ui: &mut Ui, cells: &[u8], read_head: Option<f32>, width: f32) {
    const SIZE: f32 = 8.0;
    const GAP: f32 = 3.0;
    let columns = ((width + GAP) / (SIZE + GAP)).floor().max(1.0);
    let columns_n = usize_from(columns).unwrap_or(1).max(1);
    let rows = cells.len().div_ceil(columns_n).max(1);
    let height = f32_from(rows as f64).mul_add(SIZE + GAP, -GAP);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect.expand(4.0));
    let head_cell = read_head.map(|f| {
        usize_from((f32_from(cells.len() as f64) * f).floor())
            .unwrap_or(0)
            .min(cells.len().saturating_sub(1))
    });

    let cell_rect = |i: usize| {
        let (row, col) = (i / columns_n, i % columns_n);
        Rect::from_min_size(
            rect.min
                + vec2(
                    f32_from(col as f64) * (SIZE + GAP),
                    f32_from(row as f64) * (SIZE + GAP),
                ),
            vec2(SIZE, SIZE),
        )
    };
    for (i, &fill) in cells.iter().enumerate() {
        let color = EMPTY.lerp_to_gamma(ACCENT, f32::from(fill) / 255.0);
        painter.rect_filled(cell_rect(i), 2.0, color);
    }
    if let Some(head) = head_cell {
        let cell = cell_rect(head);
        painter.rect_filled(cell, 2.0, Color32::WHITE);
        painter.rect_stroke(
            cell.expand(2.0),
            3.0,
            Stroke::new(1.0, Color32::from_white_alpha(120)),
            egui::StrokeKind::Outside,
        );
    }
    if let Some(pointer) = response.hover_pos() {
        let col = usize_from((pointer.x - rect.left()) / (SIZE + GAP));
        let row = usize_from((pointer.y - rect.top()) / (SIZE + GAP));
        if let (Some(col), Some(row)) = (col, row)
            && let Some(&fill) = cells.get(row * columns_n + col)
        {
            let pct = f32::from(fill) / 255.0 * 100.0;
            response.on_hover_text(format!(
                "Part {} of {} · {pct:.0}% downloaded",
                row * columns_n + col + 1,
                cells.len()
            ));
        }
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
            ui.painter()
                .rect_filled(rect, 4.0, super::theme::SURFACE_HOVER);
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
