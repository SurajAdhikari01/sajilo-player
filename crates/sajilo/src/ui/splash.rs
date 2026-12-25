//! The opening: "Sajilo" writes itself, its letters slide into the S, and the
//! S gives way to Home. Home loads and draws underneath the whole time, so
//! nothing waits for this; a click or a key ends it at once.

use crate::ui::i18n::tf;
use eframe::egui::{
    self, Align2, Color32, FontId, Galley, Id, LayerId, Order, Pos2, Rect, Sense, pos2, vec2,
};

use super::theme::{self, ACCENT};

/// Who made the app, shown here and at the end of Settings.
pub const DEVELOPER: &str = "Suraj Adhikari";

const WORD: &str = "Sajilo";
/// Each letter starts this long after the one before it.
const STAGGER: f32 = 0.05;
/// How long one letter takes to appear.
const LETTER: f32 = 0.28;
/// When the letters start sliding into the S, and how long that takes.
const GATHER_AT: f32 = 0.75;
const GATHER: f32 = 0.38;
/// The shortest the opening lasts before it lifts.
const SHOWN_FOR: f32 = 1.2;
/// The longest it waits for the library; past it Home shows its own state.
const WAIT_MAX: f32 = 6.0;
const LIFT: f32 = 0.26;
/// The most one frame moves it on, so a slow first frame doesn't skip it.
const STEP_MAX: f32 = 0.05;

/// The opening while it plays.
#[derive(Debug, Clone, Copy, Default)]
pub struct Splash {
    /// Seconds shown.
    at: f32,
    /// Seconds since it began to lift.
    lifting: Option<f32>,
}

impl Splash {
    /// Moves on by `dt` seconds; returns whether it is over. It lifts once the
    /// word has played and the library has `loaded`, or at once when `skip`ped.
    fn advance(&mut self, dt: f32, loaded: bool, skip: bool, still: bool) -> bool {
        let dt = dt.clamp(0.0, STEP_MAX);
        self.at += dt;
        if let Some(lifting) = &mut self.lifting {
            *lifting += dt;
        } else {
            let shown_for = if still { 0.0 } else { SHOWN_FOR };
            if skip || (loaded && self.at >= shown_for) || self.at >= WAIT_MAX {
                self.lifting = Some(0.0);
            }
        }
        self.lifting.is_some_and(|l| l >= LIFT)
    }

    /// How much of the opening still covers Home, 1 to 0.
    fn cover(&self) -> f32 {
        1.0 - ease(self.lifting.unwrap_or(0.0) / LIFT)
    }

    /// Draws one frame over everything; returns whether the opening is over.
    pub fn show(&mut self, ctx: &egui::Context, loaded: bool) -> bool {
        let screen = ctx.content_rect();
        // It takes the clicks, so none reaches what is still hidden.
        let clicked = egui::Area::new(Id::NULL.with("splash"))
            .order(Order::Tooltip)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_rect(screen, Sense::click_and_drag())
                    .is_pointer_button_down_on()
            })
            .inner;
        let (dt, key) = ctx.input(|i| {
            let key = i
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }));
            (i.unstable_dt, key)
        });
        let still = theme::reduce_motion();
        if self.advance(dt, loaded, clicked || key, still) {
            ctx.request_repaint();
            return true;
        }
        self.paint(ctx, screen, still);
        ctx.request_repaint();
        false
    }

    fn paint(&self, ctx: &egui::Context, screen: Rect, still: bool) {
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::NULL.with("splash")));
        let cover = self.cover();
        painter.rect_filled(screen, 0.0, theme::bg().gamma_multiply(cover));

        let size = (screen.width() * 0.085).clamp(56.0, 116.0);
        let font = FontId::new(size, theme::bold());
        let letters: Vec<std::sync::Arc<Galley>> = WORD
            .chars()
            .map(|c| painter.layout_no_wrap(c.to_string(), font.clone(), Color32::PLACEHOLDER))
            .collect();
        let gaps = -0.02 * size;
        let whole: f32 = letters.iter().map(|g| g.size().x + gaps).sum::<f32>() - gaps;
        let s_width = letters.first().map_or(0.0, |g| g.size().x);
        let gathered = if still { 1.0 } else { gather(self.at) };
        // The word's middle, then the S's own, stays in the middle of the window.
        let left = screen.center().x - egui::lerp(whole..=s_width, gathered) / 2.0;
        let top = size.mul_add(-0.62, screen.center().y);

        let mut x = 0.0f32;
        for (i, galley) in letters.iter().enumerate() {
            let seen = if still { 1.0 } else { appear(self.at, i) };
            let (alpha, color) = if i == 0 {
                (seen, mix(theme::text(), ACCENT, gathered))
            } else {
                // Gone before they pile up on the S.
                (seen * gathered.mul_add(-1.35, 1.0).max(0.0), theme::text())
            };
            let at = pos2(
                x.mul_add(1.0 - gathered, left),
                (1.0 - seen).mul_add(size * 0.16, top),
            );
            if alpha * cover > 0.0 {
                painter.galley(at, galley.clone(), color.gamma_multiply(alpha * cover));
            }
            x += galley.size().x + gaps;
        }

        credit(
            &painter,
            screen,
            if still { 1.0 } else { appear(self.at, 6) } * cover,
        );
    }
}

fn credit(painter: &egui::Painter, screen: Rect, alpha: f32) {
    let at: Pos2 = screen.center_bottom() - vec2(0.0, 34.0);
    painter.text(
        at,
        Align2::CENTER_BOTTOM,
        tf(format!("Developed by {DEVELOPER}")),
        FontId::new(13.0, theme::medium()),
        theme::muted().gamma_multiply(alpha),
    );
}

/// How far letter `i` has appeared after `at` seconds, 0 to 1.
fn appear(at: f32, i: usize) -> f32 {
    ease(STAGGER.mul_add(-(i as f32), at) / LETTER)
}

/// How far the letters have slid into the S after `at` seconds, 0 to 1.
fn gather(at: f32) -> f32 {
    let t = ((at - GATHER_AT) / GATHER).clamp(0.0, 1.0);
    // Slow, fast, slow: the letters leave gently and settle.
    t * t * 2.0f32.mul_add(-t, 3.0)
}

/// Fast, then settling.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn mix(from: Color32, to: Color32, t: f32) -> Color32 {
    from.lerp_to_gamma(to, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds the opening lasts when the library is there after `loaded_at`.
    fn length(loaded_at: f32, still: bool) -> f32 {
        let mut splash = Splash::default();
        let mut now = 0.0;
        while !splash.advance(1.0 / 60.0, now >= loaded_at, false, still) {
            now += 1.0 / 60.0;
            assert!(now < 10.0, "it must end by itself");
        }
        now
    }

    #[test]
    fn a_loaded_library_never_waits_long() {
        assert!(length(0.0, false) < 1.6);
        assert!(length(0.0, true) < 0.4, "no show with reduced motion");
    }

    #[test]
    fn it_waits_for_the_library_but_not_forever() {
        let slow = length(3.0, false);
        assert!((3.0..3.5).contains(&slow));
        assert!(length(f32::INFINITY, false) < WAIT_MAX + 0.5);
    }

    #[test]
    fn a_click_ends_it_at_once() {
        let mut splash = Splash::default();
        assert!(!splash.advance(0.016, false, true, false));
        let mut frames = 0;
        while !splash.advance(0.016, false, false, false) {
            frames += 1;
            assert!(frames < 30);
        }
    }

    #[test]
    fn a_slow_first_frame_doesnt_skip_the_word() {
        let mut splash = Splash::default();
        assert!(!splash.advance(4.0, true, false, false));
        assert!(splash.at <= STEP_MAX && splash.lifting.is_none());
    }

    #[test]
    fn every_letter_is_in_before_they_gather() {
        assert!(appear(GATHER_AT, WORD.chars().count() - 1) >= 1.0);
        assert!(gather(GATHER_AT) <= 0.0);
        assert!(gather(SHOWN_FOR) >= 1.0);
    }
}
