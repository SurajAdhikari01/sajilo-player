//! Requests to add-ons, each checked by the network guard first.

use serde::de::DeserializeOwned;

use super::{
    CatalogAnswer, Manifest, Meta, MetaAnswer, MetaPreview, Stream, StreamAnswer, Subtitle,
    SubtitlesAnswer, resource_path,
};
use crate::indexer::{SourceError, guard};

/// GETs `url` and reads the JSON answer.
///
/// # Errors
/// Fails when the guard refuses the address, on network or HTTP errors, an
/// oversized answer, or JSON that doesn't fit `T`.
pub async fn get_json<T: DeserializeOwned>(url: &str, allow_local: bool) -> Result<T, SourceError> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|e| SourceError::Blocked(format!("the URL isn't valid ({e})")))?;
    let addrs = guard::check(&parsed, allow_local).await?;
    let client = guard::pinned_client(&parsed, &addrs)?;
    let request = client
        .get(parsed)
        .header(reqwest::header::ACCEPT, "application/json");
    let body = crate::indexer::fetch(request).await?;
    serde_json::from_str(&body)
        .map_err(|e| SourceError::Malformed(format!("unexpected JSON ({e})")))
}

/// Fetches and checks a manifest.
///
/// # Errors
/// As [`get_json`], or when the manifest is incomplete.
pub async fn manifest(manifest_url: &str, allow_local: bool) -> Result<Manifest, SourceError> {
    let manifest: Manifest = get_json(manifest_url, allow_local).await?;
    manifest.validate().map_err(SourceError::Malformed)?;
    Ok(manifest)
}

/// An installed add-on's address and network permission.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    /// Base URL (the manifest URL without `/manifest.json`).
    pub base: &'a str,
    /// Whether it may be on this computer or the local network.
    pub allow_local: bool,
}

impl Target<'_> {
    async fn resource<T: DeserializeOwned>(
        self,
        resource: &str,
        kind: &str,
        id: &str,
        extra: &[(&str, &str)],
    ) -> Result<T, SourceError> {
        let url = format!(
            "{}{}",
            self.base.trim_end_matches('/'),
            resource_path(resource, kind, id, extra)
        );
        get_json(&url, self.allow_local).await
    }

    /// A catalog's titles; `extra` holds e.g. `search` or `skip`.
    ///
    /// # Errors
    /// As [`get_json`].
    pub async fn catalog(
        self,
        kind: &str,
        id: &str,
        extra: &[(&str, &str)],
    ) -> Result<Vec<MetaPreview>, SourceError> {
        Ok(self
            .resource::<CatalogAnswer>("catalog", kind, id, extra)
            .await?
            .metas)
    }

    /// A title's details, `None` when the add-on doesn't know it.
    ///
    /// # Errors
    /// As [`get_json`].
    pub async fn meta(self, kind: &str, id: &str) -> Result<Option<Meta>, SourceError> {
        Ok(self
            .resource::<MetaAnswer>("meta", kind, id, &[])
            .await?
            .meta)
    }

    /// Ways to watch a video (`tt…` or `tt…:season:episode`).
    ///
    /// # Errors
    /// As [`get_json`].
    pub async fn streams(self, kind: &str, video_id: &str) -> Result<Vec<Stream>, SourceError> {
        Ok(self
            .resource::<StreamAnswer>("stream", kind, video_id, &[])
            .await?
            .streams)
    }

    /// Subtitles for a video.
    ///
    /// # Errors
    /// As [`get_json`].
    pub async fn subtitles(
        self,
        kind: &str,
        video_id: &str,
        extra: &[(&str, &str)],
    ) -> Result<Vec<Subtitle>, SourceError> {
        Ok(self
            .resource::<SubtitlesAnswer>("subtitles", kind, video_id, extra)
            .await?
            .subtitles)
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use axum::Router;
    use axum::extract::Path;
    use axum::routing::get;

    use super::*;
    use crate::addon::manifest_url;

    const MANIFEST: &str = r#"{"id": "org.example.test", "version": "0.3.0", "name": "Test",
        "types": ["movie", "series"], "resources": ["catalog", {"name": "stream", "types": ["series"]}],
        "catalogs": [{"type": "movie", "id": "open", "name": "Open films", "extra": [{"name": "search"}]}]}"#;

    /// A stand-in add-on that echoes what it was asked for.
    async fn stub() -> anyhow::Result<SocketAddr> {
        let app = Router::new()
            .route("/cfg/manifest.json", get(|| async { MANIFEST }))
            .route("/bad/manifest.json", get(|| async { r#"{"id": "x"}"# }))
            .route(
                "/cfg/catalog/{kind}/{rest}",
                get(|Path((kind, rest)): Path<(String, String)>| async move {
                    serde_json::json!({"metas": [{"id": "tt1", "type": kind, "name": rest}]}).to_string()
                }),
            )
            .route(
                "/cfg/catalog/{kind}/{id}/{extra}",
                get(|Path((_, id, extra)): Path<(String, String, String)>| async move {
                    serde_json::json!({"metas": [{"id": id, "type": "movie", "name": extra}]}).to_string()
                }),
            )
            .route(
                "/cfg/stream/{kind}/{video}",
                get(|Path((_, video)): Path<(String, String)>| async move {
                    serde_json::json!({"streams": [{"name": video, "infoHash": "abcdef0123456789abcdef0123456789abcdef01"}]}).to_string()
                }),
            );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(addr)
    }

    #[tokio::test]
    async fn talks_the_addon_protocol() -> anyhow::Result<()> {
        let addr = stub().await?;
        let url = manifest_url(&format!("http://{addr}/cfg")).map_err(anyhow::Error::msg)?;
        let manifest = manifest(&url, true).await?;
        assert_eq!(manifest.id, "org.example.test");

        let base = crate::addon::base_url(&url);
        let target = Target {
            base: &base,
            allow_local: true,
        };
        let browse = target.catalog("movie", "open", &[]).await?;
        assert_eq!(browse[0].name, "open.json");
        let found = target
            .catalog("movie", "open", &[("search", "night & day")])
            .await?;
        assert_eq!(
            found[0].name, "search=night & day.json",
            "extras arrive decoded"
        );
        let streams = target.streams("series", "tt0944947:1:2").await?;
        assert_eq!(streams[0].name.as_deref(), Some("tt0944947:1:2.json"));
        Ok(())
    }

    #[tokio::test]
    async fn refuses_bad_or_local_addons() -> anyhow::Result<()> {
        let addr = stub().await?;
        let bad = manifest(&format!("http://{addr}/bad/manifest.json"), true).await;
        assert!(matches!(bad, Err(SourceError::Malformed(_))));
        let local = manifest(&format!("http://{addr}/cfg/manifest.json"), false).await;
        assert!(matches!(local, Err(SourceError::Blocked(_))));
        let stremio = manifest_url(&format!("stremio://{addr}/cfg")).map_err(anyhow::Error::msg)?;
        assert!(stremio.starts_with("https://"), "stremio:// means https");
        Ok(())
    }
}
