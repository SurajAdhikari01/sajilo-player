//! One direction per scroll gesture, everywhere in the app.
//!
//! A trackpad swipe is never perfectly straight: a sideways swipe over a row of
//! posters also carries a little up-and-down, which moved the page under the
//! row. The direction is chosen from a gesture's first movement and the other
//! one is dropped from the raw input, before egui smooths it, until the gesture
//! (with its momentum) ends.

use eframe::egui::{self, TouchPhase, Vec2};

/// Without a new event for this long, the next movement starts a new gesture.
/// macOS momentum events arrive well within it.
const GESTURE_GAP: f64 = 0.2;

/// The direction the current gesture is locked to.
#[derive(Default)]
pub struct ScrollLock {
    /// `Some(true)` sideways, `Some(false)` up and down, `None` not decided.
    sideways: Option<bool>,
    last: f64,
}

impl ScrollLock {
    /// `delta` with the gesture's other direction removed.
    pub fn filter(&mut self, delta: Vec2, phase: TouchPhase, now: f64) -> Vec2 {
        if phase == TouchPhase::Start || now - self.last > GESTURE_GAP {
            self.sideways = None;
        }
        self.last = now;
        if delta == Vec2::ZERO {
            return delta;
        }
        let sideways = *self
            .sideways
            .get_or_insert_with(|| delta.x.abs() > delta.y.abs());
        if sideways {
            Vec2::new(delta.x, 0.0)
        } else {
            Vec2::new(0.0, delta.y)
        }
    }

    /// Applies [`Self::filter`] to every wheel event of a frame's input.
    pub fn apply(&mut self, raw: &mut egui::RawInput) {
        let now = raw.time.unwrap_or(self.last);
        for event in &mut raw.events {
            if let egui::Event::MouseWheel { delta, phase, .. } = event {
                *delta = self.filter(*delta, *phase, now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sideways_swipe_never_moves_the_page() {
        let mut lock = ScrollLock::default();
        let first = lock.filter(Vec2::new(-12.0, 3.0), TouchPhase::Start, 1.0);
        assert_eq!(first, Vec2::new(-12.0, 0.0));
        // It drifts, even mostly downward: still sideways only.
        let drift = lock.filter(Vec2::new(-2.0, 6.0), TouchPhase::Move, 1.02);
        assert_eq!(drift, Vec2::new(-2.0, 0.0));
        // Momentum after the fingers lift belongs to the same gesture.
        let glide = lock.filter(Vec2::new(-1.0, 1.0), TouchPhase::Move, 1.15);
        assert_eq!(glide, Vec2::new(-1.0, 0.0));
    }

    #[test]
    fn the_next_gesture_picks_again() {
        let mut lock = ScrollLock::default();
        lock.filter(Vec2::new(-12.0, 3.0), TouchPhase::Start, 1.0);
        // A pause, then a vertical swipe without a Start (a mouse wheel).
        let down = lock.filter(Vec2::new(0.5, 20.0), TouchPhase::Move, 2.0);
        assert_eq!(down, Vec2::new(0.0, 20.0));
        // A new trackpad gesture right away also picks again.
        let side = lock.filter(Vec2::new(9.0, 1.0), TouchPhase::Start, 2.05);
        assert_eq!(side, Vec2::new(9.0, 0.0));
    }

    #[test]
    fn an_empty_start_waits_for_movement() {
        let mut lock = ScrollLock::default();
        assert_eq!(lock.filter(Vec2::ZERO, TouchPhase::Start, 1.0), Vec2::ZERO);
        let side = lock.filter(Vec2::new(5.0, 1.0), TouchPhase::Move, 1.01);
        assert_eq!(side, Vec2::new(5.0, 0.0));
    }
}
