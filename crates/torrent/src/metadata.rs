//! Optional posters, backdrops and descriptions from TMDB (themoviedb.org).
//!
//! Only used when the viewer adds their own free TMDB API key in Settings. Results
//! are stored in the library so each title is looked up once.

use std::time::Duration;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

const API: &str = "https://api.themoviedb.org/3";
const IMAGES: &str = "https://image.tmdb.org/t/p";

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
    /// Release or first-air year.
    pub year: Option<u16>,
    /// Average rating out of 10.
    pub rating: Option<f32>,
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
        .timeout(Duration::from_secs(10))
        .build()?;
    let mut request = client
        .get(format!("{API}/{path}"))
        .query(&[("query", title), ("include_adult", "false")]);
    if let Some(year) = year {
        request = request.query(&[(year_param, year.to_string())]);
    }
    request = if api_key.len() > 40 {
        request.bearer_auth(api_key)
    } else {
        request.query(&[("api_key", api_key)])
    };
    let response = request.send().await.context("contacting TMDB")?;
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
        year: date.get(..4).and_then(|y| y.parse().ok()),
        rating: hit.vote_average.filter(|r| *r > 0.0),
    }))
}
