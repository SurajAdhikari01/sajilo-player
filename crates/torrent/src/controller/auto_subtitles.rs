//! Finding and loading subtitles by themselves when a video has none in the
//! viewer's languages.

use crate::player::SubtitleChoice;
use crate::subtitles::{self, SubtitleHit, SubtitleQuery};

use super::{CatalogReply, Controller};

/// What a background search needs, gathered while the controller is borrowed.
struct Ask {
    api_key: String,
    query: SubtitleQuery,
    release: String,
    addons: Option<(
        crate::library::TitleKind,
        String,
        Vec<subtitles::AddonSource>,
    )>,
    local_addons: Vec<String>,
}

impl Controller {
    /// Names what is playing, so a late answer for another video is ignored.
    pub(super) fn playing_token(&self) -> Option<String> {
        match (&self.playing, &self.playing_direct) {
            (Some((show, file)), _) => Some(format!("{show}#{file}")),
            (None, Some((title, key))) => Some(format!("{title}#{key}")),
            (None, None) => None,
        }
    }

    /// Once a video's tracks are in: when it has no subtitles in a preferred
    /// language (and the viewer didn't turn them off for the title), looks for
    /// some, once per video per run.
    pub(super) fn fetch_missing_subtitles(&mut self) {
        let languages = self.library.settings.subtitle_languages.clone();
        if subtitles::has_wanted_track(&self.file.tracks, &languages)
            || self.bring_back_subtitles(None)
            || !self.library.settings.auto_subtitles
        {
            return;
        }
        self.look_for_subtitles(languages, "");
    }

    /// The TV can't use the subtitles inside the video: looks for separate
    /// ones in the same language, once per video per run. Loading them here
    /// picks them, and the TV follows.
    pub(super) fn fetch_subtitles_for_cast(&mut self, language: &str) {
        if language.is_empty() || self.bring_back_subtitles(Some(language)) {
            return;
        }
        if self.library.settings.auto_subtitles {
            self.look_for_subtitles(language.to_owned(), "tv:");
        }
    }

    /// Loads the subtitles this video had last time, without a word: nothing is
    /// new. False when there are none, or the viewer turned them off.
    fn bring_back_subtitles(&self, language: Option<&str>) -> bool {
        let off = self
            .playing_title_id()
            .and_then(|id| self.library.title(&id))
            .is_some_and(|t| matches!(t.tracks.subtitle, Some(SubtitleChoice::Off)));
        if off {
            return false;
        }
        let Some(token) = self.playing_token() else {
            return false;
        };
        let Some(path) = subtitles::kept(&self.subtitles_dir, &token, language) else {
            return false;
        };
        let loaded = self
            .player
            .as_ref()
            .is_some_and(|player| player.add_subtitle(&path.to_string_lossy()).is_ok());
        if loaded {
            tracing::info!(video = %token, "brought back this video's subtitles");
        }
        loaded
    }

    /// Keeps the subtitles just loaded for the next time this video is opened.
    /// A private session leaves nothing behind.
    pub(super) fn keep_subtitles(&self, path: &str, language: &str) {
        let Some(token) = self.playing_token().filter(|_| self.private.is_none()) else {
            return;
        };
        let path = std::path::Path::new(path);
        // A link that couldn't be saved is still one to ask for again.
        if path.is_file()
            && let Err(e) = subtitles::keep(&self.subtitles_dir, &token, language, path)
        {
            tracing::warn!(error = format!("{e:#}"), "keeping subtitles");
        }
    }

    /// `purpose` keeps apart why they are looked for.
    fn look_for_subtitles(&mut self, languages: String, purpose: &str) {
        let Some(token) = self.playing_token() else {
            return;
        };
        let once = format!("{purpose}{token}");
        if self.auto_subtitled.contains(&once) {
            return;
        }
        let Some(ask) = self.subtitle_ask(&languages) else {
            return;
        };
        self.auto_subtitled.insert(once);
        tracing::info!(video = %token, "no subtitles in a preferred language; looking for some");
        let (tx, dir) = (self.catalog_tx.clone(), self.subtitles_dir.clone());
        tokio::spawn(async move {
            let found = find_and_fetch(ask, &languages, &dir).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::AutoSubtitle(token, found)).await;
        });
    }

    /// Adds the `IMDb` id to a search for what plays now, so that it finds this
    /// film or series and not one with a similar name. A search for other words
    /// stays as typed.
    pub(super) fn know_what_plays(&self, query: &mut SubtitleQuery) {
        let playing = self
            .playing_title_id()
            .and_then(|id| self.library.title(&id));
        let Some(title) = playing.filter(|t| t.name == query.text.trim()) else {
            query.kind = None;
            return;
        };
        query.kind = Some(title.kind);
        query.imdb_id = title
            .imdb_id
            .clone()
            .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()));
    }

    /// Where and what to search for the playing video; `None` when the title's
    /// subtitles are off or there is nowhere to search.
    fn subtitle_ask(&self, languages: &str) -> Option<Ask> {
        let title_id = self.playing_title_id()?;
        let title = self.library.title(&title_id)?;
        if matches!(title.tracks.subtitle, Some(SubtitleChoice::Off)) {
            return None;
        }
        let (release, key) = match (&self.playing, &self.playing_direct) {
            (Some((download, file)), _) => {
                let d = self.library.download(download)?;
                let path = self
                    .loaded
                    .get(download)
                    .and_then(|l| l.videos.iter().find(|v| v.file_id == *file))
                    .map_or_else(|| d.name.clone(), |v| v.path.clone());
                (path, d.video_key(*file))
            }
            (None, Some((_, key))) => (title.name.clone(), key.clone()),
            (None, None) => return None,
        };
        let api_key = self
            .library
            .settings
            .opensubtitles_api_key
            .trim()
            .to_owned();
        let addons = self.playing_video().map(|(kind, video_id)| {
            let addons: Vec<subtitles::AddonSource> = self
                .addons
                .serving("subtitles", kind.stremio(), &video_id)
                .map(|a| subtitles::AddonSource {
                    name: a.manifest.name.clone(),
                    base: a.base(),
                    allow_local: a.allow_local,
                })
                .collect();
            (kind, video_id, addons)
        });
        if api_key.is_empty() && addons.as_ref().is_none_or(|(_, _, a)| a.is_empty()) {
            return None;
        }
        let episode = crate::library::parse_episode_key(&key);
        Some(Ask {
            api_key,
            query: SubtitleQuery {
                text: title.name.clone(),
                languages: languages.to_owned(),
                season: episode.map(|(s, _)| s),
                episode: episode.map(|(_, e)| e),
                imdb_id: title
                    .imdb_id
                    .clone()
                    .or_else(|| title.id.starts_with("tt").then(|| title.id.clone())),
                kind: Some(title.kind),
            },
            release,
            addons,
            local_addons: self
                .addons
                .addons
                .iter()
                .filter(|a| a.allow_local)
                .map(|a| a.manifest.name.clone())
                .collect(),
        })
    }

    /// Loads the subtitle found for the video `token` names, if it still plays.
    pub(super) fn auto_subtitle_found(
        &mut self,
        token: &str,
        found: anyhow::Result<Option<(String, SubtitleHit)>>,
    ) {
        if self.playing_token().as_deref() != Some(token) {
            return;
        }
        let (path, hit) = match found {
            Ok(Some(found)) => found,
            Ok(None) => {
                tracing::info!(video = %token, "no subtitles found in a preferred language");
                return;
            }
            Err(e) => {
                tracing::warn!(video = %token, error = format!("{e:#}"), "fetching subtitles");
                return;
            }
        };
        let Some(player) = &self.player else {
            return;
        };
        match player.add_subtitle(&path) {
            Ok(()) => {
                let language = if hit.language.is_empty() {
                    "Subtitles".to_owned()
                } else {
                    format!("{} subtitles", hit.language.to_uppercase())
                };
                self.keep_subtitles(&path, &hit.language);
                self.set_notice(format!("Added {language} from {}.", hit.source), None);
            }
            Err(e) => tracing::warn!(error = format!("{e:#}"), "loading fetched subtitles"),
        }
    }
}

/// Searches OpenSubtitles for exactly this title, or by its name when it has
/// nothing under the title's id.
pub(super) async fn search_by_id_then_words(
    api_key: &str,
    query: &SubtitleQuery,
) -> anyhow::Result<Vec<SubtitleHit>> {
    let hits = subtitles::search(api_key, query).await?;
    if !hits.is_empty() || query.imdb_id.is_none() {
        return Ok(hits);
    }
    let words = SubtitleQuery {
        imdb_id: None,
        ..query.clone()
    };
    subtitles::search(api_key, &words).await
}

/// Searches OpenSubtitles and add-ons, picks the best hit and fetches it: a saved
/// file's path, or an add-on's checked link.
async fn find_and_fetch(
    ask: Ask,
    languages: &str,
    dir: &std::path::Path,
) -> anyhow::Result<Option<(String, SubtitleHit)>> {
    let mut hits = Vec::new();
    if !ask.api_key.is_empty() {
        match subtitles::search(&ask.api_key, &ask.query).await {
            Ok(found) => hits.extend(found),
            Err(e) => tracing::warn!(error = format!("{e:#}"), "OpenSubtitles search"),
        }
    }
    if let Some((kind, video_id, addons)) = ask.addons.filter(|(_, _, a)| !a.is_empty()) {
        hits.extend(subtitles::from_addons(addons, kind.stremio(), &video_id, languages).await);
    }
    let Some(best) = subtitles::pick_best(&hits, &ask.release, languages).cloned() else {
        return Ok(None);
    };
    let path = match &best.url {
        Some(url) => {
            let parsed = reqwest::Url::parse(url)
                .map_err(|_| anyhow::anyhow!("the subtitle's link isn't valid"))?;
            crate::indexer::guard::check(&parsed, ask.local_addons.contains(&best.source))
                .await
                .map_err(|e| anyhow::anyhow!("won't open that subtitle: {e}"))?;
            // Saved, so it can be kept; else the player opens the link itself.
            subtitles::download_url(&best, dir)
                .await
                .map_or_else(|_| url.clone(), |path| path.to_string_lossy().into_owned())
        }
        None => subtitles::download(&ask.api_key, &best, dir)
            .await?
            .to_string_lossy()
            .into_owned(),
    };
    Ok(Some((path, best)))
}
