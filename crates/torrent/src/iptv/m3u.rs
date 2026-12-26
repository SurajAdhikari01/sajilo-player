//! M3U / M3U8 playlist parser for IPTV channels.

/// A single parsed IPTV channel entry from an M3U playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct M3uEntry {
    /// Channel identifier from `tvg-id`, or empty if not provided.
    pub id: String,
    /// Display name of the channel.
    pub name: String,
    /// Optional channel logo URL from `tvg-logo`.
    pub logo: Option<String>,
    /// Channel group/category from `group-title`, or empty if not provided.
    pub group: String,
    /// Stream URL (`http://` or `https://`).
    pub url: String,
    /// Optional HTTP referrer from `#EXTVLCOPT:http-referrer` or `http-referer`.
    pub referrer: Option<String>,
    /// Optional HTTP user-agent from `#EXTVLCOPT:http-user-agent`.
    pub user_agent: Option<String>,
}

#[derive(Default)]
struct PendingEntry {
    id: String,
    name: String,
    logo: Option<String>,
    group: String,
    referrer: Option<String>,
    user_agent: Option<String>,
    has_extinf: bool,
}

impl PendingEntry {
    fn reset(&mut self) {
        self.id.clear();
        self.name.clear();
        self.logo = None;
        self.group.clear();
        self.referrer = None;
        self.user_agent = None;
        self.has_extinf = false;
    }
}

/// Parses an M3U/M3U8 playlist string into a list of [`M3uEntry`] items.
///
/// Extracts `#EXTINF:` metadata (`tvg-id`, `tvg-logo`, `group-title`, and the
/// channel name after the final comma outside quotes) as well as
/// `#EXTVLCOPT:http-referrer`, `#EXTVLCOPT:http-referer`, and
/// `#EXTVLCOPT:http-user-agent` directives preceding each stream URL.
///
/// Entries without a valid `http://` or `https://` URL or with an empty
/// channel name are skipped.
#[must_use]
pub fn parse(text: &str) -> Vec<M3uEntry> {
    let mut entries = Vec::new();
    let mut pending = PendingEntry::default();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(rest) = strip_prefix_ascii_case(line, "#EXTINF:") {
            pending.reset();
            parse_extinf(rest, &mut pending);
            pending.has_extinf = true;
            continue;
        }

        if let Some(rest) = strip_prefix_ascii_case(line, "#EXTVLCOPT:") {
            parse_extvlcopt(rest, &mut pending);
            continue;
        }

        if line.starts_with('#') {
            continue;
        }

        if pending.has_extinf
            && !pending.name.is_empty()
            && (line.starts_with("http://") || line.starts_with("https://"))
        {
            entries.push(M3uEntry {
                id: std::mem::take(&mut pending.id),
                name: std::mem::take(&mut pending.name),
                logo: pending.logo.take(),
                group: std::mem::take(&mut pending.group),
                url: line.to_string(),
                referrer: pending.referrer.take(),
                user_agent: pending.user_agent.take(),
            });
        }

        pending.reset();
    }

    entries
}

/// The TV guides named in a playlist's first line
/// (`#EXTM3U url-tvg="https://one,https://two"`).
#[must_use]
pub fn guides(text: &str) -> Vec<String> {
    let Some(rest) = text
        .trim_start_matches('\u{feff}')
        .lines()
        .find(|line| !line.trim().is_empty())
        .and_then(|line| strip_prefix_ascii_case(line.trim(), "#EXTM3U"))
    else {
        return Vec::new();
    };
    let mut found: Vec<String> = Vec::new();
    for_attributes(rest, |key, value| {
        if ["url-tvg", "x-tvg-url", "tvg-url"]
            .iter()
            .any(|name| key.eq_ignore_ascii_case(name))
        {
            for address in value.split(',').map(str::trim) {
                if (address.starts_with("http://") || address.starts_with("https://"))
                    && !found.iter().any(|known| known == address)
                {
                    found.push(address.to_owned());
                }
            }
        }
    });
    found
}

fn strip_prefix_ascii_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    let prefix_len = prefix.len();
    let head = input.get(..prefix_len)?;
    if head.eq_ignore_ascii_case(prefix) {
        input.get(prefix_len..)
    } else {
        None
    }
}

fn parse_extinf(rest: &str, pending: &mut PendingEntry) {
    let (attrs_part, name_part) = split_extinf_name(rest);
    pending.name = name_part.trim().to_string();
    parse_attributes(attrs_part, pending);
}

fn split_extinf_name(rest: &str) -> (&str, &str) {
    let mut quote: Option<u8> = None;
    let mut last_comma: Option<usize> = None;

    for (idx, byte) in rest.bytes().enumerate() {
        match quote {
            Some(q) if byte == q => quote = None,
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b',' => last_comma = Some(idx),
            Some(_) | None => {}
        }
    }

    last_comma.map_or((rest, ""), |idx| (&rest[..idx], &rest[idx + 1..]))
}

fn parse_attributes(attrs: &str, pending: &mut PendingEntry) {
    for_attributes(attrs, |key, value| {
        if key.eq_ignore_ascii_case("tvg-id") {
            pending.id = value.to_string();
        } else if key.eq_ignore_ascii_case("tvg-logo") {
            pending.logo = (!value.is_empty()).then(|| value.to_string());
        } else if key.eq_ignore_ascii_case("group-title") {
            pending.group = value.to_string();
        }
    });
}

/// Calls `each` with every `key="value"` in `attrs`.
fn for_attributes(attrs: &str, mut each: impl FnMut(&str, &str)) {
    let bytes = attrs.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }

        let key_start = i;
        while i < len && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = &attrs[key_start..i];

        if i >= len || bytes[i] != b'=' {
            continue;
        }
        i += 1; // skip '='

        let val = if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
            let quote = bytes[i];
            i += 1;
            let val_start = i;
            while i < len && bytes[i] != quote {
                i += 1;
            }
            let slice = &attrs[val_start..i];
            if i < len {
                i += 1; // skip closing quote
            }
            slice
        } else {
            let val_start = i;
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            &attrs[val_start..i]
        };

        each(key, val.trim());
    }
}

fn parse_extvlcopt(rest: &str, pending: &mut PendingEntry) {
    let Some((raw_key, raw_val)) = rest.split_once('=') else {
        return;
    };
    let key = raw_key.trim();
    let val = raw_val.trim();
    if val.is_empty() {
        return;
    }

    if key.eq_ignore_ascii_case("http-referrer") || key.eq_ignore_ascii_case("http-referer") {
        pending.referrer = Some(val.to_string());
    } else if key.eq_ignore_ascii_case("http-user-agent") {
        pending.user_agent = Some(val.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::{M3uEntry, guides, parse};

    #[test]
    fn finds_the_guides_a_playlist_names() {
        assert_eq!(
            guides(
                "\u{feff}#EXTM3U x-tvg-url=\"https://a.example/g.xml.gz, https://b.example/g.xml\" url-tvg='https://a.example/g.xml.gz'\n#EXTINF:-1,One\nhttp://x/1"
            ),
            ["https://a.example/g.xml.gz", "https://b.example/g.xml"]
        );
        assert_eq!(
            guides("#EXTM3U url-tvg=\"file:///etc/passwd\""),
            Vec::<String>::new()
        );
        assert_eq!(
            guides("#EXTINF:-1 url-tvg=\"https://a.example\",One"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn parses_standard_extinf_with_quoted_comma_and_single_quotes() {
        let playlist = r#"#EXTM3U
#EXTINF:-1 tvg-id="bbc.one" tvg-logo="https://example.com/bbc.png" group-title="News, World",BBC One
https://stream.example.com/bbc1.m3u8
#EXTINF:0 TVG-ID='cnn.us' TVG-LOGO='' GROUP-TITLE='US, News',CNN International
http://stream.example.com/cnn.m3u8
"#;

        let entries = parse(playlist);
        assert_eq!(
            entries,
            vec![
                M3uEntry {
                    id: "bbc.one".to_string(),
                    name: "BBC One".to_string(),
                    logo: Some("https://example.com/bbc.png".to_string()),
                    group: "News, World".to_string(),
                    url: "https://stream.example.com/bbc1.m3u8".to_string(),
                    referrer: None,
                    user_agent: None,
                },
                M3uEntry {
                    id: "cnn.us".to_string(),
                    name: "CNN International".to_string(),
                    logo: None,
                    group: "US, News".to_string(),
                    url: "http://stream.example.com/cnn.m3u8".to_string(),
                    referrer: None,
                    user_agent: None,
                },
            ]
        );
    }

    #[test]
    fn parses_extvlcopt_referrer_and_user_agent_and_resets_state() {
        let playlist = r#"#EXTM3U
#EXTINF:-1 tvg-id="ch1" group-title="Sports",Channel 1
#EXTVLCOPT:http-referrer=https://ref.example.com/
#EXTVLCOPT:http-user-agent=CustomAgent/1.0
https://stream.example.com/ch1.m3u8
#EXTINF:-1,Channel 2
#EXTVLCOPT:http-referer=https://referer.example.org/
http://stream.example.com/ch2.m3u8
"#;

        let entries = parse(playlist);
        assert_eq!(
            entries,
            vec![
                M3uEntry {
                    id: "ch1".to_string(),
                    name: "Channel 1".to_string(),
                    logo: None,
                    group: "Sports".to_string(),
                    url: "https://stream.example.com/ch1.m3u8".to_string(),
                    referrer: Some("https://ref.example.com/".to_string()),
                    user_agent: Some("CustomAgent/1.0".to_string()),
                },
                M3uEntry {
                    id: String::new(),
                    name: "Channel 2".to_string(),
                    logo: None,
                    group: String::new(),
                    url: "http://stream.example.com/ch2.m3u8".to_string(),
                    referrer: Some("https://referer.example.org/".to_string()),
                    user_agent: None,
                },
            ]
        );
    }

    #[test]
    fn skips_invalid_urls_and_empty_names() {
        let playlist = r#"#EXTM3U
#EXTINF:-1 tvg-id="bad_proto",RTMP Channel
rtmp://stream.example.com/live
#EXTINF:-1 tvg-id="empty_name",
https://stream.example.com/noname.m3u8
#EXTINF:-1 tvg-id="no_comma"
https://stream.example.com/nocomma.m3u8
#EXTINF:-1 tvg-id="valid",Valid Channel
https://stream.example.com/valid.m3u8
"#;

        let entries = parse(playlist);
        assert_eq!(
            entries,
            vec![M3uEntry {
                id: "valid".to_string(),
                name: "Valid Channel".to_string(),
                logo: None,
                group: String::new(),
                url: "https://stream.example.com/valid.m3u8".to_string(),
                referrer: None,
                user_agent: None,
            }]
        );
    }
}
