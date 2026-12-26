//! Big-screen mode: for a TV across the room, with everything larger, a bold
//! ring around what is chosen, and a game controller or the arrow keys to move.

use eframe::egui::{self, Key, Modifiers};

use super::{SajiloApp, Screen, VideoMode, ViewportCommand, access};
use crate::gamepad::{Gamepads, Press, player_key};

/// How much larger everything gets.
const LARGER: f32 = 1.4;
/// The narrowest page that still fits its cards, in points.
const NARROWEST: f32 = 1080.0;
/// The narrowest window, in points, that a larger size may leave: the sidebar
/// takes 248 of them.
const LEAST_WINDOW: f32 = 800.0;

/// The pages the buttons above the triggers step through.
const PAGES: [Screen; 7] = [
    Screen::Home,
    Screen::Series,
    Screen::Movies,
    Screen::Tv,
    Screen::Library,
    Screen::Watchlist,
    Screen::Downloads,
];

/// The interface size for a window `width` points wide at 100%: larger in
/// big-screen mode, as far as the pages still fit. In a small window a large
/// size is held back, or the sidebar would leave no room for the page.
pub fn zoom(size: f32, big: bool, width: f32) -> f32 {
    let size = size.clamp(0.75, 1.75);
    if !big {
        let most = ((width / LEAST_WINDOW) * 20.0).floor() / 20.0;
        return size.min(most.max(1.0));
    }
    let fits = (width / NARROWEST).max(size);
    // In steps, so resizing the window doesn't lay everything out anew for
    // every pixel.
    ((size * LARGER).min(fits) * 20.0).floor() / 20.0
}

/// The page `step` pages after `now`; from any other page, the first or last.
fn page_after(now: &Screen, step: isize) -> Screen {
    let last = PAGES.len().cast_signed() - 1;
    let at = PAGES
        .iter()
        .position(|p| p == now)
        .map_or(if step > 0 { 0 } else { last }, |i| {
            (i.cast_signed() + step).rem_euclid(last + 1)
        });
    PAGES
        .get(at.cast_unsigned())
        .cloned()
        .unwrap_or(Screen::Home)
}

impl SajiloApp {
    /// Fills the screen when big-screen mode comes on, and gives the window
    /// back when it goes off.
    pub(super) fn apply_big_screen(&mut self, ctx: &egui::Context, on: bool) {
        let was = self.big_screen.replace(on);
        if was == Some(on) || (was.is_none() && !on) {
            return;
        }
        access::set_big(ctx, on);
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
    }

    /// Turns what was pressed on a game controller into keys, or does it.
    pub(super) fn take_presses(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let presses = self
            .gamepads
            .get_or_insert_with(|| Gamepads::listen(ctx))
            .take();
        // The keys are the player's while the video has the page or the screen.
        let playing = matches!(self.motion.mode, Some(VideoMode::Full | VideoMode::Page));
        for press in presses {
            let key = match press {
                Press::Back => {
                    if self.fullscreen
                        || self.popped.is_some()
                        || self.add_open
                        || egui::Popup::is_any_open(ctx)
                        || ctx.egui_wants_keyboard_input()
                    {
                        Some(Key::Escape)
                    } else {
                        self.back_or_home();
                        None
                    }
                }
                press if playing => player_key(press),
                Press::Up => Some(Key::ArrowUp),
                Press::Down => Some(Key::ArrowDown),
                Press::Left => Some(Key::ArrowLeft),
                Press::Right => Some(Key::ArrowRight),
                Press::Accept => Some(Key::Enter),
                Press::Search => Some(Key::Slash),
                Press::PageBack | Press::PageOn => {
                    let step = if press == Press::PageOn { 1 } else { -1 };
                    self.go(page_after(&self.screen, step));
                    None
                }
                // The mini player's.
                Press::Play => {
                    if let Some(mpv) = self.mpv {
                        mpv.command("cycle", &["pause"]);
                    }
                    None
                }
                Press::Start => {
                    self.go(Screen::Home);
                    None
                }
            };
            access::moved_by_keys(ctx);
            if let Some(key) = key {
                for pressed in [true, false] {
                    input.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_larger_as_far_as_the_pages_fit() {
        let near = |a: f32, b: f32| (a - b).abs() < 0.001;
        assert!(near(zoom(1.0, false, 1920.0), 1.0));
        assert!(near(zoom(1.0, true, 1920.0), 1.4));
        // A small window keeps its size.
        assert!(near(zoom(1.0, true, 900.0), 1.0));
        assert!(near(zoom(1.0, true, 1300.0), 1.2));
        assert!(near(zoom(9.0, false, 1920.0), 1.75));
        // A large size waits for a window with room for it.
        assert!(near(zoom(1.75, false, 900.0), 1.1));
        assert!(near(zoom(1.75, false, 1440.0), 1.75));
        assert!(near(zoom(0.75, false, 900.0), 0.75));
    }

    #[test]
    fn the_shoulder_buttons_go_round_the_pages() {
        assert_eq!(page_after(&Screen::Home, 1), Screen::Series);
        assert_eq!(page_after(&Screen::Home, -1), Screen::Downloads);
        assert_eq!(page_after(&Screen::Downloads, 1), Screen::Home);
        assert_eq!(page_after(&Screen::Settings, 1), Screen::Home);
        assert_eq!(page_after(&Screen::Settings, -1), Screen::Downloads);
    }
}
