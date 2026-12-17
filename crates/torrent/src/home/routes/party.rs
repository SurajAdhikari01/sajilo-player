//! Watch together's routes: start a group, list the open ones, join, check
//! in (and catch up), steer, leave.

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::{Auth, From, HomeShared, Shared, allowed_item, error, json, no_store, signed_out};
use crate::home::party::{self, Member, Party, Play, Start};

/// Marks whether this device leads the group.
fn with_me(mut value: serde_json::Value, p: &Party, session: &str) -> serde_json::Value {
    value["host_me"] = serde_json::Value::Bool(p.host_session == session);
    value
}

/// A group as the web app sees it.
fn party_json(p: &Party, now_ms: u64) -> serde_json::Value {
    let mut members: Vec<&Member> = p.members.values().collect();
    members.sort_by(|a, b| a.name.cmp(&b.name));
    serde_json::json!({
        "id": p.id,
        "key": p.key,
        "label": p.label,
        "host": p.host,
        "together": p.together,
        "version": p.version,
        "paused": p.paused,
        "expected_secs": p.expected_secs(now_ms),
        "members": members,
    })
}

fn member(s: &HomeShared, auth: &Auth) -> Member {
    let device = s
        .sessions
        .lock()
        .ok()
        .and_then(|sessions| sessions.by_token.get(&auth.token).map(|x| x.device.clone()))
        .unwrap_or_default();
    Member {
        name: auth.name.clone(),
        device,
        seen_ms: 0,
        joined_ms: 0,
    }
}

fn gone() -> Response {
    error(StatusCode::NOT_FOUND, "That watch party has ended.")
}

#[derive(Deserialize)]
pub(super) struct StartBody {
    key: String,
    position_secs: f64,
    #[serde(default)]
    paused: bool,
    #[serde(default = "yes")]
    together: bool,
}

const fn yes() -> bool {
    true
}

pub(super) async fn start(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let Ok(asked) = serde_json::from_slice::<StartBody>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let item = match allowed_item(&s, &auth, &asked.key) {
        Ok(item) => item,
        Err(response) => return response,
    };
    let position = if asked.position_secs.is_finite() {
        asked.position_secs.max(0.0)
    } else {
        0.0
    };
    let now = party::now_ms();
    let start = Start {
        session: auth.id.clone(),
        member: member(&s, &auth),
        key: item.key.clone(),
        title_id: item.title_id.clone(),
        label: item.label(),
        play: Play {
            position_secs: position,
            paused: asked.paused,
        },
        together: asked.together,
    };
    let Ok(mut parties) = s.parties.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Some(id) = parties.start(start, now) else {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many watch parties are going. Try again in a minute.",
        );
    };
    let body = parties
        .get(&id)
        .map(|p| with_me(party_json(p, now), p, &auth.id));
    drop(parties);
    s.devices_changed();
    no_store(json(&body))
}

/// Open groups this device may join.
pub(super) async fn list(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let now = party::now_ms();
    let Ok(mut parties) = s.parties.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    parties.prune(now);
    let open: Vec<serde_json::Value> = parties
        .all()
        .into_iter()
        .filter(|p| auth.access.allows(&p.title_id) && s.item(&p.key).is_some())
        .map(|p| {
            let mut value = party_json(p, now);
            value["mine"] = serde_json::Value::Bool(p.members.contains_key(&auth.id));
            value
        })
        .collect();
    drop(parties);
    no_store(json(&serde_json::json!({ "parties": open })))
}

pub(super) async fn join(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let now = party::now_ms();
    let me = member(&s, &auth);
    let Ok(mut parties) = s.parties.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let allowed = parties
        .get(&id)
        .is_some_and(|p| auth.access.allows(&p.title_id));
    if !allowed {
        return gone();
    }
    let body = parties
        .join(&id, &auth.id, me, now)
        .map(|p| with_me(party_json(p, now), p, &auth.id));
    drop(parties);
    s.devices_changed();
    body.map_or_else(gone, |b| no_store(json(&b)))
}

/// A member checks in: where the group is now.
pub(super) async fn check(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let now = party::now_ms();
    let body = s.parties.lock().ok().and_then(|mut parties| {
        parties.prune(now);
        parties
            .seen(&id, &auth.id, now)
            .map(|p| with_me(party_json(p, now), p, &auth.id))
    });
    body.map_or_else(gone, |b| no_store(json(&b)))
}

#[derive(Deserialize)]
pub(super) struct SetBody {
    #[serde(default)]
    position_secs: Option<f64>,
    #[serde(default)]
    paused: bool,
    /// The host changes how the group syncs.
    #[serde(default)]
    together: Option<bool>,
}

/// A member paused, played or seeked: for everyone.
pub(super) async fn set(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    let Ok(asked) = serde_json::from_slice::<SetBody>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let now = party::now_ms();
    let Ok(mut parties) = s.parties.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if let Some(on) = asked.together
        && parties.set_together(&id, &auth.id, on, now).is_none()
    {
        return error(StatusCode::FORBIDDEN, "Only the host can change that.");
    }
    if let Some(position_secs) = asked.position_secs {
        let play = Play {
            position_secs,
            paused: asked.paused,
        };
        if parties.set(&id, &auth.id, play, now).is_none() {
            return gone();
        }
    }
    let body = parties
        .get(&id)
        .map(|p| with_me(party_json(p, now), p, &auth.id));
    drop(parties);
    body.map_or_else(gone, |b| no_store(json(&b)))
}

pub(super) async fn leave(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(auth) = s.auth(&headers, from) else {
        return signed_out();
    };
    if let Ok(mut parties) = s.parties.lock() {
        parties.leave(&id, &auth.id);
    }
    s.devices_changed();
    StatusCode::NO_CONTENT.into_response()
}
