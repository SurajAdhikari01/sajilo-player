//! Finding the playable episodes in a torrent and putting them in watch order.

use std::cmp::Ordering;
use std::sync::LazyLock;

use regex::Regex;

const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "webm", "mov", "ts", "wmv", "mpg", "mpeg", "flv", "ogv",
];

/// Patterns that carry both a season and an episode number, most specific first.
const SEASON_EPISODE_PATTERNS: &[&str] = &[
    r"(?i)(?:^|[^a-z0-9])s(\d{1,2})[ ._-]?e(\d{1,4})",
    r"(?i)(?:^|[^a-z0-9])(\d{1,2})x(\d{2,3})(?:[^a-z0-9]|$)",
    r"(?i)season[ ._-]?(\d{1,2}).{0,20}?(?:episode|ep)[ ._-]?(\d{1,4})",
];

/// Patterns that carry only an episode number; the season comes from the folder.
const EPISODE_ONLY_PATTERNS: &[&str] = &[
    r"(?i)(?:^|[^a-z0-9])(?:episode|ep|e)[ ._-]?(\d{1,4})(?:[^a-z0-9]|$)",
    // Release-group style: "Show Name - 05 [1080p].mkv"
    r"(?i) - (\d{1,4})(?:v\d)?(?:[ ._\[(]|$)",
];

const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "vtt", "ass", "ssa", "sub"];

const SEASON_FOLDER_PATTERN: &str =
    r"(?i)(?:season|series|(?:^|[^a-z0-9])s)[ ._-]?(\d{1,2})(?:[^0-9]|$)";
const SAMPLE_PATTERN: &str = r"(?i)(?:^|[^a-z0-9])sample(?:[^a-z0-9]|$)";

fn compile(patterns: &[&str]) -> Vec<Regex> {
    patterns.iter().filter_map(|p| Regex::new(p).ok()).collect()
}

static SEASON_EPISODE: LazyLock<Vec<Regex>> = LazyLock::new(|| compile(SEASON_EPISODE_PATTERNS));
static EPISODE_ONLY: LazyLock<Vec<Regex>> = LazyLock::new(|| compile(EPISODE_ONLY_PATTERNS));
static SEASON_FOLDER: LazyLock<Vec<Regex>> = LazyLock::new(|| compile(&[SEASON_FOLDER_PATTERN]));
static SAMPLE: LazyLock<Vec<Regex>> = LazyLock::new(|| compile(&[SAMPLE_PATTERN]));

/// Season and episode numbers parsed from a file path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EpisodeNumber {
    /// Season number; 1 when the path does not name one.
    pub season: u32,
    /// Episode number within the season.
    pub episode: u32,
}

/// A playable video file inside a torrent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFile {
    /// Index of the file within the torrent, as librqbit numbers it.
    pub file_id: usize,
    /// Path of the file relative to the torrent root, with `/` separators.
    pub path: String,
    /// Size in bytes.
    pub len: u64,
    /// Parsed episode number, when the name contains one.
    pub number: Option<EpisodeNumber>,
}

impl VideoFile {
    /// The file name without its folders.
    #[must_use]
    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// A short label such as `S01E02`, or the file name when there is no number.
    #[must_use]
    pub fn label(&self) -> String {
        self.number.map_or_else(
            || self.file_name().to_owned(),
            |n| format!("S{:02}E{:02}", n.season, n.episode),
        )
    }
}

fn capture_u32(re: &Regex, text: &str, group: usize) -> Option<u32> {
    re.captures(text)?.get(group)?.as_str().parse().ok()
}

/// Parses a season and episode number out of a path such as
/// `Show/Season 2/Show.S02E05.1080p.mkv`.
#[must_use]
pub fn parse_episode_number(path: &str) -> Option<EpisodeNumber> {
    let (folder, file_name) = path.rsplit_once('/').unwrap_or(("", path));

    for re in SEASON_EPISODE.iter() {
        if let (Some(season), Some(episode)) =
            (capture_u32(re, file_name, 1), capture_u32(re, file_name, 2))
        {
            return Some(EpisodeNumber { season, episode });
        }
    }

    let episode = EPISODE_ONLY
        .iter()
        .find_map(|re| capture_u32(re, file_name, 1))?;
    let season = SEASON_FOLDER
        .iter()
        .find_map(|re| capture_u32(re, folder, 1))
        .unwrap_or(1);
    Some(EpisodeNumber { season, episode })
}

/// Whether a path names a video file worth playing (not a sample clip). The
/// first volume of a RAR set counts: the stream server joins stored sets.
#[must_use]
pub fn is_playable_video(path: &str) -> bool {
    let has_video_extension = path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| VIDEO_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(ext)))
        || crate::rar::is_first_volume(path);
    let file_name = path.rsplit('/').next().unwrap_or(path);
    has_video_extension && !SAMPLE.iter().any(|re| re.is_match(file_name))
}

/// Compares strings so that embedded numbers sort by value: `ep2` before `ep10`.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().peekable();
    let mut b = b.chars().peekable();
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take_number = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut digits = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        digits.push(c);
                    }
                    digits
                };
                let (na, nb) = (take_number(&mut a), take_number(&mut b));
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let order = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// Picks the playable videos out of a torrent's file list and orders them for watching.
///
/// Numbered episodes come first in season/episode order; unnumbered videos follow in
/// natural file-name order.
///
/// Copies of the same video in several formats (as Internet Archive items ship them,
/// e.g. `film.mpeg`, `film.mp4`, `film_512kb.mp4`) are collapsed to the largest one.
#[must_use]
pub fn order_episodes(files: impl IntoIterator<Item = (usize, String, u64)>) -> Vec<VideoFile> {
    let mut best: std::collections::HashMap<String, VideoFile> = std::collections::HashMap::new();
    for (file_id, path, len) in files
        .into_iter()
        .filter(|(_, path, _)| is_playable_video(path))
    {
        let video = VideoFile {
            file_id,
            number: parse_episode_number(&path),
            path,
            len,
        };
        let key = same_video_key(&video.path);
        if best.get(&key).is_none_or(|kept| video.len > kept.len) {
            best.insert(key, video);
        }
    }
    let mut videos: Vec<VideoFile> = best.into_values().collect();
    videos.sort_by(|a, b| match (a.number, b.number) {
        (Some(x), Some(y)) => x.cmp(&y).then_with(|| natural_cmp(&a.path, &b.path)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => natural_cmp(&a.path, &b.path),
    });
    videos
}

/// A subtitle file shipped inside the torrent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleFile {
    /// Index of the file within the torrent.
    pub file_id: usize,
    /// Path relative to the torrent root, with `/` separators.
    pub path: String,
}

/// Whether a path names a subtitle file.
#[must_use]
pub fn is_subtitle(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        SUBTITLE_EXTENSIONS
            .iter()
            .any(|s| s.eq_ignore_ascii_case(ext))
    })
}

/// Lowercase letters and digits only, so `Show - First (1080p)` matches `Show-First1080p`.
fn squash(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Assigns each subtitle file in the torrent to the video it belongs to: the one whose
/// name its own name (or folder) starts with, or the only video when there is just one.
#[must_use]
pub fn match_subtitles(
    videos: &[VideoFile],
    files: &[(usize, String, u64)],
) -> std::collections::HashMap<usize, Vec<SubtitleFile>> {
    let mut matched: std::collections::HashMap<usize, Vec<SubtitleFile>> =
        std::collections::HashMap::new();
    let keys: Vec<(usize, String)> = videos
        .iter()
        .map(|v| (v.file_id, squash(stem(&v.path))))
        .collect();
    for (file_id, path, _) in files.iter().filter(|(_, path, _)| is_subtitle(path)) {
        let squashed_path = squash(path);
        let squashed_name = squash(stem(path));
        let owner = keys
            .iter()
            .filter(|(_, key)| {
                !key.is_empty()
                    && (squashed_name.starts_with(key.as_str())
                        || squashed_path.contains(key.as_str()))
            })
            .max_by_key(|(_, key)| key.len())
            .map(|(id, _)| *id)
            .or_else(|| (videos.len() == 1).then(|| videos[0].file_id));
        if let Some(owner) = owner {
            matched.entry(owner).or_default().push(SubtitleFile {
                file_id: *file_id,
                path: path.clone(),
            });
        }
    }
    matched
}

/// Path without extension and without derivative suffixes like `_512kb`, lowercased.
fn same_video_key(path: &str) -> String {
    let stem = path
        .rsplit_once('.')
        .map_or(path, |(stem, _)| stem)
        .to_ascii_lowercase();
    ["_512kb", "_edit", ".ia", "_ia", ".h264", "_h264"]
        .iter()
        .fold(stem, |stem, suffix| {
            stem.strip_suffix(suffix)
                .map_or_else(|| stem.clone(), str::to_owned)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_subtitles_to_videos() {
        let files = vec![
            (0, "Show/Show.S01E01.mkv".to_owned(), 100),
            (1, "Show/Show.S01E02.mkv".to_owned(), 100),
            (2, "Show/Show.S01E01.en.srt".to_owned(), 1),
            (3, "Show/Subs/Show.S01E02/2_English.srt".to_owned(), 1),
            (4, "Show/readme.txt".to_owned(), 1),
        ];
        let videos = order_episodes(files.clone());
        let subs = match_subtitles(&videos, &files);
        assert_eq!(
            subs[&0].iter().map(|s| s.file_id).collect::<Vec<_>>(),
            vec![2]
        );
        assert_eq!(
            subs[&1].iter().map(|s| s.file_id).collect::<Vec<_>>(),
            vec![3]
        );
    }

    #[test]
    fn single_video_takes_all_subtitles() {
        let files = vec![
            (0, "Film/Film - First Cycle (1080p).mp4".to_owned(), 100),
            (1, "Film/FilmFirstCycle1080p.en.srt".to_owned(), 1),
            (2, "Film/other.fr.srt".to_owned(), 1),
        ];
        let videos = order_episodes(files.clone());
        assert_eq!(match_subtitles(&videos, &files)[&0].len(), 2);
    }

    #[test]
    fn collapses_format_copies_to_the_largest() {
        let files = vec![
            (0, "film/Film.mpeg".to_owned(), 900),
            (1, "film/Film.mp4".to_owned(), 400),
            (2, "film/Film_512kb.mp4".to_owned(), 100),
            (3, "film/Film.ogv".to_owned(), 200),
            (4, "film/Other.mp4".to_owned(), 50),
        ];
        let ids: Vec<usize> = order_episodes(files).iter().map(|v| v.file_id).collect();
        assert_eq!(ids, vec![0, 4]);
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "compared against parsed numbers, which are optional"
    )]
    fn num(season: u32, episode: u32) -> Option<EpisodeNumber> {
        Some(EpisodeNumber { season, episode })
    }

    #[test]
    fn all_patterns_compile() {
        assert_eq!(SEASON_EPISODE.len(), SEASON_EPISODE_PATTERNS.len());
        assert_eq!(EPISODE_ONLY.len(), EPISODE_ONLY_PATTERNS.len());
        assert_eq!(SEASON_FOLDER.len(), 1);
        assert_eq!(SAMPLE.len(), 1);
    }

    #[test]
    fn parses_common_naming_styles() {
        assert_eq!(
            parse_episode_number("Show.S01E02.1080p.WEB.x264.mkv"),
            num(1, 2)
        );
        assert_eq!(parse_episode_number("show s3e10 final.mp4"), num(3, 10));
        assert_eq!(parse_episode_number("Show - 2x05 - Title.avi"), num(2, 5));
        assert_eq!(
            parse_episode_number("Show Season 4 Episode 7.mkv"),
            num(4, 7)
        );
        assert_eq!(
            parse_episode_number("Show/Season 2/Episode 03.mkv"),
            num(2, 3)
        );
        assert_eq!(
            parse_episode_number("[Group] Show - 05 [1080p].mkv"),
            num(1, 5)
        );
        assert_eq!(parse_episode_number("Show/S03/E04.mkv"), num(3, 4));
    }

    #[test]
    fn ignores_codec_and_resolution_numbers() {
        assert_eq!(parse_episode_number("Movie.2019.1080p.x264.mkv"), None);
        assert_eq!(parse_episode_number("Movie.2160p.HEVC.mkv"), None);
    }

    #[test]
    fn filters_out_samples_and_non_video() {
        assert!(is_playable_video("Show/Show.S01E01.MKV"));
        assert!(!is_playable_video("Show/Sample/show.sample.mkv"));
        assert!(!is_playable_video("Show/Show.S01E01.srt"));
        assert!(!is_playable_video("Show/info.nfo"));
        assert!(is_playable_video("Show.S01E01-GRP/show.s01e01-grp.rar"));
        assert!(!is_playable_video("Show.S01E01-GRP/show.s01e01-grp.r00"));
    }

    #[test]
    fn natural_order_compares_numbers_by_value() {
        assert_eq!(natural_cmp("ep2.mkv", "ep10.mkv"), Ordering::Less);
        assert_eq!(natural_cmp("Ep02", "ep2"), Ordering::Equal);
    }

    #[test]
    fn orders_episodes_across_seasons() {
        let files = vec![
            (0, "Show/S02E01.mkv".to_owned(), 10),
            (1, "Show/S01E10.mkv".to_owned(), 10),
            (2, "Show/S01E02.mkv".to_owned(), 10),
            (3, "Show/readme.txt".to_owned(), 1),
            (4, "Show/Extras/Behind the scenes.mkv".to_owned(), 10),
        ];
        let ids: Vec<usize> = order_episodes(files).iter().map(|v| v.file_id).collect();
        assert_eq!(ids, vec![2, 1, 0, 4]);
    }

    #[test]
    fn label_uses_number_or_file_name() {
        let numbered = VideoFile {
            file_id: 0,
            path: "a/S01E02.mkv".into(),
            len: 0,
            number: num(1, 2),
        };
        let plain = VideoFile {
            file_id: 0,
            path: "a/Movie.mkv".into(),
            len: 0,
            number: None,
        };
        assert_eq!(numbered.label(), "S01E02");
        assert_eq!(plain.label(), "Movie.mkv");
    }

    proptest::proptest! {
        #[test]
        fn sxxeyy_round_trips(season in 1u32..60, episode in 1u32..500) {
            let path = format!("Show.S{season:02}E{episode:02}.720p.mkv");
            proptest::prop_assert_eq!(parse_episode_number(&path), num(season, episode));
        }
    }
}
