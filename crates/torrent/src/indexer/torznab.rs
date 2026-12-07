//! The Torznab adapter, and the reader for Torznab and torrent RSS feeds.
//!
//! A search is `GET {endpoint}?t=search&q=…&cat=…&offset=…&limit=…&apikey=…`, which
//! answers with RSS: one `<item>` per release, with `<torznab:attr name value>`
//! for seeders, peers, size, category, info hash and magnet link, and an
//! `<error code description>` document when something is wrong.

use quick_xml::events::{BytesStart, Event};

use super::{Indexer, Page, Query, SearchResult, Source, SourceError, SourceFuture};

/// A Torznab API, e.g. one Prowlarr indexer or Jackett's aggregate feed.
pub struct TorznabSource {
    name: String,
    endpoint: String,
    api_key: String,
}

impl TorznabSource {
    /// The adapter for `indexer`.
    #[must_use]
    pub fn new(indexer: &Indexer) -> Self {
        Self {
            name: indexer.label(),
            endpoint: indexer.endpoint(),
            api_key: indexer.api_key.trim().to_owned(),
        }
    }

    async fn request(
        &self,
        params: &[(&str, String)],
    ) -> Result<reqwest::RequestBuilder, SourceError> {
        let url = reqwest::Url::parse(&self.endpoint)
            .map_err(|e| SourceError::Malformed(format!("invalid indexer URL: {e}")))?;
        let client = super::guard::client_for(&url, true).await?;
        let mut request = client.get(url).query(params);
        if !self.api_key.is_empty() {
            request = request.query(&[("apikey", &self.api_key)]);
        }
        Ok(request)
    }
}

impl Source for TorznabSource {
    fn name(&self) -> &str {
        &self.name
    }

    fn cache_key(&self) -> &str {
        &self.endpoint
    }

    fn search<'a>(&'a self, query: &'a Query) -> SourceFuture<'a, Page> {
        Box::pin(async move {
            let mut params = vec![
                ("t", "search".to_owned()),
                ("q", query.text.clone()),
                ("offset", query.offset.to_string()),
                ("limit", query.limit.to_string()),
            ];
            if !query.categories.is_empty() {
                let cats: Vec<String> = query.categories.iter().map(u32::to_string).collect();
                params.push(("cat", cats.join(",")));
            }
            let body = super::fetch(self.request(&params).await?).await?;
            parse_feed(&body, &self.name)
        })
    }

    fn test(&self) -> SourceFuture<'_, String> {
        Box::pin(async move {
            let body = super::fetch(self.request(&[("t", "caps".to_owned())]).await?).await?;
            let caps = parse_caps(&body)?;
            // Caps often work without a key; a search shows whether the key is right.
            let probe = Query {
                limit: 1,
                ..Query::new("test", Vec::new())
            };
            self.search(&probe).await?;
            Ok(caps.describe())
        })
    }
}

/// What a Torznab API says it can do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caps {
    /// The server's own name, when given.
    pub title: Option<String>,
    /// Number of categories it lists (top-level and sub-categories).
    pub categories: usize,
    /// Whether plain search is available.
    pub search: bool,
}

impl Caps {
    /// "Prowlarr · 12 categories".
    #[must_use]
    pub fn describe(&self) -> String {
        let name = self.title.clone().unwrap_or_else(|| "Torznab".to_owned());
        format!("{name} · {} categories", self.categories)
    }
}

/// Reads a `t=caps` answer.
///
/// # Errors
/// Fails when the answer is not Torznab caps, or is an error document.
pub fn parse_caps(xml: &str) -> Result<Caps, SourceError> {
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut caps = Caps::default();
    let mut saw_caps = false;
    loop {
        match reader.read_event().map_err(malformed)? {
            Event::Start(tag) | Event::Empty(tag) => match local_name(&tag).as_str() {
                "caps" => saw_caps = true,
                "server" => caps.title = attr(&tag, "title"),
                "category" | "subcat" => caps.categories += 1,
                "search" => caps.search = attr(&tag, "available").as_deref() == Some("yes"),
                "error" => return Err(error_document(&tag)),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    if !saw_caps {
        return Err(SourceError::Malformed(
            "it isn't a Torznab API; check the URL and API path".to_owned(),
        ));
    }
    Ok(caps)
}

/// Reads a Torznab or torrent RSS answer. Items without a title or a link are
/// left out; nothing missing is filled in.
///
/// # Errors
/// Fails when the answer is not RSS, or is a Torznab error document.
pub fn parse_feed(xml: &str, indexer: &str) -> Result<Page, SourceError> {
    // Not trimmed piece by piece: text around an entity keeps its spaces, and each
    // field is trimmed once it is complete.
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut page = Page::default();
    let mut item: Option<ItemState> = None;
    // Text of the element being read; entities arrive as separate events.
    let mut text = String::new();
    let mut saw_rss = false;
    loop {
        match reader.read_event().map_err(malformed)? {
            Event::Start(tag) => {
                match local_name(&tag).as_str() {
                    "rss" | "channel" => saw_rss = true,
                    "item" => item = Some(ItemState::new(indexer)),
                    "error" => return Err(error_document(&tag)),
                    _ => {}
                }
                read_tag(&tag, item.as_mut(), &mut page);
                text.clear();
            }
            Event::Empty(tag) => {
                if local_name(&tag) == "error" {
                    return Err(error_document(&tag));
                }
                read_tag(&tag, item.as_mut(), &mut page);
            }
            Event::Text(part) => {
                text.push_str(&part.xml10_content().map_err(|e| malformed(e.into()))?);
            }
            Event::CData(part) => text.push_str(&String::from_utf8_lossy(&part)),
            Event::GeneralRef(entity) => {
                let name = entity.decode().map_err(|e| malformed(e.into()))?;
                if let Some(c) = entity.resolve_char_ref().map_err(malformed)? {
                    text.push(c);
                } else if let Some(s) = quick_xml::escape::resolve_predefined_entity(&name) {
                    text.push_str(s);
                }
            }
            Event::End(tag) => {
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).into_owned();
                if name == "item" {
                    if let Some(done) = item.take().and_then(ItemState::finish) {
                        page.results.push(done);
                    }
                } else if let Some(item) = item.as_mut() {
                    item.set_field(Some(&name), &text);
                }
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !saw_rss {
        return Err(SourceError::Malformed(
            "it isn't an RSS or Torznab feed; check the URL".to_owned(),
        ));
    }
    Ok(page)
}

/// An `<item>` being read.
struct ItemState {
    result: SearchResult,
    magnet: Option<String>,
    peers: Option<u32>,
}

impl ItemState {
    fn new(indexer: &str) -> Self {
        Self {
            result: SearchResult {
                indexer: indexer.to_owned(),
                ..SearchResult::default()
            },
            magnet: None,
            peers: None,
        }
    }

    fn set_field(&mut self, field: Option<&str>, text: &str) {
        let item = &mut self.result;
        let text = text.trim();
        match field {
            Some("title") => text.clone_into(&mut item.title),
            Some("link") if item.link.is_empty() || text.starts_with("magnet:") => {
                text.clone_into(&mut item.link);
            }
            Some("size") => item.size = text.parse().ok(),
            Some("pubDate") => text.clone_into(&mut item.published),
            Some("comments" | "guid") if item.details.is_none() && text.starts_with("http") => {
                item.details = Some(text.to_owned());
            }
            Some("category") => {
                if let Ok(id) = text.parse() {
                    push_unique(&mut item.categories, id);
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Option<SearchResult> {
        if let Some(magnet) = self.magnet {
            self.result.link = magnet;
        }
        let item = &mut self.result;
        item.usenet = !item.link.starts_with("magnet:")
            && (item.usenet || crate::usenet::is_nzb(&item.link, None));
        if let (Some(peers), Some(seeders)) = (self.peers, item.seeders) {
            item.leechers
                .get_or_insert_with(|| peers.saturating_sub(seeders));
        }
        (!item.title.is_empty() && !item.link.is_empty()).then_some(self.result)
    }
}

fn push_unique(list: &mut Vec<u32>, value: u32) {
    if !list.contains(&value) {
        list.push(value);
    }
}

/// `<enclosure>`, `<torznab:attr>` and `<newznab:response>`.
fn read_tag(tag: &BytesStart<'_>, item: Option<&mut ItemState>, page: &mut Page) {
    match (local_name(tag).as_str(), item) {
        ("response", _) => page.total = attr(tag, "total").and_then(|t| t.parse().ok()),
        ("enclosure", Some(state)) => {
            let item = &mut state.result;
            let kind = attr(tag, "type");
            if kind
                .as_deref()
                .is_some_and(|k| crate::usenet::is_nzb("", Some(k)))
            {
                item.usenet = true;
            }
            if item.link.is_empty()
                && let Some(url) = attr(tag, "url")
            {
                item.link = url;
            }
            if item.size.is_none() {
                item.size = attr(tag, "length")
                    .and_then(|l| l.parse().ok())
                    .filter(|l| *l > 0);
            }
        }
        ("attr", Some(state)) => {
            let (Some(name), Some(value)) = (attr(tag, "name"), attr(tag, "value")) else {
                return;
            };
            let item = &mut state.result;
            match name.as_str() {
                "seeders" => item.seeders = value.parse().ok(),
                "peers" => state.peers = value.parse().ok(),
                "leechers" => item.leechers = value.parse().ok(),
                "size" => item.size = item.size.or_else(|| value.parse().ok()),
                "category" => {
                    if let Ok(id) = value.parse() {
                        push_unique(&mut item.categories, id);
                    }
                }
                "infohash" => {
                    if let Some(hash) = super::aggregate::normalize_infohash(&value) {
                        item.infohash = Some(hash);
                    }
                }
                "magneturl" if value.starts_with("magnet:") => state.magnet = Some(value),
                _ => {}
            }
        }
        _ => {}
    }
}

/// A Torznab `<error code description>`: codes 100–199 are about the account or key.
fn error_document(tag: &BytesStart<'_>) -> SourceError {
    let description = attr(tag, "description").unwrap_or_else(|| "unknown error".to_owned());
    let code: u32 = attr(tag, "code").and_then(|c| c.parse().ok()).unwrap_or(0);
    if (100..200).contains(&code) {
        SourceError::Rejected(description)
    } else {
        SourceError::Malformed(format!("the indexer says: {description}"))
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used as a map_err callback, which hands over the error"
)]
fn malformed(e: quick_xml::Error) -> SourceError {
    SourceError::Malformed(format!("not valid XML ({e})"))
}

fn local_name(tag: &BytesStart<'_>) -> String {
    String::from_utf8_lossy(tag.local_name().as_ref()).into_owned()
}

fn attr(tag: &BytesStart<'_>, key: &str) -> Option<String> {
    tag.attributes().filter_map(Result::ok).find_map(|a| {
        (a.key.local_name().as_ref() == key.as_bytes()).then(|| {
            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_or_else(
                    |_| String::from_utf8_lossy(&a.value).into_owned(),
                    std::borrow::Cow::into_owned,
                )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed">
  <channel>
    <title>Indexer</title>
    <newznab:response offset="0" total="120" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/" />
    <item>
      <title>Big Buck Bunny 1080p</title>
      <guid>https://indexer.example/details/1</guid>
      <link>https://indexer.example/dl/1.torrent</link>
      <comments>https://indexer.example/details/1</comments>
      <pubDate>Mon, 01 Dec 2026 10:00:00 +0000</pubDate>
      <size>734003200</size>
      <category>2040</category>
      <enclosure url="https://indexer.example/dl/1.torrent" length="734003200" type="application/x-bittorrent" />
      <torznab:attr name="category" value="2000" />
      <torznab:attr name="seeders" value="42" />
      <torznab:attr name="peers" value="50" />
      <torznab:attr name="infohash" value="ABCDEF0123456789ABCDEF0123456789ABCDEF01" />
      <torznab:attr name="magneturl" value="magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01" />
    </item>
    <item>
      <title><![CDATA[Sintel 4K]]></title>
      <link>https://indexer.example/dl/2.torrent</link>
      <torznab:attr name="seeders" value="99" />
    </item>
    <item><title>No link</title></item>
  </channel>
</rss>"#;

    #[test]
    fn marks_newznab_nzb_results_as_usenet() -> anyhow::Result<()> {
        let feed = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
  <channel>
    <item>
      <title>Show.S01E01.1080p.WEB.H264-GRP</title>
      <link>https://nzb.example/api?t=get&amp;id=abc</link>
      <enclosure url="https://nzb.example/api?t=get&amp;id=abc" length="1500000000" type="application/x-nzb" />
      <newznab:attr name="size" value="1500000000" />
    </item>
  </channel>
</rss>"#;
        let page = parse_feed(feed, "Newznab")?;
        let nzb = &page.results[0];
        assert!(nzb.usenet);
        assert_eq!(nzb.link, "https://nzb.example/api?t=get&id=abc");
        let torrents = parse_feed(FEED, "Test")?;
        assert!(torrents.results.iter().all(|r| !r.usenet));
        Ok(())
    }

    #[test]
    fn reads_torznab_feeds() -> anyhow::Result<()> {
        let page = parse_feed(FEED, "Test")?;
        assert_eq!(page.total, Some(120));
        assert_eq!(page.results.len(), 2, "items without a link are left out");
        let bunny = &page.results[0];
        assert_eq!(bunny.title, "Big Buck Bunny 1080p");
        assert!(bunny.link.starts_with("magnet:"), "the magnet is preferred");
        assert_eq!(bunny.size, Some(734_003_200));
        assert_eq!((bunny.seeders, bunny.leechers), (Some(42), Some(8)));
        assert_eq!(bunny.categories, vec![2040, 2000]);
        assert_eq!(
            bunny.infohash.as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef01")
        );
        assert_eq!(
            bunny.details.as_deref(),
            Some("https://indexer.example/details/1")
        );
        let sintel = &page.results[1];
        assert_eq!(sintel.title, "Sintel 4K");
        assert_eq!(
            (sintel.size, sintel.leechers),
            (None, None),
            "nothing invented"
        );
        Ok(())
    }

    #[test]
    fn reports_torznab_errors() {
        let key = r#"<?xml version="1.0"?><error code="100" description="Invalid API Key" />"#;
        assert_eq!(
            parse_feed(key, "Test"),
            Err(SourceError::Rejected("Invalid API Key".to_owned()))
        );
        let other = r#"<error code="900" description="Something broke" />"#;
        assert!(matches!(
            parse_feed(other, "Test"),
            Err(SourceError::Malformed(m)) if m.contains("Something broke")
        ));
        assert!(matches!(
            parse_feed("<html><body>login</body></html>", "Test"),
            Err(SourceError::Malformed(_))
        ));
        assert!(matches!(
            parse_feed("<rss><channel><item><title>x</wrong>", "Test"),
            Err(SourceError::Malformed(_))
        ));
    }

    #[test]
    fn reads_caps() -> anyhow::Result<()> {
        let xml = r#"<caps><server title="Prowlarr" /><searching><search available="yes" supportedParams="q" /></searching>
            <categories><category id="2000" name="Movies"><subcat id="2040" name="Movies/HD" /></category><category id="5000" name="TV" /></categories></caps>"#;
        let caps = parse_caps(xml)?;
        assert_eq!(caps.title.as_deref(), Some("Prowlarr"));
        assert_eq!(caps.categories, 3);
        assert!(caps.search);
        assert_eq!(caps.describe(), "Prowlarr · 3 categories");
        assert!(parse_caps("<rss/>").is_err());
        Ok(())
    }
}
