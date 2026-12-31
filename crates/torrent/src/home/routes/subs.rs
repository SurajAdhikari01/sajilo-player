//! Subtitles for a device: the files that came with a video, those the
//! computer found before, and new ones searched for online. Also where its
//! opening and credits are.

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use super::{
    From, HomeShared, Shared, allowed_item, error, json, no_store, now_secs, signed_out, typed,
};
use crate::home::Who;
use crate::home::media::{MediaItem, language_name};
use crate::library::{Title, parse_episode_key};
use crate::subtitles::{self, AddonSource, Sources, SubtitleHit, SubtitleQuery};

/// Searches remembered until one of their subtitles is picked, at most.
const KEPT_SEARCHES: usize = 40;

/// Hits shown for one search, at most.
const SHOWN_HITS: usize = 40;

/// A subtitle file bigger than this isn't one.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// A subtitle file a device can turn on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Shown {
    /// What its address ends with.
    id: String,
    label: String,
    language: String,
}

/// The title's `IMDb` id, when known.
fn imdb(title: &Title) -> Option<String> {
    title
        .imdb_id
        .clone()
        .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()))
}

/// The files a device can turn on for `item`: each with where it is read from.
fn files(s: &HomeShared, item: &MediaItem) -> Vec<(Shown, String)> {
    let dir = s.finder.read().ok().and_then(|f| f.subtitles_dir.clone());
    let kept = dir
        .map(|dir| subtitles::all_kept(&dir, &item.token()))
        .unwrap_or_default();
    let mut found: Vec<(Shown, String)> = kept
        .into_iter()
        .enumerate()
        .map(|(n, (language, path))| {
            let name = language_name(&language);
            let label = if name.is_empty() {
                "Found online".to_owned()
            } else {
                format!("{name} · found online")
            };
            let shown = Shown {
                id: format!("kept{n}"),
                label,
                language,
            };
            (shown, path.to_string_lossy().into_owned())
        })
        .collect();
    let shipped = item.subtitle_files.iter().enumerate();
    found.extend(shipped.map(|(n, (name, source))| {
        let language = subtitles::named_language(name);
        let shown = Shown {
            id: format!("file{n}"),
            label: language.map_or_else(|| name.clone(), |l| format!("{l} · {name}")),
            language: String::new(),
        };
        (shown, source.clone())
    }));
    found
}

/// Where to search for `item`'s subtitles, and what for.
fn ask(s: &HomeShared, item: &MediaItem, language: &str) -> Option<(Sources, SubtitleQuery)> {
    let title = s.library_title(&item.title_id)?;
    let finder = s.finder.read().ok()?.clone();
    let episode = parse_episode_key(&item.video_key);
    let imdb_id = imdb(&title);
    let addons = imdb_id.as_ref().map(|imdb| {
        let video_id = match episode {
            Some((season, episode)) => format!("{imdb}:{season}:{episode}"),
            None => imdb.clone(),
        };
        let addons = finder
            .addons
            .iter()
            .filter(|a| {
                a.manifest
                    .supports("subtitles", title.kind.stremio(), &video_id)
            })
            .map(|a| AddonSource {
                name: a.name.clone(),
                base: a.base.clone(),
                allow_local: a.allow_local,
            })
            .collect();
        (title.kind, video_id, addons)
    });
    let sources = Sources {
        opensubtitles_key: finder.subtitles_key,
        subdl_key: finder.subdl_key,
        addons,
    };
    let query = SubtitleQuery {
        text: title.name.clone(),
        languages: language.to_owned(),
        season: episode.map(|(s, _)| s),
        episode: episode.map(|(_, e)| e),
        imdb_id,
        kind: Some(title.kind),
    };
    Some((sources, query))
}

/// The files there are for a video, and whether more can be searched for.
pub(super) async fn list(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let item = match allowed_item(&s, &auth, &key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let languages = s
        .finder
        .read()
        .map(|f| f.subtitle_languages.clone())
        .unwrap_or_default();
    let can_search = matches!(auth.who, Who::Profile(_))
        && ask(&s, &item, &languages).is_some_and(|(sources, _)| sources.any());
    let files: Vec<Shown> = files(&s, &item).into_iter().map(|(f, _)| f).collect();
    let languages: Vec<serde_json::Value> = languages
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::json!({ "code": l, "name": language_name(l) }))
        .collect();
    no_store(json(&serde_json::json!({
        "files": files,
        "can_search": can_search,
        "languages": languages,
    })))
}

/// One of a video's subtitle files, as `WebVTT` with the video's own times.
pub(super) async fn file(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path((key, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let item = match allowed_item(&s, &auth, &key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let Some((_, source)) = files(&s, &item).into_iter().find(|(f, _)| f.id == id) else {
        return error(
            StatusCode::NOT_FOUND,
            "Those subtitles aren't here any more.",
        );
    };
    match as_vtt(&source).await {
        Ok(text) => no_store(typed(text.into_response(), "text/vtt; charset=utf-8")),
        Err(e) => {
            tracing::warn!(error = format!("{e:#}"), "subtitles for a device");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Those subtitles couldn't be read.",
            )
        }
    }
}

/// The subtitle file at `source` (a path, or the computer's own address for a
/// file still arriving) as `WebVTT`.
async fn as_vtt(source: &str) -> anyhow::Result<String> {
    use anyhow::Context as _;
    let ending = source.rsplit('.').next().unwrap_or_default();
    let simple = ending.eq_ignore_ascii_case("srt") || ending.eq_ignore_ascii_case("vtt");
    if simple && let Ok(meta) = tokio::fs::metadata(source).await {
        anyhow::ensure!(meta.len() <= MAX_BYTES, "too big for subtitles");
        let raw = String::from_utf8_lossy(&tokio::fs::read(source).await?).into_owned();
        return Ok(if ending.eq_ignore_ascii_case("vtt") {
            raw
        } else {
            crate::stream_server::srt_to_vtt(&raw)
        });
    }
    let ffmpeg = crate::tools::find("ffmpeg").context("ffmpeg isn't installed")?;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        tokio::process::Command::from(crate::tools::quiet(ffmpeg))
            .args(["-v", "error", "-nostdin", "-i", source])
            .args(["-map", "0:s:0", "-c:s", "webvtt", "-f", "webvtt", "-"])
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("the subtitle file took too long")??;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    anyhow::ensure!(
        output.status.success() && text.contains("-->"),
        "no subtitles in it: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(text)
}

#[derive(Deserialize)]
pub(super) struct FindQuery {
    #[serde(default)]
    lang: String,
}

/// Searches online for a video's subtitles in one language.
pub(super) async fn find(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(key): Path<String>,
    Query(query): Query<FindQuery>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    if auth.who == Who::Guest {
        return error(StatusCode::FORBIDDEN, "Guests can't search for subtitles.");
    }
    let item = match allowed_item(&s, &auth, &key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | ',');
    if query.lang.len() > 40 || !query.lang.chars().all(plain) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some((sources, wanted)) = ask(&s, &item, &query.lang).filter(|(s, _)| s.any()) else {
        return error(
            StatusCode::NOT_FOUND,
            "The computer has nowhere to search. Add a free OpenSubtitles or SubDL key in its Settings.",
        );
    };
    let mut hits = match subtitles::search_everywhere(sources, &wanted).await {
        Ok(hits) => hits,
        Err(e) => return error(StatusCode::BAD_GATEWAY, &format!("{e:#}")),
    };
    hits.truncate(SHOWN_HITS);
    let shown: Vec<serde_json::Value> = hits.iter().enumerate().map(shown_hit).collect();
    if let Ok(mut kept) = s.subtitle_hits.lock() {
        if kept.len() >= KEPT_SEARCHES {
            kept.clear();
        }
        kept.insert(format!("{}:{key}", auth.id), hits);
    }
    no_store(json(&serde_json::json!({ "hits": shown })))
}

fn shown_hit((n, hit): (usize, &SubtitleHit)) -> serde_json::Value {
    let name = if hit.release.trim().is_empty() {
        &hit.file_name
    } else {
        &hit.release
    };
    serde_json::json!({
        "n": n,
        "name": name,
        "language": language_name(&hit.language),
        "source": hit.source,
        "downloads": hit.downloads,
        "hearing_impaired": hit.hearing_impaired,
    })
}

#[derive(Deserialize)]
struct Pick {
    n: usize,
}

/// Fetches the subtitle a device picked from its search, and keeps it for the
/// video, on the computer too. Answers with the file to turn on.
pub(super) async fn add(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let item = match allowed_item(&s, &auth, &key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let Ok(pick) = serde_json::from_slice::<Pick>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let hit = s.subtitle_hits.lock().ok().and_then(|kept| {
        kept.get(&format!("{}:{key}", auth.id))
            .and_then(|hits| hits.get(pick.n).cloned())
    });
    let Some(hit) = hit else {
        return error(StatusCode::NOT_FOUND, "Search again, then pick one.");
    };
    let finder = s.finder.read().map(|f| f.clone()).unwrap_or_default();
    let Some(dir) = finder.subtitles_dir else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let local = finder
        .addons
        .iter()
        .any(|a| a.allow_local && a.name == hit.source);
    let saved = match subtitles::fetch_hit(&finder.subtitles_key, &hit, local, &dir).await {
        Ok(path) => subtitles::keep(&dir, &item.token(), &hit.language, &path),
        Err(e) => Err(e),
    };
    if let Err(e) = saved {
        tracing::warn!(error = format!("{e:#}"), "subtitles for a device");
        return error(StatusCode::BAD_GATEWAY, &format!("{e:#}"));
    }
    // The newest kept file is the one just saved.
    files(&s, &item).into_iter().next().map_or_else(
        || StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        |(file, _)| no_store(json(&file)),
    )
}

/// Where a video's opening, recap and credits are, for the skip buttons.
pub(super) async fn skip(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let item = match allowed_item(&s, &auth, &key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let title = s.library_title(&item.title_id);
    let known = title
        .as_ref()
        .and_then(|t| t.skip_segments.get(&item.video_key).copied())
        .or_else(|| s.skips.lock().ok().and_then(|k| k.get(&key).copied()));
    if let Some(known) = known {
        return no_store(json(&known));
    }
    let allowed = s.finder.read().is_ok_and(|f| f.skip_lookup);
    let episode = parse_episode_key(&item.video_key);
    let id = title
        .as_ref()
        .filter(|_| allowed && (episode.is_some() || item.video_key == crate::library::MOVIE_KEY))
        .and_then(imdb)
        .filter(|id| crate::skipdb::valid_imdb(id));
    let Some(id) = id else {
        return no_store(json(&crate::skipdb::Segments::default()));
    };
    let found = crate::skipdb::fetch(&id, episode, now_secs())
        .await
        .unwrap_or_default();
    if let Ok(mut skips) = s.skips.lock() {
        skips.insert(key, found);
    }
    no_store(json(&found))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_devices_subtitles_are_the_kept_ones_then_those_that_came_along() -> anyhow::Result<()>
    {
        let dir = std::env::temp_dir().join(format!("sajilo-subs-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let srt = dir.join("a.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,500\nHello\n")?;
        let item = MediaItem {
            download: Some(("abc".to_owned(), 3)),
            subtitle_files: vec![("Film.ne.srt".to_owned(), srt.to_string_lossy().into_owned())],
            ..MediaItem::default()
        };
        assert_eq!(item.token(), "abc#3");
        subtitles::keep(&dir, &item.token(), "en", &srt)?;
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let shared = HomeShared::new(None, tx);
        shared.set_finder(super::super::Finder {
            subtitles_dir: Some(dir.clone()),
            ..super::super::Finder::default()
        });
        let found = files(&shared, &item);
        let labels: Vec<&str> = found.iter().map(|(f, _)| f.label.as_str()).collect();
        assert_eq!(labels, ["English · found online", "Nepali · Film.ne.srt"]);
        for (_, source) in &found {
            let text = as_vtt(source).await?;
            assert!(text.starts_with("WEBVTT") && text.contains("00:00:01.000 --> 00:00:02.500"));
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
