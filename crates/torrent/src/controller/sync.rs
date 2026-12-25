//! Subtitle timing and audio sync, remembered per video and per release.

use crate::library::{SyncOffsets, sync_for};

use super::Controller;

impl Controller {
    /// The download the playing video comes from; direct streams have none.
    fn playing_source(&self) -> Option<String> {
        self.playing.as_ref().map(|(download, _)| download.clone())
    }

    /// Gives a newly started video its remembered offsets, or none, so one
    /// video's offsets never carry into an unrelated one.
    pub(super) fn apply_sync(&self) {
        let Some(player) = &self.player else {
            return;
        };
        let offsets = self
            .playing_key()
            .and_then(|(title, key)| {
                let title = self.library.title(&title)?;
                Some(sync_for(
                    title.progress.get(&key),
                    title.release_sync.as_ref(),
                    self.playing_source().as_deref(),
                ))
            })
            .unwrap_or_default();
        if let Err(e) = player.set_sync(offsets.subtitle, offsets.audio) {
            tracing::warn!(error = format!("{e:#}"), "restoring sync offsets");
        }
    }

    /// How much later the playing video's subtitles show, in seconds.
    pub(super) fn subtitle_delay(&self) -> f64 {
        self.playing_key()
            .and_then(|(title, key)| {
                let title = self.library.title(&title)?;
                Some(sync_for(
                    title.progress.get(&key),
                    title.release_sync.as_ref(),
                    self.playing_source().as_deref(),
                ))
            })
            .map_or(0.0, |offsets| offsets.subtitle)
    }

    /// mpv reported a new offset: once the video's own are applied, it is the
    /// viewer's change and is kept for the video and the rest of its release.
    pub(super) fn on_sync(&mut self, field: fn(&mut SyncOffsets) -> &mut f64, secs: f64) {
        if !self.file.settled {
            return;
        }
        let source = self.playing_source();
        let Some((title_id, key)) = self.playing_key() else {
            return;
        };
        let Some(title) = self.library.title_mut(&title_id) else {
            return;
        };
        // Start from what is applied now, which may be the release's offsets.
        let mut offsets = sync_for(
            title.progress.get(&key),
            title.release_sync.as_ref(),
            source.as_deref(),
        );
        if (*field(&mut offsets) - secs).abs() < 1e-6 {
            return;
        }
        *field(&mut offsets) = secs;
        title.progress.entry(key).or_default().sync = Some(offsets);
        if let Some(source) = source {
            title.release_sync = Some(crate::library::ReleaseSync { source, offsets });
        }
        self.dirty = true;
    }
}
