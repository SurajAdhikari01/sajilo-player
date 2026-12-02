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
