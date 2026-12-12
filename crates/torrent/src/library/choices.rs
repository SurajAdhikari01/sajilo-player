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
