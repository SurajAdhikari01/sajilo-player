//! Finding ways to watch one film or episode.
//!
//! For a [`Target`] (a title, and for a series one episode), Sajilo asks every
//! enabled add-on that serves streams and every enabled indexer at the same time:
//!
//! - add-ons get the Stremio video id (`tt1632701` or `tt1632701:4:2`);
//! - indexers get text searches: `Name Year` for a film, and for an episode both
//!   `Name S04E02`, `Name S04` (season packs) and `Name Complete` (packs of
//!   several seasons or the whole series).
//!
//! Answers become [`Candidate`]s: a direct HTTP(S) link, or a torrent (magnet or
//! `.torrent` link, with the file index and trackers an add-on gave). Indexer
//! releases for another episode or another show are dropped; packs holding the
//! episode's season (one season, a range such as `S01-S05` or `Season 1-3`, or the
//! complete series) are kept and marked, and the episode's file is found once the
//! torrent's file list is known. Duplicates are merged by info hash, keeping every source, and the
//! list is ranked: already downloaded first, then quality, seeders and size.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::ops::RangeInclusive;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;

use crate::addon::Stream;
use crate::indexer::{self, Category, Query, SearchResult, aggregate};
use crate::library::TitleKind;
use crate::planner::{Cond, QualityProfile, Release, Score, SortKey, explain_winner};
use crate::title::parse_release_name;

/// How long add-ons and indexers get to answer.
pub const TIMEOUT: Duration = Duration::from_secs(20);

/// What to find streams for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Film or series.
    pub kind: TitleKind,
    /// The title's name, for indexer searches.
    pub name: String,
    /// Release year, for film searches.
    pub year: Option<u16>,
    /// `IMDb` id, needed for add-ons.
    pub imdb_id: Option<String>,
    /// Season and episode, for a series.
    pub episode: Option<(u32, u32)>,
    /// For anime: the names and episode numbers its releases go by (see
    /// [`crate::anime::release_numbering`]); empty for an anime film. `None`
    /// for anything else.
    pub anime: Option<Vec<(String, u32)>>,
}

impl Target {
    /// The Stremio video id, when the `IMDb` id is known.
    #[must_use]
    pub fn video_id(&self) -> Option<String> {
        let imdb = self.imdb_id.as_ref()?;
        Some(match self.episode {
            Some((season, episode)) => format!("{imdb}:{season}:{episode}"),
            None => imdb.clone(),
        })
    }

    /// The text searches to send indexers.
    #[must_use]
    pub fn queries(&self) -> Vec<String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Vec::new();
        }
        match (self.kind, self.episode) {
            (TitleKind::Series, Some((season, episode))) => {
                let mut queries = vec![
                    format!("{name} S{season:02}E{episode:02}"),
                    format!("{name} S{season:02}"),
                    format!("{name} Complete"),
                ];
                // Anime releases go by a plain number: `[Group] Show - 05`.
                for (alias, number) in self.anime.iter().flatten().take(MAX_ANIME_QUERIES) {
                    let query = format!("{} {number:02}", alias.trim());
                    if !queries.contains(&query) {
                        queries.push(query);
                    }
                }
                queries
            }
            _ => vec![
                self.year
                    .map_or_else(|| name.to_owned(), |y| format!("{name} {y}")),
            ],
        }
    }

    /// The Torznab categories to search. Anime films are often filed under
    /// TV/Anime, which a series search already covers through TV.
    fn categories(&self) -> Vec<u32> {
        match self.kind {
            TitleKind::Movie if self.anime.is_some() => vec![indexer::MOVIES, indexer::ANIME],
            TitleKind::Movie => Category::Movies.ids(),
            TitleKind::Series => Category::Tv.ids(),
        }
    }
}

/// How to play a candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// A direct link mpv opens itself.
    Http {
        /// The URL (http or https).
        url: String,
    },
    /// A Usenet release (an NZB link), played through `TorBox`.
    Usenet {
        /// The NZB link.
        nzb: String,
        /// A whole season rather than one episode.
        season_pack: bool,
    },
    /// A torrent.
    Torrent {
        /// Info hash, when known.
        infohash: Option<String>,
        /// What to add: a magnet (with trackers) or a `.torrent` link.
        link: String,
        /// The file to play, when the source said.
        file_idx: Option<usize>,
        /// Trackers the source named.
        trackers: Vec<String>,
        /// A whole season rather than one episode: the file is found by name.
        season_pack: bool,
    },
}

/// One way to watch, as shown in the stream picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Release or stream name.
    pub title: String,
    /// Extra detail from the source (an add-on's description).
    pub detail: String,
    /// Add-ons and indexers that offered it.
    pub sources: Vec<String>,
    /// How to play it.
    pub source: Source,
    /// `2160p`, `1080p`, `720p` or `480p`, when the name says.
    pub quality: Option<String>,
    /// Size in bytes, when known.
    pub size: Option<u64>,
    /// Seeders, when known.
    pub seeders: Option<u32>,
    /// Already in the library and downloaded.
    pub local: bool,
    /// Offered by an add-on.
    pub from_addon: bool,
    /// Found by an indexer.
    pub from_indexer: bool,
    /// The add-on's `bingeGroup`: streams sharing it are the same release of
    /// different episodes.
    pub binge_group: Option<String>,
    /// Why the title's quality profile turns it down; set by [`rank`]. It can
    /// still be played from the picker, but Auto-Play passes it over.
    pub rejected: Option<String>,
    /// Why the release is blocked for this video (it stalled, or the viewer
    /// blocked it); set by [`mark_blocked`]. Auto-Play and failover pass it over.
    pub blocked: Option<String>,
    /// Plain-English explanation of why this stream won first place, set by [`rank`].
    pub why_won: Option<String>,
}

impl Candidate {
    fn infohash(&self) -> Option<&str> {
        match &self.source {
            Source::Torrent { infohash, .. } => infohash.as_deref(),
            Source::Http { .. } | Source::Usenet { .. } => None,
        }
    }

    /// What names the release in a blocklist: its info hash, else its link.
    #[must_use]
    pub fn key(&self) -> String {
        match &self.source {
            Source::Torrent {
                infohash: Some(hash),
                ..
            } => hash.to_ascii_lowercase(),
            Source::Torrent { link, .. } => link.clone(),
            Source::Http { url } | Source::Usenet { nzb: url, .. } => url.clone(),
        }
    }

    /// A whole season (or more) rather than one video.
    #[must_use]
    pub const fn is_pack(&self) -> bool {
        matches!(
            self.source,
            Source::Torrent {
                season_pack: true,
                ..
            } | Source::Usenet {
                season_pack: true,
                ..
            }
        )
    }

    /// A calm, plain-English summary for the stream picker, e.g.
    /// `"4K HDR · 5.4 GB · Fast · Add-on"`.
    #[must_use]
    pub fn plain_summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let quality = match self.quality.as_deref() {
            Some("2160p") => "4K",
            Some("1080p") => "1080p",
            Some("720p") => "720p",
            Some("480p") => "480p",
            Some(other) => other,
            None => "Standard",
        };
        let lower = format!("{} {}", self.title, self.detail).to_ascii_lowercase();
        let hdr = lower.contains("hdr") || lower.contains("dolby vision") || lower.contains("dovi");
        if hdr {
            parts.push(format!("{quality} HDR"));
        } else {
            parts.push(quality.to_owned());
        }
        if let Some(size) = self.size
            && size > 0
        {
            parts.push(format_size_short(size));
        }
        if self.local {
            parts.push("Ready offline".to_owned());
        } else if matches!(self.source, Source::Http { .. }) {
            parts.push("Instant".to_owned());
        } else if let Some(seeders) = self.seeders {
            let speed = if seeders >= 25 {
                "Fast"
            } else if seeders >= 8 {
                "Good"
            } else {
                "Slow"
            };
            parts.push(speed.to_owned());
        }
        let origin = if self.from_addon && !self.from_indexer {
            "Add-on"
        } else if self.from_indexer && !self.from_addon {
            "Indexer"
        } else if !self.sources.is_empty() {
            self.sources[0].as_str()
        } else {
            "Stream"
        };
        parts.push(origin.to_owned());
        parts.join(" · ")
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "human-readable file size display"
)]
fn format_size_short(bytes: u64) -> String {
    const GIB: f64 = 1_073_741_824.0;
    const MIB: f64 = 1_048_576.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} GB", b / GIB)
    } else {
        format!("{:.0} MB", (b / MIB).max(1.0))
    }
}

/// A magnet link for `infohash`, named `name`, announcing to `trackers`.
#[must_use]
pub fn magnet(infohash: &str, name: &str, trackers: &[String]) -> String {
    let mut link = format!("magnet:?xt=urn:btih:{infohash}");
    if !name.is_empty() {
        link.push_str("&dn=");
        link.push_str(&crate::addon::encode_component(name));
    }
    for tracker in trackers {
        link.push_str("&tr=");
        link.push_str(&crate::addon::encode_component(tracker));
    }
    link
}

/// The quality tag in a release name, normalised (`4k` → `2160p`).
#[must_use]
pub fn quality_of(name: &str) -> Option<String> {
    parse_release_name(name).quality.map(|q| {
        if q.eq_ignore_ascii_case("4k") {
            "2160p".to_owned()
        } else {
            q.to_ascii_lowercase()
        }
    })
}

/// The best the releases called `names` offer, for small badges: `4K`,
/// `Dolby Vision`, `Atmos`. Plain 720p and less isn't worth a badge.
pub fn quality_badges<'a>(names: impl Iterator<Item = Cow<'a, str>>) -> Vec<&'static str> {
    let (mut height, mut range, mut sound) = (0, 0, 0);
    for name in names {
        // A path's last part: folders are often called "HDR" or "4K" too.
        let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
        height = height.max(match quality_of(name).as_deref() {
            Some("2160p") => 2,
            Some("1080p") => 1,
            _ => 0,
        });
        let lower = name.to_ascii_lowercase();
        let has = |tag: &str| {
            lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|w| w == tag)
        };
        if has("dv") || has("dovi") || (has("dolby") && has("vision")) {
            range = 2;
        } else if has("hdr") || has("hdr10") || has("hdr10plus") {
            range = range.max(1);
        }
        if has("atmos") {
            sound = 1;
        }
    }
    let best = [
        ["", "1080p", "4K"][height],
        ["", "HDR", "Dolby Vision"][range],
        ["", "Atmos"][sound],
    ];
    best.into_iter().filter(|b| !b.is_empty()).collect()
}

/// An add-on's streams as candidates. Links that aren't http(s), magnets or info
/// hashes (`ytId`, `externalUrl`, `file:`) are skipped.
#[must_use]
pub fn from_addon(streams: Vec<Stream>, addon: &str) -> Vec<Candidate> {
    streams
        .into_iter()
        .filter_map(|stream| {
            let name = stream.name.clone().unwrap_or_default();
            let detail = stream.description.clone().unwrap_or_default();
            let filename = stream.behavior_hints.filename.clone();
            let label_source = format!("{name} {detail} {}", filename.as_deref().unwrap_or(""));
            let title = filename
                .clone()
                .or_else(|| detail.lines().next().map(str::to_owned))
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| name.replace('\n', " "));
            let source = if let Some(hash) = stream
                .info_hash
                .as_deref()
                .and_then(aggregate::normalize_infohash)
            {
                let trackers = stream.trackers();
                Source::Torrent {
                    link: magnet(&hash, filename.as_deref().unwrap_or(&title), &trackers),
                    infohash: Some(hash),
                    file_idx: stream.file_idx,
                    trackers,
                    season_pack: false,
                }
            } else {
                let url = stream
                    .url
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://"))?;
                Source::Http { url }
            };
            Some(Candidate {
                title,
                detail,
                sources: vec![addon.to_owned()],
                source,
                quality: quality_of(&label_source),
                size: stream
                    .behavior_hints
                    .video_size
                    .or_else(|| size_in(&label_source)),
                seeders: seeders_in(&label_source),
                local: false,
                from_addon: true,
                from_indexer: false,
                binge_group: stream.behavior_hints.binge_group,
                rejected: None,
                blocked: None,
                why_won: None,
            })
        })
        .collect()
}

/// "💾 1.2 GB" in an add-on's text: many give the size only there.
fn size_in(text: &str) -> Option<u64> {
    let after = text[text.find('💾')? + '💾'.len_utf8()..].trim_start();
    let digits = after
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(after.len());
    let amount: f64 = after[..digits].parse().ok()?;
    let unit = after[digits..].trim_start().to_ascii_uppercase();
    let bytes = if unit.starts_with('T') {
        1e12
    } else if unit.starts_with('G') {
        1e9
    } else if unit.starts_with('M') {
        1e6
    } else {
        return None;
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a file size, never negative"
    )]
    Some((amount * bytes) as u64)
}

/// "👤 42" or "Seeders: 42" in an add-on's text, which is how many add-ons give it.
fn seeders_in(text: &str) -> Option<u32> {
    let after = text
        .find('👤')
        .map(|i| &text[i + '👤'.len_utf8()..])
        .or_else(|| {
            let lower = text.to_ascii_lowercase();
            lower
                .find("seeders:")
                .map(|i| &text[i + "seeders:".len()..])
        })?;
    let digits: String = after
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Whether a release name fits the target. Returns `Some(is_pack)`.
///
/// The show's words must be in it, and for an episode it must be that episode or a
/// pack holding its season: that season alone, a range of seasons, or the complete
/// series.
#[must_use]
pub fn fits(release: &str, target: &Target) -> Option<bool> {
    if let Some(aliases) = &target.anime
        && let Some(fit) = anime_fits(release, target, aliases)
    {
        return Some(fit);
    }
    let name_words = aggregate::words(&target.name);
    let release_words = aggregate::words(release);
    if !name_words.iter().all(|w| release_words.contains(w)) {
        return None;
    }
    let Some((season, episode)) = target.episode else {
        return Some(false);
    };
    let tags: Vec<(u32, Option<u32>)> = release_words
        .iter()
        .filter_map(|w| season_episode(w))
        .collect();
    if tags.iter().any(|&(s, e)| s == season && e == Some(episode)) {
        return Some(false);
    }
    // A season pack names the season without episodes ("S04", "Season 4").
    let span = season_span(release);
    let pack = tags.iter().any(|&(s, e)| s == season && e.is_none())
        || (tags.is_empty() && parse_release_name(release).season == Some(season))
        || span.as_ref().is_some_and(|r| r.contains(&season))
        || (span.is_none() && complete_series(release, &tags));
    pack.then_some(true)
}

/// At most this many extra searches by anime name and number.
const MAX_ANIME_QUERIES: usize = 3;

/// An anime release's episode number, or the run a batch holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnimeNumber {
    Single(u32),
    Batch(u32, u32),
}

/// A batch: `(01-12)`, `[01~28]`, `- 01-12`.
static ANIME_BATCH: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s\[(])(\d{1,4})\s?[-~]\s?(\d{1,4})(?:[\s\])]|$)").ok());

/// One episode: `- 05`, `- 05v2`, `Ep 05`, `E05`, `Episode 5`; not `05.5`.
static ANIME_EPISODE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:\s-\s|\b(?:episode|ep|e)\s?)(\d{1,4})(?:v\d)?(?:[\s\[(_]|\.[a-z]|$)").ok()
});

/// A season marker: `S2`, `Season 2`, `2nd Season`.
static SEASON_MARK: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:s(\d{1,2})|season\s?(\d{1,2})|(\d{1,2})(?:st|nd|rd|th)\s+season)\b").ok()
});

/// The episode number or batch run in an anime-style release name.
fn anime_number(release: &str) -> Option<AnimeNumber> {
    let name = LEADING_GROUP
        .as_ref()
        .map_or(std::borrow::Cow::Borrowed(release), |re| {
            re.replace(release, "")
        });
    if let Some(caps) = ANIME_BATCH.as_ref().and_then(|re| re.captures(&name)) {
        let first: u32 = caps.get(1)?.as_str().parse().ok()?;
        let last: u32 = caps.get(2)?.as_str().parse().ok()?;
        if first < last && last < 1900 {
            return Some(AnimeNumber::Batch(first, last));
        }
    }
    let caps = ANIME_EPISODE.as_ref()?.captures(&name)?;
    caps.get(1)?.as_str().parse().ok().map(AnimeNumber::Single)
}

/// The season a name marks, if any.
fn season_mark(text: &str) -> Option<u32> {
    let caps = SEASON_MARK.as_ref()?.captures(text)?;
    (1..=3)
        .find_map(|i| caps.get(i))
        .and_then(|m| m.as_str().parse().ok())
}

/// Whether every word of `name` is in `words`.
fn names(words: &[String], name: &str) -> bool {
    let wanted = aggregate::words(name);
    !wanted.is_empty() && wanted.iter().all(|w| words.contains(w))
}

/// Whether an anime-style release (`[Group] Show - 05`) is the episode, or a
/// batch holding it; `None` when it isn't numbered that way.
///
/// A name counts with its own number only when the release marks the same
/// season it does, so `Show - 03` is not `Show 2nd Season - 03`. The TMDB name
/// also counts with the episode within its season when the release marks it.
fn anime_fits(release: &str, target: &Target, aliases: &[(String, u32)]) -> Option<bool> {
    let (season, episode) = target.episode?;
    let number = anime_number(release)?;
    let words = aggregate::words(release);
    let marked = season_mark(release);
    let mut wanted: Vec<u32> = aliases
        .iter()
        .filter(|(name, _)| season_mark(name) == marked && names(&words, name))
        .map(|&(_, number)| number)
        .collect();
    if marked == Some(season) && names(&words, &target.name) {
        wanted.push(episode);
    }
    match number {
        AnimeNumber::Single(n) => wanted.contains(&n).then_some(false),
        AnimeNumber::Batch(first, last) => wanted
            .iter()
            .any(|n| (first..=last).contains(n))
            .then_some(true),
    }
}

/// An anime-style group tag at the start: `[SubsPlease] Show - 05 (1080p)`.
static LEADING_GROUP: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*\[([^\]\[]{2,32})\]").ok());

/// Site and quality tags after the group: `-NTb[eztv]`, `-GROUP (1080p)`.
static TRAILING_TAGS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:\s*[\[(][^\])]*[\])])+\s*$").ok());

/// Where the descriptive tags of a release name start: its episode, season or
/// resolution marker. Words before it are the show's name (`Russian Doll`).
static TAGS_START: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])(?:s\d{1,2}(?:e\d{1,4})?|season|\d{3,4}p|4k|\d{1,2}x\d{2})(?:[^a-z0-9]|$)").ok()
});

/// Words in release names that say what is spoken.
const LANGUAGE_WORDS: &[(&str, &str)] = &[
    ("multi", "multi"),
    ("dual", "multi"),
    ("eng", "en"),
    ("english", "en"),
    ("french", "fr"),
    ("truefrench", "fr"),
    ("vff", "fr"),
    ("vfq", "fr"),
    ("vf2", "fr"),
    ("ita", "it"),
    ("italian", "it"),
    ("ger", "de"),
    ("german", "de"),
    ("spa", "es"),
    ("spanish", "es"),
    ("esp", "es"),
    ("latino", "es"),
    ("castellano", "es"),
    ("por", "pt"),
    ("portuguese", "pt"),
    ("dublado", "pt"),
    ("rus", "ru"),
    ("russian", "ru"),
    ("hin", "hi"),
    ("hindi", "hi"),
    ("jap", "ja"),
    ("japanese", "ja"),
    ("kor", "ko"),
    ("korean", "ko"),
    ("tamil", "ta"),
    ("telugu", "te"),
    ("malayalam", "ml"),
    ("bengali", "bn"),
    ("marathi", "mr"),
    ("urdu", "ur"),
    ("punjabi", "pa"),
    ("kannada", "kn"),
    ("nepali", "ne"),
    ("chinese", "zh"),
    ("mandarin", "zh"),
    ("cantonese", "zh"),
    ("arabic", "ar"),
    ("turkish", "tr"),
    ("polish", "pl"),
    ("pldub", "pl"),
    ("ukrainian", "uk"),
    ("ukr", "uk"),
    ("dutch", "nl"),
    ("swedish", "sv"),
    ("danish", "da"),
    ("norwegian", "no"),
    ("finnish", "fi"),
    ("czech", "cs"),
    ("hungarian", "hu"),
    ("greek", "el"),
    ("hebrew", "he"),
    ("persian", "fa"),
    ("thai", "th"),
    ("vietnamese", "vi"),
    ("indonesian", "id"),
];

/// Flags add-ons show for what is spoken.
const LANGUAGE_FLAGS: &[(&str, &str)] = &[
    ("🇬🇧", "en"),
    ("🇺🇸", "en"),
    ("🇫🇷", "fr"),
    ("🇮🇹", "it"),
    ("🇩🇪", "de"),
    ("🇪🇸", "es"),
    ("🇲🇽", "es"),
    ("🇵🇹", "pt"),
    ("🇧🇷", "pt"),
    ("🇷🇺", "ru"),
    ("🇮🇳", "hi"),
    ("🇯🇵", "ja"),
    ("🇰🇷", "ko"),
    ("🇺🇦", "uk"),
    ("🇵🇱", "pl"),
    ("🇹🇷", "tr"),
    ("🇨🇳", "zh"),
    ("🇹🇼", "zh"),
    ("🇳🇱", "nl"),
    ("🇸🇦", "ar"),
    ("🇸🇪", "sv"),
    ("🇩🇰", "da"),
    ("🇳🇴", "no"),
    ("🇫🇮", "fi"),
    ("🇨🇿", "cs"),
    ("🇭🇺", "hu"),
    ("🇬🇷", "el"),
    ("🇮🇱", "he"),
    ("🇹🇭", "th"),
    ("🇻🇳", "vi"),
    ("🇮🇩", "id"),
    ("🇳🇵", "ne"),
];

/// Audio languages a release is tagged with, as short codes (`it`, `fr`).
///
/// `multi` stands for multi- or dual-audio releases. Only tags after the episode
/// or resolution marker count, and flags anywhere in an add-on's `detail`. Empty
/// for an untagged release, which is in the original language.
#[must_use]
pub fn release_languages(name: &str, detail: &str) -> Vec<String> {
    let tags = TAGS_START
        .as_ref()
        .and_then(|re| re.find(name))
        .and_then(|m| name.get(m.start()..))
        .unwrap_or("");
    let mut found: Vec<String> = Vec::new();
    let mut add = |code: &str| {
        if !found.iter().any(|f| f == code) {
            found.push(code.to_owned());
        }
    };
    let lower = tags.to_ascii_lowercase();
    let mut words = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .peekable();
    while let Some(word) = words.next() {
        // `Eng Subs` names its subtitles, not what is spoken.
        if matches!(
            words.peek(),
            Some(&("sub" | "subs" | "subbed" | "subtitle" | "subtitles"))
        ) {
            continue;
        }
        if let Some((_, code)) = LANGUAGE_WORDS.iter().find(|(w, _)| *w == word) {
            add(code);
        }
    }
    if detail.to_ascii_lowercase().contains("multi audio")
        || detail.to_ascii_lowercase().contains("dual audio")
    {
        add("multi");
    }
    for (flag, code) in LANGUAGE_FLAGS {
        if detail.contains(flag) || name.contains(flag) {
            add(code);
        }
    }
    found.sort();
    found
}

/// The video codec a release names: `hevc`, `avc` or `av1`.
#[must_use]
pub fn release_codec(name: &str) -> Option<String> {
    let lower = name
        .to_ascii_lowercase()
        .replace("h.265", "h265")
        .replace("h.264", "h264");
    let has = |words: &[&str]| {
        lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| words.contains(&w))
    };
    let codec = if has(&["x265", "h265", "hevc"]) {
        "hevc"
    } else if has(&["x264", "h264", "avc"]) {
        "avc"
    } else if has(&["av1"]) {
        "av1"
    } else {
        return None;
    };
    Some(codec.to_owned())
}

/// The release lock a viewer's choice of `candidate` sets for a series: the
/// episodes fetched ahead follow it.
#[must_use]
pub fn binge_of(candidate: &Candidate) -> crate::planner::Binge {
    crate::planner::Binge {
        group: candidate.binge_group.clone(),
        release_group: release_group(&candidate.title),
        quality: candidate.quality.clone(),
        languages: release_languages(&candidate.title, &candidate.detail),
        codec: release_codec(&candidate.title),
    }
}

/// Who made a release, from its name: the `[Group]` in front of anime releases,
/// else the `-GROUP` at the end of scene and web releases. `None` when the name
/// has neither.
#[must_use]
pub fn release_group(name: &str) -> Option<String> {
    /// Ends of release names that look like a group but are not one.
    const NOT_GROUPS: &[&str] = &[
        "dl", "rip", "hd", "sd", "x264", "x265", "h264", "h265", "hevc", "264", "265", "aac",
        "ac3", "dts", "ddp", "atmos",
    ];
    let name = name.trim();
    if let Some(group) = LEADING_GROUP
        .as_ref()
        .and_then(|re| re.captures(name))
        .and_then(|c| c.get(1))
    {
        return Some(group.as_str().trim().to_owned());
    }
    let stem = [".mkv", ".mp4", ".avi", ".m4v", ".ts", ".webm"]
        .iter()
        .find_map(|ext| {
            name.len()
                .checked_sub(ext.len())
                .and_then(|at| name.get(at..))
                .filter(|end| end.eq_ignore_ascii_case(ext))
                .and_then(|_| name.get(..name.len() - ext.len()))
        })
        .unwrap_or(name);
    let stem = TRAILING_TAGS
        .as_ref()
        .map_or(std::borrow::Cow::Borrowed(stem), |re| re.replace(stem, ""));
    let (_, group) = stem.rsplit_once('-')?;
    let group = group.trim();
    let valid = (2..=24).contains(&group.len())
        && group.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !group.chars().all(|c| c.is_ascii_digit())
        && !NOT_GROUPS.contains(&group.to_ascii_lowercase().as_str());
    valid.then(|| group.to_owned())
}

/// `S01-S05`, `S01 to S05`; the second season needs its `S` too, since `S2 - 05`
/// is how some releases name episode 5.
static SEASON_RANGE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])s(\d{1,2})[\s._]*(?:-|–|~|to)[\s._]*s(\d{1,2})(?:[^a-z0-9]|$)")
        .ok()
});

/// `Season 1-3`, `Seasons 1 to 5`, `Season 1 - Season 3`.
static SEASONS_RANGE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[^a-z0-9])seasons?[\s._]*(\d{1,2})[\s._]*(?:-|–|~|to|thru|through)[\s._]*(?:seasons?[\s._]*)?(\d{1,2})(?:[^a-z0-9]|$)",
    )
    .ok()
});

/// `Complete Series`, `All Seasons`.
static WHOLE_SERIES: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z0-9])(?:complete[\s._-]*series|all[\s._-]*seasons)(?:[^a-z0-9]|$)")
        .ok()
});

/// The seasons a multi-season pack names (`S01-S05`, `Season 1-3`), if it does.
#[must_use]
pub fn season_span(release: &str) -> Option<RangeInclusive<u32>> {
    [&SEASON_RANGE, &SEASONS_RANGE]
        .into_iter()
        .filter_map(|re| re.as_ref())
        .find_map(|re| {
            let caps = re.captures(release)?;
            let from: u32 = caps.get(1)?.as_str().parse().ok()?;
            let to: u32 = caps.get(2)?.as_str().parse().ok()?;
            (from < to).then_some(from..=to)
        })
}

/// Whether the release is the whole series: it says so (`Complete Series`, `All
/// Seasons`), or it is `Complete` and names no season or episode at all.
fn complete_series(release: &str, tags: &[(u32, Option<u32>)]) -> bool {
    if WHOLE_SERIES.as_ref().is_some_and(|re| re.is_match(release)) {
        return true;
    }
    tags.is_empty()
        && parse_release_name(release).season.is_none()
        && aggregate::words(release).iter().any(|w| w == "complete")
}

/// `s04e02` → (4, Some(2)), `s04` → (4, None).
fn season_episode(word: &str) -> Option<(u32, Option<u32>)> {
    let rest = word.strip_prefix('s')?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() || digits.len() > 2 {
        return None;
    }
    let season = digits.parse().ok()?;
    let after = &rest[digits.len()..];
    if after.is_empty() {
        return Some((season, None));
    }
    let episode = after.strip_prefix('e')?;
    (episode.chars().all(|c| c.is_ascii_digit()) && !episode.is_empty())
        .then(|| (season, episode.parse().ok()))
}

/// Indexer results as candidates, keeping only releases that fit the target.
#[must_use]
pub fn from_indexers(results: Vec<SearchResult>, target: &Target) -> Vec<Candidate> {
    results
        .into_iter()
        .filter_map(|r| {
            let season_pack = fits(&r.title, target)?;
            let infohash = r.infohash.clone().or_else(|| aggregate::infohash(&r.link));
            let sources = if r.origins.is_empty() {
                vec![r.indexer.clone()]
            } else {
                r.origins.iter().map(|o| o.indexer.clone()).collect()
            };
            let source = if r.usenet {
                Source::Usenet {
                    nzb: r.link,
                    season_pack,
                }
            } else {
                Source::Torrent {
                    infohash,
                    link: r.link,
                    file_idx: None,
                    trackers: Vec::new(),
                    season_pack,
                }
            };
            Some(Candidate {
                quality: quality_of(&r.title),
                title: r.title,
                detail: String::new(),
                sources,
                source,
                size: r.size,
                seeders: r.seeders,
                local: false,
                from_addon: false,
                from_indexer: true,
                binge_group: None,
                rejected: None,
                blocked: None,
                why_won: None,
            })
        })
        .collect()
}

/// Folds duplicates together (same info hash, or same direct URL), keeping every
/// source, the highest seeder count, and the details an add-on gave (file index,
/// trackers), which an indexer result lacks.
#[must_use]
pub fn merge(candidates: Vec<Candidate>) -> Vec<Candidate> {
    let mut merged: Vec<Candidate> = Vec::new();
    for candidate in candidates {
        let same = merged
            .iter_mut()
            .find(|m| match (&m.source, &candidate.source) {
                (Source::Http { url: a }, Source::Http { url: b }) => a == b,
                _ => m.infohash().is_some() && m.infohash() == candidate.infohash(),
            });
        let Some(kept) = same else {
            merged.push(candidate);
            continue;
        };
        for source in candidate.sources {
            if !kept.sources.contains(&source) {
                kept.sources.push(source);
            }
        }
        kept.seeders = kept.seeders.max(candidate.seeders);
        kept.local |= candidate.local;
        kept.from_addon |= candidate.from_addon;
        kept.from_indexer |= candidate.from_indexer;
        kept.size = kept.size.or(candidate.size);
        kept.quality = kept.quality.take().or(candidate.quality);
        kept.binge_group = kept.binge_group.take().or(candidate.binge_group);
        if let (
            Source::Torrent {
                link,
                file_idx,
                trackers,
                season_pack,
                ..
            },
            Source::Torrent {
                file_idx: other_idx,
                trackers: other_trackers,
                season_pack: other_pack,
                ..
            },
        ) = (&mut kept.source, candidate.source)
        {
            *file_idx = file_idx.or(other_idx);
            *season_pack = *season_pack && other_pack;
            let mut added_tracker = false;
            for tracker in other_trackers {
                if !trackers.contains(&tracker) {
                    trackers.push(tracker);
                    added_tracker = true;
                }
            }
            if added_tracker
                && link.starts_with("magnet:")
                && let Ok(mut parsed) = reqwest::Url::parse(link)
            {
                let existing_tr: Vec<String> = parsed
                    .query_pairs()
                    .filter(|(k, _)| k == "tr")
                    .map(|(_, v)| v.into_owned())
                    .collect();
                let mut changed = false;
                {
                    let mut pairs = parsed.query_pairs_mut();
                    for tracker in trackers.iter() {
                        if !existing_tr.contains(tracker) {
                            pairs.append_pair("tr", tracker);
                            changed = true;
                        }
                    }
                }
                if changed {
                    *link = parsed.into();
                }
            }
        }
    }
    merged
}

/// Deduplicates identical releases across add-ons and indexers by `infohash`
/// (or `(size, normalized_title)` for HTTP streams), merging `sources`.
pub fn dedupe(candidates: &mut Vec<Candidate>) {
    let mut out: Vec<Candidate> = Vec::with_capacity(candidates.len());
    for candidate in candidates.drain(..) {
        let key_hash = candidate.infohash().map(str::to_ascii_lowercase);
        let key_http = if key_hash.is_none() {
            Some((candidate.size, candidate.title.trim().to_ascii_lowercase()))
        } else {
            None
        };
        if let Some(existing) = out.iter_mut().find(|existing| {
            key_hash.as_ref().map_or_else(
                || {
                    key_http.as_ref().is_some_and(|(sz, name)| {
                        existing.infohash().is_none()
                            && existing.size == *sz
                            && existing.title.trim().eq_ignore_ascii_case(name)
                    })
                },
                |h| {
                    existing
                        .infohash()
                        .is_some_and(|eh| eh.eq_ignore_ascii_case(h))
                },
            )
        }) {
            for src in candidate.sources {
                if !existing.sources.contains(&src) {
                    existing.sources.push(src);
                }
            }
            existing.from_addon |= candidate.from_addon;
            existing.from_indexer |= candidate.from_indexer;
            existing.local |= candidate.local;
            if existing.seeders.is_none() {
                existing.seeders = candidate.seeders;
            }
            if existing.size.is_none() {
                existing.size = candidate.size;
            }
        } else {
            out.push(candidate);
        }
    }
    *candidates = out;
}

/// Marks what `profile` rejects and sorts the candidates best first.
///
/// The order is: downloaded already, then what the profile accepts, by its score
/// (and any `profile.rules.prefer` keys), then seeders (direct links count as
/// well seeded), then single episodes over packs, then smaller files. Copies
/// already downloaded are never rejected.
pub fn rank(candidates: &mut [Candidate], profile: &QualityProfile) {
    rank_for_link(candidates, profile, None);
}

/// The download rate streams recently got, in bytes a second, and the video's
/// expected length in seconds, so ranking can favour releases that keep up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    /// Bytes a second the connection downloads a stream at.
    pub rate_bps: f64,
    /// The video's expected length in seconds.
    pub runtime_secs: f64,
}

impl Link {
    /// Whether a torrent of `size` bytes plays faster than this link downloads.
    fn too_heavy(self, size: Option<u64>) -> bool {
        size.is_some_and(|size| {
            crate::planner::estimated_bitrate_bps(size, Some(self.runtime_secs)) > self.rate_bps
        })
    }
}

/// [`rank`], favouring releases the connection keeps up with when `link` is known.
///
/// Releases the link can't keep up with go after the lighter ones of the same
/// quality: a 4 GB x265 over a 12 GB remux on a slow connection. It never
/// trades down a resolution.
pub fn rank_for_link(candidates: &mut [Candidate], profile: &QualityProfile, link: Option<Link>) {
    for c in candidates.iter_mut() {
        c.rejected = verdict(c, profile).err();
        c.why_won = None;
    }
    candidates.sort_by_cached_key(|c| {
        let (seeders, pack) = match &c.source {
            Source::Http { .. } => (u32::MAX, false),
            Source::Torrent { season_pack, .. } | Source::Usenet { season_pack, .. } => {
                (c.seeders.unwrap_or(0), *season_pack)
            }
        };
        let score = verdict(c, profile).ok();
        let pref = prefer_key(c, profile, score);
        let heavy = matches!(c.source, Source::Torrent { .. })
            && !c.local
            && link.is_some_and(|l| l.too_heavy(c.size));
        (
            std::cmp::Reverse(c.local),
            std::cmp::Reverse(score.is_some()),
            std::cmp::Reverse(pref),
            std::cmp::Reverse(score),
            heavy,
            std::cmp::Reverse(seeders.min(1000) / 10),
            pack,
            c.size.unwrap_or(u64::MAX),
        )
    });
    if let Some(winner) = candidates
        .iter_mut()
        .find(|c| c.rejected.is_none() && c.blocked.is_none())
    {
        let cached = is_cached(winner);
        let season_pack = matches!(
            winner.source,
            Source::Torrent {
                season_pack: true,
                ..
            }
        );
        let release = Release {
            name: &winner.title,
            quality: winner.quality.as_deref(),
            size: winner.size,
            seeders: winner.seeders,
            season_pack,
        };
        winner.why_won = Some(explain_winner(&release, cached, profile));
    }
}

const fn is_cached(c: &Candidate) -> bool {
    c.local || matches!(c.source, Source::Http { .. })
}

fn prefer_key(c: &Candidate, profile: &QualityProfile, score: Option<Score>) -> [u64; 8] {
    let mut keys = [0_u64; 8];
    if score.is_none() || profile.rules.prefer.is_empty() {
        return keys;
    }
    let cached = is_cached(c);
    let release = Release {
        name: &c.title,
        quality: c.quality.as_deref(),
        size: c.size,
        seeders: c.seeders,
        season_pack: false,
    };
    for (slot, key) in keys.iter_mut().zip(profile.rules.prefer.iter()) {
        *slot = match key {
            SortKey::Cached => u64::from(cached),
            SortKey::Resolution => score.map_or(0, |s| s.resolution as u64),
            SortKey::Hdr => u64::from(Cond::Hdr.matches(&release, cached)),
            SortKey::Size => u64::MAX - c.size.unwrap_or(u64::MAX),
            SortKey::Seeders => match &c.source {
                Source::Http { .. } => u64::from(u32::MAX),
                Source::Torrent { .. } | Source::Usenet { .. } => u64::from(c.seeders.unwrap_or(0)),
            },
            SortKey::Codec => score.map_or(0, |s| s.preferred as u64),
            SortKey::Language => u64::from(!release_languages(&c.title, "").is_empty()),
            SortKey::Addon => u64::from(c.from_addon),
        };
    }
    keys
}

/// What `profile` makes of `c`; a copy already downloaded always passes.
fn verdict(c: &Candidate, profile: &QualityProfile) -> Result<Score, String> {
    let season_pack = matches!(
        c.source,
        Source::Torrent {
            season_pack: true,
            ..
        }
    );
    let cached = is_cached(c);
    profile
        .assess_with_cached(
            &Release {
                name: &c.title,
                quality: c.quality.as_deref(),
                size: c.size,
                seeders: c.seeders,
                season_pack,
            },
            cached,
        )
        .or_else(|why| {
            if c.local {
                Ok(Score::default())
            } else {
                Err(why)
            }
        })
}

/// The best candidate the profile accepts and nobody blocked, once `rank`ed.
#[must_use]
pub fn best(candidates: &[Candidate]) -> Option<&Candidate> {
    candidates
        .iter()
        .find(|c| c.rejected.is_none() && c.blocked.is_none())
}

/// The best accepted version of clearly smaller size than `now`, for a
/// connection that can't keep up with it.
#[must_use]
pub fn lighter<'a>(candidates: &'a [Candidate], now: &Candidate) -> Option<&'a Candidate> {
    let size = now.size?;
    candidates.iter().find(|c| {
        c.blocked.is_none()
            && c.key() != now.key()
            && c.size.is_some_and(|s| s > 0 && s <= size / 10 * 6)
            && c.seeders != Some(0)
    })
}

/// Marks the blocked candidates, with why (`why_blocked` says), and moves them
/// last, keeping the rest in order.
pub fn mark_blocked(
    candidates: &mut [Candidate],
    why_blocked: impl Fn(&Candidate) -> Option<String>,
) {
    for candidate in candidates.iter_mut() {
        candidate.blocked = why_blocked(candidate);
    }
    candidates.sort_by_key(|c| c.blocked.is_some());
}

/// An add-on to ask: name, base URL and whether it may be local.
#[derive(Debug, Clone)]
pub struct AddonTarget {
    /// Name shown as the source.
    pub name: String,
    /// Base URL.
    pub base: String,
    /// May be on the local network.
    pub allow_local: bool,
}

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Ranked candidates.
    pub candidates: Vec<Candidate>,
    /// Sources that failed, with why.
    pub failures: Vec<(String, String)>,
}

/// How long an add-on's stream list for a video is reused. Hovering a title
/// asks for it; the click a moment later then plays without asking again.
const ADDON_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// How long an empty answer is reused: a new episode's streams appear soon
/// after it airs.
const ADDON_EMPTY_TTL: Duration = Duration::from_secs(60);

type AddonAnswer = Result<Vec<Stream>, indexer::SourceError>;

enum AddonEntry {
    /// Being asked; its answer arrives on the channel.
    InFlight(tokio::sync::watch::Receiver<Option<AddonAnswer>>),
    Ready(std::time::Instant, Vec<Stream>),
}

static ADDON_CACHE: LazyLock<
    std::sync::Mutex<std::collections::HashMap<(String, String), AddonEntry>>,
> = LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

const fn addon_ttl(streams: &[Stream]) -> Duration {
    if streams.is_empty() {
        ADDON_EMPTY_TTL
    } else {
        ADDON_CACHE_TTL
    }
}

/// An add-on's streams for `video_id`: from the cache, joining a request
/// already running, or asked now. The request runs on its own task, so a
/// caller that gives up (Esc, a pre-warm replaced by the click) doesn't cancel
/// it, and whoever asks next gets its answer.
async fn addon_streams(
    base: String,
    allow_local: bool,
    kind: &'static str,
    video_id: String,
) -> AddonAnswer {
    let key = (base.clone(), format!("{kind}/{video_id}"));
    let lock = || {
        ADDON_CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let mut rx = {
        let mut cache = lock();
        match cache.get(&key) {
            Some(AddonEntry::Ready(at, streams)) if at.elapsed() < addon_ttl(streams) => {
                return Ok(streams.clone());
            }
            Some(AddonEntry::InFlight(rx)) if rx.has_changed().is_ok() => rx.clone(),
            _ => {
                let (tx, rx) = tokio::sync::watch::channel(None);
                cache.insert(key.clone(), AddonEntry::InFlight(rx.clone()));
                drop(cache);
                tokio::spawn(async move {
                    let ask = crate::addon::client::Target {
                        base: &base,
                        allow_local,
                    };
                    let answer = tokio::time::timeout(TIMEOUT, ask.streams(kind, &video_id))
                        .await
                        .unwrap_or(Err(indexer::SourceError::TimedOut));
                    {
                        let mut cache = lock();
                        match &answer {
                            Ok(streams) => {
                                if cache.len() > 256 {
                                    cache.retain(|_, e| match e {
                                        AddonEntry::InFlight(_) => true,
                                        AddonEntry::Ready(at, s) => at.elapsed() < addon_ttl(s),
                                    });
                                }
                                cache.insert(
                                    key,
                                    AddonEntry::Ready(std::time::Instant::now(), streams.clone()),
                                );
                            }
                            Err(_) => {
                                cache.remove(&key);
                            }
                        }
                    }
                    let _receivers_may_be_gone = tx.send(Some(answer));
                });
                rx
            }
        }
    };
    loop {
        if let Some(answer) = rx.borrow().as_ref() {
            return answer.clone();
        }
        if rx.changed().await.is_err() {
            return Err(indexer::SourceError::TimedOut);
        }
    }
}

/// Asks every add-on and indexer at once and returns the merged, ranked list.
pub async fn find(
    target: &Target,
    addons: Vec<AddonTarget>,
    indexers: Vec<Arc<dyn indexer::Source>>,
) -> Found {
    let mut jobs: tokio::task::JoinSet<(String, Result<Vec<Candidate>, String>)> =
        tokio::task::JoinSet::new();
    if let Some(video_id) = target.video_id() {
        let kind = target.kind.stremio();
        for addon in addons {
            let video_id = video_id.clone();
            jobs.spawn(async move {
                let answer =
                    addon_streams(addon.base.clone(), addon.allow_local, kind, video_id).await;
                let result = answer
                    .map(|streams| from_addon(streams, &addon.name))
                    .map_err(|e| e.to_string());
                (addon.name, result)
            });
        }
    }
    let mut found = Found::default();
    if !indexers.is_empty() {
        const MAX_CONCURRENT_QUERIES: usize = 4;
        let sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_QUERIES));
        let mut query_jobs = tokio::task::JoinSet::new();
        for text in target.queries() {
            let indexers = indexers.clone();
            let target = target.clone();
            let sem = Arc::clone(&sem);
            query_jobs.spawn(async move {
                let Ok(_permit) = sem.acquire_owned().await else {
                    return (Vec::new(), Vec::new());
                };
                let query = Query::new(&text, target.categories());
                let answers = indexer::search(indexers, &query, TIMEOUT).await;
                let combined = aggregate::combine(answers, &text, 0, query.limit);
                let candidates = from_indexers(combined.results, &target);
                (candidates, combined.failures)
            });
        }
        while let Some(joined) = query_jobs.join_next().await {
            match joined {
                Ok((candidates, failures)) => {
                    for failure in failures {
                        if !found.failures.contains(&failure) {
                            found.failures.push(failure);
                        }
                    }
                    found.candidates.extend(candidates);
                }
                Err(e) => tracing::error!(error = %e, "indexer query task failed"),
            }
        }
    }
    while let Some(joined) = jobs.join_next().await {
        match joined {
            Ok((_, Ok(candidates))) => found.candidates.extend(candidates),
            Ok((name, Err(why))) => {
                tracing::warn!(addon = %name, error = %why, "add-on streams failed");
                found.failures.push((name, why));
            }
            Err(e) => tracing::error!(error = %e, "stream search task failed"),
        }
    }
    found.candidates = merge(found.candidates);
    rank(&mut found.candidates, &QualityProfile::default());
    found
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_release_groups() {
        let cases = [
            ("Suits.S04E02.1080p.WEB.h264-NTb.mkv", Some("NTb")),
            ("Suits S04E02 1080p WEB H264-NTb[eztv]", Some("NTb")),
            (
                "[SubsPlease] Frieren - 05 (1080p) [A1B2C3D4].mkv",
                Some("SubsPlease"),
            ),
            ("Show.S01E01.720p.WEB-DL.mkv", None),
            ("Show.S01E01.1080p.x264", None),
            ("Show S01E01", None),
            ("Show.S01E01-02.mkv", None),
        ];
        for (name, group) in cases {
            assert_eq!(release_group(name).as_deref(), group, "{name}");
        }
    }

    use super::*;

    fn episode() -> Target {
        Target {
            kind: TitleKind::Series,
            name: "Suits".to_owned(),
            year: Some(2011),
            imdb_id: Some("tt1632701".to_owned()),
            episode: Some((4, 2)),
            anime: None,
        }
    }

    /// Frieren season 2, episode 3: absolute 31, the third of the 2nd entry.
    fn anime_episode() -> Target {
        Target {
            kind: TitleKind::Series,
            name: "Frieren: Beyond Journey's End".to_owned(),
            year: Some(2023),
            imdb_id: None,
            episode: Some((2, 3)),
            anime: Some(vec![
                ("Frieren: Beyond Journey's End".to_owned(), 31),
                ("Sousou no Frieren".to_owned(), 31),
                ("Sousou no Frieren 2nd Season".to_owned(), 3),
            ]),
        }
    }

    #[test]
    fn badges_name_the_best_of_what_is_there() {
        let badges =
            |names: &[&'static str]| quality_badges(names.iter().map(|n| Cow::Borrowed(*n)));
        assert_eq!(
            badges(&[
                "Film.2024.1080p.WEB.x264",
                "Film.2024.2160p.DV.HDR10.Atmos-X"
            ]),
            ["4K", "Dolby Vision", "Atmos"]
        );
        assert_eq!(badges(&["Film.2024.1080p.HDR.x265"]), ["1080p", "HDR"]);
        // The folder isn't the film, and DVDRip isn't Dolby Vision.
        assert_eq!(
            badges(&["/Films 4K HDR/Old.Film.DVDRip.avi"]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn reads_anime_numbers() {
        use AnimeNumber::{Batch, Single};
        for (name, number) in [
            (
                "[SubsPlease] Sousou no Frieren - 05 (1080p) [A1B2C3D4].mkv",
                Some(Single(5)),
            ),
            (
                "[Erai-raws] Sousou no Frieren - 05v2 [1080p][HEVC]",
                Some(Single(5)),
            ),
            ("One Piece - 1100 [1080p]", Some(Single(1100))),
            ("Show Ep 07 [720p]", Some(Single(7))),
            ("Show - 05.mkv", Some(Single(5))),
            (
                "[Judas] Sousou no Frieren (01-28) [BD 1080p][Batch]",
                Some(Batch(1, 28)),
            ),
            ("Show - 01 ~ 12 [1080p]", Some(Batch(1, 12))),
            ("Show - 05.5 [1080p]", None),
            ("Show S01E05 1080p WEB-DL x264-10bit", None),
            ("Show (2023-2024) [1080p]", None),
        ] {
            assert_eq!(anime_number(name), number, "{name}");
        }
        assert_eq!(season_mark("Sousou no Frieren 2nd Season - 03"), Some(2));
        assert_eq!(season_mark("Show S2 - 03"), Some(2));
        assert_eq!(season_mark("Show Season 3 - 03"), Some(3));
        assert_eq!(season_mark("Show S02E03"), None);
        assert_eq!(season_mark("Sousou no Frieren - 03"), None);
    }

    #[test]
    fn keeps_anime_releases_of_the_episode() {
        let target = anime_episode();
        for (release, fit) in [
            (
                "[SubsPlease] Sousou no Frieren 2nd Season - 03 (1080p)",
                Some(false),
            ),
            ("[Group] Sousou no Frieren - 31 [1080p]", Some(false)),
            ("[Group] Frieren Beyond Journey's End - 31", Some(false)),
            ("[Group] Frieren Beyond Journey's End S2 - 03", Some(false)),
            (
                "[Group] Sousou no Frieren 2nd Season (01-12) [Batch]",
                Some(true),
            ),
            ("[Group] Sousou no Frieren (01-40) [Batch]", Some(true)),
            ("[SubsPlease] Sousou no Frieren - 03 (1080p)", None),
            (
                "[SubsPlease] Sousou no Frieren 2nd Season - 04 (1080p)",
                None,
            ),
            ("[Group] Sousou no Frieren (01-28) [Batch]", None),
            ("[Group] Other Show - 31", None),
        ] {
            assert_eq!(fits(release, &target), fit, "{release}");
        }
        assert_eq!(
            fits("Frieren Beyond Journey's End S02E03 1080p", &target),
            Some(false),
            "western names still fit"
        );
        let plain = Target {
            anime: None,
            ..anime_episode()
        };
        assert_eq!(
            fits("[Group] Frieren Beyond Journey's End - 31", &plain),
            None,
            "only anime is matched by plain numbers"
        );
    }

    #[test]
    fn searches_anime_by_name_and_number() {
        let target = anime_episode();
        assert_eq!(
            target.queries(),
            [
                "Frieren: Beyond Journey's End S02E03",
                "Frieren: Beyond Journey's End S02",
                "Frieren: Beyond Journey's End Complete",
                "Frieren: Beyond Journey's End 31",
                "Sousou no Frieren 31",
                "Sousou no Frieren 2nd Season 03",
            ]
        );
        assert_eq!(target.categories(), [indexer::TV]);
        let film = Target {
            kind: TitleKind::Movie,
            episode: None,
            anime: Some(Vec::new()),
            ..anime_episode()
        };
        assert_eq!(film.categories(), [indexer::MOVIES, indexer::ANIME]);
        assert_eq!(film.queries(), ["Frieren: Beyond Journey's End 2023"]);
    }

    #[test]
    fn builds_ids_and_queries() {
        let target = episode();
        assert_eq!(target.video_id().as_deref(), Some("tt1632701:4:2"));
        assert_eq!(
            target.queries(),
            ["Suits S04E02", "Suits S04", "Suits Complete"]
        );
        let film = Target {
            kind: TitleKind::Movie,
            name: "Sintel".to_owned(),
            year: Some(2010),
            imdb_id: None,
            episode: None,
            anime: None,
        };
        assert_eq!(film.video_id(), None, "add-ons need an IMDb id");
        assert_eq!(film.queries(), ["Sintel 2010"]);
    }

    #[test]
    fn keeps_releases_of_the_episode_or_its_season() {
        let target = episode();
        assert_eq!(fits("Suits.S04E02.1080p.WEB", &target), Some(false));
        assert_eq!(fits("Suits S04 Complete 720p", &target), Some(true));
        assert_eq!(fits("Suits.Season.4.1080p", &target), Some(true));
        assert_eq!(fits("Suits.S04E03.1080p", &target), None, "another episode");
        assert_eq!(fits("Suits.S05.1080p", &target), None, "another season");
        assert_eq!(fits("Lawsuits.S04E02", &target), None, "another show");
    }

    #[test]
    fn keeps_packs_of_several_seasons_that_hold_the_episode() {
        let target = episode();
        for pack in [
            "Suits.S01-S09.Complete.1080p",
            "Suits S01 - S05 720p",
            "Suits.S1-S4.WEB",
            "Suits Season 1-4 1080p",
            "Suits.Seasons.2.to.6.720p",
            "Suits Season 1 - Season 9 Complete",
            "Suits Complete Series 1080p",
            "Suits.All.Seasons.720p",
            "Suits.COMPLETE.1080p.BluRay",
        ] {
            assert_eq!(fits(pack, &target), Some(true), "{pack}");
        }
        for other in [
            "Suits.S01-S03.1080p",
            "Suits Season 5-9 720p",
            "Suits Complete Series S01-S03",
            "Suits.S05.Complete.1080p",
        ] {
            assert_eq!(fits(other, &target), None, "{other}");
        }
    }

    #[test]
    fn reads_season_spans() {
        assert_eq!(season_span("Suits.S01-S09.Complete"), Some(1..=9));
        assert_eq!(season_span("Suits_S01_S03"), None, "a list, not a range");
        assert_eq!(season_span("Suits S01 to S03"), Some(1..=3));
        assert_eq!(season_span("Suits Seasons 1-3"), Some(1..=3));
        assert_eq!(
            season_span("[Group] Show S2 - 05 (1080p)"),
            None,
            "an episode"
        );
        assert_eq!(season_span("Suits S04E02-E03"), None, "a double episode");
        assert_eq!(season_span("Suits.S03-S01"), None, "backwards");
        assert_eq!(season_span("Suits S04 1080p"), None);
    }

    #[test]
    fn reads_addon_streams() {
        let streams: Vec<Stream> = serde_json::from_str(
            r#"[
                {"name": "Example\n1080p", "title": "Suits.S04E02.1080p.BluRay\n👤 37 💾 1.2 GB",
                 "infoHash": "ABCDEF0123456789ABCDEF0123456789ABCDEF01", "fileIdx": 5,
                 "sources": ["tracker:udp://tracker.example.org:1337/announce"]},
                {"name": "Direct 720p", "url": "https://cdn.example.org/s04e02.mp4",
                 "behaviorHints": {"videoSize": 900, "filename": "Suits.S04E02.720p.mp4"}},
                {"name": "File", "url": "file:///etc/passwd"},
                {"name": "Trailer", "ytId": "abc"}
            ]"#,
        )
        .unwrap_or_default();
        let candidates = from_addon(streams, "Example");
        assert_eq!(candidates.len(), 2, "file: and YouTube streams are skipped");
        let torrent = &candidates[0];
        assert_eq!(torrent.title, "Suits.S04E02.1080p.BluRay");
        assert_eq!(torrent.seeders, Some(37));
        assert_eq!(torrent.quality.as_deref(), Some("1080p"));
        let Source::Torrent {
            link,
            file_idx,
            trackers,
            ..
        } = &torrent.source
        else {
            unreachable!("a torrent");
        };
        assert_eq!(*file_idx, Some(5));
        assert_eq!(trackers, &["udp://tracker.example.org:1337/announce"]);
        assert!(
            link.starts_with("magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01&dn=")
        );
        assert!(link.contains("&tr=udp%3A%2F%2Ftracker.example.org%3A1337%2Fannounce"));
        let direct = &candidates[1];
        assert_eq!(direct.title, "Suits.S04E02.720p.mp4");
        assert_eq!(direct.size, Some(900));
    }

    #[test]
    fn merges_addon_and_indexer_copies_and_ranks() {
        let target = episode();
        let addon = from_addon(
            serde_json::from_str(
                r#"[{"name": "A", "title": "Suits.S04E02.720p", "infoHash": "abcdef0123456789abcdef0123456789abcdef01", "fileIdx": 2,
                     "sources": ["tracker:udp://t.example.org:1/announce"]}]"#,
            )
            .unwrap_or_default(),
            "Addon",
        );
        let indexer = from_indexers(
            vec![
                SearchResult {
                    title: "Suits.S04E02.720p.HDTV".to_owned(),
                    indexer: "Mine".to_owned(),
                    link: "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01".to_owned(),
                    seeders: Some(80),
                    ..SearchResult::default()
                },
                SearchResult {
                    title: "Suits.S04.1080p.BluRay".to_owned(),
                    indexer: "Mine".to_owned(),
                    link: "https://indexer.example/pack.torrent".to_owned(),
                    seeders: Some(5),
                    ..SearchResult::default()
                },
                SearchResult {
                    title: "Suits.S04E09.1080p".to_owned(),
                    indexer: "Mine".to_owned(),
                    link: "https://indexer.example/e9.torrent".to_owned(),
                    ..SearchResult::default()
                },
            ],
            &target,
        );
        assert_eq!(indexer.len(), 2, "the wrong episode is dropped");
        let mut all = merge([addon, indexer].concat());
        rank(&mut all, &QualityProfile::default());
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].title, "Suits.S04.1080p.BluRay", "quality first");
        assert!(matches!(
            all[0].source,
            Source::Torrent {
                season_pack: true,
                ..
            }
        ));
        let merged = &all[1];
        assert_eq!(merged.sources, ["Addon", "Mine"]);
        assert_eq!(merged.seeders, Some(80));
        assert!(
            matches!(&merged.source, Source::Torrent { link, file_idx: Some(2), trackers, .. } if trackers.len() == 1 && link.contains("tr=udp%3A%2F%2F"))
        );
    }

    #[test]
    fn a_slow_link_prefers_a_lighter_release_of_the_same_quality() {
        let torrent = |title: &str, quality: &str, gb: u64, seeders: u32| Candidate {
            title: title.to_owned(),
            detail: String::new(),
            sources: Vec::new(),
            source: Source::Torrent {
                infohash: Some(title.to_owned()),
                link: format!("magnet:?xt=urn:btih:{title}"),
                file_idx: None,
                trackers: Vec::new(),
                season_pack: false,
            },
            quality: Some(quality.to_owned()),
            size: Some(gb * 1_000_000_000),
            seeders: Some(seeders),
            local: false,
            from_addon: true,
            from_indexer: false,
            binge_group: None,
            rejected: None,
            blocked: None,
            why_won: None,
        };
        let all = || {
            vec![
                torrent("remux", "1080p", 12, 500),
                torrent("x265", "1080p", 2, 40),
                torrent("small", "720p", 1, 900),
            ]
        };
        let names = |c: &[Candidate]| c.iter().map(|c| c.title.clone()).collect::<Vec<_>>();
        let profile = QualityProfile::default();
        // Unknown link: more seeders first.
        let mut ranked = all();
        rank_for_link(&mut ranked, &profile, None);
        assert_eq!(names(&ranked)[..2], ["remux", "x265"]);
        // 1 MB/s over a 45-minute episode: the 12 GB remux can't keep up.
        let slow = Link {
            rate_bps: 1_000_000.0,
            runtime_secs: 2700.0,
        };
        let mut ranked = all();
        rank_for_link(&mut ranked, &profile, Some(slow));
        assert_eq!(
            names(&ranked),
            ["x265", "remux", "small"],
            "never 720p over 1080p"
        );
        // A fast link changes nothing.
        let fast = Link {
            rate_bps: 50_000_000.0,
            ..slow
        };
        let mut ranked = all();
        rank_for_link(&mut ranked, &profile, Some(fast));
        assert_eq!(names(&ranked)[..2], ["remux", "x265"]);
    }

    #[test]
    fn profiles_reject_streams_and_auto_play_skips_them() {
        let stream = |title: &str, quality: &str, local: bool| Candidate {
            title: title.to_owned(),
            detail: String::new(),
            sources: Vec::new(),
            source: Source::Http {
                url: format!("https://cdn.example/{title}"),
            },
            quality: Some(quality.to_owned()),
            size: None,
            seeders: Some(50),
            local,
            from_addon: true,
            from_indexer: false,
            binge_group: None,
            rejected: None,
            blocked: None,
            why_won: None,
        };
        let profile = QualityProfile {
            resolutions: vec!["1080p".to_owned(), "720p".to_owned()],
            allow_other_resolutions: false,
            reject_words: "HDTV".to_owned(),
            ..QualityProfile::default()
        };
        let mut all = vec![
            stream("Show.S01E01.2160p.WEB", "2160p", false),
            stream("Show.S01E01.1080p.HDTV", "1080p", false),
            stream("Show.S01E01.720p.WEB", "720p", false),
        ];
        rank(&mut all, &profile);
        assert_eq!(all[0].title, "Show.S01E01.720p.WEB", "only fit first");
        assert!(all[1].rejected.is_some() && all[2].rejected.is_some());
        assert_eq!(
            best(&all).map(|c| c.title.as_str()),
            Some("Show.S01E01.720p.WEB")
        );

        all.remove(0);
        rank(&mut all, &profile);
        assert!(best(&all).is_none(), "nothing fits, so the user picks");

        all.push(stream("Show.S01E01.480p.HDTV", "480p", true));
        rank(&mut all, &profile);
        assert_eq!(all[0].rejected, None, "a downloaded copy always plays");
        assert!(all[0].local);

        mark_blocked(&mut all, |c| c.local.then(|| "stalled".to_owned()));
        assert!(all.last().is_some_and(|c| c.local), "blocked go last");
        assert!(best(&all).is_none(), "and are never picked");
    }

    #[test]
    fn finds_seeders_in_addon_text() {
        assert_eq!(seeders_in("👤 12 💾 3 GB"), Some(12));
        assert_eq!(size_in("👤 12 💾 1.5 GB ⚙️ Site"), Some(1_500_000_000));
        assert_eq!(size_in("💾 700 MB"), Some(700_000_000));
        assert_eq!(size_in("👤 12"), None);
        assert_eq!(seeders_in("Seeders: 7"), Some(7));
        assert_eq!(seeders_in("nothing"), None);
    }

    #[test]
    fn formats_plain_english_candidate_summary() {
        let c = Candidate {
            title: "Movie.2024.2160p.WEB-DL.HDR.Atmos.mkv".to_owned(),
            detail: String::new(),
            sources: vec!["Torrentio".to_owned()],
            source: Source::Torrent {
                link: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".to_owned(),
                infohash: None,
                file_idx: None,
                trackers: Vec::new(),
                season_pack: false,
            },
            quality: Some("2160p".to_owned()),
            size: Some(5_798_205_849),
            seeders: Some(42),
            local: false,
            from_addon: true,
            from_indexer: false,
            binge_group: None,
            rejected: None,
            blocked: None,
            why_won: None,
        };
        assert_eq!(c.plain_summary(), "4K HDR · 5.4 GB · Fast · Add-on");
    }

    #[test]
    fn dedupes_across_addons_and_explains_winner() {
        let mut a = Candidate {
            title: "Movie.2024.1080p.HDR.x265".to_owned(),
            detail: String::new(),
            sources: vec!["Addon A".to_owned()],
            source: Source::Torrent {
                infohash: Some("deadbeef".to_owned()),
                link: "magnet:?xt=urn:btih:deadbeef".to_owned(),
                file_idx: None,
                trackers: Vec::new(),
                season_pack: false,
            },
            quality: Some("1080p".to_owned()),
            size: Some(2_400_000_000),
            seeders: Some(80),
            local: false,
            from_addon: true,
            from_indexer: false,
            binge_group: None,
            rejected: None,
            blocked: None,
            why_won: None,
        };
        let mut b = a.clone();
        b.sources = vec!["Addon B".to_owned()];
        let mut list = vec![a.clone(), b];
        dedupe(&mut list);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].sources, vec!["Addon A", "Addon B"]);

        let mut profile = QualityProfile::best_4k_hdr();
        profile.rules.require.push(Cond::Hdr);
        a.title = "Movie.2024.1080p.SDR.x264".to_owned();
        let mut ranked = vec![a, list.remove(0)];
        rank(&mut ranked, &profile);
        assert!(ranked[0].rejected.is_none());
        assert!(
            ranked[0]
                .why_won
                .as_deref()
                .is_some_and(|w| w.contains("HDR"))
        );
        assert!(ranked[1].rejected.is_some());
    }

    #[test]
    fn reads_audio_languages_and_codec_from_release_names() {
        assert_eq!(
            release_languages("Show.S01E02.1080p.WEB.x264-ETHEL", ""),
            Vec::<String>::new()
        );
        assert_eq!(
            release_languages("Show.S01E02.ITA.ENG.1080p.x265", ""),
            ["en", "it"]
        );
        assert_eq!(release_languages("Show S01E02 1080p MULTi", ""), ["multi"]);
        assert_eq!(
            release_languages("Show.S01E02.1080p", "👤 4 🇫🇷 / 🇮🇹"),
            ["fr", "it"]
        );
        assert_eq!(release_languages("Show S01E02 [Dual Audio]", ""), ["multi"]);
        assert_eq!(
            release_languages("Show S01E02 1080p Hindi Eng Subs", ""),
            ["hi"]
        );
        // The show's own name is not a language tag.
        assert_eq!(
            release_languages("Russian.Doll.S01E02.1080p.WEB", ""),
            Vec::<String>::new()
        );
        assert_eq!(release_languages("Russian Doll", ""), Vec::<String>::new());

        assert_eq!(
            release_codec("Show.S01E02.1080p.x265-NTb").as_deref(),
            Some("hevc")
        );
        assert_eq!(
            release_codec("Show S01E02 1080p H.264").as_deref(),
            Some("avc")
        );
        assert_eq!(
            release_codec("Show S01E02 1080p AV1").as_deref(),
            Some("av1")
        );
        assert_eq!(release_codec("Show S01E02 1080p"), None);
    }
}
