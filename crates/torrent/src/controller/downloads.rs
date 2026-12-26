//! The Downloads page: the queue's order, pausing, deleting, downloading a
//! season or the next few episodes, free disk space, and offline expiry.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::library::{TitleKind, now_secs};
use crate::planner::{self, Airing, GrabScope, OfflineState, Queued};

use crate::engine::Engine;

use super::{CatalogReply, Controller};

/// How often the drive's free space is looked up.
const SPACE_CHECK_EVERY: Duration = Duration::from_secs(15);

impl Controller {
    /// Whether download `show_id` may transfer now, given the queue's order,
    /// what the viewer paused, and Settings' downloads at once.
    pub(super) fn queue_runs(&self, show_id: &str) -> bool {
        let busy: Vec<&str> = self
            .playing
            .iter()
            .chain(self.pending_play.iter())
            .map(|(s, _)| s.as_str())
            .chain(self.cast_show())
            .collect();
        if !busy.contains(&show_id) && self.waits_for_watched(show_id) {
            return false;
        }
        let queue: Vec<Queued<'_>> = self
            .library
            .downloads
            .iter()
            .map(|d| Queued {
                id: &d.id,
                paused: d.paused,
                busy: busy.contains(&d.id.as_str()),
                wants: self
                    .planned
                    .get(&d.id)
                    .is_none_or(|(done, total)| done < total),
            })
            .collect();
        planner::downloads_to_run(&queue, self.library.settings.downloads_at_once).contains(show_id)
    }

    /// The viewer paused or resumed a download.
    pub(super) fn pause_download(&mut self, id: &str, paused: bool) {
        if let Some(download) = self.library.download_mut(id) {
            download.paused = paused;
            self.dirty = true;
        }
        self.apply_all_plans();
    }

    /// Moves a download to place `to` in the queue.
    pub(super) fn move_download(&mut self, id: &str, to: usize) {
        self.library.move_download(id, to);
        self.dirty = true;
        self.apply_all_plans();
    }

    /// Deletes a download and its files, keeping its title and what was
    /// watched of it.
    pub(super) async fn delete_download(&mut self, id: &str) -> anyhow::Result<()> {
        if self.playing.as_ref().is_some_and(|(s, _)| s == id) {
            if let Some(player) = &self.player {
                player.stop()?;
            }
            self.playing = None;
        }
        self.stop_cast_of(id);
        if let Some(loaded) = self.loaded.remove(id) {
            self.engine.remove(&loaded.handle, true).await?;
        }
        self.loading.remove(id);
        self.planned.remove(id);
        if let Some(download) = self.library.evict_download(id)
            && Path::new(&download.source).starts_with(&self.torrents_dir)
        {
            super::remove_saved_torrent(&download.source).await;
        }
        self.dirty = true;
        Ok(())
    }

    /// Episodes of `title_id` that are in a torrent already added but neither
    /// downloaded nor on their way, as video key → (torrent, file). A season's
    /// torrent only fetches the next few episodes by itself.
    pub(super) fn not_coming(&self, title_id: &str) -> BTreeMap<String, (String, usize)> {
        let mut missing = BTreeMap::new();
        let mut coming = Vec::new();
        for download in self.library.downloads_of(title_id) {
            let loaded = self.loaded.get(&download.id);
            let progress = loaded.map(|l| Engine::stats(&l.handle).file_progress);
            let wanted = loaded.and_then(|l| l.handle.only_files());
            for (file, key) in download.kept_videos() {
                let have = progress.as_ref().and_then(|p| p.get(file)).copied();
                let len = loaded
                    .and_then(|l| l.videos.iter().find(|v| v.file_id == file))
                    .map(|v| v.len);
                let absent = have.zip(len).is_some_and(|(have, len)| have < len)
                    && !download.asked.contains(&file)
                    && wanted.as_ref().is_some_and(|w| !w.contains(&file));
                if absent {
                    missing.insert(key, (download.id.clone(), file));
                } else {
                    coming.push(key);
                }
            }
        }
        missing.retain(|key, _| !coming.contains(key));
        missing
    }

    /// Has torrents already added download these files too, going on with one
    /// that was paused.
    pub(super) fn ask_for(&mut self, files: &[(String, usize)]) {
        for (id, file) in files {
            if let Some(download) = self.library.download_mut(id) {
                download.asked.insert(*file);
                download.paused = false;
                self.dirty = true;
            }
        }
        self.apply_all_plans();
    }

    /// Downloads the episodes of a series the viewer asked for: from a torrent
    /// already added when it has them, else from one it looks for.
    pub(super) fn download_episodes(&mut self, title_id: &str, scope: GrabScope) {
        let Some(title) = self.series_in_library(title_id) else {
            return;
        };
        let missing = self.not_coming(title_id);
        let mut held = self.held_keys(title_id);
        held.retain(|key| !missing.contains_key(key));
        let mut episodes: Vec<(u32, u32, Option<i64>)> = title
            .metadata
            .iter()
            .flat_map(|m| &m.episodes)
            .filter(|e| e.season > 0)
            .map(|e| {
                (
                    e.season,
                    e.episode,
                    e.aired.as_deref().and_then(crate::calendar::day_of),
                )
            })
            .collect();
        episodes.sort_unstable_by_key(|(s, e, _)| (*s, *e));
        let keys: Vec<String> = episodes
            .iter()
            .map(|(s, e, _)| crate::library::episode_key(*s, *e))
            .collect();
        let airings: Vec<(u32, Airing<'_>)> = episodes
            .iter()
            .zip(&keys)
            .map(|((season, _, aired), key)| {
                (
                    *season,
                    Airing {
                        key,
                        aired: *aired,
                        watched: title.progress.get(key).is_some_and(|p| p.watched),
                        held: held.contains(key),
                    },
                )
            })
            .collect();
        let wanted = planner::to_download(&airings, crate::calendar::today(), scope);
        if wanted.is_empty() {
            self.set_notice(
                format!(
                    "Every episode you asked for of {} is already here or on its way.",
                    title.name
                ),
                None,
            );
            return;
        }
        self.fetch_episodes(&title, &wanted);
    }

    /// Downloads the episodes of a series the viewer ticked, less those here or
    /// on their way, and keeps its files once watched if asked to.
    pub(super) fn download_chosen(&mut self, title_id: &str, keys: Vec<String>, keep: bool) {
        let Some(title) = self.series_in_library(title_id) else {
            return;
        };
        if keep && let Some(title) = self.library.title_mut(title_id) {
            title.keep_downloaded = true;
            title.offline_until = planner::OfflineExpiry::Days(30).until_secs(now_secs());
            self.dirty = true;
        }
        let missing = self.not_coming(title_id);
        let held = self.held_keys(title_id);
        let wanted: Vec<String> = keys
            .into_iter()
            .filter(|key| missing.contains_key(key) || !held.contains(key))
            .collect();
        if wanted.is_empty() {
            self.apply_all_plans();
        } else {
            self.fetch_episodes(&title, &wanted);
        }
    }

    /// The series, put in the library first when only its page is open.
    fn series_in_library(&mut self, title_id: &str) -> Option<crate::library::Title> {
        if self.library.title(title_id).is_none()
            && let Some(title) = self
                .detail
                .title
                .as_ref()
                .filter(|_| self.detail.id == title_id)
        {
            let mut title = title.clone();
            title.added_at = now_secs();
            self.library.add_title(title);
            self.dirty = true;
        }
        self.library
            .title(title_id)
            .filter(|t| t.kind == TitleKind::Series)
            .cloned()
    }

    /// Fetches these episodes: from a torrent already added when it has them,
    /// else from one it looks for.
    fn fetch_episodes(&mut self, title: &crate::library::Title, wanted: &[String]) {
        let mut missing = self.not_coming(&title.id);
        let mut here = Vec::new();
        let mut to_find = Vec::new();
        for key in wanted {
            match missing.remove(key) {
                Some(at) => here.push(at),
                None => to_find.push(key.clone()),
            }
        }
        let binge = self
            .library
            .downloads_of(&title.id)
            .filter(|d| d.binge.is_some())
            .max_by_key(|d| d.added_at)
            .and_then(|d| d.binge.clone());
        tracing::info!(title = %title.name, episodes = wanted.len(), "downloading episodes the viewer asked for");
        self.set_notice(
            format!(
                "{} {} episode{} of {}.",
                if to_find.is_empty() {
                    "Downloading"
                } else {
                    "Looking for"
                },
                wanted.len(),
                if wanted.len() == 1 { "" } else { "s" },
                title.name
            ),
            None,
        );
        self.ask_for(&here);
        for key in to_find {
            self.fetch_ahead(title, key, binge.clone(), true);
        }
    }

    /// Now and then: the drive's free space.
    pub(super) fn check_free_space(&mut self) {
        if self.checking_space
            || self
                .last_space_check
                .is_some_and(|at| at.elapsed() < SPACE_CHECK_EVERY)
        {
            return;
        }
        self.last_space_check = Some(Instant::now());
        self.checking_space = true;
        let dir = self.library.settings.download_dir.clone();
        let tx = self.catalog_tx.clone();
        // A busy or sleeping drive can take seconds to answer.
        tokio::spawn(async move {
            let free = tokio::task::spawn_blocking(move || {
                // The folder may not exist yet: ask about the nearest one that does.
                let existing = dir.ancestors().find(|p| p.exists()).unwrap_or(&dir);
                fs4::available_space(existing)
                    .inspect_err(|e| tracing::debug!(error = %e, "free space"))
                    .ok()
            })
            .await
            .ok()
            .flatten();
            let _closed_receiver_is_fine = tx.send(CatalogReply::FreeSpace(free)).await;
        });
    }

    /// Once a minute: tells the viewer about titles whose offline time ends
    /// within a day, and lets go of those whose time ran out.
    pub(super) fn check_offline_expiry(&mut self) {
        let now = now_secs();
        let mut notices = Vec::new();
        for title in self.library.titles.iter_mut().filter(|t| t.keep_downloaded) {
            match planner::offline_state(title.offline_until, now) {
                OfflineState::Kept => {
                    self.expiry_warned.remove(&title.id);
                }
                OfflineState::ExpiresSoon(_) => {
                    if self.expiry_warned.insert(title.id.clone()) {
                        let until = title.offline_until.unwrap_or(now);
                        notices.push(format!(
                            "{} leaves your offline downloads soon ({}). Open it to keep it longer.",
                            title.name,
                            planner::expires_label(until, now).to_lowercase()
                        ));
                    }
                }
                OfflineState::Expired => {
                    title.keep_downloaded = false;
                    title.offline_until = None;
                    self.expiry_warned.remove(&title.id);
                    self.dirty = true;
                    notices.push(format!(
                        "{} is no longer kept offline; its files may be cleaned up to save space.",
                        title.name
                    ));
                }
            }
        }
        for text in notices {
            self.set_notice(text, None);
        }
    }

    /// Polls OS metered-connection status every 30s when `pause_on_metered` is enabled.
    pub(super) fn maybe_check_metered(&mut self) {
        if !self.library.settings.pause_on_metered {
            self.metered_connection = false;
            return;
        }
        if self.last_metered_check.elapsed() < Duration::from_secs(30) {
            return;
        }
        self.last_metered_check = Instant::now();
        let tx = self.catalog_tx.clone();
        tokio::task::spawn_blocking(move || {
            let metered = is_connection_metered();
            let _ = tx.try_send(super::CatalogReply::MeteredStatus(metered));
        });
    }
}

/// Returns the current local hour (`0..=23`) for download schedule checks.
#[must_use]
pub(super) fn current_local_hour() -> u8 {
    u8::try_from(jiff::ZonedDateTime::now().hour().clamp(0, 23)).unwrap_or(0)
}

/// Best-effort OS check for whether the active internet connection is metered.
#[cfg(target_os = "windows")]
fn is_connection_metered() -> bool {
    let Ok(out) = crate::tools::quiet("powershell")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "[Windows.Networking.Connectivity.NetworkInformation, Windows.Networking.Connectivity, ContentType = WindowsRuntime] > $null; \
             $p = [Windows.Networking.Connectivity.NetworkInformation]::GetInternetConnectionProfile(); \
             if ($p) { $p.GetConnectionCost().NetworkCostType }",
        ])
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let trimmed = text.trim();
    trimmed.eq_ignore_ascii_case("Fixed") || trimmed.eq_ignore_ascii_case("Variable")
}

#[cfg(target_os = "linux")]
fn is_connection_metered() -> bool {
    let Ok(out) = std::process::Command::new("nmcli")
        .args(["-t", "-f", "GENERAL.METERED", "dev", "show"])
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().any(|line| line.contains("yes"))
}

#[cfg(all(not(target_os = "windows"), not(target_os = "linux")))]
const fn is_connection_metered() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::super::leave::tests::controller;
    use super::*;
    use anyhow::Context as _;

    #[tokio::test]
    async fn ticked_episodes_are_looked_for_once_and_kept() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut c = controller(dir.path()).await?;
        c.library.add_title(crate::library::Title {
            id: "show".to_owned(),
            name: "A show".to_owned(),
            kind: TitleKind::Series,
            ..crate::library::Title::default()
        });
        c.binge_pending
            .insert(("show".to_owned(), "1:1".to_owned()));
        let keys = ["1:1", "1:4", "2:2"].map(str::to_owned).to_vec();
        c.download_chosen("show", keys, true);
        let looked_for: Vec<&str> = c
            .binge_pending
            .iter()
            .map(|(_, key)| key.as_str())
            .collect();
        assert_eq!(looked_for.len(), 3);
        assert!(looked_for.contains(&"1:4") && looked_for.contains(&"2:2"));
        let title = c.library.title("show").context("the show")?;
        assert!(title.keep_downloaded && title.offline_until.is_some());

        // Nothing ticked and not to be kept: it stays as it was.
        c.download_chosen("show", Vec::new(), false);
        assert_eq!(c.binge_pending.len(), 3);
        Ok(())
    }
}
