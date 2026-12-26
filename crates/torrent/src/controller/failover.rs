//! Watching a chosen torrent stream, and moving to the next one when it stalls.

use std::time::Instant;

use crate::library::{Blocked, now_secs};
use crate::planner::{Freeze, Stall, StreamWatch};
use crate::streams::Candidate;

use super::{Controller, Failover, Notice, StreamRequest, Undo};

/// How long a stream runs before its download rate counts as the link's.
const LINK_SETTLE: std::time::Duration = std::time::Duration::from_secs(20);

/// The watched video receiving nothing this long is worth a line in the log.
const QUIET: std::time::Duration = std::time::Duration::from_secs(10);

impl super::Failover {
    /// Takes in the `bytes` on disk at `now`: the smoothed rate, and when they
    /// last grew.
    fn measure(&mut self, bytes: u64, now: Instant) {
        let elapsed = now.duration_since(self.checked_at).as_secs_f64();
        if elapsed > 0.0 {
            #[expect(clippy::cast_precision_loss, reason = "a byte rate")]
            let sample = bytes.saturating_sub(self.bytes) as f64 / elapsed;
            self.rate = crate::planner::smoothed_rate(self.rate, sample);
        }
        self.checked_at = now;
        if bytes > self.bytes {
            let quiet = now.duration_since(self.grew_at);
            if self.loaded.is_some() && quiet >= QUIET {
                tracing::info!(
                    secs = quiet.as_secs(),
                    peers = self.peers_now,
                    have = self.bytes,
                    "the video got nothing for a while"
                );
            }
            self.bytes = bytes;
            self.grew_at = now;
        }
    }
}

impl Controller {
    /// Starts watching a torrent stream just chosen. Direct links and copies
    /// already downloaded aren't watched. A torrent the library already holds
    /// is watched too, but failing over leaves its download alone.
    pub(super) fn watch_stream(&mut self, request: &StreamRequest, candidate: &Candidate) {
        let in_library = matches!(
            &candidate.source,
            crate::streams::Source::Torrent { infohash: Some(hash), .. }
                if self.library.download(hash).is_some()
        );
        let torrent = matches!(candidate.source, crate::streams::Source::Torrent { .. });
        self.failover = (torrent && !candidate.local).then(|| Failover {
            keep: in_library,
            attempt: self.attempts,
            request: request.clone(),
            candidate: candidate.clone(),
            started: Instant::now(),
            loaded: None,
            bytes: 0,
            grew_at: Instant::now(),
            checked_at: Instant::now(),
            rate: 0.0,
            peers: 0,
            peers_now: 0,
            behind: false,
            pace: super::pace::Pace::default(),
        });
    }

    /// The watched stream's torrent loaded, and `file` is its video.
    pub(super) fn stream_loaded(&mut self, attempt: u64, download_id: &str, file: usize) {
        if let Some(failover) = self.failover.as_mut().filter(|f| f.attempt == attempt) {
            failover.loaded = Some((download_id.to_owned(), file));
            failover.grew_at = Instant::now();
        }
    }

    /// Stops watching the stream unless it is video `file_id` of `show`: the
    /// viewer chose something else, so it is no longer wanted.
    pub(super) fn unwatch_unless(&mut self, show: &str, file_id: usize) {
        if self.failover.as_ref().is_some_and(|f| {
            f.loaded
                .as_ref()
                .is_none_or(|(s, file)| s != show || *file != file_id)
        }) {
            self.failover = None;
        }
    }

    /// Checks the watched stream, once a second; fails over when it stalled.
    pub(super) async fn check_failover(&mut self) -> anyhow::Result<()> {
        let (buffer_ahead, duration) = self.player.as_ref().map_or((0.0, 0.0), |p| {
            let state = p.state();
            let state = state.borrow();
            (state.cached_secs, state.duration)
        });
        let Some(failover) = self.failover.as_mut() else {
            return Ok(());
        };
        let mut complete = false;
        if let Some((id, file)) = &failover.loaded {
            let current = Some(&(id.clone(), *file));
            if self.playing.as_ref() != current && self.pending_play.as_ref() != current {
                // The viewer moved on.
                self.failover = None;
                return Ok(());
            }
            if let Some(loaded) = self.loaded.get(id) {
                let stats = crate::engine::Engine::stats(&loaded.handle);
                failover.peers = failover.peers.max(stats.peers);
                failover.peers_now = stats.peers;
                // Once playing a while, the smoothed rate says what this
                // connection gets.
                if self.position_trusted
                    && failover.rate > 0.0
                    && failover.started.elapsed() >= LINK_SETTLE
                {
                    self.link_rate_bps = Some(failover.rate);
                }
                let bytes = stats.file_progress.get(*file).copied().unwrap_or(0);
                let len = loaded
                    .videos
                    .iter()
                    .find(|v| v.file_id == *file)
                    .map_or(u64::MAX, |v| v.len);
                let now = Instant::now();
                failover.measure(bytes, now);
                let bitrate = crate::planner::estimated_bitrate_bps(len, Some(duration));
                failover.behind = self.position_trusted
                    && bytes < len
                    && crate::planner::falls_behind(
                        failover.behind,
                        buffer_ahead,
                        failover.rate,
                        bitrate,
                    );
                // Set every check, not only on a change: a reload resets mpv to 1 s.
                if let Some(player) = self.player.as_ref() {
                    let wait = crate::planner::cache_pause_wait(failover.rate, bitrate);
                    if let Err(e) = player.set_cache_pause_wait(wait) {
                        tracing::debug!("cache-pause-wait: {e:#}");
                    }
                }
                complete = bytes >= len;
            }
        }
        if complete {
            self.failover = None;
            return Ok(());
        }
        if self.position_trusted
            && let Some(since) = self.mid_stall_since
        {
            let freeze = Freeze {
                frozen_for: since.elapsed().as_secs_f32(),
                idle_for: failover.grew_at.elapsed().as_secs_f32(),
                peers: failover.peers_now,
            };
            if crate::planner::switch_on_freeze(&freeze) {
                self.mid_stall_since = None;
                self.pending_seek_after_start = self
                    .player
                    .as_ref()
                    .and_then(crate::player::Player::time_pos)
                    .map(|p| (p - 2.0).max(0.0));
                return self.fail_over(Stall::NoData).await;
            }
        }
        let attempt = failover.attempt;
        let waiting_on_viewer = self.choosing.iter().any(|(choice, _)| {
            self.stream_targets
                .get(&choice.source)
                .is_some_and(|t| t.attempt == attempt)
        });
        let watch = StreamWatch {
            since_start: failover.started.elapsed(),
            has_metadata: failover.loaded.is_some(),
            idle_for: failover.grew_at.elapsed(),
            complete,
            waiting_on_viewer,
            buffer_ahead,
            peers: failover.peers_now,
        };
        match crate::planner::stalled(&watch) {
            Some(stall) => self.fail_over(stall).await,
            None => Ok(()),
        }
    }

    /// Blocks the stalled stream, drops its torrent and plays the next stream the
    /// profile accepts, if the picker still lists any.
    pub(super) async fn fail_over(&mut self, stall: Stall) -> anyhow::Result<()> {
        let Some(failed) = self.failover.take() else {
            return Ok(());
        };
        tracing::warn!(
            release = %failed.candidate.title,
            reason = stall.reason(),
            "stream stalled; failing over"
        );
        let verdict = crate::planner::stall_verdict(stall, failed.peers);
        self.block_stream(
            &failed.request,
            &failed.candidate,
            stall.reason(),
            Some(verdict),
        );
        self.failovers_pending += 1;
        // Anything still loading for it is dropped when it arrives.
        self.attempts += 1;
        let dropped: Vec<String> = self
            .stream_targets
            .iter()
            .filter(|(_, t)| t.attempt == failed.attempt)
            .map(|(source, _)| source.clone())
            .collect();
        self.adding.retain(|s| !dropped.contains(s));
        if let Some((id, _)) = &failed.loaded {
            if self.playing.as_ref().is_some_and(|(s, _)| s == id)
                && let Some(player) = &self.player
            {
                player.stop()?;
            }
            if self.pending_play.as_ref().is_some_and(|(s, _)| s == id) {
                self.pending_play = None;
            }
            if failed.keep {
                // The library's own download: keep it, just stop streaming it.
                self.playing = self.playing.take().filter(|(s, _)| s != id);
                self.apply_plan(id);
            } else {
                self.remove_show(id, true).await?;
            }
        }

        let undo = Some(Undo::Block(
            failed.request.title.id.clone(),
            failed.candidate.key(),
        ));
        let prev_progress = self.loading_race.as_ref().map_or(0.55, |r| r.max_progress);
        let switching = |this: &mut Self| {
            this.set_notice(
                crate::planner::switch_notice(stall, failed.peers).to_owned(),
                undo.clone(),
            );
            this.begin_loading_state(&failed.request);
            if let Some(race) = this.loading_race.as_mut() {
                race.phase = super::view::LoadingPhase::SwitchingSource;
                race.max_progress = prev_progress;
            }
        };
        if self.standby.is_some() {
            switching(self);
            if self
                .play_standby(&failed.request, &failed.candidate)
                .await?
            {
                return Ok(());
            }
        }

        let same_video = self.streams.title_id == failed.request.title.id
            && self.streams.video_key == failed.request.video_key;
        let next = same_video
            .then(|| crate::streams::best(&self.streams.candidates).cloned())
            .flatten();
        let Some(next) = next else {
            self.failovers_pending = 0;
            let text = "That source didn't respond. Pick another version below.".to_owned();
            self.streams.message = Some(text.clone());
            // A spinner begun for the standby that couldn't be used ends here.
            if let Some(race) = self
                .loading_race
                .as_mut()
                .filter(|r| matches!(r.phase, super::view::LoadingPhase::SwitchingSource))
            {
                race.phase = super::view::LoadingPhase::Failed(text.clone());
            }
            self.set_notice(text, undo);
            return Ok(());
        };
        switching(self);
        // Race the next few sources rather than betting on one.
        let candidates = self.streams.candidates.clone();
        Box::pin(self.start_stream_race(failed.request, candidates)).await?;
        if let Some(race) = self.loading_race.as_mut()
            && matches!(race.phase, super::view::LoadingPhase::RacingSources)
        {
            race.phase = super::view::LoadingPhase::SwitchingSource;
            race.max_progress = race.max_progress.max(prev_progress);
            race.source_name.clone_from(&next.title);
        }
        Ok(())
    }

    pub(super) fn set_notice(&mut self, text: String, undo: Option<Undo>) {
        let id = self.notice.as_ref().map_or(1, |n| n.id + 1);
        self.notice = Some(Notice { id, text, undo });
    }

    /// Blocks `candidate` for the request's video (for the whole title when it
    /// is a season pack), and marks it in the picker. A stall's block lasts a
    /// day, and a slow swarm's only ranks it last; the viewer's (`stall` None)
    /// lasts until lifted.
    pub(super) fn block_stream(
        &mut self,
        request: &StreamRequest,
        candidate: &Candidate,
        reason: &str,
        stall: Option<crate::planner::StallVerdict>,
    ) {
        let title_id = request.title.id.clone();
        let at = now_secs();
        let demoted = stall == Some(crate::planner::StallVerdict::Demote);
        let reason = match stall {
            None => reason.to_owned(),
            Some(_) if demoted => format!("{reason}; ranked last for a day"),
            Some(_) => format!("{reason}; skipped for a day"),
        };
        self.library.block(Blocked {
            title_id: title_id.clone(),
            video_key: (!candidate.is_pack()).then(|| request.video_key.clone()),
            key: candidate.key(),
            name: candidate.title.clone(),
            reason,
            at,
            expires_at: stall.map(|_| at + crate::planner::STALL_BLOCK_SECS),
            demoted,
        });
        self.dirty = true;
        self.remark_streams(&title_id);
    }

    /// Lifts the block of release `key` for title `title_id`.
    pub(super) fn unblock_stream(&mut self, title_id: &str, key: &str) {
        if self.library.unblock(title_id, key) {
            self.dirty = true;
        }
        if self
            .notice
            .as_ref()
            .and_then(|n| n.undo.as_ref())
            .is_some_and(|u| matches!(u, Undo::Block(t, k) if t == title_id && k == key))
        {
            self.notice = None;
        }
        self.remark_streams(title_id);
    }

    /// Ranks the picker's streams again after the blocklist or language changed.
    pub(super) fn remark_streams(&mut self, title_id: &str) {
        if self.streams.title_id != title_id {
            return;
        }
        let mut candidates = std::mem::take(&mut self.streams.candidates);
        self.rank_streams(title_id, &self.streams.video_key.clone(), &mut candidates);
        self.streams.candidates = candidates;
    }
}
