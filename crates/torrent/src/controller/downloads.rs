//! The Downloads page: the queue's order, pausing, deleting, downloading a
//! season or the next few episodes, free disk space, and offline expiry.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::library::{TitleKind, now_secs};
use crate::planner::{self, Airing, GrabScope, OfflineState, Queued};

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

    /// Looks for the episodes of a series the viewer asked to download.
    pub(super) fn download_episodes(&mut self, title_id: &str, scope: GrabScope) {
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
        let Some(title) = self
            .library
            .title(title_id)
            .filter(|t| t.kind == TitleKind::Series)
            .cloned()
        else {
            return;
        };
        let held = self.held_keys(title_id);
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
        let binge = self
            .library
            .downloads_of(title_id)
            .filter(|d| d.binge.is_some())
            .max_by_key(|d| d.added_at)
            .and_then(|d| d.binge.clone());
        tracing::info!(title = %title.name, episodes = wanted.len(), "downloading episodes the viewer asked for");
        self.set_notice(
            format!(
                "Looking for {} episode{} of {}.",
                wanted.len(),
                if wanted.len() == 1 { "" } else { "s" },
                title.name
            ),
            None,
        );
        for key in wanted {
            self.fetch_ahead(&title, key, binge.clone(), true);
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
