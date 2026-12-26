//! Anime mode in the controller (`D1`–`D4`): linking a show to `AniList`,
//! `AniSkip` times after `IntroDB`, list updates on `AniList` and
//! `MyAnimeList`, and sign-in to both.

use crate::anime::{AnimeAudio, AnimeLink, Cour, ListUpdate, MalAuth, anilist, aniskip, mal};
use crate::library::{MOVIE_KEY, Title, now_secs, parse_episode_key};
use crate::skipdb::Segments;

use super::view::AnimeView;
use super::{CatalogReply, Controller};

pub(super) enum AnimeReply {
    Linked(String, anyhow::Result<Vec<Cour>>),
    Skip(String, String, anyhow::Result<Segments>),
    MalSignedIn(anyhow::Result<MalAuth>),
    Recorded {
        provider: &'static str,
        result: anyhow::Result<ListUpdate>,
        refreshed: Option<MalAuth>,
    },
}

/// Episodes per regular season, from the title's TMDB episode list.
fn season_sizes(title: &Title) -> Vec<(u32, u32)> {
    let mut sizes: Vec<(u32, u32)> = Vec::new();
    for episode in title.metadata.iter().flat_map(|m| &m.episodes) {
        if episode.season == 0 {
            continue;
        }
        match sizes.iter_mut().find(|(s, _)| *s == episode.season) {
            Some((_, n)) => *n += 1,
            None => sizes.push((episode.season, 1)),
        }
    }
    sizes
}

/// For an anime, the names and episode numbers releases of `key` go by;
/// `None` for anything else.
pub(super) fn release_aliases(title: &Title, key: &str) -> Option<Vec<(String, u32)>> {
    if !title_is_anime(title) {
        return None;
    }
    let Some((season, episode)) = parse_episode_key(key) else {
        return Some(Vec::new());
    };
    let cours = title.anime.as_ref().map_or(&[][..], |l| &l.cours[..]);
    Some(crate::anime::release_numbering(
        &title.name,
        cours,
        &season_sizes(title),
        season,
        episode,
    ))
}

/// Which `AniList` entry and episode a video of `title` is.
fn cour_of(title: &Title, key: &str) -> Option<(Cour, u32)> {
    let cours = &title.anime.as_ref()?.cours;
    let (index, episode) = if key == MOVIE_KEY {
        (0, 1)
    } else {
        let (season, episode) = parse_episode_key(key)?;
        crate::anime::map_episode(cours, &season_sizes(title), season, episode)?
    };
    Some((cours.get(index)?.clone(), episode))
}

/// Whether `title` is anime.
pub(super) fn title_is_anime(title: &Title) -> bool {
    let meta = title.metadata.as_ref();
    crate::anime::is_anime(
        &title.id,
        meta.and_then(|m| m.original_language.as_deref()),
        meta.map_or(&[][..], |m| &m.genres[..]),
    )
}

impl Controller {
    pub(super) fn anime_view(&self) -> AnimeView {
        let settings = &self.library.settings;
        AnimeView {
            anilist_connected: settings
                .anilist
                .as_ref()
                .is_some_and(|a| !a.access_token.is_empty()),
            mal_connected: settings
                .mal
                .as_ref()
                .is_some_and(|m| !m.access_token.is_empty()),
            anilist_url: self.anilist_url.clone(),
            mal_url: self.mal_pending.as_ref().map(|(_, _, url)| url.clone()),
            status: self.anime_status.clone(),
            busy: self.anime_busy,
        }
    }

    fn anilist_client(&mut self) -> Option<anilist::Client> {
        if self.anilist_client.is_none() {
            match anilist::Client::new() {
                Ok(client) => self.anilist_client = Some(client),
                Err(e) => tracing::warn!(error = %e, "starting the AniList client"),
            }
        }
        self.anilist_client.clone()
    }

    /// Whether the playing title is anime.
    pub(super) fn playing_is_anime(&self) -> bool {
        self.playing_title_id()
            .and_then(|id| self.library.title(&id))
            .is_some_and(title_is_anime)
    }

    pub(super) fn start_anilist_auth(&mut self, override_id: &str) {
        let Some(cid) = anilist::client_id(override_id) else {
            self.anime_status = Some(
                "Add an AniList client id first (anilist.co/settings/developer, redirect URL \
                 https://anilist.co/api/v2/oauth/pin)."
                    .to_owned(),
            );
            return;
        };
        let auth = self.library.settings.anilist.get_or_insert_default();
        if !override_id.trim().is_empty() {
            override_id.trim().clone_into(&mut auth.client_id);
        }
        self.dirty = true;
        self.anilist_url = Some(anilist::authorize_url(&cid));
        self.anime_status =
            Some("Approve Sajilo on AniList, then paste the token here.".to_owned());
    }

    pub(super) fn finish_anilist_auth(&mut self, pasted: &str) {
        let Some(token) = anilist::token_from_paste(pasted) else {
            self.anime_status = Some("That doesn't look like an AniList token.".to_owned());
            return;
        };
        self.library
            .settings
            .anilist
            .get_or_insert_default()
            .access_token = token;
        self.anilist_url = None;
        self.anime_status = Some("Signed in to AniList.".to_owned());
        self.dirty = true;
    }

    pub(super) fn start_mal_auth(&mut self, override_id: &str) {
        let Some(cid) = mal::client_id(override_id) else {
            self.anime_status = Some(
                "Add a MyAnimeList client id first (myanimelist.net/apiconfig, app type \"other\")."
                    .to_owned(),
            );
            return;
        };
        match mal::start() {
            Ok(pending) => {
                let url = mal::authorize_url(&cid, &pending);
                self.mal_pending = Some((pending, cid, url));
                self.anime_status = Some(
                    "Approve Sajilo on MyAnimeList, then paste the address it sends you to."
                        .to_owned(),
                );
            }
            Err(e) => {
                self.anime_status =
                    Some(format!("Couldn't start sign-in: {}", crate::plain::why(&e)));
            }
        }
    }

    pub(super) fn finish_mal_auth(&mut self, pasted: &str) {
        let Some((pending, cid, _)) = self.mal_pending.clone() else {
            return;
        };
        let code = match mal::code_from_paste(pasted, &pending) {
            Ok(code) => code,
            Err(e) => {
                self.anime_status = Some(crate::plain::why(&e));
                return;
            }
        };
        self.anime_busy = true;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let result = mal::exchange(&cid, &code, &pending, now_secs()).await;
            let _ = tx
                .send(CatalogReply::Anime(AnimeReply::MalSignedIn(result)))
                .await;
        });
    }

    pub(super) fn disconnect_anime(&mut self, anilist: bool) {
        if anilist {
            self.library.settings.anilist = None;
            self.anilist_url = None;
        } else {
            self.library.settings.mal = None;
            self.mal_pending = None;
        }
        self.anime_status = None;
        self.dirty = true;
    }

    pub(super) fn set_anime_audio(&mut self, title_id: &str, audio: Option<AnimeAudio>) {
        if let Some(title) = self.library.title_mut(title_id) {
            title.anime_audio = audio;
            // The choice replaces a remembered audio track.
            if audio.is_some() {
                title.preferred_audio_lang = None;
            }
            self.dirty = true;
        }
    }

    /// Once an anime starts: looks up its `AniList` chain unless a recent one
    /// is stored or it is being looked up.
    pub(super) fn ensure_anime_link(&mut self) {
        if let Some(id) = self.playing_title_id() {
            self.ensure_anime_link_for(&id);
        }
    }

    /// Looks up the `AniList` chain of `title_id` unless a recent one is stored,
    /// it is being looked up, or the title isn't anime.
    pub(super) fn ensure_anime_link_for(&mut self, title_id: &str) {
        let Some(title) = self.library.title(title_id) else {
            return;
        };
        if !title_is_anime(title)
            || title.anime.as_ref().is_some_and(|l| l.fresh(now_secs()))
            || !self.anime_linking.insert(title.id.clone())
        {
            return;
        }
        let id = title.id.clone();
        let name = title
            .metadata
            .as_ref()
            .map_or_else(|| title.name.clone(), |m| m.title.clone());
        let year = title.metadata.as_ref().and_then(|m| m.year);
        let Some(client) = self.anilist_client() else {
            return;
        };
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let mut found = client.find_chain(&name, year).await;
            // The first-aired year can differ from TMDB's; try without it.
            if year.is_some() && found.as_ref().is_ok_and(Vec::is_empty) {
                found = client.find_chain(&name, None).await;
            }
            let _ = tx
                .send(CatalogReply::Anime(AnimeReply::Linked(id, found)))
                .await;
        });
    }

    /// Asks `AniSkip` for the playing anime episode when `IntroDB` gave no
    /// opening, once per episode per run.
    pub(super) fn fetch_aniskip(&mut self) {
        if !self.library.settings.skip_lookup {
            return;
        }
        let Some((title_id, key)) = self.playing_key() else {
            return;
        };
        let Some(title) = self.library.title(&title_id) else {
            return;
        };
        if title
            .skip_segments
            .get(&key)
            .is_some_and(|s| s.intro.is_some())
            || crate::player::marks(&self.file.chapters, self.file.duration)
                .intro
                .is_some()
        {
            return;
        }
        let Some((
            Cour {
                mal_id: Some(mal_id),
                ..
            },
            episode,
        )) = cour_of(title, &key)
        else {
            return;
        };
        if !self.aniskip_asked.insert((title_id.clone(), key.clone())) {
            return;
        }
        let length = self.file.duration;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let found = aniskip::fetch(mal_id, episode, length, now_secs()).await;
            let _ = tx
                .send(CatalogReply::Anime(AnimeReply::Skip(title_id, key, found)))
                .await;
        });
    }

    /// An episode of an anime was finished: moves the viewer's `AniList` and
    /// `MyAnimeList` entries forward. Never in a private session or a kids
    /// profile.
    pub(super) fn anime_record_finished(&mut self, title_id: &str, key: &str) {
        if self.private.is_some() || self.library.is_kids_profile() {
            return;
        }
        let Some((cour, episode)) = self
            .library
            .title(title_id)
            .filter(|t| title_is_anime(t))
            .and_then(|t| cour_of(t, key))
        else {
            return;
        };
        let settings = &self.library.settings;
        if let Some(token) = settings
            .anilist
            .as_ref()
            .map(|a| a.access_token.clone())
            .filter(|t| !t.is_empty())
            && let Some(client) = self.anilist_client()
        {
            let tx = self.catalog_tx.clone();
            tokio::spawn(async move {
                let result = client
                    .record_episode(&token, cour.anilist_id, episode)
                    .await;
                let _ = tx
                    .send(CatalogReply::Anime(AnimeReply::Recorded {
                        provider: "AniList",
                        result,
                        refreshed: None,
                    }))
                    .await;
            });
        }
        let mal_auth = self
            .library
            .settings
            .mal
            .clone()
            .filter(|m| !m.access_token.is_empty());
        if let (Some(auth), Some(mal_id)) = (mal_auth, cour.mal_id) {
            let cid = mal::client_id(&auth.client_id).unwrap_or_default();
            let tx = self.catalog_tx.clone();
            tokio::spawn(async move {
                let now = now_secs();
                let refreshed = if mal::needs_refresh(&auth, now) && !cid.is_empty() {
                    mal::refresh(&cid, &auth, now).await.ok()
                } else {
                    None
                };
                let token = refreshed
                    .as_ref()
                    .map_or(auth.access_token.as_str(), |r| r.access_token.as_str());
                let result = mal::record_episode(token, mal_id, episode).await;
                let _ = tx
                    .send(CatalogReply::Anime(AnimeReply::Recorded {
                        provider: "MyAnimeList",
                        result,
                        refreshed,
                    }))
                    .await;
            });
        }
    }

    pub(super) fn handle_anime_reply(&mut self, reply: AnimeReply) {
        match reply {
            AnimeReply::Linked(title_id, found) => {
                self.anime_linking.remove(&title_id);
                match found {
                    Ok(cours) => {
                        if let Some(title) = self.library.title_mut(&title_id) {
                            title.anime = Some(AnimeLink {
                                cours,
                                resolved_at: now_secs(),
                            });
                            self.dirty = true;
                        }
                        if self.playing_title_id().as_deref() == Some(title_id.as_str()) {
                            self.fetch_aniskip();
                        }
                    }
                    Err(e) => tracing::debug!(error = %e, "no AniList link"),
                }
            }
            AnimeReply::Skip(title_id, key, found) => match found {
                Ok(found) => self.merge_aniskip(&title_id, key, found),
                Err(e) => tracing::debug!(error = %e, "no skip times from AniSkip"),
            },
            AnimeReply::MalSignedIn(result) => {
                self.anime_busy = false;
                match result {
                    Ok(auth) => {
                        self.library.settings.mal = Some(auth);
                        self.mal_pending = None;
                        self.anime_status = Some("Signed in to MyAnimeList.".to_owned());
                        self.dirty = true;
                    }
                    Err(e) => {
                        self.anime_status = Some(format!(
                            "MyAnimeList sign-in failed: {}",
                            crate::plain::why(&e)
                        ));
                    }
                }
            }
            AnimeReply::Recorded {
                provider,
                result,
                refreshed,
            } => {
                if let Some(auth) = refreshed {
                    self.library.settings.mal = Some(auth);
                    self.dirty = true;
                }
                match result {
                    Ok(update) => tracing::info!(provider, ?update, "anime list updated"),
                    Err(e) => tracing::warn!(provider, error = %e, "updating the anime list"),
                }
            }
        }
    }

    /// Fills in what `IntroDB` didn't know, keeping its recap.
    fn merge_aniskip(&mut self, title_id: &str, key: String, found: Segments) {
        let Some(title) = self.library.title_mut(title_id) else {
            return;
        };
        let entry = title.skip_segments.entry(key).or_insert_with(|| Segments {
            fetched_at: found.fetched_at,
            ..Segments::default()
        });
        entry.intro = entry.intro.or(found.intro);
        entry.credits = entry.credits.or(found.credits);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::{EpisodeMeta, Metadata};

    fn episode(season: u32, episode: u32) -> EpisodeMeta {
        EpisodeMeta {
            season,
            episode,
            ..EpisodeMeta::default()
        }
    }

    #[test]
    fn maps_a_title_episode_to_its_cour() {
        let mut episodes = vec![episode(0, 1)];
        episodes.extend((1..=25).map(|e| episode(1, e)));
        let title = Title {
            id: "tmdb:tv:1".to_owned(),
            metadata: Some(Metadata {
                episodes,
                genres: vec!["Animation".to_owned()],
                original_language: Some("ja".to_owned()),
                ..Metadata::default()
            }),
            anime: Some(AnimeLink {
                cours: vec![
                    Cour {
                        anilist_id: 10,
                        mal_id: Some(100),
                        episodes: Some(12),
                        names: vec!["Show".to_owned()],
                    },
                    Cour {
                        anilist_id: 20,
                        mal_id: Some(200),
                        episodes: Some(13),
                        names: vec!["Show 2nd Season".to_owned()],
                    },
                ],
                resolved_at: 1,
            }),
            ..Title::default()
        };
        assert!(title_is_anime(&title));
        assert_eq!(season_sizes(&title), vec![(1, 25)]);
        let (cour, ep) = cour_of(&title, "1:14").unwrap_or_default();
        assert_eq!((cour.anilist_id, ep), (20, 2));
        let (cour, ep) = cour_of(&title, MOVIE_KEY).unwrap_or_default();
        assert_eq!((cour.anilist_id, ep), (10, 1));
        assert!(cour_of(&title, "f3").is_none());
    }
}
