//! Followed series: their episode lists kept fresh, Upcoming, and new episodes
//! fetched as they air.

use std::time::{Duration, Instant};

use crate::library::{TitleKind, now_secs};
use crate::planner::Airing;

use super::{CatalogReply, Controller, UpcomingView, episode_label};

/// How often a followed series' episode list is looked up again.
const REFRESH_EVERY_SECS: u64 = 6 * 3600;
/// How often followed series are checked for episodes to fetch.
const GRAB_CHECK_EVERY: Duration = Duration::from_secs(10 * 60);
/// How long before an episode no stream was found for is looked for again.
const RETRY_GRAB_AFTER: Duration = Duration::from_secs(6 * 3600);
/// Upcoming lists episodes from this many days ago …
const UPCOMING_PAST_DAYS: i64 = 7;
/// … to this many days ahead.
const UPCOMING_DAYS: i64 = 30;

impl Controller {
    /// Once a second: refreshes a followed series that is due, and now and then
    /// fetches what aired.
    pub(super) fn check_follows(&mut self) {
        if self.refreshing.is_none() {
            let now = now_secs();
            let due = self
                .library
                .titles
                .iter()
                .find(|t| {
                    t.follow
                        && t.kind == TitleKind::Series
                        && (now.saturating_sub(t.checked_at) >= REFRESH_EVERY_SECS
                            || !self.timed.contains(&t.id))
                })
                .cloned();
            if let Some(title) = due {
                self.refresh_followed(title);
            }
        }
        if self.last_grab_check.elapsed() >= GRAB_CHECK_EVERY {
            self.last_grab_check = Instant::now();
            let followed: Vec<String> = self
                .library
                .titles
                .iter()
                .filter(|t| t.follow)
                .map(|t| t.id.clone())
                .collect();
            for id in followed {
                self.auto_grab(&id);
            }
        }
    }

    fn refresh_followed(&mut self, title: crate::library::Title) {
        tracing::info!(title = %title.name, "refreshing a followed series");
        self.refreshing = Some(title.id.clone());
        self.timed.insert(title.id.clone());
        let key = crate::metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let (tx, addons, id) = (
            self.catalog_tx.clone(),
            self.discovery_addons(),
            title.id.clone(),
        );
        tokio::spawn(async move {
            let mut found = crate::discovery::details(title, key, addons).await;
            // Air times to the minute, for the calendar; TMDB has only dates.
            if let Ok(title) = &mut found
                && let Some(imdb) = title.imdb_id.clone()
                && let Some(meta) = title.metadata.as_mut()
            {
                match crate::metadata::tvmaze_airstamps(&imdb).await {
                    Ok(stamps) => crate::metadata::apply_airstamps(&mut meta.episodes, &stamps),
                    Err(e) => tracing::debug!(error = format!("{e:#}"), "no TVmaze air times"),
                }
            }
            let found = found.map(Box::new);
            let _closed_receiver_is_fine = tx.send(CatalogReply::FollowRefresh(id, found)).await;
        });
    }

    /// Asks once when the latest episodes of `title` come out: TMDB lists the day
    /// on television, which can be later than the day it streams.
    pub(super) fn find_air_times(&mut self, title: &crate::library::Title) {
        let recent = crate::calendar::today() - UPCOMING_PAST_DAYS;
        let still_airing = title.metadata.iter().flat_map(|m| &m.episodes).any(|e| {
            e.season > 0
                && e.airstamp.is_none()
                && e.aired
                    .as_deref()
                    .and_then(crate::calendar::day_of)
                    .is_none_or(|day| day >= recent)
        });
        let Some(imdb) = title.imdb_id.clone() else {
            return;
        };
        if title.kind != TitleKind::Series
            || !still_airing
            || self.library.settings.offline_mode
            || !self.air_times_asked.insert(title.id.clone())
        {
            return;
        }
        let (tx, id) = (self.catalog_tx.clone(), title.id.clone());
        tokio::spawn(async move {
            match crate::metadata::tvmaze_airstamps(&imdb).await {
                Ok(stamps) => {
                    let _closed_receiver_is_fine =
                        tx.send(CatalogReply::AirTimes(id, stamps)).await;
                }
                Err(e) => tracing::debug!(error = format!("{e:#}"), "no TVmaze air times"),
            }
        });
    }

    /// The air times of series `id` came in.
    pub(super) fn air_times_found(&mut self, id: &str, stamps: &[(u32, u32, i64)]) {
        let open = self.detail.title.as_mut().filter(|t| t.id == id);
        let kept = self.details_kept.get_mut(id).map(|(title, _)| title);
        for title in self
            .library
            .title_mut(id)
            .into_iter()
            .chain(open)
            .chain(kept)
        {
            if let Some(meta) = title.metadata.as_mut() {
                crate::metadata::apply_airstamps(&mut meta.episodes, stamps);
            }
        }
        self.dirty = true;
    }

    /// A followed series' episode list came in: keeps it, then fetches what aired.
    pub(super) fn follow_refreshed(
        &mut self,
        id: &str,
        found: anyhow::Result<Box<crate::library::Title>>,
    ) {
        if self.refreshing.as_deref() == Some(id) {
            self.refreshing = None;
        }
        // Checked, even when it failed: try again at the next refresh.
        if let Some(title) = self.library.title_mut(id) {
            title.checked_at = now_secs();
            self.dirty = true;
        }
        match found {
            Ok(title) => self.merge_details(id, &title),
            Err(e) => {
                tracing::warn!(title = %id, error = format!("{e:#}"), "refreshing a followed series");
                return;
            }
        }
        self.auto_grab(id);
    }

    /// Fetches the episodes of followed series `title_id` the planner picks: new
    /// ones, and the next few ahead of the viewer.
    fn auto_grab(&mut self, title_id: &str) {
        let Some(title) = self
            .library
            .title(title_id)
            .filter(|t| t.follow && t.kind == TitleKind::Series)
            .cloned()
        else {
            return;
        };
        self.grab_tried
            .retain(|_, at| at.elapsed() < RETRY_GRAB_AFTER);
        let held = self.held_keys(title_id);
        let episodes = air_order(&title);
        let airings: Vec<Airing<'_>> = episodes
            .iter()
            .map(|(key, aired)| Airing {
                key,
                aired: *aired,
                watched: title.progress.get(key).is_some_and(|p| p.watched),
                held: held.contains(key)
                    || self
                        .grab_tried
                        .contains_key(&(title_id.to_owned(), key.clone())),
            })
            .collect();
        let followed_on = i64::try_from(title.followed_at / 86_400).unwrap_or(i64::MAX);
        let wanted = crate::planner::to_grab(
            &airings,
            crate::calendar::today(),
            followed_on,
            self.lookahead_for(&title),
        );
        if wanted.is_empty() {
            return;
        }
        // Keep to the release already downloading, when there is one.
        let binge = self
            .library
            .downloads_of(title_id)
            .filter(|d| d.binge.is_some())
            .max_by_key(|d| d.added_at)
            .and_then(|d| d.binge.clone());
        for key in wanted {
            tracing::info!(title = %title.name, episode = %key, "looking for a followed episode");
            if self.library.settings.notify_new_episode {
                crate::notify::send(
                    "New episode",
                    &format!("{} {} is out", title.name, episode_label(&key)),
                );
            }
            self.grab_tried
                .insert((title_id.to_owned(), key.clone()), Instant::now());
            self.fetch_ahead(&title, key, binge.clone(), true);
        }
    }

    /// Episodes of followed series that aired in the last week or air in the
    /// next month, by day.
    pub(super) fn upcoming(&self) -> Vec<UpcomingView> {
        let today = crate::calendar::today();
        let mut upcoming = Vec::new();
        for title in self.library.titles.iter().filter(|t| t.follow) {
            let Some(meta) = &title.metadata else {
                continue;
            };
            // Downloaded or downloading; not just looked for.
            let held: std::collections::BTreeSet<String> = self
                .library
                .downloads_of(&title.id)
                .flat_map(crate::library::Download::kept_videos)
                .map(|(_, key)| key)
                .collect();
            for episode in &meta.episodes {
                let local = episode.airstamp.and_then(crate::calendar::local_time);
                let Some(day) = local
                    .as_ref()
                    .map(|(day, _)| *day)
                    .or_else(|| episode.aired.as_deref().and_then(crate::calendar::day_of))
                else {
                    continue;
                };
                if episode.season == 0
                    || day < today - UPCOMING_PAST_DAYS
                    || day > today + UPCOMING_DAYS
                {
                    continue;
                }
                let key = crate::library::episode_key(episode.season, episode.episode);
                upcoming.push(UpcomingView {
                    title_id: title.id.clone(),
                    title: if meta.title.is_empty() {
                        title.name.clone()
                    } else {
                        meta.title.clone()
                    },
                    poster_url: meta.poster_url.clone(),
                    label: episode_label(&key),
                    name: Some(episode.name.clone())
                        .filter(|n| !n.is_empty() && !super::is_placeholder_name(n)),
                    day,
                    when: crate::calendar::label(day, today),
                    aired: episode.airstamp.map_or(day <= today, |stamp| {
                        stamp <= i64::try_from(now_secs()).unwrap_or(i64::MAX)
                    }),
                    time: local.map(|(_, time)| time),
                    airstamp: episode.airstamp,
                    have: held.contains(&key),
                    watched: title.progress.get(&key).is_some_and(|p| p.watched),
                    key,
                });
            }
        }
        upcoming.sort_by_cached_key(|u| {
            (
                u.day,
                u.title.clone(),
                crate::library::parse_episode_key(&u.key),
            )
        });
        upcoming
    }
}

/// A series' episodes in air order (season 0 left out), with the day each aired.
fn air_order(title: &crate::library::Title) -> Vec<(String, Option<i64>)> {
    let Some(meta) = &title.metadata else {
        return Vec::new();
    };
    let mut episodes: Vec<_> = meta.episodes.iter().filter(|e| e.season > 0).collect();
    episodes.sort_by_key(|e| (e.season, e.episode));
    episodes
        .into_iter()
        .map(|e| {
            (
                crate::library::episode_key(e.season, e.episode),
                e.aired.as_deref().and_then(crate::calendar::day_of),
            )
        })
        .collect()
}
