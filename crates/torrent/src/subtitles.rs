//! Searching and downloading subtitles from OpenSubtitles (opensubtitles.com), and
//! gathering the ones the viewer's Stremio add-ons offer.
//!
//! Needs the viewer's own free API key. Requests identify the app generically
//! (`Sajilo v0.1`) and carry no personal details.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context as _;
use serde_json::{Value, json};

const API: &str = "https://api.opensubtitles.com/api/v1";
const USER_AGENT: &str = concat!("Sajilo v", env!("CARGO_PKG_VERSION"));

/// One subtitle found by a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtitleHit {
    /// OpenSubtitles file id, used to download it.
    pub file_id: i64,
    /// File name as uploaded.
    pub file_name: String,
    /// Release the subtitle was made for, e.g. `Show.S01E02.1080p.WEB`.
    pub release: String,
    /// Language code such as `en`.
    pub language: String,
    /// Times it was downloaded; a rough quality signal.
    pub downloads: u64,
    /// Includes descriptions of sounds for the hard of hearing.
    pub hearing_impaired: bool,
    /// Where it came from: OpenSubtitles, or an add-on's name.
    pub source: String,
    /// A direct link, for an add-on's subtitle; OpenSubtitles ones are downloaded by id.
    pub url: Option<String>,
}

/// An add-on to ask for subtitles.
#[derive(Debug, Clone)]
pub struct AddonSource {
    /// Name shown as the source.
    pub name: String,
    /// Base URL.
    pub base: String,
    /// May be on the local network.
    pub allow_local: bool,
}

/// Subtitles from every add-on for one video (`tt…` or `tt…:1:2`).
///
/// Keeps only `languages` (comma separated, two- or three-letter codes; empty keeps all).
/// Add-ons that fail are skipped. Hits get negative ids so they never clash with
/// OpenSubtitles file ids.
pub async fn from_addons(
    addons: Vec<AddonSource>,
    kind: &str,
    video_id: &str,
    languages: &str,
) -> Vec<SubtitleHit> {
    let mut jobs: tokio::task::JoinSet<Vec<(String, crate::addon::Subtitle)>> =
        tokio::task::JoinSet::new();
    for addon in addons {
        let (kind, video_id) = (kind.to_owned(), video_id.to_owned());
        jobs.spawn(async move {
            let target = crate::addon::client::Target {
                base: &addon.base,
                allow_local: addon.allow_local,
            };
            let asked = target.subtitles(&kind, &video_id, &[]);
            match tokio::time::timeout(Duration::from_secs(15), asked).await {
                Ok(Ok(found)) => found.into_iter().map(|s| (addon.name.clone(), s)).collect(),
                Ok(Err(e)) => {
                    tracing::warn!(addon = %addon.name, error = %e, "add-on subtitles");
                    Vec::new()
                }
                Err(_) => Vec::new(),
            }
        });
    }
    let mut found = Vec::new();
    while let Some(done) = jobs.join_next().await {
        found.extend(done.unwrap_or_default());
    }
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter(|(_, s)| wanted_language(&s.lang, languages) && seen.insert(s.url.clone()))
        .zip(1i64..)
        .map(|((source, s), n)| SubtitleHit {
            file_id: -n,
            file_name: format!("{source} {}", s.lang),
            release: s.id.clone(),
            language: s.lang.clone(),
            downloads: 0,
            hearing_impaired: false,
            source,
            url: Some(s.url),
        })
        .collect()
}

/// Whether a subtitle in `lang` (`en`, `eng`, `pt-BR`) matches the viewer's list.
fn wanted_language(lang: &str, languages: &str) -> bool {
    let wanted: Vec<String> = languages
        .split(',')
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty())
        .collect();
    if wanted.is_empty() {
        return true;
    }
    let lang = lang.to_ascii_lowercase();
    let prefix = |s: &str| s.get(..2).map(str::to_owned).unwrap_or_default();
    wanted
        .iter()
        .any(|w| *w == lang || prefix(w) == prefix(&lang))
}

/// What to search for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubtitleQuery {
    /// Free text: a title or release name.
    pub text: String,
    /// Comma-separated language codes, e.g. `en,es`.
    pub languages: String,
    /// Season number, for episodes.
    pub season: Option<u32>,
    /// Episode number, for episodes.
    pub episode: Option<u32>,
}

fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()?)
}

/// Searches OpenSubtitles, most downloaded first.
///
/// # Errors
/// Fails on network errors or when the key is rejected.
pub async fn search(api_key: &str, query: &SubtitleQuery) -> anyhow::Result<Vec<SubtitleHit>> {
    let mut params: Vec<(&str, String)> = vec![
        ("query", query.text.clone()),
        ("order_by", "download_count".to_owned()),
    ];
    let languages = normalize_languages(&query.languages);
    if !languages.is_empty() {
        params.push(("languages", languages));
    }
    if let Some(season) = query.season {
        params.push(("season_number", season.to_string()));
    }
    if let Some(episode) = query.episode {
        params.push(("episode_number", episode.to_string()));
    }
    let response = client()?
        .get(format!("{API}/subtitles"))
        .header("Api-Key", api_key)
        .query(&params)
        .send()
        .await
        .context("contacting OpenSubtitles")?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED
        || response.status() == reqwest::StatusCode::FORBIDDEN
    {
        anyhow::bail!("OpenSubtitles rejected the API key; check it in Settings");
    }
    let body: Value = response
        .error_for_status()?
        .json()
        .await
        .context("reading OpenSubtitles results")?;
    Ok(parse_results(&body))
}

/// Downloads one subtitle into `dir` and returns its path.
///
/// # Errors
/// Fails on network errors, the daily download limit, or a write error.
pub async fn download(api_key: &str, hit: &SubtitleHit, dir: &Path) -> anyhow::Result<PathBuf> {
    let client = client()?;
    let response = client
        .post(format!("{API}/download"))
        .header("Api-Key", api_key)
        .json(&json!({ "file_id": hit.file_id }))
        .send()
        .await
        .context("contacting OpenSubtitles")?;
    if response.status() == reqwest::StatusCode::NOT_ACCEPTABLE {
        anyhow::bail!("OpenSubtitles daily download limit reached; try again tomorrow");
    }
    let body: Value = response.error_for_status()?.json().await?;
    let link = body
        .get("link")
        .and_then(Value::as_str)
        .context("OpenSubtitles gave no download link")?;
    let bytes = client
        .get(link)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    tokio::fs::create_dir_all(dir).await?;
    let path = dir.join(safe_file_name(&hit.file_name, &hit.language, hit.file_id));
    tokio::fs::write(&path, &bytes)
        .await
        .with_context(|| format!("saving {}", path.display()))?;
    Ok(path)
}

fn parse_results(body: &Value) -> Vec<SubtitleHit> {
    let Some(items) = body.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let attrs = item.get("attributes")?;
            let file = attrs.get("files")?.as_array()?.first()?;
            Some(SubtitleHit {
                file_id: file.get("file_id")?.as_i64()?,
                file_name: file
                    .get("file_name")
                    .and_then(Value::as_str)
                    .unwrap_or("subtitle.srt")
                    .to_owned(),
                release: attrs
                    .get("release")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                language: attrs
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                downloads: attrs
                    .get("download_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                hearing_impaired: attrs
                    .get("hearing_impaired")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                source: "OpenSubtitles".to_owned(),
                url: None,
            })
        })
        .collect()
}

/// OpenSubtitles wants two-letter codes, lowercase, comma separated, sorted.
fn normalize_languages(languages: &str) -> String {
    let mut codes: Vec<String> = languages
        .split(',')
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| l.len() == 2 && l.chars().all(|c| c.is_ascii_alphabetic()))
        .collect();
    codes.sort();
    codes.dedup();
    codes.join(",")
}

/// A file name mpv can read the language from (`name.en.srt`), safe for any filesystem.
fn safe_file_name(name: &str, language: &str, file_id: i64) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let ext = name.rsplit_once('.').map_or("srt", |(_, ext)| ext);
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '.'
            }
        })
        .take(80)
        .collect();
    let language = if language
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        language
    } else {
        "und"
    };
    format!("{clean}.{file_id}.{language}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_results() {
        let body = json!({"data": [
            {"attributes": {"language": "en", "release": "Show.S01E02.WEB", "download_count": 1200, "hearing_impaired": false,
                "files": [{"file_id": 42, "file_name": "Show.S01E02.WEB.srt"}]}},
            {"attributes": {"language": "fr", "files": []}}
        ]});
        let hits = parse_results(&body);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].file_id, 42);
        assert_eq!(hits[0].downloads, 1200);
        assert_eq!(hits[0].language, "en");
    }

    #[test]
    fn matches_two_and_three_letter_languages() {
        assert!(wanted_language("eng", "en,es"));
        assert!(wanted_language("pt-BR", "pt"));
        assert!(!wanted_language("fre", "en,es"));
        assert!(wanted_language("fre", ""));
    }

    #[test]
    fn normalizes_languages() {
        assert_eq!(normalize_languages("EN, es,eng,english,es"), "en,es");
        assert_eq!(normalize_languages(""), "");
    }

    #[test]
    fn makes_safe_file_names() {
        assert_eq!(
            safe_file_name("My Show: S1/E2.srt", "en", 7),
            "My.Show..S1.E2.7.en.srt"
        );
        assert_eq!(safe_file_name("x.ass", "../bad", 1), "x.1.und.ass");
    }
}
