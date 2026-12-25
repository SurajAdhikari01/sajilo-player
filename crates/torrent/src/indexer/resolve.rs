//! Following a result's link to the torrent it points at.

use anyhow::{Context as _, bail};

use super::Indexer;

/// What a result's link turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// A magnet link.
    Magnet(String),
    /// The bytes of a `.torrent` file.
    Torrent(Vec<u8>),
}

/// Where the viewer's own indexers answer (`http://localhost:9696`).
///
/// Prowlarr and Jackett hand out download links to themselves, usually on this
/// computer, so those addresses may be followed though they are local.
#[must_use]
pub fn origins(indexers: &[Indexer]) -> Vec<String> {
    indexers
        .iter()
        .filter_map(|i| reqwest::Url::parse(&i.endpoint()).ok())
        .map(|url| url.origin().ascii_serialization())
        .collect()
}

/// Follows a result's link: download links of Jackett and Prowlarr often redirect
/// to a magnet, which an ordinary download cannot follow. Local addresses are
/// refused unless `own` (see [`origins`]) lists them.
///
/// # Errors
/// Fails on network errors, blocked addresses, oversized responses, or when the
/// link leads to neither a torrent nor a magnet.
pub async fn resolve(link: &str, own: &[String]) -> anyhow::Result<Resolved> {
    if link.starts_with("magnet:") {
        return Ok(Resolved::Magnet(link.to_owned()));
    }
    let mut url = reqwest::Url::parse(link).context("invalid download link")?;
    for _ in 0..6 {
        let trusted = own.contains(&url.origin().ascii_serialization());
        let client = super::guard::client_for(&url, trusted)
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

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test assertions")]
mod tests {
    use axum::Router;
    use axum::http::StatusCode;
    use axum::routing::get;

    use super::*;

    #[tokio::test]
    async fn a_local_prowlarr_may_hand_out_its_own_downloads() {
        let app = Router::new()
            .route("/1/download", get(|| async { "d4:infode" }))
            .route(
                "/2/download",
                get(|| async { (StatusCode::FOUND, [("location", "magnet:?xt=urn:btih:abc")]) }),
            )
            .route(
                "/3/download",
                get(|| async { (StatusCode::FOUND, [("location", "http://127.0.0.1:1/x")]) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let own = origins(&[Indexer {
            url: format!("{base}/1/api"),
            ..Indexer::new(crate::indexer::Kind::Torznab)
        }]);

        let link = |n: u8| format!("{base}/{n}/download?apikey=k");
        assert!(resolve(&link(1), &[]).await.is_err(), "not one of theirs");
        assert_eq!(
            resolve(&link(1), &own).await.expect("torrent"),
            Resolved::Torrent(b"d4:infode".to_vec())
        );
        assert_eq!(
            resolve(&link(2), &own).await.expect("magnet"),
            Resolved::Magnet("magnet:?xt=urn:btih:abc".to_owned())
        );
        let elsewhere = resolve(&link(3), &own).await.expect_err("refused");
        assert!(format!("{elsewhere:#}").contains("local or private"));
    }
}
