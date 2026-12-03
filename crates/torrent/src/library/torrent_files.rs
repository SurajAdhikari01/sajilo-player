//! Reads the file list of a saved `.torrent`, for migrating progress without
//! starting the torrent.
//!
//! Only what's needed is decoded; anything unexpected gives `None`, and the
//! migration then waits for the torrent to load.

use std::path::Path;

/// The file list of the `.torrent` at `source`, when it is a saved file: (index,
/// path with `/` separators, size), in the order the torrent lists them.
#[must_use]
pub fn from_source(source: &str) -> Option<Vec<(usize, String, u64)>> {
    if source.contains("://") || source.starts_with("magnet:") {
        return None;
    }
    let bytes = std::fs::read(Path::new(source)).ok()?;
    file_list(&bytes)
}

/// A bencoded value; byte strings borrow from the input.
#[derive(Debug, PartialEq, Eq)]
enum Value<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Self>),
    Dict(Vec<(&'a [u8], Self)>),
}

impl Value<'_> {
    fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Dict(entries) => entries
                .iter()
                .find(|(k, _)| *k == key.as_bytes())
                .map(|(_, v)| v),
            _ => None,
        }
    }

    fn text(&self) -> Option<String> {
        match self {
            Self::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    }

    fn int(&self) -> Option<u64> {
        match self {
            Self::Int(n) => u64::try_from(*n).ok(),
            _ => None,
        }
    }

    fn list(&self) -> Option<&[Self]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }
}

/// Deepest nesting accepted, against hostile input.
const MAX_DEPTH: usize = 32;

fn parse<'a>(input: &'a [u8], at: &mut usize, depth: usize) -> Option<Value<'a>> {
    if depth > MAX_DEPTH {
        return None;
    }
    match *input.get(*at)? {
        b'i' => {
            let end = *at + input[*at..].iter().position(|&b| b == b'e')?;
            let n = std::str::from_utf8(&input[*at + 1..end])
                .ok()?
                .parse()
                .ok()?;
            *at = end + 1;
            Some(Value::Int(n))
        }
        b'l' => {
            *at += 1;
            let mut items = Vec::new();
            while *input.get(*at)? != b'e' {
                items.push(parse(input, at, depth + 1)?);
            }
            *at += 1;
            Some(Value::List(items))
        }
        b'd' => {
            *at += 1;
            let mut entries = Vec::new();
            while *input.get(*at)? != b'e' {
                let Value::Bytes(key) = parse(input, at, depth + 1)? else {
                    return None;
                };
                entries.push((key, parse(input, at, depth + 1)?));
            }
            *at += 1;
            Some(Value::Dict(entries))
        }
        b'0'..=b'9' => {
            let colon = *at + input[*at..].iter().position(|&b| b == b':')?;
            let len: usize = std::str::from_utf8(&input[*at..colon]).ok()?.parse().ok()?;
            let start = colon + 1;
            let end = start.checked_add(len)?;
            let bytes = input.get(start..end)?;
            *at = end;
            Some(Value::Bytes(bytes))
        }
        _ => None,
    }
}

/// The files of a bencoded torrent: a single-file torrent is file 0 named after
/// the torrent; a multi-file one lists `info.files` in order.
#[must_use]
pub fn file_list(bytes: &[u8]) -> Option<Vec<(usize, String, u64)>> {
    let mut at = 0;
    let root = parse(bytes, &mut at, 0)?;
    let info = root.get("info")?;
    let name = info
        .get("name.utf-8")
        .or_else(|| info.get("name"))?
        .text()?;
    let Some(files) = info.get("files") else {
        return Some(vec![(0, name, info.get("length")?.int()?)]);
    };
    files
        .list()?
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let parts = file
                .get("path.utf-8")
                .or_else(|| file.get("path"))?
                .list()?;
            let path: Option<Vec<String>> = parts.iter().map(Value::text).collect();
            Some((index, path?.join("/"), file.get("length")?.int()?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_multi_and_single_file_torrents() {
        let multi = b"d8:announce3:url4:infod5:filesld6:lengthi5e4:pathl3:dir5:a.mkveed6:lengthi7e4:pathl5:b.mkveee4:name4:Show12:piece lengthi1e6:pieces0:ee";
        assert_eq!(
            file_list(multi),
            Some(vec![
                (0, "dir/a.mkv".to_owned(), 5),
                (1, "b.mkv".to_owned(), 7)
            ])
        );
        let single = b"d4:infod6:lengthi42e4:name8:film.mkvee";
        assert_eq!(
            file_list(single),
            Some(vec![(0, "film.mkv".to_owned(), 42)])
        );
    }

    #[test]
    fn gives_up_on_bad_input() {
        assert_eq!(file_list(b""), None);
        assert_eq!(
            file_list(b"d4:infod4:name1:xee"),
            None,
            "no length or files"
        );
        assert_eq!(
            file_list(b"d4:info99999:x"),
            None,
            "string longer than the input"
        );
        assert_eq!(file_list(&[b'l'; 100]), None, "too deep");
        assert_eq!(from_source("magnet:?xt=urn:btih:x"), None);
        assert_eq!(from_source("/no/such/file.torrent"), None);
    }
}
