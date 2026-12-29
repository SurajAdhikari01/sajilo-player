//! VPN Guard (`C2`): network interface discovery, SOCKS5 validation, and opt-in IP leak check.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A local network interface discovered from the OS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VpnInterface {
    /// OS interface name (e.g. `utun4`, `wg0`, `en0`).
    pub name: String,
    /// True when the name matches common VPN / tunnel adapters.
    pub is_vpn: bool,
    /// True when the interface currently has a non-unspecified IP address.
    pub up: bool,
}

/// Result of an opt-in IP leak check against `api.ipify.org`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IpCheckResult {
    /// Public IP seen on a direct connection (if reachable).
    pub direct_ip: Option<String>,
    /// Public IP seen through the configured `socks5` / `socks5h` proxy (if configured).
    pub proxy_ip: Option<String>,
}

/// Status of the opt-in IP leak check shown in Settings.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub enum IpCheckStatus {
    /// Not run yet.
    #[default]
    Idle,
    /// Check is currently in flight.
    Checking,
    /// Check finished.
    Done(IpCheckResult),
    /// Check failed with a calm message.
    Error(String),
}

#[derive(Deserialize)]
struct IpifyResponse {
    ip: String,
}

/// Returns true when `name` looks like a VPN or tunnel interface.
#[must_use]
pub fn is_vpn_interface(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "utun",
        "wg",
        "tun",
        "tap",
        "wintun",
        "wireguard",
        "mullvad",
        "proton",
        "nordlynx",
        "tailscale",
        "ppp",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix) || lower.contains(prefix))
}

/// Lists local network interfaces, with VPN tunnel interfaces sorted first.
#[must_use]
pub fn list_interfaces() -> Vec<VpnInterface> {
    let Ok(addrs) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut by_name: BTreeMap<String, bool> = BTreeMap::new();
    for iface in addrs {
        if iface.is_loopback() {
            continue;
        }
        let has_ip = !iface.ip().is_unspecified();
        let entry = by_name.entry(iface.name).or_insert(false);
        if has_ip {
            *entry = true;
        }
    }
    let mut out: Vec<VpnInterface> = by_name
        .into_iter()
        .map(|(name, up)| VpnInterface {
            is_vpn: is_vpn_interface(&name),
            name,
            up,
        })
        .collect();
    out.sort_by(|a, b| b.is_vpn.cmp(&a.is_vpn).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Returns true if the named network interface is currently up with an assigned IP.
#[must_use]
pub fn is_interface_up(name: &str) -> bool {
    let Ok(addrs) = if_addrs::get_if_addrs() else {
        return false;
    };
    addrs
        .into_iter()
        .any(|iface| iface.name == name && !iface.is_loopback() && !iface.ip().is_unspecified())
}

/// Validates a `socks5://` or `socks5h://` proxy URL. Empty string is allowed (proxy off).
///
/// # Errors
/// Returns a user-facing reason when the URL is malformed or uses an unsupported scheme.
pub fn validate_socks5_url(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let url = reqwest::Url::parse(trimmed)
        .map_err(|_| "Proxy URL must look like socks5h://127.0.0.1:1080".to_owned())?;
    match url.scheme() {
        "socks5" | "socks5h" => {}
        other => {
            return Err(format!(
                "Unsupported proxy scheme `{other}`; use socks5h:// or socks5://"
            ));
        }
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("Proxy URL is missing a host".to_owned());
    }
    if url.port().is_none() {
        return Err("Proxy URL is missing a port (e.g. :1080)".to_owned());
    }
    Ok(())
}

/// Parses an `api.ipify.org?format=json` response body.
///
/// # Errors
/// Returns an error message when the JSON is invalid or the IP field is empty.
pub fn parse_ipify_json(body: &str) -> Result<String, String> {
    let parsed: IpifyResponse = serde_json::from_str(body)
        .map_err(|_| "IP echo service returned an unexpected response".to_owned())?;
    let ip = parsed.ip.trim().to_owned();
    if ip.is_empty() {
        return Err("IP echo service returned an empty IP".to_owned());
    }
    Ok(ip)
}

/// Queries `https://api.ipify.org?format=json` directly and (if configured) through `socks5_proxy`.
///
/// # Errors
/// Returns a calm error string if neither check succeeds.
pub async fn check_ip_leak(socks5_proxy: Option<&str>) -> Result<IpCheckResult, String> {
    let direct_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| format!("Could not build HTTP client: {e}"))?;

    let direct_ip = fetch_ip(&direct_client).await.ok();

    let proxy_ip = if let Some(proxy_url) = socks5_proxy.map(str::trim).filter(|s| !s.is_empty()) {
        validate_socks5_url(proxy_url)?;
        let proxy = reqwest::Proxy::all(proxy_url)
            .map_err(|e| format!("Invalid SOCKS5 proxy `{proxy_url}`: {e}"))?;
        let proxied_client = reqwest::Client::builder()
            .proxy(proxy)
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| format!("Could not build proxied HTTP client: {e}"))?;
        Some(fetch_ip(&proxied_client).await?)
    } else {
        None
    };

    if direct_ip.is_none() && proxy_ip.is_none() {
        return Err("Could not reach api.ipify.org".to_owned());
    }

    Ok(IpCheckResult {
        direct_ip,
        proxy_ip,
    })
}

async fn fetch_ip(client: &reqwest::Client) -> Result<String, String> {
    let resp = client
        .get("https://api.ipify.org?format=json")
        .send()
        .await
        .map_err(|e| format!("IP check failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("api.ipify.org returned HTTP {}", resp.status()));
    }
    let body = resp
        .text()
        .await
        .map_err(|e| format!("Reading IP check response failed: {e}"))?;
    parse_ipify_json(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_vpn_interface_names() {
        assert!(is_vpn_interface("utun4"));
        assert!(is_vpn_interface("wg0"));
        assert!(is_vpn_interface("tun0"));
        assert!(is_vpn_interface("tap0"));
        assert!(is_vpn_interface("Mullvad"));
        assert!(is_vpn_interface("Wintun Userspace Tunnel"));
        assert!(!is_vpn_interface("en0"));
        assert!(!is_vpn_interface("eth0"));
        assert!(!is_vpn_interface("wlan0"));
    }

    #[test]
    fn validates_socks5_urls() {
        assert!(validate_socks5_url("").is_ok());
        assert!(validate_socks5_url("socks5h://127.0.0.1:1080").is_ok());
        assert!(validate_socks5_url("socks5://user:pass@10.64.0.1:1080").is_ok());
        assert!(validate_socks5_url("http://127.0.0.1:8080").is_err());
        assert!(validate_socks5_url("socks5h://127.0.0.1").is_err());
        assert!(validate_socks5_url("not a url").is_err());
    }

    #[test]
    fn parses_ipify_json_response() {
        assert_eq!(
            parse_ipify_json(r#"{"ip":"203.0.113.42"}"#),
            Ok("203.0.113.42".to_owned())
        );
        assert!(parse_ipify_json(r#"{"ip":""}"#).is_err());
        assert!(parse_ipify_json("not json").is_err());
    }
}
