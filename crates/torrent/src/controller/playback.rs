//! Playing videos: the player's events, watched state and playback measurements.

use std::collections::BTreeSet;
use std::time::Instant;

use anyhow::Context as _;

use crate::engine::Engine;
use crate::lab::{self, Measurement, PlayRecord};
use crate::library::{now_secs, watch as titles};
use crate::player::{Languages, PlayerEvent, Selection, Track};
use crate::stream_server;

use super::{Controller, HISTORY_SECS, SwarmSample, episode_label, ratio};

impl Controller {
    /// Subtitle and audio languages for a title: its own choice, else Settings.
    pub(super) fn languages_for(&self, title: Option<&crate::library::Title>) -> (String, String) {
        let settings = &self.library.settings;
        let pick = |own: Option<&String>, fallback: &String| {
            own.filter(|l| !l.trim().is_empty())
                .unwrap_or(fallback)
                .clone()
        };
        (
            pick(
                title.and_then(|t| t.preferred_subtitle_lang.as_ref()),
                &settings.subtitle_languages,
            ),
            title
                .and_then(|t| crate::audio::chosen(t, &settings.audio_languages))
                .or_else(|| {
                    // Else a file that marks its dub as default plays the dub.
                    let unset = settings.audio_languages.trim().is_empty();
                    let original = title.and_then(crate::audio::original);
                    original.filter(|_| unset).map(str::to_owned)
                })
                .map_or_else(
                    || settings.audio_languages.clone(),
                    |code| crate::player::language_tags(&code),
                ),
        )
    }

    pub(super) async fn play_direct(
        &mut self,
        title: &crate::library::Title,
        video_key: &str,
        url: &str,
        allow_local: bool,
    ) -> anyhow::Result<()> {
        let parsed = reqwest::Url::parse(url).context("the stream's link isn't valid")?;
        // Only http(s) to an allowed address, never a local file; mpv follows the
        // redirects that CDNs and debrid links use.
        crate::indexer::guard::check(&parsed, allow_local)
            .await
            .map_err(|e| anyhow::anyhow!("won't open that stream: {e}"))?;
        self.load_direct(title, video_key, url)
    }

    /// Plays `target` (a checked link, or one of the viewer's own files) as
    /// `video_key` of `title`, from where it was left.
    pub(super) fn load_direct(
        &mut self,
        title: &crate::library::Title,
        video_key: &str,
        target: &str,
    ) -> anyhow::Result<()> {
        let url = target;
        if !self.race_starting() {
            self.play_pressed();
        }
        let Some(player) = &self.player else {
            anyhow::bail!("the video player didn't start; check that mpv is installed");
        };
        let threshold = self.library.settings.watched_threshold;
        let start = title
            .progress
            .get(video_key)
            .and_then(|p| p.resume_from(threshold))
            .unwrap_or(0.0);
        let label = format!("{} — {}", title.name, episode_label(video_key));
        let (subtitles, audio) = self.languages_for(Some(title));
        player.load(
            url,
            start,
            &label,
            &[],
            &Languages {
                subtitles: &subtitles,
                audio: &audio,
            },
        )?;
        self.play_step("player opened");
        self.finish_measurement();
        self.playing = None;
        self.playing_live = None;
        self.playing_direct = Some((title.id.clone(), video_key.to_owned()));
        self.playing_direct_url = Some(url.to_owned());
        self.refresh_lan_watch();
        self.apply_subtitle_style();
        self.apply_look();
        self.position_trusted = false;
        self.forget_file();
        self.streams.message = None;
        // A streamed title joins the library so its progress is kept.
        let mut saved = title.clone();
        saved.added_at = now_secs();
        self.library.add_title(saved);
        if let Some(title) = self.library.title_mut(&title.id) {
            title.last_watched_at = now_secs();
        }
        self.dirty = true;
        Ok(())
    }

    /// Progress for a direct stream goes straight onto its title's episode.
    pub(super) fn handle_direct_player(&mut self, event: &PlayerEvent) {
        let Some((title_id, key)) = self.playing_direct.clone() else {
            return;
        };
        if matches!(event, PlayerEvent::Started) {
            self.position_trusted = true;
            self.mark_loading_ready();
            self.play_shown();
            self.settle_tracks();
            return;
        }
        let trusted = self.position_trusted;
        let profile = self.library.active_profile.clone();
        let Some(title) = self.library.title_mut(&title_id) else {
            return;
        };
        let progress = title.progress.entry(key.clone()).or_default();
        match *event {
            PlayerEvent::Position { secs } if trusted => {
                progress.record_position(secs, now_secs());
                self.note_place(title_id, key, secs);
            }
            PlayerEvent::Duration { secs } => {
                progress.duration_secs = secs;
                self.dirty = true;
            }
            PlayerEvent::Finished => {
                progress.watched = true;
                progress.position_secs = 0.0;
                progress.last_watched_at = now_secs();
                self.playing_direct = None;
                self.sitting_over(&profile, &title_id, &key, true);
                self.anime_record_finished(&title_id, &key);
                self.dirty = true;
            }
            PlayerEvent::Closed => {
                self.playing_direct = None;
                self.sitting_over(&profile, &title_id, &key, false);
            }
            _ => {}
        }
    }

    /// What the player reports while no torrent plays: a channel, a direct
    /// stream or one of the viewer's own files.
    fn handle_without_torrent(&mut self, event: &PlayerEvent) -> anyhow::Result<()> {
        // Closed while it was still opening: it must not play unseen.
        if matches!(*event, PlayerEvent::Started)
            && self.playing_live.is_none()
            && self.playing_direct.is_none()
        {
            self.silence_player();
            return Ok(());
        }
        let ended = self
            .playing_direct
            .clone()
            .filter(|_| matches!(*event, PlayerEvent::Finished));
        if !self.handle_live_player(event) {
            self.handle_direct_player(event);
        }
        // One of the viewer's own episodes ended: the next one plays too.
        if let Some((title, key)) = ended
            && self.library.settings.autoplay_next
            && let Some(next) = self.next_file(&title, &key)
        {
            self.play_file(&title, &next)?;
        }
        Ok(())
    }

    pub(super) async fn handle_player(&mut self, event: PlayerEvent) -> anyhow::Result<()> {
        let event = match event {
            PlayerEvent::Tracks(tracks) => {
                self.on_tracks(tracks);
                return Ok(());
            }
            PlayerEvent::Chapters(chapters) => {
                self.file.chapters = chapters;
                return Ok(());
            }
            PlayerEvent::SubtitleDelay(secs) => {
                self.on_sync(|s| &mut s.subtitle, secs);
                return Ok(());
            }
            PlayerEvent::AudioDelay(secs) => {
                self.on_audio_delay(secs);
                return Ok(());
            }
            PlayerEvent::OutputsChanged => {
                self.ask_output(true);
                return Ok(());
            }
            PlayerEvent::Speed(speed) => {
                self.on_speed(speed);
                return Ok(());
            }
            PlayerEvent::Duration { secs } => {
                self.file.duration = secs;
                event
            }
            other => other,
        };
        if matches!(event, PlayerEvent::Closed) {
            self.leave_playing();
        }
        let Some((show, file_id)) = self.playing.clone() else {
            return self.handle_without_torrent(&event);
        };
        self.update_measurement(&show, file_id, &event);
        match event {
            PlayerEvent::Started => self.on_started(&show),
            PlayerEvent::Buffering { stalled } => {
                if self.position_trusted {
                    if stalled {
                        self.mid_stall_since.get_or_insert_with(Instant::now);
                    } else if self.mid_stall_since.take().is_some() {
                        self.stall_cleared_at = Some(Instant::now());
                    }
                }
            }
            PlayerEvent::Tracks(_)
            | PlayerEvent::Chapters(_)
            | PlayerEvent::SubtitleDelay(_)
            | PlayerEvent::AudioDelay(_)
            | PlayerEvent::OutputsChanged
            | PlayerEvent::Speed(_) => {}
            PlayerEvent::Position { .. } if !self.position_trusted => {}
            PlayerEvent::Position { secs } => {
                self.progress_mut(&show, file_id)?
                    .record_position(secs, now_secs());
                self.note_download_place(&show, file_id, secs);
            }
            PlayerEvent::Duration { secs } => {
                self.progress_mut(&show, file_id)?.duration_secs = secs;
                self.dirty = true;
            }
            PlayerEvent::Finished => {
                if self.reload_false_end(&show, file_id).await? {
                    return Ok(());
                }
                self.record_torrent_history(&show, file_id, true);
                self.on_finished(&show, file_id).await?;
            }
            PlayerEvent::Closed => {
                self.record_torrent_history(&show, file_id, false);
                self.finish_measurement();
                self.playing = None;
                self.save();
                self.apply_plan(&show);
            }
        }
        Ok(())
    }

    /// Where mpv reads the subtitle files shipped with `file_id`: from disk once
    /// they started arriving, else through the stream server. Files in the
    /// viewer's `languages` come first, as mpv turns on the first one.
    fn subtitle_urls(
        &self,
        loaded: &super::Loaded,
        stats: &crate::engine::TransferStats,
        file_id: usize,
        languages: &str,
    ) -> Vec<String> {
        let torrent_id = loaded.handle.id();
        loaded
            .subtitles
            .get(&file_id)
            .map(|subs| {
                let mut subs: Vec<_> = subs.iter().collect();
                subs.sort_by_key(|s| crate::subtitles::bundled_rank(&s.path, languages));
                subs.into_iter()
                    .map(|s| {
                        let sub_done = stats.file_progress.get(s.file_id).copied().unwrap_or(0);
                        if sub_done > 0
                            && let Some(p) = Engine::file_path(&loaded.handle, s.file_id)
                            && p.is_file()
                        {
                            return p.to_string_lossy().into_owned();
                        }
                        stream_server::url(self.stream_addr, torrent_id, s.file_id, &s.path)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn update_measurement(&mut self, show: &str, file_id: usize, event: &PlayerEvent) {
        if let Some((m_show, m_file, m)) = self.measurement.as_mut()
            && m_show == show
            && *m_file == file_id
        {
            match event {
                PlayerEvent::Started => m.on_started(Instant::now()),
                PlayerEvent::Position { secs } => m.on_position(*secs),
                PlayerEvent::Buffering { stalled } => m.on_buffering(*stalled, Instant::now()),
                _ => {}
            }
        }
    }

    fn record_torrent_history(&mut self, show: &str, file_id: usize, finished: bool) {
        let Some((title, key)) = self
            .library
            .download(show)
            .map(|d| (d.title_id.clone(), d.video_key(file_id)))
        else {
            return;
        };
        let profile = self.library.active_profile.clone();
        self.sitting_over(&profile, &title, &key, finished);
        if finished {
            self.anime_record_finished(&title, &key);
        }
        self.dirty = true;
    }

    /// Leaving what is playing (another video, Stop, or the player closing): it
    /// counts as watched when it was left in its end credits.
    pub(super) fn leave_playing(&mut self) {
        let credits = crate::skipdb::merge(
            crate::player::marks(&self.file.chapters, self.file.duration),
            self.playing_segments().as_ref(),
            self.file.duration,
        )
        .credits;
        let now = now_secs();
        let profile = self.library.active_profile.clone();
        let progress = if let Some((show, file_id)) = self.playing.clone() {
            self.progress_mut(&show, file_id).ok()
        } else if let Some((title_id, key)) = self.playing_direct.clone() {
            self.library
                .title_mut(&title_id)
                .and_then(|t| t.progress.get_mut(&key))
        } else {
            None
        };
        if let Some(p) = progress
            && !p.watched
            && crate::planner::watched_on_leaving(p.position_secs, p.duration_secs, credits)
        {
            p.watched = true;
            p.position_secs = 0.0;
            p.last_watched_at = now;
            self.dirty = true;
            // Most episodes end here, in the credits: anime lists hear of it too.
            if let Some((title, key)) = self.playing_key() {
                self.anime_record_finished(&title, &key);
                self.sitting_over(&profile, &title, &key, true);
            }
        } else if let Some((title, key)) = self.playing_key() {
            self.sitting_over(&profile, &title, &key, false);
        }
    }

    /// Before switching to profile `id`: what plays is the old profile's, so
    /// its place is saved there and it stops. A TV goes on for whoever cast it.
    pub(super) fn leave_profile_for(&mut self, id: &str) -> anyhow::Result<()> {
        let someone_else = self.library.active_profile != id;
        if someone_else && (self.playing.is_some() || self.playing_direct.is_some()) {
            self.stop_playing()?;
        }
        Ok(())
    }

    /// Starting `file_id` of `show` leaves whatever else was playing.
    /// Saves where the viewer was and stops whatever plays.
    pub(super) fn stop_playing(&mut self) -> anyhow::Result<()> {
        self.leave_playing();
        self.pending_seek_after_start = None;
        self.mid_stall_since = None;
        if let Some(player) = &self.player {
            player.stop()?;
        }
        self.playing = None;
        self.playing_direct = None;
        self.playing_live = None;
        self.playing_direct_url = None;
        self.refresh_lan_watch();
        Ok(())
    }

    /// Plays `file_id` when `show` has loaded. That can take a while: what plays
    /// now stops, rather than going on under the loading screen.
    fn play_once_loaded(&mut self, show: &str, file_id: usize) -> anyhow::Result<()> {
        let before = self.playing.clone();
        self.stop_playing()?;
        if let Some((before, _)) = before {
            self.apply_plan(&before);
        }
        self.pending_play = Some((show.to_owned(), file_id));
        Ok(())
    }

    fn leave_playing_for(&mut self, show: &str, file_id: usize) {
        if self
            .playing
            .as_ref()
            .is_some_and(|(s, f)| s != show || *f != file_id)
        {
            self.leave_playing();
        }
    }

    /// Whether a download is of a film, whose other videos are extras.
    pub(super) fn is_film(&self, show: &str) -> bool {
        self.library
            .title_of(show)
            .is_some_and(|t| t.kind == crate::library::TitleKind::Movie)
    }

    /// Late in an episode, fetches the opening of the next one in the same
    /// torrent when it isn't buffered yet, so it starts at once.
    pub(super) fn warm_next_episode(&mut self) {
        let Some((show, file_id)) = self.playing.clone() else {
            return;
        };
        if self.is_film(&show) || self.warmed_next.as_ref() == Some(&(show.clone(), file_id)) {
            return;
        }
        let Some((position, duration)) = self.player.as_ref().map(|p| {
            let state = p.state();
            let state = state.borrow();
            (state.position, state.duration)
        }) else {
            return;
        };
        let Some(loaded) = self.loaded.get(&show) else {
            return;
        };
        let Some(next) = loaded
            .videos
            .iter()
            .skip_while(|v| v.file_id != file_id)
            .nth(1)
        else {
            return;
        };
        let run = self.engine.contiguous_from(&loaded.handle, next.file_id, 0);
        if crate::planner::next_needs_warming(position, duration, run, next.len) {
            tracing::debug!(show, next = next.file_id, "warming the next episode");
            self.engine.prime(&loaded.handle, next.file_id);
            self.warmed_next = Some((show, file_id));
        }
    }

    /// The video showed its first frame.
    fn on_started(&mut self, show: &str) {
        self.position_trusted = true;
        self.mid_stall_since = None;
        self.mark_loading_ready();
        self.play_shown();
        // The player has what it opens with; reads still priming would
        // only take turns with the play head.
        if let Some(loaded) = self.loaded.get(show) {
            self.engine.stop_priming(loaded.handle.id());
        }
        if let Some(seek_to) = self.pending_seek_after_start.take()
            && let Some(player) = &self.player
        {
            let _ = player.seek_to(seek_to);
        }
        self.settle_tracks();
    }

    /// The player is opening this video again after it ended too early.
    fn ended_early(&self, show: &str, file_id: usize) -> bool {
        self.false_end
            .as_ref()
            .is_some_and(|(s, f, ..)| s == show && *f == file_id)
    }

    /// When the player stopped short of the end because the stream starved,
    /// opens the video again where it stopped and returns `true`. Then the
    /// episode isn't marked watched and the failover watchdog judges the
    /// source. A video that ends early at the same spot again and again is
    /// believed after [`crate::planner::FALSE_END_RELOADS`] tries.
    async fn reload_false_end(&mut self, show: &str, file_id: usize) -> anyhow::Result<bool> {
        let (position, saved_duration) = self
            .library
            .progress(show, file_id)
            .map_or((0.0, 0.0), |p| (p.position_secs, p.duration_secs));
        let duration = if self.file.duration > 0.0 {
            self.file.duration
        } else {
            saved_duration
        };
        let complete = self.loaded.get(show).is_some_and(|l| {
            let have = Engine::stats(&l.handle)
                .file_progress
                .get(file_id)
                .copied()
                .unwrap_or(0);
            l.videos
                .iter()
                .find(|v| v.file_id == file_id)
                .is_some_and(|v| v.len > 0 && have >= v.len)
        });
        if crate::planner::is_real_end(position, duration, complete) {
            self.false_end = None;
            return Ok(false);
        }
        // A reload that got well past the last early end starts the count again.
        let tries = match &self.false_end {
            Some((s, f, at, n)) if s == show && *f == file_id && position < at + 30.0 => *n,
            _ => 0,
        };
        if tries >= crate::planner::FALSE_END_RELOADS {
            tracing::warn!(
                show,
                file_id,
                position,
                duration,
                "the video keeps ending early; taking it as the end"
            );
            self.false_end = None;
            return Ok(false);
        }
        self.false_end = Some((show.to_owned(), file_id, position, tries + 1));
        tracing::warn!(
            show,
            file_id,
            position,
            duration,
            "the player ended early; opening the video again"
        );
        let resumes = self.resume_at(show, file_id) > 0.0;
        self.play(show, file_id).await?;
        if !resumes && position >= 2.0 {
            self.pending_seek_after_start = Some(position - 2.0);
        }
        Ok(true)
    }

    /// The episode playing ran to its end: marks it watched and plays the next
    /// one when Autoplay is on.
    async fn on_finished(&mut self, show: &str, file_id: usize) -> anyhow::Result<()> {
        self.finish_measurement();
        let entry = self.progress_mut(show, file_id)?;
        entry.watched = true;
        entry.position_secs = 0.0;
        entry.last_watched_at = now_secs();
        self.dirty = true;
        self.suggest_from_finished();
        if self.library.settings.autoplay_next
            && let Some(title) = self.shuffling_show(show)
        {
            return self.shuffle(&title).await;
        }
        match self.next_video(show, file_id) {
            Some((next_show, next)) if self.library.settings.autoplay_next => {
                self.play(&next_show, next).await
            }
            _ => {
                self.playing = None;
                self.apply_plan(show);
                Ok(())
            }
        }
    }

    /// Turns loudness leveling on or off in the player, if there is one.
    /// Styles subtitles for what is playing: its title's own style, else the
    /// default one.
    pub(super) fn apply_subtitle_style(&self) {
        let id = self.playing_title_id();
        let mut style = self.library.subtitle_style_for(id.as_deref());
        // Anime subtitles are typeset (signs, karaoke): keep their own look
        // unless the show has a style of its own.
        if self.playing_is_anime()
            && id
                .and_then(|id| self.library.title(&id))
                .is_some_and(|t| t.subtitle_style.is_none())
        {
            style.native_ass = true;
        }
        if let Some(player) = &self.player
            && let Err(e) = player.style_subtitles(&style)
        {
            tracing::warn!(error = format!("{e:#}"), "styling subtitles");
        }
    }

    /// Applies the playing title's look (its own, else the default) and speed to
    /// `mpv`: enhancement, smooth motion, loudness levelling and speed. Picture
    /// fit is applied by the window, which owns the video surface.
    pub(super) fn apply_look(&self) {
        let Some(player) = &self.player else {
            return;
        };
        let id = self.playing_title_id();
        let look = self.library.look_for(id.as_deref());
        let preset = if look.shader == crate::player::ShaderPreset::Off
            && self.library.settings.anime_upscale
            && self.playing_is_anime()
        {
            crate::player::ShaderPreset::Anime
        } else {
            look.shader
        };
        if let Err(e) = player.set_shader_preset(preset, &self.shaders_dir) {
            tracing::warn!(error = format!("{e:#}"), "applying shader preset");
        }
        if let Err(e) = player.set_smooth_motion(look.smooth, look.blend) {
            tracing::warn!(error = format!("{e:#}"), "applying smooth motion");
        }
        self.apply_loudness(look.loudness);
        let saved = id
            .as_deref()
            .and_then(|id| self.library.title(id))
            .and_then(|t| t.speed);
        if let Err(e) = player.set_speed(crate::library::look::start_speed(saved)) {
            tracing::warn!(error = format!("{e:#}"), "applying speed");
        }
    }

    /// The viewer changed the speed: once the file has settled (so this isn't
    /// the speed set at start), it is kept for the title.
    pub(super) fn on_speed(&mut self, speed: f64) {
        if !self.file.settled {
            return;
        }
        let Some(id) = self.playing_title_id() else {
            return;
        };
        let speed = crate::library::look::remembered_speed(speed);
        if let Some(title) = self.library.title_mut(&id)
            && title.speed != speed
        {
            title.speed = speed;
            self.dirty = true;
        }
    }

    /// Gives the player the volume and mute saved last time.
    pub(super) fn apply_volume(&self) {
        let settings = &self.library.settings;
        if let Some(player) = &self.player
            && let Err(e) = player.set_volume(settings.volume, settings.muted)
        {
            tracing::warn!(error = format!("{e:#}"), "restoring volume");
        }
    }

    pub(super) fn apply_loudness(&self, on: bool) {
        if let Some(player) = &self.player
            && let Err(e) = player.level_loudness(on)
        {
            tracing::warn!(error = format!("{e:#}"), "loudness leveling");
        }
    }

    /// Where to start `file_id` of `show`: a little before where the viewer left
    /// off, or the start when it was finished or barely begun.
    fn resume_at(&self, show: &str, file_id: usize) -> f64 {
        let threshold = self.library.settings.watched_threshold;
        self.library
            .progress(show, file_id)
            .and_then(|p| p.resume_from(threshold))
            .unwrap_or(0.0)
    }

    /// Where `video_key` of `title_id` resumes, with its known length: the
    /// same point [`Self::resume_at`] starts a loaded download from.
    pub(super) fn resume_point(
        &self,
        title_id: &str,
        video_key: &str,
    ) -> Option<(f64, Option<f64>)> {
        let p = self.library.title(title_id)?.progress.get(video_key)?;
        let at = p.resume_from(self.library.settings.watched_threshold)?;
        Some((at, (p.duration_secs > 0.0).then_some(p.duration_secs)))
    }

    /// The video after `file_id` of `show`, in the same download or another.
    pub(super) fn next_video(&self, show: &str, file_id: usize) -> Option<(String, usize)> {
        if self.is_film(show) {
            return None;
        }
        self.loaded
            .get(show)
            .and_then(|l| {
                let index = l.videos.iter().position(|v| v.file_id == file_id)?;
                l.videos
                    .get(index + 1)
                    .map(|v| (show.to_owned(), v.file_id))
            })
            .or_else(|| self.next_elsewhere(show, file_id))
    }

    /// The episode after `file_id` of `show` when another of the title's loaded
    /// downloads holds it, as one fetched ahead of a binge does.
    fn next_elsewhere(&self, show: &str, file_id: usize) -> Option<(String, usize)> {
        let title = self.library.title_of(show)?;
        let current = self.library.download(show)?.video_key(file_id);
        let order = titles::watch_order(title, self.library.downloads_of(&title.id));
        let next = order.get(order.iter().position(|k| *k == current)? + 1)?;
        self.library
            .downloads_of(&title.id)
            .filter(|d| d.id != show && self.loaded.contains_key(&d.id))
            .find_map(|d| {
                let file = d.file_for(next)?;
                (!d.deleted.contains(&file)).then(|| (d.id.clone(), file))
            })
    }

    /// A new file is loading: its tracks and chapters are not known yet.
    pub(super) fn forget_file(&mut self) {
        self.file = super::FileState::default();
    }

    /// The title playing now, streamed or downloaded.
    pub(super) fn playing_title_id(&self) -> Option<String> {
        match (&self.playing, &self.playing_direct) {
            (Some((show, _)), _) => self.library.title_of(show).map(|t| t.id.clone()),
            (None, Some((title, _))) => Some(title.clone()),
            (None, None) => None,
        }
    }

    /// mpv listed the tracks again: once the title's remembered tracks are applied,
    /// a switch is the viewer's choice and is remembered for the title.
    fn on_tracks(&mut self, tracks: Vec<Track>) {
        let before = std::mem::replace(&mut self.file.tracks, tracks);
        if !self.file.settled {
            self.settle_tracks();
            return;
        }
        let Some(id) = self.playing_title_id() else {
            return;
        };
        if let Some(title) = self.library.title_mut(&id)
            && title.tracks.learn(&before, &self.file.tracks)
        {
            Self::follow_audio(title);
            tracing::debug!(title = %id, memory = ?title.tracks, "remembered tracks");
            self.dirty = true;
        }
    }

    /// Switches a newly started file to the title's remembered tracks, once both its
    /// first frame and its track list are in.
    fn settle_tracks(&mut self) {
        if self.file.settled || !self.position_trusted || self.file.tracks.is_empty() {
            return;
        }
        self.file.settled = true;
        self.apply_sync();
        // Tracks of every kind are in now, so it's clear whether subtitles are missing.
        self.fetch_missing_subtitles();
        self.fetch_skip_segments();
        if let Some((id, key)) = self.playing_key() {
            self.on_audio_read(id, key, super::audio::heard(&self.file.tracks));
        }
        let Some(title) = self
            .playing_title_id()
            .and_then(|id| self.library.title(&id))
        else {
            return;
        };
        let selection = title.tracks.selection(&self.file.tracks);
        if selection == Selection::default() {
            return;
        }
        let Some(player) = &self.player else {
            return;
        };
        match player.select(selection) {
            Ok(()) => selection.apply_to(&mut self.file.tracks),
            Err(e) => tracing::warn!(error = format!("{e:#}"), "choosing remembered tracks"),
        }
    }

    /// Records a second of swarm stats and refreshes piece maps for the active or viewed torrent.
    pub(super) fn sample_swarms(&mut self) {
        let active_playing = self.playing.as_ref().map(|(id, _)| id.clone());
        let active_detail = self.detail.title.as_ref().map(|t| t.id.clone());
        for (id, loaded) in &self.loaded {
            let stats = Engine::stats(&loaded.handle);
            let history = self.history.entry(id.clone()).or_default();
            history.push_back(SwarmSample {
                down_mibps: stats.down_mibps,
                up_mibps: stats.up_mibps,
                peers: stats.peers,
                seeders: stats.seeders,
                connecting: stats.connecting,
            });
            while history.len() > HISTORY_SECS {
                history.pop_front();
            }
            let is_playing = active_playing.as_deref() == Some(id.as_str());
            let is_viewed = active_detail
                .as_deref()
                .is_some_and(|tid| self.library.download(id).is_some_and(|d| d.title_id == tid));
            if is_playing || is_viewed || !self.piece_cache.contains_key(id) {
                let files: Vec<usize> = loaded.videos.iter().map(|v| v.file_id).collect();
                self.piece_cache.insert(
                    id.clone(),
                    self.engine.piece_maps(&loaded.handle, &files, 240),
                );
            }
        }
        self.history.retain(|id, _| self.loaded.contains_key(id));
        self.piece_cache
            .retain(|id, _| self.loaded.contains_key(id));
        self.last_revive
            .retain(|id, _| self.loaded.contains_key(id));
    }

    /// Closes the current playback measurement and logs it.
    pub(super) fn finish_measurement(&mut self) {
        let Some((_, _, mut measurement)) = self.measurement.take() else {
            return;
        };
        let peaks = self.engine.take_stream_peaks();
        measurement.on_stream_peaks(peaks.open, peaks.wait_ms);
        let record = measurement.finish(Instant::now());
        if let Err(e) = lab::append(&self.lab_path, &record) {
            self.last_error = Some(format!(
                "couldn't save lab record: {}",
                crate::plain::why(&e)
            ));
        }
        self.lab_records.push(record);
    }

    /// How long the start-up race for `show`'s title has run, and how long its
    /// first file list took, if one is running.
    fn race_ms_for(&self, show: &str) -> (Option<u64>, Option<u64>) {
        let Some(title_id) = self.library.title_of(show).map(|t| &t.id) else {
            return (None, None);
        };
        let Some(race) = self
            .loading_race
            .as_ref()
            .filter(|r| &r.request.title.id == title_id)
        else {
            return (None, None);
        };
        let ran = u64::try_from(race.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        (Some(ran), race.metadata_ms)
    }

    pub(super) fn strategy(&self) -> String {
        lab::strategy_label(
            self.library.settings.lookahead,
            self.library.settings.prefetch_whole_show,
        )
    }

    /// Forgets the last video's position and file, closes its record, and starts
    /// timing this one.
    fn start_measurement(
        &mut self,
        show: &str,
        file_id: usize,
        mut record: PlayRecord,
        start: f64,
    ) {
        // Whether a pre-warm (`false`) or the standby (`true`) handed it over.
        let warm = self
            .warm_start
            .take_if(|(id, _)| id == show)
            .map(|(_, standby)| standby);
        record.hover_prefetched = warm == Some(false);
        record.standby_used = warm == Some(true);
        record.failovers = std::mem::take(&mut self.failovers_pending);
        (record.race_ms, record.metadata_ms) = self.race_ms_for(show);
        self.position_trusted = false;
        self.forget_file();
        self.finish_measurement();
        // Streams opened while the last video played don't count for this one.
        let _ = self.engine.take_stream_peaks();
        let measurement = Measurement::new(record, Instant::now(), start);
        self.measurement = Some((show.to_owned(), file_id, measurement));
    }

    /// A download is about to play: tidying takes those left longest first.
    fn mark_used(&mut self, show: &str) {
        let now = now_secs();
        if let Some(download) = self.library.download_mut(show) {
            download.last_used_at = now;
        }
        if let Some(title) = self.library.title_of_mut(show) {
            title.last_watched_at = now;
            self.dirty = true;
        }
    }

    pub(super) async fn play(&mut self, show: &str, file_id: usize) -> anyhow::Result<()> {
        if self.player.is_none() {
            anyhow::bail!(
                "the video player didn't start; check that mpv is installed (`brew install mpv`) and restart Sajilo"
            );
        }
        self.unwatch_unless(show, file_id);
        if !self.race_starting() {
            // A copy on disk, with nothing to look for first.
            self.play_pressed();
        }
        self.leave_playing_for(show, file_id);
        // Playing another title ends a shuffle; shuffle() sets it again after.
        self.shuffling = None;
        // A torrent that stopped on an error (a full disk, say) is started again
        // first; otherwise every read of the stream fails and mpv closes at once.
        self.revive_failed(true).await;
        if self.loading.contains(show) {
            return self.play_once_loaded(show, file_id);
        }
        self.mark_used(show);
        let was_deleted = self.library.is_deleted(show, file_id);
        if was_deleted && let Some(handle) = self.loaded.get(show).map(|l| l.handle.clone()) {
            // Bring the file back: re-add the torrent so librqbit re-checks it, then play.
            if let Some(player) = &self.player {
                player.stop()?;
            }
            self.playing = None;
            self.pending_play = Some((show.to_owned(), file_id));
            return self
                .reload_show(show, &handle, &BTreeSet::from([file_id]))
                .await;
        }
        self.playing_direct = None;
        self.playing_live = None;
        self.playing_direct_url = None;
        let previous = self.playing.replace((show.to_owned(), file_id));
        self.apply_plan(show);
        if let Some((previous_show, _)) = previous.filter(|(s, _)| s != show) {
            self.apply_plan(&previous_show);
        }
        if !self.loaded.contains_key(show) {
            // Still loading; play once it is ready, and keep mpv silent meanwhile.
            if let Some(player) = &self.player {
                player.stop()?;
            }
            self.pending_play = self.playing.take();
            return Ok(());
        }

        let loaded = self
            .loaded
            .get(show)
            .context("it is still loading. Try again in a moment")?;
        let video = loaded
            .videos
            .iter()
            .find(|v| v.file_id == file_id)
            .context("that episode isn't in this download")?;
        let torrent_id = loaded.handle.id();
        let stats = Engine::stats(&loaded.handle);
        let downloaded = stats.file_progress.get(file_id).copied().unwrap_or(0);
        let local_path = (downloaded >= video.len && video.len > 0)
            .then(|| Engine::file_path(&loaded.handle, file_id))
            .flatten()
            // After an early end it is read through the stream server, which
            // waits for a drive that doesn't answer; mpv gives up at once.
            .filter(|p| !self.ended_early(show, file_id) && p.is_file());
        let url = local_path.as_ref().map_or_else(
            || stream_server::url(self.stream_addr, torrent_id, file_id, &video.path),
            |p| p.to_string_lossy().into_owned(),
        );
        let (subtitles, audio) = self.languages_for(self.library.title_of(show));
        let subtitle_urls = self.subtitle_urls(loaded, &stats, file_id, &subtitles);
        let name = self
            .display_name(show)
            .context("it isn't in your library any more")?;
        let title = format!("{name} — {}", video.label());
        let start = self.resume_at(show, file_id);
        let record = PlayRecord {
            at: now_secs(),
            title: name,
            episode: video.label(),
            strategy: self.strategy(),
            file_size: video.len,
            ready_fraction: ratio(downloaded, video.len),
            down_mibps_at_start: stats.down_mibps,
            resumed: start > 0.0,
            peers_at_start: stats.peers,
            piece_len: Engine::piece_len(&loaded.handle).unwrap_or(0),
            ..PlayRecord::default()
        };
        self.start_measurement(show, file_id, record, start);

        self.apply_subtitle_style();
        self.apply_look();
        if let Some(player) = &self.player {
            let languages = Languages {
                subtitles: &subtitles,
                audio: &audio,
            };
            player.load(&url, start, &title, &subtitle_urls, &languages)?;
        }
        self.play_step("player opened");
        self.binge_ahead(show, file_id);
        self.refresh_lan_watch();
        Ok(())
    }

    /// Marks one video, or every known one, watched or unwatched.
    pub(super) fn set_video_watched(
        &mut self,
        title_id: &str,
        video_key: Option<&str>,
        watched: bool,
    ) {
        let Some(title) = self.library.title(title_id) else {
            return;
        };
        let keys = video_key.map_or_else(
            || titles::watch_order(title, self.library.downloads_of(title_id)),
            |k| vec![k.to_owned()],
        );
        let now = now_secs();
        if let Some(title) = self.library.title_mut(title_id) {
            for key in &keys {
                let entry = title.progress.entry(key.clone()).or_default();
                entry.watched = watched;
                entry.position_secs = 0.0;
                entry.last_watched_at = now;
            }
            title.last_watched_at = now;
        }
        if !watched && self.private.is_none() {
            for key in &keys {
                self.library.note_unwatched(title_id, key);
            }
        }
        self.dirty = true;
        let ids: Vec<String> = self
            .library
            .downloads_of(title_id)
            .map(|d| d.id.clone())
            .collect();
        for id in ids {
            self.apply_plan(&id);
        }
    }

    /// What is playing, as a Stremio video id (`tt…` or `tt…:1:2`), when its title
    /// has an `IMDb` id.
    pub(super) fn playing_video(&self) -> Option<(crate::library::TitleKind, String)> {
        let (title, key) = if let Some((download, file)) = &self.playing {
            let key = self.library.download(download)?.video_key(*file);
            (self.library.title_of(download)?, key)
        } else {
            let (title, key) = self.playing_direct.as_ref()?;
            (self.library.title(title)?, key.clone())
        };
        let imdb = title
            .imdb_id
            .clone()
            .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()))?;
        let video_id = match crate::library::parse_episode_key(&key) {
            Some((season, episode)) => format!("{imdb}:{season}:{episode}"),
            None => imdb,
        };
        Some((title.kind, video_id))
    }
}
