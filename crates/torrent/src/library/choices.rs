//! Settings shown as one choice that are stored as several fields.
//!
//! Settings pairs such as "Spoiler shield" and "Also hide episode titles" read
//! as one choice with three answers. The stored fields stay as they are, so
//! older libraries load unchanged; these types translate both ways.

use super::Settings;

/// What happens when an episode ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Autoplay {
    /// Stop at the end.
    Off,
    /// Play the next episode once this one ends.
    AtEnd,
    /// Count down this many seconds from the credits, then play the next one.
    Countdown(u32),
}

impl Autoplay {
    /// The answers offered, in order, with their labels.
    pub const CHOICES: [(Self, &'static str); 5] = [
        (Self::Off, "Off"),
        (Self::AtEnd, "At the end"),
        (Self::Countdown(5), "5 s"),
        (Self::Countdown(10), "10 s"),
        (Self::Countdown(15), "15 s"),
    ];

    /// The choice `settings` hold.
    #[must_use]
    pub const fn of(settings: &Settings) -> Self {
        match (settings.autoplay_next, settings.next_countdown) {
            (false, _) => Self::Off,
            (true, 0) => Self::AtEnd,
            (true, secs) => Self::Countdown(secs),
        }
    }

    /// Stores this choice. Turning autoplay off keeps the countdown length,
    /// so turning it back on restores it.
    pub const fn apply(self, settings: &mut Settings) {
        match self {
            Self::Off => settings.autoplay_next = false,
            Self::AtEnd => {
                settings.autoplay_next = true;
                settings.next_countdown = 0;
            }
            Self::Countdown(secs) => {
                settings.autoplay_next = true;
                settings.next_countdown = secs;
            }
        }
    }
}

/// How much of an unwatched episode is hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spoilers {
    /// Show everything.
    Off,
    /// Dim stills and hide synopses.
    HideStills,
    /// Also show "Episode N" instead of the episode's name.
    HideTitles,
}

impl Spoilers {
    /// The answers offered, in order, with their labels.
    pub const CHOICES: [(Self, &'static str); 3] = [
        (Self::Off, "Off"),
        (Self::HideStills, "Hide pictures"),
        (Self::HideTitles, "Hide pictures and titles"),
    ];

    /// The choice `settings` hold.
    #[must_use]
    pub const fn of(settings: &Settings) -> Self {
        match (settings.spoiler_shield, settings.spoiler_hide_titles) {
            (false, _) => Self::Off,
            (true, false) => Self::HideStills,
            (true, true) => Self::HideTitles,
        }
    }

    /// Stores this choice.
    pub const fn apply(self, settings: &mut Settings) {
        settings.spoiler_shield = !matches!(self, Self::Off);
        settings.spoiler_hide_titles = matches!(self, Self::HideTitles);
    }
}

/// How far ahead of the episode being watched to download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ahead {
    /// This many episodes after the current one.
    Episodes(usize),
    /// Every episode, in the background.
    WholeShow,
}

impl Ahead {
    /// The answers offered, in order, with their labels.
    pub const CHOICES: [(Self, &'static str); 5] = [
        (Self::Episodes(0), "None"),
        (Self::Episodes(1), "1"),
        (Self::Episodes(2), "2"),
        (Self::Episodes(3), "3"),
        (Self::WholeShow, "Whole show"),
    ];

    /// The choice `settings` hold.
    #[must_use]
    pub const fn of(settings: &Settings) -> Self {
        if settings.prefetch_whole_show {
            Self::WholeShow
        } else {
            Self::Episodes(settings.lookahead)
        }
    }

    /// Stores this choice. "Whole show" keeps the episode count, so choosing
    /// a number again later starts from a sensible place.
    pub const fn apply(self, settings: &mut Settings) {
        match self {
            Self::Episodes(n) => {
                settings.prefetch_whole_show = false;
                settings.lookahead = n;
            }
            Self::WholeShow => settings.prefetch_whole_show = true,
        }
    }
}

/// What happens over intros and recaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntroSkip {
    /// Play them; no Skip button (S still skips).
    Off,
    /// Show a Skip button.
    Button,
    /// Jump past them without asking.
    Auto,
}

impl IntroSkip {
    /// The answers offered, in order, with their labels.
    pub const CHOICES: [(Self, &'static str); 3] = [
        (Self::Off, "Off"),
        (Self::Button, "Show a button"),
        (Self::Auto, "Automatically"),
    ];

    /// The choice `settings` hold. Skipping by itself wins over a hidden button.
    #[must_use]
    pub const fn of(settings: &Settings) -> Self {
        match (settings.auto_skip, settings.skip_button) {
            (true, _) => Self::Auto,
            (false, true) => Self::Button,
            (false, false) => Self::Off,
        }
    }

    /// Stores this choice. "Automatically" keeps the button for intros that
    /// playback starts in the middle of.
    pub const fn apply(self, settings: &mut Settings) {
        settings.auto_skip = matches!(self, Self::Auto);
        settings.skip_button = !matches!(self, Self::Off);
    }
}

/// How big the interface is drawn: a scale, or the tighter Compact spacing
/// at full size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterfaceSize {
    /// Tighter spacing at 100%.
    Compact,
    /// This percentage, with normal spacing.
    Percent(u32),
}

impl InterfaceSize {
    /// The answers offered, in order, with their labels.
    pub const CHOICES: [(Self, &'static str); 8] = [
        (Self::Compact, "Compact"),
        (Self::Percent(75), "75%"),
        (Self::Percent(90), "90%"),
        (Self::Percent(100), "100%"),
        (Self::Percent(110), "110%"),
        (Self::Percent(125), "125%"),
        (Self::Percent(150), "150%"),
        (Self::Percent(175), "175%"),
    ];

    /// The choice `settings` hold.
    #[must_use]
    pub fn of(settings: &Settings) -> Self {
        if settings.compact {
            Self::Compact
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "ui_scale is a small positive factor; rounded to a whole percent"
            )]
            let percent = (settings.ui_scale.max(0.0) * 100.0).round() as u32;
            Self::Percent(percent)
        }
    }

    /// Stores this choice.
    pub fn apply(self, settings: &mut Settings) {
        match self {
            Self::Compact => {
                settings.compact = true;
                settings.ui_scale = 1.0;
            }
            Self::Percent(percent) => {
                settings.compact = false;
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "percentages are small whole numbers"
                )]
                let scale = percent as f32 / 100.0;
                settings.ui_scale = scale;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autoplay_reads_every_stored_combination() {
        for autoplay_next in [false, true] {
            for next_countdown in [0, 5, 10, 15, 7] {
                let mut settings = Settings {
                    autoplay_next,
                    next_countdown,
                    ..Settings::default()
                };
                let choice = Autoplay::of(&settings);
                let before = settings.clone();
                choice.apply(&mut settings);
                assert_eq!(settings, before, "{choice:?} changes nothing it read");
            }
        }
    }

    #[test]
    fn autoplay_off_keeps_the_countdown_for_later() {
        let mut settings = Settings::default();
        Autoplay::Countdown(15).apply(&mut settings);
        Autoplay::Off.apply(&mut settings);
        assert_eq!(Autoplay::of(&settings), Autoplay::Off);
        settings.autoplay_next = true;
        assert_eq!(Autoplay::of(&settings), Autoplay::Countdown(15));
        Autoplay::AtEnd.apply(&mut settings);
        assert_eq!(settings.next_countdown, 0);
    }

    #[test]
    fn spoilers_round_trip() {
        for (choice, _) in Spoilers::CHOICES {
            let mut settings = Settings::default();
            choice.apply(&mut settings);
            assert_eq!(Spoilers::of(&settings), choice);
        }
        let stored = Settings {
            spoiler_shield: false,
            spoiler_hide_titles: true,
            ..Settings::default()
        };
        assert_eq!(Spoilers::of(&stored), Spoilers::Off);
    }

    #[test]
    fn download_ahead_round_trips_and_keeps_the_count() {
        for (choice, _) in Ahead::CHOICES {
            let mut settings = Settings::default();
            choice.apply(&mut settings);
            assert_eq!(Ahead::of(&settings), choice);
        }
        let mut settings = Settings {
            lookahead: 6,
            ..Settings::default()
        };
        assert_eq!(Ahead::of(&settings), Ahead::Episodes(6));
        Ahead::WholeShow.apply(&mut settings);
        assert_eq!(settings.lookahead, 6);
    }

    #[test]
    fn intro_skip_reads_every_stored_combination() {
        for auto_skip in [false, true] {
            for skip_button in [false, true] {
                let mut settings = Settings {
                    auto_skip,
                    skip_button,
                    ..Settings::default()
                };
                let choice = IntroSkip::of(&settings);
                choice.apply(&mut settings);
                assert_eq!(IntroSkip::of(&settings), choice);
            }
        }
        assert_eq!(IntroSkip::of(&Settings::default()), IntroSkip::Button);
        let mut settings = Settings::default();
        IntroSkip::Off.apply(&mut settings);
        assert!(!settings.auto_skip && !settings.skip_button);
    }

    #[test]
    fn interface_size_round_trips_and_compact_is_full_size() {
        for (choice, _) in InterfaceSize::CHOICES {
            let mut settings = Settings::default();
            choice.apply(&mut settings);
            assert_eq!(InterfaceSize::of(&settings), choice);
        }
        let mut settings = Settings {
            ui_scale: 1.25,
            ..Settings::default()
        };
        InterfaceSize::Compact.apply(&mut settings);
        assert!(settings.compact && (settings.ui_scale - 1.0).abs() < f32::EPSILON);
        InterfaceSize::Percent(90).apply(&mut settings);
        assert!(!settings.compact);
        assert_eq!(
            InterfaceSize::of(&Settings::default()),
            InterfaceSize::Percent(100)
        );
    }

    #[test]
    fn defaults_are_among_the_choices() {
        let settings = Settings::default();
        assert!(
            Autoplay::CHOICES
                .iter()
                .any(|(c, _)| *c == Autoplay::of(&settings))
        );
        assert!(
            Spoilers::CHOICES
                .iter()
                .any(|(c, _)| *c == Spoilers::of(&settings))
        );
        assert!(
            Ahead::CHOICES
                .iter()
                .any(|(c, _)| *c == Ahead::of(&settings))
        );
    }
}
