//! What is being watched right now, here and on a TV, and for how long: each
//! sitting becomes one entry of the watch history when it ends.

use std::time::{Duration, Instant};

use crate::library::{WatchEvent, now_secs};

use super::Controller;

/// Positions further apart than this have a pause between them. A TV tells its
/// position every few seconds, the player many times a second.
const TOGETHER: Duration = Duration::from_secs(12);

/// A video not moving for this long was left.
const LEFT: Duration = Duration::from_secs(600);

/// Shorter looks aren't kept.
const WORTH_KEEPING_SECS: u64 = 20;

/// One profile watching one video.
#[derive(Debug)]
pub(super) struct Sitting {
    profile: String,
    title: String,
    key: String,
    watched: Duration,
    last: (Instant, f64),
}

impl Sitting {
    /// The video is at `secs` now. Time counts while the picture moves on, at
    /// any speed; a pause or a jump adds nothing.
    fn at(&mut self, now: Instant, secs: f64) {
        let gap = now.saturating_duration_since(self.last.0);
        let moved = secs - self.last.1;
        if gap <= TOGETHER && moved > 0.0 && moved <= gap.as_secs_f64().mul_add(4.0, 2.0) {
            self.watched += gap;
        }
        if moved != 0.0 {
            self.last = (now, secs);
        }
    }

    fn into_event(self, finished: bool) -> Option<WatchEvent> {
        let secs_watched = self.watched.as_secs();
        (finished || secs_watched >= WORTH_KEEPING_SECS).then_some(WatchEvent {
            profile: self.profile,
            title: self.title,
            key: self.key,
            at: now_secs(),
            secs_watched,
            finished,
        })
    }
}

impl Controller {
    /// `profile` watches video `key` of `title`, now at `secs`.
    pub(super) fn watching(&mut self, profile: &str, title: &str, key: &str, secs: f64) {
        let now = Instant::now();
        if let Some(sitting) = self
            .sittings
            .iter_mut()
            .find(|s| s.profile == profile && s.title == title && s.key == key)
        {
            sitting.at(now, secs);
        } else {
            self.sittings.push(Sitting {
                profile: profile.to_owned(),
                title: title.to_owned(),
                key: key.to_owned(),
                watched: Duration::ZERO,
                last: (now, secs),
            });
        }
    }

    /// `profile` stopped watching a video, or saw its end.
    pub(super) fn sitting_over(&mut self, profile: &str, title: &str, key: &str, finished: bool) {
        let place = self
            .sittings
            .iter()
            .position(|s| s.profile == profile && s.title == title && s.key == key);
        let sitting = place.map_or_else(
            || Sitting {
                profile: profile.to_owned(),
                title: title.to_owned(),
                key: key.to_owned(),
                watched: Duration::ZERO,
                last: (Instant::now(), 0.0),
            },
            |i| self.sittings.swap_remove(i),
        );
        self.keep_sitting(sitting, finished);
    }

    /// Ends the sittings nothing was heard of for a while; all of them when
    /// `all` is set.
    pub(super) fn end_sittings(&mut self, all: bool) {
        while let Some(i) = self
            .sittings
            .iter()
            .position(|s| all || s.last.0.elapsed() >= LEFT)
        {
            let sitting = self.sittings.swap_remove(i);
            self.keep_sitting(sitting, false);
        }
    }

    fn keep_sitting(&mut self, sitting: Sitting, finished: bool) {
        if let Some(event) = sitting.into_event(finished) {
            self.library
                .record_watch_event(event, self.private.is_some());
            self.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sitting(start: Instant) -> Sitting {
        Sitting {
            profile: "me".to_owned(),
            title: "tt1".to_owned(),
            key: "movie".to_owned(),
            watched: Duration::ZERO,
            last: (start, 100.0),
        }
    }

    #[test]
    fn counts_only_while_the_picture_moves() {
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut s = sitting(start);
        s.at(at(1), 101.0);
        s.at(at(6), 106.0);
        assert_eq!(s.watched, Duration::from_secs(6));
        // Paused all night, still telling its position now and then.
        s.at(at(20), 106.0);
        s.at(at(30_000), 106.0);
        s.at(at(30_001), 107.0);
        assert_eq!(s.watched, Duration::from_secs(6));
        s.at(at(30_002), 108.0);
        assert_eq!(s.watched, Duration::from_secs(7));
        // A jump adds nothing; double speed counts as the time it took.
        s.at(at(30_003), 900.0);
        s.at(at(30_004), 902.0);
        assert_eq!(s.watched, Duration::from_secs(8));
        s.at(at(30_005), 10.0);
        assert_eq!(s.watched, Duration::from_secs(8));
    }

    #[test]
    fn a_short_look_is_not_history_unless_it_finished() {
        let now = Instant::now();
        assert!(sitting(now).into_event(false).is_none());
        assert!(sitting(now).into_event(true).is_some_and(|e| e.finished));
        let mut s = sitting(now);
        s.watched = Duration::from_secs(25);
        assert!(s.into_event(false).is_some_and(|e| e.secs_watched == 25));
    }
}
