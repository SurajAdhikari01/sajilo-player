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
