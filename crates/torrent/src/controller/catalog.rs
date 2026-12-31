//! Titles: search, title pages, Discover rows and metadata.

use anyhow::Context as _;

use crate::metadata::{self, Kind, Metadata};
use crate::title::parse_release_name;

use super::{CatalogReply, Controller, DetailView, LocalVideo, TitleSearchView, find_metadata};

/// How long a title's details are shown again without asking.
const DETAILS_FRESH: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// Titles whose details are kept at once.
const DETAILS_KEPT: usize = 24;

/// The titles finished last, newest first, for suggestions: a film seen to its
/// end, or a series with at least three episodes seen.
fn finished_lately(titles: &[crate::library::Title]) -> Vec<&crate::library::Title> {
    const MOST: usize = 3;
    const EPISODES: usize = 3;
    let mut finished: Vec<&crate::library::Title> = titles
        .iter()
        .filter(|t| t.last_watched_at > 0)
        .filter(|t| {
            let seen = t.progress.values().filter(|p| p.finished()).count();
            match t.kind {
                crate::library::TitleKind::Movie => seen > 0,
                crate::library::TitleKind::Series => seen >= EPISODES,
            }
        })
        .collect();
    finished.sort_by_key(|t| std::cmp::Reverse(t.last_watched_at));
    finished.truncate(MOST);
    finished
}

/// A "Because you watched" row for each of `seeds` that has one.
async fn because_rows(key: &str, seeds: &[crate::library::Title]) -> Vec<crate::discovery::Row> {
    let mut rows = Vec::new();
    for seed in seeds {
        match crate::discovery::because_you_watched(key, seed).await {
            Ok(Some(row)) if !row.1.is_empty() => rows.push(row),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = format!("{e:#}"), "TMDB recommendations"),
        }
    }
    rows
}

/// Puts new "Because you watched" rows among the `shelves` in place of the last
/// ones: the newest first of all, the others further down between the charts.
fn place_because(shelves: &mut Vec<crate::discovery::Row>, rows: Vec<crate::discovery::Row>) {
    shelves.retain(|(heading, _)| !heading.starts_with(crate::discovery::BECAUSE));
    for (i, row) in rows.into_iter().enumerate() {
        shelves.insert((i * 3).min(shelves.len()), row);
    }
}

impl Controller {
    /// The enabled add-ons, for discovery.
    pub(super) fn discovery_addons(&self) -> Vec<crate::discovery::Addon> {
        self.addons
            .addons
            .iter()
            .filter(|a| a.enabled)
            .map(|a| crate::discovery::Addon {
                name: a.manifest.name.clone(),
                base: a.base(),
                allow_local: a.allow_local,
                manifest: a.manifest.clone(),
            })
            .collect()
    }

    pub(super) fn search_titles(&mut self, query: &str) {
        let query = query.trim().to_owned();
        self.title_search = TitleSearchView {
            query: query.clone(),
            loading: !query.is_empty(),
            genre: crate::search::Ask::read(&query, crate::calendar::this_year())
                .genre
                .map(|g| g.name.to_owned()),
            ..TitleSearchView::default()
        };
        if query.is_empty() {
            return;
        }
        let key = metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let kids = self.library.is_kids_profile();
        let (tx, addons) = (self.catalog_tx.clone(), self.discovery_addons());
        tokio::spawn(async move {
            let found = crate::discovery::search(key, addons, &query, kids).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::Titles(query, found)).await;
        });
    }

    pub(super) fn open_title(&mut self, card: &crate::discovery::TitleCard) {
        let base = self
            .library
            .title(&card.id)
            .cloned()
            .unwrap_or_else(|| card.to_title());
        let kept = self
            .details_kept
            .get(&card.id)
            .filter(|(_, at)| at.elapsed() < DETAILS_FRESH)
            .map(|(title, _)| title.clone())
            // A series without its episodes is worth asking about again.
            .filter(|t| {
                t.kind != crate::library::TitleKind::Series
                    || t.metadata.as_ref().is_some_and(|m| !m.episodes.is_empty())
            });
        let base = kept.clone().unwrap_or(base);
        self.detail = DetailView {
            id: card.id.clone(),
            loading: kept.is_none(),
            title: Some(base.clone()),
            ..DetailView::default()
        };
        if !self.library.settings.mdblist_api_key.trim().is_empty()
            && let Some(tmdb_id) = crate::discovery::tmdb_id_of(&card.id)
        {
            let fresh = self.mdblist_cache.get(&card.id).is_some_and(|e| {
                crate::mdblist::is_fresh(e.fetched_at, crate::library::now_secs())
            });
            if !fresh {
                let api_key = self.library.settings.mdblist_api_key.clone();
                let kind = card.kind;
                let id_for_reply = card.id.clone();
                let tx_mdb = self.catalog_tx.clone();
                tokio::spawn(async move {
                    if let Ok(ratings) =
                        crate::mdblist::fetch_ratings(&api_key, kind, tmdb_id).await
                    {
                        let _ = tx_mdb
                            .send(CatalogReply::MdblistRatings(id_for_reply, ratings))
                            .await;
                    }
                });
            }
        }
        if let Some(title) = kept {
            self.merge_details(&card.id, &title);
            self.find_air_times(&title);
            return;
        }
        let key = metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let (tx, addons, id) = (
            self.catalog_tx.clone(),
            self.discovery_addons(),
            card.id.clone(),
        );
        tokio::spawn(async move {
            let found = crate::discovery::details(base, key, addons)
                .await
                .map(Box::new);
            let _closed_receiver_is_fine = tx.send(CatalogReply::TitleDetails(id, found)).await;
        });
    }

    /// Details arrived: show them, and fill in the library's copy of the title.
    pub(super) fn title_details(
        &mut self,
        id: &str,
        found: anyhow::Result<Box<crate::library::Title>>,
    ) {
        if self.detail.id != id {
            return;
        }
        self.detail.loading = false;
        match found {
            Ok(title) => {
                self.merge_details(id, &title);
                self.detail.title = Some((*title).clone());
                self.find_air_times(&title);
                self.keep_details(*title);
            }
            Err(e) => {
                tracing::warn!(error = %e, "title details");
                self.detail.error = Some(crate::plain::why(&e));
            }
        }
    }

    /// Looks up the logo of `title` for the loading screen, once per run, when
    /// it was saved without one.
    pub(super) fn find_logo(&mut self, title: &crate::library::Title) {
        let Some(key) = metadata::tmdb_key(&self.library.settings.tmdb_api_key) else {
            return;
        };
        if !self.logos_tried.insert(title.id.clone()) {
            return;
        }
        let (tx, title) = (self.catalog_tx.clone(), title.clone());
        tokio::spawn(async move {
            match crate::discovery::logo(&title, &key).await {
                Ok(Some(url)) => {
                    let _closed_receiver_is_fine = tx.send(CatalogReply::Logo(title.id, url)).await;
                }
                Ok(None) => {}
                Err(e) => tracing::debug!(error = format!("{e:#}"), "no title logo"),
            }
        });
    }

    /// A logo came in: show it on the loading screen and keep it.
    pub(super) fn logo_found(&mut self, id: &str, url: String) {
        if let Some(meta) = self.library.title_mut(id).and_then(|t| t.metadata.as_mut()) {
            meta.logo_url = Some(url.clone());
            self.dirty = true;
        }
        if let Some(race) = self
            .loading_race
            .as_mut()
            .filter(|r| r.request.title.id == id)
        {
            race.logo_url = Some(url);
        }
    }

    /// Fills in the library's copy of title `id` from details just looked up.
    pub(super) fn merge_details(&mut self, id: &str, title: &crate::library::Title) {
        let Some(saved) = self.library.title_mut(id) else {
            return;
        };
        let richer = title.metadata.as_ref().is_some_and(|m| {
            saved
                .metadata
                .as_ref()
                .is_none_or(|s| m.episodes.len() >= s.episodes.len())
        });
        if richer {
            let mut metadata = title.metadata.clone();
            if let (Some(new), Some(old)) = (metadata.as_mut(), saved.metadata.as_ref()) {
                crate::metadata::keep_airstamps(&mut new.episodes, &old.episodes);
                if new.logo_url.is_none() {
                    new.logo_url.clone_from(&old.logo_url);
                }
            }
            saved.metadata = metadata;
        }
        if saved.imdb_id.is_none() {
            saved.imdb_id.clone_from(&title.imdb_id);
        }
        self.dirty = true;
    }

    /// The open title, with the viewer's progress from the library.
    pub(super) fn detail_view(&self) -> DetailView {
        let mut view = self.detail.clone();
        if let Some(entry) = self.mdblist_cache.get(&view.id) {
            view.ratings.clone_from(&entry.ratings);
        }
        if let (Some(title), Some(saved)) = (view.title.as_mut(), self.library.title(&view.id)) {
            title.progress.clone_from(&saved.progress);
            title.last_watched_at = saved.last_watched_at;
            title.keep_downloaded = saved.keep_downloaded;
            title.watchlist = saved.watchlist;
            title.favorite = saved.favorite;
            title.follow = saved.follow;
            title.profile.clone_from(&saved.profile);
            title.offline_until = saved.offline_until;
            title
                .preferred_audio_lang
                .clone_from(&saved.preferred_audio_lang);
            title.anime_audio = saved.anime_audio;
            view.in_library = true;
        }
        view.audio = self.audio_of(&view.id);
        // Newest torrent first, so its copy of an episode wins.
        let mut downloads: Vec<_> = self.library.downloads_of(&view.id).collect();
        downloads.sort_by_key(|d| std::cmp::Reverse(d.added_at));
        // Copies on disk first, then deleted ones a torrent can fetch again.
        for deleted in [false, true] {
            for download in &downloads {
                let videos = if deleted {
                    download.deleted_videos()
                } else {
                    download.kept_videos()
                };
                for (file_id, key) in videos {
                    if !view.local.iter().any(|v| v.key == key) {
                        view.local.push(LocalVideo {
                            key,
                            show: download.id.clone(),
                            file_id,
                            deleted,
                            file: false,
                        });
                    }
                }
            }
        }
        // The viewer's own files come first: no download, nothing to wait for.
        for file in self.library.files.iter().filter(|f| f.title_id == view.id) {
            view.local.retain(|v| v.key != file.key);
            view.local.push(LocalVideo {
                key: file.key.clone(),
                show: String::new(),
                file_id: 0,
                deleted: false,
                file: true,
            });
        }
        view
    }

    pub(super) fn load_addon_shelves(&mut self) {
        let api_key = self.library.settings.mdblist_api_key.trim().to_owned();
        let lists = self.library.settings.mdblist_lists.clone();
        // Free accounts get 1,000 requests a day, and every visit to Home
        // comes by here.
        let read_lately = self.mdblist_read.as_ref().is_some_and(|(read, at)| {
            *read == lists && at.elapsed() < std::time::Duration::from_secs(3600)
        });
        if !api_key.is_empty() && !lists.is_empty() && !read_lately {
            self.mdblist_read = Some((lists.clone(), std::time::Instant::now()));
            let tx_mdb = self.catalog_tx.clone();
            tokio::spawn(async move {
                let mut rows = Vec::new();
                for list in &lists {
                    match crate::mdblist::fetch_list(&api_key, list).await {
                        Ok(row) if !row.1.is_empty() => rows.push(row),
                        Ok(_) => {}
                        Err(e) => {
                            tracing::warn!(list = list.name, error = format!("{e:#}"), "MDBList");
                        }
                    }
                }
                if !rows.is_empty() {
                    let _ = tx_mdb.send(CatalogReply::MdblistLists(rows)).await;
                }
            });
        }
        if self.addon_shelves_loading || !self.addon_shelves.is_empty() {
            return;
        }
        let addons = self.discovery_addons();
        if addons.is_empty() {
            return;
        }
        self.addon_shelves_loading = true;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let rows = crate::discovery::shelves(addons).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::AddonShelves(rows)).await;
        });
    }

    /// Fetches TMDB's Discover rows, once, when there is a key.
    pub(super) fn load_tmdb_shelves(&mut self) {
        if self.discover.loading || !self.discover.shelves.is_empty() {
            return;
        }
        let Some(key) = metadata::tmdb_key(&self.library.settings.tmdb_api_key) else {
            return;
        };
        self.discover.loading = true;
        self.discover.error = None;
        let tx = self.catalog_tx.clone();
        let kids = self.library.is_kids_profile();
        let seeds = if kids { Vec::new() } else { self.seeds() };
        self.because_of = seeds.iter().map(|t| t.id.clone()).collect();
        tokio::spawn(async move {
            // Together, so that no row pushes the others down later.
            let (mut rows, because) = tokio::join!(
                crate::discovery::tmdb_shelves(key.clone(), kids),
                because_rows(&key, &seeds)
            );
            if let Ok(rows) = rows.as_mut() {
                place_because(rows, because);
            }
            let _closed_receiver_is_fine = tx.send(CatalogReply::TmdbShelves(rows)).await;
        });
    }

    /// Fetches the "Because you watched" rows again when what was finished
    /// lately has changed. Something given up after ten minutes says nothing
    /// about taste, so only finished titles count.
    pub(super) fn suggest_from_finished(&mut self) {
        let Some(key) = metadata::tmdb_key(&self.library.settings.tmdb_api_key) else {
            return;
        };
        if self.library.is_kids_profile() || self.discover.shelves.is_empty() {
            return;
        }
        let seeds = self.seeds();
        let ids: Vec<String> = seeds.iter().map(|t| t.id.clone()).collect();
        if ids == self.because_of {
            return;
        }
        self.because_of = ids;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let rows = because_rows(&key, &seeds).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::Because(rows)).await;
        });
    }

    /// What to recommend from.
    fn seeds(&self) -> Vec<crate::library::Title> {
        finished_lately(&self.library.titles)
            .into_iter()
            .cloned()
            .collect()
    }

    pub(super) fn show_because(&mut self, rows: Vec<crate::discovery::Row>) {
        place_because(&mut self.discover.shelves, rows);
    }

    /// Puts a title seen while browsing on the Watchlist.
    pub(super) fn save_for_later(&mut self, card: &crate::discovery::TitleCard) {
        if self.library.title(&card.id).is_none() {
            let mut title = card.to_title();
            title.added_at = crate::library::now_secs();
            self.library.add_title(title);
        }
        if let Some(title) = self.library.title_mut(&card.id) {
            title.watchlist = true;
        }
        self.dirty = true;
        self.set_notice(format!("{} is on your Watchlist.", card.name), None);
    }

    /// The pointer stopped on `card`: looks its details up unless they are
    /// still at hand.
    pub(super) fn look_ahead(&self, card: &crate::discovery::TitleCard) {
        let at_hand = self
            .details_kept
            .get(&card.id)
            .is_some_and(|(_, at)| at.elapsed() < DETAILS_FRESH);
        if at_hand || self.library.settings.offline_mode {
            return;
        }
        let base = self
            .library
            .title(&card.id)
            .cloned()
            .unwrap_or_else(|| card.to_title());
        let key = metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let (tx, addons) = (self.catalog_tx.clone(), self.discovery_addons());
        tokio::spawn(async move {
            // The page itself says what went wrong, if it is opened.
            if let Ok(title) = crate::discovery::details(base, key, addons).await {
                let _closed_receiver_is_fine = tx.send(CatalogReply::Ahead(Box::new(title))).await;
            }
        });
    }

    /// Keeps the details of a title, for when its page opens; if it already
    /// has, and still waits, they go straight there.
    pub(super) fn keep_details(&mut self, title: crate::library::Title) {
        self.details_kept
            .retain(|_, (_, at)| at.elapsed() < DETAILS_FRESH);
        if self.details_kept.len() >= DETAILS_KEPT {
            let oldest = self
                .details_kept
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(id, _)| id.clone());
            if let Some(id) = oldest {
                self.details_kept.remove(&id);
            }
        }
        if self.detail.id == title.id && self.detail.loading {
            self.detail.title = Some(title.clone());
            self.detail.loading = false;
        }
        self.details_kept
            .insert(title.id.clone(), (title, std::time::Instant::now()));
    }

    /// Looks up artwork once per show, in the background: TMDB when a key is
    /// available (with episode names and stills for a series), else TVmaze or
    /// Wikipedia. Details found without TMDB are looked up again once a key exists.
    pub(super) fn request_metadata(&mut self, show_id: &str) {
        let key = metadata::tmdb_key(&self.library.settings.tmdb_api_key);
        let (Some(show), Some(title)) = (
            self.library.download(show_id),
            self.library.title_of(show_id),
        ) else {
            return;
        };
        let complete = title
            .metadata
            .as_ref()
            .is_some_and(|m| key.is_none() || (m.tmdb_id.is_some() && m.imdb_id.is_some()));
        if complete || !self.meta_requested.insert(show_id.to_owned()) {
            return;
        }
        let previous = title.metadata.clone();
        let info = parse_release_name(&show.name);
        let is_series = self.loaded.get(show_id).is_some_and(|l| {
            crate::library::kind_of(&l.videos) == crate::library::TitleKind::Series
        });
        let kind = if is_series || info.season.is_some() {
            Kind::Tv
        } else {
            Kind::Movie
        };
        let mut seasons: Vec<u32> = self
            .loaded
            .get(show_id)
            .map(|l| {
                l.videos
                    .iter()
                    .filter_map(|v| v.number.map(|n| n.season))
                    .collect()
            })
            .unwrap_or_default();
        seasons.sort_unstable();
        seasons.dedup();
        let (tx, id) = (self.meta_tx.clone(), show_id.to_owned());
        tokio::spawn(async move {
            let found = find_metadata(key.as_deref(), &info.title, info.year, kind, &seasons).await;
            // Keep what was already known when a fresh TMDB lookup finds nothing.
            let found = match found {
                Ok(None) => Ok(previous),
                other => other,
            };
            let _closed_receiver_is_fine = tx.send((id, found)).await;
        });
    }

    pub(super) fn handle_metadata(
        &mut self,
        show_id: &str,
        found: anyhow::Result<Option<Metadata>>,
    ) -> anyhow::Result<()> {
        let found = found.with_context(|| format!("couldn't fetch artwork for {show_id}"))?;
        let Some(found) = found else {
            return Ok(());
        };
        let tmdb_id = found.tmdb_id;
        if let Some(title) = self.library.title_of_mut(show_id) {
            if !found.title.is_empty() {
                found.title.clone_into(&mut title.name);
            }
            if found.imdb_id.is_some() {
                title.imdb_id.clone_from(&found.imdb_id);
            }
            title.metadata = Some(found);
            self.dirty = true;
        }
        // Identified: give the title its canonical id, joining other torrents of it.
        // Only titles still known by their torrent: an IMDb id from an add-on stays.
        let local = self
            .library
            .title_of(show_id)
            .filter(|t| t.id.starts_with("local:"))
            .map(|t| t.kind);
        if let (Some(tmdb_id), Some(kind)) = (tmdb_id, local) {
            self.library
                .rekey_title(show_id, &format!("tmdb:{}:{tmdb_id}", kind.tmdb()), kind);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::finished_lately;
    use crate::library::{Progress, Title, TitleKind};

    fn title(id: &str, kind: TitleKind, at: u64, seen: usize, begun: usize) -> Title {
        let mut title = Title {
            id: id.to_owned(),
            kind,
            last_watched_at: at,
            ..Title::default()
        };
        for i in 0..seen + begun {
            let progress = Progress {
                watched: i < seen,
                position_secs: 600.0,
                duration_secs: 6000.0,
                ..Progress::default()
            };
            title.progress.insert(format!("1:{i}"), progress);
        }
        title
    }

    #[test]
    fn suggestions_come_from_what_was_finished_not_given_up() {
        let titles = [
            title("given up", TitleKind::Movie, 90, 0, 1),
            title("film", TitleKind::Movie, 50, 1, 0),
            title("one episode", TitleKind::Series, 80, 1, 1),
            title("series", TitleKind::Series, 70, 4, 1),
        ];
        let ids: Vec<&str> = finished_lately(&titles)
            .iter()
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(ids, ["series", "film"]);
    }
}
