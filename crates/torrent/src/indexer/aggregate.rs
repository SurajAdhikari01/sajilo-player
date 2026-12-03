//! Merging the answers of several indexers: duplicates are folded together,
//! keeping every source and its original link, and results are ranked.
//!
//! Two results are the same release when they share a BitTorrent info hash (from a
//! Torznab `infohash` attribute or the magnet link), or, lacking one, the same
//! title (ignoring case and punctuation) and the same size.

use std::collections::HashMap;

use super::{IndexerAnswer, Origin, SearchResult};

/// How results are ordered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    /// Titles that contain more of the query first, then most seeders.
    #[default]
    Relevance,
    /// Most seeders first: these start fastest.
    Seeders,
    /// Biggest first.
    Largest,
    /// Smallest first.
    Smallest,
}

/// The merged answers of a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Combined {
    /// Unique results, by relevance.
    pub results: Vec<SearchResult>,
    /// Sources that failed, with why.
    pub failures: Vec<(String, String)>,
    /// Sources that answered, failed or not.
    pub answered: usize,
    /// Whether any source has results past this page.
    pub more: bool,
}

/// Merges the answers to `query` (one page each, asked from `offset`).
#[must_use]
pub fn combine(answers: Vec<IndexerAnswer>, query: &str, offset: u32, limit: u32) -> Combined {
    let mut combined = Combined {
        answered: answers.len(),
        ..Combined::default()
    };
    let mut by_key: HashMap<String, usize> = HashMap::new();
    for answer in answers {
        let page = match answer.results {
            Ok(page) => page,
            Err(why) => {
                combined.failures.push((answer.indexer, why.to_string()));
                continue;
            }
        };
        let returned = u32::try_from(page.results.len()).unwrap_or(u32::MAX);
        combined.more |= page.total.map_or(returned >= limit, |total| {
            offset.saturating_add(returned) < total
        });
        for mut result in page.results {
            result.infohash = result.infohash.clone().or_else(|| infohash(&result.link));
            result.origins = vec![Origin {
                indexer: result.indexer.clone(),
                link: result.link.clone(),
                details: result.details.clone(),
                seeders: result.seeders,
            }];
            if let Some(index) = key(&result).and_then(|k| by_key.get(&k).copied()) {
                fold(&mut combined.results[index], result);
            } else {
                if let Some(k) = key(&result) {
                    by_key.insert(k, combined.results.len());
                }
                combined.results.push(result);
            }
        }
    }
    sort(&mut combined.results, Sort::Relevance, query);
    combined
}

/// What makes two results the same release, if anything does.
fn key(result: &SearchResult) -> Option<String> {
    if let Some(hash) = &result.infohash {
        return Some(format!("hash:{hash}"));
    }
    let size = result.size?;
    Some(format!("name:{}:{size}", words(&result.title).join(" ")))
}

/// Adds `other` (the same release from another source) to `kept`.
fn fold(kept: &mut SearchResult, other: SearchResult) {
    // The best-seeded source becomes the one added.
    if other.seeders > kept.seeders {
        kept.indexer.clone_from(&other.indexer);
        kept.link.clone_from(&other.link);
        kept.details.clone_from(&other.details);
    }
    kept.seeders = kept.seeders.max(other.seeders);
    kept.leechers = kept.leechers.max(other.leechers);
    kept.size = kept.size.or(other.size);
    if kept.published.is_empty() {
        kept.published = other.published;
    }
    for category in other.categories {
        if !kept.categories.contains(&category) {
            kept.categories.push(category);
        }
    }
    kept.origins.extend(other.origins);
}

/// Orders `results` for `query`.
pub fn sort(results: &mut [SearchResult], sort: Sort, query: &str) {
    match sort {
        Sort::Relevance => {
            let query = words(query);
            results.sort_by_cached_key(|r| {
                (
                    std::cmp::Reverse(relevance(&r.title, &query)),
                    std::cmp::Reverse(r.seeders),
                )
            });
        }
        Sort::Seeders => results.sort_by_key(|r| std::cmp::Reverse(r.seeders)),
        Sort::Largest => results.sort_by_key(|r| std::cmp::Reverse(r.size)),
        Sort::Smallest => results.sort_by_key(|r| r.size.unwrap_or(u64::MAX)),
    }
}

/// How well `title` matches the query words, out of 100: the share of words it
/// contains, plus a bonus when they appear in order.
#[must_use]
pub fn relevance(title: &str, query: &[String]) -> u32 {
    if query.is_empty() {
        return 0;
    }
    let title = words(title);
    let found = query.iter().filter(|w| title.contains(w)).count();
    let share = u32::try_from(found * 80 / query.len()).unwrap_or(80);
    let in_order = title.windows(query.len()).any(|w| w == query);
    share + if in_order { 20 } else { 0 }
}

/// Lower-case words of `text`, split on anything that isn't a letter or digit.
#[must_use]
pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The info hash in a magnet link, as 40 lower-case hex characters.
#[must_use]
pub fn infohash(link: &str) -> Option<String> {
    let rest = link.strip_prefix("magnet:?")?;
    rest.split('&')
        .find_map(|p| p.strip_prefix("xt=urn:btih:"))
        .and_then(normalize_infohash)
}

/// An info hash written as 40 hex or 32 base32 characters, as 40 lower-case hex;
/// `None` for anything else, including the all-zero hash.
#[must_use]
pub fn normalize_infohash(value: &str) -> Option<String> {
    let value = value.trim();
    let hex = match value.len() {
        40 if value.chars().all(|c| c.is_ascii_hexdigit()) => Some(value.to_ascii_lowercase()),
        32 => base32_to_hex(value),
        _ => None,
    }?;
    hex.chars().any(|c| c != '0').then_some(hex)
}

/// Decodes an RFC 4648 base32 info hash into hex.
fn base32_to_hex(value: &str) -> Option<String> {
    let mut bits: u64 = 0;
    let mut count = 0;
    let mut hex = String::with_capacity(40);
    for c in value.chars() {
        let digit = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => u64::from(c) - u64::from('A'),
            c @ '2'..='7' => u64::from(c) - u64::from('2') + 26,
            _ => return None,
        };
        bits = (bits << 5) | digit;
        count += 5;
        while count >= 4 {
            count -= 4;
            let nibble = (bits >> count) & 0xf;
            hex.push(char::from_digit(u32::try_from(nibble).ok()?, 16)?);
        }
    }
    (hex.len() == 40).then_some(hex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::{Page, SourceError};

    fn hit(title: &str, indexer: &str, seeders: u32, size: u64) -> SearchResult {
        SearchResult {
            title: title.to_owned(),
            indexer: indexer.to_owned(),
            seeders: Some(seeders),
            size: Some(size),
            link: format!("https://{indexer}.example/{seeders}.torrent"),
            ..SearchResult::default()
        }
    }

    fn answer(indexer: &str, results: Vec<SearchResult>, total: Option<u32>) -> IndexerAnswer {
        IndexerAnswer {
            indexer: indexer.to_owned(),
            results: Ok(Page { results, total }),
        }
    }

    #[test]
    fn folds_duplicates_and_keeps_every_source() {
        let hash = "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01&dn=x";
        let mut a = hit("Debian 13 amd64", "A", 5, 700);
        a.link = hash.to_owned();
        let mut b = hit("debian.13.amd64", "B", 40, 700);
        b.infohash = Some("abcdef0123456789abcdef0123456789abcdef01".to_owned());
        let same_name = hit("Debian 13 AMD64", "B", 2, 700);
        let other_size = hit("Debian 13 amd64", "C", 1, 900);

        let combined = combine(
            vec![
                answer("A", vec![a], None),
                answer("B", vec![b, same_name], None),
                answer("C", vec![other_size], None),
                IndexerAnswer {
                    indexer: "D".to_owned(),
                    results: Err(SourceError::TimedOut),
                },
            ],
            "debian 13",
            0,
            50,
        );

        assert_eq!(combined.answered, 4);
        assert_eq!(combined.failures.len(), 1);
        assert_eq!(combined.failures[0].0, "D");
        assert_eq!(combined.results.len(), 3, "{:#?}", combined.results);
        let merged = &combined.results[0];
        assert_eq!(merged.origins.len(), 2);
        assert_eq!(merged.seeders, Some(40));
        assert_eq!(merged.indexer, "B", "the best-seeded source is added");
        assert_eq!(merged.link, "https://B.example/40.torrent");
        assert!(
            merged.origins.iter().any(|o| o.link == hash),
            "original links kept"
        );
    }

    #[test]
    fn knows_when_there_is_another_page() {
        let full: Vec<_> = (0..3).map(|i| hit(&format!("r{i}"), "A", i, 1)).collect();
        assert!(combine(vec![answer("A", full.clone(), None)], "r", 0, 3).more);
        assert!(!combine(vec![answer("A", full.clone(), Some(3))], "r", 0, 3).more);
        assert!(combine(vec![answer("A", full, Some(10))], "r", 3, 3).more);
        assert!(!combine(vec![answer("A", Vec::new(), None)], "r", 0, 3).more);
    }

    #[test]
    fn ranks_by_relevance_then_seeders() {
        let mut results = vec![
            hit("Some Other Thing", "A", 900, 1),
            hit("Night of the Living Dead 1968", "A", 3, 1),
            hit("The Dead of Night", "A", 50, 1),
        ];
        sort(&mut results, Sort::Relevance, "night of the living dead");
        assert_eq!(results[0].title, "Night of the Living Dead 1968");
        assert_eq!(results[2].title, "Some Other Thing");

        sort(&mut results, Sort::Seeders, "");
        assert_eq!(results[0].seeders, Some(900));
    }

    #[test]
    fn sorts_by_size() {
        let mut results = vec![hit("a", "A", 1, 10), hit("b", "A", 1, 30), {
            let mut unknown = hit("c", "A", 1, 0);
            unknown.size = None;
            unknown
        }];
        sort(&mut results, Sort::Largest, "");
        assert_eq!(results[0].title, "b");
        sort(&mut results, Sort::Smallest, "");
        assert_eq!(results[0].title, "a");
        assert_eq!(results[2].title, "c", "unknown sizes go last");
    }

    #[test]
    fn reads_info_hashes_from_magnets() {
        assert_eq!(
            infohash("magnet:?dn=x&xt=urn:btih:ABCDEF0123456789ABCDEF0123456789ABCDEF01")
                .as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef01")
        );
        // The same hash in base32.
        assert_eq!(
            infohash("magnet:?xt=urn:btih:VPG66AJDIVTYTK6N54ASGRLHRGV433YB").as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef01")
        );
        assert_eq!(infohash("https://example.org/x.torrent"), None);
        assert_eq!(infohash("magnet:?xt=urn:btih:short"), None);
    }
}
