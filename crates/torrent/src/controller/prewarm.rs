//! Speculative hover & detail-page pre-buffering (first ~5s + container headers)
//! with strict LRU=2 cap, ~15 MB per-title cap, 20s inactivity expiry, and
//! immediate cleanup once playback starts.

use std::time::{Duration, Instant};

use crate::discovery::TitleCard;
use crate::engine::{Engine, TorrentHandle};
use crate::library::{MOVIE_KEY, TitleKind, episode_key};
use crate::planner;
use crate::streams::{Candidate, Source};

use super::{CatalogReply, Controller, StreamRequest};

/// Maximum number of concurrently pre-warmed titles (strict LRU cap).
const MAX_PREWARMS: usize = 2;

/// Hard cap per pre-warmed title (~15 MB) so speculative buffering pauses once
/// the opening seconds and container headers are ready.
const PREWARM_CAP_BYTES: u64 = 6 * 1024 * 1024;

/// Seconds of inactivity before an unused pre-warm handle and its temp files
/// are automatically removed.
const PREWARM_TTL: Duration = Duration::from_secs(20);

pub(super) struct PrewarmCandidate {
    pub candidate: Candidate,
    pub source: Option<String>,
    pub handle: Option<TorrentHandle>,
    pub file_id: Option<usize>,
    pub file_len: u64,
    pub target_bytes: u64,
    pub dropped: bool,
    /// Kept beside the winner, without downloading.
    pub paused: bool,
}

pub(super) struct PrewarmEntry {
    pub title_id: String,
    pub video_key: String,
    pub last_touched: Instant,
    pub candidates: Vec<PrewarmCandidate>,
    pub winner: Option<usize>,
    pub paused_at_cap: bool,
    pub tasks: Vec<tokio::task::AbortHandle>,
    /// Everything its search found, ranked; `None` while it still runs.
    pub found: Option<Vec<Candidate>>,
}

/// What a warm-up had under way when Play was pressed before it had a source
/// ready: the race goes on from there.
#[derive(Default)]
pub(super) struct Adopted {
    pub candidates: Vec<PrewarmCandidate>,
    pub tasks: Vec<tokio::task::AbortHandle>,
}

/// How a warm-up serves the video now chosen.
pub(super) enum Promoted {
    /// Its source plays.
    Playing,
    /// Its search is done: these race, with the torrents already started.
    Found(Vec<Candidate>),
    /// Its search is still out, and its answer counts for the viewer's.
    Searching,
    /// There was none for this video.
    Nothing,
}

impl PrewarmEntry {
    pub(super) fn abort_tasks(&mut self) {
        for t in self.tasks.drain(..) {
            t.abort();
        }
    }

    pub(super) fn take_all_handles(&mut self) -> Vec<TorrentHandle> {
        self.candidates
            .iter_mut()
            .filter_map(|c| c.handle.take())
            .collect()
    }
}

impl Controller {
    /// Starts or refreshes pre-warming for `card`. Reuses any already-active
    /// pre-warm for the same title (e.g. hover -> Detail page) without restarting.
    pub(super) fn prewarm_title(&mut self, card: &TitleCard) {
        if let Some(pos) = self.prewarms.iter().position(|p| p.title_id == card.id) {
            self.prewarms[pos].last_touched = Instant::now();
            return;
        }
        // Don't pre-warm if this title is already actively playing or racing.
        if self
            .loading_race
            .as_ref()
            .is_some_and(|r| r.request.title.id == card.id)
        {
            return;
        }

        // Enforce strict LRU cap of 2 pre-warmed titles.
        while self.prewarms.len() >= MAX_PREWARMS {
            if let Some(oldest_idx) = self
                .prewarms
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| p.last_touched)
                .map(|(i, _)| i)
            {
                let mut evicted = self.prewarms.swap_remove(oldest_idx);
                evicted.abort_tasks();
                let handles = evicted.take_all_handles();
                self.remove_prewarm_handles(handles);
            } else {
                break;
            }
        }

        let title = self
            .library
            .title(&card.id)
            .cloned()
            .unwrap_or_else(|| card.to_title());
        // The video Play would start: where the viewer left off, else the first.
        let order =
            crate::library::watch::watch_order(&title, self.library.downloads_of(&title.id));
        let video_key = crate::library::watch::up_next(&title, &order).map_or_else(
            || {
                if title.kind == TitleKind::Movie {
                    MOVIE_KEY.to_owned()
                } else {
                    episode_key(1, 1)
                }
            },
            |next| next.key().to_owned(),
        );
        // Already on disk: it plays at once without warming anything.
        if !self.local_candidates(&title.id, &video_key).is_empty() {
            return;
        }

        let search = self.search_for(&title, &video_key);
        let lookup = self.imdb_lookup(&title, &search.target);
        let tx = self.catalog_tx.clone();
        let title_id = title.id.clone();
        let key_clone = video_key.clone();
        let mut target = search.target;
        let addons = search.addons;
        let indexers = search.indexers;

        let task = tokio::spawn(async move {
            let addons = match lookup {
                Some(lookup) => lookup.run(&mut target).await,
                None => addons,
            };
            let found = crate::streams::find(&target, addons, indexers).await;
            let _ = tx
                .send(CatalogReply::PrewarmStreams {
                    title_id,
                    video_key: key_clone,
                    found,
                })
                .await;
        })
        .abort_handle();

        self.prewarms.push(PrewarmEntry {
            title_id: title.id,
            video_key,
            last_touched: Instant::now(),
            candidates: Vec::new(),
            winner: None,
            paused_at_cap: false,
            tasks: vec![task],
            found: None,
        });
    }

    pub(super) fn on_prewarm_streams(
        &mut self,
        title_id: &str,
        video_key: &str,
        found: crate::streams::Found,
    ) {
        let mut candidates = crate::streams::merge(found.candidates);
        self.rank_streams(title_id, video_key, &mut candidates);
        if let Some(entry) = self
            .prewarms
            .iter_mut()
            .find(|p| p.title_id == title_id && p.video_key == video_key)
        {
            entry.found = Some(candidates.clone());
        }
        candidates.retain(|c| {
            c.rejected.is_none()
                && c.blocked.is_none()
                && !c.local
                && matches!(c.source, Source::Torrent { .. })
        });
        candidates.truncate(2);

        let Some(entry) = self
            .prewarms
            .iter_mut()
            .find(|p| p.title_id == title_id && p.video_key == video_key)
        else {
            return;
        };
        if !entry.candidates.is_empty() || candidates.is_empty() {
            return;
        }

        for (index, candidate) in candidates.into_iter().enumerate() {
            let link = match &candidate.source {
                Source::Torrent { link, .. } => link.clone(),
                Source::Http { .. } | Source::Usenet { .. } => continue,
            };
            entry.candidates.push(PrewarmCandidate {
                candidate,
                source: link.starts_with("magnet:").then(|| link.clone()),
                handle: None,
                file_id: None,
                file_len: 0,
                target_bytes: PREWARM_CAP_BYTES,
                dropped: false,
                paused: false,
            });
            let engine = self.engine.clone();
            let tx = self.catalog_tx.clone();
            let torrents_dir = self.torrents_dir.clone();
            let tid = title_id.to_owned();
            let own = crate::indexer::origins(&self.library.settings.indexers);
            let task = tokio::spawn(async move {
                let resolved_source = if link.starts_with("magnet:") {
                    Ok(link)
                } else {
                    match crate::indexer::resolve(&link, &own).await {
                        Ok(crate::indexer::Resolved::Magnet(m)) => Ok(m),
                        Ok(crate::indexer::Resolved::Torrent(bytes)) => {
                            let id = super::streams::fnv1a_64_pub(&bytes);
                            let path = torrents_dir.join(format!("prewarm-{id:016x}.torrent"));
                            let _ = tokio::fs::create_dir_all(&torrents_dir).await;
                            match tokio::fs::write(&path, &bytes).await {
                                Ok(()) => Ok(path.to_string_lossy().into_owned()),
                                Err(e) => Err(anyhow::anyhow!(e)),
                            }
                        }
                        Err(e) => Err(e),
                    }
                };
                let result = match resolved_source {
                    Ok(src) => engine.add_for_race(&src).await.map(|h| (src, h)),
                    Err(e) => Err(e),
                };
                let _ = tx
                    .send(CatalogReply::PrewarmHandle {
                        title_id: tid,
                        index,
                        result,
                    })
                    .await;
            })
            .abort_handle();
            entry.tasks.push(task);
        }
    }

    pub(super) fn on_prewarm_handle(
        &mut self,
        title_id: &str,
        index: usize,
        result: anyhow::Result<(String, TorrentHandle)>,
    ) {
        let Some(entry) = self.prewarms.iter_mut().find(|p| p.title_id == title_id) else {
            self.on_adopted_handle(title_id, index, result);
            return;
        };
        let Some(cand) = entry.candidates.get_mut(index) else {
            if let Ok((_, h)) = result {
                self.remove_prewarm_handles(vec![h]);
            }
            return;
        };
        if cand.dropped || (entry.winner.is_some() && entry.winner != Some(index)) {
            if let Ok((_, h)) = result {
                self.remove_prewarm_handles(vec![h]);
            }
            return;
        }
        match result {
            Ok((src, h)) => {
                cand.source = Some(src);
                cand.handle = Some(h);
            }
            Err(_) => {
                cand.dropped = true;
            }
        }
    }

    /// Someone is still on the page of `title`: what was warmed up stays.
    pub(super) fn keep_warm(&mut self, title: &str) {
        if let Some(entry) = self.prewarms.iter_mut().find(|p| p.title_id == title) {
            entry.last_touched = Instant::now();
        }
    }

    /// Drives pre-warm priming, picks the fastest winner among the top 2,
    /// pauses once ~5s + headers (~15 MB max) are buffered, and expires idle
    /// entries after 20 seconds.
    pub(super) async fn tick_prewarms(&mut self) {
        // Expire entries idle >= 20s.
        let mut expired_handles = Vec::new();
        self.prewarms.retain_mut(|entry| {
            if entry.last_touched.elapsed() >= PREWARM_TTL {
                entry.abort_tasks();
                expired_handles.extend(entry.take_all_handles());
                false
            } else {
                true
            }
        });
        if !expired_handles.is_empty() {
            self.remove_prewarm_handles(expired_handles);
        }

        let mut loser_handles = Vec::new();
        let resumes: Vec<_> = self
            .prewarms
            .iter()
            .map(|e| self.resume_point(&e.title_id, &e.video_key))
            .collect();
        for (entry, resume) in self.prewarms.iter_mut().zip(resumes) {
            if entry.paused_at_cap {
                continue;
            }
            let video_key = entry.video_key.clone();
            let mut chosen_winner = entry.winner;

            for (i, cand) in entry.candidates.iter_mut().enumerate() {
                if cand.dropped || (chosen_winner.is_some() && chosen_winner != Some(i)) {
                    continue;
                }
                let Some(handle) = cand.handle.as_ref() else {
                    continue;
                };
                if cand.file_id.is_none()
                    && let Ok(videos) = Engine::videos(handle)
                {
                    let file_idx = match &cand.candidate.source {
                        Source::Torrent { file_idx, .. } => *file_idx,
                        Source::Http { .. } | Source::Usenet { .. } => None,
                    };
                    let picked = planner::pick_video(&videos, file_idx, &video_key);
                    if picked.is_none() && !videos.is_empty() {
                        tracing::debug!(release = %cand.candidate.title, "torrent lacks this episode; dropping it");
                        cand.dropped = true;
                    }

                    if let Some(v) = picked {
                        cand.file_id = Some(v.file_id);
                        cand.file_len = v.len;
                        let (target, window) = prewarm_target(v.len, resume);
                        cand.target_bytes = target;
                        let _ = self
                            .engine
                            .select_files(handle, &std::collections::HashSet::from([v.file_id]))
                            .await;
                        self.engine.prime_for_race(handle, v.file_id, window);
                    }
                }
                if cand.dropped {
                    loser_handles.extend(cand.handle.take());
                    continue;
                }

                let stats = Engine::stats(handle);
                if chosen_winner.is_none() && cand.file_id.is_some() && stats.peers > 0 {
                    chosen_winner = Some(i);
                }
                if let Some(fid) = cand.file_id {
                    let downloaded = stats.file_progress.get(fid).copied().unwrap_or(0);
                    if downloaded >= cand.target_bytes && cand.target_bytes > 0 {
                        let _ = self.engine.pause(handle).await;
                        entry.paused_at_cap = true;
                        break;
                    }
                }
            }

            if let Some(win) = chosen_winner {
                entry.winner = Some(win);
                for (i, cand) in entry.candidates.iter_mut().enumerate() {
                    if i == win || cand.dropped {
                        continue;
                    }
                    // One with its file list waits, paused, to take over should
                    // the winner stall.
                    if let (Some(handle), Some(_)) = (&cand.handle, cand.file_id) {
                        if !cand.paused {
                            let _ = self.engine.pause(handle).await;
                            cand.paused = true;
                        }
                        continue;
                    }
                    cand.dropped = true;
                    loser_handles.extend(cand.handle.take());
                }
            }
        }
        if !loser_handles.is_empty() {
            self.remove_prewarm_handles(loser_handles);
        }
    }

    /// Cancels and deletes ALL active pre-warm handles and their temp files.
    pub(super) fn clear_prewarms(&mut self) {
        let mut handles = Vec::new();
        for mut entry in self.prewarms.drain(..) {
            entry.abort_tasks();
            handles.extend(entry.take_all_handles());
        }
        if !handles.is_empty() {
            self.remove_prewarm_handles(handles);
        }
    }

    /// Hands the warm-up for `request`'s video to playback, and cancels all the
    /// others: its source plays at once, or, before one was ready, its search
    /// and torrents go into the race.
    pub(super) async fn try_promote_prewarm(
        &mut self,
        request: &StreamRequest,
    ) -> anyhow::Result<Promoted> {
        let match_idx = self
            .prewarms
            .iter()
            .position(|p| p.title_id == request.title.id && p.video_key == request.video_key);
        let Some(idx) = match_idx else {
            self.clear_prewarms();
            return Ok(Promoted::Nothing);
        };
        let mut entry = self.prewarms.swap_remove(idx);
        // Cancel and delete all other pre-warmed titles immediately.
        self.clear_prewarms();

        let Some(found) = entry.found.take() else {
            // Left running: its answer counts for the viewer's search.
            return Ok(Promoted::Searching);
        };
        let ready = entry.winner.filter(|w| {
            entry
                .candidates
                .get(*w)
                .is_some_and(|c| c.source.is_some() && c.handle.is_some() && c.file_id.is_some())
        });
        let Some(win) = ready else {
            if entry.paused_at_cap {
                for handle in entry.candidates.iter().filter_map(|c| c.handle.as_ref()) {
                    let _ = self.engine.resume(handle).await;
                }
            }
            self.adopted = Adopted {
                candidates: entry.candidates,
                tasks: entry.tasks,
            };
            return Ok(Promoted::Found(found));
        };
        entry.abort_tasks();

        let mut losers = Vec::new();
        let mut winning = None;
        for (i, mut cand) in entry.candidates.into_iter().enumerate() {
            if i == win {
                winning = Some(cand);
                continue;
            }
            match (cand.handle.take(), cand.source.take(), cand.file_id) {
                (Some(handle), Some(source), Some(file_id)) => {
                    let standby = super::race::Standby::new(
                        request,
                        cand.candidate,
                        source,
                        handle,
                        file_id,
                        cand.paused,
                    );
                    losers.extend(
                        self.standby
                            .replace(standby)
                            .map(super::race::Standby::handle),
                    );
                }
                (handle, ..) => losers.extend(handle),
            }
        }
        self.remove_prewarm_handles(losers);
        let Some(PrewarmCandidate {
            candidate,
            source: Some(source),
            handle: Some(handle),
            file_id: Some(file_id),
            ..
        }) = winning
        else {
            return Ok(Promoted::Found(found));
        };
        // What else there is, should this one stall.
        self.streams_search += 1;
        self.streams_pending = 0;
        self.show_found(found);

        let _ = self.engine.resume(&handle).await;
        self.warm_start = Some((handle.info_hash().as_string(), false));
        if let Some(race) = self.loading_race.as_mut() {
            race.phase = super::view::LoadingPhase::StartingDecoder;
            race.source_name.clone_from(&candidate.title);
            race.max_progress = 0.88;
        }
        Box::pin(self.play_raced(request.clone(), candidate, source, handle, file_id)).await?;
        Ok(Promoted::Playing)
    }

    /// Shows `found` as the streams of the video chosen, beside the library's
    /// own copies.
    pub(super) fn show_found(&mut self, found: Vec<Candidate>) {
        let (title, key) = (
            self.streams.title_id.clone(),
            self.streams.video_key.clone(),
        );
        let mut candidates = self.local_candidates(&title, &key);
        candidates.extend(found);
        let mut candidates = crate::streams::merge(candidates);
        self.rank_streams(&title, &key, &mut candidates);
        self.streams.candidates = candidates;
        self.streams.loading = false;
        self.streams_at = Some(Instant::now());
    }

    /// A torrent the warm-up had been adding arrived after Play: it belongs to
    /// the race that took it over, if that still waits for it.
    fn on_adopted_handle(
        &mut self,
        title_id: &str,
        index: usize,
        result: anyhow::Result<(String, TorrentHandle)>,
    ) {
        let place = self
            .loading_race
            .as_ref()
            .filter(|r| r.request.title.id == title_id)
            .and_then(|r| {
                let entry = r.entries.iter().position(|e| e.adopted == Some(index))?;
                Some((r.id, entry))
            });
        if let Some((race, entry)) = place {
            self.on_race_handle(race, entry, result);
        } else if let Ok((_, handle)) = result {
            self.discard_handle(handle);
        }
    }

    /// Lets go of what a warm-up handed over that the race doesn't use.
    pub(super) fn drop_adopted(&mut self) {
        let adopted = std::mem::take(&mut self.adopted);
        for task in adopted.tasks {
            task.abort();
        }
        let handles = adopted
            .candidates
            .into_iter()
            .filter_map(|c| c.handle)
            .collect();
        self.remove_prewarm_handles(handles);
    }

    fn remove_prewarm_handles(&self, handles: Vec<TorrentHandle>) {
        if handles.is_empty() {
            return;
        }
        let engine = self.engine.clone();
        tokio::spawn(async move {
            for h in handles {
                let _ = engine.discard(&h).await;
            }
        });
    }
}

/// How much of a `len` byte video a pre-warm fetches, and the window around
/// the resume point (`resume`: seconds in, known length) it fetches alongside.
fn prewarm_target(
    len: u64,
    resume: Option<(f64, Option<f64>)>,
) -> (u64, Option<std::ops::Range<u64>>) {
    let (head, _) = planner::head_tail_bytes(len);
    let est = planner::estimated_bitrate_bps(len, None);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "prewarm byte target"
    )]
    let five_secs = (est * 5.0) as u64;
    // Resuming part-way in: warm that point too, not only the start.
    let window = resume.and_then(|(at, duration)| planner::resume_window(len, at, duration));
    let resume_bytes = window
        .as_ref()
        .map_or(0, |w| (w.end - w.start).min(planner::RACE_START_CAP));
    let target = ((head + five_secs).min(PREWARM_CAP_BYTES) + resume_bytes).min(len);
    (target, window)
}
