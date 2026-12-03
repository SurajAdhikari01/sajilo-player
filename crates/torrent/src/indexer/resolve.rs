//! Following a result's link to the torrent it points at.

use std::time::Duration;

use anyhow::{Context as _, bail};

use super::USER_AGENT;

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
/// Fails on network errors or when the link leads to neither a torrent nor a magnet.
pub async fn resolve(link: &str) -> anyhow::Result<Resolved> {
    if link.starts_with("magnet:") {
        return Ok(Resolved::Magnet(link.to_owned()));
    }
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut url = link.to_owned();
    for _ in 0..6 {
        let response = client
            .get(&url)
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
            url = response
                .url()
                .join(&location)
                .map_or(location, |u| u.to_string());
            continue;
        }
        let response = response
            .error_for_status()
            .context("downloading the torrent")?;
        let bytes = response
            .bytes()
            .await
            .context("downloading the torrent")?
            .to_vec();
        if bytes.first() != Some(&b'd') {
            bail!("the link did not lead to a .torrent file");
        }
        return Ok(Resolved::Torrent(bytes));
    }
    bail!("too many redirects")
}
