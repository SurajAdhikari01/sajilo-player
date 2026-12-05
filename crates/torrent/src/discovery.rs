//! Finding titles: search, details and browsing rows, from TMDB and from the
//! catalogs and metadata of installed add-ons.
//!
//! - [`search`] asks TMDB (films and series) and every add-on catalog that takes
//!   a `search` extra, at once, and merges the answers.
//! - [`details`] fills in a title: an add-on's `meta` when one serves that id
//!   (episodes come from its `videos`), else TMDB with every season's episodes.
//! - [`shelves`] loads the browsable catalogs of add-ons for the Discover page.
//! - [`tmdb_shelves`] loads TMDB's trending and popular rows for the Discover page.

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;

use crate::addon::client::Target;
use crate::addon::{Meta, MetaPreview};
use crate::library::{Title, TitleKind};
use crate::metadata::{self, EpisodeMeta, Metadata};

/// How long one source gets.
const TIMEOUT: Duration = Duration::from_secs(15);

/// Catalog rows loaded for Discover, at most.
const MAX_SHELVES: usize = 8;

/// A title in search results or a row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleCard {
    /// Canonical id: `tt…` or `tmdb:{movie|tv}:{id}`.
    pub id: String,
    /// Film or series.
    pub kind: TitleKind,
    /// Name.
    pub name: String,
    /// Year.
    pub year: Option<u16>,
    /// Poster URL.
    pub poster: Option<String>,
    /// Short description.
    pub overview: String,
    /// Where it was found (TMDB or an add-on's name).
    pub source: String,
}

impl TitleCard {
    /// A library title to start from, before details are loaded.
    #[must_use]
    pub fn to_title(&self) -> Title {
        Title {
            id: self.id.clone(),
            kind: self.kind,
            name: self.name.clone(),
            imdb_id: self.id.starts_with("tt").then(|| self.id.clone()),
            metadata: Some(Metadata {
                title: self.name.clone(),
                overview: self.overview.clone(),
                poster_url: self.poster.clone(),
                year: self.year,
                ..Metadata::default()
            }),
            ..Title::default()
        }
    }
}

/// An enabled add-on to ask.
#[derive(Debug, Clone)]
pub struct Addon {
    /// Name, shown as the source.
    pub name: String,
    /// Base URL.
    pub base: String,
    /// May be on the local network.
    pub allow_local: bool,
    /// Its manifest, for what it serves.
    pub manifest: crate::addon::Manifest,
}

impl Addon {
    const fn target(&self) -> Target<'_> {
        Target {
            base: self.base.as_str(),
            allow_local: self.allow_local,
        }
    }
}

/// The Stremio type of a kind, and back.
fn kind_from(stremio: &str) -> Option<TitleKind> {
    match stremio {
        "movie" => Some(TitleKind::Movie),
        "series" => Some(TitleKind::Series),
        _ => None,
    }
}

/// The year a `releaseInfo` like `2011-2019` starts.
fn year_of(release: Option<&str>) -> Option<u16> {
    release?.get(..4)?.parse().ok()
}

fn card_from_meta(meta: MetaPreview, source: &str) -> Option<TitleCard> {
    Some(TitleCard {
        kind: kind_from(&meta.kind)?,
        year: year_of(meta.release_info.as_deref()),
        id: meta.id,
        name: meta.name,
        poster: meta.poster,
        overview: meta.description.unwrap_or_default(),
        source: source.to_owned(),
    })
    .filter(|c| !c.id.is_empty() && !c.name.trim().is_empty())
}

#[derive(Deserialize)]
struct MultiResponse {
    #[serde(default)]
    results: Vec<MultiHit>,
}

#[derive(Deserialize)]
struct MultiHit {
    id: u64,
    media_type: Option<String>,
    title: Option<String>,
    name: Option<String>,
    #[serde(default)]
    overview: String,
    poster_path: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
}

fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(metadata::USER_AGENT)
        .timeout(TIMEOUT)
        .build()?)
}

/// Films and series on TMDB matching `query`.
///
/// # Errors
/// Fails on network errors or a rejected key.
pub async fn search_tmdb(api_key: &str, query: &str) -> anyhow::Result<Vec<TitleCard>> {
    let request = client()?
        .get(format!("{}/search/multi", metadata::API))
        .query(&[("query", query), ("include_adult", "false")]);
    let body: MultiResponse = metadata::authorize(request, api_key)
        .send()
        .await
        .context("contacting TMDB")?
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB's answer")?;
    Ok(cards_from_multi(body, None))
}

/// Cards from a TMDB list. `media` is the type of every hit for lists of one
/// kind (`movie` or `tv`), whose hits don't say it; `None` for mixed lists.
fn cards_from_multi(body: MultiResponse, media: Option<&str>) -> Vec<TitleCard> {
    body.results
        .into_iter()
        .filter_map(|hit| {
            let (kind, tmdb) = match hit.media_type.as_deref().or(media) {
                Some("movie") => (TitleKind::Movie, "movie"),
                Some("tv") => (TitleKind::Series, "tv"),
                _ => return None,
            };
            Some(TitleCard {
                id: format!("tmdb:{tmdb}:{}", hit.id),
                kind,
                name: hit.title.or(hit.name)?,
                year: year_of(hit.release_date.or(hit.first_air_date).as_deref()),
                poster: hit
                    .poster_path
                    .map(|p| format!("{}/w342{p}", metadata::IMAGES)),
                overview: hit.overview,
                source: "TMDB".to_owned(),
            })
        })
        .collect()
}

/// What a title search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Titles, TMDB first, without repeats.
    pub results: Vec<TitleCard>,
    /// Sources that failed, with why.
    pub failures: Vec<(String, String)>,
}

/// Searches TMDB (when there is a key) and every add-on catalog that takes a
/// search, at once.
pub async fn search(tmdb_key: Option<String>, addons: Vec<Addon>, query: &str) -> Found {
    let mut jobs: tokio::task::JoinSet<(usize, String, Result<Vec<TitleCard>, String>)> =
        tokio::task::JoinSet::new();
    if let Some(key) = tmdb_key {
        let query = query.to_owned();
        jobs.spawn(async move {
            let found = tokio::time::timeout(TIMEOUT, search_tmdb(&key, &query))
                .await
                .map_err(|_| "it didn't answer in time".to_owned())
                .and_then(|r| r.map_err(|e| format!("{e:#}")));
            (0, "TMDB".to_owned(), found)
        });
    }
    let mut order = 1;
    for addon in addons {
        for catalog in addon
            .manifest
            .catalogs
            .iter()
            .filter(|c| c.supports_extra("search") && kind_from(&c.kind).is_some())
        {
            let (addon, query, rank, catalog) =
                (addon.clone(), query.to_owned(), order, catalog.clone());
            order += 1;
            jobs.spawn(async move {
                let answer = tokio::time::timeout(
                    TIMEOUT,
                    addon
                        .target()
                        .catalog(&catalog.kind, &catalog.id, &[("search", &query)]),
                )
                .await
                .unwrap_or(Err(crate::indexer::SourceError::TimedOut));
                let found = answer
                    .map(|metas| {
                        metas
                            .into_iter()
                            .filter_map(|m| card_from_meta(m, &addon.name))
                            .collect()
                    })
                    .map_err(|e| e.to_string());
                (rank, addon.name, found)
            });
        }
    }
    let mut answers = Vec::new();
    let mut found = Found::default();
    while let Some(joined) = jobs.join_next().await {
        match joined {
            Ok((rank, _, Ok(cards))) => answers.push((rank, cards)),
            Ok((_, name, Err(why))) => {
                tracing::warn!(source = %name, error = %why, "title search failed");
                if !found.failures.iter().any(|(n, _)| *n == name) {
                    found.failures.push((name, why));
                }
            }
            Err(e) => tracing::error!(error = %e, "title search task failed"),
        }
    }
    answers.sort_by_key(|(rank, _)| *rank);
    found.results = dedupe(answers.into_iter().flat_map(|(_, cards)| cards).collect());
    found
}

/// Drops repeats: the same id, or the same kind, name and year from another
/// source. A dropped card's id still counts, so its later copies go too.
fn dedupe(cards: Vec<TitleCard>) -> Vec<TitleCard> {
    let mut kept: Vec<TitleCard> = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for card in cards {
        let name = crate::indexer::aggregate::words(&card.name);
        let repeat = seen_ids.contains(&card.id)
            || kept.iter().any(|k| {
                k.kind == card.kind
                    && k.year == card.year
                    && crate::indexer::aggregate::words(&k.name) == name
            });
        seen_ids.insert(card.id.clone());
        if !repeat {
            kept.push(card);
        }
    }
    kept
}

/// The browsable catalogs of add-ons, as rows.
pub async fn shelves(addons: Vec<Addon>) -> Vec<(String, Vec<TitleCard>)> {
    let mut jobs = tokio::task::JoinSet::new();
    let mut rank = 0;
    for addon in addons {
        for catalog in addon
            .manifest
            .catalogs
            .iter()
            .filter(|c| c.browsable() && kind_from(&c.kind).is_some())
        {
            let catalog = catalog.clone();
            if rank >= MAX_SHELVES {
                break;
            }
            let (addon, this) = (addon.clone(), rank);
            rank += 1;
            jobs.spawn(async move {
                let metas = tokio::time::timeout(
                    TIMEOUT,
                    addon.target().catalog(&catalog.kind, &catalog.id, &[]),
                )
                .await
                .unwrap_or(Err(crate::indexer::SourceError::TimedOut));
                let cards: Vec<TitleCard> = metas
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|m| card_from_meta(m, &addon.name))
                    .take(30)
                    .collect();
                let heading = if catalog.name.trim().is_empty() {
                    addon.name.clone()
                } else {
                    format!("{} · {}", catalog.name, addon.name)
                };
                (this, heading, cards)
            });
        }
    }
    let mut rows = Vec::new();
    while let Some(Ok(row)) = jobs.join_next().await {
        if !row.2.is_empty() {
            rows.push(row);
        }
    }
    rows.sort_by_key(|(rank, ..)| *rank);
    rows.into_iter().map(|(_, h, cards)| (h, cards)).collect()
}

/// TMDB rows for Discover: (heading, list path, media type of its hits).
const TMDB_SHELVES: &[(&str, &str, &str)] = &[
    ("Trending films · TMDB", "trending/movie/week", "movie"),
    ("Trending series · TMDB", "trending/tv/week", "tv"),
    ("Popular films · TMDB", "movie/popular", "movie"),
    ("Popular series · TMDB", "tv/popular", "tv"),
    ("Top rated films · TMDB", "movie/top_rated", "movie"),
    ("Top rated series · TMDB", "tv/top_rated", "tv"),
];

async fn tmdb_list(api_key: &str, path: &str, media: &str) -> anyhow::Result<Vec<TitleCard>> {
    let request = client()?.get(format!("{}/{path}", metadata::API));
    let body: MultiResponse = metadata::authorize(request, api_key)
        .send()
        .await
        .context("contacting TMDB")?
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB's answer")?;
    Ok(cards_from_multi(body, Some(media)))
}

/// TMDB's trending, popular and top rated films and series, as rows. Rows that
/// fail or come back empty are left out.
///
/// # Errors
/// Fails only when every row fails, with the first error.
pub async fn tmdb_shelves(api_key: String) -> anyhow::Result<Vec<(String, Vec<TitleCard>)>> {
    let mut jobs = tokio::task::JoinSet::new();
    for (rank, (heading, path, media)) in TMDB_SHELVES.iter().enumerate() {
        let key = api_key.clone();
        jobs.spawn(async move {
            let cards = tokio::time::timeout(TIMEOUT, tmdb_list(&key, path, media))
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("TMDB didn't answer in time")));
            (rank, (*heading).to_owned(), cards)
        });
    }
    let mut rows = Vec::new();
    let mut first_error = None;
    while let Some(joined) = jobs.join_next().await {
        match joined {
            Ok((rank, heading, Ok(cards))) if !cards.is_empty() => {
                rows.push((rank, heading, cards));
            }
            Ok((_, _, Err(e))) => {
                first_error.get_or_insert(e);
            }
            Err(e) => {
                first_error.get_or_insert_with(|| e.into());
            }
            Ok(_) => {}
        }
    }
    if let (true, Some(e)) = (rows.is_empty(), first_error) {
        return Err(e);
    }
    rows.sort_by_key(|(rank, ..)| *rank);
    Ok(rows.into_iter().map(|(_, h, cards)| (h, cards)).collect())
}

#[derive(Deserialize)]
struct TmdbDetails {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: String,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    vote_average: Option<f32>,
    #[serde(default)]
    seasons: Vec<TmdbSeason>,
    external_ids: Option<TmdbExternal>,
}

#[derive(Deserialize)]
struct TmdbSeason {
    season_number: u32,
}

#[derive(Deserialize)]
struct TmdbExternal {
    imdb_id: Option<String>,
}

#[derive(Deserialize)]
struct FindResponse {
    #[serde(default)]
    movie_results: Vec<FindHit>,
    #[serde(default)]
    tv_results: Vec<FindHit>,
}

#[derive(Deserialize)]
struct FindHit {
    id: u64,
}

/// Fills in `title`: from an add-on's meta when one serves its id, else TMDB.
///
/// # Errors
/// Fails when neither source knows it.
pub async fn details(
    title: Title,
    tmdb_key: Option<String>,
    addons: Vec<Addon>,
) -> anyhow::Result<Title> {
    let kind = title.kind.stremio();
    for addon in addons
        .iter()
        .filter(|a| a.manifest.supports("meta", kind, &title.id))
    {
        match tokio::time::timeout(TIMEOUT, addon.target().meta(kind, &title.id)).await {
            Ok(Ok(Some(meta))) if !meta.name.is_empty() => return Ok(from_meta(title, meta)),
            Ok(Err(e)) => tracing::warn!(addon = %addon.name, error = %e, "add-on meta"),
            _ => {}
        }
    }
    let key = tmdb_key.context("no add-on knows this title, and there's no TMDB key")?;
    let tmdb_id = match tmdb_id_of(&title.id) {
        Some(id) => id,
        None => find_by_imdb(&key, &title.id, title.kind)
            .await?
            .context("TMDB doesn't know this title")?,
    };
    from_tmdb(title, &key, tmdb_id).await
}

/// The numeric part of `tmdb:tv:123`.
fn tmdb_id_of(id: &str) -> Option<u64> {
    id.strip_prefix("tmdb:")?.split(':').nth(1)?.parse().ok()
}

async fn find_by_imdb(key: &str, imdb: &str, kind: TitleKind) -> anyhow::Result<Option<u64>> {
    let request = client()?
        .get(format!("{}/find/{imdb}", metadata::API))
        .query(&[("external_source", "imdb_id")]);
    let found: FindResponse = metadata::authorize(request, key)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let hits = match kind {
        TitleKind::Movie => found.movie_results,
        TitleKind::Series => found.tv_results,
    };
    Ok(hits.first().map(|h| h.id))
}

async fn from_tmdb(mut title: Title, key: &str, tmdb_id: u64) -> anyhow::Result<Title> {
    let request = client()?
        .get(format!("{}/{}/{tmdb_id}", metadata::API, title.kind.tmdb()))
        .query(&[("append_to_response", "external_ids")]);
    let details: TmdbDetails = metadata::authorize(request, key)
        .send()
        .await
        .context("contacting TMDB")?
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB's answer")?;
    let seasons: Vec<u32> = details
        .seasons
        .iter()
        .map(|s| s.season_number)
        .filter(|s| *s > 0)
        .collect();
    let episodes = if title.kind == TitleKind::Series {
        metadata::lookup_episodes(key, tmdb_id, &seasons)
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let name = details
        .title
        .or(details.name)
        .unwrap_or_else(|| title.name.clone());
    let date = details.release_date.or(details.first_air_date);
    let imdb = details
        .external_ids
        .and_then(|e| e.imdb_id)
        .filter(|i| i.starts_with("tt"));
    title.name.clone_from(&name);
    title.imdb_id = title.imdb_id.or_else(|| imdb.clone());
    title.metadata = Some(Metadata {
        title: name,
        overview: details.overview,
        poster_url: details
            .poster_path
            .map(|p| format!("{}/w342{p}", metadata::IMAGES)),
        backdrop_url: details
            .backdrop_path
            .map(|p| format!("{}/w1280{p}", metadata::IMAGES)),
        year: year_of(date.as_deref()),
        rating: details.vote_average.filter(|r| *r > 0.0),
        tmdb_id: Some(tmdb_id),
        imdb_id: imdb,
        episodes,
    });
    Ok(title)
}

/// A title from an add-on's meta; its `videos` become the episode list.
fn from_meta(mut title: Title, meta: Meta) -> Title {
    let episodes: Vec<EpisodeMeta> = meta
        .videos
        .iter()
        .filter_map(|v| {
            Some(EpisodeMeta {
                season: v.season?,
                episode: v.episode?,
                name: v.title.clone(),
                still_url: v.thumbnail.clone(),
                aired: v
                    .released
                    .as_deref()
                    .filter(|d| crate::calendar::day_of(d).is_some())
                    .and_then(|d| d.get(..10))
                    .map(str::to_owned),
            })
        })
        .filter(|e| e.season > 0)
        .collect();
    let previous = title.metadata.take().unwrap_or_default();
    title.name.clone_from(&meta.name);
    title.imdb_id = title
        .imdb_id
        .or_else(|| meta.imdb_id.clone())
        .or_else(|| meta.id.starts_with("tt").then(|| meta.id.clone()));
    title.metadata = Some(Metadata {
        title: meta.name,
        overview: meta.description.unwrap_or(previous.overview),
        poster_url: meta.poster.or(previous.poster_url),
        backdrop_url: meta.background.or(previous.backdrop_url),
        year: year_of(meta.release_info.as_deref()).or(previous.year),
        imdb_id: title.imdb_id.clone(),
        episodes,
        ..previous
    });
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tmdb_multi_search() -> anyhow::Result<()> {
        let body: MultiResponse = serde_json::from_str(
            r#"{"results": [
                {"id": 37680, "media_type": "tv", "name": "Suits", "first_air_date": "2011-06-23", "poster_path": "/p.jpg", "overview": "Lawyers."},
                {"id": 1, "media_type": "person", "name": "Someone"},
                {"id": 45745, "media_type": "movie", "title": "Sintel", "release_date": "2010-09-27"}
            ]}"#,
        )?;
        let cards = cards_from_multi(body, None);
        assert_eq!(cards.len(), 2, "people are skipped");
        assert_eq!(cards[0].id, "tmdb:tv:37680");
        assert_eq!(
            (cards[0].kind, cards[0].year),
            (TitleKind::Series, Some(2011))
        );
        assert_eq!(
            cards[0].poster.as_deref(),
            Some("https://image.tmdb.org/t/p/w342/p.jpg")
        );
        assert_eq!(cards[1].id, "tmdb:movie:45745");
        Ok(())
    }

    #[test]
    fn reads_tmdb_lists_of_one_kind() -> anyhow::Result<()> {
        let body: MultiResponse = serde_json::from_str(
            r#"{"results": [
                {"id": 1399, "name": "Game of Thrones", "first_air_date": "2011-04-17"},
                {"id": 2, "media_type": "movie", "title": "Said otherwise"}
            ]}"#,
        )?;
        let cards = cards_from_multi(body, Some("tv"));
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].id, "tmdb:tv:1399", "lists of series don't say tv");
        assert_eq!(cards[0].kind, TitleKind::Series);
        assert_eq!(cards[1].id, "tmdb:movie:2", "a hit's own type wins");
        Ok(())
    }

    #[test]
    fn drops_repeats_across_sources() {
        let card = |id: &str, name: &str, source: &str| TitleCard {
            id: id.to_owned(),
            kind: TitleKind::Series,
            name: name.to_owned(),
            year: Some(2011),
            source: source.to_owned(),
            ..TitleCard::default()
        };
        let kept = dedupe(vec![
            card("tmdb:tv:37680", "Suits", "TMDB"),
            card("tt1632701", "Suits", "Add-on"),
            card("tt1632701", "Suits (US)", "Other"),
            card("tt0000002", "Suitcase", "Add-on"),
        ]);
        let ids: Vec<_> = kept.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["tmdb:tv:37680", "tt0000002"]);
    }

    #[test]
    fn builds_titles_from_addon_meta() -> anyhow::Result<()> {
        let meta: Meta = serde_json::from_str(
            r#"{"id": "tt1632701", "type": "series", "name": "Suits", "releaseInfo": "2011-2019",
                "videos": [{"id": "tt1632701:0:1", "season": 0, "episode": 1, "title": "Special"},
                           {"id": "tt1632701:4:2", "season": 4, "episode": 2, "title": "Breakfast, Lunch and Dinner", "thumbnail": "https://img/x.jpg"}]}"#,
        )?;
        let card = TitleCard {
            id: "tt1632701".to_owned(),
            kind: TitleKind::Series,
            name: "Suits".to_owned(),
            ..TitleCard::default()
        };
        let title = from_meta(card.to_title(), meta);
        let metadata = title.metadata.unwrap_or_default();
        assert_eq!(title.imdb_id.as_deref(), Some("tt1632701"));
        assert_eq!(metadata.year, Some(2011));
        assert_eq!(
            metadata.episodes.len(),
            1,
            "specials (season 0) are left out"
        );
        assert_eq!(metadata.episodes[0].name, "Breakfast, Lunch and Dinner");
        Ok(())
    }

    #[test]
    fn reads_ids_and_years() {
        assert_eq!(tmdb_id_of("tmdb:tv:37680"), Some(37680));
        assert_eq!(tmdb_id_of("tt1632701"), None);
        assert_eq!(year_of(Some("2011-2019")), Some(2011));
        assert_eq!(year_of(Some("soon")), None);
    }
}
