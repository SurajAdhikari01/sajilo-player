//! Looking up intro, recap and credits times online for the playing video.

use super::{CatalogReply, Controller};

impl Controller {
    /// The playing video's title id and video key (`1:2`, `movie`, …).
    pub(super) fn playing_key(&self) -> Option<(String, String)> {
        match (&self.playing, &self.playing_direct) {
            (Some((download, file)), _) => {
                let key = self.library.download(download)?.video_key(*file);
                Some((self.library.title_of(download)?.id.clone(), key))
            }
            (None, Some((title, key))) => Some((title.clone(), key.clone())),
            (None, None) => None,
        }
    }

    /// The playing video's looked-up skip times, if any.
    pub(super) fn playing_segments(&self) -> Option<crate::skipdb::Segments> {
        let (title, key) = self.playing_key()?;
        self.library.title(&title)?.skip_segments.get(&key).copied()
    }

    /// Once a video starts: asks `IntroDB` for its skip times unless the file's
    /// chapters already mark the intro, a recent answer is cached, or it was
    /// asked this run.
    pub(super) fn fetch_skip_segments(&mut self) {
        self.ensure_anime_link();
        if !self.library.settings.skip_lookup
            || crate::player::marks(&self.file.chapters, self.file.duration)
                .intro
                .is_some()
        {
            return;
        }
        let Some((title_id, key)) = self.playing_key() else {
            return;
        };
        let Some(title) = self.library.title(&title_id) else {
            return;
        };
        let now = crate::library::now_secs();
        if title.skip_segments.get(&key).is_some_and(|s| s.fresh(now))
            || !self.skip_asked.insert((title_id.clone(), key.clone()))
        {
            return;
        }
        let Some(imdb) = title
            .imdb_id
            .clone()
            .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()))
            .filter(|id| crate::skipdb::valid_imdb(id))
        else {
            // No IMDb id for IntroDB: anime may still be on AniSkip.
            self.fetch_aniskip();
            return;
        };
        let episode = if key == "movie" {
            None
        } else {
            match crate::library::parse_episode_key(&key) {
                Some(episode) => Some(episode),
                // A file key (`f3`) of a series says nothing about which episode.
                None => return,
            }
        };
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let found = crate::skipdb::fetch(&imdb, episode, now).await;
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::SkipSegments(title_id, key, found))
                .await;
        });
    }

    pub(super) fn on_skip_segments(
        &mut self,
        title_id: &str,
        key: String,
        found: anyhow::Result<crate::skipdb::Segments>,
    ) {
        match found {
            Ok(segments) => {
                if let Some(title) = self.library.title_mut(title_id) {
                    title.skip_segments.insert(key, segments);
                    self.dirty = true;
                }
                // No opening from IntroDB: AniSkip knows anime better.
                if segments.intro.is_none() && self.playing_title_id().as_deref() == Some(title_id)
                {
                    self.fetch_aniskip();
                }
            }
            // Offline or `IntroDB` down: the next run asks again.
            Err(e) => tracing::debug!(error = %e, "no skip times from `IntroDB`"),
        }
    }
}
