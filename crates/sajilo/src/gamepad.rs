//! Game controllers: a thread waits for one and passes on what is pressed, so
//! Sajilo can be used from the sofa. Costs nothing while none is connected.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use gilrs::{Axis, Button, EventType, Gilrs};

/// What a press asks for, whatever the controller calls the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Up,
    Down,
    Left,
    Right,
    /// The lower button: A, or ✕.
    Accept,
    /// The right button: B, or ○.
    Back,
    /// The left button: X, or □.
    Play,
    /// The upper button: Y, or △.
    Search,
    /// The buttons above the triggers.
    PageBack,
    PageOn,
    Start,
}

/// The first repeat of a held direction, then the ones after it.
const HOLD: Duration = Duration::from_millis(420);
const AGAIN: Duration = Duration::from_millis(110);
/// How far a stick must lean to count, and to have been let go.
const LEAN: f32 = 0.6;
const REST: f32 = 0.35;

/// The direction held, repeating like a key does.
#[derive(Debug, Default)]
struct Held {
    way: Option<(Press, Instant)>,
}

impl Held {
    /// A direction was pressed at `now`: it counts at once.
    fn press(&mut self, way: Press, now: Instant) {
        self.way = Some((way, now + HOLD));
    }

    const fn release(&mut self) {
        self.way = None;
    }

    /// The direction, when it is time for it to count again.
    fn due(&mut self, now: Instant) -> Option<Press> {
        let (way, next) = self.way.as_mut()?;
        if now < *next {
            return None;
        }
        *next = now + AGAIN;
        Some(*way)
    }
}

/// What moving a stick did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    To(Press),
    Rest,
}

/// The left stick, as directions.
#[derive(Debug, Default)]
struct Stick {
    x: f32,
    y: f32,
    way: Option<Press>,
}

impl Stick {
    /// Takes in a lean. `Some` when the direction changed.
    fn lean(&mut self, x: Option<f32>, y: Option<f32>) -> Option<Turn> {
        self.x = x.unwrap_or(self.x);
        self.y = y.unwrap_or(self.y);
        let far = self.x.abs().max(self.y.abs());
        let way = if far < REST {
            None
        } else if far < LEAN {
            // Between the two nothing changes, so a hand that trembles doesn't
            // press again and again.
            return None;
        } else if self.x.abs() > self.y.abs() {
            Some(if self.x > 0.0 {
                Press::Right
            } else {
                Press::Left
            })
        } else {
            Some(if self.y > 0.0 { Press::Up } else { Press::Down })
        };
        (way != self.way).then(|| {
            self.way = way;
            way.map_or(Turn::Rest, Turn::To)
        })
    }
}

/// What a button asks for.
const fn meaning(button: Button) -> Option<Press> {
    Some(match button {
        Button::DPadUp => Press::Up,
        Button::DPadDown => Press::Down,
        Button::DPadLeft => Press::Left,
        Button::DPadRight => Press::Right,
        Button::South => Press::Accept,
        Button::East => Press::Back,
        Button::West => Press::Play,
        Button::North => Press::Search,
        Button::LeftTrigger => Press::PageBack,
        Button::RightTrigger => Press::PageOn,
        Button::Start => Press::Start,
        _ => return None,
    })
}

const fn is_way(press: Press) -> bool {
    matches!(press, Press::Up | Press::Down | Press::Left | Press::Right)
}

/// Presses from any connected controller.
pub struct Gamepads {
    presses: Receiver<Press>,
}

impl Gamepads {
    /// Starts listening. `ctx` is woken for each press.
    pub fn listen(ctx: &egui::Context) -> Self {
        let (sender, presses) = channel();
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("gamepads".to_owned())
            .spawn(move || match Gilrs::new() {
                Ok(pads) => forward(pads, &sender, &ctx),
                Err(e) => tracing::info!(error = %e, "game controllers aren't available"),
            });
        if let Err(e) = started {
            tracing::warn!(error = %e, "listening for game controllers");
        }
        Self { presses }
    }

    /// What was pressed since the last time.
    pub fn take(&self) -> Vec<Press> {
        self.presses.try_iter().collect()
    }
}

fn forward(mut pads: Gilrs, sender: &Sender<Press>, ctx: &egui::Context) {
    let mut held = Held::default();
    let mut stick = Stick::default();
    loop {
        // Nothing held means nothing to repeat: sleep until something happens.
        let wait = held.way.is_some().then_some(Duration::from_millis(30));
        let event = pads.next_event_blocking(wait);
        let now = Instant::now();
        let press = match event.map(|e| e.event) {
            Some(EventType::ButtonPressed(button, _)) => meaning(button).inspect(|press| {
                if is_way(*press) {
                    held.press(*press, now);
                }
            }),
            Some(EventType::ButtonReleased(button, _)) => {
                if meaning(button).is_some_and(is_way) {
                    held.release();
                }
                None
            }
            Some(EventType::AxisChanged(axis, value, _)) => {
                let turned = match axis {
                    Axis::LeftStickX => stick.lean(Some(value), None),
                    Axis::LeftStickY => stick.lean(None, Some(value)),
                    _ => None,
                };
                match turned {
                    Some(Turn::To(way)) => {
                        held.press(way, now);
                        Some(way)
                    }
                    Some(Turn::Rest) => {
                        held.release();
                        None
                    }
                    None => None,
                }
            }
            Some(EventType::Disconnected) => {
                held.release();
                None
            }
            _ => None,
        };
        for press in press.into_iter().chain(held.due(now)) {
            if sender.send(press).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    }
}

/// The key that does in the player what `press` asks for; `None` for one that
/// means nothing there.
pub const fn player_key(press: Press) -> Option<egui::Key> {
    use egui::Key;
    Some(match press {
        Press::Up => Key::ArrowUp,
        Press::Down => Key::ArrowDown,
        Press::Left => Key::ArrowLeft,
        Press::Right => Key::ArrowRight,
        Press::Accept | Press::Play => Key::Space,
        // Subtitles on and off.
        Press::Search => Key::C,
        // Skip the opening; the next episode.
        Press::PageBack => Key::S,
        Press::PageOn => Key::N,
        Press::Start => Key::F,
        Press::Back => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_direction_repeats_after_a_moment() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut held = Held::default();
        assert_eq!(held.due(start), None);
        held.press(Press::Down, start);
        assert_eq!(held.due(after(100)), None);
        assert_eq!(held.due(after(430)), Some(Press::Down));
        assert_eq!(held.due(after(450)), None);
        assert_eq!(held.due(after(550)), Some(Press::Down));
        held.release();
        assert_eq!(held.due(after(2000)), None);
    }

    #[test]
    fn a_stick_counts_once_until_it_rests_or_turns() {
        let mut stick = Stick::default();
        assert_eq!(stick.lean(Some(0.4), None), None);
        assert_eq!(stick.lean(Some(0.9), None), Some(Turn::To(Press::Right)));
        assert_eq!(stick.lean(Some(0.5), None), None);
        assert_eq!(stick.lean(Some(0.8), None), None);
        assert_eq!(
            stick.lean(Some(0.1), Some(-0.9)),
            Some(Turn::To(Press::Down))
        );
        assert_eq!(stick.lean(None, Some(0.0)), Some(Turn::Rest));
        assert_eq!(stick.lean(None, Some(0.0)), None);
    }

    #[test]
    fn every_button_but_back_has_a_key_in_the_player() {
        assert_eq!(player_key(Press::Accept), Some(egui::Key::Space));
        assert_eq!(player_key(Press::Back), None);
    }
}
