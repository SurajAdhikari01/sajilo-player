//! What a device changes in its profile: a video marked watched or not, and
//! titles on My list.

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse as _, Response};
use serde::Deserialize;

use super::{From, HomeReport, Shared, allowed_item, browse, error, now_secs, signed_out};
use crate::home::Who;
use crate::library::Title;

/// A video marked watched, or not watched, on a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked {
    /// The profile that did.
    pub profile: String,
    /// The video's title.
    pub title_id: String,
    /// The video's key within the title.
    pub video_key: String,
    /// Its torrent and file, if it's a torrent's.
    pub download: Option<(String, usize)>,
    /// Watched rather than not.
    pub watched: bool,
}

/// A title put on My list, or taken off it, on a device.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    /// The profile that did.
    pub profile: String,
    /// The title, with its details.
    pub title: Title,
    /// Put on rather than taken off.
    pub on: bool,
}

#[derive(Deserialize)]
pub(super) struct Switch {
    on: bool,
}

const GUESTS: &str = "Guests have no list and no history. Sign in with a profile.";

pub(super) async fn watched(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(key): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let Ok(Switch { on }) = serde_json::from_slice(&body) else {
        return error(StatusCode::BAD_REQUEST, "Bad request.");
    };
    let item = match allowed_item(&s, &auth, &key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let Who::Profile(profile) = auth.who else {
        return error(StatusCode::FORBIDDEN, GUESTS);
    };
    if let Ok(mut catalog) = s.catalog.write() {
        let mine = catalog.progress.entry(profile.clone()).or_default();
        let place = mine.entry(key).or_default();
        place.watched = on;
        place.last_watched_at = now_secs();
        if !on {
            place.position_secs = 0.0;
        }
    }
    let _closed = s.reports.send(HomeReport::Marked(Marked {
        profile,
        title_id: item.title_id,
        video_key: item.video_key,
        download: item.download,
        watched: on,
    }));
    StatusCode::NO_CONTENT.into_response()
}

pub(super) async fn list(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let Ok(Switch { on }) = serde_json::from_slice(&body) else {
        return error(StatusCode::BAD_REQUEST, "Bad request.");
    };
    if !auth.access.allows(&id) {
        return error(StatusCode::NOT_FOUND, "Couldn't find that title.");
    }
    let here = s.library_title(&id);
    // A title from Discover is known only to someone who may browse.
    let title = if here.is_some() || !auth.can_browse() {
        here
    } else {
        browse::title_for(&s, &id).await
    };
    let Some(title) = title else {
        return error(StatusCode::NOT_FOUND, "Couldn't find that title.");
    };
    if on && auth.kids && !browse::kids_allowed(&title) {
        return error(StatusCode::FORBIDDEN, "That isn't for a Kids profile.");
    }
    let Who::Profile(profile) = auth.who else {
        return error(StatusCode::FORBIDDEN, GUESTS);
    };
    if let Ok(mut catalog) = s.catalog.write() {
        let mine = catalog.lists.entry(profile.clone()).or_default();
        if on {
            mine.insert(id.clone());
            catalog.titles.entry(id).or_insert_with(|| title.clone());
        } else {
            mine.remove(&id);
        }
    }
    let _closed = s
        .reports
        .send(HomeReport::Listed(Box::new(Listed { profile, title, on })));
    StatusCode::NO_CONTENT.into_response()
}
