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

/// Where a subtitle file shipped in a torrent ranks against the viewer's `languages`.
///
/// Read from its name (`Sintel.de.srt`, `English.srt`, `Subs/2_eng.srt`): the
/// index of the first language it names, else past the end. mpv turns on the
/// first external file it's given, so files go to it in this order.
#[must_use]
pub fn bundled_rank(path: &str, languages: &str) -> usize {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let tokens: Vec<String> = stem
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let wanted: Vec<String> = languages
        .split(',')
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty())
        .collect();
    wanted
        .iter()
        .position(|w| {
            tokens.iter().any(|t| {
                t == w
                    || ((2..=3).contains(&t.len())
                        && w.len() <= 3
                        && w.get(..2).is_some_and(|p| t.starts_with(p)))
            })
        })
        .unwrap_or(wanted.len())
}

/// Whether the file already has a subtitle track in one of `languages`.
///
/// Forced tracks (only the foreign-language lines) don't count; an unlabelled
/// track does, as it may well be in the right language. Nothing is missing when
/// no language is wanted.
#[must_use]
pub fn has_wanted_track(tracks: &[crate::player::Track], languages: &str) -> bool {
    languages.split(',').all(|l| l.trim().is_empty())
        || tracks.iter().any(|t| {
            t.kind == crate::player::TrackKind::Subtitle
                && !t.forced
                && (t.lang.is_empty() || wanted_language(&t.lang, languages))
        })
}

/// The hit to load for a video from release `release`: in the first of
/// `languages` that any hit has, then made for the most similar release, then
/// not for the hard of hearing, then the most downloaded.
#[must_use]
pub fn pick_best<'a>(
    hits: &'a [SubtitleHit],
    release: &str,
    languages: &str,
) -> Option<&'a SubtitleHit> {
    let wanted: Vec<&str> = languages
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let ours = release_tokens(release);
    hits.iter()
        .filter_map(|hit| {
            let order = if wanted.is_empty() {
                0
            } else {
                wanted
                    .iter()
                    .position(|w| wanted_language(&hit.language, w))?
            };
            let shared = release_tokens(&hit.release)
                .iter()
                .filter(|t| ours.contains(t))
                .count();
            Some((order, std::cmp::Reverse(shared), hit))
        })
        .min_by_key(|(order, shared, hit)| {
            (
                *order,
                *shared,
                hit.hearing_impaired,
                std::cmp::Reverse(hit.downloads),
            )
        })
        .map(|(_, _, hit)| hit)
}

/// The lowercase words of a release name worth comparing (`1080p`, `web`, `ntb`).
fn release_tokens(release: &str) -> Vec<String> {
    release
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 3)
        .map(str::to_ascii_lowercase)
        .collect()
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
    /// The film's or series' IMDB id (`tt…`); searched instead of `text` when given.
    pub imdb_id: Option<String>,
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
    let mut params: Vec<(&str, String)> = vec![("order_by", "download_count".to_owned())];
    let imdb = query
        .imdb_id
        .as_deref()
        .and_then(|id| id.strip_prefix("tt"))
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map(|n| n.trim_start_matches('0').to_owned());
    match imdb {
        // An episode's own IMDb id is rarely known; its series' one is.
        Some(id) if query.season.is_some() => params.push(("parent_imdb_id", id)),
        Some(id) => params.push(("imdb_id", id)),
        None => params.push(("query", query.text.clone())),
    }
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

const SUBDL_API: &str = "https://api.subdl.com/api/v1/subtitles";
const SUBDL_DL: &str = "https://dl.subdl.com";

/// Searches `SubDL` (`api.subdl.com`, 2,000 req/day free) using the viewer's API key.
///
/// # Errors
/// Fails when the network request fails or `SubDL` rejects the key.
pub async fn search_subdl(
    api_key: &str,
    query: &SubtitleQuery,
) -> anyhow::Result<Vec<SubtitleHit>> {
    let mut params: Vec<(&str, String)> = vec![
        ("api_key", api_key.trim().to_owned()),
        ("subs_per_page", "30".to_owned()),
    ];
    let kind = if query.season.is_some() || query.episode.is_some() {
        "tv"
    } else {
        "movie"
    };
    params.push(("type", kind.to_owned()));
    if let Some(imdb) = &query.imdb_id {
        params.push(("imdb_id", imdb.clone()));
    } else if !query.text.is_empty() {
        params.push(("film_name", query.text.clone()));
    }
    if let Some(season) = query.season {
        params.push(("season_number", season.to_string()));
    }
    if let Some(episode) = query.episode {
        params.push(("episode_number", episode.to_string()));
    }
    let langs = normalize_languages(&query.languages).to_ascii_uppercase();
    if !langs.is_empty() {
        params.push(("languages", langs));
    }
    let response = client()?
        .get(SUBDL_API)
        .query(&params)
        .send()
        .await
        .context("contacting SubDL")?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED
        || response.status() == reqwest::StatusCode::FORBIDDEN
    {
        anyhow::bail!("SubDL rejected the API key; check it in Settings");
    }
    let body: Value = response
        .error_for_status()?
        .json()
        .await
        .context("reading SubDL results")?;
    Ok(parse_subdl_results(&body))
}

/// Parses a `SubDL` JSON response into [`SubtitleHit`] entries.
#[must_use]
pub fn parse_subdl_results(body: &Value) -> Vec<SubtitleHit> {
    if body.get("status").and_then(Value::as_bool) == Some(false) {
        return Vec::new();
    }
    let Some(items) = body.get("subtitles").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let raw_url = item.get("url").and_then(Value::as_str)?.trim();
            if raw_url.is_empty() {
                return None;
            }
            let full_url = if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
                raw_url.to_owned()
            } else if raw_url.starts_with('/') {
                format!("{SUBDL_DL}{raw_url}")
            } else {
                format!("{SUBDL_DL}/{raw_url}")
            };
            let release = item
                .get("release_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let file_name = item
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("subtitle.srt")
                .to_owned();
            let lang = item
                .get("lang")
                .and_then(Value::as_str)
                .or_else(|| item.get("language").and_then(Value::as_str))
                .unwrap_or("en")
                .to_owned();
            let hi = item.get("hi").and_then(Value::as_bool).unwrap_or(false);
            let id = -1_000_000 - i64::try_from(idx).unwrap_or(0);
            Some(SubtitleHit {
                file_id: id,
                file_name,
                release,
                language: lang,
                downloads: 0,
                hearing_impaired: hi,
                source: "SubDL".to_owned(),
                url: Some(full_url),
            })
        })
        .collect()
}

/// Downloads a subtitle from `hit.url` (extracting the first `.srt`/`.ass`/`.vtt` if zipped).
///
/// # Errors
/// Fails on network errors, invalid ZIP payload, or disk write errors.
pub async fn download_url(hit: &SubtitleHit, dir: &Path) -> anyhow::Result<PathBuf> {
    let url = hit.url.as_deref().context("subtitle has no download URL")?;
    let bytes = client()?
        .get(url)
        .send()
        .await
        .context("downloading subtitle")?
        .error_for_status()?
        .bytes()
        .await?;
    let (ext, payload) = if bytes.starts_with(b"PK\x03\x04") {
        extract_first_subtitle_from_zip(&bytes)
            .context("SubDL archive did not contain an .srt, .ass, or .vtt file")?
    } else {
        let ext = Path::new(&hit.file_name)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "srt" | "ass" | "ssa" | "vtt"
                )
            })
            .unwrap_or("srt")
            .to_owned();
        (ext, bytes.to_vec())
    };
    tokio::fs::create_dir_all(dir).await?;
    let mut name_with_ext = hit.file_name.clone();
    if !name_with_ext.ends_with(&format!(".{ext}")) {
        name_with_ext.push('.');
        name_with_ext.push_str(&ext);
    }
    let path = dir.join(safe_file_name(&name_with_ext, &hit.language, hit.file_id));
    tokio::fs::write(&path, &payload)
        .await
        .with_context(|| format!("saving {}", path.display()))?;
    Ok(path)
}

/// Extracts the first `.srt`, `.ass`, `.ssa`, or `.vtt` file from a ZIP buffer.
#[must_use]
pub fn extract_first_subtitle_from_zip(zip: &[u8]) -> Option<(String, Vec<u8>)> {
    use std::io::Read as _;
    let mut pos = 0_usize;
    while pos + 30 <= zip.len() {
        if &zip[pos..pos + 4] != b"PK\x03\x04" {
            break;
        }
        let method = u16::from_le_bytes([zip[pos + 8], zip[pos + 9]]);
        let comp_size =
            u32::from_le_bytes([zip[pos + 18], zip[pos + 19], zip[pos + 20], zip[pos + 21]])
                as usize;
        let name_len = u16::from_le_bytes([zip[pos + 26], zip[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([zip[pos + 28], zip[pos + 29]]) as usize;
        let name_start = pos + 30;
        let data_start = name_start.checked_add(name_len)?.checked_add(extra_len)?;
        let data_end = data_start.checked_add(comp_size)?;
        if data_end > zip.len() {
            break;
        }
        let name = String::from_utf8_lossy(&zip[name_start..name_start + name_len]);
        let ext = Path::new(name.as_ref())
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if let Some(ext) = ext
            && matches!(ext.as_str(), "srt" | "ass" | "ssa" | "vtt")
        {
            let slice = &zip[data_start..data_end];
            let decoded = match method {
                0 => Some(slice.to_vec()),
                8 => {
                    let mut out = Vec::new();
                    let mut dec = flate2::read::DeflateDecoder::new(slice);
                    dec.read_to_end(&mut out).ok().map(|_| out)
                }
                _ => None,
            };
            if let Some(data) = decoded {
                return Some((ext, data));
            }
        }
        pos = data_end;
    }
    None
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
    #[test]
    fn ranks_bundled_subtitles_by_the_viewers_languages() {
        let wanted = "en,eng,english";
        let mut files = [
            "Sintel/Sintel.de.srt",
            "Sintel/Sintel.en.srt",
            "Sintel/Sintel.es.srt",
        ];
        files.sort_by_key(|f| super::bundled_rank(f, wanted));
        assert_eq!(files[0], "Sintel/Sintel.en.srt");
        assert_eq!(super::bundled_rank("Subs/2_English.srt", wanted), 2);
        assert_eq!(super::bundled_rank("Subs/3_eng.srt", wanted), 0);
        assert_eq!(super::bundled_rank("Show.S01E02.srt", wanted), 3);
        // A longer word that merely starts like a code isn't a language.
        assert_eq!(super::bundled_rank("Encore.srt", wanted), 3);
    }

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

    fn track(lang: &str, forced: bool) -> crate::player::Track {
        crate::player::Track {
            id: 1,
            kind: crate::player::TrackKind::Subtitle,
            lang: lang.to_owned(),
            title: String::new(),
            codec: "subrip".to_owned(),
            forced,
            external: false,
            external_filename: None,
            selected: false,
            secondary: false,
        }
    }

    #[test]
    #[expect(
        clippy::cast_possible_truncation,
        clippy::expect_used,
        reason = "small test payload fits in u16/u32"
    )]
    fn parses_subdl_json_and_extracts_stored_zip() {
        let body = json!({
            "status": true,
            "subtitles": [
                {
                    "release_name": "Show.S01E01.1080p.WEB",
                    "name": "Show.S01E01.srt",
                    "lang": "EN",
                    "url": "/subtitle/12345.zip",
                    "hi": true
                }
            ]
        });
        let hits = parse_subdl_results(&body);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source, "SubDL");
        assert_eq!(
            hits[0].url.as_deref(),
            Some("https://dl.subdl.com/subtitle/12345.zip")
        );
        assert!(hits[0].hearing_impaired);

        // Minimal stored ZIP (method 0) containing `ep1.srt`.
        let name = b"ep1.srt";
        let payload = b"1\n00:00:01,000 --> 00:00:02,000\nHi\n";
        let mut zip = Vec::new();
        zip.extend_from_slice(b"PK\x03\x04");
        zip.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(name);
        zip.extend_from_slice(payload);
        let (ext, extracted) = extract_first_subtitle_from_zip(&zip).expect("zip extracts");
        assert_eq!(ext, "srt");
        assert_eq!(extracted, payload);
    }

    #[test]
    fn notices_missing_subtitle_languages() {
        assert!(!has_wanted_track(&[], "en"));
        assert!(has_wanted_track(&[track("eng", false)], "en,eng"));
        assert!(
            !has_wanted_track(&[track("eng", true)], "en"),
            "forced only"
        );
        assert!(!has_wanted_track(&[track("jpn", false)], "en"));
        assert!(
            has_wanted_track(&[track("", false)], "en"),
            "unlabelled counts"
        );
        assert!(has_wanted_track(&[], " "), "nothing wanted");
    }

    #[test]
    fn picks_the_best_subtitle() {
        let hit = |id, lang: &str, release: &str, downloads, hi| SubtitleHit {
            file_id: id,
            language: lang.to_owned(),
            release: release.to_owned(),
            downloads,
            hearing_impaired: hi,
            ..SubtitleHit::default()
        };
        let hits = [
            hit(1, "es", "Suits.S04E02.1080p.WEB.h264-NTb", 9000, false),
            hit(2, "en", "Suits.S04E02.HDTV.x264-KILLERS", 5000, false),
            hit(3, "en", "Suits.S04E02.1080p.WEB.h264-NTb", 100, true),
            hit(4, "en", "Suits.S04E02.1080p.WEB.h264-NTb", 90, false),
        ];
        let release = "Suits.S04E02.1080p.WEB.h264-NTb.mkv";
        let best = |langs| pick_best(&hits, release, langs).map(|h| h.file_id);
        assert_eq!(best("en,es"), Some(4), "same release, not SDH");
        assert_eq!(best("es,en"), Some(1), "language order first");
        assert_eq!(best("fr"), None);
        assert_eq!(
            best(""),
            Some(1),
            "any language: same release, most downloaded"
        );
    }
}
