//! LAN casting to Chromecasts, DLNA TVs and mobile web browsers.

use serde::Serialize;

pub mod chromecast;
pub mod dlna;
pub mod handoff;
pub mod orders;
pub mod subtitle;
pub mod web_player;

/// How loud a TV is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Volume {
    /// 0 to 100.
    pub level: u8,
    /// Muted, whatever its level.
    pub muted: bool,
}

/// What to tell the viewer when looking for TVs failed.
///
/// macOS refuses
/// multicast with "No route to host" (or "Network is unreachable") until the
/// app is allowed on the local network, which otherwise reads as a cryptic
/// network fault.
#[must_use]
pub fn search_error_message(error: &anyhow::Error) -> String {
    let blocked = error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::raw_os_error)
            .is_some_and(|code| code == 65 || code == 51)
            || {
                let text = cause.to_string();
                text.contains("No route to host") || text.contains("Network is unreachable")
            }
    });
    if blocked && cfg!(target_os = "macos") {
        "Your Mac is blocking the search for TVs. Allow Sajilo in System Settings \
         › Privacy & Security › Local Network, then search again."
            .to_owned()
    } else if blocked {
        "Couldn't search this network for TVs. Check you're on Wi-Fi or Ethernet \
         and that a VPN isn't routing all traffic."
            .to_owned()
    } else {
        format!("Couldn't search for TVs: {}", crate::plain::why(error))
    }
}

#[cfg(test)]
mod tests {
    use super::search_error_message;

    #[test]
    fn a_blocked_search_says_what_to_do() {
        let io = std::io::Error::from_raw_os_error(65);
        let err = anyhow::Error::new(io).context("failed to send SSDP M-SEARCH datagram");
        let message = search_error_message(&err);
        assert!(message.contains("Local Network") || message.contains("VPN"));
        assert!(!message.contains("os error"));
    }

    #[test]
    fn other_failures_keep_their_reason() {
        let err = anyhow::anyhow!("failed to bind UDP socket");
        assert!(search_error_message(&err).contains("failed to bind UDP socket"));
    }
}
