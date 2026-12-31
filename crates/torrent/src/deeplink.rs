//! `sajilo://` links: to share a title, a moment in a video, or (later) a
//! watch party, and to open them again from the browser or another app.
//!
//! - `sajilo://title/<id>?k=series` opens a title's page (`k` is `movie` or
//!   `series`, for ids that don't say).
//! - `sajilo://watch/<id>?k=series&v=<video>&t=<seconds>` opens it and plays a
//!   video from a moment (`v` is `1:2` or `movie`; all optional).
//! - `sajilo://party/<code>` joins a watch party.
//! - `sajilo://addons?u=<manifest>&u=<manifest>` offers to install add-ons.

use std::fmt::Write as _;

use crate::library::TitleKind;

/// The scheme, without `://`.
pub const SCHEME: &str = "sajilo";

/// What a link asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum DeepLink {
    /// Open a title's page.
    Title {
        /// Title id.
        id: String,
        /// Film or series, when the link says.
        kind: Option<TitleKind>,
    },
    /// Play a title's video from a moment.
    Watch {
        /// Title id.
        title: String,
        /// Film or series, when the link says.
        kind: Option<TitleKind>,
        /// Video key; `None` plays what's up next.
        video: Option<String>,
        /// Seconds from the start.
        at: Option<f64>,
    },
    /// Join a watch party.
    Party(String),
    /// Offer to install add-ons from their manifest URLs.
    Addons(Vec<String>),
}

/// Most add-ons one link may offer.
pub const MAX_LINK_ADDONS: usize = 20;

const fn kind_name(kind: TitleKind) -> &'static str {
    match kind {
        TitleKind::Movie => "movie",
        TitleKind::Series => "series",
    }
}

/// A link to a title's page.
#[must_use]
pub fn title_link(id: &str, kind: TitleKind) -> String {
    format!("{SCHEME}://title/{}?k={}", encode(id), kind_name(kind))
}

/// A link that plays `video` of a title from `at` seconds.
#[must_use]
pub fn watch_link(id: &str, kind: TitleKind, video: Option<&str>, at: Option<f64>) -> String {
    let mut link = format!("{SCHEME}://watch/{}", encode(id));
    let mut query = vec![format!("k={}", kind_name(kind))];
    if let Some(video) = video {
        query.push(format!("v={}", encode(video)));
    }
    if let Some(at) = at.filter(|t| t.is_finite() && *t >= 1.0) {
        query.push(format!("t={}", at.floor()));
    }
    link.push('?');
    link.push_str(&query.join("&"));
    link
}

/// A link that offers to install the add-ons at `urls`.
#[must_use]
pub fn addons_link(urls: &[String]) -> String {
    let query: Vec<String> = urls.iter().map(|u| format!("u={}", encode(u))).collect();
    format!("{SCHEME}://addons?{}", query.join("&"))
}

/// A web page for the title, for people without Sajilo: TMDB or `IMDb`.
#[must_use]
pub fn web_link(id: &str) -> Option<String> {
    if let Some(rest) = id.strip_prefix("tmdb:") {
        let (kind, number) = rest.split_once(':')?;
        let kind = if kind == "movie" { "movie" } else { "tv" };
        return Some(format!("https://www.themoviedb.org/{kind}/{number}"));
    }
    id.starts_with("tt")
        .then(|| format!("https://www.imdb.com/title/{id}/"))
}

/// Reads a `sajilo://` link; `None` for anything else.
#[must_use]
pub fn parse(link: &str) -> Option<DeepLink> {
    let rest = link.trim().strip_prefix(SCHEME)?.strip_prefix("://")?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    if path.trim_end_matches('/') == "addons" {
        let urls: Vec<String> = query
            .split('&')
            .filter_map(|pair| pair.strip_prefix("u="))
            .filter_map(decode)
            .filter(|u| !u.is_empty())
            .take(MAX_LINK_ADDONS)
            .collect();
        return (!urls.is_empty()).then_some(DeepLink::Addons(urls));
    }
    let (kind, id) = path.trim_end_matches('/').split_once('/')?;
    let id = decode(id)?;
    if id.is_empty() {
        return None;
    }
    let param = |name: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| decode(value))
            .filter(|v| !v.is_empty())
    };
    let title_kind = match param("k").as_deref() {
        Some("movie") => Some(TitleKind::Movie),
        Some("series" | "tv") => Some(TitleKind::Series),
        _ => None,
    };
    match kind {
        "title" => Some(DeepLink::Title {
            id,
            kind: title_kind,
        }),
        "watch" => Some(DeepLink::Watch {
            title: id,
            kind: title_kind,
            video: param("v"),
            at: param("t")
                .and_then(|t| t.parse::<f64>().ok())
                .filter(|t| t.is_finite() && *t >= 0.0),
        }),
        "party" => Some(DeepLink::Party(id)),
        _ => None,
    }
}

/// Percent-encodes what isn't safe in a link's path or query; `:` stays.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _infallible = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub(crate) fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip() {
        let title = title_link("tmdb:tv:1399", TitleKind::Series);
        assert_eq!(title, "sajilo://title/tmdb:tv:1399?k=series");
        assert_eq!(
            parse(&title),
            Some(DeepLink::Title {
                id: "tmdb:tv:1399".to_owned(),
                kind: Some(TitleKind::Series)
            })
        );
        let watch = watch_link("tt0944947", TitleKind::Series, Some("1:2"), Some(754.6));
        assert_eq!(watch, "sajilo://watch/tt0944947?k=series&v=1:2&t=754");
        assert_eq!(
            parse(&watch),
            Some(DeepLink::Watch {
                title: "tt0944947".to_owned(),
                kind: Some(TitleKind::Series),
                video: Some("1:2".to_owned()),
                at: Some(754.0),
            })
        );
        assert_eq!(
            parse("sajilo://party/ABC123/"),
            Some(DeepLink::Party("ABC123".to_owned()))
        );
        let odd = title_link("addon id/with space", TitleKind::Movie);
        assert_eq!(
            parse(&odd),
            Some(DeepLink::Title {
                id: "addon id/with space".to_owned(),
                kind: Some(TitleKind::Movie)
            })
        );
        assert_eq!(
            parse("sajilo://title/tt1"),
            Some(DeepLink::Title {
                id: "tt1".to_owned(),
                kind: None
            })
        );
    }

    #[test]
    fn ignores_what_isnt_a_sajilo_link() {
        assert_eq!(parse("magnet:?xt=urn:btih:abc"), None);
        assert_eq!(parse("https://example.com/title/x"), None);
        assert_eq!(parse("sajilo://title/"), None);
        assert_eq!(parse("sajilo://nothing/x"), None);
        assert_eq!(
            parse("sajilo://watch/tt1?t=abc"),
            Some(DeepLink::Watch {
                title: "tt1".to_owned(),
                kind: None,
                video: None,
                at: None,
            })
        );
    }

    #[test]
    fn addon_links_round_trip() {
        let urls = vec![
            "https://torrentio.strem.fun/manifest.json".to_owned(),
            "https://a.example/manifest.json".to_owned(),
        ];
        let link = addons_link(&urls);
        assert_eq!(
            link,
            "sajilo://addons?u=https:%2F%2Ftorrentio.strem.fun%2Fmanifest.json&u=https:%2F%2Fa.example%2Fmanifest.json"
        );
        assert_eq!(parse(&link), Some(DeepLink::Addons(urls)));
        assert_eq!(parse("sajilo://addons"), None);
        assert_eq!(parse("sajilo://addons/?x=1"), None);
        let many = "sajilo://addons?".to_owned() + &["u=x"; 30].join("&");
        assert!(matches!(parse(&many), Some(DeepLink::Addons(u)) if u.len() == MAX_LINK_ADDONS));
    }

    #[test]
    fn web_links_for_people_without_the_app() {
        assert_eq!(
            web_link("tmdb:movie:603").as_deref(),
            Some("https://www.themoviedb.org/movie/603")
        );
        assert_eq!(
            web_link("tt0133093").as_deref(),
            Some("https://www.imdb.com/title/tt0133093/")
        );
        assert_eq!(web_link("kitsu:1"), None);
    }
}
