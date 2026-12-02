//! Turning release names like `Show.Name.S01.1080p.WEB-DL.x264-GRP` into a clean
//! title, year, season and quality for display and metadata lookup.

use std::sync::LazyLock;

use regex::Regex;

/// What a release name says about its content.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReleaseInfo {
    /// Human title, e.g. `Show Name`.
    pub title: String,
    /// Release year, when the name has one.
    pub year: Option<u16>,
    /// Season number, for names like `S02` or `Season 2`.
    pub season: Option<u32>,
    /// Resolution tag such as `1080p` or `2160p`.
    pub quality: Option<String>,
}

static YEAR: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:^|[^0-9])((?:19|20)\d{2})(?:[^0-9p]|$)").ok());
static SEASON: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[^a-z0-9])(?:s(\d{1,2})(?:e\d{1,4})?|season[ ._-]?(\d{1,2}))(?:[^a-z0-9]|$)",
    )
    .ok()
});
static QUALITY: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\b(2160p|1080p|720p|480p|4k)\b").ok());
/// Where the title stops: the first year, season marker, quality or release tag.
static TITLE_END: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)[ ._\-(\[]+(?:(?:19|20)\d{2}(?:[^0-9p]|$)|s\d{1,2}(?:e\d{1,4})?(?:[^a-z0-9]|$)|season[ ._-]?\d|complete|2160p|1080p|720p|480p|4k|web[ .-]?(?:dl|rip)|bluray|brrip|hdrip|dvdrip|hdtv|x26[45]|h\.?26[45]|hevc|remux)",
    )
    .ok()
});
static BRACKETED: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^\s*\[[^\]]*\]\s*").ok());
/// A leading website tag such as `www.Example.com - ` that uploaders prepend.
static SITE_PREFIX: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:www\.)?[a-z0-9-]+\.(?:com|org|net|to|me|io|cc|tv|xyz|info|ws|se|nu|lol|mx|in)\s*-\s*").ok()
});

/// Parses a torrent or file name. Leading `[Group]` tags are skipped, dots and
/// underscores become spaces, and everything from the first year, season or quality
/// marker onwards is dropped from the title.
#[must_use]
pub fn parse_release_name(name: &str) -> ReleaseInfo {
    let name = name
        .rsplit_once('.')
        .filter(|(_, ext)| ext.len() <= 4 && ext.chars().all(char::is_alphanumeric))
        .map_or(name, |(stem, _)| stem);
    let name = BRACKETED
        .as_ref()
        .map_or(name, |re| re.find(name).map_or(name, |m| &name[m.end()..]));
    let name = SITE_PREFIX
        .as_ref()
        .map_or(name, |re| re.find(name).map_or(name, |m| &name[m.end()..]));

    let cut = TITLE_END
        .as_ref()
        .and_then(|re| re.find(name))
        .map_or(name.len(), |m| m.start());
    let title = name[..cut]
        .replace(['.', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| c == '-' || c == ' ')
        .to_owned();
    let title = if title.is_empty() {
        name.replace(['.', '_'], " ").trim().to_owned()
    } else {
        title
    };

    let year = YEAR
        .as_ref()
        .and_then(|re| {
            re.captures(&name[cut.min(name.len())..])
                .or_else(|| re.captures(name))
        })
        .and_then(|c| c.get(1)?.as_str().parse().ok());
    let season = SEASON
        .as_ref()
        .and_then(|re| re.captures(name))
        .and_then(|c| c.get(1).or_else(|| c.get(2))?.as_str().parse().ok());
    let quality = QUALITY
        .as_ref()
        .and_then(|re| re.captures(name))
        .and_then(|c| c.get(1).map(|m| m.as_str().to_ascii_lowercase()));

    ReleaseInfo {
        title,
        year,
        season,
        quality,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_patterns_compile() {
        assert!(
            YEAR.is_some()
                && SEASON.is_some()
                && QUALITY.is_some()
                && TITLE_END.is_some()
                && SITE_PREFIX.is_some()
                && BRACKETED.is_some()
        );
    }

    #[test]
    fn parses_movie_names() {
        let info = parse_release_name("Some Movie (2026) [1080p] [WEBRip] [5.1] [GRP]");
        assert_eq!(info.title, "Some Movie");
        assert_eq!(info.year, Some(2026));
        assert_eq!(info.quality.as_deref(), Some("1080p"));
        assert_eq!(info.season, None);

        let info = parse_release_name("The.Long.Title.2019.2160p.BluRay.x265-GRP.mkv");
        assert_eq!(info.title, "The Long Title");
        assert_eq!(info.year, Some(2019));
        assert_eq!(info.quality.as_deref(), Some("2160p"));
    }

    #[test]
    fn drops_site_prefixes() {
        assert_eq!(
            parse_release_name("www.Torrenting.com   -    Suits S03 1080p").title,
            "Suits"
        );
        assert_eq!(
            parse_release_name("www.example.org - Some Movie (2020)").title,
            "Some Movie"
        );
        assert_eq!(parse_release_name("Mr. Robot S01").title, "Mr Robot");
    }

    #[test]
    fn parses_series_names() {
        let info = parse_release_name("Show.Name.S02.1080p.WEB-DL.x264-GRP");
        assert_eq!(info.title, "Show Name");
        assert_eq!(info.season, Some(2));

        let info = parse_release_name("[Group] Anime Show - Season 3 [720p]");
        assert_eq!(info.title, "Anime Show");
        assert_eq!(info.season, Some(3));
        assert_eq!(info.quality.as_deref(), Some("720p"));
    }

    #[test]
    fn plain_names_pass_through() {
        assert_eq!(parse_release_name("Sintel").title, "Sintel");
        assert_eq!(parse_release_name("Big_Buck_Bunny").title, "Big Buck Bunny");
    }

    #[test]
    fn year_like_title_is_kept_when_it_is_the_whole_name() {
        assert_eq!(parse_release_name("1917").title, "1917");
    }
}
