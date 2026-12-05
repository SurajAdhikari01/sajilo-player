//! Following a result's link to the torrent it points at.

use anyhow::{Context as _, bail};

/// What a result's link turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// A magnet link.
    Magnet(String),
    /// The bytes of a `.torrent` file.
    Torrent(Vec<u8>),
}

/// Follows a result's link: download links of Jackett and Prowlarr often redirect
/// to a magnet, which an ordinary download cannot follow.
///
/// # Errors
/// Fails on network errors, blocked addresses, oversized responses, or when the
/// link leads to neither a torrent nor a magnet.
pub async fn resolve(link: &str) -> anyhow::Result<Resolved> {
    if link.starts_with("magnet:") {
        return Ok(Resolved::Magnet(link.to_owned()));
    }
    let mut url = reqwest::Url::parse(link).context("invalid download link")?;
    for _ in 0..6 {
        let client = super::guard::client_for(&url, false)
            .await
            .context("checking the download link")?;
        let response = client
            .get(url.clone())
            .send()
            .await
            .context("downloading the torrent")?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|l| l.to_str().ok())
                .context("a redirect without a destination")?
                .to_owned();
            if location.starts_with("magnet:") {
                return Ok(Resolved::Magnet(location));
            }
            url = url
                .join(&location)
                .context("invalid redirect destination")?;
            continue;
        }
        let response = response
            .error_for_status()
            .context("downloading the torrent")?;
        let bytes = super::read_capped_body(response)
            .await
            .context("downloading the torrent")?;
        if bytes.first() != Some(&b'd') {
            bail!("the link did not lead to a .torrent file");
        }
        return Ok(Resolved::Torrent(bytes));
    }
    bail!("too many redirects")
}
