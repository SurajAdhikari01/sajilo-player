//! Anime mode (`D1`–`D4`): `AniList` and `MyAnimeList` progress sync, `AniSkip`
//! intro and ending times, and the numbering that joins them to TMDB.
//!
//! TMDB numbers anime the way TV does (seasons of episodes), while `AniList`,
//! `MyAnimeList` and `AniSkip` keep one entry per cour or season, each counting
//! from episode 1. A title is linked once to its `AniList` chain (the first
//! entry and its sequels); an episode then maps to an entry and an episode in
//! it through its absolute number.
//!
//! Everything here is pure; the network lives in [`anilist`], [`mal`] and
//! [`aniskip`].

pub mod anilist;
pub mod aniskip;
pub mod mal;

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// One `AniList` entry in a show's chain: a season or cour.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cour {
    /// `AniList` media id.
    pub anilist_id: u64,
    /// `MyAnimeList` id, when `AniList` knows it (`AniSkip` needs it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mal_id: Option<u64>,
    /// Episodes in this entry; `None` while it is still airing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episodes: Option<u32>,
    /// Its romaji and English names, which anime releases are named after
    /// (`Sousou no Frieren 2nd Season - 03`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

/// A title's link to `AniList`, stored on the title once found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimeLink {
    /// The chain in airing order; empty when nothing matched.
    pub cours: Vec<Cour>,
    /// When it was looked up, in seconds since the Unix epoch.
    pub resolved_at: u64,
}

/// How long a link (or "no match") is trusted before asking again.
pub const LINK_FRESH_SECS: u64 = 14 * 24 * 60 * 60;

impl AnimeLink {
    /// Recent enough to use without asking again. A link stored before names
    /// were kept is looked up again, since searches need them.
    #[must_use]
    pub fn fresh(&self, now: u64) -> bool {
        now.saturating_sub(self.resolved_at) < LINK_FRESH_SECS
            && (self.cours.is_empty() || self.cours.iter().any(|c| !c.names.is_empty()))
    }
}

/// Original audio with subtitles, or a dub in the viewer's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimeAudio {
    /// Japanese audio, subtitles on.
    Sub,
    /// The viewer's audio language.
    Dub,
}

impl AnimeAudio {
    /// The audio language list for mpv: Japanese for Sub, otherwise
    /// `dub_languages` (the viewer's audio setting), falling back to English.
    #[must_use]
    pub fn audio_languages(self, dub_languages: &str) -> String {
        match self {
            Self::Sub => "ja,jpn".to_owned(),
            Self::Dub if dub_languages.trim().is_empty() => "en,eng".to_owned(),
            Self::Dub => dub_languages.trim().to_owned(),
        }
    }
}

/// Stored `AniList` sign-in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AniListAuth {
    /// Access token (implicit grant; valid for a year).
    pub access_token: String,
    /// Optional user-supplied client id override.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub client_id: String,
}

/// Stored `MyAnimeList` sign-in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MalAuth {
    /// OAuth access token.
    pub access_token: String,
    /// OAuth refresh token.
    pub refresh_token: String,
    /// When `access_token` expires, seconds since the Unix epoch.
    pub expires_at: u64,
    /// Optional user-supplied client id override.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub client_id: String,
}

/// Whether a title is anime: a Japanese animation from TMDB, or an id from an
/// anime catalog (`kitsu:`, `anilist:`, `mal:`).
#[must_use]
pub fn is_anime(id: &str, original_language: Option<&str>, genres: &[String]) -> bool {
    if ["kitsu:", "anilist:", "mal:"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
    {
        return true;
    }
    original_language == Some("ja") && genres.iter().any(|g| g == "Animation")
}

/// The absolute number of `(season, episode)`.
///
/// Counts every regular season before it. `season_sizes` is `(season, episode count)`; specials (season 0)
/// never count. `None` when a season before it has no known size.
#[must_use]
pub fn absolute_episode(season_sizes: &[(u32, u32)], season: u32, episode: u32) -> Option<u32> {
    if season == 0 || episode == 0 {
        return None;
    }
    let mut before = 0u32;
    for earlier in 1..season {
        let size = season_sizes
            .iter()
            .find(|(s, _)| *s == earlier)
            .map(|(_, n)| *n)?;
        before = before.checked_add(size)?;
    }
    before.checked_add(episode)
}

/// Which entry of the chain holds absolute episode `absolute`, and its episode
/// number there. An entry of unknown length (still airing) takes the rest.
#[must_use]
pub fn cour_episode(cours: &[Cour], absolute: u32) -> Option<(usize, u32)> {
    if absolute == 0 {
        return None;
    }
    let mut left = absolute;
    for (index, cour) in cours.iter().enumerate() {
        match cour.episodes {
            Some(size) if left > size => left -= size,
            Some(_) | None => return Some((index, left)),
        }
    }
    None
}

/// Maps a TMDB episode to `(entry, episode in it)`. Tries the season as its own
/// entry first when TMDB's seasons line up with the chain (season `n` is entry
/// `n` and fits in it), else counts absolutely.
#[must_use]
pub fn map_episode(
    cours: &[Cour],
    season_sizes: &[(u32, u32)],
    season: u32,
    episode: u32,
) -> Option<(usize, u32)> {
    let aligned = season_sizes.iter().filter(|(s, _)| *s > 0).count() == cours.len()
        && cours.iter().zip(1u32..).all(|(cour, s)| {
            let tmdb = season_sizes.iter().find(|(n, _)| *n == s).map(|(_, c)| *c);
            cour.episodes.is_none() || cour.episodes == tmdb
        });
    if aligned
        && let Some(index) = season.checked_sub(1).map(|i| i as usize)
        && index < cours.len()
    {
        return Some((index, episode));
    }
    cour_episode(cours, absolute_episode(season_sizes, season, episode)?)
}

/// The names and episode numbers anime releases of an episode go by (`D4`).
///
/// The TMDB name and the first entry's names come with the absolute number
/// (`Frieren - 31`), and the names of the entry holding it with the number
/// within that entry (`Sousou no Frieren 2nd Season - 03`). No duplicates.
#[must_use]
pub fn release_numbering(
    tmdb_name: &str,
    cours: &[Cour],
    season_sizes: &[(u32, u32)],
    season: u32,
    episode: u32,
) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    let mut push = |name: &str, number: u32| {
        let name = name.trim();
        if !name.is_empty()
            && !out
                .iter()
                .any(|(n, e)| *e == number && n.eq_ignore_ascii_case(name))
        {
            out.push((name.to_owned(), number));
        }
    };
    if let Some(absolute) = absolute_episode(season_sizes, season, episode) {
        push(tmdb_name, absolute);
        for name in cours.first().iter().flat_map(|c| &c.names) {
            push(name, absolute);
        }
    }
    if let Some((index, number)) = map_episode(cours, season_sizes, season, episode) {
        for name in cours.get(index).iter().flat_map(|c| &c.names) {
            push(name, number);
        }
    }
    out
}

/// What a tracker should do after an episode is finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListUpdate {
    /// Nothing: the list is already at or past this episode.
    Skip,
    /// Set progress to this episode and mark watching.
    Watching(u32),
    /// Set progress to the last episode and mark completed.
    Completed(u32),
}

/// Decides a list update: progress only moves forward (a rewatch of an early
/// episode never lowers it), and the last episode completes the entry.
#[must_use]
pub const fn list_update(remote_progress: u32, watched: u32, total: Option<u32>) -> ListUpdate {
    if watched <= remote_progress {
        return ListUpdate::Skip;
    }
    match total {
        Some(total) if watched >= total => ListUpdate::Completed(total),
        _ => ListUpdate::Watching(watched),
    }
}

/// A sliding-window limit on requests: at most `max` in any `window_secs`.
///
/// `AniList` allows 30 a minute (90 normally, lowered while degraded); Sajilo
/// keeps to 25 so a burst never trips it.
#[derive(Debug, Clone)]
pub struct RateLimiter {
    max: usize,
    window_secs: f64,
    sent: VecDeque<f64>,
}

/// The `AniList` budget Sajilo keeps to, per minute.
pub const ANILIST_PER_MINUTE: usize = 25;

impl RateLimiter {
    /// A limiter for `max` requests per `window_secs`.
    #[must_use]
    pub const fn new(max: usize, window_secs: f64) -> Self {
        Self {
            max,
            window_secs,
            sent: VecDeque::new(),
        }
    }

    /// Claims a slot at time `now` (seconds). `None` when one is free (and it
    /// is taken); otherwise the seconds to wait before asking again.
    pub fn try_acquire(&mut self, now: f64) -> Option<f64> {
        while self
            .sent
            .front()
            .is_some_and(|&t| now - t >= self.window_secs)
        {
            self.sent.pop_front();
        }
        if self.sent.len() < self.max {
            self.sent.push_back(now);
            return None;
        }
        self.sent
            .front()
            .map(|&oldest| (oldest + self.window_secs - now).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cour(id: u64, episodes: Option<u32>) -> Cour {
        Cour {
            anilist_id: id,
            mal_id: Some(id + 1000),
            episodes,
            names: vec![format!("Show {id}")],
        }
    }

    #[test]
    fn recognises_anime() {
        let animation = vec!["Animation".to_owned(), "Action".to_owned()];
        assert!(is_anime("tmdb:tv:1", Some("ja"), &animation));
        assert!(!is_anime("tmdb:tv:1", Some("en"), &animation));
        assert!(!is_anime("tmdb:tv:1", Some("ja"), &["Drama".to_owned()]));
        assert!(is_anime("kitsu:42", None, &[]));
    }

    #[test]
    fn counts_absolute_episodes_without_specials() {
        let sizes = [(0, 5), (1, 12), (2, 13), (3, 24)];
        assert_eq!(absolute_episode(&sizes, 1, 1), Some(1));
        assert_eq!(absolute_episode(&sizes, 2, 1), Some(13));
        assert_eq!(absolute_episode(&sizes, 3, 4), Some(29));
        assert_eq!(absolute_episode(&sizes, 0, 1), None);
        assert_eq!(absolute_episode(&[(1, 12)], 3, 1), None);
    }

    #[test]
    fn finds_the_cour_of_an_absolute_episode() {
        let cours = [cour(1, Some(12)), cour(2, Some(13)), cour(3, None)];
        assert_eq!(cour_episode(&cours, 1), Some((0, 1)));
        assert_eq!(cour_episode(&cours, 12), Some((0, 12)));
        assert_eq!(cour_episode(&cours, 13), Some((1, 1)));
        assert_eq!(cour_episode(&cours, 26), Some((2, 1)));
        assert_eq!(cour_episode(&cours, 99), Some((2, 74)));
        let finished = [cour(1, Some(12))];
        assert_eq!(cour_episode(&finished, 13), None);
        assert_eq!(cour_episode(&finished, 0), None);
    }

    #[test]
    fn maps_one_long_tmdb_season_onto_split_cours() {
        // TMDB: one season of 25; AniList: two cours of 12 and 13.
        let cours = [cour(1, Some(12)), cour(2, Some(13))];
        assert_eq!(map_episode(&cours, &[(1, 25)], 1, 20), Some((1, 8)));
    }

    #[test]
    fn maps_aligned_seasons_directly() {
        let cours = [cour(1, Some(12)), cour(2, Some(13))];
        let sizes = [(1, 12), (2, 13)];
        assert_eq!(map_episode(&cours, &sizes, 2, 5), Some((1, 5)));
    }

    #[test]
    fn maps_split_tmdb_seasons_onto_one_long_entry() {
        // TMDB: two seasons of 12; AniList: one entry of 24.
        let cours = [cour(1, Some(24))];
        assert_eq!(
            map_episode(&cours, &[(1, 12), (2, 12)], 2, 3),
            Some((0, 15))
        );
    }

    #[test]
    fn list_progress_only_moves_forward() {
        assert_eq!(list_update(5, 3, Some(12)), ListUpdate::Skip);
        assert_eq!(list_update(5, 5, Some(12)), ListUpdate::Skip);
        assert_eq!(list_update(5, 6, Some(12)), ListUpdate::Watching(6));
        assert_eq!(list_update(11, 12, Some(12)), ListUpdate::Completed(12));
        assert_eq!(list_update(0, 40, None), ListUpdate::Watching(40));
    }

    #[test]
    fn rate_limiter_keeps_to_its_window() {
        let mut limiter = RateLimiter::new(ANILIST_PER_MINUTE, 60.0);
        for i in 0..ANILIST_PER_MINUTE {
            #[expect(clippy::cast_precision_loss, reason = "small test counts")]
            let at = i as f64;
            assert_eq!(limiter.try_acquire(at), None);
        }
        let wait = limiter.try_acquire(30.0).unwrap_or_default();
        assert!((wait - 30.0).abs() < 1e-9);
        assert_eq!(limiter.try_acquire(60.0), None);
    }

    #[test]
    fn sub_and_dub_pick_audio() {
        assert_eq!(AnimeAudio::Sub.audio_languages("en"), "ja,jpn");
        assert_eq!(AnimeAudio::Dub.audio_languages("es,spa"), "es,spa");
        assert_eq!(AnimeAudio::Dub.audio_languages(""), "en,eng");
    }

    #[test]
    fn links_round_trip_and_default() {
        let link = AnimeLink {
            cours: vec![cour(1, Some(12))],
            resolved_at: 5,
        };
        let json = serde_json::to_string(&link).unwrap_or_default();
        let back: AnimeLink = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back, link);
        let empty: AnimeLink = serde_json::from_str("{}").unwrap_or_default();
        assert_eq!(empty.cours.len(), 0);
        assert!(!empty.fresh(LINK_FRESH_SECS + 1));
    }
    #[test]
    fn numbers_releases_by_absolute_and_entry_episode() {
        let cours = [cour(1, Some(28)), cour(2, Some(12))];
        let sizes = [(1, 28), (2, 12)];
        assert_eq!(
            release_numbering("Frieren", &cours, &sizes, 2, 3),
            [
                ("Frieren".to_owned(), 31),
                ("Show 1".to_owned(), 31),
                ("Show 2".to_owned(), 3),
            ]
        );
        assert_eq!(
            release_numbering("Frieren", &cours, &sizes, 1, 5),
            [("Frieren".to_owned(), 5), ("Show 1".to_owned(), 5)],
            "the first entry's names appear once"
        );
        assert_eq!(
            release_numbering("Frieren", &[], &[], 1, 5),
            [("Frieren".to_owned(), 5)],
            "without a link, the TMDB name counts from the start"
        );
        assert!(
            release_numbering("Show", &[], &[(1, 12)], 3, 1).is_empty(),
            "a season of unknown size before it leaves no number"
        );
    }
}
