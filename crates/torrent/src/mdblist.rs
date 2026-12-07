//! `MDBList` aggregated ratings (7-day local cache) and custom Home rows (`B4`).

use std::time::Duration;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::discovery::TitleCard;
use crate::library::TitleKind;

const MDBLIST_API: &str = "https://api.mdblist.com";
/// Cache TTL for `MDBList` ratings: 7 days to stay well under the 1,000 req/day free tier.
pub const CACHE_TTL_SECS: u64 = 7 * 86_400;

/// One rating source returned by `MDBList` (`imdb`, `tomatoes`, `metacritic`, etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MdblistRating {
    /// Source identifier (`imdb`, `tomatoes`, `audience`, `metacritic`, `letterboxd`, `trakt`).
    pub source: String,
    /// Raw score value (`8.4` on `IMDb`, `4.1` on Letterboxd, etc.).
    pub value: Option<f64>,
    /// Normalized 0–100 score.
    pub score: Option<u32>,
}

impl MdblistRating {
    /// Short human-readable pill label (e.g. `"IMDb 8.4"`, `"RT 94%"`, `"MC 82"`).
    #[must_use]
    pub fn pill_label(&self) -> Option<String> {
        let label = match self.source.as_str() {
            "imdb" => "IMDb",
            "tomatoes" => "RT",
            "audience" => "RT Audience",
            "metacritic" => "MC",
            "letterboxd" => "LB",
            "trakt" => "Trakt",
            _ => return None,
        };
        match (self.source.as_str(), self.value, self.score) {
            ("tomatoes" | "audience" | "trakt", _, Some(s)) if s > 0 => {
                Some(format!("{label} {s}%"))
            }
            ("metacritic", _, Some(s)) if s > 0 => Some(format!("{label} {s}")),
            (_, Some(v), _) if v > 0.0 => Some(format!("{label} {v:.1}")),
            (_, _, Some(s)) if s > 0 => Some(format!("{label} {s}")),
            _ => None,
        }
    }
}

/// Cached `MDBList` ratings for one title.
#[derive(Debug, Clone)]
pub struct MdblistCacheEntry {
    /// Aggregated ratings.
    pub ratings: Vec<MdblistRating>,
    /// Unix timestamp (seconds) when fetched.
    pub fetched_at: u64,
}

/// A custom `MDBList` list configured in Settings for Home/Discover rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MdblistList {
    /// List id or slug.
    pub id: String,
    /// Display row name on Home.
    pub name: String,
}

/// Returns true if a cached entry fetched at `fetched_at` is still within the 7-day TTL.
#[must_use]
pub const fn is_fresh(fetched_at: u64, now_secs: u64) -> bool {
    now_secs.saturating_sub(fetched_at) < CACHE_TTL_SECS
}

#[derive(Deserialize)]
struct MediaResponse {
    #[serde(default)]
    ratings: Vec<RawRating>,
}

#[derive(Deserialize)]
struct RawRating {
    #[serde(default)]
    source: String,
    value: Option<f64>,
    score: Option<u32>,
}

#[derive(Deserialize)]
struct RawListItem {
    id: Option<u64>,
    #[serde(default)]
    title: String,
    year: Option<u16>,
    #[serde(default)]
    mediatype: String,
    poster: Option<String>,
}

/// Parses `MDBList` `/tmdb/{kind}/{id}` JSON into [`MdblistRating`]s.
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_ratings_json(json: &str) -> anyhow::Result<Vec<MdblistRating>> {
    let raw: MediaResponse = serde_json::from_str(json).context("parsing MDBList ratings")?;
    Ok(raw
        .ratings
        .into_iter()
        .filter(|r| {
            matches!(
                r.source.as_str(),
                "imdb" | "tomatoes" | "audience" | "metacritic" | "letterboxd" | "trakt"
            )
        })
        .map(|r| MdblistRating {
            source: r.source,
            value: r.value,
            score: r.score,
        })
        .collect())
}

/// Parses `MDBList` `/lists/{id}/items` JSON into [`TitleCard`]s.
///
/// # Errors
/// Fails when the JSON is malformed.
pub fn parse_list_items_json(list_name: &str, json: &str) -> anyhow::Result<Vec<TitleCard>> {
    let items: Vec<RawListItem> = serde_json::from_str(json).context("parsing MDBList list")?;
    Ok(items
        .into_iter()
        .filter_map(|item| {
            let tmdb_id = item.id?;
            let kind = match item.mediatype.as_str() {
                "movie" => TitleKind::Movie,
                "show" | "series" => TitleKind::Series,
                _ => return None,
            };
            if item.title.trim().is_empty() {
                return None;
            }
            Some(TitleCard {
                id: format!("tmdb:{}:{tmdb_id}", kind.tmdb()),
                kind,
                name: item.title,
                year: item.year,
                poster: item.poster,
                overview: String::new(),
                source: list_name.to_owned(),
                rating: None,
            })
        })
        .collect())
}

fn http() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building MDBList HTTP client")
}

/// Fetches aggregated ratings for `tmdb_id` from `MDBList`.
///
/// # Errors
/// Fails when `MDBList` rejects the key or the network request fails.
pub async fn fetch_ratings(
    api_key: &str,
    kind: TitleKind,
    tmdb_id: u64,
) -> anyhow::Result<Vec<MdblistRating>> {
    let media = match kind {
        TitleKind::Movie => "movie",
        TitleKind::Series => "show",
    };
    let text = http()?
        .get(format!("{MDBLIST_API}/tmdb/{media}/{tmdb_id}"))
        .query(&[("apikey", api_key.trim())])
        .send()
        .await
        .context("contacting MDBList")?
        .error_for_status()
        .context("MDBList rejected the API key or request")?
        .text()
        .await?;
    parse_ratings_json(&text)
}

/// Fetches a custom `MDBList` list as [`TitleCard`]s for Home/Discover rows.
///
/// # Errors
/// Fails when `MDBList` rejects the request or the JSON is invalid.
pub async fn fetch_list(
    api_key: &str,
    list: &MdblistList,
) -> anyhow::Result<(String, Vec<TitleCard>)> {
    let text = http()?
        .get(format!("{MDBLIST_API}/lists/{}/items", list.id.trim()))
        .query(&[("apikey", api_key.trim())])
        .send()
        .await
        .context("fetching MDBList list")?
        .error_for_status()
        .context("MDBList rejected list request")?
        .text()
        .await?;
    let cards = parse_list_items_json(&list.name, &text)?;
    Ok((list.name.clone(), cards))
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_ratings_and_checks_7_day_ttl() {
        let sample = r#"{
            "ratings": [
                { "source": "imdb", "value": 8.4, "score": 84 },
                { "source": "tomatoes", "value": 94, "score": 94 },
                { "source": "metacritic", "value": 82, "score": 82 },
                { "source": "letterboxd", "value": 4.1, "score": 82 },
                { "source": "rogerebert", "value": 3.5, "score": 88 }
            ]
        }"#;
        let ratings = parse_ratings_json(sample).expect("parse ratings");
        assert_eq!(ratings.len(), 4);
        assert_eq!(ratings[0].pill_label().as_deref(), Some("IMDb 8.4"));
        assert_eq!(ratings[1].pill_label().as_deref(), Some("RT 94%"));
        assert_eq!(ratings[2].pill_label().as_deref(), Some("MC 82"));
        assert_eq!(ratings[3].pill_label().as_deref(), Some("LB 4.1"));

        assert!(is_fresh(1_000, 1_000 + CACHE_TTL_SECS - 1));
        assert!(!is_fresh(1_000, 1_000 + CACHE_TTL_SECS));
    }

    #[test]
    fn parses_custom_list_items() {
        let sample = r#"[
            {"id": 27205, "title": "Inception", "year": 2010, "mediatype": "movie", "poster": "https://img/1.jpg"},
            {"id": 1399, "title": "Game of Thrones", "year": 2011, "mediatype": "show"}
        ]"#;
        let cards = parse_list_items_json("Top Sci-Fi", sample).expect("parse list");
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].id, "tmdb:movie:27205");
        assert_eq!(cards[1].id, "tmdb:tv:1399");
    }
}
