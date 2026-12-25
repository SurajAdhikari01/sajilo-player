//! Keeps the picture's shape while the video moves between places.
//!
//! The last picture was drawn for the old place, black bars included. Until mpv
//! draws one for the new place, only the film itself is shown, at its own
//! shape, so nothing is ever squeezed or stretched on the way.

use eframe::egui::{Rect, Vec2, pos2, vec2};
use torrent::library::VideoFit;

/// The whole of a texture.
const WHOLE: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

/// Where something of `aspect` sits in `rect`, whole and centred.
pub(super) fn whole_in(rect: Rect, aspect: f32) -> Rect {
    let size = if rect.width() / rect.height().max(1.0) > aspect {
        vec2(rect.height() * aspect, rect.height())
    } else {
        vec2(rect.width(), rect.width() / aspect)
    };
    Rect::from_center_size(rect.center(), size)
}

/// Where in `rect` to draw a texture made for a place of `made` pixels, and
/// which part of it. `film` is the film's width over its height.
pub(super) fn placed(rect: Rect, made: Vec2, film: f64, fit: VideoFit) -> (Rect, Rect) {
    let made_aspect = made.x / made.y.max(1.0);
    let same_shape = rect.height().mul_add(-made_aspect, rect.width()).abs() < 1.0;
    if same_shape || fit == VideoFit::Stretch || made_aspect <= 0.0 {
        return (rect, WHOLE);
    }
    #[expect(clippy::cast_possible_truncation, reason = "a ratio near 1")]
    let film = film as f32;
    match fit {
        VideoFit::Fit if (0.2..=5.0).contains(&film) => {
            let part = whole_in(Rect::from_min_size(pos2(0.0, 0.0), made), film);
            let part = Rect::from_min_max(
                (part.min.to_vec2() / made).to_pos2(),
                (part.max.to_vec2() / made).to_pos2(),
            );
            (whole_in(rect, film), part)
        }
        // The film's shape isn't known yet.
        VideoFit::Fit => (whole_in(rect, made_aspect), WHOLE),
        // Filled to the edges: cut what doesn't fit, as mpv will.
        _ => {
            let aspect = rect.width() / rect.height().max(1.0);
            let part = whole_in(Rect::from_min_size(pos2(0.0, 0.0), made), aspect);
            let size = part.size() / made;
            (rect, Rect::from_center_size(WHOLE.center(), size))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILM: f32 = 2.39;

    /// Width over height at which the film ends up on screen.
    fn shown((on_screen, part): (Rect, Rect), made: Vec2) -> f32 {
        let pixels = part.size() * made;
        (on_screen.width() / pixels.x) / (on_screen.height() / pixels.y)
    }

    #[test]
    fn the_film_keeps_its_shape_all_the_way() {
        let made = vec2(1920.0, 1080.0);
        for size in [
            vec2(960.0, 540.0),
            vec2(1100.0, 700.0),
            vec2(1440.0, 900.0),
            vec2(300.0, 900.0),
        ] {
            let rect = Rect::from_min_size(pos2(20.0, 40.0), size);
            for fit in [VideoFit::Fit, VideoFit::Fill] {
                for film in [f64::from(FILM), 4.0 / 3.0, 0.0] {
                    let placed = placed(rect, made, film, fit);
                    assert!((shown(placed, made) - 1.0).abs() < 0.01, "{size:?} {fit:?}");
                    assert!(rect.expand(0.1).contains_rect(placed.0));
                }
            }
        }
    }

    #[test]
    fn the_old_bars_stay_behind() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0));
        let (on_screen, part) = placed(screen, vec2(1600.0, 900.0), f64::from(FILM), VideoFit::Fit);
        assert!((on_screen.width() / on_screen.height() - FILM).abs() < 0.01);
        assert!(part.top() > 0.1 && part.bottom() < 0.9);
        assert!(part.left().abs() < 0.001);
    }

    #[test]
    fn a_picture_made_for_the_place_is_drawn_as_it_is() {
        let rect = Rect::from_min_size(pos2(5.0, 5.0), vec2(800.0, 450.0));
        let made = vec2(1600.0, 900.0);
        assert_eq!(placed(rect, made, 2.39, VideoFit::Fit), (rect, WHOLE));
    }
}
