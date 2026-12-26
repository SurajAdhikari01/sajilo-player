//! Titles: search, title pages, Discover rows and metadata.

use anyhow::Context as _;

use crate::metadata::{self, Kind, Metadata};
use crate::title::parse_release_name;

use super::{CatalogReply, Controller, DetailView, LocalVideo, TitleSearchView, find_metadata};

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
        self.detail = DetailView {
            id: card.id.clone(),
            loading: true,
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
                self.detail.title = Some(*title);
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
            view.in_library = true;
        }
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
        // What the viewer watched last, for a "Because you watched" row.
        let kids = self.library.is_kids_profile();
        let seed = self
            .library
            .titles
            .iter()
            .filter(|t| t.last_watched_at > 0 && !kids)
            .max_by_key(|t| t.last_watched_at)
            .cloned();
        tokio::spawn(async move {
            let mut rows = crate::discovery::tmdb_shelves(key.clone(), kids).await;
            if let (Ok(rows), Some(seed)) = (rows.as_mut(), seed) {
                match crate::discovery::because_you_watched(&key, &seed).await {
                    Ok(Some(row)) if !row.1.is_empty() => rows.insert(0, row),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = format!("{e:#}"), "TMDB recommendations"),
                }
            }
            let _closed_receiver_is_fine = tx.send(CatalogReply::TmdbShelves(rows)).await;
        });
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
