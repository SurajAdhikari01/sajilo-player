//! Searching and downloading subtitles from OpenSubtitles (opensubtitles.com), and
//! gathering the ones the viewer's Stremio add-ons offer.
//!
//! Needs the viewer's own free API key. Requests identify the app generically
//! (`Sajilo v0.1`) and carry no personal details.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context as _;
use serde_json::{Value, json};

use crate::library::TitleKind;
use crate::player::language_key;

const API: &str = "https://api.opensubtitles.com/api/v1";
const USER_AGENT: &str = concat!("Sajilo v", env!("CARGO_PKG_VERSION"));

/// One subtitle found by a search.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    /// The episode it was looked for, to find in a season's archive.
    pub episode: Option<(u32, u32)>,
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
            episode: None,
        })
        .collect()
}

/// Whether a subtitle in `lang` (`en`, `eng`, `pt-BR`) matches the viewer's list.
fn wanted_language(lang: &str, languages: &str) -> bool {
    let lang = language_key(lang);
    let mut wanted = languages
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .peekable();
    wanted.peek().is_none() || wanted.any(|w| language_key(w) == lang)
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
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(language_key)
        .collect();
    wanted
        .iter()
        .position(|w| tokens.iter().any(|t| language_key(t) == *w))
        .unwrap_or(wanted.len())
}

/// The language a subtitle file's name ends with (`Show.S01E01.es.srt`), in
/// English. A word earlier in the name may belong to the title.
#[must_use]
pub fn named_language(name: &str) -> Option<String> {
    let (stem, _) = name.rsplit_once('.')?;
    let last = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .skip(1)
        .filter(|word| !["sdh", "cc", "forced"].contains(&word.to_ascii_lowercase().as_str()))
        .last()?;
    crate::player::language_title(last)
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

/// Where to search for subtitles.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    /// OpenSubtitles' key; empty when there is none.
    pub opensubtitles_key: String,
    /// `SubDL`'s key; empty when there is none.
    pub subdl_key: String,
    /// Add-ons, and what they know the video by: its kind and id.
    pub addons: Option<(TitleKind, String, Vec<AddonSource>)>,
}

impl Sources {
    /// Whether there is anywhere to search.
    #[must_use]
    pub fn any(&self) -> bool {
        !self.opensubtitles_key.is_empty()
            || !self.subdl_key.is_empty()
            || self.addons.as_ref().is_some_and(|(_, _, a)| !a.is_empty())
    }
}

/// Searches every source at once.
///
/// # Errors
/// Fails with the first source's reason when none of them found anything.
pub async fn search_everywhere(
    sources: Sources,
    query: &SubtitleQuery,
) -> anyhow::Result<Vec<SubtitleHit>> {
    let online = async {
        if sources.opensubtitles_key.is_empty() {
            Ok(Vec::new())
        } else {
            search_by_id_then_words(&sources.opensubtitles_key, query).await
        }
    };
    let subdl = async {
        if sources.subdl_key.is_empty() {
            Ok(Vec::new())
        } else {
            search_subdl(&sources.subdl_key, query).await
        }
    };
    let addons = async {
        match sources.addons.clone() {
            Some((kind, video_id, addons)) if !addons.is_empty() => {
                from_addons(addons, kind.stremio(), &video_id, &query.languages).await
            }
            _ => Vec::new(),
        }
    };
    let (online, subdl, addons) = tokio::join!(online, subdl, addons);
    let mut combined = Vec::new();
    let mut failed = None;
    for found in [online, subdl, Ok(addons)] {
        match found {
            Ok(hits) => combined.extend(hits),
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    match failed {
        Some(e) if combined.is_empty() => Err(e),
        _ => Ok(combined),
    }
}

/// Searches OpenSubtitles for exactly this title, or by its name when it has
/// nothing under the title's id.
async fn search_by_id_then_words(
    api_key: &str,
    query: &SubtitleQuery,
) -> anyhow::Result<Vec<SubtitleHit>> {
    let hits = search(api_key, query).await?;
    if !hits.is_empty() || query.imdb_id.is_none() {
        return Ok(hits);
    }
    let words = SubtitleQuery {
        imdb_id: None,
        ..query.clone()
    };
    search(api_key, &words).await
}

/// What to search for.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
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
    /// Whether it is a film or a series, when known.
    pub kind: Option<TitleKind>,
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
    let by_text = params.iter().any(|(name, _)| *name == "query");
    match query.kind {
        Some(TitleKind::Movie) => params.push(("type", "movie".to_owned())),
        Some(TitleKind::Series) => params.push(("type", "episode".to_owned())),
        None => {}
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
        .get(crate::endpoint::at(&format!("{API}/subtitles")))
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
    let mut body: Value = response
        .error_for_status()?
        .json()
        .await
        .context("reading OpenSubtitles results")?;
    if by_text {
        closest_first(&mut body, &query.text);
    }
    Ok(parse_results(&body))
}

/// Keeps the results that are for the title `text` names, when there are any:
/// the most downloaded "Dune" is no help to someone watching "Dune: Part Two".
fn closest_first(body: &mut Value, text: &str) {
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let wanted = words(text);
    let Some(items) = body.get_mut("data").and_then(Value::as_array_mut) else {
        return;
    };
    // 0: the same title. 1: a release with all its words. 2: something else.
    let distance = |item: &Value| {
        let feature = |name| {
            item.pointer(&format!("/attributes/feature_details/{name}"))
                .and_then(Value::as_str)
        };
        if ["title", "parent_title"]
            .into_iter()
            .filter_map(feature)
            .any(|title| words(title) == wanted)
        {
            return 0;
        }
        let release = item
            .pointer("/attributes/release")
            .and_then(Value::as_str)
            .map(words)
            .unwrap_or_default();
        if wanted.iter().all(|w| release.contains(w)) {
            1
        } else {
            2
        }
    };
    items.sort_by_cached_key(distance);
    let close = items.iter().filter(|item| distance(item) < 2).count();
    if close > 0 {
        items.truncate(close);
    }
}

/// Downloads one subtitle into `dir` and returns its path.
///
/// # Errors
/// Fails on network errors, the daily download limit, or a write error.
pub async fn download(api_key: &str, hit: &SubtitleHit, dir: &Path) -> anyhow::Result<PathBuf> {
    let client = client()?;
    let response = client
        .post(crate::endpoint::at(&format!("{API}/download")))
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
        .get(crate::endpoint::at(link))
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
    let kind = if query.season.is_some()
        || query.episode.is_some()
        || query.kind == Some(TitleKind::Series)
    {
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
        .get(crate::endpoint::at(SUBDL_API))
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
    let mut hits = parse_subdl_results(&body);
    for hit in &mut hits {
        hit.episode = query.season.zip(query.episode);
    }
    Ok(hits)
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
                episode: None,
            })
        })
        .collect()
}

/// Where the subtitles found for a video stay, so that resuming it brings the
/// same ones back without asking for them again.
fn kept_dir(dir: &Path) -> PathBuf {
    dir.join("kept")
}

/// `video` (a name for one file, the same each time) as the start of a file name.
fn kept_stem(video: &str) -> String {
    video
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(120)
        .collect()
}

/// The subtitles last kept for `video`; only in `language` when one is given.
#[must_use]
pub fn kept(dir: &Path, video: &str, language: Option<&str>) -> Option<PathBuf> {
    let stem = kept_stem(video);
    std::fs::read_dir(kept_dir(dir))
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let mut parts = name.to_str().unwrap_or_default().split('.');
            parts.next() == Some(stem.as_str())
                && parts
                    .next()
                    .is_some_and(|lang| language.is_none_or(|wanted| wanted_language(lang, wanted)))
        })
        .max_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok())
        .map(|entry| entry.path())
}

/// Every subtitle file kept for `video`, with its language, newest first.
#[must_use]
pub fn all_kept(dir: &Path, video: &str) -> Vec<(String, PathBuf)> {
    let stem = kept_stem(video);
    let mut found: Vec<_> = std::fs::read_dir(kept_dir(dir))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let mut parts = name.to_str()?.split('.');
            if parts.next() != Some(stem.as_str()) {
                return None;
            }
            let language = parts.next()?.to_owned();
            let at = entry.metadata().and_then(|m| m.modified()).ok();
            Some((at, language, entry.path()))
        })
        .collect();
    found.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    found.into_iter().map(|(_, l, p)| (l, p)).collect()
}

/// Downloads `hit` into `dir`. `allow_local`: its add-on may be on this network.
///
/// # Errors
/// Fails when its link isn't safe to open, or nothing usable comes back.
pub async fn fetch_hit(
    api_key: &str,
    hit: &SubtitleHit,
    allow_local: bool,
    dir: &Path,
) -> anyhow::Result<PathBuf> {
    let Some(url) = &hit.url else {
        return download(api_key, hit, dir).await;
    };
    let parsed =
        reqwest::Url::parse(url).map_err(|_| anyhow::anyhow!("the subtitle's link isn't valid"))?;
    crate::indexer::guard::check(&parsed, allow_local)
        .await
        .map_err(|e| anyhow::anyhow!("won't open that subtitle: {e}"))?;
    download_url(hit, dir).await
}

/// Keeps the subtitle file at `path` for `video`, in place of the one before.
///
/// # Errors
/// Fails when the file can't be copied.
pub fn keep(dir: &Path, video: &str, language: &str, path: &Path) -> anyhow::Result<()> {
    let language: String = language
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let language = if language.is_empty() {
        "und".to_owned()
    } else {
        language
    };
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("srt");
    let to = kept_dir(dir).join(format!("{}.{language}.{extension}", kept_stem(video)));
    std::fs::create_dir_all(kept_dir(dir))?;
    // Read and written rather than copied: the newest file is the one chosen
    // last, and a copy keeps the old date.
    std::fs::write(&to, std::fs::read(path)?).with_context(|| format!("saving {}", to.display()))
}

/// Downloads a subtitle from `hit.url`, taking the right file out of a ZIP.
///
/// # Errors
/// Fails on network errors, invalid ZIP payload, or disk write errors.
pub async fn download_url(hit: &SubtitleHit, dir: &Path) -> anyhow::Result<PathBuf> {
    let url = hit.url.as_deref().context("subtitle has no download URL")?;
    let bytes = client()?
        .get(crate::endpoint::at(url))
        .send()
        .await
        .context("downloading subtitle")?
        .error_for_status()?
        .bytes()
        .await?;
    let (ext, payload) = if bytes.starts_with(b"PK\x03\x04") {
        subtitle_from_zip(&bytes, hit.episode)
            .context("the archive has no subtitle for this video")?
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

/// One subtitle in a ZIP: its name, how it is packed, and its packed bytes.
struct Packed<'a> {
    name: String,
    ext: String,
    method: u16,
    data: &'a [u8],
}

/// Takes a subtitle out of a ZIP, with its extension: `episode`'s from a
/// season's archive, else the first.
#[must_use]
pub fn subtitle_from_zip(zip: &[u8], episode: Option<(u32, u32)>) -> Option<(String, Vec<u8>)> {
    let packed = subtitles_in_zip(zip)?;
    let number = |p: &&Packed<'_>| {
        crate::episode::parse_episode_number(&p.name).map(|n| (n.season, n.episode))
    };
    let chosen = match episode {
        // Another episode's subtitle is worse than none.
        Some(_) if packed.len() > 1 && packed.iter().any(|p| number(&p).is_some()) => {
            packed.iter().find(|p| number(p) == episode)?
        }
        _ => packed.first()?,
    };
    let bytes = match chosen.method {
        0 => chosen.data.to_vec(),
        8 => {
            use std::io::Read as _;
            let mut out = Vec::new();
            flate2::read::DeflateDecoder::new(chosen.data)
                .take(MAX_SUBTITLE_BYTES)
                .read_to_end(&mut out)
                .ok()?;
            out
        }
        _ => return None,
    };
    Some((chosen.ext.clone(), bytes))
}

/// No subtitle is bigger; a ZIP can be made to unpack to far more.
const MAX_SUBTITLE_BYTES: u64 = 32 << 20;

/// The subtitles a ZIP lists. Read from the list at its end: the headers in
/// front of each file may leave the size out.
fn subtitles_in_zip(zip: &[u8]) -> Option<Vec<Packed<'_>>> {
    let short = |at: usize| {
        Some(usize::from(u16::from_le_bytes(
            *zip.get(at..)?.first_chunk()?,
        )))
    };
    let long = |at: usize| usize::try_from(u32::from_le_bytes(*zip.get(at..)?.first_chunk()?)).ok();
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let mut at = long(end + 16)?;
    let mut found = Vec::new();
    for _ in 0..short(end + 10)? {
        if zip.get(at..at + 4)? != b"PK\x01\x02" {
            break;
        }
        let (size, name_len) = (long(at + 20)?, short(at + 28)?);
        let name = String::from_utf8_lossy(zip.get(at + 46..at + 46 + name_len)?).into_owned();
        let local = long(at + 42)?;
        let start = local + 30 + short(local + 26)? + short(local + 28)?;
        let ext = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|e| ["srt", "ass", "ssa", "vtt"].contains(&e.as_str()));
        if let (Some(ext), Some(data)) = (ext, zip.get(start..start.checked_add(size)?)) {
            found.push(Packed {
                name,
                ext,
                method: u16::try_from(short(at + 10)?).ok()?,
                data,
            });
        }
        at += 46 + name_len + short(at + 30)? + short(at + 32)?;
    }
    Some(found)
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
                episode: None,
            })
        })
        .collect()
}

/// OpenSubtitles wants two-letter codes, lowercase, comma separated, sorted.
fn normalize_languages(languages: &str) -> String {
    let mut codes: Vec<String> = languages
        .split(',')
        .map(|l| l.trim().to_ascii_lowercase())
        .filter_map(|l| {
            // OpenSubtitles tells these apart; the rest it knows by two letters.
            if ["pt-br", "pt-pt", "zh-cn", "zh-tw"].contains(&l.as_str()) {
                return Some(l);
            }
            let key = language_key(&l);
            (key.len() == 2 && key.bytes().all(|b| b.is_ascii_alphabetic())).then_some(key)
        })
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
#[expect(clippy::expect_used, reason = "test assertions")]
mod tests {
    #[test]
    fn a_video_gets_its_subtitles_back() {
        let dir = std::env::temp_dir().join(format!("sajilo-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let from = dir.join("found.srt");
        std::fs::write(&from, "one").expect("write");
        assert_eq!(kept(&dir, "tmdb:tv:1#1:2", None), None);
        keep(&dir, "tmdb:tv:1#1:2", "en", &from).expect("keep");
        let back = kept(&dir, "tmdb:tv:1#1:2", None).expect("kept");
        assert_eq!(std::fs::read_to_string(back).expect("read"), "one");
        assert_eq!(kept(&dir, "tmdb:tv:1#1:3", None), None);
        assert!(kept(&dir, "tmdb:tv:1#1:2", Some("en")).is_some());
        assert_eq!(kept(&dir, "tmdb:tv:1#1:2", Some("fr")), None);
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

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
        assert_eq!(super::bundled_rank("Subs/2_English.srt", wanted), 0);
        assert_eq!(super::bundled_rank("Subs/3_eng.srt", wanted), 0);
        assert_eq!(super::bundled_rank("Show.S01E02.srt", wanted), 3);
        // A longer word that merely starts like a code isn't a language.
        assert_eq!(super::bundled_rank("Encore.srt", wanted), 3);
        let named = |name| super::named_language(name).unwrap_or_default();
        assert_eq!(named("Show.S01E01.es.srt"), "Spanish");
        assert_eq!(named("2_English.srt"), "English");
        assert_eq!(named("Film.en.SDH.srt"), "English");
        assert_eq!(named("It.srt"), "");
        assert_eq!(named("Show.S01E01.srt"), "");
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

        let zip = zip_of(&[("notes.txt", "x"), ("ep1.srt", "Hi")]);
        let (ext, extracted) = subtitle_from_zip(&zip, Some((1, 1))).expect("zip extracts");
        assert_eq!(
            (ext.as_str(), extracted.as_slice()),
            ("srt", b"Hi".as_slice())
        );
        assert!(subtitle_from_zip(b"PK\x03\x04 cut off", None).is_none());
    }

    /// A ZIP as many programs write it: sizes only in the list at the end.
    #[expect(clippy::cast_possible_truncation, reason = "tiny test files")]
    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let (mut zip, mut list) = (Vec::new(), Vec::new());
        for (name, text) in files {
            let at = zip.len() as u32;
            let (name, text) = (name.as_bytes(), text.as_bytes());
            let sizes = [(text.len() as u32).to_le_bytes(); 2].concat();
            let name_len = (name.len() as u16).to_le_bytes();
            zip.extend(b"PK\x03\x04");
            zip.extend([20, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            zip.extend([0; 8]);
            zip.extend(name_len);
            zip.extend([0; 2]);
            zip.extend(name);
            zip.extend(text);
            list.extend(b"PK\x01\x02");
            list.extend([20, 0, 20, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            list.extend(sizes);
            list.extend(name_len);
            list.extend([0; 12]);
            list.extend(at.to_le_bytes());
            list.extend(name);
        }
        let start = (zip.len() as u32).to_le_bytes();
        let count = (files.len() as u16).to_le_bytes();
        let length = (list.len() as u32).to_le_bytes();
        zip.extend(list);
        zip.extend(b"PK\x05\x06\0\0\0\0");
        zip.extend([count, count].concat());
        zip.extend(length);
        zip.extend(start);
        zip.extend([0; 2]);
        zip
    }

    #[tokio::test]
    async fn part_two_does_not_get_the_subtitles_of_part_one() {
        let found = |release: &str, title: &str, id: i64| {
            json!({"attributes": {
                "release": release, "language": "en", "download_count": 1000 - id,
                "files": [{"file_id": id, "file_name": "a.srt"}],
                "feature_details": {"title": title, "feature_type": "Movie"},
            }})
        };
        let fake = crate::endpoint::fake::Fake::start("https://api.opensubtitles.com", move |_| {
            (
                200,
                json!({"data": [
                    found("Dune.2021.1080p.HDRip", "Dune", 1),
                    found("Dune.Part.Two.2024.WEB", "Dune 2", 2),
                    found("Dune.2.2024.BluRay", "Dune: Part Two", 3),
                ]}),
            )
        })
        .await;
        let mut query = SubtitleQuery {
            text: "Dune: Part Two".to_owned(),
            languages: "en".to_owned(),
            kind: Some(TitleKind::Movie),
            ..SubtitleQuery::default()
        };
        let ids = |hits: Vec<SubtitleHit>| hits.iter().map(|h| h.file_id).collect::<Vec<_>>();
        let hits = search("key", &query).await.expect("hits");
        assert_eq!(ids(hits), [3, 2]);
        assert!(fake.was_asked("type=movie"));
        // Nothing close: better something than an empty list.
        query.text = "Arrakis".to_owned();
        let hits = search("key", &query).await.expect("hits");
        assert_eq!(hits.len(), 3);
        // A known film is asked for by its id, never by its words.
        query.imdb_id = Some("tt15239678".to_owned());
        search("key", &query).await.expect("hits");
        assert!(fake.was_asked("imdb_id=15239678"));
    }

    #[tokio::test]
    async fn a_season_archive_gives_the_episode_watched() {
        let season = zip_of(&[("Show.S01E01.srt", "one"), ("Show.S01E07.srt", "seven")]);
        let (_, text) = subtitle_from_zip(&season, Some((1, 7))).expect("episode 7");
        assert_eq!(text, b"seven");
        assert!(subtitle_from_zip(&season, Some((1, 9))).is_none());

        let fake = crate::endpoint::fake::Fake::start("https://api.subdl.com", |_| {
            (200, json!({"status": true, "subtitles": [
                {"release_name": "Show.S01", "name": "show.zip", "language": "ES", "url": "/s.zip"}
            ]}))
        })
        .await;
        let query = SubtitleQuery {
            languages: "spa, pt-BR".to_owned(),
            season: Some(1),
            episode: Some(7),
            imdb_id: Some("tt1".to_owned()),
            ..SubtitleQuery::default()
        };
        let hits = search_subdl("key", &query).await.expect("hits");
        assert_eq!(hits[0].episode, Some((1, 7)));
        assert!(fake.was_asked("languages=ES%2CPT-BR"));
        assert!(pick_best(&hits, "", "spa").is_some());
    }

    #[test]
    fn languages_match_however_they_are_written() {
        for (lang, wanted) in [
            ("spa", "es"),
            ("jpn", "en,ja"),
            ("ger", "de"),
            ("pob", "pt"),
            ("Swedish", "sv"),
            ("es-419", "es"),
            ("chi", "zh"),
            ("en", "eng"),
        ] {
            assert!(wanted_language(lang, wanted), "{lang} is {wanted}");
        }
        // Two letters alike aren't the same language.
        assert!(!wanted_language("est", "es"));
        assert!(!wanted_language("slo", "sl"));
        assert_eq!(bundled_rank("Subs/2_Spanish.srt", "en,es"), 1);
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
