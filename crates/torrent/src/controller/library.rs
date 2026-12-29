//! Adding torrents to the library, planning their downloads, and removing them.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Context as _;

use crate::engine::{Engine, TorrentHandle};
use crate::episode::match_subtitles;
use crate::library::{Download, now_secs};
use crate::planner::{self, EpisodeState, Policy};

use super::picks::Pick;
use super::{
    Added, ChoiceFile, Controller, FileChoice, Loaded, TitleList, remove_saved_torrent, shorten,
};

impl Controller {
    pub(super) fn spawn_add(&self, source: String) {
        let engine = self.engine.clone();
        let tx = self.added_tx.clone();
        tokio::spawn(async move {
            let result = engine.add(&source).await;
            let _closed_receiver_is_fine = tx.send(Added { source, result }).await;
        });
    }

    /// Starts loading every download in the library.
    pub(super) fn load_saved(&mut self) {
        let saved: Vec<String> = self
            .library
            .downloads
            .iter()
            .map(|d| d.id.clone())
            .collect();
        for id in saved {
            self.retry_load(&id);
        }
    }

    /// Loads a library download's torrent (again), unless it is loaded or loading.
    pub(super) fn retry_load(&mut self, id: &str) {
        if self.loaded.contains_key(id) || self.loading.contains(id) {
            return;
        }
        let Some(source) = self.library.download(id).map(|d| d.source.clone()) else {
            return;
        };
        self.load_errors.remove(id);
        self.loading.insert(id.to_owned());
        self.spawn_add(source);
    }

    /// The title's name, else the torrent's.
    pub(super) fn display_name(&self, download_id: &str) -> Option<String> {
        self.library
            .title_of(download_id)
            .map(|t| t.name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| self.library.download(download_id).map(|d| d.name.clone()))
    }

    pub(super) fn show_for_source(&self, source: &str) -> Option<String> {
        self.library
            .downloads
            .iter()
            .find(|s| s.source == source)
            .map(|s| s.id.clone())
    }

    pub(super) async fn handle_added(&mut self, added: Added) -> anyhow::Result<()> {
        self.adding.retain(|s| s != &added.source);
        let handle = match added.result {
            Ok(handle) => handle,
            Err(e) => {
                let known = self
                    .library
                    .downloads
                    .iter()
                    .find(|s| s.source == added.source)
                    .map(|s| s.id.clone());
                if let Some(id) = known {
                    self.loading.remove(&id);
                    self.load_errors.insert(id, crate::plain::why(&e));
                }
                let target = self.stream_targets.remove(&added.source);
                if target.is_some_and(|t| t.dropped) {
                    return Ok(());
                }
                return Err(e.context(format!("couldn't add {}", shorten(&added.source))));
            }
        };
        if self.inspecting.remove(&added.source) {
            let videos = Engine::videos(&handle)?;
            if videos.len() > 1 {
                let id = handle.info_hash().as_string();
                let kept = self.library.download(&id).and_then(|s| s.files.clone());
                let choice = FileChoice {
                    source: added.source.clone(),
                    name: handle.name().unwrap_or_else(|| id.clone()),
                    preselected: kept.map_or_else(
                        || videos.iter().map(|v| v.file_id).collect(),
                        |k| k.into_iter().collect(),
                    ),
                    files: videos
                        .iter()
                        .map(|v| ChoiceFile {
                            file_id: v.file_id,
                            path: v.path.clone(),
                            episode: v.number.map(|_| v.label()),
                            len: v.len,
                        })
                        .collect(),
                };
                self.choosing.retain(|(c, _)| c.source != added.source);
                self.choosing.push((choice, handle));
                return Ok(());
            }
        }
        self.register(&added.source, handle, None).await
    }

    /// Removes a torrent that was only loaded to look inside, unless something else uses it.
    pub(super) async fn drop_unused(&self, handle: &TorrentHandle) -> anyhow::Result<()> {
        let id = handle.info_hash().as_string();
        if self.library.download(&id).is_none() {
            self.engine.remove(handle, false).await?;
        }
        Ok(())
    }

    /// Puts a loaded torrent into the library (if new), plans its downloads, and
    /// plays it when a stream or a pending play was waiting for it.
    ///
    /// `files` replaces the show's chosen videos when given.
    pub(super) async fn register(
        &mut self,
        source: &str,
        handle: TorrentHandle,
        files: Option<std::collections::BTreeSet<usize>>,
    ) -> anyhow::Result<()> {
        let id = handle.info_hash().as_string();
        self.loading.remove(&id);
        self.load_errors.remove(&id);
        // Taken now, so a failure below doesn't leave it behind.
        let mut stream_target = self.stream_targets.remove(source);
        if stream_target
            .as_ref()
            .is_some_and(|t| t.dropped || (t.play && t.attempt != self.attempts))
        {
            // Another stream was chosen, or took over from this stalled one, or
            // its title was removed.
            if self.library.download(&id).is_none() {
                tracing::info!(torrent = %id, "dropping a stream no longer wanted");
                let engine = self.engine.clone();
                tokio::spawn(async move {
                    if let Err(e) = engine.remove(&handle, true).await {
                        tracing::warn!(error = format!("{e:#}"), "dropping a stream");
                    }
                });
                return Ok(());
            }
            stream_target = None;
        }
        // A race or pre-warm winner is the library's now, never a loser to delete.
        self.engine.adopt(&handle);
        let mut videos = Engine::videos(&handle)?;
        let name = handle.name().unwrap_or_else(|| id.clone());

        // Magnets need peers just to learn the file list; keep a .torrent instead so
        // the show loads instantly on the next start, even with nobody online.
        if let Some(download) = self.library.download(&id)
            && download.source.starts_with("magnet:")
            && let Some(kept) = self
                .cache_magnet(&download.source.clone(), &handle, &id)
                .await
        {
            if let Some(download) = self.library.download_mut(&id) {
                download.source = kept;
            }
            self.dirty = true;
        }
        if self.library.download(&id).is_none() {
            let title = stream_target.as_ref().map(|t| t.title.clone());
            let mut source = self.keep_source(source, &id).await?;
            if source.starts_with("magnet:")
                && let Some(kept) = self.cache_magnet(&source, &handle, &id).await
            {
                source = kept;
            }
            self.library.add_download(
                Download {
                    id: id.clone(),
                    name,
                    source,
                    added_at: now_secs(),
                    ..Download::default()
                },
                title,
            );
            self.dirty = true;
        }
        if let (Some(files), Some(download)) = (files, self.library.download_mut(&id)) {
            download.files = Some(files);
            self.dirty = true;
        }
        // Which episode each file is, from all its videos (also moves progress an
        // older library kept by file index).
        if self.library.map_files(&id, &videos) {
            self.dirty = true;
        }
        if let Some(keep) = self.library.download(&id).and_then(|d| d.files.as_ref()) {
            // A choice that fits none of its files would leave an empty page.
            if videos.iter().any(|v| keep.contains(&v.file_id)) {
                videos.retain(|v| keep.contains(&v.file_id));
            }
        }
        let subtitles = match_subtitles(&videos, &Engine::files(&handle)?);
        self.loaded.insert(
            id.clone(),
            Loaded {
                handle,
                videos,
                subtitles,
            },
        );
        self.request_metadata(&id);
        self.apply_plan(&id);
        if let Some(target) = stream_target {
            return self.finish_stream(&id, source, target).await;
        }
        if let Some((show, file_id)) = self.pending_play.take() {
            if show == id {
                self.play(&show, file_id).await?;
            } else {
                self.pending_play = Some((show, file_id));
            }
        }
        Ok(())
    }

    /// Local `.torrent` files are copied into the data folder so the show still loads
    /// after the original is moved or deleted.
    pub(super) async fn keep_source(&self, source: &str, id: &str) -> anyhow::Result<String> {
        let path = Path::new(source);
        if source.contains("://")
            || source.starts_with("magnet:")
            || path.starts_with(&self.torrents_dir)
        {
            return Ok(source.to_owned());
        }
        tokio::fs::create_dir_all(&self.torrents_dir).await?;
        let kept = self.torrents_dir.join(format!("{id}.torrent"));
        tokio::fs::copy(path, &kept)
            .await
            .with_context(|| format!("saving a copy of {source}"))?;
        Ok(kept.to_string_lossy().into_owned())
    }

    /// Writes a `.torrent` for a magnet-added torrent (its info plus the magnet's
    /// trackers) and returns its path, or `None` when that is not possible.
    pub(super) async fn cache_magnet(
        &self,
        magnet: &str,
        handle: &TorrentHandle,
        id: &str,
    ) -> Option<String> {
        let bytes = crate::webseed::torrent_file(
            &Engine::info_bytes(handle)?,
            &crate::webseed::magnet_trackers(magnet),
        );
        let kept = self.torrents_dir.join(format!("{id}.torrent"));
        let written = match tokio::fs::create_dir_all(&self.torrents_dir).await {
            Ok(()) => tokio::fs::write(&kept, bytes).await,
            Err(e) => Err(e),
        };
        match written {
            Ok(()) => Some(kept.to_string_lossy().into_owned()),
            Err(e) => {
                tracing::warn!(path = %kept.display(), error = %e, "saving a magnet's .torrent; keeping the magnet");
                None
            }
        }
    }

    pub(super) fn apply_all_plans(&mut self) {
        if self.vpn_state == crate::planner::VpnState::PausedByVpn {
            return;
        }
        self.planned_at = Some(std::time::Instant::now());
        let ids: Vec<String> = self.loaded.keys().cloned().collect();
        for id in ids {
            self.apply_plan(&id);
        }
    }

    /// What the planner needs to know of each video in `loaded`.
    fn episode_states(&self, show_id: &str, loaded: &Loaded) -> Vec<EpisodeState> {
        loaded
            .videos
            .iter()
            .map(|v| EpisodeState {
                file_id: v.file_id,
                watched: self
                    .library
                    .progress(show_id, v.file_id)
                    .is_some_and(|p| p.watched),
                deleted: self.library.is_deleted(show_id, v.file_id),
                pieces: Engine::piece_range(&loaded.handle, v.file_id).unwrap_or((0, 0)),
            })
            .collect()
    }

    /// A film's extras aren't "the next episodes": unless the viewer chose them,
    /// only the film is fetched.
    fn fetches_only_the_film(&self, show_id: &str, kind: crate::library::TitleKind) -> bool {
        kind == crate::library::TitleKind::Movie
            && self
                .library
                .download(show_id)
                .is_some_and(|d| d.files.is_none())
    }

    /// Adds what the viewer asked to download of `show_id` to its plan.
    fn plan_asked(
        &self,
        show_id: &str,
        states: &[planner::EpisodeState],
        plan: &mut planner::Plan,
    ) {
        if let Some(download) = self.library.download(show_id) {
            planner::add_asked(plan, states, &download.asked);
        }
    }

    /// Selects the files the planner wants and deletes the ones it is done with.
    pub(super) fn apply_plan(&mut self, show_id: &str) {
        let (Some(loaded), Some(title)) =
            (self.loaded.get(show_id), self.library.title_of(show_id))
        else {
            return;
        };
        let states = self.episode_states(show_id, loaded);
        // A TV may play one episode while another, or another title, plays here.
        let cast = self.cast_file(show_id);
        // An episode waiting to play (its torrent is reloading) counts as playing, so
        // it is downloaded rather than cleaned up again.
        let playing = self
            .playing
            .as_ref()
            .or(self.pending_play.as_ref())
            .filter(|(s, _)| s == show_id)
            .map(|(_, f)| *f)
            .or(cast);
        let settings = &self.library.settings;
        // While the episode on screen starts or stalls, it gets all the bandwidth:
        // nothing ahead of it, and no other show, downloads meanwhile.
        let yielding = self.prefetch_yield;
        // So does the rest of its title until all of it is here.
        let first = self.comes_first.as_ref();
        let watched_first = playing.is_some() && first.is_some_and(|(_, first)| first == show_id);
        let lookahead = if yielding || watched_first {
            0
        } else {
            self.wanted_ahead(title)
        };
        let states = if self.fetches_only_the_film(show_id, title.kind) {
            planner::film_only(&states, crate::library::film_file(&loaded.videos), playing)
        } else {
            states
        };
        let mut plan = planner::plan(
            &states,
            playing,
            Policy {
                lookahead,
                delete_watched: settings.delete_watched && !title.keep_downloaded,
            },
        );
        if !yielding && !watched_first {
            self.plan_asked(show_id, &states, &mut plan);
        }
        plan.delete.retain(|f| Some(*f) != cast);
        plan.download.extend(cast);
        let handle = loaded.handle.clone();

        // A cleaned-up episode only comes back when the viewer plays it (see `play`);
        // reviving it here re-added the torrent every tick and fought the cleanup.
        let deleted: HashSet<usize> = states
            .iter()
            .filter(|s| s.deleted)
            .map(|s| s.file_id)
            .collect();

        // Subtitle files are tiny; fetch them along with their episodes.
        let mut download: HashSet<usize> = plan
            .download
            .iter()
            .copied()
            .filter(|f| !deleted.contains(f))
            .filter(|_| !yielding || playing.is_some())
            .collect();
        for file_id in &plan.download {
            if let Some(subs) = loaded.subtitles.get(file_id) {
                download.extend(subs.iter().map(|s| s.file_id));
            }
        }
        let transfer = Engine::stats(&handle);
        let planned = loaded
            .videos
            .iter()
            .filter(|v| download.contains(&v.file_id))
            .fold((0, 0), |(done, total), v| {
                let have = transfer.file_progress.get(v.file_id).copied().unwrap_or(0);
                (done + have.min(v.len), total + v.len)
            });
        let before = self.planned.insert(show_id.to_owned(), planned);
        if playing.is_none() && planner::just_finished(before, planned) {
            self.notify_downloaded(show_id);
        }
        // Paused by the viewer, waiting its turn in the queue, blocked by the
        // free-space guard, or outside the download schedule / on a metered link.
        let remaining = planned.1.saturating_sub(planned.0);
        if !self.queue_runs(show_id)
            || (playing.is_none()
                && (!self.background_download_allowed()
                    || !planner::has_free_space(
                        self.free_space,
                        self.library.settings.min_free_gb,
                        remaining,
                    )))
        {
            download.clear();
        }
        let rest = self.seeded_enough(show_id, &transfer, remaining, planned.1, playing.is_some());
        let delete = plan
            .delete
            .iter()
            .map(|&f| (f, transfer.file_progress.get(f).copied().unwrap_or(0)))
            .collect();
        self.pick_files(
            show_id,
            &handle,
            Pick {
                files: download,
                rest,
                delete,
            },
        );
    }

    fn background_download_allowed(&self) -> bool {
        planner::can_background_download(
            self.library.settings.download_schedule,
            super::downloads::current_local_hour(),
            self.library.settings.pause_on_metered,
            self.metered_connection,
        )
    }

    /// Whether a finished torrent has shared all the viewer's settings ask for.
    fn seeded_enough(
        &mut self,
        show_id: &str,
        transfer: &crate::engine::TransferStats,
        remaining: u64,
        planned_total: u64,
        is_playing: bool,
    ) -> bool {
        let now = now_secs();
        if remaining == 0
            && planned_total > 0
            && let Some(dl) = self.library.download_mut(show_id)
            && dl.completed_at.is_none()
        {
            dl.completed_at = Some(now);
            self.dirty = true;
        }
        let policy = self.library.settings.seeding_policy;
        let finished = transfer.finished && remaining == 0;
        if is_playing || !finished || self.linked.wants(show_id) {
            self.rested.remove(show_id);
            return false;
        }
        // What it uploaded is forgotten once it is paused, so remember the answer.
        if self.rested.get(show_id) == Some(&policy) {
            return true;
        }
        let completed_at = self
            .library
            .download(show_id)
            .and_then(|d| d.completed_at.or(Some(d.added_at)))
            .unwrap_or(now);
        let enough = planner::should_stop_seeding(
            policy,
            finished,
            transfer.uploaded_bytes,
            transfer.downloaded_bytes,
            now.saturating_sub(completed_at),
        );
        if enough {
            self.rested.insert(show_id.to_owned(), policy);
        } else {
            self.rested.remove(show_id);
        }
        enough
    }

    /// librqbit still believes it has a deleted file's pieces, so to download it again
    /// the torrent is removed (keeping files) and added back with those pieces dropped
    /// from its saved piece map: only a sample of the rest is checked again.
    pub(super) async fn reload_show(
        &mut self,
        show_id: &str,
        handle: &TorrentHandle,
        revive: &BTreeSet<usize>,
    ) -> anyhow::Result<()> {
        if let Some(download) = self.library.download_mut(show_id) {
            for file_id in revive {
                download.deleted.remove(file_id);
            }
        }
        self.dirty = true;
        self.loaded.remove(show_id);
        self.loading.insert(show_id.to_owned());
        self.engine.remove_keeping_state(handle, revive).await?;
        let source = self
            .library
            .download(show_id)
            .context("it isn't in your library any more")?
            .source
            .clone();
        self.spawn_add(source);
        Ok(())
    }

    /// Loads anew any torrent whose handle the session no longer knows: it can
    /// never start again, only be added again. Playback carries on once it's back.
    fn reload_dropped(&mut self) {
        let dropped: Vec<String> = self
            .loaded
            .iter()
            .filter(|(_, loaded)| !self.engine.holds(&loaded.handle))
            .map(|(id, _)| id.clone())
            .collect();
        for id in dropped {
            tracing::warn!(show = %id, "a torrent left the session; adding it again");
            self.loaded.remove(&id);
            self.planned.remove(&id);
            if self.playing.as_ref().is_some_and(|(show, _)| *show == id)
                && self.pending_play.is_none()
            {
                self.pending_play.clone_from(&self.playing);
            }
            self.retry_load(&id);
        }
    }

    /// Starts again any torrent that stopped on an error, at most every 30 seconds
    /// each (or right away when `now`), and tells the viewer what went wrong.
    pub(super) async fn revive_failed(&mut self, now: bool) {
        self.reload_dropped();
        let failed: Vec<(String, TorrentHandle, String)> = self
            .loaded
            .iter()
            .filter_map(|(id, loaded)| {
                let error = Engine::stats(&loaded.handle).error?;
                Some((id.clone(), loaded.handle.clone(), error))
            })
            .collect();
        // One that ran well since starts from the beginning.
        self.last_revive.retain(|id, (at, _)| {
            at.elapsed() < Duration::from_secs(15 * 60) || failed.iter().any(|(f, ..)| f == id)
        });
        for (id, handle, error) in failed {
            let disk_full = error.contains("ENOSPC") || error.contains("No space left");
            let last = self.last_revive.get(&id).copied();
            let tries = last.map_or(0, |(_, tries)| tries);
            let due = last.is_none_or(|(at, _)| {
                crate::planner::revive_wait(tries).is_some_and(|wait| at.elapsed() >= wait)
            });
            if !now && !due {
                continue;
            }
            // Space may be freed at any time, so a full disk never counts.
            let tries = if now || disk_full { 1 } else { tries + 1 };
            self.last_revive.insert(id.clone(), (Instant::now(), tries));
            let last_try = crate::planner::revive_wait(tries).is_none();
            self.last_error = Some(if disk_full {
                format!(
                    "Your disk is full, so downloading stopped. Free some space on the drive with {} and Sajilo carries on by itself.",
                    self.library.settings.download_dir.display()
                )
            } else {
                tracing::warn!(show = %id, %error, "a torrent stopped");
                let name = self
                    .display_name(&id)
                    .unwrap_or_else(|| "A download".to_owned());
                if last_try {
                    format!("{name} can't go on downloading. Play it again to try once more.")
                } else {
                    format!("{name} stopped downloading. Trying again…")
                }
            });
            match self.engine.resume(&handle).await {
                Ok(()) => tracing::info!(show = %id, "restarted a torrent after an error"),
                Err(e) => tracing::warn!(show = %id, error = %e, "couldn't restart a torrent"),
            }
        }
    }

    pub(super) fn set_watched(
        &mut self,
        show: &str,
        file_id: usize,
        watched: bool,
    ) -> anyhow::Result<()> {
        let entry = self.progress_mut(show, file_id)?;
        entry.watched = watched;
        entry.last_watched_at = now_secs();
        if !watched {
            entry.position_secs = 0.0;
            if self.private.is_none()
                && let Some(id) = self.library.title_of(show).map(|t| t.id.clone())
                && let Some(key) = self.library.download(show).map(|d| d.video_key(file_id))
            {
                self.library.note_unwatched(&id, &key);
            }
        }
        self.dirty = true;
        self.apply_plan(show);
        Ok(())
    }

    pub(super) fn set_title_list(&mut self, title_id: &str, list: TitleList, on: bool) {
        if on
            && self.library.title(title_id).is_none()
            && let Some(title) = self
                .detail
                .title
                .as_ref()
                .filter(|_| self.detail.id == title_id)
        {
            let mut title = title.clone();
            title.added_at = now_secs();
            self.library.add_title(title);
        }
        if matches!(list, TitleList::Watchlist) && !on {
            self.library.note_unlisted(title_id);
        }
        let Some(title) = self.library.title_mut(title_id) else {
            return;
        };
        match list {
            TitleList::Watchlist => title.watchlist = on,
            TitleList::Favorites => title.favorite = on,
            TitleList::Follow => {
                title.follow = on;
                if on {
                    // Refresh its episode list now.
                    title.followed_at = now_secs();
                    title.checked_at = 0;
                }
            }
        }
        // A title kept only for a list leaves the library with it.
        let unused = !title.watchlist
            && !title.favorite
            && !title.follow
            && title.progress.is_empty()
            && self.library.downloads_of(title_id).next().is_none();
        if unused {
            self.library.remove_title(title_id);
        }
        self.dirty = true;
    }

    /// Tells the viewer a download they aren't watching has all its planned
    /// files, when they asked to hear about it.
    fn notify_downloaded(&self, show_id: &str) {
        if !self.library.settings.notify_ready_download {
            return;
        }
        let Some(title) = self.library.title_of(show_id) else {
            return;
        };
        let body = if title.kind == crate::library::TitleKind::Movie {
            format!("{} is downloaded and ready to watch.", title.name)
        } else {
            format!("New episodes of {} are downloaded.", title.name)
        };
        crate::notify::send("Ready to watch", &body);
    }

    pub(super) async fn remove_title(
        &mut self,
        title_id: &str,
        delete_files: bool,
    ) -> anyhow::Result<()> {
        if self.playing_title_id().as_deref() == Some(title_id) {
            self.cancel_race();
            self.stop_playing()?;
        }
        self.stop_adding(title_id).await?;
        let ids: Vec<String> = self
            .library
            .downloads_of(title_id)
            .map(|d| d.id.clone())
            .collect();
        for id in ids {
            self.remove_show(&id, delete_files).await?;
        }
        self.library.note_unlisted(title_id);
        self.library.remove_title(title_id);
        self.dirty = true;
        Ok(())
    }

    /// Gives up what is still being searched for or added for a title: arriving
    /// after the title went, it would put the title back in the library.
    pub(super) async fn stop_adding(&mut self, title_id: &str) -> anyhow::Result<()> {
        let starting = |t: &super::StreamTarget| t.play && t.attempt == self.attempts;
        if self
            .stream_targets
            .values()
            .any(|t| t.title.id == title_id && starting(t))
        {
            self.give_up_start().await?;
        }
        self.binge_pending.retain(|(title, _)| title != title_id);
        for (source, target) in &mut self.stream_targets {
            if target.title.id == title_id {
                target.dropped = true;
                self.adding.retain(|s| s != source);
            }
        }
        Ok(())
    }

    /// Bytes a download's videos take on disk now.
    pub(super) fn bytes_on_disk(&self, download_id: &str) -> u64 {
        let Some(loaded) = self.loaded.get(download_id) else {
            return 0;
        };
        let stats = Engine::stats(&loaded.handle);
        loaded
            .videos
            .iter()
            .filter(|v| !self.library.is_deleted(download_id, v.file_id))
            .map(|v| stats.file_progress.get(v.file_id).copied().unwrap_or(0))
            .sum()
    }

    /// Deletes the least recently used downloads once they pass the size limit in
    /// Settings. A title keeps its progress; only its files go.
    pub(super) async fn clean_cache(&mut self) -> anyhow::Result<()> {
        let limit_gb = self.library.settings.cache_limit_gb;
        if limit_gb == 0 {
            return Ok(());
        }
        self.clean_cache_to(u64::from(limit_gb) * 1_000_000_000)
            .await
    }

    pub(super) async fn clean_cache_to(&mut self, limit_bytes: u64) -> anyhow::Result<()> {
        let now = crate::library::now_secs();
        let mut expired_titles = Vec::new();
        for title in &self.library.titles {
            if title.keep_downloaded
                && !planner::is_offline_pinned(title.keep_downloaded, title.offline_until, now)
            {
                expired_titles.push(title.id.clone());
            }
        }
        for id in expired_titles {
            if let Some(t) = self.library.title_mut(&id) {
                t.keep_downloaded = false;
                t.offline_until = None;
                self.dirty = true;
            }
        }
        let busy: HashSet<&str> = self
            .playing
            .iter()
            .chain(self.pending_play.iter())
            .map(|(s, _)| s.as_str())
            .chain(self.cast_show())
            .chain(self.loading.iter().map(String::as_str))
            .collect();
        let cached: Vec<planner::Cached<'_>> = self
            .library
            .downloads
            .iter()
            .map(|d| {
                let title = self.library.title(&d.title_id);
                let pinned_offline = title.is_some_and(|t| {
                    planner::is_offline_pinned(t.keep_downloaded, t.offline_until, now)
                });
                planner::Cached {
                    id: &d.id,
                    bytes: self.bytes_on_disk(&d.id),
                    last_used_at: d
                        .last_used_at
                        .max(d.added_at)
                        .max(title.map_or(0, |t| t.last_watched_at)),
                    pinned: busy.contains(d.id.as_str()) || pinned_offline,
                }
            })
            .collect();
        let gone: Vec<String> = planner::evict(&cached, limit_bytes)
            .into_iter()
            .map(str::to_owned)
            .collect();
        for id in gone {
            let freed = self.bytes_on_disk(&id);
            tracing::info!(download = %id, freed, "cache over its limit; deleting the least recently used download");
            if let Some(loaded) = self.loaded.remove(&id) {
                self.engine.remove(&loaded.handle, true).await?;
            }
            if let Some(download) = self.library.evict_download(&id)
                && Path::new(&download.source).starts_with(&self.torrents_dir)
            {
                remove_saved_torrent(&download.source).await;
            }
            self.library.bytes_freed = self.library.bytes_freed.saturating_add(freed);
            self.dirty = true;
        }
        Ok(())
    }

    pub(super) async fn remove_show(
        &mut self,
        show_id: &str,
        delete_files: bool,
    ) -> anyhow::Result<()> {
        if self.playing.as_ref().is_some_and(|(s, _)| s == show_id) {
            // Stop mpv too: clearing `playing` alone left its buffered audio
            // playing after the picture went.
            self.cancel_race();
            self.stop_playing()?;
        }
        if let Some(loaded) = self.loaded.remove(show_id) {
            self.engine.remove(&loaded.handle, delete_files).await?;
        }
        if let Some(show) = self.library.remove_download(show_id) {
            self.stream_targets.remove(&show.source);
            if Path::new(&show.source).starts_with(&self.torrents_dir) {
                remove_saved_torrent(&show.source).await;
            }
        }
        self.dirty = true;
        Ok(())
    }

    pub(super) fn progress_mut(
        &mut self,
        show: &str,
        file_id: usize,
    ) -> anyhow::Result<&mut crate::library::Progress> {
        self.library
            .progress_mut(show, file_id)
            .context("it isn't in your library any more")
    }
}
