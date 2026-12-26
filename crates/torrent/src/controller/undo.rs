//! Taking back what a menu did at once: removing a title, or marking all of it
//! watched. A removal waits until its notice has gone, so Undo loses nothing.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::Controller;
use super::view::Undo;
use crate::library::Progress;

/// How long a removal waits: the notice shows for 20 s.
const WAIT: Duration = Duration::from_secs(21);

/// What Undo would put back.
#[derive(Default)]
pub(super) struct Undoing {
    removal: Option<Removal>,
    watched: Option<Marked>,
    /// The id of a title just left out of suggestions.
    not_interested: Option<String>,
}

struct Removal {
    title: String,
    delete_files: bool,
    at: Instant,
}

/// A title's places before all of it was marked.
struct Marked {
    title: String,
    progress: BTreeMap<String, Progress>,
    last_watched_at: u64,
}

impl Undoing {
    /// The title is on its way out, so it is no longer shown.
    pub(super) fn removes(&self, title: &str) -> bool {
        self.removal.as_ref().is_some_and(|r| r.title == title)
    }
}

impl Controller {
    /// Takes a title out of sight now and out of the library once Undo has gone.
    pub(super) async fn remove_title_soon(
        &mut self,
        title: &str,
        delete_files: bool,
    ) -> anyhow::Result<()> {
        // Only the last removal can be taken back.
        self.finish_removal().await?;
        let Some(name) = self.library.title(title).map(|t| t.name.clone()) else {
            return Ok(());
        };
        if self.playing_title_id().as_deref() == Some(title) {
            self.cancel_race();
            self.stop_playing()?;
        }
        self.undoing.not_interested = None;
        self.undoing.removal = Some(Removal {
            title: title.to_owned(),
            delete_files,
            at: Instant::now(),
        });
        self.set_notice(format!("Removed {name}."), Some(Undo::Last));
        self.dirty = true;
        Ok(())
    }

    /// Carries out a removal that is waiting.
    pub(super) async fn finish_removal(&mut self) -> anyhow::Result<()> {
        match self.undoing.removal.take() {
            Some(r) => self.remove_title(&r.title, r.delete_files).await,
            None => Ok(()),
        }
    }

    pub(super) async fn tick_undo(&mut self) -> anyhow::Result<()> {
        let due = self
            .undoing
            .removal
            .as_ref()
            .is_some_and(|r| r.at.elapsed() >= WAIT);
        if due {
            return self.finish_removal().await;
        }
        Ok(())
    }

    /// Remembers a title's places before all of it is marked watched or not.
    pub(super) fn remember_places(&mut self, title: &str, watched: bool) {
        let Some(title) = self.library.title(title) else {
            return;
        };
        let text = if watched {
            format!("Marked {} watched.", title.name)
        } else {
            format!("Marked {} unwatched.", title.name)
        };
        self.undoing.not_interested = None;
        self.undoing.watched = Some(Marked {
            title: title.id.clone(),
            progress: title.progress.clone(),
            last_watched_at: title.last_watched_at,
        });
        self.set_notice(text, Some(Undo::Last));
    }

    /// Leaves a title out of suggestions, for this profile.
    pub(super) fn not_interested(&mut self, card: &crate::discovery::TitleCard) {
        let profile = self.library.active_profile.clone();
        let list = &mut self.library.settings.not_interested;
        if !list.iter().any(|n| n.profile == profile && n.is(card)) {
            list.push(crate::discovery::NotInterested {
                id: card.id.clone(),
                name: card.name.clone(),
                year: card.year,
                kind: card.kind,
                profile,
            });
        }
        self.undoing.not_interested = Some(card.id.clone());
        self.dirty = true;
        self.set_notice(
            format!("{} won't be suggested again.", card.name),
            Some(Undo::Last),
        );
    }

    /// Takes back the last removal or marking its notice spoke of.
    pub(super) fn undo_last(&mut self) {
        self.notice = None;
        self.dirty = true;
        if let Some(id) = self.undoing.not_interested.take() {
            let profile = &self.library.active_profile;
            self.library
                .settings
                .not_interested
                .retain(|n| n.id != id || n.profile != *profile);
            return;
        }
        if self.undoing.removal.take().is_some() {
            return;
        }
        let Some(marked) = self.undoing.watched.take() else {
            return;
        };
        if let Some(title) = self.library.title_mut(&marked.title) {
            title.progress = marked.progress;
            title.last_watched_at = marked.last_watched_at;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::controller::leave::tests::{request, with_replies};
    use crate::controller::{Added, Command, StreamTarget};

    /// An episode or film fetched ahead for the title of `request`.
    fn target() -> StreamTarget {
        StreamTarget {
            title: request().title,
            video_key: request().video_key,
            file_idx: None,
            binge: None,
            play: false,
            grab: true,
            attempt: 0,
            dropped: false,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_removed_title_takes_what_was_still_being_added_with_it() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut c, mut replies) = Box::pin(with_replies(dir.path())).await?;
        let title = request().title.id;
        c.library.add_title(request().title);
        let mut info = b"d6:lengthi5e4:name8:Film.mkv12:piece lengthi16384e6:pieces20:".to_vec();
        info.extend_from_slice(&[7; 20]);
        info.push(b'e');
        let path = dir.path().join("film.torrent");
        std::fs::write(&path, crate::webseed::torrent_file(&info, &[]))?;
        let source = path.to_string_lossy().into_owned();
        c.add_stream_source(source.clone(), target());
        c.binge_pending
            .insert((title.clone(), "episode".to_owned()));
        // One of two is in already.
        c.add_totals.insert(title.clone(), 2);
        let views = c.adding_views();
        assert_eq!(views.len(), 1);
        assert!(views.iter().all(|v| v.ready == 1 && v.total == 2));

        // Out of sight at once, though Undo could still bring it back.
        let remove = Command::RemoveTitle {
            title: title.clone(),
            delete_files: true,
        };
        Box::pin(c.handle_command(remove)).await?;
        assert!(c.adding_views().is_empty() && c.adding.len() == 1);

        Box::pin(c.finish_removal()).await?;
        assert!(c.adding.is_empty() && c.binge_pending.is_empty());

        // Its torrent loads after all: it brings nothing back.
        let added = tokio::time::timeout(Duration::from_secs(20), replies.added.recv()).await?;
        let Some(added) = added else {
            anyhow::bail!("nothing arrived");
        };
        assert!(added.result.is_ok());
        Box::pin(c.handle_added(added)).await?;
        assert!(c.library.title(&title).is_none() && c.library.downloads.is_empty());
        assert!(c.loaded.is_empty() && c.stream_targets.is_empty());

        // Nor does one that fails complain about a title that is gone.
        let mut gone = target();
        gone.dropped = true;
        c.stream_targets.insert(source.clone(), gone);
        let result = Err(anyhow::anyhow!("no peers"));
        Box::pin(c.handle_added(Added { source, result })).await?;
        Ok(())
    }
}
