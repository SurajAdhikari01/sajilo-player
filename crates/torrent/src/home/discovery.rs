//! Telling the house where Sajilo is.
//!
//! Over mDNS (Bonjour) this computer answers to `sajilo.local` (or a name made
//! from the server's name), so phones can type a short address, and it
//! announces an `_http._tcp` service, which Bonjour browsers and TV apps
//! list, plus `_sajilo._tcp` for other copies of Sajilo.

use std::net::IpAddr;

/// The service other copies of Sajilo look for.
pub const SAJILO_SERVICE: &str = "_sajilo._tcp.local.";
/// The plain web service Bonjour browsers list.
const HTTP_SERVICE: &str = "_http._tcp.local.";

/// The host label for server `name`: lower-case letters, digits and dashes,
/// "sajilo" when nothing usable is left.
#[must_use]
pub fn host_label(name: &str) -> String {
    let mut label = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            label.push(c.to_ascii_lowercase());
        } else if !label.is_empty() && !label.ends_with('-') {
            label.push('-');
        }
    }
    let label = label.trim_end_matches('-');
    let label: String = label.chars().take(40).collect();
    if label.is_empty() {
        "sajilo".to_owned()
    } else {
        label
    }
}

/// The address to type: `http://label.local`, with the port unless it's 80.
#[must_use]
pub fn local_url(label: &str, port: u16) -> String {
    if port == 80 {
        format!("http://{label}.local")
    } else {
        format!("http://{label}.local:{port}")
    }
}

/// The address by IP, for devices that can't look up `.local` names.
#[must_use]
pub fn ip_url(ip: IpAddr, port: u16) -> String {
    let host = match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };
    if port == 80 {
        format!("http://{host}")
    } else {
        format!("http://{host}:{port}")
    }
}

/// The announcement; it stops when dropped.
pub struct Announcer {
    daemon: mdns_sd::ServiceDaemon,
}

impl Announcer {
    /// Announces server `name` on `port` as `label.local`.
    ///
    /// # Errors
    /// Fails when mDNS can't start or the service can't be registered.
    pub fn start(name: &str, label: &str, port: u16) -> anyhow::Result<Self> {
        let daemon = mdns_sd::ServiceDaemon::new()?;
        // The server listens on IPv4 only. Announcing this computer's IPv6
        // addresses too makes phones try those first and hang until they
        // time out, so `sajilo.local` seems not to work.
        daemon.disable_interface(mdns_sd::IfKind::IPv6)?;
        let host = format!("{label}.local.");
        let txt = [("path", "/"), ("version", env!("CARGO_PKG_VERSION"))];
        for service in [HTTP_SERVICE, SAJILO_SERVICE] {
            let info = mdns_sd::ServiceInfo::new(service, name, &host, "", port, &txt[..])?
                .enable_addr_auto();
            daemon.register(info)?;
        }
        Ok(Self { daemon })
    }
}

impl Drop for Announcer {
    fn drop(&mut self) {
        let _best_effort = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_labels_are_dns_safe() {
        assert_eq!(host_label("Sajilo"), "sajilo");
        assert_eq!(host_label("Living Room TV!"), "living-room-tv");
        assert_eq!(host_label("  "), "sajilo");
        assert_eq!(host_label("सजिलो"), "sajilo");
    }

    #[test]
    fn urls_leave_out_port_80() {
        assert_eq!(local_url("sajilo", 80), "http://sajilo.local");
        assert_eq!(local_url("sajilo", 8483), "http://sajilo.local:8483");
        let ip: IpAddr = [192, 168, 1, 20].into();
        assert_eq!(ip_url(ip, 8483), "http://192.168.1.20:8483");
    }
}
