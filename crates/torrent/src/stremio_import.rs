//! One-click migration from Stremio: imports addons, library items, and watch
//! progress, then discards the `authKey` immediately without storing it.

use std::time::Duration;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::addon::Manifest;
use crate::addon::client::manifest as fetch_manifest;
use crate::addon::store::InstalledAddon;
use crate::library::{MOVIE_KEY, Progress, TitleKind, episode_key};

const STREMIO_API: &str = "https://api.strem.io/api";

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
    /// Optional `(video_key, Progress)` to merge.
    pub progress: Option<(String, Progress)>,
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

/// Maps one Stremio `libraryItem` into an [`ImportedTitle`], skipping removed or
/// temporary items.
#[must_use]
pub fn map_library_item(item: &StremioLibraryItem) -> Option<ImportedTitle> {
    if item.removed || item.temp || item.id.trim().is_empty() || item.name.trim().is_empty() {
        return None;
    }
    let kind = match item.kind.as_str() {
        "movie" => TitleKind::Movie,
        "series" => TitleKind::Series,
        _ => return None,
    };
    let imdb_id = item.id.starts_with("tt").then(|| item.id.clone());
    let progress = item.state.as_ref().and_then(|st| {
        #[expect(
            clippy::cast_precision_loss,
            reason = "durations are well under 2^53 ms"
        )]
        let position_secs = st.time_offset.unwrap_or(0) as f64 / 1000.0;
        #[expect(
            clippy::cast_precision_loss,
            reason = "durations are well under 2^53 ms"
        )]
        let duration_secs = st.duration.unwrap_or(0) as f64 / 1000.0;
        let watched = st.times_watched.unwrap_or(0) > 0
            || st.flagged_watched.unwrap_or(0) > 0
            || (duration_secs > 0.0 && position_secs / duration_secs >= 0.85);
        if position_secs <= 0.0 && !watched {
            return None;
        }
        let key = parse_stremio_video_key(kind, st.video_id.as_deref());
        let last_watched_at = parse_last_watched_secs(st.last_watched.as_deref());
        Some((
            key,
            Progress {
                watched,
                position_secs,
                duration_secs,
                last_watched_at,
                ..Progress::default()
            },
        ))
    });

    Some(ImportedTitle {
        id: item.id.clone(),
        imdb_id,
        kind,
        name: item.name.clone(),
        poster: item.poster.clone(),
        progress,
    })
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
        .post(format!("{STREMIO_API}/{endpoint}"))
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

    let mut titles: Vec<ImportedTitle> = items_raw.iter().filter_map(map_library_item).collect();
    if !tmdb_key.trim().is_empty() {
        for title in &mut titles {
            if let Some(imdb) = title.imdb_id.as_deref()
                && let Ok(Some(tmdb_id)) =
                    crate::discovery::find_by_imdb(tmdb_key, imdb, title.kind).await
            {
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
        let (_, progress) = mapped[0].progress.as_ref().expect("progress");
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
        let (key, prog) = got.progress.as_ref().expect("got progress");
        assert_eq!(key, "2:5");
        assert!((prog.position_secs - 1250.0).abs() < 0.01);
        assert!((prog.duration_secs - 3600.0).abs() < 0.01);
        assert!(!prog.watched);
        assert_eq!(prog.last_watched_at, 1_740_832_496);

        let matrix = &mapped[1];
        let (mkey, mprog) = matrix.progress.as_ref().expect("matrix progress");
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
}
