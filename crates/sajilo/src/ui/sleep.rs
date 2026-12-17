//! The sleep timer, and "Still watching?" after several episodes in a row
//! with nobody touching anything. Decisions only; the window draws the cards.

use std::time::{Duration, Instant};

/// How long before the sleep timer pauses that its card offers more time.
pub const WARN_BEFORE: Duration = Duration::from_secs(60);
/// What the card's snooze button adds.
pub const SNOOZE: Duration = Duration::from_secs(10 * 60);
/// The timer lengths the menu offers, in minutes.
pub const CHOICES: [u64; 5] = [15, 30, 45, 60, 90];

/// A sleep timer as the viewer set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SleepTimer {
    #[default]
    Off,
    /// Pause at this moment.
    At(Instant),
    /// Pause when this episode or film reaches its end credits (or its end).
    EndOfVideo,
}

/// What the timer asks for this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepTick {
    Nothing,
    /// Show the card: this long is left.
    Warn(Duration),
    /// Pause now and turn the timer off.
    Pause,
}

impl SleepTimer {
    /// A timer `minutes` from `now`.
    pub fn minutes(minutes: u64, now: Instant) -> Self {
        Self::At(now + Duration::from_secs(minutes * 60))
    }

    /// `position` and `end` are the video's seconds: `end` is where its credits
    /// start, else its length (0 when unknown).
    pub fn tick(self, now: Instant, position: f64, end: f64) -> SleepTick {
        match self {
            Self::At(deadline) => {
                let left = deadline.saturating_duration_since(now);
                if left.is_zero() {
                    SleepTick::Pause
                } else if left <= WARN_BEFORE {
                    SleepTick::Warn(left)
                } else {
                    SleepTick::Nothing
                }
            }
            // Pause a little before the very end so the next episode never starts.
            Self::EndOfVideo if end > 0.0 && position >= end - 2.0 => SleepTick::Pause,
            Self::Off | Self::EndOfVideo => SleepTick::Nothing,
        }
    }

    /// The timer with more time: from the deadline, or from now if it passed.
    pub fn snooze(self, now: Instant) -> Self {
        match self {
            Self::At(deadline) => Self::At(deadline.max(now) + SNOOZE),
            other => other,
        }
    }

    /// Minutes left, rounded up, for the menu.
    pub fn minutes_left(self, now: Instant) -> Option<u64> {
        match self {
            Self::At(deadline) => Some(
                deadline
                    .saturating_duration_since(now)
                    .as_secs()
                    .div_ceil(60),
            ),
            _ => None,
        }
    }
}

/// How dark the picture gets at most while Sajilo asks.
pub const MAX_DIM: f32 = 0.6;

/// How much to dim the picture with `left` until the sleep timer pauses:
/// nothing at the start of the warning, `MAX_DIM` at the end, so a viewer
/// who's still there notices.
pub fn dim_amount(left: Duration) -> f32 {
    let gone = 1.0 - left.as_secs_f32() / WARN_BEFORE.as_secs_f32();
    gone.clamp(0.0, 1.0) * MAX_DIM
}

/// Counts episodes that started on their own (autoplay) with no input from
/// the viewer, and says when to ask whether they are still there.
#[derive(Debug, Default)]
pub struct StillThere {
    /// What was playing last frame.
    playing: Option<(String, usize)>,
    /// Episodes started by autoplay since the viewer last did anything.
    autoplayed: u32,
    /// The question is on screen.
    pub asking: bool,
}

impl StillThere {
    /// Takes one frame: what plays, and whether the viewer pressed, clicked or
    /// scrolled. Returns true when the question should appear now.
    /// `limit` 0 never asks.
    pub fn observe(
        &mut self,
        playing: Option<&(String, usize)>,
        interacted: bool,
        limit: u32,
    ) -> bool {
        if interacted {
            self.autoplayed = 0;
        }
        let changed = playing != self.playing.as_ref();
        let next_of_same_show = matches!(
            (self.playing.as_ref(), playing),
            (Some((was, _)), Some((now, _))) if was == now
        );
        if changed {
            if next_of_same_show && !interacted {
                self.autoplayed += 1;
            } else if playing.is_none() || !next_of_same_show {
                // A new show, or stopped: the viewer chose that.
                self.autoplayed = 0;
            }
            self.playing = playing.cloned();
        }
        let ask = changed && limit > 0 && self.autoplayed >= limit && !self.asking;
        if ask {
            self.asking = true;
        }
        ask
    }

    /// The viewer answered.
    pub const fn answered(&mut self) {
        self.asking = false;
        self.autoplayed = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dims_slowly_through_the_warning() {
        assert!(super::dim_amount(super::WARN_BEFORE) <= 0.0);
        let half = super::dim_amount(super::WARN_BEFORE / 2);
        assert!(half > 0.25 && half < 0.35);
        assert!((super::dim_amount(Duration::ZERO) - super::MAX_DIM).abs() < f32::EPSILON);
    }

    #[test]
    fn warns_then_pauses_at_the_deadline() {
        let start = Instant::now();
        let timer = SleepTimer::minutes(30, start);
        assert_eq!(timer.tick(start, 0.0, 0.0), SleepTick::Nothing);
        let warn_at = start + Duration::from_secs(29 * 60 + 30);
        assert_eq!(
            timer.tick(warn_at, 0.0, 0.0),
            SleepTick::Warn(Duration::from_secs(30))
        );
        assert_eq!(
            timer.tick(start + Duration::from_secs(1800), 0.0, 0.0),
            SleepTick::Pause
        );
        assert_eq!(timer.minutes_left(start), Some(30));
        assert_eq!(SleepTimer::Off.tick(warn_at, 0.0, 0.0), SleepTick::Nothing);
    }

    #[test]
    fn snoozing_adds_ten_minutes() {
        let start = Instant::now();
        let timer = SleepTimer::minutes(1, start).snooze(start);
        assert_eq!(timer.minutes_left(start), Some(11));
        // Already past: ten minutes from now.
        let late = start + Duration::from_secs(120);
        assert_eq!(
            SleepTimer::minutes(1, start)
                .snooze(late)
                .minutes_left(late),
            Some(10)
        );
    }

    #[test]
    fn end_of_video_pauses_before_the_next_starts() {
        let now = Instant::now();
        let timer = SleepTimer::EndOfVideo;
        assert_eq!(timer.tick(now, 100.0, 1300.0), SleepTick::Nothing);
        assert_eq!(timer.tick(now, 1298.5, 1300.0), SleepTick::Pause);
        // Length not known yet.
        assert_eq!(timer.tick(now, 5.0, 0.0), SleepTick::Nothing);
    }

    fn ep(n: usize) -> (String, usize) {
        ("show".to_owned(), n)
    }

    #[test]
    fn asks_after_episodes_play_on_their_own() {
        let mut still = StillThere::default();
        assert!(!still.observe(Some(&ep(1)), true, 3));
        // Three episodes start by themselves.
        assert!(!still.observe(Some(&ep(2)), false, 3));
        assert!(!still.observe(Some(&ep(2)), false, 3));
        assert!(!still.observe(Some(&ep(3)), false, 3));
        assert!(still.observe(Some(&ep(4)), false, 3));
        assert!(still.asking);
        // Asked once only.
        assert!(!still.observe(Some(&ep(4)), false, 3));
        still.answered();
        assert!(!still.observe(Some(&ep(5)), false, 3));
    }

    #[test]
    fn any_input_starts_the_count_again() {
        let mut still = StillThere::default();
        still.observe(Some(&ep(1)), false, 2);
        still.observe(Some(&ep(2)), false, 2);
        // A key press during episode 2.
        still.observe(Some(&ep(2)), true, 2);
        assert!(!still.observe(Some(&ep(3)), false, 2));
        assert!(still.observe(Some(&ep(4)), false, 2));
    }

    #[test]
    fn never_asks_when_turned_off_or_for_a_new_show() {
        let mut still = StillThere::default();
        for n in 0..10 {
            assert!(!still.observe(Some(&ep(n)), false, 0));
        }
        let mut still = StillThere::default();
        still.observe(Some(&ep(1)), false, 1);
        assert!(!still.observe(Some(&("other".to_owned(), 1)), false, 1));
    }
}
