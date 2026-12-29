//! Posters, backdrops and descriptions for titles.
//!
//! TMDB (themoviedb.org) is used with the viewer's own key from Settings, or else
//! the key built into release builds (`SAJILO_TMDB_KEY` at compile time). For a
//! series it also gives each episode's name and still. Without any key, or when
//! TMDB finds nothing, series come from TVmaze and films from Wikipedia. Results
//! are stored in the library so each title is looked up once.

use std::time::Duration;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

pub(crate) const API: &str = "https://api.themoviedb.org/3";
pub(crate) const IMAGES: &str = "https://image.tmdb.org/t/p";

/// TMDB key compiled into release builds; kept out of the source tree.
const BUILT_IN_TMDB_KEY: Option<&str> = option_env!("SAJILO_TMDB_KEY");

/// The TMDB key to use: the viewer's own when set, else the built-in one.
#[must_use]
pub fn tmdb_key(user_key: &str) -> Option<String> {
    [Some(user_key), BUILT_IN_TMDB_KEY]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|k| !k.is_empty())
        .map(str::to_owned)
}

/// Artwork and description for one title.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metadata {
    /// Official title.
    pub title: String,
    /// Short plot summary.
    pub overview: String,
    /// Portrait poster image URL.
    pub poster_url: Option<String>,
    /// Wide backdrop image URL.
    pub backdrop_url: Option<String>,
    /// The title drawn as its logo, on a transparent background.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    /// Release or first-air year.
    pub year: Option<u16>,
    /// Average rating out of 10.
    pub rating: Option<f32>,
    /// TMDB id, when the details came from TMDB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tmdb_id: Option<u64>,
    /// The `IMDb` id TMDB links it to, used to ask add-ons for streams.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imdb_id: Option<String>,
    /// Names and stills of a series' episodes, from TMDB.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub episodes: Vec<EpisodeMeta>,
    /// Top cast members, from TMDB.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cast: Vec<CastMember>,
    /// Similar / recommended titles, from TMDB.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommendations: Vec<RelatedTitle>,
    /// Optional `YouTube` trailer video key, from TMDB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailer_key: Option<String>,
    /// Trailers, scenes and making-of videos on `YouTube`, from TMDB, the best
    /// trailer first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<Extra>,
    /// Age rating (`PG-13`, `TV-Y7`), US first, from TMDB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certification: Option<String>,
    /// Genre names (`Animation`, `Drama`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    /// Original language code (`ja`, `en`), from TMDB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_language: Option<String>,
    /// A film's length in minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<u32>,
}

/// A short video about a title.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extra {
    /// Its name.
    pub name: String,
    /// `Trailer`, `Clip`, `Featurette`, `Behind the Scenes`, `Bloopers`…
    pub kind: String,
    /// `YouTube` video key.
    pub key: String,
}

/// Ratings that suit children, across the US and a few other systems.
const KIDS_RATINGS: &[&str] = &[
    "G", "PG", "TV-Y", "TV-Y7", "TV-Y7-FV", "TV-G", "TV-PG", "U", "0", "6", "7", "AL", "L",
];
/// Genres that make an unrated title fine for a Kids profile.
const KIDS_GENRES: &[&str] = &["Kids", "Family", "Animation", "Children"];

/// Whether a Kids profile may see a title: its rating says so, or, with no
/// rating, its genres do. Anything else is hidden.
#[must_use]
pub fn kids_allowed(certification: Option<&str>, genres: &[String]) -> bool {
    certification
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map_or_else(
            || {
                genres
                    .iter()
                    .any(|g| KIDS_GENRES.iter().any(|k| g.eq_ignore_ascii_case(k)))
            },
            |rating| KIDS_RATINGS.iter().any(|k| k.eq_ignore_ascii_case(rating)),
        )
}

/// The rating to show from TMDB's per-country list: the US one, else the
/// first given.
#[must_use]
pub fn pick_certification<'a>(
    ratings: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<String> {
    let mut first = None;
    for (country, rating) in ratings {
        let rating = rating.trim();
        if rating.is_empty() {
            continue;
        }
        if country == "US" {
            return Some(rating.to_owned());
        }
        first.get_or_insert(rating);
    }
    first.map(str::to_owned)
}

/// One cast member on a title page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CastMember {
    /// Actor's name.
    pub name: String,
    /// Character / role name.
    pub role: String,
    /// Portrait URL, when TMDB has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_url: Option<String>,
}

/// A recommended title for "More Like This".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RelatedTitle {
    /// Canonical id (`tmdb:movie:123` or `tmdb:tv:123`).
    pub id: String,
    /// `"movie"` or `"series"`.
    pub kind: String,
    /// Display title.
    pub title: String,
    /// Poster image URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poster_url: Option<String>,
    /// Release year.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<u16>,
    /// Average rating out of 10.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<f32>,
}

impl Metadata {
    /// The details of one episode, when known.
    #[must_use]
    pub fn episode(&self, season: u32, episode: u32) -> Option<&EpisodeMeta> {
        self.episodes
            .iter()
            .find(|e| e.season == season && e.episode == episode)
    }
}

/// One episode of a series, from TMDB.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EpisodeMeta {
    /// Season number.
    pub season: u32,
    /// Episode number within the season.
    pub episode: u32,
    /// The episode's title.
    pub name: String,
    /// A frame from the episode, 16:9.
    pub still_url: Option<String>,
    /// When it aired or airs: `2024-03-01`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aired: Option<String>,
    /// What happens in it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub overview: String,
    /// Its length in minutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<u32>,
    /// When it airs to the minute, from TVmaze: seconds since 1970, UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub airstamp: Option<i64>,
}

/// How far apart, in days, two sources may date the same episode. Streaming
/// comes a few days before television; further apart they number differently.
const SAME_EPISODE_DAYS: i64 = 8;

impl EpisodeMeta {
    /// The day it comes out, on the viewer's calendar, when it isn't out yet at
    /// `now` (seconds since 1970) on day `today`.
    #[must_use]
    pub fn comes_out(&self, now: i64, today: i64) -> Option<i64> {
        if let Some(stamp) = self.airstamp {
            let day = crate::calendar::local_time(stamp).map(|(day, _)| day)?;
            return (stamp > now).then_some(day);
        }
        let day = self.aired.as_deref().and_then(crate::calendar::day_of)?;
        (day > today).then_some(day)
    }

    /// [`Self::comes_out`], as of now.
    #[must_use]
    pub fn coming(&self) -> Option<i64> {
        let now = i64::try_from(crate::library::now_secs()).unwrap_or(i64::MAX);
        self.comes_out(now, crate::calendar::today())
    }

    /// Takes the exact time from TVmaze, and its day, unless the days are too
    /// far apart to mean the same episode.
    fn set_airstamp(&mut self, stamp: i64) {
        let Some((day, _)) = crate::calendar::local_time(stamp) else {
            return;
        };
        let listed = self.aired.as_deref().and_then(crate::calendar::day_of);
        if listed.is_some_and(|l| (l - day).abs() > SAME_EPISODE_DAYS) {
            return;
        }
        let (year, month, date) = crate::calendar::ymd(day);
        self.airstamp = Some(stamp);
        self.aired = Some(format!("{year:04}-{month:02}-{date:02}"));
    }
}

/// Exact air times of a series' episodes from TVmaze, found by its `IMDb` id:
/// `(season, episode, seconds since 1970)`.
///
/// # Errors
/// Fails on network errors, or when TVmaze doesn't know the series.
pub async fn tvmaze_airstamps(imdb_id: &str) -> anyhow::Result<Vec<(u32, u32, i64)>> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?;
    let show: serde_json::Value = client
        .get("https://api.tvmaze.com/lookup/shows")
        .query(&[("imdb", imdb_id)])
        .send()
        .await
        .context("contacting TVmaze")?
        .error_for_status()?
        .json()
        .await
        .context("reading TVmaze show")?;
    let Some(id) = show.get("id").and_then(serde_json::Value::as_u64) else {
        return Ok(Vec::new());
    };
    let episodes: serde_json::Value = client
        .get(format!("https://api.tvmaze.com/shows/{id}/episodes"))
        .send()
        .await
        .context("contacting TVmaze")?
        .error_for_status()?
        .json()
        .await
        .context("reading TVmaze episodes")?;
    Ok(parse_airstamps(&episodes))
}

/// `(season, episode, seconds since 1970)` of each episode in a TVmaze
/// episode list that has an air time.
fn parse_airstamps(body: &serde_json::Value) -> Vec<(u32, u32, i64)> {
    body.as_array()
        .map(|episodes| {
            episodes
                .iter()
                .filter_map(|e| {
                    let number = |field: &str| u32::try_from(e.get(field)?.as_u64()?).ok();
                    let stamp: jiff::Timestamp = e.get("airstamp")?.as_str()?.parse().ok()?;
                    Some((number("season")?, number("number")?, stamp.as_second()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Gives each of `episodes` its air time from `stamps`, where known.
pub fn apply_airstamps(episodes: &mut [EpisodeMeta], stamps: &[(u32, u32, i64)]) {
    for episode in episodes {
        if let Some(&(_, _, stamp)) = stamps
            .iter()
            .find(|(s, e, _)| *s == episode.season && *e == episode.episode)
        {
            episode.set_airstamp(stamp);
        }
    }
}

/// Keeps the air times `old` had for `new` episodes that came without one.
pub fn keep_airstamps(new: &mut [EpisodeMeta], old: &[EpisodeMeta]) {
    for episode in new.iter_mut().filter(|e| e.airstamp.is_none()) {
        let known = old
            .iter()
            .find(|o| o.season == episode.season && o.episode == episode.episode)
            .and_then(|o| o.airstamp);
        if let Some(stamp) = known {
            episode.set_airstamp(stamp);
        }
    }
}

/// Whether to search movies or TV shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A single film.
    Movie,
    /// A series.
    Tv,
}

#[derive(Deserialize)]
struct SearchResponse {
    results: Vec<SearchResult>,
}

#[derive(Deserialize)]
struct SearchResult {
    id: u64,
    title: Option<String>,
    name: Option<String>,
    #[serde(default)]
    overview: String,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    vote_average: Option<f32>,
}

/// Looks up a title on TMDB. Returns `Ok(None)` when nothing matches.
///
/// `api_key` can be a v3 API key or a v4 read access token.
///
/// # Errors
/// Fails on network errors or when TMDB rejects the key.
pub async fn lookup(
    api_key: &str,
    title: &str,
    year: Option<u16>,
    kind: Kind,
) -> anyhow::Result<Option<Metadata>> {
    let (path, year_param) = match kind {
        Kind::Movie => ("search/movie", "year"),
        Kind::Tv => ("search/tv", "first_air_date_year"),
    };
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?;
    let mut request = client
        .get(format!("{API}/{path}"))
        .query(&[("query", title), ("include_adult", "false")]);
    if let Some(year) = year {
        request = request.query(&[(year_param, year.to_string())]);
    }
    let response = authorize(request, api_key)
        .send()
        .await
        .context("contacting TMDB")?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        anyhow::bail!("TMDB rejected the API key; check it in Settings");
    }
    let body: SearchResponse = response
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB response")?;
    let Some(hit) = body.results.into_iter().next() else {
        return Ok(None);
    };
    let date = hit.release_date.or(hit.first_air_date).unwrap_or_default();
    Ok(Some(Metadata {
        title: hit.title.or(hit.name).unwrap_or_else(|| title.to_owned()),
        overview: hit.overview,
        poster_url: hit.poster_path.map(|p| format!("{IMAGES}/w342{p}")),
        backdrop_url: hit.backdrop_path.map(|p| format!("{IMAGES}/w1280{p}")),
        logo_url: None,
        year: date.get(..4).and_then(|y| y.parse().ok()),
        rating: hit.vote_average.filter(|r| *r > 0.0),
        tmdb_id: Some(hit.id),
        imdb_id: None,
        episodes: Vec::new(),
        cast: Vec::new(),
        recommendations: Vec::new(),
        trailer_key: None,
        extras: Vec::new(),
        certification: None,
        runtime: None,
        genres: Vec::new(),
        original_language: None,
    }))
}

/// The poster of a film or series known by its `TMDB` id.
///
/// # Errors
/// Fails on network errors or when TMDB rejects the key.
pub async fn poster(
    api_key: &str,
    kind: crate::library::TitleKind,
    tmdb_id: u64,
) -> anyhow::Result<Option<String>> {
    #[derive(Deserialize)]
    struct Details {
        poster_path: Option<String>,
    }
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?;
    let request = client.get(format!("{API}/{}/{tmdb_id}", kind.tmdb()));
    let details: Details = authorize(request, api_key)
        .send()
        .await
        .context("contacting TMDB")?
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB response")?;
    Ok(details.poster_path.map(|p| format!("{IMAGES}/w342{p}")))
}

#[derive(Deserialize)]
struct ExternalIds {
    imdb_id: Option<String>,
}

/// The `IMDb` id TMDB links a film or series to, if any.
///
/// # Errors
/// Fails on network errors or when TMDB rejects the key.
pub async fn lookup_imdb_id(
    api_key: &str,
    kind: Kind,
    tmdb_id: u64,
) -> anyhow::Result<Option<String>> {
    // An IMDb id never changes: found once (by a hover's pre-warm, say), the
    // click that follows doesn't ask TMDB again.
    static KNOWN: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashMap<(&'static str, u64), Option<String>>>,
    > = std::sync::LazyLock::new(std::sync::Mutex::default);
    let kind = match kind {
        Kind::Movie => "movie",
        Kind::Tv => "tv",
    };
    let known = || {
        KNOWN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if let Some(id) = known().get(&(kind, tmdb_id)) {
        return Ok(id.clone());
    }
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?;
    let request = client.get(format!("{API}/{kind}/{tmdb_id}/external_ids"));
    let ids: ExternalIds = authorize(request, api_key)
        .send()
        .await
        .context("contacting TMDB")?
        .error_for_status()?
        .json()
        .await
        .context("reading TMDB response")?;
    let imdb = ids
        .imdb_id
        .filter(|id| id.starts_with("tt") && id[2..].chars().all(|c| c.is_ascii_digit()));
    known().insert((kind, tmdb_id), imdb.clone());
    Ok(imdb)
}

/// Adds the key: a v3 API key as a query parameter, a v4 token as a bearer header.
pub(crate) fn authorize(
    request: reqwest::RequestBuilder,
    api_key: &str,
) -> reqwest::RequestBuilder {
    if api_key.len() > 40 {
        request.bearer_auth(api_key)
    } else {
        request.query(&[("api_key", api_key)])
    }
}

#[derive(Deserialize)]
struct SeasonResponse {
    #[serde(default)]
    episodes: Vec<SeasonEpisode>,
}

#[derive(Deserialize)]
struct SeasonEpisode {
    season_number: u32,
    episode_number: u32,
    #[serde(default)]
    name: String,
    still_path: Option<String>,
    air_date: Option<String>,
    #[serde(default)]
    overview: String,
    runtime: Option<u32>,
}

/// Names and stills for the episodes of `seasons` of the TMDB series `tv_id`.
/// Seasons TMDB does not know are skipped.
///
/// # Errors
/// Fails on network errors or when TMDB rejects the key.
pub async fn lookup_episodes(
    api_key: &str,
    tv_id: u64,
    seasons: &[u32],
) -> anyhow::Result<Vec<EpisodeMeta>> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?;
    let mut episodes = Vec::new();
    for season in seasons {
        let request = client.get(format!("{API}/tv/{tv_id}/season/{season}"));
        let response = authorize(request, api_key)
            .send()
            .await
            .context("contacting TMDB")?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        let body: SeasonResponse = response
            .error_for_status()?
            .json()
            .await
            .context("reading TMDB season")?;
        episodes.extend(body.episodes.into_iter().map(|e| EpisodeMeta {
            season: e.season_number,
            episode: e.episode_number,
            name: e.name,
            still_url: e.still_path.map(|p| format!("{IMAGES}/w500{p}")),
            aired: e.air_date.filter(|d| crate::calendar::day_of(d).is_some()),
            overview: e.overview.trim().to_owned(),
            runtime: e.runtime.filter(|&m| m > 0),
            airstamp: None,
        }));
    }
    Ok(episodes)
}

pub(crate) const USER_AGENT: &str = concat!("Sajilo/", env!("CARGO_PKG_VERSION"));

/// Looks up a title without an API key: TVmaze for series, Wikipedia for films.
/// Returns `Ok(None)` when nothing matches.
///
/// # Errors
/// Fails on network errors.
pub async fn lookup_free(
    title: &str,
    year: Option<u16>,
    kind: Kind,
) -> anyhow::Result<Option<Metadata>> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?;
    match kind {
        Kind::Tv => tvmaze(&client, title).await,
        Kind::Movie => {
            let mut pages = Vec::new();
            if let Some(year) = year {
                pages.push(format!("{title} ({year} film)"));
            }
            pages.push(format!("{title} (film)"));
            pages.push(title.to_owned());
            for page in pages {
                if let Some(found) = wikipedia(&client, &page, year).await? {
                    return Ok(Some(found));
                }
            }
            Ok(None)
        }
    }
}

async fn tvmaze(client: &reqwest::Client, title: &str) -> anyhow::Result<Option<Metadata>> {
    let response = client
        .get("https://api.tvmaze.com/singlesearch/shows")
        .query(&[("q", title)])
        .send()
        .await
        .context("contacting TVmaze")?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let body: serde_json::Value = response
        .error_for_status()?
        .json()
        .await
        .context("reading TVmaze response")?;
    Ok(parse_tvmaze(&body))
}

fn parse_tvmaze(body: &serde_json::Value) -> Option<Metadata> {
    let text = |v: &serde_json::Value| v.as_str().map(str::to_owned);
    let name = text(body.get("name")?)?;
    Some(Metadata {
        title: name,
        overview: body
            .get("summary")
            .and_then(serde_json::Value::as_str)
            .map(strip_tags)
            .unwrap_or_default(),
        poster_url: body
            .pointer("/image/original")
            .or_else(|| body.pointer("/image/medium"))
            .and_then(text),
        backdrop_url: None,
        year: body
            .get("premiered")
            .and_then(serde_json::Value::as_str)
            .and_then(|d| d.get(..4))
            .and_then(|y| y.parse().ok()),
        #[expect(clippy::cast_possible_truncation, reason = "a rating out of 10")]
        rating: body
            .pointer("/rating/average")
            .and_then(serde_json::Value::as_f64)
            .map(|r| r as f32),
        genres: body
            .get("genres")
            .and_then(serde_json::Value::as_array)
            .map(|g| g.iter().filter_map(text).collect())
            .unwrap_or_default(),
        ..Metadata::default()
    })
}

async fn wikipedia(
    client: &reqwest::Client,
    page: &str,
    year: Option<u16>,
) -> anyhow::Result<Option<Metadata>> {
    let url = format!(
        "https://en.wikipedia.org/api/rest_v1/page/summary/{}",
        crate::webseed::encode_segment(&page.replace(' ', "_"))
    );
    let response = client
        .get(url)
        .send()
        .await
        .context("contacting Wikipedia")?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let body: serde_json::Value = response
        .error_for_status()?
        .json()
        .await
        .context("reading Wikipedia response")?;
    Ok(parse_wikipedia(&body, year))
}

/// Accepts only pages that describe a film (and the right year, when known).
fn parse_wikipedia(body: &serde_json::Value, year: Option<u16>) -> Option<Metadata> {
    let description = body
        .get("description")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if body.get("type").and_then(serde_json::Value::as_str) == Some("disambiguation")
        || !description.contains("film")
    {
        return None;
    }
    if let Some(year) = year
        && !description.contains(&year.to_string())
    {
        return None;
    }
    let text = |pointer: &str| {
        body.pointer(pointer)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    Some(Metadata {
        title: text("/title").unwrap_or_default(),
        overview: text("/extract").unwrap_or_default(),
        poster_url: text("/originalimage/source").or_else(|| text("/thumbnail/source")),
        backdrop_url: None,
        year: year.or_else(|| {
            description
                .split(|c: char| !c.is_ascii_digit())
                .find(|w| w.len() == 4)
                .and_then(|y| y.parse().ok())
        }),
        rating: None,
        ..Metadata::default()
    })
}

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod kids_tests {
    use super::*;

    #[test]
    fn kids_see_rated_for_children_or_family_genres_only() {
        let none: [String; 0] = [];
        assert!(kids_allowed(Some("PG"), &none));
        assert!(kids_allowed(Some("tv-y7"), &none));
        assert!(!kids_allowed(Some("PG-13"), &["Animation".to_owned()]));
        assert!(!kids_allowed(Some("TV-MA"), &none));
        assert!(kids_allowed(None, &["Family".to_owned()]));
        assert!(kids_allowed(Some(" "), &["animation".to_owned()]));
        assert!(!kids_allowed(None, &["Drama".to_owned()]));
        assert!(!kids_allowed(None, &none));
    }

    #[test]
    fn picks_the_us_rating_first() {
        assert_eq!(
            pick_certification([("GB", "12A"), ("US", "PG-13")]),
            Some("PG-13".to_owned())
        );
        assert_eq!(
            pick_certification([("DE", ""), ("GB", "12A")]),
            Some("12A".to_owned())
        );
        assert_eq!(pick_certification([]), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_viewers_own_tmdb_key() {
        assert_eq!(tmdb_key("  mine ").as_deref(), Some("mine"));
        assert_eq!(tmdb_key("   "), BUILT_IN_TMDB_KEY.map(str::to_owned));
    }

    #[test]
    fn finds_episode_details() {
        let meta = Metadata {
            episodes: vec![EpisodeMeta {
                season: 3,
                episode: 7,
                name: "Moment of Truth".into(),
                ..EpisodeMeta::default()
            }],
            ..Metadata::default()
        };
        assert_eq!(
            meta.episode(3, 7).map(|e| e.name.as_str()),
            Some("Moment of Truth")
        );
        assert!(meta.episode(3, 8).is_none());
    }
    use serde_json::json;

    #[test]
    fn reads_tvmaze_air_times() {
        let body = serde_json::json!([
            {"season": 2, "number": 7, "airstamp": "2025-07-11T01:00:00+00:00"},
            {"season": 2, "number": 8, "airstamp": null},
        ]);
        assert_eq!(parse_airstamps(&body), [(2, 7, 1_752_195_600)]);
        let mut episodes = vec![
            EpisodeMeta {
                season: 2,
                episode: 7,
                ..EpisodeMeta::default()
            },
            EpisodeMeta {
                season: 2,
                episode: 8,
                ..EpisodeMeta::default()
            },
        ];
        apply_airstamps(&mut episodes, &parse_airstamps(&body));
        assert_eq!(episodes[0].airstamp, Some(1_752_195_600));
        let mut fresh = vec![EpisodeMeta {
            season: 2,
            episode: 7,
            ..EpisodeMeta::default()
        }];
        keep_airstamps(&mut fresh, &episodes);
        assert_eq!(fresh[0].airstamp, Some(1_752_195_600));
    }

    #[test]
    fn reads_tvmaze_shows() {
        let body = json!({"name": "Show", "summary": "<p>A <b>good</b> show.</p>", "premiered": "2008-01-20",
            "image": {"medium": "m.jpg", "original": "o.jpg"}, "rating": {"average": 9.1}});
        let found = parse_tvmaze(&body);
        assert_eq!(
            found.as_ref().map(|m| m.overview.as_str()),
            Some("A good show.")
        );
        assert_eq!(
            found.as_ref().and_then(|m| m.poster_url.as_deref()),
            Some("o.jpg")
        );
        assert_eq!(found.and_then(|m| m.year), Some(2008));
    }

    #[test]
    fn accepts_only_film_pages_from_wikipedia() {
        let film = json!({"type": "standard", "title": "Big Buck Bunny", "description": "2008 animated short film",
            "extract": "A short.", "thumbnail": {"source": "t.png"}});
        assert_eq!(
            parse_wikipedia(&film, Some(2008)).and_then(|m| m.poster_url),
            Some("t.png".to_owned())
        );
        assert!(parse_wikipedia(&film, Some(1999)).is_none());
        let other = json!({"type": "standard", "description": "Species of rabbit"});
        assert!(parse_wikipedia(&other, None).is_none());
    }

    #[test]
    fn an_episode_is_coming_until_its_time() {
        let day = crate::calendar::day_of("2027-01-01").unwrap_or_default();
        let listed = EpisodeMeta {
            season: 2,
            episode: 10,
            aired: Some("2027-01-03".to_owned()),
            ..EpisodeMeta::default()
        };
        assert_eq!(listed.comes_out(0, day), Some(day + 2));
        assert_eq!(listed.comes_out(0, day + 2), None);
        // Streaming comes two days before television: that day is shown.
        let stamp = 1_798_804_800;
        let mut timed = [listed.clone()];
        apply_airstamps(&mut timed, &[(2, 10, stamp)]);
        let local = crate::calendar::local_time(stamp).map(|(day, _)| day);
        assert_eq!(timed[0].comes_out(stamp - 1, day - 1), local);
        assert_eq!(timed[0].comes_out(stamp, day), None);
        // Months apart, it is another episode by the same number.
        let mut other = [listed.clone()];
        apply_airstamps(&mut other, &[(2, 10, stamp - 90 * 86_400)]);
        assert_eq!(other[0], listed);
    }
}
