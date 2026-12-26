//! One log line per play: how long from Play to the first picture, and when
//! each step before it was done.

use std::time::Instant;

use super::Controller;

pub(super) struct PlayLog {
    since: Instant,
    steps: Vec<(&'static str, u128)>,
}

impl PlayLog {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            steps: Vec::new(),
        }
    }

    /// Notes that `step` is done `ms` in; only its first time counts.
    fn mark(&mut self, step: &'static str, ms: u128) {
        if self.steps.iter().all(|(s, _)| *s != step) {
            self.steps.push((step, ms));
        }
    }

    /// Every step with its time, such as `streams 640 ms, file list 1900 ms`.
    fn line(&self) -> String {
        self.steps
            .iter()
            .map(|(step, ms)| format!("{step} {ms} ms"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Controller {
    /// The viewer pressed Play: the clock starts.
    pub(super) fn play_pressed(&mut self) {
        self.play_log = Some(PlayLog::new());
    }

    /// A step on the way to the first picture is done.
    pub(super) fn play_step(&mut self, step: &'static str) {
        if let Some(log) = self.play_log.as_mut() {
            log.mark(step, log.since.elapsed().as_millis());
        }
    }

    /// The first picture is on screen.
    pub(super) fn play_shown(&mut self) {
        if let Some(log) = self.play_log.take() {
            tracing::info!(
                ms = log.since.elapsed().as_millis(),
                steps = log.line(),
                "play to first picture"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PlayLog;

    #[test]
    fn each_step_is_logged_once_in_the_order_it_came() {
        let mut log = PlayLog::new();
        log.mark("streams", 640);
        log.mark("file list", 1900);
        log.mark("streams", 4000);
        assert_eq!(log.line(), "streams 640 ms, file list 1900 ms");
    }
}
