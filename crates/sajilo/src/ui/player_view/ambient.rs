//! Ambient mode: the black bars around a video glow softly with its colours.

use eframe::egui::{Color32, Mesh, Rect, Ui, epaint::Vertex, pos2};

use crate::video::Ambient;

/// Brightness beside the picture, of 255. It fades to none at the window's edge.
const GLOW: f32 = 105.0;

/// Bars thinner than this, in points, stay as they are.
const THINNEST: f32 = 6.0;

/// Where a picture of `aspect` sits in `rect`, whole and centred.
fn picture(rect: Rect, aspect: f32) -> Rect {
    let size = if rect.width() / rect.height().max(1.0) > aspect {
        eframe::egui::vec2(rect.height() * aspect, rect.height())
    } else {
        eframe::egui::vec2(rect.width(), rect.width() / aspect)
    };
    Rect::from_center_size(rect.center(), size)
}

/// Lights the bars between the picture and the edges of `rect`.
pub fn paint(ui: &Ui, rect: Rect, ambient: &Ambient, aspect: f64) {
    #[expect(clippy::cast_possible_truncation, reason = "a ratio near 1")]
    let aspect = aspect as f32;
    if !(0.2..=5.0).contains(&aspect) {
        return;
    }
    let picture = picture(rect, aspect);
    let mix = ambient.mix();
    for (texture, share) in [(ambient.before, 1.0 - mix), (ambient.now, mix)] {
        let light = add(GLOW * share);
        let mut mesh = Mesh::with_texture(texture);
        // Each bar shows the strip of the picture beside it, bright at the
        // picture and dark at the edge.
        if picture.top() - rect.top() > THINNEST {
            quad(
                &mut mesh,
                [rect.left(), rect.right()],
                [rect.top(), picture.top()],
                [[0.0, 1.0], [0.3, 0.0]],
                [Color32::TRANSPARENT, Color32::TRANSPARENT, light, light],
            );
            quad(
                &mut mesh,
                [rect.left(), rect.right()],
                [picture.bottom(), rect.bottom()],
                [[0.0, 1.0], [1.0, 0.7]],
                [light, light, Color32::TRANSPARENT, Color32::TRANSPARENT],
            );
        }
        if picture.left() - rect.left() > THINNEST {
            quad(
                &mut mesh,
                [rect.left(), picture.left()],
                [rect.top(), rect.bottom()],
                [[0.3, 0.0], [0.0, 1.0]],
                [Color32::TRANSPARENT, light, Color32::TRANSPARENT, light],
            );
            quad(
                &mut mesh,
                [picture.right(), rect.right()],
                [rect.top(), rect.bottom()],
                [[1.0, 0.7], [0.0, 1.0]],
                [light, Color32::TRANSPARENT, light, Color32::TRANSPARENT],
            );
        }
        if !mesh.is_empty() {
            ui.painter().add(mesh);
        }
    }
}

/// Light added to what is there, so subtitles placed in the bars stay white.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255"
)]
const fn add(level: f32) -> Color32 {
    let level = level.clamp(0.0, 255.0) as u8;
    Color32::from_rgba_premultiplied(level, level, level, 0)
}

/// A rectangle of `mesh`'s texture; corners go left to right, then down.
fn quad(mesh: &mut Mesh, x: [f32; 2], y: [f32; 2], uv: [[f32; 2]; 2], colors: [Color32; 4]) {
    let first = u32::try_from(mesh.vertices.len()).unwrap_or(0);
    let corners = [(0, 0), (1, 0), (0, 1), (1, 1)];
    for ((h, v), color) in corners.into_iter().zip(colors) {
        mesh.vertices.push(Vertex {
            pos: pos2(x[h], y[v]),
            uv: pos2(uv[0][h], uv[1][v]),
            color,
        });
    }
    mesh.add_triangle(first, first + 1, first + 2);
    mesh.add_triangle(first + 1, first + 2, first + 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_film_leaves_bars_above_and_below() {
        let window = Rect::from_min_max(pos2(0.0, 0.0), pos2(1600.0, 900.0));
        let film = picture(window, 2.0);
        assert_eq!((film.top(), film.bottom()), (50.0, 850.0));
        assert_eq!((film.left(), film.right()), (0.0, 1600.0));
        let old = picture(window, 4.0 / 3.0);
        assert!((old.left() - 200.0).abs() < 0.01);
        assert!((old.height() - 900.0).abs() < 0.01);
    }

    #[test]
    fn the_glow_only_adds_light() {
        assert_eq!(add(105.0).a(), 0);
        assert_eq!(add(400.0).r(), 255);
    }
}
