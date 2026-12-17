//! New devices asking to join, when the computer wants to be asked.

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, header};
use axum::response::Response;

use super::{From, HomeShared, Shared, cookie, json, no_store, set_cookie};
use crate::home::gate::{DEVICE_COOKIE, DEVICE_FOR, Door};
use crate::home::sessions::device_name;
use crate::library::now_secs;

/// The device's cookie, and a new one to set when it has none.
pub(super) fn device_of(headers: &HeaderMap) -> (String, bool) {
    cookie(headers, DEVICE_COOKIE)
        .filter(|d| d.len() >= 16)
        .map_or_else(
            || (crate::torznab_server::new_api_key(), true),
            |d| (d, false),
        )
}

/// Sets the device's cookie on `response` when it was just made.
pub(super) fn with_device(response: Response, device: &str, new: bool) -> Response {
    if new {
        set_cookie(response, DEVICE_COOKIE, device, DEVICE_FOR)
    } else {
        response
    }
}

fn agent(headers: &HeaderMap) -> String {
    device_name(
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default(),
    )
}

impl HomeShared {
    /// Where the device with cookie `device` stands.
    pub(super) fn door(&self, device: &str) -> Door {
        let ask = self.directory.read().is_ok_and(|d| d.ask);
        self.gate
            .lock()
            .map_or(Door::Ask, |g| g.door(Some(device), ask, now_secs()))
    }

    /// Lets the device in from now on.
    pub(super) fn allow_device(
        &self,
        device: &str,
        headers: &HeaderMap,
        from: std::net::SocketAddr,
    ) {
        let changed = self.gate.lock().is_ok_and(|mut g| {
            g.allow(device, &agent(headers), &from.ip().to_string(), now_secs())
        });
        if changed {
            self.save_gate();
        }
    }
}

/// The device asks to join.
pub(super) async fn knock(
    State(s): State<Shared>,
    ConnectInfo(from): From,
    headers: HeaderMap,
) -> Response {
    let (device, new) = device_of(&headers);
    let door = s.door(&device);
    if door == Door::Ask {
        let news = s.gate.lock().is_ok_and(|mut g| {
            g.knock(
                &device,
                &agent(&headers),
                &from.ip().to_string(),
                now_secs(),
            )
        });
        if news {
            s.devices_changed();
        }
    }
    let door = s.door(&device);
    with_device(
        no_store(json(&serde_json::json!({ "door": door.as_str() }))),
        &device,
        new,
    )
}
