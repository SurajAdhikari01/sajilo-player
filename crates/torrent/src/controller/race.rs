//! Parallel 2–3 candidate stream startup race and monotonic loading state.

use std::collections::BTreeSet;
use std::time::Instant;

use crate::engine::{Engine, TorrentHandle};
use crate::library::now_secs;
use crate::planner::{
    self, MID_PLAYBACK_STALL_SECS, RACE_HANDSHAKE_SECS, RACE_MAX_SURVIVORS, STARTUP_SLOW_FACTOR,
    STARTUP_SLOW_SECS, STARTUP_ZERO_PEERS_SECS,
};
use crate::streams::{Candidate, Source};

use super::view::{LoadingPhase, LoadingSnapshot};
use super::{CatalogReply, Controller, StreamRequest, StreamTarget};

/// One candidate participating in the startup race.
pub(super) struct RaceEntry {
    pub candidate: Candidate,
    pub source: Option<String>,
    pub handle: Option<TorrentHandle>,
    pub file_id: Option<usize>,
    pub file_len: u64,
    pub head_bytes: u64,
    pub primed: bool,
    pub dropped: bool,
}

/// Active click-to-play startup race state on [`Controller`].
pub(super) struct LoadingRace {
    pub id: u64,
    pub request: StreamRequest,
    pub started: Instant,
    pub phase: LoadingPhase,
    pub max_progress: f32,
    pub entries: Vec<RaceEntry>,
    pub winner: Option<usize>,
    pub phase1_pruned: bool,
    pub zero_peer_since: Option<Instant>,
    pub slow_since: Option<Instant>,
    pub tasks: Vec<tokio::task::AbortHandle>,
    pub source_name: String,
    pub peers: usize,
    pub speed_mbps: f64,
    pub buffer_pct: f32,
    /// Fallback candidates beyond the top 3 if all raced candidates fail.
    pub reserve: Vec<Candidate>,
}

impl LoadingRace {
    pub fn snapshot(&self) -> LoadingSnapshot {
        let elapsed_secs = self.started.elapsed().as_secs_f32();
        let failed = matches!(self.phase, LoadingPhase::Failed(_));
        LoadingSnapshot {
            title_id: self.request.title.id.clone(),
            video_key: self.request.video_key.clone(),
            phase: self.phase.clone(),
            elapsed_secs,
            progress: self.max_progress,
            show_switch_button: failed || elapsed_secs >= 12.0,
            source_name: self.source_name.clone(),
            peers: self.peers,
            speed_mbps: self.speed_mbps,
            buffer_pct: self.buffer_pct,
        }
    }

    fn advance_progress(&mut self, raw: f32) {
        let capped = if matches!(self.phase, LoadingPhase::Ready) {
            1.0
        } else {
            raw.clamp(0.0, 0.96)
        };
        if capped > self.max_progress {
            self.max_progress = capped;
        }
    }
}

impl Controller {
    /// Snapshot of the active startup race, if any.
    pub(super) fn loading_snapshot(&self) -> Option<LoadingSnapshot> {
        self.loading_race.as_ref().map(LoadingRace::snapshot)
    }

    /// Initializes a loading state immediately when `FindStreams(auto_play)` starts.
    pub(super) fn begin_loading_state(&mut self, request: &StreamRequest) {
        self.cancel_race_handles();
        self.race_seq += 1;
        self.loading_race = Some(LoadingRace {
            id: self.race_seq,
            request: request.clone(),
            started: Instant::now(),
            phase: LoadingPhase::RacingSources,
            max_progress: 0.04,
            entries: Vec::new(),
            winner: None,
            phase1_pruned: false,
            zero_peer_since: None,
            slow_since: None,
            tasks: Vec::new(),
            source_name: String::new(),
            peers: 0,
            speed_mbps: 0.0,
            buffer_pct: 0.0,
            reserve: Vec::new(),
        });
    }

    /// Marks the loading state as `Ready` when `libmpv` renders frame 1.
    pub(super) fn mark_loading_ready(&mut self) {
        if let Some(race) = self.loading_race.as_mut() {
            race.phase = LoadingPhase::Ready;
            race.max_progress = 1.0;
        }
    }

    /// Aborts all active race tasks and removes any non-winning torrent handles.
    pub(super) fn cancel_race(&mut self) {
        self.cancel_race_handles();
        self.loading_race = None;
    }

    fn cancel_race_handles(&mut self) {
        let Some(race) = self.loading_race.take() else {
            return;
        };
        for task in race.tasks {
            task.abort();
        }
        let engine = self.engine.clone();
        let handles: Vec<TorrentHandle> = race
            .entries
            .into_iter()
            .enumerate()
            .filter(|(i, _)| race.winner != Some(*i))
            .filter_map(|(_, e)| e.handle)
            .collect();
        if !handles.is_empty() {
            tokio::spawn(async move {
                for handle in handles {
                    let _ = engine.remove(&handle, true).await;
                }
            });
        }
    }

    /// Starts racing up to 3 top ranked candidates in parallel.
    pub(super) async fn start_stream_race(
        &mut self,
        request: StreamRequest,
        candidates: Vec<Candidate>,
    ) -> anyhow::Result<()> {
        let viable: Vec<Candidate> = candidates
            .into_iter()
            .filter(|c| c.rejected.is_none() && c.blocked.is_none())
            .collect();
        let Some(first) = viable.first().cloned() else {
            if let Some(race) = self.loading_race.as_mut() {
                race.phase = LoadingPhase::Failed(
                    "No stream fits your profile. Try picking another one.".to_owned(),
                );
            }
            return Ok(());
        };

        // Local or direct HTTP streams don't need a multi-torrent race.
        let in_library = matches!(
            &first.source,
            Source::Torrent {
                infohash: Some(hash),
                ..
            } if self.library.download(hash).is_some()
        );
        if first.local || in_library || matches!(first.source, Source::Http { .. }) {
            if let Some(race) = self.loading_race.as_mut() {
                race.phase = LoadingPhase::StartingDecoder;
                race.source_name.clone_from(&first.title);
                race.advance_progress(0.85);
            }
            return self.play_stream(request, first).await;
        }

        let count = planner::race_candidate_count(viable.len());
        let raced: Vec<Candidate> = viable.iter().take(count).cloned().collect();
        let reserve: Vec<Candidate> = viable.into_iter().skip(count).collect();

        self.cancel_race_handles();
        self.race_seq += 1;
        let race_id = self.race_seq;
        let mut tasks = Vec::new();
        let mut entries = Vec::with_capacity(raced.len());

        for (index, candidate) in raced.into_iter().enumerate() {
            let link = match &candidate.source {
                Source::Torrent { link, .. } => link.clone(),
                Source::Http { .. } => continue,
            };
            entries.push(RaceEntry {
                candidate,
                source: link.starts_with("magnet:").then(|| link.clone()),
                handle: None,
                file_id: None,
                file_len: 0,
                head_bytes: 0,
                primed: false,
                dropped: false,
            });
            let engine = self.engine.clone();
            let tx = self.catalog_tx.clone();
            let torrents_dir = self.torrents_dir.clone();
            let task = tokio::spawn(async move {
                let resolved_source = if link.starts_with("magnet:") {
                    Ok(link)
                } else {
                    match crate::indexer::resolve(&link).await {
                        Ok(crate::indexer::Resolved::Magnet(m)) => Ok(m),
                        Ok(crate::indexer::Resolved::Torrent(bytes)) => {
                            let id = super::streams::fnv1a_64_pub(&bytes);
                            let path = torrents_dir.join(format!("race-{id:016x}.torrent"));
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
                    .send(CatalogReply::RaceHandle {
                        race_id,
                        index,
                        result,
                    })
                    .await;
            })
            .abort_handle();
            tasks.push(task);
        }

        let source_name = entries
            .first()
            .map(|e| e.candidate.title.clone())
            .unwrap_or_default();
        self.loading_race = Some(LoadingRace {
            id: race_id,
            request,
            started: Instant::now(),
            phase: LoadingPhase::RacingSources,
            max_progress: 0.08,
            entries,
            winner: None,
            phase1_pruned: false,
            zero_peer_since: None,
            slow_since: None,
            tasks,
            source_name,
            peers: 0,
            speed_mbps: 0.0,
            buffer_pct: 0.0,
            reserve,
        });
        Ok(())
    }

    pub(super) fn on_race_handle(
        &mut self,
        race_id: u64,
        index: usize,
        result: anyhow::Result<(String, TorrentHandle)>,
    ) {
        let Some(race) = self.loading_race.as_mut().filter(|r| r.id == race_id) else {
            if let Ok((_, handle)) = result {
                let engine = self.engine.clone();
                tokio::spawn(async move {
                    let _ = engine.remove(&handle, true).await;
                });
            }
            return;
        };
        let Some(entry) = race.entries.get_mut(index) else {
            return;
        };
        if entry.dropped || race.winner.is_some() {
            if let Ok((_, handle)) = result {
                let engine = self.engine.clone();
                tokio::spawn(async move {
                    let _ = engine.remove(&handle, true).await;
                });
            }
            return;
        }
        match result {
            Ok((src, handle)) => {
                entry.source = Some(src);
                entry.handle = Some(handle);
            }
            Err(e) => {
                tracing::debug!(index, error = %e, "race candidate failed to add");
                entry.dropped = true;
            }
        }
    }

    /// Polls active race candidates, prunes dead ones at 2s, primes headers/buffers,
    /// and promotes the winning candidate.
    pub(super) async fn tick_race(&mut self) -> anyhow::Result<()> {
        let Some(race) = self.loading_race.as_mut() else {
            return Ok(());
        };
        if matches!(
            race.phase,
            LoadingPhase::Ready | LoadingPhase::Failed(_) | LoadingPhase::StartingDecoder
        ) {
            // Once StartingDecoder is reached, still check for pre-frame-1 stalls.
            if matches!(race.phase, LoadingPhase::StartingDecoder) && !self.position_trusted {
                let elapsed = race.started.elapsed().as_secs_f32();
                race.advance_progress(0.85 + (elapsed * 0.01).min(0.11));
            }
            return Ok(());
        }

        let elapsed = race.started.elapsed().as_secs_f32();
        let video_key = race.request.video_key.clone();

        // Phase 1 -> Phase 2 at 2s: drop 0-peer candidates and keep top 2 survivors.
        if !race.phase1_pruned && elapsed >= RACE_HANDSHAKE_SECS {
            race.phase1_pruned = true;
            let mut active_with_peers: Vec<(usize, usize)> = Vec::new();
            let mut active_indices: Vec<usize> = Vec::new();
            for (i, entry) in race.entries.iter().enumerate() {
                if entry.dropped {
                    continue;
                }
                active_indices.push(i);
                let peers = entry
                    .handle
                    .as_ref()
                    .map_or(0, |h| Engine::stats(h).peers);
                if peers > 0 {
                    active_with_peers.push((i, usize::try_from(peers).unwrap_or(usize::MAX)));
                }
            }
            let keep: BTreeSet<usize> = if active_with_peers.is_empty() {
                // None have peers yet; keep top 2 so they can still connect.
                active_indices.into_iter().take(RACE_MAX_SURVIVORS).collect()
            } else {
                active_with_peers
                    .into_iter()
                    .take(RACE_MAX_SURVIVORS)
                    .map(|(i, _)| i)
                    .collect()
            };
            let mut to_remove = Vec::new();
            for (i, entry) in race.entries.iter_mut().enumerate() {
                if !keep.contains(&i) && !entry.dropped {
                    entry.dropped = true;
                    if let Some(h) = entry.handle.take() {
                        to_remove.push(h);
                    }
                }
            }
            if !to_remove.is_empty() {
                let engine = self.engine.clone();
                tokio::spawn(async move {
                    for h in to_remove {
                        let _ = engine.remove(&h, true).await;
                    }
                });
            }
        }

        // Phase 2: inspect survivors, select & prime head/tail, check winner.
        let mut best_peers = 0_usize;
        let mut best_speed_mbps = 0.0_f64;
        let mut best_buf_pct = 0.0_f32;
        let mut best_name = String::new();
        let mut winner_idx = None;
        let mut any_has_metadata = false;
        let mut all_dropped = true;

        for (i, entry) in race.entries.iter_mut().enumerate() {
            if entry.dropped {
                continue;
            }
            all_dropped = false;
            let Some(handle) = entry.handle.as_ref() else {
                continue;
            };
            if entry.file_id.is_none()
                && let Ok(videos) = Engine::videos(handle)
            {
                let wanted_ep = crate::library::parse_episode_key(&video_key);
                let picked = match &entry.candidate.source {
                    Source::Torrent {
                        file_idx: Some(idx),
                        ..
                    } => videos.iter().find(|v| v.file_id == *idx),
                    _ => None,
                }
                .or_else(|| {
                    wanted_ep.and_then(|(s, e)| {
                        videos
                            .iter()
                            .find(|v| v.number.is_some_and(|n| n.season == s && n.episode == e))
                    })
                })
                .or_else(|| videos.first());

                if let Some(v) = picked {
                    entry.file_id = Some(v.file_id);
                    entry.file_len = v.len;
                    let (head, _) = planner::head_tail_bytes(v.len);
                    entry.head_bytes = head;
                    let _ = self
                        .engine
                        .select_files(handle, &std::collections::HashSet::from([v.file_id]))
                        .await;
                    self.engine.prime_for_race(handle, v.file_id);
                    entry.primed = true;
                }
            }

            let stats = Engine::stats(handle);
            let speed_bps = stats.down_mibps * 1_048_576.0;
            if usize::try_from(stats.peers).unwrap_or(usize::MAX) > best_peers {
                best_peers = usize::try_from(stats.peers).unwrap_or(usize::MAX);
            }
            if stats.down_mibps > best_speed_mbps {
                best_speed_mbps = stats.down_mibps;
                best_name.clone_from(&entry.candidate.title);
            }
            if let Some(fid) = entry.file_id {
                any_has_metadata = true;
                let downloaded = stats.file_progress.get(fid).copied().unwrap_or(0);
                let est_bitrate = planner::estimated_bitrate_bps(entry.file_len, None);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    clippy::cast_precision_loss,
                    reason = "buffer target in bytes"
                )]
                let buffer_target = ((est_bitrate * 2.5) as u64 + entry.head_bytes).min(entry.file_len);
                #[expect(clippy::cast_precision_loss, reason = "display percentage")]
                let buf_pct = if buffer_target == 0 {
                    100.0
                } else {
                    (downloaded as f32 / buffer_target as f32 * 100.0).clamp(0.0, 100.0)
                };
                if buf_pct > best_buf_pct {
                    best_buf_pct = buf_pct;
                    best_name.clone_from(&entry.candidate.title);
                }
                let headers_ready = downloaded >= entry.head_bytes;
                let buffer_ready = downloaded >= buffer_target;
                if planner::is_race_winner(headers_ready, buffer_ready, speed_bps, est_bitrate)
                    || (headers_ready && buffer_ready && elapsed >= 4.0)
                {
                    winner_idx = Some(i);
                    break;
                }
            }
        }

        if all_dropped {
            return self.promote_reserve_or_fail("No working peers found for this title.".to_owned()).await;
        }

        race.peers = best_peers;
        race.speed_mbps = best_speed_mbps;
        race.buffer_pct = best_buf_pct;
        if !best_name.is_empty() {
            race.source_name = best_name;
        }
        if any_has_metadata && matches!(race.phase, LoadingPhase::RacingSources) {
            race.phase = LoadingPhase::Buffering;
        }

        let raw = match race.phase {
            LoadingPhase::RacingSources => 0.06 + (elapsed / RACE_HANDSHAKE_SECS).min(1.0) * 0.24,
            LoadingPhase::Buffering | LoadingPhase::SwitchingSource => {
                0.30 + (best_buf_pct / 100.0) * 0.55
            }
            _ => race.max_progress,
        };
        race.advance_progress(raw);

        // Startup stall detection before frame 1: 0 peers at 5s or slow for 6s.
        let now = Instant::now();
        if best_peers == 0 {
            let since = *race.zero_peer_since.get_or_insert(now);
            if elapsed >= STARTUP_ZERO_PEERS_SECS && since.elapsed().as_secs_f32() >= 2.0 {
                return self.promote_reserve_or_fail("No peers responded for these sources.".to_owned()).await;
            }
        } else {
            race.zero_peer_since = None;
        }

        if any_has_metadata {
            let est_mbps = 2.0; // ~2 MB/s (~16 Mbps) baseline when exact bitrate unknown
            if best_speed_mbps < est_mbps * STARTUP_SLOW_FACTOR && best_buf_pct < 95.0 {
                let since = *race.slow_since.get_or_insert(now);
                if since.elapsed().as_secs_f32() >= STARTUP_SLOW_SECS && !race.reserve.is_empty() {
                    return self
                        .promote_reserve_or_fail("Sources were too slow to start.".to_owned())
                        .await;
                }
            } else {
                race.slow_since = None;
            }
        }

        if let Some(win) = winner_idx {
            self.crown_race_winner(win).await?;
        }
        Ok(())
    }

    async fn promote_reserve_or_fail(&mut self, fail_msg: String) -> anyhow::Result<()> {
        let Some(mut race) = self.loading_race.take() else {
            return Ok(());
        };
        for task in race.tasks {
            task.abort();
        }
        let handles: Vec<TorrentHandle> = race
            .entries
            .into_iter()
            .filter_map(|e| e.handle)
            .collect();
        if !handles.is_empty() {
            let engine = self.engine.clone();
            tokio::spawn(async move {
                for h in handles {
                    let _ = engine.remove(&h, true).await;
                }
            });
        }
        if !race.reserve.is_empty() {
            let next_batch: Vec<Candidate> = race.reserve.drain(..).collect();
            let prev_progress = race.max_progress;
            let request = race.request.clone();
            self.start_stream_race(request, next_batch).await?;
            if let Some(new_race) = self.loading_race.as_mut() {
                new_race.phase = LoadingPhase::SwitchingSource;
                new_race.max_progress = prev_progress;
            }
            return Ok(());
        }
        race.entries = Vec::new();
        race.tasks = Vec::new();
        race.phase = LoadingPhase::Failed(fail_msg);
        self.loading_race = Some(race);
        Ok(())
    }

    async fn crown_race_winner(&mut self, win_idx: usize) -> anyhow::Result<()> {
        let Some(race) = self.loading_race.as_mut() else {
            return Ok(());
        };
        race.winner = Some(win_idx);
        race.phase = LoadingPhase::StartingDecoder;
        race.advance_progress(0.86);

        let tasks = std::mem::take(&mut race.tasks);
        for task in tasks {
            task.abort();
        }

        let mut losers = Vec::new();
        let mut winning_handle = None;
        let mut winning_source = None;
        let mut winning_file = None;
        let mut winning_candidate = None;

        for (i, entry) in race.entries.iter_mut().enumerate() {
            if i == win_idx {
                winning_handle = entry.handle.take();
                winning_source = entry.source.take();
                winning_file = entry.file_id;
                winning_candidate = Some(entry.candidate.clone());
            } else {
                entry.dropped = true;
                if let Some(h) = entry.handle.take() {
                    losers.push(h);
                }
            }
        }
        if !losers.is_empty() {
            let engine = self.engine.clone();
            tokio::spawn(async move {
                for h in losers {
                    let _ = engine.remove(&h, true).await;
                }
            });
        }

        let (Some(handle), Some(source), Some(file_id), Some(candidate)) =
            (winning_handle, winning_source, winning_file, winning_candidate)
        else {
            return Ok(());
        };
        let request = race.request.clone();

        if self.library.title(&request.title.id).is_none() {
            self.library.titles.push(crate::library::Title {
                added_at: now_secs(),
                ..request.title.clone()
            });
            self.dirty = true;
        }
        let title = self
            .library
            .title(&request.title.id)
            .cloned()
            .unwrap_or_else(|| request.title.clone());
        let season_pack = matches!(
            candidate.source,
            Source::Torrent {
                season_pack: true,
                ..
            }
        );
        let binge = crate::planner::Binge {
            group: candidate.binge_group.clone(),
            release_group: crate::streams::release_group(&candidate.title),
            quality: candidate.quality.clone(),
        };
        self.attempts += 1;
        self.watch_stream(&request, &candidate);
        let target = StreamTarget {
            title,
            video_key: request.video_key.clone(),
            file_idx: Some(file_id),
            binge: (!season_pack && binge.is_usable()).then_some(binge),
            play: true,
            grab: false,
            attempt: self.attempts,
        };
        self.stream_targets.insert(source.clone(), target);
        self.streams.message = None;
        self.register(&source, handle, Some(BTreeSet::from([file_id])))
            .await
    }
}

/// Checks whether a mid-playback stall duration exceeds the failover threshold.
#[must_use]
pub fn mid_playback_stalled(stalled_for_secs: f32) -> bool {
    stalled_for_secs > MID_PLAYBACK_STALL_SECS
}
