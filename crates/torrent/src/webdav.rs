//! `WebDAV` share listing (`PROPFIND`), folder by folder.

use std::time::Duration;

use anyhow::Context as _;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

use crate::webseed::percent_decode;

/// How deep folders are followed.
const MAX_DEPTH: usize = 6;
/// The most folders read on one share, against links that go in circles.
const MAX_FOLDERS: usize = 3000;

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
    // `&amp;` comes as an event of its own, so a value is put together here.
    let mut text = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                text.clear();
                match local_name(e.name().as_ref()).to_ascii_lowercase().as_str() {
                    "response" => {
                        current = Some(WebDavEntry {
                            href: String::new(),
                            size: 0,
                            is_dir: false,
                        });
                    }
                    "collection" => {
                        if let Some(entry) = current.as_mut() {
                            entry.is_dir = true;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => text.push_str(std::str::from_utf8(t.as_ref()).unwrap_or("")),
            Ok(Event::CData(t)) => text.push_str(std::str::from_utf8(t.as_ref()).unwrap_or("")),
            Ok(Event::GeneralRef(r)) => {
                let known = match std::str::from_utf8(&r).unwrap_or_default() {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => r.resolve_char_ref().ok().flatten(),
                };
                text.extend(known);
            }
            Ok(Event::End(e)) => {
                let name = local_name(e.name().as_ref()).to_ascii_lowercase();
                if name == "response" {
                    entries.extend(current.take().filter(|e| !e.href.is_empty()));
                } else if let Some(entry) = current.as_mut() {
                    let value = text.trim();
                    if name == "href" && entry.href.is_empty() {
                        value.clone_into(&mut entry.href);
                    } else if name == "getcontentlength"
                        && let Ok(bytes) = value.parse()
                    {
                        entry.size = bytes;
                    }
                }
                text.clear();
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

/// One video on a share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareVideo {
    /// Its path inside the share, readable: `Films/Heat (1995)/Heat.mkv`.
    pub path: String,
    /// Size in bytes.
    pub size: u64,
    /// Where it plays from, with the sign-in in it so `mpv` can open it.
    pub url: String,
}

/// Everything found on a share.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    /// The videos, sorted by path.
    pub videos: Vec<ShareVideo>,
    /// Whether every folder could be read.
    pub complete: bool,
}

/// `address` with the share's sign-in in it.
fn play_url(share: &WebDavShare, mut address: reqwest::Url) -> String {
    let user = share.username.trim();
    if !user.is_empty() {
        let password = Some(share.password.as_str()).filter(|p| !p.is_empty());
        // Only an address without a host refuses these.
        let _ = address.set_username(user);
        let _ = address.set_password(password);
    }
    address.to_string()
}

/// Lists the videos in every folder of a `WebDAV` share.
///
/// # Errors
/// Fails when the share can't be reached or turns Sajilo down. A folder
/// inside it that can't be read only makes the listing incomplete.
pub async fn list_videos(share: &WebDavShare) -> anyhow::Result<Listing> {
    let base = share.url.trim().trim_end_matches('/');
    anyhow::ensure!(
        base.starts_with("http://") || base.starts_with("https://"),
        "WebDAV URL must start with http:// or https://"
    );
    let root = reqwest::Url::parse(&format!("{base}/")).context("reading the WebDAV address")?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building WebDAV HTTP client")?;

    let mut listing = Listing {
        complete: true,
        ..Listing::default()
    };
    let mut seen = std::collections::HashSet::from([root.path().to_owned()]);
    let mut found = read_folder(&client, share, &root).await?;
    for depth in 0..=MAX_DEPTH {
        let mut folders = Vec::new();
        for entry in std::mem::take(&mut found) {
            // An address on another host isn't this share's to open.
            let Some(address) = root
                .join(&entry.href)
                .ok()
                .filter(|a| a.host_str() == root.host_str())
            else {
                continue;
            };
            let Some(path) = address.path().strip_prefix(root.path()) else {
                continue;
            };
            let path = percent_decode(path.trim_end_matches('/'));
            let name = path.rsplit('/').next().unwrap_or_default();
            if name.is_empty() || name.starts_with(['.', '@', '#']) {
                continue;
            }
            if entry.is_dir {
                if seen.len() < MAX_FOLDERS && seen.insert(folder(&address).path().to_owned()) {
                    folders.push(folder(&address));
                }
            } else if is_video_filename(name) {
                listing.videos.push(ShareVideo {
                    size: entry.size,
                    url: play_url(share, address),
                    path,
                });
            }
        }
        if folders.is_empty() {
            break;
        }
        if depth == MAX_DEPTH {
            listing.complete = false;
            break;
        }
        let asked = folders.len();
        let read = crate::stremio_import::look_up(folders, |address| {
            let (client, share) = (client.clone(), share.clone());
            async move {
                read_folder(&client, &share, &address)
                    .await
                    .inspect_err(|e| tracing::warn!(error = %e, "a WebDAV folder can't be read"))
                    .ok()
            }
        })
        .await;
        listing.complete &= read.len() == asked;
        found = read.into_iter().flatten().collect();
    }
    listing.videos.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(listing)
}

/// A folder's address, always with the slash at its end.
fn folder(address: &reqwest::Url) -> reqwest::Url {
    let mut address = address.clone();
    if !address.path().ends_with('/') {
        let path = format!("{}/", address.path());
        address.set_path(&path);
    }
    address
}

async fn read_folder(
    client: &reqwest::Client,
    share: &WebDavShare,
    address: &reqwest::Url,
) -> anyhow::Result<Vec<WebDavEntry>> {
    let method = reqwest::Method::from_bytes(b"PROPFIND").context("PROPFIND method")?;
    let mut request = client
        .request(method, address.clone())
        .header("Depth", "1")
        .header("Content-Type", "application/xml; charset=utf-8")
        .body(
            r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/></D:prop></D:propfind>"#,
        );
    if !share.username.trim().is_empty() {
        request = request.basic_auth(share.username.trim(), Some(&share.password));
    }
    let answer = request.send().await.context("connecting to WebDAV share")?;
    match answer.status().as_u16() {
        401 | 403 => anyhow::bail!("the share turned the username or password down"),
        404 => anyhow::bail!("there is no folder at this address"),
        405 | 501 => anyhow::bail!("this address isn't a WebDAV share"),
        _ => {}
    }
    let text = answer
        .error_for_status()
        .context("the share had a problem")?
        .text()
        .await
        .context("reading WebDAV response")?;
    parse_propfind_xml(&text)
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

    /// A folder's listing: names ending in `/` are folders.
    fn folder_xml(at: &str, names: &[&str]) -> serde_json::Value {
        let entry = |href: &str| {
            let kind = if href.ends_with('/') {
                "<d:resourcetype><d:collection/></d:resourcetype>"
            } else {
                "<d:getcontentlength>4294967296</d:getcontentlength>"
            };
            format!(
                "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{kind}</d:prop></d:propstat></d:response>"
            )
        };
        let inside: String = names.iter().map(|n| entry(&format!("{at}{n}"))).collect();
        serde_json::Value::String(format!(
            "<d:multistatus xmlns:d=\"DAV:\">{}{inside}</d:multistatus>",
            entry(at)
        ))
    }

    #[tokio::test]
    async fn reads_every_folder_with_readable_names() {
        let fake = crate::endpoint::fake::Fake::start("https://nas.test", |asked| {
            let path = asked.line.trim_start_matches("PROPFIND ");
            if !asked.auth.starts_with("Basic ") {
                return (401, serde_json::Value::Null);
            }
            match path {
                "/media/" => (
                    207,
                    folder_xml("/media/", &["Films/", ".trash/", "notes.txt"]),
                ),
                "/media/Films/" => (
                    207,
                    folder_xml(
                        "/media/Films/",
                        &["Tom%20&amp;%20Jerry%20(1992)/", "Locked/"],
                    ),
                ),
                "/media/Films/Tom%20&%20Jerry%20(1992)/" => (
                    207,
                    folder_xml(
                        "/media/Films/Tom%20&amp;%20Jerry%20(1992)/",
                        &["Film%201080p.mkv"],
                    ),
                ),
                _ => (500, serde_json::Value::Null),
            }
        })
        .await;
        let mut share = WebDavShare {
            url: format!("{}/media", crate::endpoint::at("https://nas.test")),
            username: "alice".to_owned(),
            password: "se cret".to_owned(),
            ..WebDavShare::default()
        };
        let listing = list_videos(&share).await.expect("listing");
        assert_eq!(listing.videos.len(), 1);
        let film = &listing.videos[0];
        assert_eq!(film.path, "Films/Tom & Jerry (1992)/Film 1080p.mkv");
        assert_eq!(film.size, 4_294_967_296);
        assert!(film.url.starts_with("http://alice:se%20cret@127.0.0.1"));
        assert!(film.url.ends_with("Film%201080p.mkv"));
        assert!(!listing.complete, "a folder couldn't be read");
        assert!(!fake.was_asked(".trash"));

        share.username.clear();
        let refused = list_videos(&share).await.expect_err("refused");
        assert!(refused.to_string().contains("password"));
    }
}
