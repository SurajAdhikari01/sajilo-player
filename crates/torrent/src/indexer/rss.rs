//! The adapter for a plain torrent RSS feed, such as the ones Linux distributions
//! and dataset archives publish for automatic downloads.
//!
//! A feed has no search API, so the whole feed is fetched and filtered here: a
//! result must contain every word of the query. Category filtering uses the
//! categories the viewer said the feed holds.

use super::torznab::parse_feed;
use super::{
    Indexer, Page, Query, Source, SourceError, SourceFuture, aggregate, matches_categories,
};

/// A torrent RSS feed.
pub struct RssSource {
    name: String,
    url: String,
    categories: Vec<u32>,
}

impl RssSource {
    /// The adapter for `indexer`.
    #[must_use]
    pub fn new(indexer: &Indexer) -> Self {
        Self {
            name: indexer.label(),
            url: indexer.endpoint(),
            categories: indexer.categories.clone(),
        }
    }

    async fn feed(&self) -> Result<Page, SourceError> {
        let url = reqwest::Url::parse(&self.url)
            .map_err(|e| SourceError::Malformed(format!("invalid feed URL: {e}")))?;
        let client = super::guard::client_for(&url, true).await?;
        let body = super::fetch(client.get(url)).await?;
        parse_feed(&body, &self.name)
    }
}

impl Source for RssSource {
    fn name(&self) -> &str {
        &self.name
    }

    fn cache_key(&self) -> &str {
        &self.url
    }

    fn search<'a>(&'a self, query: &'a Query) -> SourceFuture<'a, Page> {
        Box::pin(async move {
            // A feed declared as, say, software has nothing for a TV search.
            if !self.categories.is_empty()
                && !matches_categories(&self.categories, &query.categories)
            {
                return Ok(Page::default());
            }
            Ok(filter(self.feed().await?, query))
        })
    }

    fn test(&self) -> SourceFuture<'_, String> {
        Box::pin(async move {
            let page = self.feed().await?;
            Ok(format!("RSS feed · {} torrents", page.results.len()))
        })
    }
}

/// The page of `feed` that matches `query`.
fn filter(feed: Page, query: &Query) -> Page {
    let words = aggregate::words(&query.text);
    let matching: Vec<_> = feed
        .results
        .into_iter()
        .filter(|r| {
            let title = aggregate::words(&r.title);
            words.iter().all(|w| title.contains(w))
        })
        .filter(|r| r.categories.is_empty() || matches_categories(&r.categories, &query.categories))
        .collect();
    let total = u32::try_from(matching.len()).unwrap_or(u32::MAX);
    Page {
        results: matching
            .into_iter()
            .skip(query.offset as usize)
            .take(query.limit as usize)
            .collect(),
        total: Some(total),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::SearchResult;

    fn titled(title: &str) -> SearchResult {
        SearchResult {
            title: title.to_owned(),
            link: format!("https://example.org/{title}.torrent"),
            ..SearchResult::default()
        }
    }

    #[test]
    fn filters_and_pages_a_feed() {
        let feed = Page {
            results: vec![
                titled("debian-13.1.0-amd64-netinst.iso"),
                titled("debian-13.1.0-arm64-netinst.iso"),
                titled("ubuntu-26.04-desktop-amd64.iso"),
                titled("Debian 13 live amd64"),
            ],
            total: None,
        };
        let mut query = Query::new("Debian amd64", Vec::new());
        let page = filter(feed.clone(), &query);
        assert_eq!(page.total, Some(2));
        assert_eq!(page.results[0].title, "debian-13.1.0-amd64-netinst.iso");

        query.offset = 1;
        query.limit = 5;
        let second = filter(feed.clone(), &query);
        assert_eq!(second.results.len(), 1);
        assert_eq!(second.results[0].title, "Debian 13 live amd64");

        query.offset = 10;
        assert_eq!(filter(feed, &query).results.len(), 0);
    }
}
