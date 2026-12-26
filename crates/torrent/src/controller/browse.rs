//! Genre pages and "Remind me" for episodes not out yet.

use crate::library::now_secs;

use super::{CatalogReply, Controller, GenreView, episode_label};

impl Controller {
    /// Opens a genre's page and fetches its popular films and series.
    pub(super) fn open_genre(&mut self, name: &str) {
        let Some(genre) = crate::genres::named(name) else {
            return;
        };
        if self.genre.name == genre.name && (self.genre.loading || self.genre.error.is_none()) {
            return;
        }
        self.genre = GenreView {
            name: genre.name.to_owned(),
            loading: true,
            ..GenreView::default()
        };
        let Some(key) = crate::metadata::tmdb_key(&self.library.settings.tmdb_api_key) else {
            self.genre.loading = false;
            self.genre.error =
                Some("Genre pages need TMDB: add a TMDB key in Settings.".to_owned());
            return;
        };
        let kids = self.library.is_kids_profile();
        let tx = self.catalog_tx.clone();
        let name = genre.name.to_owned();
        tokio::spawn(async move {
            let found = crate::discovery::genre_titles(&key, genre, kids).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::Genre(name, found)).await;
        });
    }

    pub(super) fn genre_found(
        &mut self,
        name: &str,
        found: anyhow::Result<(
            Vec<crate::discovery::TitleCard>,
            Vec<crate::discovery::TitleCard>,
        )>,
    ) {
        if self.genre.name != name {
            return;
        }
        self.genre.loading = false;
        match found {
            Ok((films, series)) => {
                self.genre.films = films;
                self.genre.series = series;
            }
            Err(e) => {
                self.genre.error = Some(format!(
                    "Couldn't load titles from TMDB: {}",
                    crate::plain::cause(&e)
                ));
            }
        }
    }

    /// Asks to be told when an episode airs; a title not in the library yet
    /// (the open title page's) joins it.
    pub(super) fn set_reminder(&mut self, title_id: &str, video: &str, on: bool) {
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
        if let Some(title) = self.library.title_mut(title_id) {
            if on {
                title.reminders.insert(video.to_owned());
            } else {
                title.reminders.remove(video);
            }
            self.dirty = true;
        }
        if let Some(open) = self.detail.title.as_mut().filter(|t| t.id == title_id) {
            if on {
                open.reminders.insert(video.to_owned());
            } else {
                open.reminders.remove(video);
            }
        }
    }

    /// Once a minute: tells the viewer about reminded episodes that are out.
    pub(super) fn check_reminders(&mut self) {
        let today = crate::calendar::today();
        let mut notices = Vec::new();
        for title in self
            .library
            .titles
            .iter_mut()
            .filter(|t| !t.reminders.is_empty())
        {
            let days: Vec<(String, Option<i64>)> = title
                .reminders
                .iter()
                .map(|key| {
                    let day = crate::library::parse_episode_key(key)
                        .and_then(|(s, e)| title.metadata.as_ref()?.episode(s, e))
                        .and_then(|e| e.aired.as_deref())
                        .and_then(crate::calendar::day_of);
                    (key.clone(), day)
                })
                .collect();
            let pairs: Vec<(&str, Option<i64>)> =
                days.iter().map(|(k, d)| (k.as_str(), *d)).collect();
            let due: Vec<String> = crate::planner::due_reminders(&pairs, today)
                .into_iter()
                .map(str::to_owned)
                .collect();
            for key in due {
                title.reminders.remove(&key);
                notices.push(format!(
                    "{} {} is out now.",
                    title.name,
                    episode_label(&key)
                ));
                self.dirty = true;
            }
        }
        for text in notices {
            if self.library.settings.notify_reminders {
                crate::notify::send("Reminder", &text);
            }
            self.set_notice(text, None);
        }
    }
}
