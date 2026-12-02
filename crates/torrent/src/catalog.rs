//! Browsing openly licensed films on the Internet Archive.
//!
//! Searches are limited to the Archive's curated film collections (public-domain
//! features, classic TV, cartoons and the like) and to Blender's openly licensed
//! films. Every Archive item comes with a `.torrent`, which Sajilo streams like any
//! other torrent.

use std::time::Duration;

use anyhow::Context as _;
use serde_json::Value;

const SEARCH: &str = "https://archive.org/advancedsearch.php";

/// Curated Archive collections of public-domain and openly licensed video.
const OPEN_COLLECTIONS: &str = "collection:(feature_films OR Film_Noir OR SciFi_Horror OR silent_films OR Comedy_Films OR animationandcartoons OR classic_cartoons OR classic_tv)";

/// One playable item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItem {
    /// Archive identifier.
    pub id: String,
    /// Title.
    pub title: String,
    /// Year, when the item has one.
    pub year: Option<u16>,
    /// Description with HTML tags removed.
    pub description: String,
    /// Thumbnail image URL.
    pub poster_url: String,
    /// The item's `.torrent` URL.
    pub torrent_url: String,
}

/// A themed row of items for the Discover page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf {
    /// Row heading.
    pub title: String,
    /// Items, most downloaded first.
    pub items: Vec<CatalogItem>,
}

/// The rows shown before the viewer searches: (heading, Archive query).
const SHELVES: &[(&str, &str)] = &[
    ("Most watched classics", "collection:(feature_films)"),
    (
        "Blender open movies",
        "creator:(\"Blender Foundation\") AND mediatype:(movies)",
    ),
    ("Film noir", "collection:(Film_Noir)"),
    ("Sci-fi & horror", "collection:(SciFi_Horror)"),
    ("Silent era", "collection:(silent_films)"),
    (
        "Cartoons",
        "collection:(classic_cartoons OR animationandcartoons)",
    ),
    ("Classic TV", "collection:(classic_tv)"),
];

/// Fetches all Discover rows. Rows that fail or come back empty are left out.
///
/// # Errors
/// Fails only when every row fails, with the first error.
pub async fn shelves() -> anyhow::Result<Vec<Shelf>> {
    let tasks: Vec<_> = SHELVES
        .iter()
        .map(|(title, query)| {
            let (title, query) = ((*title).to_owned(), (*query).to_owned());
            tokio::spawn(async move { (title, query_archive(&query, 24).await) })
        })
        .collect();
    let mut shelves = Vec::new();
    let mut first_error = None;
    for task in tasks {
        match task.await {
            Ok((title, Ok(items))) if !items.is_empty() => shelves.push(Shelf { title, items }),
            Ok((_, Err(e))) => {
                first_error.get_or_insert(e);
            }
            Err(e) => {
                first_error.get_or_insert_with(|| e.into());
            }
            Ok(_) => {}
        }
    }
    match (shelves.is_empty(), first_error) {
        (true, Some(e)) => Err(e),
        _ => Ok(shelves),
    }
}

/// Searches the open collections and Blender's films for `text`.
///
/// # Errors
/// Fails on network errors or an unexpected response.
pub async fn search(text: &str) -> anyhow::Result<Vec<CatalogItem>> {
    let terms = sanitize(text);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let query = format!(
        "({terms}) AND mediatype:(movies) AND ({OPEN_COLLECTIONS} OR creator:(\"Blender Foundation\"))"
    );
    query_archive(&query, 60).await
}

/// Keeps only letters, digits and spaces so viewer input can't change the query syntax.
fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

async fn query_archive(query: &str, rows: usize) -> anyhow::Result<Vec<CatalogItem>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()?;
    let rows = rows.to_string();
    let body: Value = client
        .get(SEARCH)
        .query(&[
            ("q", query),
            ("fl[]", "identifier"),
            ("fl[]", "title"),
            ("fl[]", "year"),
            ("fl[]", "description"),
            ("sort[]", "downloads desc"),
            ("rows", rows.as_str()),
            ("page", "1"),
            ("output", "json"),
        ])
        .send()
        .await
        .context("contacting the Internet Archive")?
        .error_for_status()?
        .json()
        .await
        .context("reading Internet Archive results")?;
    let docs = body
        .pointer("/response/docs")
        .and_then(Value::as_array)
        .context("unexpected Internet Archive response")?;
    Ok(docs.iter().filter_map(parse_doc).collect())
}

fn parse_doc(doc: &Value) -> Option<CatalogItem> {
    let id = doc.get("identifier")?.as_str()?.to_owned();
    let title = text_field(doc.get("title")).unwrap_or_else(|| id.clone());
    let year = doc.get("year").and_then(|y| match y {
        Value::Number(n) => n.as_u64().and_then(|n| u16::try_from(n).ok()),
        Value::String(s) => s.get(..4)?.parse().ok(),
        _ => None,
    });
    let description = text_field(doc.get("description"))
        .map(|d| strip_html(&d))
        .unwrap_or_default();
    Some(CatalogItem {
        poster_url: format!("https://archive.org/services/img/{id}"),
        torrent_url: format!("https://archive.org/download/{id}/{id}_archive.torrent"),
        id,
        title,
        year,
        description,
    })
}

/// Archive fields are either a string or a list of strings.
fn text_field(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => items.first()?.as_str().map(str::to_owned),
        _ => None,
    }
}

fn strip_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sanitizes_query_syntax() {
        assert_eq!(sanitize("night of the) OR (x:*"), "night of the OR x");
        assert_eq!(sanitize("  "), "");
    }

    #[test]
    fn parses_archive_documents() {
        let doc = json!({
            "identifier": "night_of_the_living_dead",
            "title": "Night of the Living Dead",
            "year": "1968",
            "description": ["<p>A <b>classic</b> &amp; more</p>"]
        });
        let item = parse_doc(&doc);
        assert_eq!(
            item,
            Some(CatalogItem {
                id: "night_of_the_living_dead".into(),
                title: "Night of the Living Dead".into(),
                year: Some(1968),
                description: "A classic & more".into(),
                poster_url: "https://archive.org/services/img/night_of_the_living_dead".into(),
                torrent_url: "https://archive.org/download/night_of_the_living_dead/night_of_the_living_dead_archive.torrent".into(),
            })
        );
        assert_eq!(
            parse_doc(&json!({"identifier": "x", "year": 1920})).and_then(|i| i.year),
            Some(1920)
        );
        assert_eq!(parse_doc(&json!({"title": "no id"})), None);
    }
}
