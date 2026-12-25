//! A download slower than its video: how long to wait to watch without stops,
//! a lighter version to switch to, and a piece nobody has.

use std::time::Instant;

use super::Controller;
use super::view::{PaceChoice, PaceView};
use crate::engine::Engine;
use crate::planner;

/// What is known about whether the watched stream keeps up.
#[derive(Debug, Clone, Default)]
pub(super) struct Pace {
    /// Since when it has been falling behind.
    behind: Option<Instant>,
    /// The viewer chose to go on: don't ask again for this stream.
    left_alone: bool,
    /// Seconds to wait so that it plays to the end without stops.
    wait: Option<u32>,
    /// Since when a piece further on has been missing from everyone.
    gap: Option<Instant>,
}

/// Playback held until the download is far enough ahead.
#[derive(Debug)]
pub(super) struct Holding {
    /// What was playing.
    video: (String, usize),
    since: Instant,
}

impl Controller {
    /// What the player offers while the download can't keep up.
    pub(super) fn pace_view(&self) -> Option<PaceView> {
        let failover = self.failover.as_ref()?;
        let waiting = self.holding.is_some();
        let pace = &failover.pace;
        let since = pace.behind.map(|at| at.elapsed());
        if !waiting && (pace.left_alone || !planner::offers_wait(since, pace.wait)) {
            return None;
        }
        let same_video = self.streams.title_id == failover.request.title.id
            && self.streams.video_key == failover.request.video_key;
        let lighter = same_video
            .then(|| crate::streams::lighter(&self.streams.candidates, &failover.candidate))
            .flatten()
            .map(|candidate| Box::new((failover.request.clone(), candidate.clone())));
        Some(PaceView {
            waiting,
            wait_secs: pace.wait,
            lighter,
        })
    }

    /// The viewer answered the offer.
    pub(super) fn choose_pace(&mut self, choice: PaceChoice) {
        match choice {
            PaceChoice::Wait => {
                let (Some(player), Some(video)) = (&self.player, self.playing.clone()) else {
                    return;
                };
                if player.set_paused(true).is_ok() {
                    self.holding = Some(Holding {
                        video,
                        since: Instant::now(),
                    });
                }
            }
            PaceChoice::PlayNow => {
                if let Some(failover) = &mut self.failover {
                    failover.pace.left_alone = true;
                }
                self.stop_holding(true);
            }
        }
    }

    /// Ends the wait; plays on when `play` and it is still the same video.
    fn stop_holding(&mut self, play: bool) {
        let Some(holding) = self.holding.take() else {
            return;
        };
        if play
            && self.playing.as_ref() == Some(&holding.video)
            && let Some(player) = &self.player
            && let Err(e) = player.set_paused(false)
        {
            tracing::warn!(error = %e, "playing on after the wait");
        }
    }

    /// Works out the wait once a second, and plays on when it is over. Fails
    /// over before a piece that nobody has.
    pub(super) async fn update_pace(&mut self) -> anyhow::Result<()> {
        let (position, duration, paused) = self.player.as_ref().map_or((0.0, 0.0, true), |p| {
            let state = p.state();
            let state = state.borrow();
            (state.position, state.duration, state.paused)
        });
        if let Some(holding) = &self.holding {
            let settled = holding.since.elapsed().as_secs() >= 2;
            if self.playing.as_ref() != Some(&holding.video) {
                self.holding = None;
            } else if self.failover.is_none() {
                // All of it is here.
                self.stop_holding(true);
            } else if settled && !paused {
                // The viewer pressed play themselves.
                self.choose_pace(PaceChoice::PlayNow);
            }
        }
        if !self.position_trusted || duration <= 0.0 {
            return Ok(());
        }
        let Some((show, file)) = self.failover.as_ref().and_then(|f| f.loaded.clone()) else {
            return Ok(());
        };
        let Some(loaded) = self.loaded.get(&show) else {
            return Ok(());
        };
        let len = loaded
            .videos
            .iter()
            .find(|v| v.file_id == file)
            .map(|v| v.len);
        let Some(len) = len.filter(|len| *len > 0) else {
            return Ok(());
        };
        let head = planner::byte_at(position, duration, len);
        let gap = if Engine::web_seed_urls(&loaded.handle, file).is_empty() {
            Engine::missing_from_everyone(&loaded.handle, file, head)
        } else {
            None
        };
        let Some(failover) = &mut self.failover else {
            return Ok(());
        };
        let left = len.saturating_sub(failover.bytes).min(len - head);
        let pace = &mut failover.pace;
        pace.wait = planner::wait_to_finish(left, failover.rate, duration - position);
        pace.behind = failover
            .behind
            .then(|| pace.behind.unwrap_or_else(Instant::now));
        pace.gap = gap.map(|_| pace.gap.unwrap_or_else(Instant::now));
        let ready = pace.wait == Some(0);
        let missing_for = pace.gap.map(|at| at.elapsed());
        if ready {
            self.stop_holding(true);
        }
        if let (Some(gap), Some(missing_for)) = (gap, missing_for)
            && planner::leave_before_gap(
                planner::secs_at(gap, duration, len) - position,
                missing_for,
            )
            && crate::streams::best(&self.streams.candidates).is_some()
        {
            self.pending_seek_after_start = Some((position - 2.0).max(0.0));
            self.holding = None;
            return self.fail_over(planner::Stall::Incomplete).await;
        }
        Ok(())
    }
}
