//! Subtitle timing and audio sync, remembered per video and per release, and
//! the sound's delay on each output.

use serde::Serialize;
use std::time::{Duration, Instant};

use crate::library::{SyncOffsets, sync_for};

use super::{CatalogReply, Controller};

/// The output the sound goes to, and the delay kept for it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SoundOutput {
    /// What the system calls it.
    pub name: String,
    /// Seconds the sound always waits there; `None` when nothing is kept.
    pub delay: Option<f64>,
}

/// The output in use, and when the system was last asked.
#[derive(Default)]
pub(super) struct Output {
    name: Option<String>,
    asked: Option<Instant>,
    asking: bool,
}

/// How often the system is asked while something plays. mpv says when a device
/// comes or goes, but not when another one is chosen.
const ASK_EVERY: Duration = Duration::from_secs(60);

impl Controller {
    /// The download the playing video comes from; direct streams have none.
    fn playing_source(&self) -> Option<String> {
        self.playing.as_ref().map(|(download, _)| download.clone())
    }

    /// The playing video's own offsets, without what its sound output needs.
    fn video_sync(&self) -> SyncOffsets {
        self.playing_key()
            .and_then(|(title, key)| {
                let title = self.library.title(&title)?;
                Some(sync_for(
                    title.progress.get(&key),
                    title.release_sync.as_ref(),
                    self.playing_source().as_deref(),
                ))
            })
            .unwrap_or_default()
    }

    /// The output in use and the delay kept for it.
    pub(super) fn sound_output(&self) -> Option<SoundOutput> {
        let name = self.output.name.clone()?;
        let delay = self.library.settings.output_delays.get(&name).copied();
        Some(SoundOutput { name, delay })
    }

    fn output_delay(&self) -> f64 {
        self.sound_output().and_then(|o| o.delay).unwrap_or(0.0)
    }

    /// Gives a newly started video its remembered offsets, or none, so one
    /// video's offsets never carry into an unrelated one.
    pub(super) fn apply_sync(&self) {
        let Some(player) = &self.player else {
            return;
        };
        let offsets = self.video_sync();
        let audio = offsets.audio + self.output_delay();
        if let Err(e) = player.set_sync(offsets.subtitle, audio) {
            tracing::warn!(error = format!("{e:#}"), "restoring sync offsets");
        }
    }

    /// How much later the playing video's subtitles show, in seconds.
    pub(super) fn subtitle_delay(&self) -> f64 {
        self.video_sync().subtitle
    }

    /// mpv reported a new sound delay. It belongs to the output when one is
    /// kept for it, else to the video.
    pub(super) fn on_audio_delay(&mut self, secs: f64) {
        if !self.file.settled {
            return;
        }
        let own = self.video_sync().audio;
        let kept = self
            .output
            .name
            .as_ref()
            .and_then(|name| self.library.settings.output_delays.get_mut(name));
        if let Some(kept) = kept {
            if (*kept + own - secs).abs() > 1e-6 {
                *kept = secs - own;
                self.dirty = true;
            }
            return;
        }
        self.on_sync(|s| &mut s.audio, secs);
    }

    /// Keeps the sound's delay for the output in use rather than for the video,
    /// or gives it back to the video. What is heard doesn't change.
    pub(super) fn keep_output_delay(&mut self, keep: bool) {
        let Some(name) = self.output.name.clone() else {
            return;
        };
        let total = self.video_sync().audio + self.output_delay();
        let delays = &mut self.library.settings.output_delays;
        if keep {
            delays.insert(name, total);
        } else {
            delays.remove(&name);
        }
        self.dirty = true;
        self.on_sync(|s| &mut s.audio, if keep { 0.0 } else { total });
        self.apply_sync();
        self.publish();
    }

    /// Asks the system which output is in use while something plays, off this
    /// thread; `now` when a device just came or went.
    pub(super) fn ask_output(&mut self, now: bool) {
        let playing =
            self.playing.is_some() || self.playing_direct.is_some() || self.playing_live.is_some();
        let due = self.output.asked.is_none_or(|at| at.elapsed() >= ASK_EVERY);
        if self.output.asking || !playing || !(now || due) {
            return;
        }
        self.output.asking = true;
        self.output.asked = Some(Instant::now());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let name = tokio::task::spawn_blocking(crate::sound_output::current)
                .await
                .ok()
                .flatten();
            let _closed_receiver_is_fine = tx.send(CatalogReply::SoundOutput(name)).await;
        });
    }

    /// The system said which output is in use: its delay replaces the last one's.
    pub(super) fn on_output(&mut self, name: Option<String>) {
        self.output.asking = false;
        if self.output.name == name {
            return;
        }
        let before = self.output_delay();
        self.output.name = name;
        if self.file.settled && (self.output_delay() - before).abs() > 1e-6 {
            self.apply_sync();
        }
        self.publish();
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
        // Start from what is applied now, which may be the release's offsets.
        let mut offsets = self.video_sync();
        let Some(title) = self.library.title_mut(&title_id) else {
            return;
        };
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

#[cfg(test)]
mod tests {
    use super::super::leave::tests::{controller, request};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_delay_kept_for_headphones_stays_with_them() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut c = Box::pin(controller(dir.path())).await?;
        let title = request().title;
        c.playing_direct = Some((title.id.clone(), "movie".to_owned()));
        c.library.titles.push(title);
        c.file.settled = true;
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;

        // Nothing kept: the change is the video's.
        c.on_output(Some("Buds".to_owned()));
        c.on_audio_delay(0.2);
        assert!(near(c.video_sync().audio, 0.2) && near(c.output_delay(), 0.0));

        // Kept: it moves to the headphones, and so do later changes.
        c.keep_output_delay(true);
        assert!(near(c.video_sync().audio, 0.0) && near(c.output_delay(), 0.2));
        c.on_audio_delay(0.3);
        assert!(near(c.video_sync().audio, 0.0) && near(c.output_delay(), 0.3));

        // The speakers have none, and the headphones get theirs back.
        c.on_output(Some("Speakers".to_owned()));
        assert!(near(c.output_delay(), 0.0));
        c.on_output(Some("Buds".to_owned()));
        assert!(near(c.output_delay(), 0.3));

        // Given back to the video, what is heard stays the same.
        c.keep_output_delay(false);
        assert!(near(c.video_sync().audio, 0.3) && near(c.output_delay(), 0.0));
        Ok(())
    }
}
