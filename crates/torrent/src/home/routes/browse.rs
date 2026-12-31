//! Finding something new, for profiles allowed to: Discover's rows, search,
//! a title's page with every episode, and asking the computer to get one.
//!
//! The computer gets an episode the way it gets the next one of a binge: it
//! picks the best stream by itself and adds it to the library, and the
//! episode then plays like any other.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::{Auth, From, HomeReport, HomeShared, Shared, error, json, no_store, signed_out};
use crate::discovery::TitleCard;
use crate::home::Who;
use crate::home::media::{ItemProgress, MediaItem};
use crate::library::{Title, TitleKind, now_secs};

/// Discover's rows are asked for again after this long.
const ROWS_FOR: u64 = 30 * 60;

/// Titles kept from searches and pages, at most.
const KEPT_TITLES: usize = 200;

/// A wanted episode not found by then is reported as not found.
pub const FIND_GRACE: u64 = 10;

/// What the computer searches with, from its settings.
#[derive(Debug, Clone, Default)]
pub struct Finder {
    /// TMDB's key, if any.
    pub tmdb_key: Option<String>,
    /// Enabled add-ons.
    pub addons: Vec<crate::discovery::Addon>,
    /// Where subtitles found online are saved.
    pub subtitles_dir: Option<std::path::PathBuf>,
    /// OpenSubtitles' key, if any.
    pub subtitles_key: String,
    /// `SubDL`'s key, if any.
    pub subdl_key: String,
    /// The languages subtitles are wanted in, such as `en,ne`.
    pub subtitle_languages: String,
    /// Openings may be looked up online, to offer skipping them.
    pub skip_lookup: bool,
}

/// An episode a device asked the computer to get.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    /// Looking for a stream, or adding it, since then (Unix seconds).
    Finding(u64),
    /// No stream was found.
    Failed,
}

/// Someone asked for an episode: the controller adds the title and gets it.
#[derive(Debug, Clone, PartialEq)]
pub struct Getting {
    /// Who asked.
    pub who: Who,
    /// The title, with its details.
    pub title: Title,
    /// The episode's key (`1:2`, or `movie`).
    pub video_key: String,
}

/// Cached lookups, so a phone flicking between pages doesn't wait.
#[derive(Debug, Default)]
pub struct Found {
    /// Discover's rows, by "for a Kids profile", with when they came.
    rows: HashMap<bool, (u64, serde_json::Value)>,
    /// Titles seen in rows, searches and pages, by id.
    titles: HashMap<String, (u64, Title)>,
}

impl Found {
    fn keep(&mut self, title: Title, now: u64) {
        if self.titles.len() >= KEPT_TITLES {
            let oldest = self
                .titles
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(id, _)| id.clone());
            if let Some(id) = oldest {
                self.titles.remove(&id);
            }
        }
        self.titles.insert(title.id.clone(), (now, title));
    }

    /// Keeps a card's title, unless a fuller copy is already kept.
    fn keep_card(&mut self, card: &TitleCard, now: u64) {
        if !self.titles.contains_key(&card.id) {
            self.keep(card.to_title(), now);
        }
    }
}

impl Auth {
    /// May find and get new titles: a profile (not a guest) allowed to,
    /// that may see the whole library.
    pub(super) const fn can_browse(&self) -> bool {
        self.browse && self.access.is_everything() && matches!(self.who, Who::Profile(_))
    }
}

/// A card as the web app shows it.
fn card(c: &TitleCard) -> serde_json::Value {
    serde_json::json!({
        "id": c.id,
        "kind": c.kind.stremio(),
        "name": c.name,
        "year": c.year,
        "poster": c.poster,
        "overview": c.overview,
        "rating": c.rating.map(|r| f32::from(r) / 10.0),
    })
}

/// A title of the library as such a card.
pub(super) fn title_card(title: &Title) -> serde_json::Value {
    let meta = title.metadata.as_ref();
    serde_json::json!({
        "id": title.id,
        "kind": title.kind.stremio(),
        "name": title.name,
        "year": meta.and_then(|m| m.year),
        "poster": meta.and_then(|m| m.poster_url.as_deref()),
        "rating": meta.and_then(|m| m.rating),
    })
}

fn not_allowed() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "This profile can only watch what's already on the computer.",
    )
}

#[expect(
    clippy::result_large_err,
    reason = "the error is the response the handler sends"
)]
fn browsing(
    s: &HomeShared,
    headers: &HeaderMap,
    from: std::net::SocketAddr,
) -> Result<Auth, Response> {
    let auth = s.auth(headers, from).ok_or_else(signed_out)?;
    if auth.can_browse() {
        Ok(auth)
    } else {
        Err(not_allowed())
    }
}

pub(super) async fn discover(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    headers: HeaderMap,
) -> Response {
    let auth = match browsing(&s, &headers, from) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let now = now_secs();
    let cached = s.found.lock().ok().and_then(|f| {
        f.rows
            .get(&auth.kids)
            .filter(|(at, _)| now.saturating_sub(*at) < ROWS_FOR)
            .map(|(_, rows)| rows.clone())
    });
    if let Some(rows) = cached {
        return no_store(json(&rows));
    }
    let finder = s.finder.read().map(|f| f.clone()).unwrap_or_default();
    let rows = match finder.tmdb_key {
        Some(key) => crate::discovery::tmdb_shelves(key, auth.kids)
            .await
            .unwrap_or_default(),
        None => crate::discovery::shelves(finder.addons).await,
    };
    let body = serde_json::json!({
        "rows": rows.iter().map(|(heading, cards)| serde_json::json!({
            "heading": heading,
            "cards": cards.iter().map(card).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    if let Ok(mut found) = s.found.lock() {
        for c in rows.iter().flat_map(|(_, cards)| cards) {
            found.keep_card(c, now);
        }
        if !rows.is_empty() {
            found.rows.insert(auth.kids, (now, body.clone()));
        }
    }
    no_store(json(&body))
}

#[derive(Deserialize)]
pub(super) struct SearchQuery {
    #[serde(default)]
    q: String,
}

pub(super) async fn search(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Query(query): Query<SearchQuery>,
    headers: HeaderMap,
) -> Response {
    let auth = match browsing(&s, &headers, from) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let q = query.q.trim();
    if q.is_empty() || q.len() > 200 {
        return json(&serde_json::json!({ "results": [] }));
    }
    let finder = s.finder.read().map(|f| f.clone()).unwrap_or_default();
    let found = crate::discovery::search(finder.tmdb_key, finder.addons, q, auth.kids).await;
    let now = now_secs();
    if let Ok(mut kept) = s.found.lock() {
        for c in &found.results {
            kept.keep_card(c, now);
        }
    }
    no_store(json(&serde_json::json!({
        "results": found.results.iter().map(card).collect::<Vec<_>>(),
    })))
}

/// Title `id` with its details: kept from earlier, else looked up from what
/// a row, a search or the library said about it.
pub(super) async fn title_for(s: &HomeShared, id: &str) -> Option<Title> {
    let now = now_secs();
    let saved = s.library_title(id);
    if let Some(title) = &saved
        && title
            .metadata
            .as_ref()
            .is_some_and(|m| !m.episodes.is_empty() || title.kind == TitleKind::Movie)
    {
        return saved;
    }
    let kept = s.found.lock().ok().and_then(|f| f.titles.get(id).cloned());
    if let Some((at, title)) = &kept
        && now.saturating_sub(*at) < ROWS_FOR
        && title
            .metadata
            .as_ref()
            .is_some_and(|m| !m.episodes.is_empty() || title.kind == TitleKind::Movie)
    {
        return Some(title.clone());
    }
    let base = saved.or_else(|| kept.map(|(_, t)| t))?;
    let finder = s.finder.read().map(|f| f.clone()).unwrap_or_default();
    let full = crate::discovery::details(base.clone(), finder.tmdb_key, finder.addons)
        .await
        .unwrap_or(base);
    if let Ok(mut found) = s.found.lock() {
        found.keep(full.clone(), now);
    }
    Some(full)
}

/// One episode on a title's page.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
struct EpisodeRow {
    key: String,
    season: Option<u32>,
    number: Option<u32>,
    name: String,
    still: Option<String>,
    aired: Option<String>,
    overview: String,
    runtime: Option<u32>,
    /// Coming out later: nothing to get yet.
    upcoming: bool,
    /// The video to play, when the computer has it.
    item: Option<String>,
    progress: Option<ItemProgress>,
    /// "finding" or "failed", when asked for.
    want: Option<&'static str>,
}

/// What a title's page shows: its details, and each episode with whether
/// the computer has it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
struct TitlePage {
    id: String,
    kind: &'static str,
    name: String,
    year: Option<u16>,
    overview: String,
    poster: Option<String>,
    backdrop: Option<String>,
    rating: Option<f32>,
    genres: Vec<String>,
    certification: Option<String>,
    in_library: bool,
    /// For a Kids profile, a title not meant for children.
    blocked: bool,
    episodes: Vec<EpisodeRow>,
}

/// The page for `title`, given the computer's videos of it (`items`), the
/// viewer's place in them, what they asked for, and today (days since 1970)
/// and now (Unix seconds).
fn title_page(
    title: &Title,
    items: &[&MediaItem],
    progress: &HashMap<String, ItemProgress>,
    wants: &HashMap<String, Want>,
    clock: (i64, u64),
) -> TitlePage {
    let (today, now) = clock;
    let meta = title.metadata.as_ref();
    let want = |key: &str| {
        wants.get(key).map(|w| match w {
            Want::Finding(_) => "finding",
            Want::Failed => "failed",
        })
    };
    let item_for = |key: &str| items.iter().find(|i| i.video_key == key);
    let mut episodes = Vec::new();
    if title.kind == TitleKind::Movie {
        let item = item_for(crate::library::MOVIE_KEY).or_else(|| items.first());
        episodes.push(EpisodeRow {
            key: crate::library::MOVIE_KEY.to_owned(),
            season: None,
            number: None,
            name: title.name.clone(),
            still: None,
            aired: None,
            overview: String::new(),
            runtime: None,
            upcoming: false,
            item: item.map(|i| i.key.clone()),
            progress: item.and_then(|i| progress.get(&i.key).copied()),
            want: want(crate::library::MOVIE_KEY),
        });
    } else {
        let mut listed: Vec<_> = meta
            .map(|m| m.episodes.iter().collect())
            .unwrap_or_default();
        listed.sort_by_key(|e| (e.season == 0, e.season, e.episode));
        for e in listed {
            let key = crate::library::episode_key(e.season, e.episode);
            let item = item_for(&key);
            let upcoming = item.is_none()
                && (e
                    .airstamp
                    .is_some_and(|t| t > i64::try_from(now).unwrap_or(i64::MAX))
                    || e.aired
                        .as_deref()
                        .and_then(crate::calendar::day_of)
                        .is_none_or(|day| day > today));
            episodes.push(EpisodeRow {
                key: key.clone(),
                season: Some(e.season),
                number: Some(e.episode),
                name: e.name.clone(),
                still: e.still_url.clone(),
                aired: e.aired.clone(),
                overview: e.overview.clone(),
                runtime: e.runtime,
                upcoming,
                item: item.map(|i| i.key.clone()),
                progress: item.and_then(|i| progress.get(&i.key).copied()),
                want: want(&key),
            });
        }
        // Videos the details don't list (extras, or no details at all).
        for item in items {
            if episodes
                .iter()
                .any(|e| e.item.as_deref() == Some(item.key.as_str()))
            {
                continue;
            }
            episodes.push(EpisodeRow {
                key: item.video_key.clone(),
                season: item.season,
                number: item.number,
                name: item.episode.clone(),
                still: None,
                aired: None,
                overview: String::new(),
                runtime: None,
                upcoming: false,
                item: Some(item.key.clone()),
                progress: progress.get(&item.key).copied(),
                want: None,
            });
        }
    }
    TitlePage {
        id: title.id.clone(),
        kind: title.kind.stremio(),
        name: title.name.clone(),
        year: meta.and_then(|m| m.year),
        overview: meta.map(|m| m.overview.clone()).unwrap_or_default(),
        poster: meta.and_then(|m| m.poster_url.clone()),
        backdrop: meta.and_then(|m| m.backdrop_url.clone()),
        rating: meta.and_then(|m| m.rating),
        genres: meta.map(|m| m.genres.clone()).unwrap_or_default(),
        certification: meta.and_then(|m| m.certification.clone()),
        in_library: !items.is_empty(),
        blocked: false,
        episodes,
    }
}

pub(super) async fn title(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let auth = match browsing(&s, &headers, from) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let Some(title) = title_for(&s, &id).await else {
        return error(StatusCode::NOT_FOUND, "Couldn't find that title.");
    };
    let progress = s.progress_of(&auth);
    let wants: HashMap<String, Want> = s
        .wants
        .lock()
        .map(|w| {
            w.iter()
                .filter(|((t, _), _)| *t == id)
                .map(|((_, k), w)| (k.clone(), *w))
                .collect()
        })
        .unwrap_or_default();
    let Ok(catalog) = s.catalog.read() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let items: Vec<&MediaItem> = catalog.items.iter().filter(|i| i.title_id == id).collect();
    let mut page = title_page(
        &title,
        &items,
        &progress,
        &wants,
        (crate::calendar::today(), now_secs()),
    );
    drop(catalog);
    page.blocked = auth.kids && !kids_allowed(&title);
    no_store(json(&page))
}

pub(super) fn kids_allowed(title: &Title) -> bool {
    title
        .metadata
        .as_ref()
        .is_some_and(|m| crate::metadata::kids_allowed(m.certification.as_deref(), &m.genres))
}

#[derive(Deserialize)]
struct GetBody {
    id: String,
    key: String,
}

pub(super) async fn get_episode(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let auth = match browsing(&s, &headers, from) {
        Ok(auth) => auth,
        Err(response) => return response,
    };
    let Ok(asked) = serde_json::from_slice::<GetBody>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let movie = asked.key == crate::library::MOVIE_KEY;
    if !movie && crate::library::parse_episode_key(&asked.key).is_none() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(title) = title_for(&s, &asked.id).await else {
        return error(StatusCode::NOT_FOUND, "Couldn't find that title.");
    };
    if auth.kids && !kids_allowed(&title) {
        return error(StatusCode::FORBIDDEN, "That isn't for a Kids profile.");
    }
    if let Ok(mut wants) = s.wants.lock() {
        wants.insert(
            (asked.id.clone(), asked.key.clone()),
            Want::Finding(now_secs()),
        );
    }
    let _closed = s.reports.send(HomeReport::Get(Box::new(Getting {
        who: auth.who,
        title,
        video_key: asked.key,
    })));
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
pub(super) struct WantQuery {
    id: String,
    key: String,
}

/// How an asked-for episode is coming along.
pub(super) async fn want(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Query(query): Query<WantQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = browsing(&s, &headers, from) {
        return response;
    }
    let ready = s.catalog.read().ok().and_then(|c| {
        c.items
            .iter()
            .find(|i| {
                i.title_id == query.id
                    && (i.video_key == query.key
                        || (query.key == crate::library::MOVIE_KEY && i.episode.is_empty()))
            })
            .map(|i| i.key.clone())
    });
    let body = ready.map_or_else(
        || {
            let state = s
                .wants
                .lock()
                .ok()
                .and_then(|w| w.get(&(query.id.clone(), query.key.clone())).copied());
            serde_json::json!({ "state": match state {
            Some(Want::Finding(_)) => "finding",
            Some(Want::Failed) => "failed",
            None => "none",
        } })
        },
        |item| serde_json::json!({ "state": "ready", "item": item }),
    );
    no_store(json(&body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::{EpisodeMeta, Metadata};

    fn show() -> Title {
        Title {
            id: "tt1".to_owned(),
            kind: TitleKind::Series,
            name: "Show".to_owned(),
            metadata: Some(Metadata {
                episodes: vec![
                    EpisodeMeta {
                        season: 1,
                        episode: 2,
                        aired: Some("2020-01-08".to_owned()),
                        ..EpisodeMeta::default()
                    },
                    EpisodeMeta {
                        season: 0,
                        episode: 1,
                        aired: Some("2019-12-01".to_owned()),
                        ..EpisodeMeta::default()
                    },
                    EpisodeMeta {
                        season: 1,
                        episode: 1,
                        aired: Some("2020-01-01".to_owned()),
                        ..EpisodeMeta::default()
                    },
                    EpisodeMeta {
                        season: 1,
                        episode: 3,
                        aired: Some("2099-01-01".to_owned()),
                        ..EpisodeMeta::default()
                    },
                ],
                ..Metadata::default()
            }),
            ..Title::default()
        }
    }

    #[test]
    fn episodes_come_in_order_with_what_the_computer_has() {
        let item = MediaItem {
            key: "abc".to_owned(),
            title_id: "tt1".to_owned(),
            video_key: "1:2".to_owned(),
            ..MediaItem::default()
        };
        let extra = MediaItem {
            key: "def".to_owned(),
            title_id: "tt1".to_owned(),
            video_key: "extra".to_owned(),
            episode: "Bloopers".to_owned(),
            ..MediaItem::default()
        };
        let wants = HashMap::from([("1:1".to_owned(), Want::Finding(1))]);
        let today = crate::calendar::day_of("2024-06-01").unwrap_or_default();
        let page = title_page(
            &show(),
            &[&item, &extra],
            &HashMap::new(),
            &wants,
            (today, 0),
        );
        let keys: Vec<&str> = page.episodes.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["1:1", "1:2", "1:3", "0:1", "extra"]);
        assert_eq!(page.episodes[0].want, Some("finding"));
        assert_eq!(page.episodes[1].item.as_deref(), Some("abc"));
        assert!(page.episodes[2].upcoming, "not out yet");
        assert!(!page.episodes[3].upcoming);
        assert_eq!(page.episodes[4].name, "Bloopers");
        assert!(page.in_library);
    }

    #[test]
    fn a_film_is_one_row() {
        let film = Title {
            id: "tt9".to_owned(),
            kind: TitleKind::Movie,
            name: "Film".to_owned(),
            ..Title::default()
        };
        let page = title_page(&film, &[], &HashMap::new(), &HashMap::new(), (0, 0));
        assert_eq!(page.episodes.len(), 1);
        assert_eq!(page.episodes[0].key, "movie");
        assert!(page.episodes[0].item.is_none());
        assert!(!page.in_library);
    }
}
