//! Leaving a video before or while it plays: nothing started for it may begin
//! playing later.

use super::Controller;

impl Controller {
    /// Gives up the video being started: its search, its race, its torrent
    /// still loading and the watch that would try another version. A video
    /// already playing carries on, its own watch included.
    ///
    /// # Errors
    /// Fails when a torrent only loaded for it can't be removed.
    pub(super) async fn give_up_start(&mut self) -> anyhow::Result<()> {
        self.auto_play = None;
        self.streams.auto_play = false;
        self.prefer_release = None;
        self.cancel_race();
        self.failovers_pending = 0;
        // What is still loading to be played is dropped when it arrives.
        self.attempts += 1;
        let given_up: Vec<String> = self
            .stream_targets
            .iter()
            .filter(|(_, t)| t.play)
            .map(|(source, _)| source.clone())
            .collect();
        self.adding.retain(|s| !given_up.contains(s));
        let (asking, kept) = std::mem::take(&mut self.choosing)
            .into_iter()
            .partition(|(choice, _)| given_up.contains(&choice.source));
        self.choosing = kept;
        if self.pending_play != self.playing {
            self.pending_play = None;
        }
        // With no peers a torrent never loads: its watch has nothing to tell
        // that the viewer left, and would start the next version by itself.
        let watching = self
            .failover
            .as_ref()
            .is_some_and(|f| f.loaded.is_some() && f.loaded == self.playing);
        if !watching {
            self.failover = None;
            if let Some(standby) = self.standby.take() {
                self.discard_handle(standby.into_handle());
            }
        }
        for (choice, handle) in asking {
            self.stream_targets.remove(&choice.source);
            self.drop_unused(&handle).await?;
        }
        Ok(())
    }

    /// Forgets the start of a video that has ended since, however it ended:
    /// watched to the end, closed by the player or deleted while it played.
    /// Otherwise the app goes on saying that it streams.
    pub(super) fn settle_start(&mut self) {
        let nothing_plays =
            self.playing.is_none() && self.playing_direct.is_none() && self.pending_play.is_none();
        if nothing_plays && self.race_shown() {
            self.cancel_race();
        }
    }

    /// Stops what plays and gives up anything on its way to play.
    ///
    /// # Errors
    /// Fails when mpv can't be told to stop.
    pub(super) async fn stop_all(&mut self) -> anyhow::Result<()> {
        // Stopped first: what follows then has no playing video to spare.
        let stopped = self.stop_playing();
        self.pending_play = None;
        self.direct_watch = None;
        let given_up = self.give_up_start().await;
        stopped.and(given_up)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::Path;

    use super::super::{Command, Controller, Replies, StreamRequest, build};
    use crate::streams::{Candidate, Source};

    /// A controller with an empty library in `dir` and no player.
    pub(in crate::controller) async fn controller(dir: &Path) -> anyhow::Result<Controller> {
        Ok(with_replies(dir).await?.0)
    }

    /// The same, with what its background work answers.
    pub(in crate::controller) async fn with_replies(
        dir: &Path,
    ) -> anyhow::Result<(Controller, Replies)> {
        let mut library = crate::library::Library::default();
        library.settings.download_dir = dir.join("downloads");
        library.settings.notify_new_episode = false;
        library.settings.notify_ready_download = false;
        library.settings.notify_reminders = false;
        library.save(&dir.join("library.json"))?;
        let (snapshot, _seen) = tokio::sync::watch::channel(std::sync::Arc::default());
        build(dir.to_owned(), snapshot, Err("no player".to_owned())).await
    }

    pub(in crate::controller) fn request() -> StreamRequest {
        StreamRequest {
            title: crate::library::Title {
                id: "tmdb:movie:1".to_owned(),
                name: "A film".to_owned(),
                kind: crate::library::TitleKind::Movie,
                ..crate::library::Title::default()
            },
            video_key: "movie".to_owned(),
            auto_play: false,
        }
    }

    pub(in crate::controller) fn release(name: &str, digit: char) -> Candidate {
        let hash: String = std::iter::repeat_n(digit, 40).collect();
        Candidate {
            title: name.to_owned(),
            detail: String::new(),
            sources: vec!["Test".to_owned()],
            source: Source::Torrent {
                link: format!("magnet:?xt=urn:btih:{hash}"),
                infohash: Some(hash),
                file_idx: None,
                trackers: Vec::new(),
                season_pack: false,
            },
            quality: None,
            size: None,
            seeders: Some(0),
            local: false,
            from_addon: true,
            from_indexer: false,
            binge_group: None,
            rejected: None,
            blocked: None,
            why_won: None,
        }
    }

    /// A film whose torrent has no peers, and another version listed after it.
    async fn start_a_dead_film(c: &mut Controller) -> anyhow::Result<()> {
        let (dead, next) = (release("Dead", 'a'), release("Next", 'b'));
        c.streams.title_id = request().title.id;
        c.streams.video_key = request().video_key;
        c.streams.candidates = vec![dead.clone(), next];
        c.play_stream(request(), dead).await?;
        assert!(c.failover.is_some());
        assert_eq!(c.stream_targets.len(), 1);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_film_left_while_loading_never_starts_later() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut c = Box::pin(controller(dir.path())).await?;
        start_a_dead_film(&mut c).await?;
        let attempt = c.attempts;

        Box::pin(c.handle_command(Command::ChooseStream)).await?;
        Box::pin(c.handle_command(Command::StopPlayback)).await?;

        // Nothing is left to stall and start the next version.
        assert!(c.failover.is_none() && c.standby.is_none());
        assert!(c.auto_play.is_none() && c.loading_race.is_none());
        assert!(c.pending_play.is_none() && c.adding.is_empty());
        // Its torrent, should it load after all, is from an earlier attempt.
        assert!(c.attempts > attempt);
        Box::pin(c.check_failover()).await?;
        assert!(c.loading_race.is_none() && c.stream_targets.len() == 1);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_playing_video_keeps_its_watch_when_another_is_given_up() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut c = Box::pin(controller(dir.path())).await?;
        start_a_dead_film(&mut c).await?;
        let playing = Some(("a".repeat(40), 0));
        c.playing.clone_from(&playing);
        if let Some(failover) = c.failover.as_mut() {
            failover.loaded.clone_from(&playing);
        }

        Box::pin(c.handle_command(Command::ChooseStream)).await?;
        assert_eq!(c.playing, playing);
        assert!(c.failover.is_some());

        Box::pin(c.handle_command(Command::StopPlayback)).await?;
        assert!(c.playing.is_none() && c.failover.is_none());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_video_that_ended_by_itself_is_no_longer_streaming() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut c = Box::pin(controller(dir.path())).await?;
        let playing = Some(("a".repeat(40), 0));
        c.begin_loading_state(&request());
        c.playing.clone_from(&playing);
        c.publish();
        assert!(c.loading_race.is_some(), "still on its way");
        c.mark_loading_ready();
        c.publish();
        assert!(c.loading_race.is_some(), "it plays");
        c.playing = None;
        c.publish();
        assert!(c.loading_race.is_none(), "it finished");

        // Deleted while it is still starting: nothing is left of it either.
        c.begin_loading_state(&request());
        c.playing = playing;
        Box::pin(c.handle_command(Command::DeleteDownload("a".repeat(40)))).await?;
        assert!(c.playing.is_none() && c.loading_race.is_none());
        Ok(())
    }
}
