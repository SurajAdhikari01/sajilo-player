//! Finding streams for a title and playing the one the viewer picks.

use crate::engine::Engine;
use crate::indexer;
use crate::library::now_secs;

use super::prewarm::Promoted;
use super::{
    CatalogReply, ChoiceFile, Controller, FileChoice, StreamRequest, StreamTarget, StreamsView,
    episode_label,
};

/// Most episodes fetched ahead of a single-episode binge, whatever the look-ahead.
const MAX_BINGE_AHEAD: usize = 6;

/// How long the streams found for a video are good to play without asking again:
/// torrents last, but an add-on's direct links can run out.
const STREAMS_FRESH: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Whether playing from what was already found worked.
enum Found {
    /// A source plays, or a race for one began.
    Started,
    /// Nothing fits yet; `warm`: a warm-up's search is still out.
    Nothing { warm: bool },
}

/// Where to look for one video's streams.
pub(super) struct Search {
    pub(super) target: crate::streams::Target,
    pub(super) addons: Vec<crate::streams::AddonTarget>,
    pub(super) indexers: Vec<std::sync::Arc<dyn indexer::Source>>,
}

/// A title with no `IMDb` id yet, which add-ons need: how to ask TMDB for it,
/// and the add-ons to choose from once it is known.
pub(super) struct ImdbLookup {
    key: String,
    kind: crate::metadata::Kind,
    tmdb_id: u64,
    installed: Vec<crate::addon::store::InstalledAddon>,
}

impl ImdbLookup {
    /// Finds the `IMDb` id and the add-ons that serve the video, or none.
    pub(super) async fn run(
        self,
        target: &mut crate::streams::Target,
    ) -> Vec<crate::streams::AddonTarget> {
        match crate::metadata::lookup_imdb_id(&self.key, self.kind, self.tmdb_id).await {
            Ok(Some(imdb)) => target.imdb_id = Some(imdb),
            Ok(None) => return Vec::new(),
            Err(e) => {
                tracing::warn!(error = %e, "IMDb id for add-ons");
                return Vec::new();
            }
        }
        let video_id = target.video_id().unwrap_or_default();
        tracing::info!(imdb = ?target.imdb_id, "found the IMDb id for add-ons");
        addon_targets(
            self.installed.iter().filter(|a| a.enabled),
            target.kind.stremio(),
            &video_id,
        )
    }
}

/// The add-ons among `installed` that serve streams for `video_id`.
fn addon_targets<'a>(
    installed: impl Iterator<Item = &'a crate::addon::store::InstalledAddon>,
    kind: &str,
    video_id: &str,
) -> Vec<crate::streams::AddonTarget> {
    installed
        .filter(|a| a.manifest.supports("stream", kind, video_id))
        .map(|a| crate::streams::AddonTarget {
            name: a.manifest.name.clone(),
            base: a.base(),
            allow_local: a.allow_local,
        })
        .collect()
}

impl Controller {
    /// The add-ons and indexers to ask for `video_key` of `title`.
    pub(super) fn search_for(&self, title: &crate::library::Title, video_key: &str) -> Search {
        // The details page may have found it after this copy was made.
        let shown = self.detail.title.as_ref().filter(|t| t.id == title.id);
        let imdb_id = [
            title.imdb_id.as_ref(),
            title.metadata.as_ref().and_then(|m| m.imdb_id.as_ref()),
            shown.and_then(|t| t.imdb_id.as_ref()),
            shown.and_then(|t| t.metadata.as_ref()?.imdb_id.as_ref()),
        ]
        .into_iter()
        .flatten()
        .find(|id| id.starts_with("tt"))
        .cloned()
        .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()));
        let target = crate::streams::Target {
            kind: title.kind,
            name: title.name.clone(),
            year: title.metadata.as_ref().and_then(|m| m.year),
            imdb_id,
            episode: crate::library::parse_episode_key(video_key),
            anime: super::anime::release_aliases(title, video_key),
        };
        let video_id = target.video_id().unwrap_or_default();
        let addons = addon_targets(
            self.addons.addons.iter().filter(|a| a.enabled),
            title.kind.stremio(),
            &video_id,
        );
        Search {
            target,
            addons,
            indexers: indexer::sources(&self.library.settings.indexers),
        }
    }

    pub(super) async fn find_streams(&mut self, request: StreamRequest) -> anyhow::Result<()> {
        // The stream list asks for the video it shows before the click's own
        // search has reached it: that must not cancel the click's Auto-Play.
        let playing_this = self
            .auto_play
            .as_ref()
            .is_some_and(|r| r.title.id == request.title.id && r.video_key == request.video_key);
        if !request.auto_play && playing_this {
            return Ok(());
        }
        let title = self
            .library
            .title(&request.title.id)
            .cloned()
            .unwrap_or_else(|| {
                // A language chosen before the title was in the library.
                let open = self.detail.title.as_ref();
                let chosen = open.filter(|t| t.id == request.title.id);
                crate::library::Title {
                    preferred_audio_lang: chosen.and_then(|t| t.preferred_audio_lang.clone()),
                    ..request.title
                }
            });
        // The page's own search for this video, done or still out, serves Play
        // too: nothing is asked twice.
        let listed = self.listed_streams(&title.id, &request.video_key);
        let underway = self.streams.loading && self.streams_pending > 0 && listed.is_some();
        // A link found now helps the next search (names releases go by).
        self.ensure_anime_link_for(&title.id);
        let request = StreamRequest { title, ..request };
        self.warn_not_out(&request);
        if request.auto_play
            && let Some(copy) = self.copy_here(&request)
        {
            return self.play_copy(request, copy).await;
        }
        if crate::linked::CARRY_ON
            && request.auto_play
            && let Some(same) = self.same_as_elsewhere(&request)
        {
            return self.play_same(request, same).await;
        }
        self.auto_play = request.auto_play.then(|| request.clone());
        if !(underway && request.auto_play) {
            self.streams_search += 1;
            self.streams_pending = 0;
            self.streams = StreamsView {
                title_id: request.title.id.clone(),
                video_key: request.video_key.clone(),
                loading: true,
                candidates: self.local_candidates(&request.title.id, &request.video_key),
                profile: self.library.profile_for(&request.title.id).name,
                ..StreamsView::default()
            };
        }
        self.streams.auto_play = request.auto_play;
        self.warm_search = None;
        let mut warm = false;
        if request.auto_play {
            self.play_pressed();
            warm = match self.play_found(&request, listed).await? {
                Found::Started => return Ok(()),
                Found::Nothing { warm } => warm,
            };
            if underway {
                // The answers still out start the race.
                if warm {
                    self.streams_pending += 1;
                    self.warm_search = Some(self.streams_search);
                }
                return Ok(());
            }
        }
        self.search_streams(&request, warm);
        Ok(())
    }

    /// Tells the viewer that the episode Play was pressed on isn't out yet: what
    /// goes around by its name may be anything.
    fn warn_not_out(&mut self, request: &StreamRequest) {
        let title = &request.title;
        let day = crate::library::parse_episode_key(&request.video_key)
            .and_then(|(s, e)| title.metadata.as_ref()?.episode(s, e)?.coming());
        if let Some(day) = day.filter(|_| request.auto_play) {
            let when = crate::calendar::label(day, crate::calendar::today());
            let label = episode_label(&request.video_key);
            self.set_notice(
                format!("{label} isn't out until {when}. A copy shared before that may be a leak or a fake."),
                None,
            );
        }
    }

    /// The copy of `request`'s video on this computer, when it can start now and
    /// is in the language chosen. With none chosen any will do, one in the
    /// original language first. A version asked for by name is looked for.
    fn copy_here(&self, request: &StreamRequest) -> Option<crate::streams::Candidate> {
        if self.prefer_release.is_some() {
            return None;
        }
        let (title, key) = (&request.title.id, &request.video_key);
        let mut copies = self.local_candidates(title, key);
        if self.audio_asked(&request.title) {
            copies = self.in_chosen_audio(title, key, copies, false);
        }
        self.sort_by_audio(title, key, &mut copies);
        copies.into_iter().find(|copy| {
            let crate::streams::Source::Torrent {
                infohash: Some(hash),
                file_idx: Some(file),
                ..
            } = &copy.source
            else {
                return false;
            };
            self.loaded.get(hash).is_some_and(|loaded| {
                let video = loaded.videos.iter().find(|v| v.file_id == *file);
                let len = video.map_or(0, |v| v.len);
                let have = Engine::stats(&loaded.handle)
                    .file_progress
                    .get(*file)
                    .copied()
                    .unwrap_or(0);
                let opening = self.engine.contiguous_from(&loaded.handle, *file, 0);
                crate::planner::starts_from_here(len, have, opening)
            })
        })
    }

    /// Plays the copy on this computer: nothing is looked for.
    async fn play_copy(
        &mut self,
        request: StreamRequest,
        copy: crate::streams::Candidate,
    ) -> anyhow::Result<()> {
        tracing::info!(title = %request.title.name, video = %request.video_key, "playing the copy on this computer");
        self.play_pressed();
        if self.playing.is_some() || self.playing_direct.is_some() || self.playing_live.is_some() {
            self.stop_playing()?;
        }
        self.auto_play = None;
        self.streams.auto_play = false;
        self.last_error = None;
        self.begin_loading_state(&request);
        Box::pin(self.start_stream_race(request, vec![copy])).await
    }

    /// Carries on with the torrent the video was watched from on another device.
    /// The usual search runs alongside, for something else should it stall.
    async fn play_same(
        &mut self,
        request: StreamRequest,
        same: crate::streams::Candidate,
    ) -> anyhow::Result<()> {
        tracing::info!(title = %request.title.name, video = %request.video_key, "carrying on with the other device's copy");
        self.play_pressed();
        if self.playing.is_some() || self.playing_direct.is_some() || self.playing_live.is_some() {
            self.stop_playing()?;
        }
        self.auto_play = None;
        self.last_error = None;
        self.streams = StreamsView {
            title_id: request.title.id.clone(),
            video_key: request.video_key.clone(),
            loading: true,
            profile: self.library.profile_for(&request.title.id).name,
            ..StreamsView::default()
        };
        self.begin_loading_state(&request);
        if let Some(race) = self.loading_race.as_mut() {
            race.show_source(&same.title);
        }
        Box::pin(self.play_stream(request.clone(), same)).await?;
        self.search_streams(&request, false);
        Ok(())
    }

    /// Plays `request` from what is already known: a warmed-up source, or the
    /// streams `listed` on its page or found by the warm-up.
    async fn play_found(
        &mut self,
        request: &StreamRequest,
        listed: Option<Vec<crate::streams::Candidate>>,
    ) -> anyhow::Result<Found> {
        // Another video still playing would go on under the loading
        // screen, sound and all, and its frames would end it early.
        let other_playing = self.playing.is_some()
            || self.playing_live.is_some()
            || self
                .playing_direct
                .as_ref()
                .is_some_and(|(t, k)| *t != request.title.id || *k != request.video_key);
        if other_playing {
            self.stop_playing()?;
        }
        self.begin_loading_state(request);
        let mut found = listed.unwrap_or_default();
        match self.try_promote_prewarm(request).await? {
            Promoted::Playing => {
                self.auto_play = None;
                self.streams.auto_play = false;
                return Ok(Found::Started);
            }
            Promoted::Found(more) => found.extend(more),
            Promoted::Searching => return self.race_found(request, found, true).await,
            Promoted::Nothing => {}
        }
        self.race_found(request, found, false).await
    }

    /// Races `found` when one of them fits.
    async fn race_found(
        &mut self,
        request: &StreamRequest,
        found: Vec<crate::streams::Candidate>,
        warm: bool,
    ) -> anyhow::Result<Found> {
        let loading = self.streams.loading;
        self.show_found(found);
        if self.best_stream(request, false).is_none() {
            self.streams.loading = loading;
            self.drop_adopted();
            return Ok(Found::Nothing { warm });
        }
        self.streams.loading = self.streams_pending > 0 && loading;
        self.auto_play = None;
        self.streams.auto_play = false;
        self.last_error = None;
        tracing::info!(title = %request.title.name, video = %request.video_key, "racing streams already found");
        let ranked = self.streams.candidates.clone();
        Box::pin(self.start_stream_race(request.clone(), ranked)).await?;
        Ok(Found::Started)
    }

    /// Asks the add-ons and indexers for `request`'s video; `warm` when a
    /// warm-up's own search is still out and answers too.
    fn search_streams(&mut self, request: &StreamRequest, warm: bool) {
        let title = &request.title;
        let Search {
            target,
            addons,
            indexers,
        } = self.search_for(title, &request.video_key);
        // Add-ons usually answer in a second or two, indexers can take much
        // longer: asked apart, the add-ons' streams show (and play) first.
        tracing::info!(
            title = %title.name,
            video = %request.video_key,
            imdb = ?target.imdb_id,
            addons = addons.len(),
            indexers = indexers.len(),
            auto_play = request.auto_play,
            "finding streams"
        );
        let lookup = self.imdb_lookup(title, &target);
        self.streams_search += 1;
        let search = self.streams_search;
        let mut halves = vec![(Vec::new(), indexers, None)];
        if lookup.is_some() {
            halves.push((addons, Vec::new(), lookup));
        } else {
            halves.extend(
                addons
                    .into_iter()
                    .map(|addon| (vec![addon], Vec::new(), None)),
            );
        }
        self.streams_pending = halves.len() + usize::from(warm);
        self.warm_search = warm.then_some(search);
        for (addons, indexers, lookup) in halves {
            let (tx, mut target) = (self.catalog_tx.clone(), target.clone());
            let (title_id, key) = (title.id.clone(), request.video_key.clone());
            tokio::spawn(async move {
                let addons = match lookup {
                    Some(lookup) => lookup.run(&mut target).await,
                    None => addons,
                };
                let found = crate::streams::find(&target, addons, indexers).await;
                let reply = CatalogReply::Streams(title_id, key, search, found);
                let _closed_receiver_is_fine = tx.send(reply).await;
            });
        }
    }

    /// The streams on show for this video: those in so far while its search is
    /// still out, all of them while they are fresh.
    fn listed_streams(&self, title: &str, key: &str) -> Option<Vec<crate::streams::Candidate>> {
        let fresh = self.streams.loading
            || self
                .streams_at
                .is_some_and(|at| at.elapsed() < STREAMS_FRESH);
        (fresh && self.streams.title_id == title && self.streams.video_key == key)
            .then(|| self.streams.candidates.clone())
    }

    /// How to find the `IMDb` id add-ons need, when `target` lacks it and the
    /// title came from TMDB.
    pub(super) fn imdb_lookup(
        &self,
        title: &crate::library::Title,
        target: &crate::streams::Target,
    ) -> Option<ImdbLookup> {
        if target.imdb_id.is_some() || !self.addons.addons.iter().any(|a| a.enabled) {
            return None;
        }
        Some(ImdbLookup {
            key: crate::metadata::tmdb_key(&self.library.settings.tmdb_api_key)?,
            kind: match title.kind {
                crate::library::TitleKind::Movie => crate::metadata::Kind::Movie,
                crate::library::TitleKind::Series => crate::metadata::Kind::Tv,
            },
            tmdb_id: crate::discovery::tmdb_id_of(&title.id)?,
            installed: self.addons.addons.clone(),
        })
    }

    /// Torrents already in the library that hold this video.
    pub(super) fn local_candidates(
        &self,
        title_id: &str,
        video_key: &str,
    ) -> Vec<crate::streams::Candidate> {
        self.library
            .downloads
            .iter()
            .filter(|d| d.title_id == title_id)
            .filter_map(|d| {
                let file = d.file_for(video_key)?;
                (!d.deleted.contains(&file)).then(|| crate::streams::Candidate {
                    title: d.name.clone(),
                    detail: String::new(),
                    sources: vec!["My Library".to_owned()],
                    source: crate::streams::Source::Torrent {
                        infohash: Some(d.id.clone()),
                        link: d.source.clone(),
                        file_idx: Some(file),
                        trackers: Vec::new(),
                        season_pack: false,
                    },
                    quality: crate::streams::quality_of(&d.name),
                    size: None,
                    seeders: None,
                    local: true,
                    from_addon: false,
                    from_indexer: false,
                    binge_group: None,
                    rejected: None,
                    blocked: None,
                    why_won: None,
                })
            })
            .collect()
    }

    /// Sorts `candidates` for `video_key` of title `title_id` by the title's
    /// quality profile, deduplicating when `rules.dedupe` is enabled, with
    /// blocked releases last.
    pub(super) fn rank_streams(
        &self,
        title_id: &str,
        video_key: &str,
        candidates: &mut Vec<crate::streams::Candidate>,
    ) {
        let profile = self.library.profile_for(title_id);
        if profile.rules.dedupe {
            crate::streams::dedupe(candidates);
        }
        let runtime_secs = if video_key == crate::library::MOVIE_KEY {
            6600.0
        } else {
            2700.0
        };
        let link = self.link_rate_bps.map(|rate_bps| crate::streams::Link {
            rate_bps,
            runtime_secs,
        });
        crate::streams::rank_for_link(candidates, &profile, link);
        crate::streams::mark_blocked(candidates, |c| {
            self.library
                .blocked(title_id, video_key, &c.key())
                .map(|b| b.reason.clone())
        });
        self.sort_by_audio(title_id, video_key, candidates);
        // Releases whose swarm was slow go after the rest, still ahead of blocked.
        candidates.sort_by_key(|c| {
            (
                c.blocked.is_some(),
                self.library.demoted(title_id, video_key, &c.key()),
            )
        });
    }

    pub(super) async fn play_stream(
        &mut self,
        request: StreamRequest,
        candidate: crate::streams::Candidate,
    ) -> anyhow::Result<()> {
        if self.library.title(&request.title.id).is_none() {
            self.library.titles.push(crate::library::Title {
                added_at: now_secs(),
                ..request.title.clone()
            });
            self.dirty = true;
        }
        let title = self
            .library
            .title(&request.title.id)
            .cloned()
            .unwrap_or_else(|| request.title.clone());
        self.attempts += 1;
        self.watch_stream(&request, &candidate);
        let binge = crate::streams::binge_of(&candidate);
        let watched = candidate.clone();
        match candidate.source {
            crate::streams::Source::Http { url } => {
                let allow_local = self
                    .addons
                    .addons
                    .iter()
                    .any(|a| a.allow_local && candidate.sources.contains(&a.manifest.name));
                self.play_direct(&title, &request.video_key, &url, allow_local)
                    .await?;
                self.watch_direct(&request, &watched);
                Ok(())
            }
            crate::streams::Source::Torrent {
                infohash,
                link,
                file_idx,
                ..
            } => {
                let target = StreamTarget {
                    title,
                    video_key: request.video_key,
                    file_idx,
                    binge: Some(binge),
                    play: true,
                    grab: false,
                    attempt: self.attempts,
                    dropped: false,
                };
                self.streams.message = Some("Loading the torrent…".to_owned());
                self.fetch_torrent(infohash, link, target).await
            }
            // Played through TorBox in the race; never fetched directly.
            crate::streams::Source::Usenet { .. } => {
                self.streams.message =
                    Some("Usenet releases play through a TorBox account.".to_owned());
                Ok(())
            }
        }
    }

    /// Adds a stream's torrent, or uses the library's copy, and hands it to
    /// `finish_stream` once loaded.
    async fn fetch_torrent(
        &mut self,
        infohash: Option<String>,
        link: String,
        target: StreamTarget,
    ) -> anyhow::Result<()> {
        if let Some(hash) = infohash
            && let Some(download) = self.library.download(&hash)
        {
            let source = download.source.clone();
            if self.loaded.contains_key(&hash) {
                return self.finish_stream(&hash, &source, target).await;
            }
            self.stream_targets.insert(source, target);
            return Ok(());
        }
        if link.starts_with("magnet:") {
            self.add_stream_source(link, target);
        } else {
            let tx = self.catalog_tx.clone();
            let own = indexer::origins(&self.library.settings.indexers);
            tokio::spawn(async move {
                let resolved = indexer::resolve(&link, &own).await;
                let _closed_receiver_is_fine = tx
                    .send(CatalogReply::StreamLink(Box::new(target), resolved))
                    .await;
            });
        }
        Ok(())
    }

    /// While a single-episode stream plays, looks for the same release of the next
    /// episodes (as many as the look-ahead asks), to fetch them in the background.
    pub(super) fn binge_ahead(&mut self, show_id: &str, file_id: usize) {
        let (Some(download), Some(title)) = (
            self.library.download(show_id),
            self.library.title_of(show_id),
        ) else {
            return;
        };
        // The series' lock, else (from an older library) this download's own;
        // with neither, the best healthy release in the original language.
        let binge = title
            .binge
            .clone()
            .or_else(|| download.binge.clone())
            .unwrap_or_default();
        let current = download.video_key(file_id);
        let order: Vec<String> =
            crate::library::watch::watch_order(title, self.library.downloads_of(&title.id))
                .into_iter()
                .filter(|k| crate::library::parse_episode_key(k).is_some())
                .collect();
        let watched = title
            .progress
            .iter()
            .filter(|(_, p)| p.watched)
            .map(|(k, _)| k.clone())
            .collect();
        let held = self.held_keys(&title.id);
        let lookahead = self.lookahead_for(title);
        let title = title.clone();
        for key in crate::planner::binge_next(&order, &current, &watched, &held, lookahead) {
            let coming = crate::library::parse_episode_key(&key)
                .and_then(|(s, e)| title.metadata.as_ref()?.episode(s, e)?.coming());
            if coming.is_some() {
                tracing::info!(title = %title.name, episode = %key, "not out yet; not fetching it ahead");
                continue;
            }
            self.fetch_ahead(&title, key, Some(binge.clone()), false);
        }
    }

    /// The title on screen: playing, or starting to.
    pub(super) fn watching_title(&self) -> Option<String> {
        self.playing
            .as_ref()
            .or(self.pending_play.as_ref())
            .and_then(|(show, _)| self.library.title_of(show))
            .map(|t| t.id.clone())
            .or_else(|| {
                self.loading_race
                    .as_ref()
                    .map(|r| r.request.title.id.clone())
            })
    }

    /// Episodes of `title_id` downloaded, being looked for, or whose torrents are
    /// being added.
    pub(super) fn held_keys(&self, title_id: &str) -> std::collections::BTreeSet<String> {
        let mut held: std::collections::BTreeSet<String> = self
            .library
            .downloads_of(title_id)
            .flat_map(crate::library::Download::kept_videos)
            .map(|(_, key)| key)
            .collect();
        held.extend(
            self.binge_pending
                .iter()
                .filter(|(t, _)| t == title_id)
                .map(|(_, k)| k.clone()),
        );
        held.extend(
            self.stream_targets
                .values()
                .filter(|t| t.title.id == title_id)
                .map(|t| t.video_key.clone()),
        );
        held
    }

    /// How many episodes ahead the viewer wants of `title`: its own number, else
    /// that in Settings.
    pub(super) fn wanted_ahead(&self, title: &crate::library::Title) -> usize {
        let settings = &self.library.settings;
        title.lookahead.unwrap_or(if settings.prefetch_whole_show {
            usize::MAX
        } else {
            settings.lookahead
        })
    }

    /// How many episodes to fetch ahead for `title`, capped for background fetches.
    pub(super) fn lookahead_for(&self, title: &crate::library::Title) -> usize {
        self.wanted_ahead(title).min(MAX_BINGE_AHEAD)
    }

    /// Looks for streams of episode `key` to fetch in the background: the same
    /// release as `binge`, or for a `grab` the best stream when none is.
    pub(super) fn fetch_ahead(
        &mut self,
        title: &crate::library::Title,
        key: String,
        binge: Option<crate::planner::Binge>,
        grab: bool,
    ) {
        self.binge_pending.insert((title.id.clone(), key.clone()));
        let Search {
            target: search,
            addons,
            indexers,
        } = self.search_for(title, &key);
        let target = StreamTarget {
            title: title.clone(),
            video_key: key,
            file_idx: None,
            binge,
            play: false,
            grab,
            attempt: 0,
            dropped: false,
        };
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let found = crate::streams::find(&search, addons, indexers).await;
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::BingeStreams(Box::new(target), found))
                .await;
        });
    }

    /// Ranks `candidates` for an episode ahead, and leaves those that may play.
    fn keep_playable(
        &self,
        target: &StreamTarget,
        candidates: &mut Vec<crate::streams::Candidate>,
    ) {
        let (title, key) = (&target.title, &target.video_key);
        self.rank_streams(&title.id, key, candidates);
        candidates.retain(|c| c.rejected.is_none() && c.blocked.is_none());
        let ranked = std::mem::take(candidates);
        *candidates = self.ahead_in_audio(title, key, target.binge.as_ref(), ranked);
    }

    /// Streams came in for an episode ahead of a binge: fetches the one from the
    /// same release, if any.
    pub(super) async fn binge_found(
        &mut self,
        mut target: StreamTarget,
        found: crate::streams::Found,
    ) -> anyhow::Result<()> {
        let wanted = self
            .binge_pending
            .remove(&(target.title.id.clone(), target.video_key.clone()));
        // Not wanted: its title was removed while this was searched for.
        if !wanted || (target.binge.is_none() && !target.grab) {
            return Ok(());
        }
        // The viewer moved on to another title while this was searched for.
        if !target.grab
            && self
                .watching_title()
                .is_some_and(|id| id != target.title.id)
        {
            tracing::info!(title = %target.title.name, episode = %target.video_key, "switched titles; not fetching ahead");
            return Ok(());
        }
        let mut candidates: Vec<_> = crate::streams::merge(found.candidates)
            .into_iter()
            .filter(|c| {
                matches!(
                    c.source,
                    crate::streams::Source::Torrent {
                        season_pack: false,
                        ..
                    }
                )
            })
            .collect();
        self.keep_playable(&target, &mut candidates);
        let locks: Vec<crate::planner::Binge> =
            candidates.iter().map(crate::streams::binge_of).collect();
        let offers: Vec<crate::planner::Offer<'_>> = candidates
            .iter()
            .zip(&locks)
            .map(|(c, lock)| crate::planner::Offer {
                binge_group: c.binge_group.as_deref(),
                release_group: lock.release_group.as_deref(),
                quality: c.quality.as_deref(),
                languages: &lock.languages,
                codec: lock.codec.as_deref(),
                seeders: c.seeders,
            })
            .collect();
        let matched = target
            .binge
            .as_ref()
            .and_then(|binge| crate::planner::pick_binge(binge, &offers));
        // A followed episode takes the best stream when none continues the binge.
        let pick = matched
            .map(|(i, _)| i)
            .or_else(|| (target.grab && !candidates.is_empty()).then_some(0));
        let Some(pick) = pick else {
            tracing::info!(
                title = %target.title.name,
                episode = %target.video_key,
                "no stream in the same quality and language; not fetching it ahead"
            );
            return Ok(());
        };
        let candidate = candidates.swap_remove(pick);
        if matched.is_none() {
            target.binge = Some(crate::streams::binge_of(&candidate));
        }
        let crate::streams::Source::Torrent {
            infohash,
            link,
            file_idx,
            ..
        } = candidate.source
        else {
            return Ok(());
        };
        // Already in the library: the planner fetches it there.
        if infohash
            .as_deref()
            .is_some_and(|h| self.library.download(h).is_some())
        {
            return Ok(());
        }
        tracing::info!(
            title = %target.title.name,
            episode = %target.video_key,
            release = %candidate.title,
            matched = ?matched.map(|(_, how)| how),
            grab = target.grab,
            "fetching an episode ahead"
        );
        if target.grab {
            self.set_notice(
                format!(
                    "Fetching {} of {}.",
                    episode_label(&target.video_key),
                    target.title.name
                ),
                None,
            );
        }
        target.file_idx = file_idx;
        self.fetch_torrent(infohash, link, target).await
    }

    /// Adds a stream's torrent; once it loads, `register` hands it to
    /// `finish_stream`.
    /// Adds a stream's torrent once its link has been followed.
    pub(super) async fn stream_link(
        &mut self,
        target: StreamTarget,
        resolved: anyhow::Result<indexer::Resolved>,
    ) -> anyhow::Result<()> {
        if target.play && target.attempt != self.attempts {
            // Another stream was chosen (or took over) meanwhile.
            return Ok(());
        }
        if !target.play && self.library.title(&target.title.id).is_none() {
            // An episode ahead of a title removed meanwhile.
            return Ok(());
        }
        let source = match resolved {
            Ok(indexer::Resolved::Magnet(magnet)) => magnet,
            Ok(indexer::Resolved::Torrent(bytes)) => self.save_torrent(&bytes).await?,
            Err(e) if !target.play => {
                tracing::info!(episode = %target.video_key, error = format!("{e:#}"), "couldn't fetch the next episode ahead");
                return Ok(());
            }
            Err(e) => {
                self.streams.message = Some(format!(
                    "Couldn't load that stream: {}",
                    crate::plain::why(&e)
                ));
                return Ok(());
            }
        };
        self.add_stream_source(source, target);
        Ok(())
    }

    /// Adds one half of a stream search (add-ons, or indexers) to what's
    /// shown, with the library's own copies first. With Auto-Play, the best
    /// stream plays as soon as one fits, without waiting for the other half.
    pub(super) async fn streams_found(
        &mut self,
        title_id: &str,
        video_key: &str,
        search: u64,
        found: crate::streams::Found,
    ) -> anyhow::Result<()> {
        if search != self.streams_search
            || self.streams.title_id != title_id
            || self.streams.video_key != video_key
        {
            return Ok(());
        }
        self.streams_pending = self.streams_pending.saturating_sub(1);
        let done = self.streams_pending == 0;
        let mut candidates = std::mem::take(&mut self.streams.candidates);
        candidates.extend(self.local_candidates(title_id, video_key));
        // Usenet releases play only through TorBox.
        let torbox = self.torbox_token().is_some();
        candidates.extend(
            found
                .candidates
                .into_iter()
                .filter(|c| torbox || !matches!(c.source, crate::streams::Source::Usenet { .. })),
        );
        let mut candidates = crate::streams::merge(candidates);
        self.rank_streams(title_id, video_key, &mut candidates);
        self.streams.candidates = candidates;
        for failure in found.failures {
            if !self.streams.failures.contains(&failure) {
                self.streams.failures.push(failure);
            }
        }
        self.streams.loading = !done;
        if done {
            self.streams_at = Some(std::time::Instant::now());
            self.warm_debrid();
        }
        let wanted = self
            .auto_play
            .as_ref()
            .is_some_and(|r| r.title.id == title_id && r.video_key == video_key);
        if !wanted {
            return Ok(());
        }
        // Only once a stream fits: the other half of the search may bring one.
        let best = self
            .auto_play
            .as_ref()
            .and_then(|request| self.best_stream(request, done));
        let request = if best.is_some() {
            self.auto_play.take()
        } else {
            None
        };
        let (Some(best), Some(request)) = (best, request) else {
            if done {
                self.auto_play = None;
                self.streams.auto_play = false;
                let msg = format!(
                    "Nothing matches your “{}” quality settings. Pick a version yourself.",
                    self.streams.profile
                );
                self.streams.message = Some(msg.clone());
                if let Some(race) = self.loading_race.as_mut() {
                    race.phase = super::view::LoadingPhase::Failed(msg);
                }
            }
            return Ok(());
        };
        self.streams.auto_play = false;
        tracing::info!(title = %request.title.name, episode = %video_key, release = %best.title, "racing top streams");
        self.last_error = None;
        let ranked = self.streams.candidates.clone();
        Box::pin(self.start_stream_race(request, ranked)).await
    }

    pub(super) fn add_stream_source(&mut self, source: String, target: StreamTarget) {
        let known = self.show_for_source(&source).is_some();
        if !known {
            *self.add_totals.entry(target.title.id.clone()).or_default() += 1;
        }
        self.stream_targets.insert(source.clone(), target);
        if !known {
            self.adding.push(source.clone());
            self.spawn_add(source);
        }
    }

    /// Saves a downloaded `.torrent` in the data folder and returns its path.
    pub(super) async fn save_torrent(&self, bytes: &[u8]) -> anyhow::Result<String> {
        let id = fnv1a_64(bytes);
        tokio::fs::create_dir_all(&self.torrents_dir).await?;
        let path = self.torrents_dir.join(format!("search-{id:016x}.torrent"));
        tokio::fs::write(&path, bytes).await?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// Plays the stream's video from a loaded torrent: the file the source named,
    /// else the one whose name matches the episode, else the viewer picks it. The
    /// choice is remembered as the file's episode.
    pub(super) async fn finish_stream(
        &mut self,
        download_id: &str,
        source: &str,
        target: StreamTarget,
    ) -> anyhow::Result<()> {
        let Some(handle) = self.loaded.get(download_id).map(|l| l.handle.clone()) else {
            return Ok(());
        };
        let all = Engine::videos(&handle)?;
        let file = target
            .file_idx
            .filter(|f| all.iter().any(|v| v.file_id == *f))
            .or_else(|| {
                self.library
                    .download(download_id)
                    .and_then(|d| d.file_for(&target.video_key))
            });
        // An episode fetched ahead with one video is that episode.
        let file = file.or(match all.as_slice() {
            [only] if !target.play => Some(only.file_id),
            _ => None,
        });
        let Some(file) = file else {
            if !target.play {
                tracing::info!(episode = %target.video_key, "fetched ahead, but no file is that episode; removing it");
                return self.remove_show(download_id, true).await;
            }
            // Messy names: ask which file it is.
            self.streams.message = Some(format!(
                "Couldn't tell which file is {}; pick it.",
                episode_label(&target.video_key)
            ));
            let choice = FileChoice {
                source: source.to_owned(),
                name: handle.name().unwrap_or_else(|| download_id.to_owned()),
                preselected: Vec::new(),
                files: all
                    .iter()
                    .map(|v| ChoiceFile {
                        file_id: v.file_id,
                        path: v.path.clone(),
                        episode: v.number.map(|_| v.label()),
                        len: v.len,
                    })
                    .collect(),
            };
            self.choosing.retain(|(c, _)| c.source != source);
            self.choosing.push((choice, handle));
            self.stream_targets.insert(source.to_owned(), target);
            return Ok(());
        };
        // Streaming one episode of a pack keeps the pack's other episodes, so
        // the planner fetches the next ones from it.
        let keep = if target.play {
            crate::planner::kept_after_stream(&all, file)
        } else {
            std::collections::BTreeSet::from([file])
        };
        if target.play
            && let Some(binge) = target.binge.clone()
            && let Some(title) = self.library.title_mut(&target.title.id)
        {
            title.binge = Some(binge);
        }
        if let Some(download) = self.library.download_mut(download_id) {
            if download.video_key(file) != target.video_key {
                download.overrides.insert(file, target.video_key.clone());
            }
            if let Some(kept) = download.files.as_mut() {
                kept.extend(keep);
            }
            if target.binge.is_some() {
                download.binge.clone_from(&target.binge);
            }
            self.dirty = true;
        }
        // The kept videos may have changed.
        let kept = self
            .library
            .download(download_id)
            .and_then(|d| d.files.clone());
        if let Some(loaded) = self.loaded.get_mut(download_id) {
            loaded.videos = all
                .into_iter()
                .filter(|v| kept.as_ref().is_none_or(|k| k.contains(&v.file_id)))
                .collect();
        }
        if !target.play {
            self.apply_plan(download_id);
            return Ok(());
        }
        self.stream_loaded(target.attempt, download_id, file);
        self.streams.message = None;
        self.play(download_id, file).await
    }
}

pub(super) const fn fnv1a_64_pub(bytes: &[u8]) -> u64 {
    fnv1a_64(bytes)
}

/// Deterministic 64-bit FNV-1a hash so `.torrent` filenames remain stable across restarts.
const fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::fnv1a_64;

    #[test]
    fn fnv1a_64_is_deterministic() {
        assert_eq!(fnv1a_64(b"hello"), 0xa430_d846_80aa_bd0b);
        assert_ne!(fnv1a_64(b"hello"), fnv1a_64(b"world"));
    }
}
