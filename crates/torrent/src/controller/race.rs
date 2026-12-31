//! Parallel 2–3 candidate stream startup race and monotonic loading state.

use std::collections::BTreeSet;
use std::time::Instant;

use crate::engine::{Engine, TorrentHandle};
use crate::library::now_secs;
use crate::planner::{self, RACE_HANDSHAKE_SECS};
use crate::streams::{Candidate, Source};

use super::view::{LoadingPhase, LoadingSnapshot};

/// Longest a start-up holds downloads ahead back, should it never get going.
const YIELD_STARTUP_SECS: f32 = 90.0;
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
    /// Bytes fetched around the resume point, when playback starts part-way in,
    /// from `resume_start` in the file.
    pub resume_bytes: u64,
    pub resume_start: u64,
    /// When it joined.
    pub since: Instant,
    /// Its number in the warm-up that began it, whose answer is still to come.
    pub adopted: Option<usize>,
}

impl RaceEntry {
    fn new(candidate: Candidate, link: &str) -> Self {
        Self {
            candidate,
            source: link.starts_with("magnet:").then(|| link.to_owned()),
            handle: None,
            file_id: None,
            file_len: 0,
            head_bytes: 0,
            primed: false,
            dropped: false,
            resume_bytes: 0,
            resume_start: 0,
            since: Instant::now(),
            adopted: None,
        }
    }

    /// Still in the race, but without its file list for so long that another
    /// source may join beside it.
    fn silent(&self) -> bool {
        !self.dropped
            && self.file_id.is_none()
            && self.since.elapsed().as_secs_f32() >= planner::RACE_SILENT_SECS
    }
}

/// Active click-to-play startup race state on [`Controller`].
pub(super) struct LoadingRace {
    pub id: u64,
    pub request: StreamRequest,
    pub logo_url: Option<String>,
    pub started: Instant,
    pub phase: LoadingPhase,
    pub max_progress: f32,
    pub entries: Vec<RaceEntry>,
    pub winner: Option<usize>,
    pub tasks: Vec<tokio::task::AbortHandle>,
    pub source_name: String,
    pub peers: usize,
    pub speed_mibps: f64,
    pub buffer_pct: f32,
    /// About how long until the nearest source can play, once it can be told.
    pub wait_secs: Option<u32>,
    /// A `TorBox` Usenet answer is still to come; the race isn't lost until it is.
    pub service_pending: bool,
    /// When the first source was ready to play; the others get a moment more.
    pub ready_at: Option<Instant>,
    /// How many times the log said what a slow start waits for.
    pub told: u32,
    /// Milliseconds until the first source sent its file list.
    pub metadata_ms: Option<u64>,
}

impl LoadingRace {
    /// Only one source is tried: names it, with no race to watch.
    pub(super) fn show_source(&mut self, name: &str) {
        self.phase = LoadingPhase::StartingDecoder;
        name.clone_into(&mut self.source_name);
        self.advance_progress(0.85);
    }

    /// A source sent its file list: note when the first did, and move the bar
    /// on from racing to buffering.
    fn on_metadata(&mut self) {
        if self.metadata_ms.is_none() {
            let ms = self.started.elapsed().as_millis();
            self.metadata_ms = Some(u64::try_from(ms).unwrap_or(u64::MAX));
        }
        if matches!(self.phase, LoadingPhase::RacingSources) {
            self.phase = LoadingPhase::Buffering;
        }
    }

    /// Where the bar stands for the current phase, `elapsed` seconds in with
    /// the best candidate `buffer_pct` percent buffered.
    fn phase_progress(&self, elapsed: f32, buffer_pct: f32) -> f32 {
        match self.phase {
            LoadingPhase::RacingSources => {
                (elapsed / RACE_HANDSHAKE_SECS).min(1.0).mul_add(0.24, 0.06)
            }
            LoadingPhase::Buffering | LoadingPhase::SwitchingSource => {
                (buffer_pct / 100.0).mul_add(0.55, 0.30)
            }
            _ => self.max_progress,
        }
    }

    pub fn snapshot(&self) -> LoadingSnapshot {
        let elapsed_secs = self.started.elapsed().as_secs_f32();
        let failed = matches!(self.phase, LoadingPhase::Failed(_));
        LoadingSnapshot {
            title_id: self.request.title.id.clone(),
            video_key: self.request.video_key.clone(),
            logo_url: self.logo_url.clone(),
            phase: self.phase.clone(),
            elapsed_secs,
            progress: self.max_progress,
            show_switch_button: failed || elapsed_secs >= 12.0,
            source_name: self.source_name.clone(),
            peers: self.peers,
            speed_mibps: self.speed_mibps,
            buffer_pct: self.buffer_pct,
            wait_secs: matches!(self.phase, LoadingPhase::Buffering)
                .then_some(self.wait_secs)
                .flatten(),
        }
    }

    /// The source that leads, if any does yet.
    fn name_source(&mut self, best: String) {
        if !best.is_empty() {
            self.source_name = best;
        }
    }

    /// Every 15 seconds nothing is ready, says in the log what it waits for.
    fn tell_of_a_long_wait(&mut self) {
        let elapsed = self.started.elapsed().as_secs();
        if elapsed < u64::from(self.told + 1) * 15 {
            return;
        }
        self.told += 1;
        tracing::info!(
            elapsed,
            peers = self.peers,
            mibps = self.speed_mibps,
            opening = self.buffer_pct,
            needs = ?self.wait_secs,
            sources = self.entries.iter().filter(|e| !e.dropped).count(),
            "still waiting for the opening"
        );
    }

    /// The source is chosen and the player waits for its first frame: `watched`,
    /// its peers and bytes per second, is what the wait is about.
    fn await_first_frame(&mut self, watched: Option<(u32, f64)>) {
        let elapsed = self.started.elapsed().as_secs_f32();
        self.advance_progress(0.85 + (elapsed * 0.01).min(0.11));
        if let Some((peers, rate)) = watched {
            self.peers = usize::try_from(peers).unwrap_or(usize::MAX);
            self.speed_mibps = rate / (1024.0 * 1024.0);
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
        let logo_url = self.logo_for(&request.title);
        self.loading_race = Some(LoadingRace {
            id: self.race_seq,
            request: request.clone(),
            logo_url,
            started: Instant::now(),
            phase: LoadingPhase::RacingSources,
            max_progress: 0.04,
            entries: Vec::new(),
            winner: None,
            tasks: Vec::new(),
            source_name: String::new(),
            peers: 0,
            speed_mibps: 0.0,
            buffer_pct: 0.0,
            wait_secs: None,
            service_pending: false,
            ready_at: None,
            told: 0,
            metadata_ms: None,
        });
    }

    /// The logo of `title` for the loading screen. Looked up when it was saved
    /// without one, and shown once found.
    fn logo_for(&mut self, title: &crate::library::Title) -> Option<String> {
        let logo_of = |t: &crate::library::Title| t.metadata.as_ref()?.logo_url.clone();
        let known = self
            .library
            .title(&title.id)
            .and_then(logo_of)
            .or_else(|| logo_of(title));
        if known.is_none() {
            self.find_logo(title);
        }
        known
    }

    /// A play the viewer asked for is on its way to its first picture.
    pub(super) fn race_starting(&self) -> bool {
        self.loading_race
            .as_ref()
            .is_some_and(|r| !matches!(r.phase, LoadingPhase::Ready | LoadingPhase::Failed(_)))
    }

    /// The video a start-up race was for has shown its first picture.
    pub(super) fn race_shown(&self) -> bool {
        self.loading_race
            .as_ref()
            .is_some_and(|r| matches!(r.phase, LoadingPhase::Ready))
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
                    let _ = engine.discard(&handle).await;
                }
            });
        }
    }

    /// On exit: stops the start-up race and pre-warms and deletes their torrents
    /// (awaited, not in the background), so nothing speculative keeps downloading
    /// or stays on disk.
    pub(super) async fn shutdown_speculative(&mut self) {
        let mut handles = Vec::new();
        if let Some(race) = self.loading_race.take() {
            let winner = race.winner;
            for task in race.tasks {
                task.abort();
            }
            handles.extend(
                race.entries
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| winner != Some(*i))
                    .filter_map(|(_, e)| e.handle),
            );
        }
        for mut entry in self.prewarms.drain(..) {
            entry.abort_tasks();
            handles.extend(entry.take_all_handles());
        }
        for handle in handles {
            if let Err(e) = self.engine.discard(&handle).await {
                tracing::debug!(error = %e, "removing a speculative torrent on exit");
            }
        }
    }

    /// Pauses downloads ahead while the chosen video starts (for at most
    /// [`YIELD_STARTUP_SECS`]), stalls or falls behind, and for a while after a
    /// stall clears.
    pub(super) fn update_prefetch_yield(&mut self) {
        let starting = self.loading_race.as_ref().is_some_and(|r| {
            !matches!(r.phase, LoadingPhase::Ready | LoadingPhase::Failed(_))
                && r.started.elapsed().as_secs_f32() < YIELD_STARTUP_SECS
        });
        let stalled = self.mid_stall_since.is_some();
        let behind = self.failover.as_ref().is_some_and(|f| f.behind);
        let since = self.stall_cleared_at.map(|t| t.elapsed().as_secs_f32());
        let wanted = planner::yield_prefetch(starting, stalled, behind, since);
        if wanted != self.prefetch_yield {
            tracing::debug!(
                yielding = wanted,
                starting,
                stalled,
                behind,
                "downloads ahead"
            );
            self.prefetch_yield = wanted;
        }
    }

    /// Works out whether the other episodes wait for the one being watched.
    pub(super) fn update_comes_first(&mut self) {
        let on_screen = self
            .playing
            .clone()
            .or_else(|| self.pending_play.clone())
            .or_else(|| {
                let show = self.cast_show()?;
                Some((show.to_owned(), self.cast_file(show)?))
            });
        if on_screen.is_some() {
            self.last_watched.clone_from(&on_screen);
        }
        let first = self.last_watched.as_ref().and_then(|(show, file)| {
            let title = self.library.title_of(show)?.id.clone();
            let paused = self.library.download(show).is_none_or(|d| d.paused);
            let seen = self.library.progress(show, *file);
            if on_screen.is_none() && (paused || seen.is_some_and(|p| p.watched)) {
                return None;
            }
            let loaded = self.loaded.get(show)?;
            let len = loaded.videos.iter().find(|v| v.file_id == *file)?.len;
            let stats = Engine::stats(&loaded.handle);
            let have = stats.file_progress.get(*file).copied().unwrap_or(0);
            let video = planner::Watched {
                left: len.saturating_sub(have),
                on_screen: on_screen.is_some(),
                seen: seen.map_or(0.0, |p| p.position_secs / p.duration_secs.max(1.0)),
                behind: self.failover.as_ref().is_some_and(|f| f.behind),
                peers: stats.peers,
            };
            planner::watched_comes_first(&video).then(|| (title, show.clone()))
        });
        if first != self.comes_first {
            tracing::info!(waiting = first.is_some(), "the other episodes");
            self.comes_first = first;
        }
    }

    /// Whether `show` holds another episode of the title being watched, whose
    /// turn comes once that one is here.
    pub(super) fn waits_for_watched(&self, show: &str) -> bool {
        self.comes_first.as_ref().is_some_and(|(title, first)| {
            first != show && self.library.title_of(show).is_some_and(|t| t.id == *title)
        })
    }

    /// Those of `candidates` that may play, a release asked for by name first.
    fn viable(&mut self, request: &StreamRequest, candidates: Vec<Candidate>) -> Vec<Candidate> {
        let mut viable: Vec<Candidate> = self
            .in_chosen_audio(&request.title.id, &request.video_key, candidates, true)
            .into_iter()
            .filter(|c| c.rejected.is_none() && c.blocked.is_none())
            .collect();
        if let Some(name) = self.prefer_release.take() {
            viable.sort_by_key(|c| c.title != name);
        }
        viable
    }

    /// Starts racing up to 3 top ranked candidates in parallel.
    pub(super) async fn start_stream_race(
        &mut self,
        request: StreamRequest,
        candidates: Vec<Candidate>,
    ) -> anyhow::Result<()> {
        self.play_step("streams");
        let viable = self.viable(&request, candidates);
        let Some(first) = viable.first().cloned() else {
            self.drop_adopted();
            if let Some(race) = self.loading_race.as_mut() {
                race.phase = LoadingPhase::Failed(
                    "Nothing matches your quality settings. Pick a version yourself.".to_owned(),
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
            self.drop_adopted();
            if let Some(race) = self.loading_race.as_mut() {
                race.show_source(&first.title);
            }
            return Box::pin(self.play_stream(request, first)).await;
        }

        let count = planner::race_candidate_count(viable.len());
        // The best Usenet release races through TorBox alongside the torrents.
        let usenet = viable
            .iter()
            .find(|c| matches!(c.source, Source::Usenet { .. }))
            .cloned();
        let raced: Vec<Candidate> = viable
            .into_iter()
            .filter(|c| !matches!(c.source, Source::Usenet { .. }))
            .take(count)
            .collect();

        self.cancel_race_handles();
        self.race_seq += 1;
        let race_id = self.race_seq;
        let mut tasks = Vec::new();
        let mut entries = Vec::with_capacity(raced.len());

        for (index, candidate) in raced.into_iter().enumerate() {
            let link = match &candidate.source {
                Source::Torrent { link, .. } => link.clone(),
                Source::Http { .. } | Source::Usenet { .. } => continue,
            };
            let mut entry = RaceEntry::new(candidate, &link);
            if !self.adopt_into(&mut entry) {
                tasks.push(self.spawn_race_add(race_id, index, link));
            }
            entries.push(entry);
        }
        if entries.iter().any(|e| e.adopted.is_some()) {
            tasks.append(&mut self.adopted.tasks);
        }
        self.drop_adopted();

        // The debrid service races too, on the best-ranked release.
        let warm = entries
            .first()
            .and_then(|e| self.take_warm_link(&e.candidate, &request.video_key));
        if warm.is_none()
            && let Some(entry) = entries.first()
            && let Some(task) = self.spawn_debrid(race_id, &entry.candidate, &request.video_key)
        {
            tasks.push(task);
        }
        let usenet_task = usenet.and_then(|c| self.spawn_usenet(race_id, &c, &request.video_key));
        let service_pending = usenet_task.is_some();
        tasks.extend(usenet_task);
        let source_name = entries
            .first()
            .map(|e| e.candidate.title.clone())
            .unwrap_or_default();
        let logo_url = self.logo_for(&request.title);
        self.loading_race = Some(LoadingRace {
            id: race_id,
            request,
            logo_url,
            started: Instant::now(),
            phase: LoadingPhase::RacingSources,
            max_progress: 0.08,
            entries,
            winner: None,
            tasks,
            source_name,
            peers: 0,
            speed_mibps: 0.0,
            buffer_pct: 0.0,
            wait_secs: None,
            service_pending,
            ready_at: None,
            told: 0,
            metadata_ms: None,
        });
        if let Some((candidate, ready)) = warm {
            return self.on_debrid(race_id, candidate, Ok(Some(ready))).await;
        }
        Ok(())
    }

    /// Gives a race entry the torrent a warm-up already added for it, or began
    /// to. Returns whether there was one.
    fn adopt_into(&mut self, entry: &mut RaceEntry) -> bool {
        let key = entry.candidate.key();
        let warmed = &mut self.adopted.candidates;
        let Some(index) = warmed
            .iter()
            .position(|c| !c.dropped && c.candidate.key() == key)
        else {
            return false;
        };
        if let Some(cand) = warmed.get_mut(index)
            && let (Some(handle), Some(source)) = (cand.handle.take(), cand.source.take())
        {
            entry.handle = Some(handle);
            entry.source = Some(source);
        } else {
            entry.adopted = Some(index);
        }
        tracing::info!(release = %entry.candidate.title, waiting = entry.adopted.is_some(), "the race takes over a warmed-up source");
        true
    }

    /// The next torrents worth racing that are not in the race yet, from every
    /// search reply so far, best first.
    fn next_to_race(&self, race: &LoadingRace) -> Vec<(Candidate, String)> {
        if self.streams.title_id != race.request.title.id
            || self.streams.video_key != race.request.video_key
        {
            return Vec::new();
        }
        let racing: Vec<String> = race.entries.iter().map(|e| e.candidate.key()).collect();
        let (title, key) = (&self.streams.title_id, &self.streams.video_key);
        self.in_chosen_audio(title, key, self.streams.candidates.clone(), true)
            .iter()
            .filter(|c| c.rejected.is_none() && c.blocked.is_none())
            .filter_map(|c| match &c.source {
                Source::Torrent { link, .. } => Some((c, link)),
                Source::Http { .. } | Source::Usenet { .. } => None,
            })
            .filter(|(c, _)| !racing.contains(&c.key()))
            .take(planner::RACE_MOST)
            .map(|(c, link)| (c.clone(), link.clone()))
            .collect()
    }

    /// Lets more sources join where one fell out or stays silent, and ends a
    /// race that can't be won. Returns whether it goes on.
    fn refill_race(&mut self) -> bool {
        let Some(race) = self.loading_race.as_ref() else {
            return false;
        };
        let running = race.entries.iter().filter(|e| !e.dropped).count();
        let silent = race.entries.iter().filter(|e| e.silent()).count();
        let next = self.next_to_race(race);
        let room = planner::race_room(running, silent);
        if room > 0 && !next.is_empty() {
            let (id, first) = (race.id, race.entries.len());
            let joining: Vec<_> = next.into_iter().take(room).collect();
            tracing::info!(
                running,
                silent,
                joining = joining.len(),
                "more sources race"
            );
            let mut entries = Vec::new();
            let mut tasks = Vec::new();
            for (index, (candidate, link)) in joining.into_iter().enumerate() {
                entries.push(RaceEntry::new(candidate, &link));
                tasks.push(self.spawn_race_add(id, first + index, link));
            }
            if let Some(race) = self.loading_race.as_mut() {
                race.entries.append(&mut entries);
                race.tasks.append(&mut tasks);
            }
            return true;
        }
        let searching = self.streams_pending > 0 && self.streams.title_id == race.request.title.id;
        let listed = race
            .entries
            .iter()
            .any(|e| !e.dropped && e.file_id.is_some());
        let newest = race
            .entries
            .iter()
            .filter(|e| !e.dropped)
            .map(|e| e.since.elapsed().as_secs_f32())
            .reduce(f32::min);
        let more = searching || race.service_pending || !next.is_empty();
        if !planner::race_lost(running, newest.filter(|_| !listed), more) {
            return true;
        }
        let text = if running == 0 {
            "This one isn't available right now. Try another version."
        } else {
            "Nobody is sharing this right now. Try again later, or another version."
        };
        if let Some(race) = self.loading_race.as_mut() {
            race.phase = LoadingPhase::Failed(text.to_owned());
        }
        false
    }

    /// Resolves a race candidate's link and adds its torrent in the background,
    /// reporting back as `CatalogReply::RaceHandle`.
    fn spawn_race_add(&self, race_id: u64, index: usize, link: String) -> tokio::task::AbortHandle {
        let engine = self.engine.clone();
        let tx = self.catalog_tx.clone();
        let torrents_dir = self.torrents_dir.clone();
        let own = crate::indexer::origins(&self.library.settings.indexers);
        tokio::spawn(async move {
            let result = async {
                let source = resolve_race_link(link, &own, &torrents_dir).await?;
                let handle = engine.add_for_race(&source).await?;
                anyhow::Ok((source, handle))
            }
            .await;
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::RaceHandle {
                    race_id,
                    index,
                    result,
                })
                .await;
        })
        .abort_handle()
    }

    fn discard_handles(&self, handles: Vec<TorrentHandle>) {
        for handle in handles {
            self.discard_handle(handle);
        }
    }

    /// Removes a torrent the race no longer needs, with its files, in the background.
    pub(super) fn discard_handle(&self, handle: TorrentHandle) {
        let engine = self.engine.clone();
        tokio::spawn(async move {
            if let Err(e) = engine.discard(&handle).await {
                tracing::debug!(error = %e, "removing a discarded torrent");
            }
        });
    }

    pub(super) fn on_race_handle(
        &mut self,
        race_id: u64,
        index: usize,
        result: anyhow::Result<(String, TorrentHandle)>,
    ) {
        let Some(race) = self.loading_race.as_mut().filter(|r| r.id == race_id) else {
            if let Ok((_, handle)) = result {
                self.discard_handle(handle);
            }
            return;
        };
        let Some(entry) = race.entries.get_mut(index) else {
            return;
        };
        if entry.dropped || race.winner.is_some() {
            if let Ok((_, handle)) = result {
                self.discard_handle(handle);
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

    /// Polls the racing sources, drops only those that can't play the video,
    /// primes headers/buffers, and promotes the winner.
    pub(super) async fn tick_race(&mut self) -> anyhow::Result<()> {
        let watched = self.failover.as_ref().map(|f| (f.peers_now, f.rate));
        let Some(race) = self.loading_race.as_mut() else {
            return Ok(());
        };
        if matches!(
            race.phase,
            LoadingPhase::Ready | LoadingPhase::Failed(_) | LoadingPhase::StartingDecoder
        ) {
            if matches!(race.phase, LoadingPhase::StartingDecoder) && !self.position_trusted {
                race.await_first_frame(watched);
            }
            return Ok(());
        }

        if !self.refill_race() {
            return Ok(());
        }
        let Some(race) = self.loading_race.as_mut() else {
            return Ok(());
        };
        let elapsed = race.started.elapsed().as_secs_f32();
        let video_key = race.request.video_key.clone();
        let title_id = race.request.title.id.clone();
        let resume = self.resume_point(&title_id, &video_key);
        let Some(race) = self.loading_race.as_mut() else {
            return Ok(());
        };

        // All stay in the race, silent ones too. Once one holds its opening
        // without a gap, the others get a moment to show they're faster, then the
        // best of those ready wins. The UI offers another version after 12 s.
        let mut best_peers = 0_usize;
        let mut best_speed = 0.0_f64;
        let mut best_buf_pct = 0.0_f32;
        let mut best_name = String::new();
        let mut wait: Option<u32> = None;
        let mut ready = Vec::new();
        let mut loading = false;
        let mut any_has_metadata = false;
        let mut discard = Vec::new();

        for (i, entry) in race.entries.iter_mut().enumerate() {
            if entry.dropped || entry.handle.is_none() {
                continue;
            }
            if entry.file_id.is_none() {
                choose_race_file(&self.engine, entry, &video_key, resume).await;
                if entry.dropped {
                    discard.extend(entry.handle.take());
                    continue;
                }
            }
            let Some(handle) = entry.handle.as_ref() else {
                continue;
            };

            let stats = Engine::stats(handle);
            best_peers = best_peers.max(usize::try_from(stats.peers).unwrap_or(usize::MAX));
            if stats.down_mibps > best_speed {
                best_speed = stats.down_mibps;
                best_name.clone_from(&entry.candidate.title);
            }
            let Some(fid) = entry.file_id else {
                loading = true;
                continue;
            };
            any_has_metadata = true;
            let (buf_pct, score, needs) = readiness(&self.engine, entry, handle, fid, &stats);
            wait = wait.into_iter().chain(needs).min();
            if buf_pct > best_buf_pct {
                best_buf_pct = buf_pct;
                best_name.clone_from(&entry.candidate.title);
            }
            match score {
                Some(score) => ready.push((i, score)),
                None => loading = true,
            }
        }

        self.discard_handles(discard);
        let Some(race) = self.loading_race.as_mut() else {
            return Ok(());
        };

        race.peers = best_peers;
        race.speed_mibps = best_speed;
        race.buffer_pct = best_buf_pct;
        race.wait_secs = wait;
        race.name_source(best_name);
        if any_has_metadata {
            race.on_metadata();
        }

        let raw = race.phase_progress(elapsed, best_buf_pct);
        race.advance_progress(raw);

        if !ready.is_empty() && race.ready_at.is_none() {
            race.ready_at = Some(Instant::now());
        }
        let waited = race.ready_at.map_or(0.0, |at| at.elapsed().as_secs_f32());
        if ready.is_empty() {
            race.tell_of_a_long_wait();
        }
        self.time_race(any_has_metadata, !ready.is_empty());
        if let Some(win) = planner::race_winner(&ready, waited, loading) {
            self.crown_race_winner(win).await?;
        }
        Ok(())
    }

    /// Notes how far the race has come, for the log.
    fn time_race(&mut self, listed: bool, held: bool) {
        if listed {
            self.play_step("file list");
        }
        if held {
            self.play_step("opening held");
        }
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
        let mut winner = None;
        let mut runner_up = None;
        for (i, entry) in race.entries.iter_mut().enumerate() {
            if i == win_idx {
                winner = Some((
                    entry.handle.take(),
                    entry.source.take(),
                    entry.file_id,
                    entry.candidate.clone(),
                ));
                continue;
            }
            entry.dropped = true;
            let Some(handle) = entry.handle.take() else {
                continue;
            };
            // The best-ranked loser that has its file list stays on hand.
            match (&runner_up, entry.file_id, entry.source.take()) {
                (None, Some(file_id), Some(source)) => {
                    runner_up = Some((handle, source, file_id, entry.candidate.clone()));
                }
                _ => losers.push(handle),
            }
        }
        let request = race.request.clone();
        if let Some(old) = self.standby.take() {
            losers.push(old.handle);
        }
        if let Some((handle, source, file_id, candidate)) = runner_up {
            self.standby = Some(Standby::new(
                &request, candidate, source, handle, file_id, false,
            ));
        }
        for handle in losers {
            self.discard_handle(handle);
        }

        let Some((Some(handle), Some(source), Some(file_id), candidate)) = winner else {
            return Ok(());
        };
        Box::pin(self.play_raced(request, candidate, source, handle, file_id)).await
    }

    /// Plays video `file_id` of `handle`, a torrent a race added for `request`:
    /// hands it to the library and watches it.
    pub(super) async fn play_raced(
        &mut self,
        request: StreamRequest,
        candidate: Candidate,
        source: String,
        handle: TorrentHandle,
        file_id: usize,
    ) -> anyhow::Result<()> {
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
        let binge = crate::streams::binge_of(&candidate);
        self.attempts += 1;
        self.watch_stream(&request, &candidate);
        let target = StreamTarget {
            title,
            video_key: request.video_key.clone(),
            file_idx: Some(file_id),
            binge: Some(binge),
            play: true,
            grab: false,
            attempt: self.attempts,
            dropped: false,
        };
        self.stream_targets.insert(source.clone(), target);
        self.streams.message = None;
        self.register(&source, handle, Some(BTreeSet::from([file_id])))
            .await
    }

    /// Pauses the standby once the winner is well ahead, and lets it go after a
    /// minute or once the winner is no longer watched.
    pub(super) fn check_standby(&mut self) {
        let Some(standby) = self.standby.as_ref() else {
            return;
        };
        let keeps_up = self.failover.as_ref().and_then(|f| {
            let (id, file) = f.loaded.as_ref()?;
            let len = self
                .loaded
                .get(id)?
                .videos
                .iter()
                .find(|v| v.file_id == *file)?
                .len;
            Some(f.rate / planner::estimated_bitrate_bps(len, None))
        });
        let age = standby.since.elapsed().as_secs_f32();
        match planner::standby_action(age, keeps_up) {
            planner::StandbyAction::Keep => {}
            planner::StandbyAction::Pause => {
                if !standby.paused {
                    let (engine, handle) = (self.engine.clone(), standby.handle.clone());
                    // Waits for what it is writing to the drive.
                    tokio::spawn(async move {
                        if let Err(e) = engine.pause(&handle).await {
                            tracing::debug!(error = %e, "pausing the standby");
                        }
                    });
                    if let Some(standby) = self.standby.as_mut() {
                        standby.paused = true;
                    }
                }
            }
            planner::StandbyAction::Drop => {
                if let Some(standby) = self.standby.take() {
                    self.discard_handle(standby.handle);
                }
            }
        }
    }

    /// Plays the standby in place of a stalled stream for `request`, if there
    /// is one for the same video that isn't `failed` or blocked. Returns whether
    /// it did.
    pub(super) async fn play_standby(
        &mut self,
        request: &StreamRequest,
        failed: &Candidate,
    ) -> anyhow::Result<bool> {
        let Some(standby) = self.standby.take() else {
            return Ok(false);
        };
        let usable = standby.title_id == request.title.id
            && standby.video_key == request.video_key
            && standby.candidate.key() != failed.key()
            && self
                .library
                .blocked(
                    &request.title.id,
                    &request.video_key,
                    &standby.candidate.key(),
                )
                .is_none();
        if !usable {
            self.discard_handle(standby.handle);
            return Ok(false);
        }
        tracing::info!(release = %standby.candidate.title, "failing over to the standby");
        self.warm_start = Some((standby.handle.info_hash().as_string(), true));
        if standby.paused
            && let Err(e) = self.engine.resume(&standby.handle).await
        {
            tracing::debug!(error = %e, "resuming the standby");
        }
        if let Some(race) = self.loading_race.as_mut() {
            race.phase = LoadingPhase::StartingDecoder;
            race.source_name.clone_from(&standby.candidate.title);
            race.advance_progress(0.86);
        }
        self.play_raced(
            request.clone(),
            standby.candidate,
            standby.source,
            standby.handle,
            standby.file_id,
        )
        .await?;
        Ok(true)
    }
}

/// A race's runner-up, kept for a minute in case the winner stalls: its torrent
/// has the file list and the video's opening, so it can take over at once.
pub(super) struct Standby {
    title_id: String,
    video_key: String,
    candidate: Candidate,
    source: String,
    handle: TorrentHandle,
    file_id: usize,
    since: Instant,
    paused: bool,
}

impl Standby {
    pub(super) fn into_handle(self) -> TorrentHandle {
        self.handle
    }

    pub(super) fn new(
        request: &StreamRequest,
        candidate: Candidate,
        source: String,
        handle: TorrentHandle,
        file_id: usize,
        paused: bool,
    ) -> Self {
        Self {
            title_id: request.title.id.clone(),
            video_key: request.video_key.clone(),
            candidate,
            source,
            handle,
            file_id,
            since: Instant::now(),
            paused,
        }
    }

    pub(super) fn handle(self) -> TorrentHandle {
        self.handle
    }
}

/// How far a race entry playing video `fid` has buffered its opening, in
/// percent, and its score once it can start: the headers and first second held
/// without a gap (and the resume window's start, when resuming). The stream
/// server keeps reading ahead from the play head after that.
fn readiness(
    engine: &Engine,
    entry: &RaceEntry,
    handle: &TorrentHandle,
    fid: usize,
    stats: &crate::engine::TransferStats,
) -> (f32, Option<f64>, Option<u32>) {
    let head_run = engine.contiguous_from(handle, fid, 0);
    let start = planner::race_start_bytes(entry.file_len, entry.head_bytes);
    let buf_pct = planner::percent_of(head_run, start.buffer);
    let resume_run = if entry.resume_bytes > 0 {
        engine.contiguous_from(handle, fid, entry.resume_start)
    } else {
        0
    };
    let download_bps = stats.down_mibps * 1024.0 * 1024.0;
    if !planner::race_ready(head_run, start, resume_run, entry.resume_bytes) {
        let missing = planner::race_missing(head_run, start, resume_run, entry.resume_bytes);
        return (buf_pct, None, planner::wait_secs(missing, download_bps));
    }
    let bitrate = planner::estimated_bitrate_bps(entry.file_len, None);
    let peers = usize::try_from(stats.peers).unwrap_or(usize::MAX);
    let score = planner::race_score(download_bps, bitrate, peers, entry.candidate.seeders);
    (buf_pct, Some(score), Some(0))
}

/// A magnet as it is; an indexer's download link followed to its magnet, or to a
/// `.torrent` saved under `torrents_dir`.
async fn resolve_race_link(
    link: String,
    own: &[String],
    torrents_dir: &std::path::Path,
) -> anyhow::Result<String> {
    if link.starts_with("magnet:") {
        return Ok(link);
    }
    match crate::indexer::resolve(&link, own).await? {
        crate::indexer::Resolved::Magnet(magnet) => Ok(magnet),
        crate::indexer::Resolved::Torrent(bytes) => {
            let id = super::streams::fnv1a_64_pub(&bytes);
            let path = torrents_dir.join(format!("race-{id:016x}.torrent"));
            tokio::fs::create_dir_all(torrents_dir).await?;
            tokio::fs::write(&path, &bytes).await?;
            Ok(path.to_string_lossy().into_owned())
        }
    }
}

/// Picks the file to play in a race entry whose torrent has just sent its file
/// list, selects it and fetches its start and end first; drops the entry when the
/// torrent doesn't hold the episode.
async fn choose_race_file(
    engine: &Engine,
    entry: &mut RaceEntry,
    video_key: &str,
    resume: Option<(f64, Option<f64>)>,
) {
    let Some(handle) = entry.handle.as_ref() else {
        return;
    };
    let Ok(videos) = Engine::videos(handle) else {
        return;
    };
    let file_idx = match &entry.candidate.source {
        Source::Torrent { file_idx, .. } => *file_idx,
        Source::Http { .. } | Source::Usenet { .. } => None,
    };
    let Some(video) = planner::pick_video(&videos, file_idx, video_key) else {
        if !videos.is_empty() {
            tracing::debug!(release = %entry.candidate.title, "torrent lacks this episode; dropping it");
            entry.dropped = true;
        }
        return;
    };
    entry.file_id = Some(video.file_id);
    entry.file_len = video.len;
    entry.head_bytes = planner::head_tail_bytes(video.len).0;
    if let Err(e) = engine
        .select_files(handle, &std::collections::HashSet::from([video.file_id]))
        .await
    {
        tracing::debug!(error = %e, "selecting a race file");
    }
    let window = resume.and_then(|(at, duration)| planner::resume_window(video.len, at, duration));
    entry.resume_bytes = window.as_ref().map_or(0, |w| w.end - w.start);
    entry.resume_start = window.as_ref().map_or(0, |w| w.start);
    engine.prime_for_race(handle, video.file_id, window);
    entry.primed = true;
}
