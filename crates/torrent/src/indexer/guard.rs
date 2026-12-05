//! Network rules for user-configured sources.
//!
//! A custom API is just a URL the viewer typed, so before Sajilo connects to one it
//! checks where the URL leads: only `http`/`https`, and every address the host
//! resolves to must be public (no loopback, private, link-local or other special
//! ranges), unless the viewer allowed local addresses for that indexer. The
//! connection is then pinned to the checked address, so a second DNS answer can't
//! point it somewhere else, and redirects are not followed.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use super::SourceError;

/// Checks `url` and returns the addresses it may connect to.
///
/// # Errors
/// [`SourceError::Blocked`] when the URL is not http(s) or leads to an address that
/// isn't public (and `allow_local` is off); [`SourceError::Unreachable`] when the
/// host doesn't resolve.
pub async fn check(url: &reqwest::Url, allow_local: bool) -> Result<Vec<SocketAddr>, SourceError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(SourceError::Blocked(
            "only http:// and https:// are allowed".to_owned(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(SourceError::Blocked(
            "put credentials in a header or parameter, not in the URL".to_owned(),
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| SourceError::Blocked("the URL has no host".to_owned()))?;
    let port = url.port_or_known_default().unwrap_or(80);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| SourceError::Unreachable(format!("couldn't look up {host}: {e}")))?
            .collect()
    };
    if addrs.is_empty() {
        return Err(SourceError::Unreachable(format!("{host} has no address")));
    }
    if !allow_local && let Some(bad) = addrs.iter().find(|a| !is_public(a.ip())) {
        return Err(SourceError::Blocked(format!(
            "{host} leads to {}, a local or private address; allow local addresses for this indexer if that's intended",
            bad.ip()
        )));
    }
    Ok(addrs)
}

/// A client that connects only to `addrs` for the URL's host and doesn't follow
/// redirects.
///
/// # Errors
/// Fails when the HTTP client can't be built.
pub fn pinned_client(
    url: &reqwest::Url,
    addrs: &[SocketAddr],
) -> Result<reqwest::Client, SourceError> {
    let mut builder = reqwest::Client::builder()
        .user_agent(super::USER_AGENT)
        .timeout(super::SOURCE_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none());
    if let Some(host) = url.host_str()
        && host.parse::<IpAddr>().is_err()
    {
        builder = builder.resolve_to_addrs(host, addrs);
    }
    builder.build().map_err(SourceError::from)
}

/// Checks `url` against [`check`] and returns an HTTP client for it.
///
/// IP-literal hosts reuse the shared pooled client; hostnames get a client
/// pinned to the resolved addresses so DNS cannot rebind between check and send.
///
/// # Errors
/// Fails when [`check`] rejects the URL or the HTTP client cannot be built.
pub async fn client_for(
    url: &reqwest::Url,
    allow_local: bool,
) -> Result<reqwest::Client, SourceError> {
    let addrs = check(url, allow_local).await?;
    let is_ip_literal = url
        .host_str()
        .map(|h| h.trim_start_matches('[').trim_end_matches(']'))
        .is_some_and(|h| h.parse::<IpAddr>().is_ok());
    if is_ip_literal {
        super::client()
    } else {
        pinned_client(url, &addrs)
    }
}

/// Whether a link found in a result may be followed: http(s) to a host that isn't
/// written as a local or private address. (Names are checked again when the link
/// is opened.)
#[must_use]
pub fn plausible_public_link(link: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(link) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_public(ip);
    }
    let name = host.to_ascii_lowercase();
    let last = name.rsplit('.').next().unwrap_or_default();
    name != "localhost" && last != "localhost" && last != "local"
}

/// Whether `ip` is an ordinary public address.
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map_or_else(|| is_public_v6(v6), is_public_v4),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        // Carrier-grade NAT, 100.64.0.0/10.
        || (a == 100 && (64..128).contains(&b))
        // Benchmarking, 198.18.0.0/15.
        || (a == 198 && (b == 18 || b == 19))
        // IETF protocol assignments, 192.0.0.0/24.
        || (a == 192 && b == 0 && ip.octets()[2] == 0))
}

const fn is_public_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        // Unique local, fc00::/7.
        || (first & 0xfe00) == 0xfc00
        // Link local, fe80::/10.
        || (first & 0xffc0) == 0xfe80
        // Documentation, 2001:db8::/32.
        || (first == 0x2001 && ip.segments()[1] == 0x0db8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
    }

    #[test]
    fn tells_public_from_local_addresses() {
        for public in ["93.184.216.34", "1.1.1.1", "2606:4700::1111"] {
            assert!(is_public(ip(public)), "{public}");
        }
        for local in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.0.1",
        ] {
            assert!(!is_public(ip(local)), "{local}");
        }
    }

    #[tokio::test]
    async fn blocks_local_urls_unless_allowed() -> anyhow::Result<()> {
        let url = reqwest::Url::parse("http://127.0.0.1:8080/search")?;
        assert!(matches!(
            check(&url, false).await,
            Err(SourceError::Blocked(_))
        ));
        assert_eq!(check(&url, true).await.map(|a| a.len()), Ok(1));

        let metadata = reqwest::Url::parse("http://169.254.169.254/latest")?;
        assert!(matches!(
            check(&metadata, false).await,
            Err(SourceError::Blocked(_))
        ));
        let localhost = reqwest::Url::parse("http://localhost:1/")?;
        assert!(matches!(
            check(&localhost, false).await,
            Err(SourceError::Blocked(_))
        ));
        let file = reqwest::Url::parse("file:///etc/passwd")?;
        assert!(matches!(
            check(&file, true).await,
            Err(SourceError::Blocked(_))
        ));
        let credentials = reqwest::Url::parse("http://user:pw@127.0.0.1/")?;
        assert!(matches!(
            check(&credentials, true).await,
            Err(SourceError::Blocked(_))
        ));
        Ok(())
    }

    #[test]
    fn checks_links_in_results() {
        assert!(plausible_public_link("https://example.org/a.torrent"));
        assert!(!plausible_public_link("http://localhost/a.torrent"));
        assert!(!plausible_public_link("http://10.0.0.5/a.torrent"));
        assert!(!plausible_public_link("http://[::1]/a.torrent"));
        assert!(!plausible_public_link("ftp://example.org/a.torrent"));
        assert!(!plausible_public_link("not a url"));
    }
}
