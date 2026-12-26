//! Watching a direct link (an add-on's, or a debrid service's) that plays: when
//! nothing comes any more, it is opened again, then asked for anew, and then
//! another version plays. mpv waits on a silent connection for ever.

use std::time::Instant;

use crate::planner::{self, DirectStall, StallVerdict};
use crate::streams::Candidate;

use super::{Controller, StreamRequest};

pub(super) struct DirectWatch {
    request: StreamRequest,
    candidate: Candidate,
    /// The furthest second the player holds, and when that last grew (or the
    /// viewer last had something to watch).
    reached: f64,
    moved_at: Instant,
    /// What was already tried for it.
    tries: u32,
}

impl Controller {
    /// A direct link for `request` was just opened.
    pub(super) fn watch_direct(&mut self, request: &StreamRequest, candidate: &Candidate) {
        // The same release under a new link has been tried before.
        let tries = self
            .direct_watch
            .take()
            .filter(|w| {
                w.request.title.id == request.title.id
                    && w.request.video_key == request.video_key
                    && w.candidate.title == candidate.title
            })
            .map_or(0, |w| w.tries);
        self.direct_watch = Some(DirectWatch {
            request: request.clone(),
            candidate: candidate.clone(),
            reached: 0.0,
            moved_at: Instant::now(),
            tries,
        });
    }

    /// Checks the direct link playing, once a second.
    pub(super) async fn check_direct(&mut self) -> anyhow::Result<()> {
        let Some(watch) = self.direct_watch.as_mut() else {
            return Ok(());
        };
        let playing = self
            .playing_direct
            .as_ref()
            .is_some_and(|(t, k)| *t == watch.request.title.id && *k == watch.request.video_key);
        let racing = self.loading_race.as_ref().is_some_and(|r| {
            matches!(
                r.phase,
                super::view::LoadingPhase::RacingSources | super::view::LoadingPhase::Buffering
            )
        });
        let Some(player) = self.player.as_ref().filter(|_| playing) else {
            if !racing {
                // The viewer moved on.
                self.direct_watch = None;
            }
            return Ok(());
        };
        let (reached, waiting) = {
            let state = player.state();
            let state = state.borrow();
            (
                state.position + state.cached_secs,
                !state.paused
                    && (state.paused_for_cache || state.seeking || !self.position_trusted),
            )
        };
        if racing || self.auto_play.is_some() {
            // Another link or version is already on its way.
            watch.moved_at = Instant::now();
            return Ok(());
        }
        if !waiting || (reached - watch.reached).abs() > 0.01 {
            watch.moved_at = Instant::now();
            watch.reached = reached;
            return Ok(());
        }
        let Some(step) = planner::direct_stall(watch.moved_at.elapsed(), watch.tries) else {
            return Ok(());
        };
        watch.tries += 1;
        watch.moved_at = Instant::now();
        let (request, candidate) = (watch.request.clone(), watch.candidate.clone());
        tracing::warn!(release = %candidate.title, ?step, "a direct link went silent");
        match step {
            DirectStall::Reload => {
                let Some(url) = self.playing_direct_url.clone() else {
                    return Ok(());
                };
                let title = self
                    .library
                    .title(&request.title.id)
                    .cloned()
                    .unwrap_or_else(|| request.title.clone());
                self.load_direct(&title, &request.video_key, &url)
            }
            DirectStall::FreshLink => {
                self.set_notice(
                    "That link stopped answering. Getting a new one.".to_owned(),
                    None,
                );
                self.prefer_release = Some(candidate.title);
                self.forget_links();
                Box::pin(self.find_streams(StreamRequest {
                    auto_play: true,
                    ..request
                }))
                .await
            }
            DirectStall::NextSource => Box::pin(self.leave_link(request, &candidate)).await,
        }
    }

    /// Blocks a link that keeps going silent and plays another version.
    async fn leave_link(
        &mut self,
        request: StreamRequest,
        candidate: &Candidate,
    ) -> anyhow::Result<()> {
        self.block_stream(
            &request,
            candidate,
            "stopped answering",
            Some(StallVerdict::Block),
        );
        // A debrid link stands for a release in the list: that one too.
        let release = self
            .streams
            .candidates
            .iter()
            .find(|c| candidate.title.starts_with(&format!("{} · ", c.title)))
            .cloned();
        if let Some(release) = release {
            self.block_stream(
                &request,
                &release,
                "stopped answering",
                Some(StallVerdict::Block),
            );
        }
        self.direct_watch = None;
        self.set_notice(
            "That version stopped answering. Trying another one.".to_owned(),
            None,
        );
        Box::pin(self.find_streams(StreamRequest {
            auto_play: true,
            ..request
        }))
        .await
    }

    /// Links found so far may be what went silent: the next search asks again.
    fn forget_links(&mut self) {
        self.streams.candidates.clear();
        self.streams.loading = false;
        self.streams_at = None;
        self.debrid_warm = None;
    }
}
