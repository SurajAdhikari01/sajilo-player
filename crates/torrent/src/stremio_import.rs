//! One-click migration from Stremio: imports addons, library items, and watch
//! progress, then discards the `authKey` immediately without storing it.

use std::collections::HashMap;
use std::io::Read as _;
use std::time::Duration;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::addon::Manifest;
use crate::addon::client::manifest as fetch_manifest;
use crate::addon::store::InstalledAddon;
use crate::library::{MOVIE_KEY, Progress, TitleKind, episode_key};

const STREMIO_API: &str = "https://api.strem.io/api";
/// Stremio's own catalog, whose episode order its watched lists refer to.
const CINEMETA: &str = "https://v3-cinemeta.strem.io";
/// Lookups at once, so a library of hundreds of titles takes seconds.
const LOOKUPS_AT_ONCE: usize = 8;

/// Watch state inside a Stremio `libraryItem`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StremioItemState {
    /// Current playback offset in milliseconds.
    pub time_offset: Option<u64>,
    /// Total duration in milliseconds.
    pub duration: Option<u64>,
    /// Episode id (`tt12345:1:2`), if series.
    #[serde(rename = "video_id")]
    pub video_id: Option<String>,
    /// How many times the item was watched.
    pub times_watched: Option<u64>,
    /// 1 when the viewer marked it watched by hand.
    pub flagged_watched: Option<u64>,
    /// ISO-8601 timestamp of last watch.
    pub last_watched: Option<String>,
    /// Which episodes of a series were watched; see [`watched_episodes`].
    pub watched: Option<String>,
}

/// One item returned by Stremio's `datastoreGet` (`libraryItem`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct StremioLibraryItem {
    /// Item id (`tt1234567`, etc.).
    #[serde(rename = "_id")]
    pub id: String,
    /// Display title.
    pub name: String,
    /// `"movie"` or `"series"`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Poster URL, if any.
    pub poster: Option<String>,
    /// Tombstone flag in Stremio's datastore.
    pub removed: bool,
    /// Temporary / non-library entry flag.
    pub temp: bool,
    /// Playback progress state.
    pub state: Option<StremioItemState>,
}

/// A mapped title and optional progress ready to merge into Sajilo's library.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedTitle {
    /// Target Sajilo title id (`tmdb:movie:123`, `tmdb:tv:456`, or `tt12345`).
    pub id: String,
    /// `IMDb` id, if known.
    pub imdb_id: Option<String>,
    /// Film or series.
    pub kind: TitleKind,
    /// Display name.
    pub name: String,
    /// Poster URL, if any.
    pub poster: Option<String>,
    /// `(video_key, Progress)` pairs to merge.
    pub progress: Vec<(String, Progress)>,
    /// In the Stremio library, rather than only started there.
    pub in_library: bool,
}

/// Result of importing from a Stremio account or exported addons JSON.
#[derive(Debug, Clone, Default)]
pub struct StremioImportResult {
    /// Non-built-in add-ons ready to install.
    pub addons: Vec<InstalledAddon>,
    /// Mapped library titles and progress.
    pub titles: Vec<ImportedTitle>,
    /// Add-ons that couldn't be read, by name or URL.
    pub skipped: Vec<String>,
}

#[derive(Deserialize)]
struct ApiEnvelope<T> {
    result: Option<T>,
    error: Option<ApiError>,
}

#[derive(Deserialize)]
struct ApiError {
    message: Option<String>,
    code: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginResult {
    auth_key: String,
}

#[derive(Deserialize)]
struct AddonCollectionResult {
    /// Read one by one, so one odd add-on doesn't sink the rest.
    #[serde(default)]
    addons: Vec<serde_json::Value>,
}

/// What reading Stremio's add-on list found.
#[derive(Debug, Default)]
struct Collection {
    /// Add-ons whose stored manifest was usable.
    ready: Vec<InstalledAddon>,
    /// `(label, manifest URL)` of add-ons whose stored manifest wasn't, to
    /// fetch from the add-on itself.
    refetch: Vec<(String, String)>,
    /// Entries without a usable URL.
    skipped: Vec<String>,
}

/// Sorts Stremio's add-on entries into ready, to-fetch and unusable, leaving
/// out the built-in ones.
fn read_collection(entries: Vec<serde_json::Value>) -> Collection {
    let mut found = Collection::default();
    for entry in entries {
        let label = entry
            .pointer("/manifest/name")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let raw_url = entry
            .get("transportUrl")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let Ok(url) = crate::addon::manifest_url(raw_url) else {
            found
                .skipped
                .push(label.unwrap_or_else(|| "an add-on without a URL".to_owned()));
            continue;
        };
        let stored = entry
            .get("manifest")
            .cloned()
            .and_then(|m| crate::addon::from_value::<Manifest>(m).ok())
            .filter(|m| m.validate().is_ok());
        match stored {
            Some(manifest) if is_builtin_addon(&manifest, &url) => {}
            Some(manifest) => found.ready.push(InstalledAddon {
                manifest_url: url,
                manifest,
                enabled: true,
                allow_local: false,
            }),
            None if is_builtin_addon(&Manifest::default(), &url) => {}
            None => found
                .refetch
                .push((label.unwrap_or_else(|| url.clone()), url)),
        }
    }
    found
}

/// Fetches the manifests [`read_collection`] couldn't use; returns the add-ons
/// and the labels of those that still failed.
async fn refetch(pending: Vec<(String, String)>) -> (Vec<InstalledAddon>, Vec<String>) {
    let mut addons = Vec::new();
    let mut failed = Vec::new();
    for (label, url) in pending {
        match fetch_manifest(&url, false).await {
            Ok(manifest) if is_builtin_addon(&manifest, &url) => {}
            Ok(manifest) => addons.push(InstalledAddon {
                manifest_url: url,
                manifest,
                enabled: true,
                allow_local: false,
            }),
            Err(e) => {
                tracing::warn!(addon = %label, error = %e, "Stremio import: add-on unreadable");
                failed.push(label);
            }
        }
    }
    (addons, failed)
}

fn api_error(err: ApiError) -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        err.message
            .unwrap_or_else(|| format!("Stremio error {}", err.code.unwrap_or(-1)))
    )
}

/// Returns true for Stremio's built-in Cinemeta and local server add-ons that
/// Sajilo should not duplicate.
#[must_use]
pub fn is_builtin_addon(manifest: &Manifest, url: &str) -> bool {
    let id = manifest.id.as_str();
    let lower_url = url.to_ascii_lowercase();
    matches!(id, "com.linvo.cinemeta" | "org.stremio.local")
        || lower_url.contains("v3-cinemeta.strem.io")
        || lower_url.contains("://127.0.0.1")
        || lower_url.contains("://localhost")
}

/// Maps a Stremio `video_id` (`tt12345:1:2`) to Sajilo's video key (`1:2` or `movie`).
#[must_use]
pub fn parse_stremio_video_key(kind: TitleKind, video_id: Option<&str>) -> String {
    if kind == TitleKind::Movie {
        return MOVIE_KEY.to_owned();
    }
    let Some(raw) = video_id else {
        return MOVIE_KEY.to_owned();
    };
    let mut parts = raw.rsplitn(3, ':');
    let Some(ep_str) = parts.next() else {
        return MOVIE_KEY.to_owned();
    };
    let Some(season_str) = parts.next() else {
        return MOVIE_KEY.to_owned();
    };
    if let (Ok(season), Ok(episode)) = (season_str.parse::<u32>(), ep_str.parse::<u32>())
        && season > 0
        && episode > 0
    {
        return episode_key(season, episode);
    }
    MOVIE_KEY.to_owned()
}

/// Parses an ISO-8601 UTC timestamp (`2025-03-01T12:34:56Z`) into Unix seconds.
#[must_use]
pub fn parse_last_watched_secs(ts: Option<&str>) -> u64 {
    let Some(ts) = ts.map(str::trim) else {
        return 0;
    };
    let (date, time) = ts.split_once('T').unwrap_or((ts, "00:00:00"));
    let mut date_parts = date.split('-');
    let (Some(year), Some(month), Some(day)) = (
        date_parts.next().and_then(|s| s.parse::<i64>().ok()),
        date_parts.next().and_then(|s| s.parse::<i64>().ok()),
        date_parts.next().and_then(|s| s.parse::<i64>().ok()),
    ) else {
        return 0;
    };
    let time_clean = time.trim_end_matches('Z').split('.').next().unwrap_or("");
    let mut time_parts = time_clean.split(':');
    let hour = time_parts
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let minute = time_parts
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let second = time_parts
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);

    // Howard Hinnant's civil-to-days algorithm.
    let adj_year = year - i64::from(month <= 2);
    let era = adj_year.div_euclid(400);
    let yoe = adj_year.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second;
    u64::try_from(secs.max(0)).unwrap_or(0)
}

/// Maps one Stremio `libraryItem` into an [`ImportedTitle`].
///
/// Skips removed items, but keeps those only started: Stremio stores what is played without
/// being added as removed and temporary, and shows it in Continue watching.
#[must_use]
pub fn map_library_item(item: &StremioLibraryItem) -> Option<ImportedTitle> {
    if item.id.trim().is_empty() || item.name.trim().is_empty() {
        return None;
    }
    let kind = match item.kind.as_str() {
        "movie" => TitleKind::Movie,
        "series" => TitleKind::Series,
        _ => return None,
    };
    let in_library = !item.removed && !item.temp;
    let progress: Vec<_> = item
        .state
        .as_ref()
        .and_then(|state| last_played(kind, state))
        .into_iter()
        .collect();
    if !in_library && (!item.temp || progress.is_empty()) {
        return None;
    }
    Some(ImportedTitle {
        id: item.id.clone(),
        imdb_id: item.id.starts_with("tt").then(|| item.id.clone()),
        kind,
        name: item.name.clone(),
        poster: item.poster.clone().filter(|p| p.starts_with("http")),
        progress,
        in_library,
    })
}

/// How far the video played last got: a film, or a series' latest episode.
fn last_played(kind: TitleKind, state: &StremioItemState) -> Option<(String, Progress)> {
    let key = parse_stremio_video_key(kind, state.video_id.as_deref());
    if kind == TitleKind::Series && key == MOVIE_KEY {
        return None;
    }
    let secs = |ms: Option<u64>| Duration::from_millis(ms.unwrap_or(0)).as_secs_f64();
    let position_secs = secs(state.time_offset);
    let duration_secs = secs(state.duration);
    // `timesWatched` counts every episode of a series, so there it says
    // nothing about this one.
    let watched = state.flagged_watched.unwrap_or(0) > 0
        || (kind == TitleKind::Movie && state.times_watched.unwrap_or(0) > 0)
        || (duration_secs > 0.0 && position_secs / duration_secs >= 0.85);
    // Stremio puts a series on its next episode at 1 ms: not started yet.
    if position_secs < 1.0 && !watched {
        return None;
    }
    Some((
        key,
        Progress {
            watched,
            position_secs,
            duration_secs,
            last_watched_at: parse_last_watched_secs(state.last_watched.as_deref()),
            ..Progress::default()
        },
    ))
}

/// The ids in `videos` that a series' `watched` field marks as watched.
///
/// The field is `{last watched id}:{its position}:{bits}`, where `bits` has one
/// bit per episode in Stremio's order, lowest bit first, zlib-compressed and
/// base64-encoded. When episodes were added since, the id says how far to
/// shift. Empty when the field can't be read.
#[must_use]
pub fn watched_episodes(field: &str, videos: &[String]) -> Vec<String> {
    let mut parts = field.rsplitn(3, ':');
    let (Some(bits), Some(position), Some(anchor)) = (parts.next(), parts.next(), parts.next())
    else {
        return Vec::new();
    };
    let (Some(bits), Ok(position), Some(now_at)) = (
        unpack_bits(bits),
        position.parse::<usize>(),
        videos.iter().position(|v| v == anchor),
    ) else {
        return Vec::new();
    };
    videos
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            (i + position)
                .checked_sub(now_at + 1)
                .and_then(|bit| Some(bits.get(bit / 8)? >> (bit % 8) & 1 == 1))
                .unwrap_or(false)
        })
        .map(|(_, id)| id.clone())
        .collect()
}

fn unpack_bits(text: &str) -> Option<Vec<u8>> {
    /// Far more than any series has episodes.
    const MOST: u64 = 64 * 1024;
    let mut packed = Vec::new();
    let (mut buffer, mut held) = (0u32, 0u32);
    for c in text.bytes().filter(|c| *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buffer = (buffer << 6 | u32::from(value)) & 0xFFFF;
        held += 6;
        if held >= 8 {
            held -= 8;
            packed.push(u8::try_from(buffer >> held & 0xFF).ok()?);
        }
    }
    let mut bits = Vec::new();
    flate2::read::ZlibDecoder::new(packed.as_slice())
        .take(MOST)
        .read_to_end(&mut bits)
        .ok()?;
    Some(bits)
}

/// The ids of a series' videos in the order Stremio's watched lists use: by
/// season, episode, then release date.
fn ordered_videos(meta: &serde_json::Value) -> Vec<String> {
    let mut videos: Vec<(i64, i64, &str, &str)> = meta
        .pointer("/meta/videos")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let number = |key: &str| v.get(key).and_then(serde_json::Value::as_i64);
            Some((
                number("season").unwrap_or(i64::MIN),
                number("episode")
                    .or_else(|| number("number"))
                    .unwrap_or(i64::MIN),
                v.get("released")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default(),
                v.get("id")?.as_str()?,
            ))
        })
        .collect();
    videos.sort_by_key(|(season, episode, released, _)| (*season, *episode, *released));
    videos.into_iter().map(|(.., id)| id.to_owned()).collect()
}

/// Adds `watched` episodes to `progress`, dated just before the series was last
/// watched and in order, so the next episode is the one after them.
fn add_watched(progress: &mut Vec<(String, Progress)>, watched: &[String], last: u64) {
    for (i, id) in watched.iter().enumerate() {
        let key = parse_stremio_video_key(TitleKind::Series, Some(id));
        if key == MOVIE_KEY {
            continue;
        }
        if let Some((_, known)) = progress.iter_mut().find(|(k, _)| *k == key) {
            // A rewatch in progress keeps its place.
            known.watched |= known.position_secs < 1.0;
            continue;
        }
        let before = u64::try_from(watched.len() - i).unwrap_or(1);
        progress.push((
            key,
            Progress {
                watched: true,
                last_watched_at: last.saturating_sub(before),
                ..Progress::default()
            },
        ));
    }
}

/// Runs `lookup` on every item, a few at a time, and returns what each found.
pub(crate) async fn look_up<I, T, F>(items: Vec<I>, lookup: impl Fn(I) -> F) -> Vec<T>
where
    F: Future<Output = Option<T>> + Send + 'static,
    T: Send + 'static,
{
    let mut waiting = items.into_iter();
    let mut running = tokio::task::JoinSet::new();
    let mut found = Vec::new();
    loop {
        while running.len() < LOOKUPS_AT_ONCE
            && let Some(item) = waiting.next()
        {
            running.spawn(lookup(item));
        }
        let Some(done) = running.join_next().await else {
            return found;
        };
        found.extend(done.ok().flatten());
    }
}

/// The watched episodes of every series in `items`, by series id.
async fn fetch_watched(
    http: &reqwest::Client,
    items: &[StremioLibraryItem],
) -> HashMap<String, Vec<String>> {
    let series = items
        .iter()
        .filter(|i| i.kind == "series" && i.id.starts_with("tt"))
        .filter_map(|i| Some((i.id.clone(), i.state.as_ref()?.watched.clone()?)))
        .filter(|(_, field)| !field.is_empty())
        .collect();
    let found = look_up(series, |(id, field)| {
        let request = http.get(crate::endpoint::at(&format!(
            "{CINEMETA}/meta/series/{id}.json"
        )));
        async move {
            let meta = async {
                let answer = request.send().await?.error_for_status()?;
                answer.json::<serde_json::Value>().await
            }
            .await
            .inspect_err(|e| tracing::warn!(id, error = %e, "Stremio import: no episode list"))
            .ok()?;
            Some((id, watched_episodes(&field, &ordered_videos(&meta))))
        }
    })
    .await;
    found.into_iter().collect()
}

/// Parses Stremio's `addonCollectionGet` response JSON into the add-ons whose
/// stored manifest is usable, leaving out built-in Cinemeta/Local add-ons.
///
/// # Errors
/// Fails when the JSON is malformed or Stremio returned an API error.
pub fn parse_addon_collection_json(json: &str) -> anyhow::Result<Vec<InstalledAddon>> {
    let env: ApiEnvelope<AddonCollectionResult> =
        crate::addon::from_json(json).context("reading Stremio add-ons response")?;
    if let Some(err) = env.error {
        return Err(api_error(err));
    }
    let result = env.result.context("Stremio returned no add-on list")?;
    Ok(read_collection(result.addons).ready)
}

/// Parses Stremio's `datastoreGet` response JSON into [`StremioLibraryItem`]s.
///
/// # Errors
/// Fails when the JSON is malformed or Stremio returned an API error.
pub fn parse_library_items_json(json: &str) -> anyhow::Result<Vec<StremioLibraryItem>> {
    let env: ApiEnvelope<Vec<StremioLibraryItem>> =
        crate::addon::from_json(json).context("reading Stremio library response")?;
    if let Some(err) = env.error {
        return Err(api_error(err));
    }
    Ok(env.result.unwrap_or_default())
}

/// Parses an exported JSON list of Stremio add-on URLs (either `["https://..."]`
/// or `[{"transportUrl": "https://..."}]`).
///
/// # Errors
/// Fails when the JSON is neither a string list nor a `{transportUrl}` list.
pub fn parse_exported_addons_json(json: &str) -> anyhow::Result<Vec<String>> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Entry {
        Url(String),
        Obj {
            #[serde(rename = "transportUrl", alias = "manifestUrl", alias = "url")]
            url: String,
        },
    }

    let entries: Vec<Entry> =
        serde_json::from_str(json).context("expected a JSON array of add-on URLs")?;
    Ok(entries
        .into_iter()
        .map(|e| match e {
            Entry::Url(u) | Entry::Obj { url: u } => u.trim().to_owned(),
        })
        .filter(|u| !u.is_empty())
        .collect())
}

fn client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building Stremio HTTP client")
}

async fn post_api<B: Serialize + Sync, T: for<'de> Deserialize<'de>>(
    client: &reqwest::Client,
    endpoint: &str,
    body: &B,
) -> anyhow::Result<T> {
    let text = client
        .post(crate::endpoint::at(&format!("{STREMIO_API}/{endpoint}")))
        .json(body)
        .send()
        .await
        .with_context(|| format!("contacting Stremio ({endpoint})"))?
        .error_for_status()
        .with_context(|| format!("Stremio rejected {endpoint}"))?
        .text()
        .await
        .with_context(|| format!("reading Stremio {endpoint} response"))?;
    let env: ApiEnvelope<T> =
        crate::addon::from_json(&text).with_context(|| format!("parsing Stremio {endpoint}"))?;
    if let Some(err) = env.error {
        return Err(api_error(err));
    }
    env.result
        .with_context(|| format!("Stremio returned no result for {endpoint}"))
}

/// Logs in to Stremio once, fetches add-ons and library items, maps `IMDb` ids
/// to TMDB where `tmdb_key` is available, and drops `authKey` immediately.
///
/// # Errors
/// Fails when Stremio rejects the credentials or the network request fails.
pub async fn import_account(
    email: &str,
    password: &str,
    tmdb_key: &str,
) -> anyhow::Result<StremioImportResult> {
    let http = client()?;
    let login: LoginResult = post_api(
        &http,
        "login",
        &json!({
            "type": "Login",
            "email": email.trim(),
            "password": password,
        }),
    )
    .await
    .context("signing in to Stremio")?;

    // Keep authKey scoped to this block and drop it immediately after fetching.
    let (addons_raw, items_raw) = {
        let auth_key = login.auth_key;
        let addons: AddonCollectionResult = post_api(
            &http,
            "addonCollectionGet",
            &json!({
                "type": "AddonCollectionGet",
                "authKey": &auth_key,
                "update": true,
            }),
        )
        .await
        .context("fetching Stremio add-ons")?;

        let items: Vec<StremioLibraryItem> = post_api(
            &http,
            "datastoreGet",
            &json!({
                "authKey": &auth_key,
                "collection": "libraryItem",
                "ids": [],
                "all": true,
            }),
        )
        .await
        .context("fetching Stremio library")?;
        drop(auth_key);
        (addons.addons, items)
    };

    let collection = read_collection(addons_raw);
    let (fetched, failed) = refetch(collection.refetch).await;
    let mut addons = collection.ready;
    addons.extend(fetched);
    let mut skipped = collection.skipped;
    skipped.extend(failed);

    let watched = fetch_watched(&http, &items_raw).await;
    let mut titles = Vec::new();
    for item in &items_raw {
        let Some(mut title) = map_library_item(item) else {
            continue;
        };
        if let Some(episodes) = watched.get(&item.id) {
            let last = item.state.as_ref().and_then(|s| s.last_watched.as_deref());
            add_watched(&mut title.progress, episodes, parse_last_watched_secs(last));
        }
        titles.push(title);
    }
    if !tmdb_key.trim().is_empty() {
        let wanted = titles
            .iter()
            .filter_map(|t| Some((t.imdb_id.clone()?, t.kind)))
            .collect();
        let found: HashMap<String, u64> = look_up(wanted, |(imdb, kind)| {
            let key = tmdb_key.to_owned();
            async move {
                let id = crate::discovery::find_by_imdb(&key, &imdb, kind).await;
                Some((imdb, id.ok()??))
            }
        })
        .await
        .into_iter()
        .collect();
        for title in &mut titles {
            if let Some(tmdb_id) = title.imdb_id.as_ref().and_then(|imdb| found.get(imdb)) {
                title.id = format!("tmdb:{}:{tmdb_id}", title.kind.tmdb());
            }
        }
    }

    Ok(StremioImportResult {
        addons,
        titles,
        skipped,
    })
}

/// Fetches manifests for an exported JSON list of Stremio add-on URLs.
///
/// # Errors
/// Fails when the JSON is invalid or none of the URLs could be parsed.
pub async fn import_addon_urls(json: &str) -> anyhow::Result<StremioImportResult> {
    let urls = parse_exported_addons_json(json)?;
    let mut pending = Vec::new();
    let mut skipped = Vec::new();
    for url in urls {
        match crate::addon::manifest_url(&url) {
            Ok(manifest_url) => pending.push((manifest_url.clone(), manifest_url)),
            Err(_) => skipped.push(url),
        }
    }
    let (addons, failed) = refetch(pending).await;
    skipped.extend(failed);
    Ok(StremioImportResult {
        addons,
        titles: Vec::new(),
        skipped,
    })
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_addon_collection_and_skips_builtins() {
        let sample = r#"{
            "result": {
                "addons": [
                    {
                        "transportUrl": "https://v3-cinemeta.strem.io/manifest.json",
                        "manifest": { "id": "com.linvo.cinemeta", "name": "Cinemeta", "version": "3.0.0" }
                    },
                    {
                        "transportUrl": "http://127.0.0.1:11470/local-addon/manifest.json",
                        "manifest": { "id": "org.stremio.local", "name": "Local Files", "version": "1.0.0" }
                    },
                    {
                        "transportUrl": "https://torrentio.strem.fun/manifest.json",
                        "manifest": { "id": "com.stremio.torrentio.addon", "name": "Torrentio", "version": "0.0.15", "resources": ["stream"] }
                    }
                ]
            }
        }"#;
        let addons = parse_addon_collection_json(sample).expect("parse addons");
        assert_eq!(addons.len(), 1);
        assert_eq!(addons[0].manifest.id, "com.stremio.torrentio.addon");
        assert_eq!(
            addons[0].manifest_url,
            "https://torrentio.strem.fun/manifest.json"
        );
    }

    #[test]
    fn one_odd_addon_does_not_sink_the_rest() {
        // A real-world shape: nulls in manifests, one manifest Stremio couldn't
        // store, a `stremio://` URL, and an entry with no URL at all.
        let sample = r#"{
            "result": {
                "addons": [
                    {
                        "transportUrl": "https://a.example/cfg=x/manifest.json",
                        "manifest": { "id": "a", "name": "A", "version": "1", "logo": null,
                            "background": null, "description": null,
                            "resources": ["stream"], "types": ["movie"],
                            "catalogs": [{"type": "movie", "id": "c", "name": null}] },
                        "flags": { "official": false, "protected": false }
                    },
                    {
                        "transportUrl": "stremio://b.example/manifest.json",
                        "manifest": { "id": "b", "name": "B", "version": "2", "resources": ["catalog"] }
                    },
                    {
                        "transportUrl": "https://c.example/manifest.json",
                        "manifest": { "id": "c", "name": "C", "version": 3 }
                    },
                    {
                        "transportUrl": "https://d.example/manifest.json",
                        "manifest": null
                    },
                    { "manifest": { "id": "e", "name": "E", "version": "1", "resources": ["stream"] } }
                ]
            }
        }"#;
        let env: ApiEnvelope<AddonCollectionResult> =
            crate::addon::from_json(sample).expect("parse envelope");
        let found = read_collection(env.result.expect("result").addons);
        let ready: Vec<&str> = found.ready.iter().map(|a| a.manifest.id.as_str()).collect();
        assert_eq!(ready, ["a", "b"]);
        assert_eq!(
            found.ready[1].manifest_url,
            "https://b.example/manifest.json"
        );
        let refetch: Vec<&str> = found.refetch.iter().map(|(_, u)| u.as_str()).collect();
        assert_eq!(
            refetch,
            [
                "https://c.example/manifest.json",
                "https://d.example/manifest.json"
            ]
        );
        assert_eq!(found.skipped, ["E"]);
    }

    #[test]
    fn library_items_with_nulls_and_hand_marked_films() {
        let sample = r#"{
            "result": [
                {
                    "_id": "tt0111161", "name": "The Shawshank Redemption", "type": "movie",
                    "poster": null, "removed": false, "temp": false,
                    "state": { "timeOffset": 0, "duration": 0, "video_id": null,
                        "timesWatched": 0, "flaggedWatched": 1, "lastWatched": null }
                },
                { "_id": "tt1", "name": null, "type": "series", "removed": false, "temp": false },
                { "_id": "yt_id:abc", "name": "A channel", "type": "channel", "removed": false, "temp": false }
            ]
        }"#;
        let items = parse_library_items_json(sample).expect("parse items");
        let mapped: Vec<ImportedTitle> = items.iter().filter_map(map_library_item).collect();
        assert_eq!(mapped.len(), 1);
        let (_, progress) = mapped[0].progress.first().expect("progress");
        assert!(progress.watched);
    }

    #[test]
    fn maps_library_items_and_progress() {
        let sample = r#"{
            "result": [
                {
                    "_id": "tt0944947",
                    "name": "Game of Thrones",
                    "type": "series",
                    "poster": "https://images.metahub.space/poster/small/tt0944947/img",
                    "removed": false,
                    "temp": false,
                    "state": {
                        "timeOffset": 1250000,
                        "duration": 3600000,
                        "video_id": "tt0944947:2:5",
                        "timesWatched": 0,
                        "lastWatched": "2025-03-01T12:34:56.789Z"
                    }
                },
                {
                    "_id": "tt0133093",
                    "name": "The Matrix",
                    "type": "movie",
                    "removed": false,
                    "temp": false,
                    "state": {
                        "timeOffset": 7000000,
                        "duration": 8160000,
                        "timesWatched": 1,
                        "lastWatched": "2025-03-02T00:00:00Z"
                    }
                },
                {
                    "_id": "tt9999999",
                    "name": "Removed Show",
                    "type": "series",
                    "removed": true,
                    "temp": false
                }
            ]
        }"#;
        let items = parse_library_items_json(sample).expect("parse items");
        let mapped: Vec<ImportedTitle> = items.iter().filter_map(map_library_item).collect();
        assert_eq!(mapped.len(), 2);

        let got = &mapped[0];
        assert_eq!(got.id, "tt0944947");
        assert_eq!(got.kind, TitleKind::Series);
        let (key, prog) = got.progress.first().expect("got progress");
        assert_eq!(key, "2:5");
        assert!((prog.position_secs - 1250.0).abs() < 0.01);
        assert!((prog.duration_secs - 3600.0).abs() < 0.01);
        assert!(!prog.watched);
        assert_eq!(prog.last_watched_at, 1_740_832_496);

        let matrix = &mapped[1];
        let (mkey, mprog) = matrix.progress.first().expect("matrix progress");
        assert_eq!(mkey, MOVIE_KEY);
        assert!(mprog.watched);
    }

    #[test]
    fn parses_exported_addon_urls() {
        let urls = parse_exported_addons_json(
            r#"["https://a.example/manifest.json", {"transportUrl": "https://b.example/manifest.json"}]"#,
        )
        .expect("parse urls");
        assert_eq!(
            urls,
            vec![
                "https://a.example/manifest.json",
                "https://b.example/manifest.json"
            ]
        );
    }
    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|&id| id.to_owned()).collect()
    }

    #[test]
    fn reads_stremios_watched_episodes() {
        // The example in Stremio's own source: five episodes, all watched.
        let field = "tt2934286:1:5:5:eJyTZwAAAEAAIA==";
        let all: Vec<String> = (1..=9).map(|n| format!("tt2934286:1:{n}")).collect();
        assert_eq!(watched_episodes(field, &all), all[..5]);
        // A special added in front since then moves everything by one.
        let mut later = all.clone();
        later.insert(0, "tt2934286:0:1".to_owned());
        assert_eq!(watched_episodes(field, &later), all[..5]);
        // Nothing sensible to say: nothing is marked.
        let none: [&str; 0] = [];
        assert_eq!(watched_episodes(field, &ids(&["tt2934286:9:9"])), none);
        let garbled = "tt1:1:1:1:not base64!";
        assert_eq!(watched_episodes(garbled, &ids(&["tt1:1:1"])), none);
        assert_eq!(watched_episodes("", &all), none);
        assert_eq!(watched_episodes("undefined:1:eJwDAAAAAAE=", &all), none);
    }

    #[test]
    fn a_series_watch_count_does_not_finish_its_current_episode() {
        let state = StremioItemState {
            time_offset: Some(600_000),
            duration: Some(3_000_000),
            video_id: Some("tt1:2:3".to_owned()),
            times_watched: Some(12),
            ..StremioItemState::default()
        };
        let (key, progress) = last_played(TitleKind::Series, &state).expect("in progress");
        assert_eq!(key, "2:3");
        assert!(!progress.watched);
        let film = last_played(TitleKind::Movie, &state).expect("a film");
        assert!(film.1.watched, "for a film the count is about the film");
        // Moved on to the next episode, which isn't started.
        let next = StremioItemState {
            time_offset: Some(1),
            ..state
        };
        assert_eq!(last_played(TitleKind::Series, &next), None);
    }

    #[tokio::test]
    async fn brings_a_whole_account_over() {
        use crate::endpoint::fake::Fake;
        let api = Fake::start("https://api.strem.io", |asked| {
            let body = if asked.line.ends_with("/login") {
                if !asked.body.contains("right") {
                    return (
                        200,
                        json!({"error": {"code": 2, "message": "Wrong password"}}),
                    );
                }
                json!({"authKey": "key"})
            } else if asked.line.ends_with("/addonCollectionGet") {
                json!({"addons": [{
                    "transportUrl": "https://a.example/manifest.json",
                    "manifest": {"id": "a", "name": "A", "version": "1", "resources": ["stream"]}
                }]})
            } else {
                json!([
                    {
                        "_id": "tt2934286", "name": "A series", "type": "series",
                        "poster": "https://img.example/p.jpg", "removed": false, "temp": false,
                        "state": {
                            "timeOffset": 600_000, "duration": 3_000_000,
                            "video_id": "tt2934286:1:6", "timesWatched": 5, "flaggedWatched": 0,
                            "lastWatched": "2025-03-01T12:34:56Z",
                            "watched": "tt2934286:1:5:5:eJyTZwAAAEAAIA=="
                        }
                    },
                    {
                        "_id": "tt5", "name": "Only started", "type": "movie",
                        "removed": true, "temp": true,
                        "state": {"timeOffset": 900_000, "duration": 6_000_000, "video_id": "tt5"}
                    },
                    {
                        "_id": "tt6", "name": "Taken out", "type": "movie",
                        "removed": true, "temp": false,
                        "state": {"timeOffset": 900_000, "duration": 6_000_000}
                    }
                ])
            };
            (200, json!({ "result": body }))
        })
        .await;
        let cinemeta = Fake::start("https://v3-cinemeta.strem.io", |_| {
            // Out of order on purpose.
            let videos: Vec<_> = (1..=8)
                .rev()
                .map(|n| json!({"id": format!("tt2934286:1:{n}"), "season": 1, "episode": n}))
                .collect();
            (200, json!({"meta": {"videos": videos}}))
        })
        .await;

        let wrong = import_account("me@example.com", "wrong", "").await;
        assert!(format!("{:#}", wrong.expect_err("refused")).contains("Wrong password"));

        let got = import_account("me@example.com", "right", "")
            .await
            .expect("import");
        assert_eq!(got.addons.len(), 1);
        assert_eq!(got.skipped, [""; 0]);
        let names: Vec<_> = got.titles.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["A series", "Only started"]);
        assert!(!got.titles[1].in_library);

        let series = &got.titles[0];
        assert_eq!(series.poster.as_deref(), Some("https://img.example/p.jpg"));
        let watched: Vec<_> = series
            .progress
            .iter()
            .filter(|(_, p)| p.watched)
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(watched, ["1:1", "1:2", "1:3", "1:4", "1:5"]);
        let newest = series
            .progress
            .iter()
            .max_by_key(|(_, p)| p.last_watched_at)
            .expect("progress");
        assert_eq!(newest.0, "1:6", "the one in progress is what continues");
        assert!((newest.1.position_secs - 600.0).abs() < 0.01);
        assert!(cinemeta.was_asked("/meta/series/tt2934286.json"));
        assert_eq!(api.asked().len(), 4);
    }
}
