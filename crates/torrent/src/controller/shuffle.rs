//! Shuffle: play a title's episodes in random order.

use super::Controller;

impl Controller {
    /// Plays a random episode of `title`, never the one playing, and keeps
    /// shuffling when it ends or Next is pressed.
    pub(super) async fn shuffle(&mut self, title: &str) -> anyhow::Result<()> {
        let episodes = self.shuffle_episodes(title);
        let current = self
            .playing
            .as_ref()
            .and_then(|playing| episodes.iter().position(|e| e == playing));
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos().try_into().unwrap_or(u64::MAX));
        let Some(index) = crate::planner::shuffle_pick(episodes.len(), current, seed) else {
            return Ok(());
        };
        let (show, file_id) = episodes[index].clone();
        self.play(&show, file_id).await?;
        self.shuffling = Some(title.to_owned());
        Ok(())
    }

    /// Every episode of `title` in a torrent that is loaded, as (download, file).
    fn shuffle_episodes(&self, title: &str) -> Vec<(String, usize)> {
        let Some(found) = self.library.title(title) else {
            return Vec::new();
        };
        let downloads: Vec<_> = self
            .library
            .downloads_of(title)
            .filter(|d| self.loaded.contains_key(&d.id))
            .collect();
        crate::library::watch::watch_order(found, downloads.iter().copied())
            .iter()
            .filter_map(|key| {
                downloads
                    .iter()
                    .find_map(|d| Some((d.id.clone(), d.file_for(key)?)))
            })
            .collect()
    }

    /// The title playing `show` is being shuffled.
    pub(super) fn shuffling_show(&self, show: &str) -> Option<String> {
        let shuffling = self.shuffling.as_ref()?;
        let title = self.library.title_of(show)?;
        (&title.id == shuffling).then(|| title.id.clone())
    }
}
