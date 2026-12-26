//! Posters, placeholders and gradients.

use super::{Color32, Image, Mesh, Rect, Ui, egui, pos2, reduce_motion};

/// Two colours derived from the title, so every placeholder poster looks distinct
/// but stays the same between runs.
pub fn title_colors(title: &str) -> (Color32, Color32) {
    let hash = title.bytes().fold(2_166_136_261_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    });
    let hue = f32::from(u16::try_from(hash % 360).unwrap_or(0)) / 360.0;
    let top = egui::ecolor::Hsva::new(hue, 0.55, 0.45, 1.0);
    let bottom = egui::ecolor::Hsva::new((hue + 0.08) % 1.0, 0.7, 0.16, 1.0);
    (top.into(), bottom.into())
}

/// The artwork's own colours once they are known, else [`title_colors`]: dark
/// enough to read white on.
pub fn art_colors(url: Option<&str>, title: &str) -> (Color32, Color32) {
    url.and_then(crate::artwork::tone)
        .map_or_else(|| title_colors(title), shades)
}

fn shades([r, g, b]: [u8; 3]) -> (Color32, Color32) {
    let tone = egui::ecolor::Hsva::from(Color32::from_rgb(r, g, b));
    let saturation = tone.s.min(0.75);
    let top = egui::ecolor::Hsva::new(tone.h, saturation, tone.v.clamp(0.25, 0.45), 1.0);
    let bottom = egui::ecolor::Hsva::new(tone.h, saturation, 0.16, 1.0);
    (top.into(), bottom.into())
}

/// Fills `rect` with a gradient from `top` to `bottom`.
pub fn vertical_gradient(ui: &Ui, rect: Rect, top: Color32, bottom: Color32) {
    gradient(ui, rect, [top, top, bottom, bottom]);
}

/// A top-to-bottom gradient with rounded corners: the placeholder under a
/// rounded cover, so no square corner shows past the artwork's.
pub fn rounded_gradient(ui: &Ui, rect: Rect, radius: u8, top: Color32, bottom: Color32) {
    let r = f32::from(radius).min(rect.size().min_elem() / 2.0);
    if r <= 0.0 {
        vertical_gradient(ui, rect, top, bottom);
        return;
    }
    let soft = 0.5 / ui.ctx().pixels_per_point();
    let color = |at: egui::Pos2| {
        let down = (at.y - rect.top()) / rect.height();
        top.lerp_to_gamma(bottom, down.clamp(0.0, 1.0))
    };
    ui.painter().add(rounded_mesh(rect, r, soft, color));
}

/// [`rounded_gradient`] from left to right.
pub fn rounded_sideways(ui: &Ui, rect: Rect, radius: u8, left: Color32, right: Color32) {
    let r = f32::from(radius).min(rect.size().min_elem() / 2.0);
    let soft = 0.5 / ui.ctx().pixels_per_point();
    let color = |at: egui::Pos2| {
        let along = (at.x - rect.left()) / rect.width();
        left.lerp_to_gamma(right, along.clamp(0.0, 1.0))
    };
    ui.painter().add(rounded_mesh(rect, r, soft, color));
}

/// One mesh for the whole shape: pieces laid side by side show a line between
/// them. `color` must change evenly across it. Its edge fades over `soft`
/// points on both sides.
fn rounded_mesh(rect: Rect, r: f32, soft: f32, color: impl Fn(egui::Pos2) -> Color32) -> Mesh {
    /// Steps around each corner.
    const STEPS: u8 = 8;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), color(rect.center()));
    let inner = rect.shrink(r);
    let corners = [
        inner.right_bottom(),
        inner.left_bottom(),
        inner.left_top(),
        inner.right_top(),
    ];
    for (corner, quarter) in corners.into_iter().zip(0u8..) {
        for step in 0..=STEPS {
            let turn = f32::from(quarter) + f32::from(step) / f32::from(STEPS);
            let out = egui::Vec2::angled(turn * std::f32::consts::FRAC_PI_2);
            let edge = corner + out * (r - soft);
            mesh.colored_vertex(edge, color(edge));
            mesh.colored_vertex(corner + out * (r + soft), Color32::TRANSPARENT);
        }
    }
    let around = 4 * (u32::from(STEPS) + 1);
    for i in 0..around {
        let (here, next) = (1 + 2 * i, 1 + 2 * ((i + 1) % around));
        mesh.add_triangle(0, here, next);
        mesh.add_triangle(here, here + 1, next);
        mesh.add_triangle(next, here + 1, next + 1);
    }
    mesh
}

/// Fills `rect` with a gradient from `left` to `right`.
/// Room a [`play_mark`] beside text of `size` takes, with the gap after it.
pub fn play_room(size: f32) -> f32 {
    size.mul_add(0.62, 6.0).round()
}

/// A small solid play sign before a line of text of `size` whose top left is
/// `at`, level with its capitals. The text starts [`play_room`] further on.
pub fn play_mark(painter: &egui::Painter, at: egui::Pos2, size: f32, color: Color32) {
    let height = size * 0.7;
    let middle = size.mul_add(0.605, at.y);
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(at.x, height.mul_add(-0.5, middle)),
            egui::pos2(height.mul_add(0.86, at.x), middle),
            egui::pos2(at.x, height.mul_add(0.5, middle)),
        ],
        color,
        egui::Stroke::new(1.0, color),
    ));
}

pub fn horizontal_gradient(ui: &Ui, rect: Rect, left: Color32, right: Color32) {
    gradient(ui, rect, [left, right, right, left]);
}

/// Corner colours in order: top-left, top-right, bottom-right, bottom-left.
fn gradient(ui: &Ui, rect: Rect, colors: [Color32; 4]) {
    let mut mesh = Mesh::default();
    for (pos, color) in [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
    .into_iter()
    .zip(colors)
    {
        mesh.colored_vertex(pos, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
}

/// Paints an image so it covers `rect`, cropping the edges like CSS `object-fit: cover`.
/// `aspect` is the image's width / height.
pub fn paint_cover(ui: &Ui, url: &str, rect: Rect, aspect: f32, radius: u8) {
    paint_cover_tinted(ui, url, rect, aspect, radius, Color32::WHITE);
}

fn paint_cover_tinted(ui: &Ui, url: &str, rect: Rect, aspect: f32, radius: u8, tint: Color32) {
    // Off-screen posters in long grids and carousels cost nothing: no decode, no fetch.
    if !ui.is_rect_visible(rect) {
        return;
    }
    let target = rect.width() / rect.height().max(1.0);
    let uv = if target > aspect {
        let visible = aspect / target;
        Rect::from_min_max(
            pos2(0.0, (1.0 - visible) / 2.0),
            pos2(1.0, f32::midpoint(1.0, visible)),
        )
    } else {
        let visible = target / aspect;
        Rect::from_min_max(
            pos2((1.0 - visible) / 2.0, 0.0),
            pos2(f32::midpoint(1.0, visible), 1.0),
        )
    };
    // Nothing until the artwork is on disk; the placeholder underneath shows.
    let Some(uri) = crate::artwork::uri(url) else {
        return;
    };
    // No spinner while it decodes: egui sizes it to the image, so a full-screen
    // backdrop showed a circle as big as the screen.
    let image = Image::new(uri)
        .uv(uv)
        .corner_radius(radius)
        .tint(tint)
        .show_loading_spinner(false);
    // Artwork that can't be shown leaves the placeholder, not a warning sign.
    if image.load_for_size(ui.ctx(), rect.size()).is_ok() {
        image.paint_at(ui, rect);
    }
}

/// The size of the artwork at `url` in points, once it is decoded.
pub fn artwork_size(ui: &Ui, url: &str) -> Option<egui::Vec2> {
    let uri = crate::artwork::uri(url)?;
    match Image::new(uri).load_for_size(ui.ctx(), egui::Vec2::INFINITY) {
        Ok(egui::load::TexturePoll::Ready { texture }) => {
            Some(texture.size).filter(|s| s.x > 0.0 && s.y > 0.0)
        }
        _ => None,
    }
}

/// Paints the whole artwork at `url` into `rect`, uncropped. Nothing until it loads.
pub fn paint_whole(ui: &Ui, url: &str, rect: Rect, tint: Color32) {
    if let Some(uri) = crate::artwork::uri(url) {
        Image::new(uri)
            .tint(tint)
            .show_loading_spinner(false)
            .paint_at(ui, rect);
    }
}

/// Paints a small logo whole in the middle of `rect`, never stretched. Nothing
/// until it loads.
pub fn paint_logo(ui: &Ui, url: &str, rect: Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let url = format!("{url}{}", crate::artwork::SMALL);
    if let Some(size) = artwork_size(ui, &url) {
        let scale = (rect.width() / size.x).min(rect.height() / size.y);
        let inside = Rect::from_center_size(rect.center(), size * scale);
        paint_whole(ui, &url, inside, Color32::WHITE);
    }
}

/// Whether the artwork at `url` is decoded and would draw this frame.
pub fn cover_ready(ui: &Ui, url: &str, rect: Rect) -> bool {
    let Some(uri) = crate::artwork::uri(url) else {
        return false;
    };
    matches!(
        Image::new(uri).load_for_size(ui.ctx(), rect.size()),
        Ok(egui::load::TexturePoll::Ready { .. })
    )
}

/// The artwork at `url` cropped into `rect`, or the title's colours until it
/// has loaded. Never both: a placeholder left underneath bleeds through the
/// image's anti-aliased rounded corners as a light rim.
pub fn cover_or_colors(
    ui: &Ui,
    url: Option<&str>,
    rect: Rect,
    aspect: f32,
    radius: u8,
    (top, bottom): (Color32, Color32),
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let (top, bottom) = url
        .and_then(crate::artwork::tone)
        .map_or((top, bottom), shades);
    let Some(url) = url.filter(|url| cover_ready(ui, url, rect)) else {
        rounded_gradient(ui, rect, radius, top, bottom);
        return;
    };
    let shown = cover_fade(ui.ctx(), url);
    if shown >= 1.0 {
        paint_cover(ui, url, rect, aspect, radius);
        return;
    }
    // Fading in: the colours go out as the artwork comes in, so posters do not pop.
    rounded_gradient(
        ui,
        rect,
        radius,
        top.gamma_multiply(1.0 - shown),
        bottom.gamma_multiply(1.0 - shown),
    );
    paint_cover_tinted(
        ui,
        url,
        rect,
        aspect,
        radius,
        Color32::WHITE.gamma_multiply(shown),
    );
    ui.ctx().request_repaint();
}

/// How long a poster takes to fade in once its artwork has loaded.
const COVER_FADE_SECS: f64 = 0.22;

/// How far the artwork at `url` has faded in (0–1), counted from the first
/// frame it was ready. Each poster fades once per run.
fn cover_fade(ctx: &egui::Context, url: &str) -> f32 {
    if reduce_motion() {
        return 1.0;
    }
    let id = egui::Id::NULL.with(("cover-shown", url));
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now));
    fade_fraction(now - since, COVER_FADE_SECS)
}

/// `elapsed` over `secs`, eased and held in 0..=1.
#[expect(clippy::cast_possible_truncation, reason = "a fraction in 0..=1")]
pub fn fade_fraction(elapsed: f64, secs: f64) -> f32 {
    let t = (elapsed / secs).clamp(0.0, 1.0) as f32;
    t * t * 2.0f32.mul_add(-t, 3.0)
}
