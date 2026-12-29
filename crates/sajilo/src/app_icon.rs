//! Sajilo's icon, drawn in code so the dock icon and the logo in the top bar are
//! the same picture at any size: an obsidian tile with a crimson ring, three
//! quarters round like a stream buffering, around a white play mark.

/// The icon as unmultiplied RGBA, `size` pixels square. `margin` is the empty
/// border as a fraction of `size`, which macOS expects around dock icons.
#[must_use]
pub fn rgba(size: u32, margin: f32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    #[expect(clippy::cast_precision_loss, reason = "icon sizes are small")]
    let n = size as f32;
    let inner = 2.0f32.mul_add(-margin, 1.0);
    for y in 0..size {
        for x in 0..size {
            #[expect(clippy::cast_precision_loss, reason = "icon sizes are small")]
            let (px, py) = ((x as f32 + 0.5) / n, (y as f32 + 0.5) / n);
            // Coordinates within the tile, 0–1.
            let (u, v) = ((px - margin) / inner, (py - margin) / inner);
            let pixel = inner * n;
            let tile = coverage(rounded_box(u - 0.5, v - 0.5, 0.5, 0.225), pixel);
            if tile <= 0.0 {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            // Obsidian tile, a little lighter at the top.
            let mut rgb = mix([40.0, 47.0, 60.0], [14.0, 16.0, 21.0], v.clamp(0.0, 1.0));
            // A crimson ring, three-quarters round like a buffering stream, that
            // warms towards coral along its sweep.
            let (ring, along) = arc(u - 0.5, v - 0.5, 0.315, 0.052, 1.5 * std::f32::consts::PI);
            let ring_color = mix([229.0, 72.0, 77.0], [255.0, 138.0, 110.0], along);
            rgb = mix(rgb, ring_color, coverage(ring, pixel));
            // The play mark, a little right of centre so it looks centred.
            let play = coverage(
                triangle(u, v, (0.445, 0.375), (0.445, 0.625), (0.64, 0.5)) - 0.022,
                pixel,
            );
            rgb = mix(rgb, [255.0, 255.0, 255.0], play);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "values are clamped to 0–255"
            )]
            let byte = |c: f32| c.round().clamp(0.0, 255.0) as u8;
            pixels.extend_from_slice(&[
                byte(rgb[0]),
                byte(rgb[1]),
                byte(rgb[2]),
                byte(tile * 255.0),
            ]);
        }
    }
    pixels
}

/// The icon as a PNG file.
///
/// # Errors
/// Fails when it can't be encoded.
#[cfg_attr(
    all(not(test), any(windows, target_os = "macos")),
    expect(dead_code, reason = "Linux only")
)]
pub fn png(size: u32) -> anyhow::Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut out,
        &rgba(size, 0.04),
        size,
        size,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )?;
    Ok(out.into_inner())
}

/// The window and dock icon.
#[must_use]
pub fn icon_data() -> eframe::egui::IconData {
    let size = 512;
    eframe::egui::IconData {
        rgba: rgba(size, 0.09),
        width: size,
        height: size,
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        (b[0] - a[0]).mul_add(t, a[0]),
        (b[1] - a[1]).mul_add(t, a[1]),
        (b[2] - a[2]).mul_add(t, a[2]),
    ]
}

/// How much of a pixel lies inside a shape, from its signed distance (in tile
/// units) and the tile's size in pixels: a one-pixel soft edge.
fn coverage(distance: f32, pixel: f32) -> f32 {
    distance.mul_add(-pixel, 0.5).clamp(0.0, 1.0)
}

/// Signed distance to an arc of `radius` and half-thickness `half_width` with
/// round ends, sweeping clockwise from the top by `sweep` radians; and how far
/// along the sweep the nearest point is, 0–1.
fn arc(x: f32, y: f32, radius: f32, half_width: f32, sweep: f32) -> (f32, f32) {
    let tau = std::f32::consts::TAU;
    // Clockwise from 12 o'clock, with y pointing down.
    let angle = x.atan2(-y).rem_euclid(tau);
    if angle <= sweep {
        return ((x.hypot(y) - radius).abs() - half_width, angle / sweep);
    }
    let start = x.hypot(y + radius);
    let end = radius
        .mul_add(-sweep.sin(), x)
        .hypot(radius.mul_add(sweep.cos(), y));
    if start < end {
        (start - half_width, 0.0)
    } else {
        (end - half_width, 1.0)
    }
}

/// Signed distance to a box of half-size `half` with corner radius `radius`.
fn rounded_box(x: f32, y: f32, half: f32, radius: f32) -> f32 {
    let qx = x.abs() - half + radius;
    let qy = y.abs() - half + radius;
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    outside + qx.max(qy).min(0.0) - radius
}

/// Signed distance to the triangle `a`, `b`, `c`.
#[expect(clippy::many_single_char_names, reason = "the usual names for points")]
fn triangle(x: f32, y: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    let dot = |p: (f32, f32), q: (f32, f32)| p.0.mul_add(q.0, p.1 * q.1);
    let sub = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0, p.1 - q.1);
    let cross = |p: (f32, f32), q: (f32, f32)| p.0.mul_add(q.1, -(p.1 * q.0));
    let p = (x, y);
    let edges = [(a, b), (b, c), (c, a)];
    let winding = cross(sub(b, a), sub(c, a)).signum();
    let mut nearest = f32::MAX;
    let mut inside = true;
    for (start, end) in edges {
        let edge = sub(end, start);
        let to_p = sub(p, start);
        let along = (dot(to_p, edge) / dot(edge, edge)).clamp(0.0, 1.0);
        let gap = (
            edge.0.mul_add(-along, to_p.0),
            edge.1.mul_add(-along, to_p.1),
        );
        nearest = nearest.min(dot(gap, gap));
        if cross(edge, to_p) * winding < 0.0 {
            inside = false;
        }
    }
    let distance = nearest.sqrt();
    if inside { -distance } else { distance }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_clear_and_the_middle_is_the_play_mark() {
        let size = 64;
        let pixels = rgba(size, 0.0);
        let at = |x: u32, y: u32| {
            let i = ((y * size + x) * 4) as usize;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        assert_eq!(at(0, 0)[3], 0, "rounded corner is transparent");
        assert_eq!(at(34, 32), [255, 255, 255, 255], "play mark is white");
        let ring = at(52, 32);
        assert_eq!(ring[3], 255);
        assert!(ring[0] > ring[1] && ring[0] > ring[2], "the ring is red");
        let tile = at(4, 32);
        assert!(tile[0] < 60 && tile[3] == 255, "the tile is dark");
    }

    #[test]
    fn the_png_opens_at_its_own_size() -> anyhow::Result<()> {
        let icon = image::load_from_memory(&png(48)?)?;
        assert_eq!((icon.width(), icon.height()), (48, 48));
        Ok(())
    }
}
