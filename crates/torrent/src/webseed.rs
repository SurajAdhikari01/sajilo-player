//! Web seeds (BEP 19): HTTP mirrors listed in a torrent's `url-list`.
//!
//! librqbit does not download from web seeds, yet some sources (notably the Internet
//! Archive) rely on them. The stream server uses these URLs to fetch byte ranges over
//! HTTP when the swarm has no peers.

use std::fmt::Write as _;

/// A minimal bencode value: enough to read `url-list` from a `.torrent`.
#[derive(Debug, PartialEq, Eq)]
enum Value<'a> {
    Int,
    Bytes(&'a [u8]),
    List(Vec<Self>),
    Dict(Vec<(&'a [u8], Self)>),
}

fn parse(input: &[u8]) -> Option<(Value<'_>, &[u8])> {
    match *input.first()? {
        b'i' => {
            let end = input.iter().position(|&b| b == b'e')?;
            Some((Value::Int, &input[end + 1..]))
        }
        b'l' => {
            let mut rest = &input[1..];
            let mut items = Vec::new();
            while *rest.first()? != b'e' {
                let (item, next) = parse(rest)?;
                items.push(item);
                rest = next;
            }
            Some((Value::List(items), &rest[1..]))
        }
        b'd' => {
            let mut rest = &input[1..];
            let mut entries = Vec::new();
            while *rest.first()? != b'e' {
                let (Value::Bytes(key), next) = parse(rest)? else {
                    return None;
                };
                let (value, next) = parse(next)?;
                entries.push((key, value));
                rest = next;
            }
            Some((Value::Dict(entries), &rest[1..]))
        }
        b'0'..=b'9' => {
            let colon = input.iter().position(|&b| b == b':')?;
            let len: usize = std::str::from_utf8(&input[..colon]).ok()?.parse().ok()?;
            let start = colon + 1;
            let bytes = input.get(start..start.checked_add(len)?)?;
            Some((Value::Bytes(bytes), &input[start + len..]))
        }
        _ => None,
    }
}

/// The `url-list` entries of a `.torrent` file (a single string or a list).
#[must_use]
pub fn url_list(torrent: &[u8]) -> Vec<String> {
    let Some((Value::Dict(entries), _)) = parse(torrent) else {
        return Vec::new();
    };
    let Some((_, value)) = entries.into_iter().find(|(key, _)| *key == b"url-list") else {
        return Vec::new();
    };
    let urls = match value {
        Value::Bytes(url) => vec![url],
        Value::List(items) => items
            .into_iter()
            .filter_map(|v| {
                if let Value::Bytes(b) = v {
                    Some(b)
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    urls.into_iter()
        .filter_map(|u| std::str::from_utf8(u).ok())
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
        .map(str::to_owned)
        .collect()
}

/// URL of one file on a web seed. Per BEP 19, a base ending in `/` gets the torrent
/// name and the file path appended; otherwise a single-file torrent uses it as is.
#[must_use]
pub fn file_url(base: &str, torrent_name: &str, path: &[&str], multi_file: bool) -> String {
    if !base.ends_with('/') && !multi_file {
        return base.to_owned();
    }
    let mut url = base.trim_end_matches('/').to_owned();
    let segments = std::iter::once(torrent_name).chain(if multi_file {
        path.to_vec()
    } else {
        Vec::new()
    });
    for segment in segments {
        url.push('/');
        url.push_str(&encode_segment(segment));
    }
    url
}

/// Percent-encodes a URL path segment, keeping RFC 3986 unreserved characters.
#[must_use]
pub fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _infallible = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Builds a minimal `.torrent` from an info dictionary and tracker URLs.
#[must_use]
pub fn torrent_file(info: &[u8], trackers: &[String]) -> Vec<u8> {
    let mut out = b"d".to_vec();
    if !trackers.is_empty() {
        // Keys must be sorted: "announce-list" comes before "info".
        out.extend_from_slice(b"13:announce-listl");
        for tracker in trackers {
            out.extend_from_slice(format!("l{}:", tracker.len()).as_bytes());
            out.extend_from_slice(tracker.as_bytes());
            out.push(b'e');
        }
        out.push(b'e');
    }
    out.extend_from_slice(b"4:info");
    out.extend_from_slice(info);
    out.push(b'e');
    out
}

/// The `tr=` tracker URLs of a magnet link, decoded.
#[must_use]
pub fn magnet_trackers(magnet: &str) -> Vec<String> {
    let query = magnet.split_once('?').map_or("", |(_, q)| q);
    query
        .split('&')
        .filter_map(|pair| pair.strip_prefix("tr="))
        .map(percent_decode)
        .filter(|t| !t.is_empty())
        .collect()
}

pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                i += 1;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_url_list_as_list_or_string() {
        let list = b"d8:announce3:abc8:url-listl29:https://archive.org/download/10:ftp://nopee4:infod4:name3:fooee";
        assert_eq!(
            url_list(list),
            vec!["https://archive.org/download/".to_owned()]
        );
        let single = b"d8:url-list17:http://x.test/a/b3:fooi1ee";
        assert_eq!(url_list(single), vec!["http://x.test/a/b".to_owned()]);
        assert_eq!(url_list(b"d4:infod4:name3:fooee").len(), 0);
        assert_eq!(url_list(b"garbage").len(), 0);
    }

    #[test]
    fn builds_torrent_files_from_magnets() {
        let trackers = magnet_trackers(
            "magnet:?xt=urn:btih:ab&dn=x&tr=udp%3A%2F%2Ft.test%3A80&tr=http%3A%2F%2Fa.test%2Fann",
        );
        assert_eq!(
            trackers,
            vec!["udp://t.test:80".to_owned(), "http://a.test/ann".to_owned()]
        );
        let file = torrent_file(b"d4:name1:xe", &trackers[..1]);
        assert_eq!(
            file,
            b"d13:announce-listll15:udp://t.test:80ee4:infod4:name1:xee".to_vec()
        );
        assert_eq!(torrent_file(b"de", &[]), b"d4:infodee".to_vec());
        assert_eq!(url_list(&file).len(), 0);
    }

    #[test]
    fn builds_file_urls() {
        assert_eq!(
            file_url(
                "https://archive.org/download/",
                "Cosmos",
                &["Cosmos Laundromat (1080p).mp4"],
                true
            ),
            "https://archive.org/download/Cosmos/Cosmos%20Laundromat%20%281080p%29.mp4"
        );
        assert_eq!(
            file_url("https://m.test/files/", "movie.mkv", &[], false),
            "https://m.test/files/movie.mkv"
        );
        assert_eq!(
            file_url("https://m.test/movie.mkv", "movie.mkv", &[], false),
            "https://m.test/movie.mkv"
        );
        assert_eq!(
            file_url("https://m.test/x", "Show", &["S1", "e1.mkv"], true),
            "https://m.test/x/Show/S1/e1.mkv"
        );
    }
}
