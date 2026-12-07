//! `WebDAV` share listing (`PROPFIND`) and grouping into local titles.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

/// One configured `WebDAV` share stored in `Settings`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebDavShare {
    /// Stable id (`webdav:https://...`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Base `WebDAV` URL (`https://nas.local/media`).
    pub url: String,
    /// Optional Basic Auth username.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub username: String,
    /// Optional Basic Auth password.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
}

/// One file entry returned by a `WebDAV` `PROPFIND` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebDavEntry {
    /// Relative or full href path.
    pub href: String,
    /// File size in bytes, if reported.
    pub size: u64,
    /// True when `<D:collection/>` is present.
    pub is_dir: bool,
}

/// Parses a `WebDAV` `PROPFIND` XML response body into [`WebDavEntry`] items.
///
/// # Errors
/// Fails when the XML is malformed.
pub fn parse_propfind_xml(xml: &str) -> anyhow::Result<Vec<WebDavEntry>> {
    let mut reader = Reader::from_str(xml);
    let mut entries = Vec::new();
    let mut current: Option<WebDavEntry> = None;
    let mut tag: Option<String> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = local_name(e.name().as_ref());
                if local.eq_ignore_ascii_case("response") {
                    current = Some(WebDavEntry {
                        href: String::new(),
                        size: 0,
                        is_dir: false,
                    });
                } else {
                    if local.eq_ignore_ascii_case("collection")
                        && let Some(entry) = current.as_mut()
                    {
                        entry.is_dir = true;
                    }
                    tag = Some(local);
                }
            }
            Ok(Event::Empty(e)) => {
                let local = local_name(e.name().as_ref());
                if local.eq_ignore_ascii_case("collection")
                    && let Some(entry) = current.as_mut()
                {
                    entry.is_dir = true;
                }
            }
            Ok(Event::Text(t)) => {
                if let (Some(entry), Some(name)) = (current.as_mut(), tag.as_deref()) {
                    let text = std::str::from_utf8(t.as_ref()).unwrap_or("").trim();
                    if name.eq_ignore_ascii_case("href") && entry.href.is_empty() {
                        text.clone_into(&mut entry.href);
                    } else if name.eq_ignore_ascii_case("getcontentlength")
                        && let Ok(bytes) = text.parse::<u64>()
                    {
                        entry.size = bytes;
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(e.name().as_ref());
                if local.eq_ignore_ascii_case("response") {
                    if let Some(entry) = current.take()
                        && !entry.href.is_empty()
                    {
                        entries.push(entry);
                    }
                } else {
                    tag = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => anyhow::bail!("invalid WebDAV XML: {err}"),
            _ => {}
        }
    }
    Ok(entries)
}

fn local_name(raw: &[u8]) -> String {
    let s = std::str::from_utf8(raw).unwrap_or("");
    s.rsplit_once(':').map_or(s, |(_, name)| name).to_owned()
}

/// Builds a playable URL for `href` on `share`, embedding Basic Auth credentials
/// when configured so `mpv` can stream it directly.
#[must_use]
pub fn play_url(share: &WebDavShare, href: &str) -> String {
    let base = share.url.trim().trim_end_matches('/');
    let raw = if href.starts_with("http://") || href.starts_with("https://") {
        href.to_owned()
    } else if href.starts_with('/') {
        if let Ok(parsed) = reqwest::Url::parse(base)
            && let Some(host) = parsed.host_str()
        {
            let port = parsed.port().map_or_else(String::new, |p| format!(":{p}"));
            format!("{}://{host}{port}{href}", parsed.scheme())
        } else {
            format!("{base}{href}")
        }
    } else {
        format!("{base}/{href}")
    };

    if share.username.trim().is_empty() {
        return raw;
    }
    if let Ok(mut parsed) = reqwest::Url::parse(&raw) {
        let _ = parsed.set_username(share.username.trim());
        let _ =
            parsed.set_password((!share.password.is_empty()).then_some(share.password.as_str()));
        return parsed.to_string();
    }
    raw
}

/// Lists video files (top-level via `PROPFIND` Depth: 1) on a `WebDAV` share.
///
/// # Errors
/// Fails when the HTTP `PROPFIND` request or XML parsing fails.
pub async fn list_videos(share: &WebDavShare) -> anyhow::Result<Vec<(PathBuf, u64, String)>> {
    let base = share.url.trim().trim_end_matches('/');
    anyhow::ensure!(
        base.starts_with("http://") || base.starts_with("https://"),
        "WebDAV URL must start with http:// or https://"
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building WebDAV HTTP client")?;
    let method = reqwest::Method::from_bytes(b"PROPFIND").context("PROPFIND method")?;
    let mut req = client
        .request(method, base)
        .header("Depth", "1")
        .header("Content-Type", "application/xml; charset=utf-8")
        .body(
            r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/></D:prop></D:propfind>"#,
        );
    if !share.username.trim().is_empty() {
        req = req.basic_auth(share.username.trim(), Some(&share.password));
    }
    let text = req
        .send()
        .await
        .context("connecting to WebDAV share")?
        .error_for_status()
        .context("WebDAV share rejected PROPFIND")?
        .text()
        .await
        .context("reading WebDAV response")?;
    let entries = parse_propfind_xml(&text)?;
    let mut videos = Vec::new();
    for entry in entries {
        if entry.is_dir {
            continue;
        }
        let filename = entry
            .href
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_owned();
        if is_video_filename(&filename) {
            let url = play_url(share, &entry.href);
            videos.push((PathBuf::from(filename), entry.size, url));
        }
    }
    Ok(videos)
}

fn is_video_filename(name: &str) -> bool {
    let Some(ext) = name.rsplit('.').next() else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mkv" | "mp4" | "m4v" | "avi" | "mov" | "webm" | "ts" | "m2ts" | "wmv" | "flv"
    )
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn parses_propfind_xml_entries() {
        let sample = r#"<?xml version="1.0" encoding="utf-8"?>
        <D:multistatus xmlns:D="DAV:">
          <D:response>
            <D:href>/media/</D:href>
            <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
          </D:response>
          <D:response>
            <D:href>/media/Inception.2010.1080p.mkv</D:href>
            <D:propstat><D:prop><D:getcontentlength>4294967296</D:getcontentlength><D:resourcetype/></D:prop></D:propstat>
          </D:response>
        </D:multistatus>"#;
        let entries = parse_propfind_xml(sample).expect("parse propfind");
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir);
        assert!(!entries[1].is_dir);
        assert_eq!(entries[1].href, "/media/Inception.2010.1080p.mkv");
        assert_eq!(entries[1].size, 4_294_967_296);
    }

    #[test]
    fn builds_authenticated_play_url() {
        let share = WebDavShare {
            id: "webdav:1".to_owned(),
            name: "NAS".to_owned(),
            url: "https://nas.local:5006/media".to_owned(),
            username: "alice".to_owned(),
            password: "secret".to_owned(),
        };
        assert_eq!(
            play_url(&share, "/media/Movie.mkv"),
            "https://alice:secret@nas.local:5006/media/Movie.mkv"
        );
    }
}
