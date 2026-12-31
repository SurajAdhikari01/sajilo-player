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
use serde::{Deserialize, Serialize};

use crate::addon::client::Target;
use crate::addon::{Meta, MetaPreview};
use crate::library::{Title, TitleKind};
use crate::metadata::{self, EpisodeMeta, Metadata};

/// How long one source gets.
const TIMEOUT: Duration = Duration::from_secs(15);

/// Catalog rows loaded for Discover, at most.
const MAX_SHELVES: usize = 8;

/// A title in search results or a row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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
    /// Rating out of 10 in tenths (74 is 7.4): the `IMDb` rating from an add-on,
    /// else TMDB's score.
    pub rating: Option<u8>,
    /// Genres, by the names in [`crate::genres`]; empty when unknown.
    #[serde(deserialize_with = "known_genres")]
    pub genres: Vec<&'static str>,
    /// How well known it is by TMDB's count; 0 when unknown.
    pub popularity: u32,
}

/// A card sent back names its genres; these are ours of the same names.
fn known_genres<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<&'static str>, D::Error> {
    Ok(crate::genres::from_names(&Vec::deserialize(from)?))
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
                genres: self.genres.iter().map(|g| (*g).to_owned()).collect(),
                ..Metadata::default()
            }),
            ..Title::default()
        }
    }
}

/// A title the viewer doesn't want suggested.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotInterested {
    /// Its id where it was seen.
    pub id: String,
    /// Its name and year: the same title has another id in another row.
    pub name: String,
    /// Year, when known.
    pub year: Option<u16>,
    /// Film or series.
    pub kind: TitleKind,
    /// The profile that said so.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub profile: String,
}

impl NotInterested {
    /// Whether `card` is this title.
    #[must_use]
    pub fn is(&self, card: &TitleCard) -> bool {
        self.id == card.id
            || (self.kind == card.kind
                && self.year.is_some()
                && self.year == card.year
                && self.name.eq_ignore_ascii_case(&card.name))
    }
}

/// How the viewer arranged Discover's rows, by heading.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscoverRows {
    /// Rows left out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// Rows in the order to show them; rows not listed follow, as they came.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}

impl DiscoverRows {
    /// `rows` without the hidden ones, in the viewer's order.
    #[must_use]
    pub fn arrange<'a, T>(
        &self,
        rows: impl IntoIterator<Item = &'a (String, T)>,
    ) -> Vec<&'a (String, T)>
    where
        T: 'a,
    {
        let mut shown: Vec<&(String, T)> = rows
            .into_iter()
            .filter(|(heading, _)| !self.hidden.contains(heading))
            .collect();
        shown.sort_by_key(|(heading, _)| {
            self.order
                .iter()
                .position(|h| h == heading)
                .unwrap_or(usize::MAX)
        });
        shown
    }

    /// Moves row `heading` one place up or down among the `shown` rows.
    pub fn move_row(&mut self, shown: &[&str], heading: &str, up: bool) {
        let mut order: Vec<String> = shown.iter().map(|h| (*h).to_owned()).collect();
        let Some(at) = order.iter().position(|h| h == heading) else {
            return;
        };
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        let Some(to) = to.filter(|to| *to < order.len()) else {
            return;
        };
        order.swap(at, to);
        // Rows not loaded now (an add-on that didn't answer) keep their place.
        order.extend(
            self.order
                .iter()
                .filter(|h| !shown.contains(&h.as_str()))
                .cloned(),
        );
        self.order = order;
    }

    /// Leaves row `heading` out.
    pub fn hide(&mut self, heading: &str) {
        if !self.hidden.iter().any(|h| h == heading) {
            self.hidden.push(heading.to_owned());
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

/// Minutes in an add-on's running time: `136 min`, `2h 16min` or `136`.
fn runtime_minutes(text: &str) -> Option<u32> {
    let mut minutes = 0;
    let mut number = String::new();
    for c in text.chars().chain([' ']) {
        if c.is_ascii_digit() {
            number.push(c);
        } else if c == 'h' {
            minutes += number.parse::<u32>().ok()?.checked_mul(60)?;
            number.clear();
        } else if !c.is_whitespace() && !number.is_empty() {
            break;
        }
    }
    minutes += number.parse::<u32>().unwrap_or(0);
    (1..=24 * 60).contains(&minutes).then_some(minutes)
}

/// The year a `releaseInfo` like `2011-2019` starts.
fn year_of(release: Option<&str>) -> Option<u16> {
    release?.get(..4)?.parse().ok()
}

fn card_from_meta(meta: MetaPreview, source: &str) -> Option<TitleCard> {
    Some(TitleCard {
        kind: kind_from(&meta.kind)?,
        year: year_of(meta.release_info.as_deref()),
        genres: crate::genres::from_names(&meta.genres),
        popularity: 0,
        id: meta.id,
        name: meta.name,
        poster: meta.poster,
        overview: meta.description.unwrap_or_default(),
        source: source.to_owned(),
        rating: meta
            .imdb_rating
            .as_deref()
            .and_then(crate::addon::rating_tenths),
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
    vote_average: Option<f32>,
    #[serde(default)]
    known_for: Vec<Self>,
    #[serde(default)]
    popularity: f32,
    #[serde(default)]
    genre_ids: Vec<u32>,
    /// A person's portrait.
    profile_path: Option<String>,
    /// What a person is known for: `Acting`, `Directing`.
    known_for_department: Option<String>,
}

/// Someone found by a search, with what they made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Person {
    /// Their name.
    pub name: String,
    /// Portrait URL.
    pub photo: Option<String>,
    /// `Acting`, `Directing`, …
    pub known_for: String,
    /// Their films and series, most popular first.
    pub titles: Vec<TitleCard>,
}

#[derive(Deserialize)]
struct PeopleResponse {
    #[serde(default)]
    results: Vec<MultiHit>,
}

#[derive(Deserialize)]
struct CreditsResponse {
    #[serde(default)]
    cast: Vec<MultiHit>,
    #[serde(default)]
    crew: Vec<CrewHit>,
}

#[derive(Deserialize)]
struct CrewHit {
    #[serde(default)]
    job: String,
    #[serde(flatten)]
    hit: MultiHit,
}

/// How many people a search shows.
const PEOPLE_SHOWN: usize = 2;
/// How many of someone's titles are shown.
const FILMOGRAPHY_SHOWN: usize = 30;

/// The people a TMDB person search found worth showing: those whose name has
/// every word of the query, most popular first.
fn people_matching(query: &str, hits: Vec<MultiHit>) -> Vec<MultiHit> {
    let wanted = crate::indexer::aggregate::words(query);
    let mut people: Vec<MultiHit> = hits
        .into_iter()
        .filter(|h| {
            let name = crate::indexer::aggregate::words(h.name.as_deref().unwrap_or_default());
            !wanted.is_empty() && wanted.iter().all(|w| name.contains(w))
        })
        .collect();
    people.sort_by(|a, b| b.popularity.total_cmp(&a.popularity));
    people.truncate(PEOPLE_SHOWN);
    people
}

/// Someone's films and series: roles, or for directors and writers what they
/// made; once each, most popular first.
fn filmography(credits: CreditsResponse, department: &str) -> Vec<TitleCard> {
    let behind_camera = department != "Acting";
    let mut hits: Vec<MultiHit> = credits.cast;
    if behind_camera || hits.is_empty() {
        hits.extend(
            credits
                .crew
                .into_iter()
                .filter(|c| {
                    matches!(
                        c.job.as_str(),
                        "Director" | "Writer" | "Screenplay" | "Creator" | "Executive Producer"
                    )
                })
                .map(|c| c.hit),
        );
    }
    hits.sort_by(|a, b| b.popularity.total_cmp(&a.popularity));
    let mut seen = std::collections::HashSet::new();
    hits.into_iter()
        .filter(|h| seen.insert((h.media_type.clone(), h.id)))
        .filter_map(|h| card_from_hit(h, None))
        .take(FILMOGRAPHY_SHOWN)
        .collect()
}

/// People on TMDB matching `query`, with their films and series.
///
/// # Errors
/// Fails on network errors or a rejected key.
pub async fn search_people(api_key: &str, query: &str) -> anyhow::Result<Vec<Person>> {
    let request = client()?
        .get(format!("{}/search/person", metadata::API))
        .query(&[("query", query), ("include_adult", "false")]);
    let body: PeopleResponse = metadata::authorize(request, api_key)
        .send()
        .await
        .context("contacting TMDB")?
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB's answer")?;
    let mut people = Vec::new();
    for hit in people_matching(query, body.results) {
        let request = client()?.get(format!(
            "{}/person/{}/combined_credits",
            metadata::API,
            hit.id
        ));
        let credits: CreditsResponse = metadata::authorize(request, api_key)
            .send()
            .await
            .context("contacting TMDB")?
            .error_for_status()?
            .json()
            .await
            .context("reading TMDB's answer")?;
        let department = hit.known_for_department.clone().unwrap_or_default();
        let titles = filmography(credits, &department);
        if titles.is_empty() {
            continue;
        }
        people.push(Person {
            name: hit.name.clone().unwrap_or_default(),
            photo: hit
                .profile_path
                .as_ref()
                .map(|p| format!("{}/w185{p}", metadata::IMAGES)),
            known_for: department,
            titles,
        });
    }
    Ok(people)
}

/// A genre's popular films and series on TMDB.
///
/// # Errors
/// Fails when both lists fail, with the first error.
pub async fn genre_titles(
    api_key: &str,
    genre: &crate::genres::Genre,
    kids: bool,
) -> anyhow::Result<(Vec<TitleCard>, Vec<TitleCard>)> {
    let list = |media: &'static str| async move {
        match crate::genres::discover_path(genre, media, kids) {
            Some(path) => {
                // Enough to filter by year and rating; the first page decides
                // whether it worked.
                let (second, third) = (format!("{path}&page=2"), format!("{path}&page=3"));
                let (first, second, third) = tokio::join!(
                    tmdb_list(api_key, &path, media),
                    tmdb_list(api_key, &second, media),
                    tmdb_list(api_key, &third, media),
                );
                let mut cards = first?;
                cards.extend(second.unwrap_or_default());
                cards.extend(third.unwrap_or_default());
                Ok(dedupe(cards))
            }
            None => Ok(Vec::new()),
        }
    };
    let (films, series) = tokio::join!(list("movie"), list("tv"));
    match (films, series) {
        (Err(e), Err(_)) => Err(e),
        (films, series) => Ok((films.unwrap_or_default(), series.unwrap_or_default())),
    }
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
    let mut cards = Vec::new();
    for hit in body.results {
        if hit.media_type.as_deref() == Some("person") {
            for kf in hit.known_for {
                if let Some(card) = card_from_hit(kf, media) {
                    cards.push(card);
                }
            }
            continue;
        }
        if let Some(card) = card_from_hit(hit, media) {
            cards.push(card);
        }
    }
    cards
}

fn card_from_hit(hit: MultiHit, media: Option<&str>) -> Option<TitleCard> {
    let (kind, tmdb) = match hit.media_type.as_deref().or(media) {
        Some("movie") => (TitleKind::Movie, "movie"),
        Some("tv") => (TitleKind::Series, "tv"),
        _ => return None,
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to what fits"
    )]
    let popularity = hit.popularity.clamp(0.0, 1e6) as u32;
    Some(TitleCard {
        id: format!("tmdb:{tmdb}:{}", hit.id),
        kind,
        genres: crate::genres::from_ids(&hit.genre_ids, kind),
        popularity,
        name: hit.title.or(hit.name)?,
        year: year_of(hit.release_date.or(hit.first_air_date).as_deref()),
        poster: hit
            .poster_path
            .map(|p| format!("{}/w342{p}", metadata::IMAGES)),
        overview: hit.overview,
        source: "TMDB".to_owned(),
        rating: hit
            .vote_average
            .and_then(|v| crate::addon::rating_tenths(&v.to_string())),
    })
}

/// What a title search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Titles, TMDB first, without repeats.
    pub results: Vec<TitleCard>,
    /// Sources that failed, with why.
    pub failures: Vec<(String, String)>,
    /// People whose name matches, with what they made.
    pub people: Vec<Person>,
}

/// Searches TMDB (when there is a key) for titles and people, and every
/// add-on catalog that takes a search, at once.
///
/// "dune 2021" also asks for "dune", "90s horror movies" for TMDB's list of
/// those, and a name nobody knows is asked for once more with less of it, so a
/// typo still finds its title. For a `kids` profile, lists hold only children's
/// titles.
pub async fn search(
    tmdb_key: Option<String>,
    addons: Vec<Addon>,
    query: &str,
    kids: bool,
) -> Found {
    let ask = crate::search::Ask::read(query, crate::calendar::this_year());
    let people = async {
        let Some(key) = tmdb_key.as_deref() else {
            return Vec::new();
        };
        match tokio::time::timeout(TIMEOUT, search_people(key, query)).await {
            Ok(Ok(people)) => people,
            Ok(Err(e)) => {
                tracing::warn!(error = format!("{e:#}"), "people search");
                Vec::new()
            }
            Err(_) => Vec::new(),
        }
    };
    let hinted = async {
        if ask.browses() {
            match tmdb_key.as_deref() {
                Some(key) => browse(key, &ask, kids).await,
                None => Vec::new(),
            }
        } else if ask.has_hints() {
            search_titles(tmdb_key.clone(), addons.clone(), &ask.text)
                .await
                .results
        } else {
            Vec::new()
        }
    };
    let typed = search_titles(tmdb_key.clone(), addons.clone(), query);
    let (mut found, hinted, people) = tokio::join!(typed, hinted, people);
    found.results.extend(hinted);
    let answers = |cards: &[TitleCard]| cards.iter().any(|c| ask.score(c, false).is_some());
    if !answers(&found.results)
        && people.is_empty()
        && let Some(looser) = crate::search::looser(if ask.text.is_empty() {
            &ask.typed
        } else {
            &ask.text
        })
    {
        let near = search_titles(tmdb_key.clone(), addons, &looser).await;
        found.results.extend(
            near.results
                .into_iter()
                .filter(|c| ask.score(c, false).is_some()),
        );
    }
    found.results = dedupe(found.results);
    rank(&mut found.results, &ask);
    found.people = people;
    found
}

/// Best answers first. What a source found under another name (a translation)
/// stays, in the source's order, after the rest.
fn rank(cards: &mut [TitleCard], ask: &crate::search::Ask) {
    cards.sort_by_cached_key(|c| std::cmp::Reverse(ask.score(c, false).unwrap_or(0)));
}

/// TMDB's popular titles that fit a search made only of hints.
async fn browse(api_key: &str, ask: &crate::search::Ask, kids: bool) -> Vec<TitleCard> {
    let list = |kind: TitleKind| async move {
        let media = kind.tmdb();
        if ask.kind.is_some_and(|k| k != kind) {
            return Vec::new();
        }
        let Some(path) = crate::genres::browse_path(ask, media, kids) else {
            return Vec::new();
        };
        match tokio::time::timeout(TIMEOUT, tmdb_list(api_key, &path, media)).await {
            Ok(Ok(cards)) => cards,
            Ok(Err(e)) => {
                tracing::warn!(error = format!("{e:#}"), media, "browsing by hints");
                Vec::new()
            }
            Err(_) => Vec::new(),
        }
    };
    let (mut films, series) = tokio::join!(list(TitleKind::Movie), list(TitleKind::Series));
    films.extend(series);
    films
}

async fn search_titles(tmdb_key: Option<String>, addons: Vec<Addon>, query: &str) -> Found {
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
/// source. A dropped card's id still counts, so its later copies go too. A
/// repeat's `IMDb` rating from an add-on replaces TMDB's score.
fn dedupe(cards: Vec<TitleCard>) -> Vec<TitleCard> {
    let mut kept: Vec<TitleCard> = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for card in cards {
        let name = crate::indexer::aggregate::words(&card.name);
        let same = kept.iter().position(|k| {
            k.id == card.id
                || (k.kind == card.kind
                    && k.year == card.year
                    && crate::indexer::aggregate::words(&k.name) == name)
        });
        let repeat = seen_ids.contains(&card.id) || same.is_some();
        seen_ids.insert(card.id.clone());
        if let Some(kept) = same.and_then(|i| kept.get_mut(i)) {
            if card.rating.is_some() && (kept.rating.is_none() || kept.source == "TMDB") {
                kept.rating = card.rating;
            }
        } else if !repeat {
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
                    .inspect_err(|e| tracing::warn!(addon = %addon.name, catalog = %catalog.id, error = %e, "add-on catalog"))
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

/// Discover's TMDB rows for a Kids profile: rated for children, or kids' and
/// family series.
const KIDS_SHELVES: &[(&str, &str, &str)] = &[
    (
        "Family films · TMDB",
        "discover/movie?certification_country=US&certification.lte=PG&sort_by=popularity.desc&include_adult=false",
        "movie",
    ),
    (
        "Animated films · TMDB",
        "discover/movie?with_genres=16&certification_country=US&certification.lte=PG&sort_by=popularity.desc&include_adult=false",
        "movie",
    ),
    (
        "Kids series · TMDB",
        "discover/tv?with_genres=10762&sort_by=popularity.desc",
        "tv",
    ),
    (
        "Family series · TMDB",
        "discover/tv?with_genres=10751&sort_by=popularity.desc",
        "tv",
    ),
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

/// TMDB's trending, popular and top rated films and series, as rows (for a
/// Kids profile, family ones). Rows that fail or come back empty are left out.
///
/// # Errors
/// Fails only when every row fails, with the first error.
pub async fn tmdb_shelves(
    api_key: String,
    kids: bool,
) -> anyhow::Result<Vec<(String, Vec<TitleCard>)>> {
    let mut jobs = tokio::task::JoinSet::new();
    let shelves = if kids { KIDS_SHELVES } else { TMDB_SHELVES };
    for (rank, (heading, path, media)) in shelves.iter().enumerate() {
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

/// A row of titles to browse: its heading and cards.
pub type Row = (String, Vec<TitleCard>);

/// How the heading of a row of recommendations begins.
pub const BECAUSE: &str = "Because you watched ";

/// TMDB's recommendations for `title`, as a "Because you watched" row; `None`
/// when TMDB doesn't know it.
///
/// # Errors
/// Fails on network errors or a rejected key.
pub async fn because_you_watched(
    api_key: &str,
    title: &Title,
) -> anyhow::Result<Option<(String, Vec<TitleCard>)>> {
    let known = title
        .metadata
        .as_ref()
        .and_then(|m| m.tmdb_id)
        .or_else(|| tmdb_id_of(&title.id));
    let tmdb_id = if let Some(id) = known {
        id
    } else {
        let imdb = title
            .imdb_id
            .clone()
            .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()));
        let Some(imdb) = imdb else {
            return Ok(None);
        };
        let Some(id) = find_by_imdb(api_key, &imdb, title.kind).await? else {
            return Ok(None);
        };
        id
    };
    let media = title.kind.tmdb();
    let cards = tokio::time::timeout(
        TIMEOUT,
        tmdb_list(
            api_key,
            &format!("{media}/{tmdb_id}/recommendations"),
            media,
        ),
    )
    .await
    .unwrap_or_else(|_| Err(anyhow::anyhow!("TMDB didn't answer in time")))?;
    let name = title
        .metadata
        .as_ref()
        .map(|m| m.title.as_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(&title.name);
    Ok(Some((format!("{BECAUSE}{name}"), cards)))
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
    credits: Option<TmdbCredits>,
    recommendations: Option<MultiResponse>,
    videos: Option<TmdbVideos>,
    images: Option<TmdbImages>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    original_language: Option<String>,
    /// Films' ratings, per country.
    release_dates: Option<TmdbResults<TmdbReleases>>,
    /// Series' ratings, per country.
    content_ratings: Option<TmdbResults<TmdbRating>>,
    /// A film's length in minutes.
    runtime: Option<u32>,
}

#[derive(Deserialize)]
struct TmdbImages {
    #[serde(default)]
    logos: Vec<TmdbLogo>,
}

#[derive(Deserialize)]
struct TmdbLogo {
    file_path: String,
    iso_639_1: Option<String>,
}

/// Languages to ask for logos in: English, or none (a symbol or plain mark).
const LOGO_LANGUAGES: &str = "en,null";

/// The logo to show: TMDB lists the best liked first, so its first English one,
/// else its first. SVGs are skipped: egui can't draw them here.
fn best_logo(images: &TmdbImages) -> Option<String> {
    let mut drawable = images
        .logos
        .iter()
        .filter(|l| !l.file_path.to_ascii_lowercase().ends_with(".svg"));
    let first = drawable.clone().next();
    drawable
        .find(|l| l.iso_639_1.as_deref() == Some("en"))
        .or(first)
        .map(|l| format!("{}/w500{}", metadata::IMAGES, l.file_path))
}

/// Looks up only the logo of `title`, for one saved before logos were kept.
///
/// # Errors
///
/// Fails when TMDB can't be reached or its answer can't be read.
pub async fn logo(title: &Title, key: &str) -> anyhow::Result<Option<String>> {
    let known = title
        .metadata
        .as_ref()
        .and_then(|m| m.tmdb_id)
        .or_else(|| tmdb_id_of(&title.id));
    let tmdb_id = match (known, title.imdb_id.as_deref()) {
        (Some(id), _) => id,
        (None, Some(imdb)) => match find_by_imdb(key, imdb, title.kind).await? {
            Some(id) => id,
            None => return Ok(None),
        },
        (None, None) => return Ok(None),
    };
    let request = client()?
        .get(format!(
            "{}/{}/{tmdb_id}/images",
            metadata::API,
            title.kind.tmdb()
        ))
        .query(&[("include_image_language", LOGO_LANGUAGES)]);
    let images: TmdbImages = metadata::authorize(request, key)
        .send()
        .await
        .context("contacting TMDB")?
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB's images")?;
    Ok(best_logo(&images))
}

#[derive(Deserialize)]
struct TmdbGenre {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct TmdbResults<T> {
    #[serde(default = "Vec::new")]
    results: Vec<T>,
}

#[derive(Deserialize)]
struct TmdbReleases {
    #[serde(default)]
    iso_3166_1: String,
    #[serde(default)]
    release_dates: Vec<TmdbRelease>,
}

#[derive(Deserialize)]
struct TmdbRelease {
    #[serde(default)]
    certification: String,
}

#[derive(Deserialize)]
struct TmdbRating {
    #[serde(default)]
    iso_3166_1: String,
    #[serde(default)]
    rating: String,
}

/// A title's age rating from TMDB's details.
fn certification_of(details: &TmdbDetails) -> Option<String> {
    let mut ratings: Vec<(&str, &str)> = Vec::new();
    if let Some(films) = &details.release_dates {
        for country in &films.results {
            for release in &country.release_dates {
                ratings.push((&country.iso_3166_1, &release.certification));
            }
        }
    }
    if let Some(series) = &details.content_ratings {
        for country in &series.results {
            ratings.push((&country.iso_3166_1, &country.rating));
        }
    }
    metadata::pick_certification(ratings)
}

#[derive(Deserialize)]
struct TmdbCredits {
    #[serde(default)]
    cast: Vec<TmdbCast>,
}

#[derive(Deserialize)]
struct TmdbCast {
    #[serde(default)]
    name: String,
    #[serde(default)]
    character: String,
    profile_path: Option<String>,
}

#[derive(Deserialize)]
struct TmdbVideos {
    #[serde(default)]
    results: Vec<TmdbVideo>,
}

#[derive(Deserialize)]
struct TmdbVideo {
    #[serde(default)]
    site: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    official: bool,
    #[serde(default)]
    name: String,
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
    let mut failed = false;
    for addon in addons
        .iter()
        .filter(|a| a.manifest.supports("meta", kind, &title.id))
    {
        match tokio::time::timeout(TIMEOUT, addon.target().meta(kind, &title.id)).await {
            Ok(Ok(Some(meta))) if !meta.name.is_empty() => return Ok(from_meta(title, meta)),
            Ok(Err(e)) => {
                failed = true;
                tracing::warn!(addon = %addon.name, error = %e, "add-on meta");
            }
            Err(_) => failed = true,
            Ok(Ok(_)) => {}
        }
    }
    let key = tmdb_key.context(if failed {
        "Couldn't load the details. Try again in a moment."
    } else {
        "None of your add-ons know this title. A TMDB key in Settings may help."
    })?;
    let tmdb_id = match tmdb_id_of(&title.id) {
        Some(id) => id,
        None => find_by_imdb(&key, &title.id, title.kind)
            .await?
            .context("TMDB doesn't know this title")?,
    };
    from_tmdb(title, &key, tmdb_id).await
}

/// The numeric part of `tmdb:tv:123`.
pub(crate) fn tmdb_id_of(id: &str) -> Option<u64> {
    id.strip_prefix("tmdb:")?.split(':').nth(1)?.parse().ok()
}

pub(crate) async fn find_by_imdb(
    key: &str,
    imdb: &str,
    kind: TitleKind,
) -> anyhow::Result<Option<u64>> {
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
        .query(&[
            (
                "append_to_response",
                match title.kind {
                    TitleKind::Movie => {
                        "external_ids,credits,recommendations,videos,images,release_dates"
                    }
                    TitleKind::Series => {
                        "external_ids,credits,recommendations,videos,images,content_ratings"
                    }
                },
            ),
            ("include_image_language", LOGO_LANGUAGES),
        ]);
    let details: TmdbDetails = metadata::authorize(request, key)
        .send()
        .await
        .context("contacting TMDB")?
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB's answer")?;
    let certification = certification_of(&details);
    let genres: Vec<String> = details
        .genres
        .iter()
        .map(|g| g.name.clone())
        .filter(|g| !g.is_empty())
        .collect();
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
    let (cast, recommendations) =
        extract_extras(details.credits, details.recommendations, title.kind.tmdb());
    let extras = details.videos.map(extras_of).unwrap_or_default();
    title.metadata = Some(Metadata {
        title: name,
        overview: details.overview,
        poster_url: details
            .poster_path
            .map(|p| format!("{}/w342{p}", metadata::IMAGES)),
        backdrop_url: details
            .backdrop_path
            .map(|p| format!("{}/w1280{p}", metadata::IMAGES)),
        logo_url: details.images.as_ref().and_then(best_logo),
        year: year_of(date.as_deref()),
        rating: details.vote_average.filter(|r| *r > 0.0),
        tmdb_id: Some(tmdb_id),
        imdb_id: imdb,
        episodes,
        cast,
        recommendations,
        trailer_key: extras
            .iter()
            .find(|e| matches!(e.kind.as_str(), "Trailer" | "Teaser"))
            .map(|e| e.key.clone()),
        extras,
        certification,
        genres,
        original_language: details.original_language.filter(|l| !l.is_empty()),
        runtime: details.runtime.filter(|m| *m > 0),
    });
    Ok(title)
}

fn extract_extras(
    credits: Option<TmdbCredits>,
    recommendations: Option<MultiResponse>,
    default_media: &str,
) -> (
    Vec<crate::metadata::CastMember>,
    Vec<crate::metadata::RelatedTitle>,
) {
    let cast = credits
        .map(|c| {
            c.cast
                .into_iter()
                .filter(|m| !m.name.is_empty())
                .take(12)
                .map(|m| crate::metadata::CastMember {
                    name: m.name,
                    role: m.character,
                    profile_url: m
                        .profile_path
                        .map(|p| format!("{}/w185{p}", metadata::IMAGES)),
                })
                .collect()
        })
        .unwrap_or_default();
    let recs = recommendations
        .map(|r| {
            cards_from_multi(r, Some(default_media))
                .into_iter()
                .take(12)
                .map(|c| crate::metadata::RelatedTitle {
                    id: c.id,
                    kind: match c.kind {
                        TitleKind::Movie => "movie".to_owned(),
                        TitleKind::Series => "series".to_owned(),
                    },
                    title: c.name,
                    poster_url: c.poster,
                    year: c.year,
                    rating: c.rating.map(|r| f32::from(r) / 10.0),
                })
                .collect()
        })
        .unwrap_or_default();
    (cast, recs)
}

/// Extras kept for a title; some series have hundreds.
const EXTRAS: usize = 24;

/// TMDB's videos on `YouTube`: trailers first, then teasers, then the rest,
/// official ones before others.
fn extras_of(videos: TmdbVideos) -> Vec<metadata::Extra> {
    let mut found: Vec<TmdbVideo> = videos
        .results
        .into_iter()
        .filter(|v| v.site.eq_ignore_ascii_case("YouTube") && !v.key.is_empty())
        .collect();
    found.sort_by_key(|v| {
        let order = match v.kind.as_str() {
            "Trailer" => 0,
            "Teaser" => 1,
            "Featurette" => 2,
            "Behind the Scenes" => 3,
            "Clip" => 4,
            _ => 5,
        };
        (order, !v.official)
    });
    found.truncate(EXTRAS);
    found
        .into_iter()
        .map(|v| metadata::Extra {
            name: v.name,
            kind: v.kind,
            key: v.key,
        })
        .collect()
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
                overview: v.overview.as_deref().unwrap_or_default().trim().to_owned(),
                runtime: None,
                // A time of midnight UTC is usually a date with no time known.
                airstamp: v
                    .released
                    .as_deref()
                    .filter(|d| !d.contains("T00:00:00"))
                    .and_then(|d| d.parse::<jiff::Timestamp>().ok())
                    .map(jiff::Timestamp::as_second),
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
        logo_url: meta
            .logo
            .filter(|l| l.starts_with("https://"))
            .or(previous.logo_url),
        year: year_of(meta.release_info.as_deref()).or(previous.year),
        imdb_id: title.imdb_id.clone(),
        runtime: meta
            .runtime
            .as_deref()
            .and_then(runtime_minutes)
            .or(previous.runtime),
        rating: meta
            .imdb_rating
            .as_deref()
            .and_then(crate::addon::rating_tenths)
            .map(|r| f32::from(r) / 10.0)
            .or(previous.rating),
        genres: if meta.genres.is_empty() {
            previous.genres.clone()
        } else {
            meta.genres.clone()
        },
        episodes,
        ..previous
    });
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extras_start_with_the_official_trailer() -> anyhow::Result<()> {
        let videos: TmdbVideos = serde_json::from_value(serde_json::json!({"results": [
            {"site": "YouTube", "type": "Bloopers", "key": "e", "name": "Bloopers"},
            {"site": "YouTube", "type": "Trailer", "key": "b", "name": "Fan cut"},
            {"site": "Vimeo", "type": "Trailer", "key": "x", "name": "Elsewhere", "official": true},
            {"site": "YouTube", "type": "Behind the Scenes", "key": "d", "official": true},
            {"site": "YouTube", "type": "Trailer", "key": "a", "official": true},
            {"site": "YouTube", "type": "Teaser", "key": "c", "official": true}
        ]}))?;
        let keys: Vec<String> = extras_of(videos).into_iter().map(|e| e.key).collect();
        assert_eq!(keys, ["a", "b", "c", "d", "e"]);
        Ok(())
    }

    #[test]
    fn people_search_keeps_matching_names_and_their_best_known_work() -> anyhow::Result<()> {
        let people: PeopleResponse = serde_json::from_str(
            r#"{"results": [
                {"id": 1, "name": "Tom Hanks", "popularity": 50.0, "known_for_department": "Acting"},
                {"id": 2, "name": "Tom Hardy", "popularity": 60.0},
                {"id": 3, "name": "Colin Hanks", "popularity": 10.0}
            ]}"#,
        )?;
        let found = people_matching("tom hanks", people.results);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, 1);
        let credits: CreditsResponse = serde_json::from_str(
            r#"{"cast": [
                {"id": 13, "media_type": "movie", "title": "Forrest Gump", "popularity": 40.0},
                {"id": 862, "media_type": "movie", "title": "Toy Story", "popularity": 90.0},
                {"id": 13, "media_type": "movie", "title": "Forrest Gump", "popularity": 40.0}
            ], "crew": [
                {"id": 5, "media_type": "movie", "title": "That Thing You Do!", "job": "Director", "popularity": 5.0}
            ]}"#,
        )?;
        let names: Vec<String> = filmography(credits, "Acting")
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["Toy Story", "Forrest Gump"]);
        Ok(())
    }

    #[test]
    fn reads_ratings_and_genres_from_tmdb_details() -> anyhow::Result<()> {
        let film: TmdbDetails = serde_json::from_str(
            r#"{"genres": [{"id": 16, "name": "Animation"}],
                "release_dates": {"results": [
                    {"iso_3166_1": "GB", "release_dates": [{"certification": "U"}]},
                    {"iso_3166_1": "US", "release_dates": [{"certification": ""}, {"certification": "PG"}]}
                ]}}"#,
        )?;
        assert_eq!(certification_of(&film), Some("PG".to_owned()));
        assert_eq!(film.genres[0].name, "Animation");
        let series: TmdbDetails = serde_json::from_str(
            r#"{"content_ratings": {"results": [{"iso_3166_1": "US", "rating": "TV-MA"}]}}"#,
        )?;
        assert_eq!(certification_of(&series), Some("TV-MA".to_owned()));
        Ok(())
    }

    #[test]
    fn picks_an_english_logo_it_can_draw() -> anyhow::Result<()> {
        let pick = |logos: serde_json::Value| -> anyhow::Result<Option<String>> {
            let images: TmdbImages = serde_json::from_value(serde_json::json!({"logos": logos}))?;
            Ok(best_logo(&images))
        };
        let url = |p: &str| Some(format!("{}/w500{p}", metadata::IMAGES));
        assert_eq!(
            pick(serde_json::json!([
                {"file_path": "/a.svg", "iso_639_1": "en"},
                {"file_path": "/b.png", "iso_639_1": null},
                {"file_path": "/c.png", "iso_639_1": "en"},
            ]))?,
            url("/c.png")
        );
        assert_eq!(
            pick(serde_json::json!([{"file_path": "/b.png", "iso_639_1": null}]))?,
            url("/b.png")
        );
        assert_eq!(pick(serde_json::json!([]))?, None);
        Ok(())
    }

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
    fn ranks_the_film_asked_for_first() {
        let card = |id: &str, name: &str, year: u16| TitleCard {
            id: id.to_owned(),
            name: name.to_owned(),
            year: Some(year),
            ..TitleCard::default()
        };
        let mut cards = vec![
            card("other", "Duna", 2021),
            card("two", "Dune: Part Two", 2024),
            card("new", "Dune", 2021),
            card("old", "Dune", 1984),
        ];
        rank(&mut cards, &crate::search::Ask::read("dune 1984", 2026));
        let ids: Vec<&str> = cards.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["old", "new", "two", "other"]);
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
        let rated = |rating, mut card: TitleCard| {
            card.rating = Some(rating);
            card
        };
        let kept = dedupe(vec![
            rated(81, card("tmdb:tv:37680", "Suits", "TMDB")),
            rated(84, card("tt1632701", "Suits", "Add-on")),
            card("tt1632701", "Suits (US)", "Other"),
            card("tt0000002", "Suitcase", "Add-on"),
        ]);
        let ids: Vec<_> = kept.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["tmdb:tv:37680", "tt0000002"]);
        assert_eq!(kept[0].rating, Some(84), "the IMDb rating wins over TMDB's");
    }

    #[test]
    fn arranges_rows_as_the_viewer_asked() {
        let rows: Vec<(String, ())> = ["A", "B", "C", "D"]
            .iter()
            .map(|h| ((*h).to_owned(), ()))
            .collect();
        let headings = |prefs: &DiscoverRows| -> Vec<String> {
            prefs
                .arrange(&rows)
                .iter()
                .map(|(h, ())| h.clone())
                .collect()
        };
        let mut prefs = DiscoverRows::default();
        assert_eq!(headings(&prefs), ["A", "B", "C", "D"]);
        prefs.hide("B");
        prefs.hide("B");
        assert_eq!(prefs.hidden, ["B"]);
        assert_eq!(headings(&prefs), ["A", "C", "D"]);
        prefs.order = vec!["Gone".to_owned()];
        prefs.move_row(&["A", "C", "D"], "D", true);
        assert_eq!(headings(&prefs), ["A", "D", "C"]);
        assert_eq!(
            prefs.order,
            ["A", "D", "C", "Gone"],
            "unloaded rows keep a place"
        );
        prefs.move_row(&["A", "D", "C"], "A", true);
        assert_eq!(
            headings(&prefs),
            ["A", "D", "C"],
            "the top row can't go higher"
        );
        prefs.hidden.clear();
        assert_eq!(
            headings(&prefs),
            ["A", "D", "C", "B"],
            "unlisted rows follow"
        );
    }

    #[test]
    fn builds_titles_from_addon_meta() -> anyhow::Result<()> {
        let meta: Meta = serde_json::from_str(
            r#"{"id": "tt1632701", "type": "series", "name": "Suits", "releaseInfo": "2011-2019", "imdbRating": "8.4",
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
        assert_eq!(metadata.rating, Some(8.4));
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

    #[test]
    fn an_addons_running_time_is_read_however_it_is_written() {
        assert_eq!(runtime_minutes("136 min"), Some(136));
        assert_eq!(runtime_minutes("2h 16min"), Some(136));
        assert_eq!(runtime_minutes("136"), Some(136));
        assert_eq!(runtime_minutes("2h"), Some(120));
        assert_eq!(runtime_minutes(""), None);
        assert_eq!(runtime_minutes("N/A"), None);
    }

    #[test]
    fn a_title_not_wanted_is_known_by_another_id_too() {
        let not = NotInterested {
            id: "tmdb:movie:1".to_owned(),
            name: "Sintel".to_owned(),
            year: Some(2010),
            kind: TitleKind::Movie,
            profile: String::new(),
        };
        let card = |id: &str, year| TitleCard {
            id: id.to_owned(),
            name: "SINTEL".to_owned(),
            year,
            kind: TitleKind::Movie,
            ..TitleCard::default()
        };
        assert!(not.is(&card("tmdb:movie:1", None)));
        assert!(not.is(&card("tt1727587", Some(2010))));
        assert!(!not.is(&card("tt9", Some(1999))));
    }
}
