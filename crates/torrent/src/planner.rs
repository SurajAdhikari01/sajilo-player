//! Deciding which episodes to download ahead and which watched ones to delete.
//!
//! This is the "smart" part of the player, kept free of I/O so it is easy to test:
//! give it the episodes in watch order and what is playing, and it says which
//! files should be downloading and which can be removed from disk.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// What the planner needs to know about one episode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EpisodeState {
    /// Index of the file within the torrent.
    pub file_id: usize,
    /// The viewer finished it (or marked it watched).
    pub watched: bool,
    /// Its file was already removed from disk.
    pub deleted: bool,
}

/// How far ahead to download and whether to clean up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// Number of unwatched episodes to download after the current one.
    pub lookahead: usize,
    /// Remove an episode's file once it has been watched.
    pub delete_watched: bool,
}

/// The outcome of planning: file ids to download and file ids to delete.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Files that should be selected for download, the current episode included.
    pub download: BTreeSet<usize>,
    /// Watched files that can be removed from disk now.
    pub delete: BTreeSet<usize>,
}

/// Plans downloads and deletions for one show.
///
/// `episodes` must be in watch order. The anchor is the episode playing now, or the
/// first unwatched one when nothing is playing, so the next episode is always ready.
/// The anchor plus the next `lookahead` unwatched episodes are downloaded. With
/// `delete_watched`, every watched episode that is not playing and still on disk is
/// deleted.
#[must_use]
pub fn plan(episodes: &[EpisodeState], playing: Option<usize>, policy: Policy) -> Plan {
    let anchor = playing
        .and_then(|id| episodes.iter().position(|e| e.file_id == id))
        .or_else(|| episodes.iter().position(|e| !e.watched));

    let mut download = BTreeSet::new();
    if let Some(anchor) = anchor {
        download.insert(episodes[anchor].file_id);
        download.extend(
            episodes[anchor + 1..]
                .iter()
                .filter(|e| !e.watched)
                .take(policy.lookahead)
                .map(|e| e.file_id),
        );
    }

    let delete = if policy.delete_watched {
        episodes
            .iter()
            .filter(|e| {
                e.watched
                    && !e.deleted
                    && Some(e.file_id) != playing
                    && !download.contains(&e.file_id)
            })
            .map(|e| e.file_id)
            .collect()
    } else {
        BTreeSet::new()
    };

    Plan { download, delete }
}

/// One download, as the cache cleanup sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cached<'a> {
    /// Download id.
    pub id: &'a str,
    /// Bytes it takes on disk.
    pub bytes: u64,
    /// When it was last added or played (Unix seconds).
    pub last_used_at: u64,
    /// Never removed: kept by the viewer, playing, or still loading.
    pub pinned: bool,
}

/// Which downloads to delete so everything fits in `limit` bytes.
///
/// The least recently used go first, never a pinned one. Empty when it already fits, and it
/// may still not fit when the pinned downloads alone are over the limit.
#[must_use]
pub fn evict<'a>(downloads: &[Cached<'a>], limit: u64) -> Vec<&'a str> {
    let mut total: u64 = downloads.iter().map(|d| d.bytes).sum();
    let mut candidates: Vec<&Cached<'a>> = downloads
        .iter()
        .filter(|d| !d.pinned && d.bytes > 0)
        .collect();
    candidates.sort_by_key(|d| (d.last_used_at, d.id));
    let mut gone = Vec::new();
    for d in candidates {
        if total <= limit {
            break;
        }
        total = total.saturating_sub(d.bytes);
        gone.push(d.id);
    }
    gone
}

/// The release a viewer is bingeing one episode at a time, to fetch the same
/// release of the episodes after it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Binge {
    /// The add-on's `bingeGroup`, when it gave one.
    pub group: Option<String>,
    /// Who made the release (`NTb`, `SubsPlease`).
    pub release_group: Option<String>,
    /// Its resolution (`1080p`).
    pub quality: Option<String>,
}

impl Binge {
    /// Whether there is anything to match the next episode by.
    #[must_use]
    pub const fn is_usable(&self) -> bool {
        self.group.is_some() || self.release_group.is_some()
    }
}

/// A stream found for a later episode, as [`pick_binge`] sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer<'a> {
    /// The add-on's `bingeGroup`.
    pub binge_group: Option<&'a str>,
    /// Who made the release.
    pub release_group: Option<&'a str>,
    /// Its resolution.
    pub quality: Option<&'a str>,
}

/// Which of `offers` (best first) continues `binge`.
///
/// The first with the same `bingeGroup` wins, else the first from the same release
/// group at the same resolution. `None` rather than a guess, so a different release
/// is never fetched unasked.
#[must_use]
pub fn pick_binge(binge: &Binge, offers: &[Offer<'_>]) -> Option<usize> {
    if let Some(group) = binge.group.as_deref()
        && let Some(found) = offers.iter().position(|o| o.binge_group == Some(group))
    {
        return Some(found);
    }
    let release_group = binge.release_group.as_deref()?;
    offers.iter().position(|o| {
        o.release_group
            .is_some_and(|g| g.eq_ignore_ascii_case(release_group))
            && o.quality == binge.quality.as_deref()
    })
}

/// The episodes to fetch next while `current` plays: the next `lookahead` unwatched
/// ones in watch `order`, less those already `held` (downloaded or on their way).
#[must_use]
pub fn binge_next(
    order: &[String],
    current: &str,
    watched: &BTreeSet<String>,
    held: &BTreeSet<String>,
    lookahead: usize,
) -> Vec<String> {
    let Some(at) = order.iter().position(|k| k == current) else {
        return Vec::new();
    };
    order[at + 1..]
        .iter()
        .filter(|k| !watched.contains(*k))
        .take(lookahead)
        .filter(|k| !held.contains(*k))
        .cloned()
        .collect()
}

/// One episode of a followed series, as [`to_grab`] sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Airing<'a> {
    /// Video key (`1:2`).
    pub key: &'a str,
    /// The day it aired or airs (see [`crate::calendar`]), when known.
    pub aired: Option<i64>,
    /// The viewer watched it.
    pub watched: bool,
    /// Downloaded, on its way, or tried lately.
    pub held: bool,
}

/// The episodes of a followed series to fetch by themselves.
///
/// Given in air order, they are those aired since the viewer followed it
/// (`followed_on`, a day), and the next `ahead` unwatched after the last one
/// watched, once aired. Never the rest of a back catalog, and never what is
/// already `held`.
#[must_use]
pub fn to_grab(episodes: &[Airing<'_>], today: i64, followed_on: i64, ahead: usize) -> Vec<String> {
    let aired_since =
        |e: &Airing<'_>, since: i64| e.aired.is_some_and(|d| d <= today && d >= since);
    let mut wanted: BTreeSet<usize> = episodes
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.watched && aired_since(e, followed_on))
        .map(|(i, _)| i)
        .collect();
    if let Some(last) = episodes.iter().rposition(|e| e.watched) {
        wanted.extend(
            episodes
                .iter()
                .enumerate()
                .skip(last + 1)
                .filter(|(_, e)| !e.watched)
                .take(ahead)
                .filter(|(_, e)| aired_since(e, i64::MIN))
                .map(|(i, _)| i),
        );
    }
    wanted
        .into_iter()
        .filter_map(|i| episodes.get(i))
        .filter(|e| !e.held)
        .map(|e| e.key.to_owned())
        .collect()
}

/// The id of the built-in profile, used when a title has none of its own.
pub const DEFAULT_PROFILE: &str = "default";

/// Which releases to accept for a title, and how to order them.
///
/// The built-in profile accepts everything and orders by resolution, which is how
/// streams were always ranked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityProfile {
    /// Stable id; titles refer to it.
    pub id: String,
    /// Name shown in Settings and on title pages.
    pub name: String,
    /// Resolutions best first: `2160p`, `1080p`, `720p`, `480p`.
    pub resolutions: Vec<String>,
    /// Accept a release whose resolution isn't listed or isn't known, after the
    /// listed ones.
    pub allow_other_resolutions: bool,
    /// Smallest file to accept, in MB; 0 for no limit.
    pub min_size_mb: u64,
    /// Largest file to accept, in MB; 0 for no limit.
    pub max_size_mb: u64,
    /// Fewest seeders to accept; a release whose seeders aren't known passes.
    pub min_seeders: u32,
    /// Words that reject a release, comma separated (`CAM, TS, HDCAM`).
    pub reject_words: String,
    /// Words that put a release first among those of the same resolution, comma
    /// separated: codecs, HDR, release groups (`x265, HDR, NTb`).
    pub prefer_words: String,
}

impl Default for QualityProfile {
    fn default() -> Self {
        Self {
            id: DEFAULT_PROFILE.to_owned(),
            name: "Default".to_owned(),
            resolutions: ["2160p", "1080p", "720p", "480p"]
                .map(str::to_owned)
                .to_vec(),
            allow_other_resolutions: true,
            min_size_mb: 0,
            max_size_mb: 0,
            min_seeders: 0,
            reject_words: String::new(),
            prefer_words: String::new(),
        }
    }
}

impl QualityProfile {
    /// Built-in "Balanced 1080p" preset.
    #[must_use]
    pub fn balanced_1080p() -> Self {
        Self {
            id: "balanced-1080p".to_owned(),
            name: "Balanced 1080p".to_owned(),
            resolutions: ["1080p", "720p", "2160p"].map(str::to_owned).to_vec(),
            max_size_mb: 8_000,
            reject_words: "CAM, TS, HDCAM".to_owned(),
            ..Self::default()
        }
    }

    /// Built-in "Best 4K HDR" preset.
    #[must_use]
    pub fn best_4k_hdr() -> Self {
        Self {
            id: "best-4k-hdr".to_owned(),
            name: "Best 4K HDR".to_owned(),
            resolutions: ["2160p", "1080p", "720p"].map(str::to_owned).to_vec(),
            prefer_words: "HDR, DV, Atmos, x265".to_owned(),
            reject_words: "CAM, TS, HDCAM".to_owned(),
            ..Self::default()
        }
    }

    /// Built-in "Data Saver 720p" preset.
    #[must_use]
    pub fn data_saver_720p() -> Self {
        Self {
            id: "data-saver-720p".to_owned(),
            name: "Data Saver 720p".to_owned(),
            resolutions: ["720p", "480p", "1080p"].map(str::to_owned).to_vec(),
            max_size_mb: 2_500,
            reject_words: "CAM, TS, HDCAM, REMUX".to_owned(),
            ..Self::default()
        }
    }

    /// The three built-in plain-English presets.
    #[must_use]
    pub fn presets() -> [Self; 3] {
        [
            Self::balanced_1080p(),
            Self::best_4k_hdr(),
            Self::data_saver_720p(),
        ]
    }
}

/// How long a title marked for offline playback stays protected from cache eviction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineExpiry {
    /// Keep offline for `N` days from now.
    Days(u32),
    /// Keep offline until the user removes it manually.
    Forever,
}

impl OfflineExpiry {
    /// Computes the Unix timestamp (seconds) when protection expires, or `None` for forever.
    #[must_use]
    pub const fn until_secs(self, now_secs: u64) -> Option<u64> {
        match self {
            Self::Days(days) => Some(now_secs.saturating_add(days as u64 * 86_400)),
            Self::Forever => None,
        }
    }
}

/// Whether a title's offline protection is still active at `now_secs`.
#[must_use]
pub const fn is_offline_pinned(
    keep_downloaded: bool,
    offline_until: Option<u64>,
    now_secs: u64,
) -> bool {
    if !keep_downloaded {
        return false;
    }
    match offline_until {
        Some(until) => now_secs < until,
        None => true,
    }
}

/// What a profile looks at in one release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Release<'a> {
    /// Release or stream name.
    pub name: &'a str,
    /// Normalised resolution (`1080p`), when the name says.
    pub quality: Option<&'a str>,
    /// Size in bytes, when known.
    pub size: Option<u64>,
    /// Seeders, when known.
    pub seeders: Option<u32>,
    /// A whole season: its size is the season's, so size limits don't apply.
    pub season_pack: bool,
}

/// How well an accepted release suits a profile; greater is better.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Score {
    /// Higher for resolutions earlier in the profile's list; 0 when unlisted.
    pub resolution: usize,
    /// How many preferred words the name holds.
    pub preferred: usize,
}

impl QualityProfile {
    /// Accepts `release` with its score, or rejects it with a reason for the viewer.
    ///
    /// # Errors
    /// The reason, when the profile rejects it.
    pub fn assess(&self, release: &Release<'_>) -> Result<Score, String> {
        let listed = release.quality.and_then(|q| {
            self.resolutions
                .iter()
                .position(|r| r.eq_ignore_ascii_case(q))
        });
        if listed.is_none() && !self.allow_other_resolutions {
            return Err(release.quality.map_or_else(
                || "Resolution unknown".to_owned(),
                |q| format!("{q} isn't in the profile"),
            ));
        }
        let tokens = words(release.name);
        if let Some(word) = word_list(&self.reject_words).find(|w| contains_words(&tokens, w)) {
            return Err(format!("Name has “{word}”"));
        }
        if let (Some(size), false) = (release.size, release.season_pack) {
            const MB: u64 = 1024 * 1024;
            if self.min_size_mb > 0 && size < self.min_size_mb * MB {
                return Err(format!("Smaller than {} MB", self.min_size_mb));
            }
            if self.max_size_mb > 0 && size > self.max_size_mb * MB {
                return Err(format!("Larger than {} MB", self.max_size_mb));
            }
        }
        if let Some(seeders) = release.seeders
            && seeders < self.min_seeders
        {
            return Err(format!(
                "{seeders} seeders, fewer than {}",
                self.min_seeders
            ));
        }
        Ok(Score {
            resolution: listed.map_or(0, |i| self.resolutions.len() - i),
            preferred: word_list(&self.prefer_words)
                .filter(|w| contains_words(&tokens, w))
                .count(),
        })
    }
}

/// The non-empty entries of a comma-separated list.
fn word_list(list: &str) -> impl Iterator<Item = &str> {
    list.split(',').map(str::trim).filter(|w| !w.is_empty())
}

/// A name's words, lowercased: runs of letters and digits.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// `name` holds the words of `phrase` next to each other (`WEB-DL` matches
/// `Show.WEB.DL.mkv`), whole words only, so `TS` doesn't match `Tsunami`.
fn contains_words(name: &[String], phrase: &str) -> bool {
    let phrase = words(phrase);
    !phrase.is_empty() && name.windows(phrase.len()).any(|w| w == phrase.as_slice())
}

/// How long a stream may go without its torrent's file list before it fails over.
pub const METADATA_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// How long a stream's video may go without a new byte before it fails over,
/// whether or not any peer is connected.
pub const STALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// What is known about a stream that was just started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamWatch {
    /// Time since the stream was chosen.
    pub since_start: std::time::Duration,
    /// The torrent's file list is known (it loaded).
    pub has_metadata: bool,
    /// Time since the video last gained a byte (or since it loaded).
    pub idle_for: std::time::Duration,
    /// The whole video is on disk.
    pub complete: bool,
    /// The viewer is still picking which file is the episode.
    pub waiting_on_viewer: bool,
}

/// Why a stream is given up on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stall {
    /// The torrent's file list never arrived.
    NoMetadata,
    /// The video stopped downloading (or never started).
    NoData,
}

impl Stall {
    /// Why, for the viewer.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::NoMetadata => "no peers sent its file list in 45 s",
            Self::NoData => "nothing downloaded for 60 s",
        }
    }
}

/// Maximum number of ranked candidates raced in parallel on click-to-play.
pub const MAX_RACE_CANDIDATES: usize = 3;

/// Seconds allowed for Phase 1 tracker/DHT handshake before dropping 0-peer candidates.
pub const RACE_HANDSHAKE_SECS: f32 = 2.0;

/// Maximum surviving candidates promoted into Phase 2 header/buffer race.
pub const RACE_MAX_SURVIVORS: usize = 2;

/// Speed multiplier over estimated bitrate required to win the startup race.
pub const RACE_SPEED_FACTOR: f64 = 1.3;

/// Seconds with 0 peers during startup before silent failover.
pub const STARTUP_ZERO_PEERS_SECS: f32 = 5.0;

/// Seconds below `STARTUP_SLOW_FACTOR * bitrate` before frame 1 triggers failover.
pub const STARTUP_SLOW_SECS: f32 = 6.0;

/// Minimum fraction of estimated bitrate before frame 1.
pub const STARTUP_SLOW_FACTOR: f64 = 0.8;

/// Mid-playback stall duration (seconds) before silent failover.
pub const MID_PLAYBACK_STALL_SECS: f32 = 6.0;

/// Estimates stream bitrate in bytes/sec from file size and optional duration.
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "byte rate estimate")]
pub fn estimated_bitrate_bps(file_size: u64, duration_secs: Option<f64>) -> f64 {
    if file_size == 0 {
        return 350_000.0;
    }
    let secs = duration_secs.filter(|d| *d >= 60.0).unwrap_or(2700.0);
    (file_size as f64 / secs).max(125_000.0)
}

/// Computes `(head_bytes, tail_bytes)` (~2% head, ~1% tail) for container header priming.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "byte range sizes"
)]
pub fn head_tail_bytes(file_size: u64) -> (u64, u64) {
    if file_size == 0 {
        return (0, 0);
    }
    let head = ((file_size as f64) * 0.02).round() as u64;
    let tail = ((file_size as f64) * 0.01).round() as u64;
    let head = head.clamp(512 * 1024, 16 * 1024 * 1024).min(file_size);
    let tail = tail
        .clamp(256 * 1024, 8 * 1024 * 1024)
        .min(file_size.saturating_sub(head));
    (head, tail)
}

/// Number of top ranked candidates to race (at most `MAX_RACE_CANDIDATES`).
#[must_use]
pub fn race_candidate_count(available: usize) -> usize {
    available.min(MAX_RACE_CANDIDATES)
}

/// Whether a racing candidate satisfies the winner criteria.
#[must_use]
pub fn is_race_winner(
    headers_ready: bool,
    buffer_ready: bool,
    speed_bps: f64,
    est_bitrate_bps: f64,
) -> bool {
    headers_ready && buffer_ready && speed_bps > est_bitrate_bps * RACE_SPEED_FACTOR
}

/// Whether a stream has stalled for good and should fail over to the next one.
#[must_use]
pub fn stalled(watch: &StreamWatch) -> Option<Stall> {
    if watch.complete || watch.waiting_on_viewer {
        return None;
    }
    if !watch.has_metadata {
        return (watch.since_start >= METADATA_TIMEOUT).then_some(Stall::NoMetadata);
    }
    (watch.idle_for >= STALL_TIMEOUT).then_some(Stall::NoData)
}

#[cfg(test)]
mod tests {
    fn release(name: &str) -> Release<'_> {
        Release {
            name,
            quality: ["2160p", "1080p", "720p", "480p"]
                .into_iter()
                .find(|q| name.contains(q)),
            size: None,
            seeders: None,
            season_pack: false,
        }
    }

    #[test]
    fn the_default_profile_accepts_everything_by_resolution() {
        let profile = QualityProfile::default();
        let score = |name| profile.assess(&release(name)).map(|s| s.resolution);
        assert_eq!(score("Show.S01E01.2160p.WEB"), Ok(4));
        assert_eq!(score("Show.S01E01.1080p.WEB"), Ok(3));
        assert_eq!(score("Show.S01E01.480p"), Ok(1));
        assert_eq!(score("Show.S01E01.HDCAM"), Ok(0));
    }

    #[test]
    fn profiles_reject_by_resolution_words_size_and_seeders() {
        let profile = QualityProfile {
            resolutions: vec!["1080p".into(), "720p".into()],
            allow_other_resolutions: false,
            min_size_mb: 100,
            max_size_mb: 4000,
            min_seeders: 5,
            reject_words: "CAM, TS, web-dl".into(),
            ..QualityProfile::default()
        };
        let check = |name, size: Option<u64>, seeders: Option<u32>| {
            profile.assess(&Release {
                size,
                seeders,
                ..release(name)
            })
        };
        assert!(
            check("Film.2024.2160p.WEB", None, None).is_err(),
            "unlisted"
        );
        assert!(check("Film.2024.WEB", None, None).is_err(), "unknown");
        assert_eq!(
            check("Film.2024.1080p.TS", None, None),
            Err("Name has “TS”".to_owned())
        );
        assert!(
            check("Film.2024.1080p.WEB-DL", None, None).is_err(),
            "two words"
        );
        assert!(
            check("Tsunami.2024.1080p.WEB", None, None).is_ok(),
            "whole words"
        );
        let mb = 1024 * 1024;
        assert!(check("Film.1080p", Some(50 * mb), None).is_err());
        assert!(check("Film.1080p", Some(5000 * mb), None).is_err());
        assert!(check("Film.1080p", Some(2000 * mb), Some(4)).is_err());
        assert_eq!(
            check("Film.720p", Some(2000 * mb), Some(5)),
            Ok(Score {
                resolution: 1,
                preferred: 0
            })
        );
        let pack = profile.assess(&Release {
            size: Some(40_000 * mb),
            season_pack: true,
            ..release("Show.S01.1080p")
        });
        assert!(pack.is_ok(), "a pack's size is the whole season's");
    }

    #[test]
    fn preferred_words_lift_a_release() {
        let profile = QualityProfile {
            prefer_words: "x265, HDR, NTb".into(),
            ..QualityProfile::default()
        };
        let score = |name| profile.assess(&release(name));
        assert!(score("Show.S01E01.1080p.HDR.x265-NTb") > score("Show.S01E01.1080p.x264"));
        assert!(score("Show.S01E01.2160p.x264") > score("Show.S01E01.1080p.HDR.x265-NTb"));
    }

    fn offer<'a>(
        binge_group: Option<&'a str>,
        release_group: Option<&'a str>,
        quality: Option<&'a str>,
    ) -> Offer<'a> {
        Offer {
            binge_group,
            release_group,
            quality,
        }
    }

    #[test]
    fn grabs_new_episodes_and_the_next_few_only() {
        let today = 100;
        let keys = ["1:1", "1:2", "1:3", "1:4", "1:5", "2:1", "2:2", "2:3"];
        let aired = [10, 17, 24, 31, 38, 95, 102, 109];
        let episodes = |watched: usize, held: &[&str]| -> Vec<Airing<'static>> {
            keys.iter()
                .zip(aired)
                .enumerate()
                .map(|(i, (key, day))| Airing {
                    key,
                    aired: Some(day),
                    watched: i < watched,
                    held: held.contains(key),
                })
                .collect()
        };
        // Followed on day 90, nothing watched: only the episode aired since.
        assert_eq!(to_grab(&episodes(0, &[]), today, 90, 2), ["2:1"]);
        // Two watched: the next two as well, but not the whole back catalog.
        assert_eq!(
            to_grab(&episodes(2, &[]), today, 90, 2),
            ["1:3", "1:4", "2:1"]
        );
        // Already held, or not aired yet: skipped.
        assert_eq!(
            to_grab(&episodes(2, &["1:3"]), today, 90, 2),
            ["1:4", "2:1"]
        );
        assert_eq!(to_grab(&episodes(5, &[]), today, 0, 3), ["2:1"]);
        assert_eq!(
            to_grab(&episodes(6, &[]), today, 90, 3),
            Vec::<String>::new()
        );
        // Unknown air dates are never grabbed.
        let mut unknown = episodes(2, &[]);
        unknown[2].aired = None;
        assert_eq!(to_grab(&unknown, today, 90, 1), ["2:1"]);
    }

    #[test]
    fn continues_a_binge_with_the_same_release() {
        let binge = Binge {
            group: Some("torrentio|1080p|NTb".into()),
            release_group: Some("NTb".into()),
            quality: Some("1080p".into()),
        };
        let offers = [
            offer(None, Some("ETHEL"), Some("1080p")),
            offer(None, Some("ntb"), Some("720p")),
            offer(None, Some("NTb"), Some("1080p")),
            offer(Some("torrentio|1080p|NTb"), Some("NTb"), Some("1080p")),
        ];
        // The add-on's group wins over a name match.
        assert_eq!(pick_binge(&binge, &offers), Some(3));
        // Without it, the same group at the same resolution, case aside.
        assert_eq!(pick_binge(&binge, &offers[..3]), Some(2));
        // Nothing alike: no guess.
        assert_eq!(pick_binge(&binge, &offers[..2]), None);
        let unnamed = Binge {
            quality: Some("1080p".into()),
            ..Binge::default()
        };
        assert!(!unnamed.is_usable());
        assert_eq!(pick_binge(&unnamed, &offers), None);
    }

    #[test]
    fn fetches_the_next_unwatched_episodes_not_already_held() {
        let order: Vec<String> = ["1:1", "1:2", "1:3", "1:4", "1:5", "2:1"]
            .map(str::to_owned)
            .into();
        let set = |keys: &[&str]| {
            keys.iter()
                .map(|k| (*k).to_owned())
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            binge_next(&order, "1:1", &set(&[]), &set(&[]), 2),
            ["1:2", "1:3"]
        );
        // Watched ones are skipped; held ones count toward the look-ahead.
        assert_eq!(
            binge_next(&order, "1:1", &set(&["1:2"]), &set(&["1:3"]), 2),
            ["1:4"]
        );
        // Across the season break, and nothing past the end.
        assert_eq!(binge_next(&order, "1:5", &set(&[]), &set(&[]), 3), ["2:1"]);
        assert_eq!(
            binge_next(&order, "9:9", &set(&[]), &set(&[]), 3),
            Vec::<String>::new()
        );
        assert_eq!(
            binge_next(&order, "1:1", &set(&[]), &set(&[]), 0),
            Vec::<String>::new()
        );
    }

    use super::*;

    const POLICY: Policy = Policy {
        lookahead: 2,
        delete_watched: true,
    };

    fn show(watched: &[usize], count: usize) -> Vec<EpisodeState> {
        (0..count)
            .map(|file_id| EpisodeState {
                file_id,
                watched: watched.contains(&file_id),
                deleted: false,
            })
            .collect()
    }

    fn set(ids: &[usize]) -> BTreeSet<usize> {
        ids.iter().copied().collect()
    }

    #[test]
    fn fresh_show_prefetches_from_the_first_episode() {
        let p = plan(&show(&[], 10), None, POLICY);
        assert_eq!(p.download, set(&[0, 1, 2]));
        assert!(p.delete.is_empty());
    }

    #[test]
    fn watching_episode_one_downloads_ahead() {
        let p = plan(&show(&[], 10), Some(0), POLICY);
        assert_eq!(p.download, set(&[0, 1, 2]));
    }

    #[test]
    fn finished_episodes_are_deleted_and_window_moves_on() {
        let p = plan(&show(&[0, 1], 10), Some(2), POLICY);
        assert_eq!(p.download, set(&[2, 3, 4]));
        assert_eq!(p.delete, set(&[0, 1]));
    }

    #[test]
    fn rewatching_keeps_the_playing_episode_even_if_watched() {
        let p = plan(&show(&[0, 1, 2], 10), Some(1), POLICY);
        assert_eq!(p.download, set(&[1, 3, 4]));
        assert_eq!(p.delete, set(&[0, 2]));
    }

    #[test]
    fn lookahead_skips_episodes_already_watched() {
        let p = plan(&show(&[3], 10), Some(2), POLICY);
        assert_eq!(p.download, set(&[2, 4, 5]));
    }

    #[test]
    fn nothing_to_do_when_everything_is_watched() {
        let p = plan(&show(&[0, 1, 2], 3), None, POLICY);
        assert!(p.download.is_empty());
        assert_eq!(p.delete, set(&[0, 1, 2]));
    }

    #[test]
    fn already_deleted_files_are_not_deleted_twice() {
        let mut eps = show(&[0, 1], 5);
        eps[0].deleted = true;
        let p = plan(&eps, None, POLICY);
        assert_eq!(p.delete, set(&[1]));
    }

    #[test]
    fn keeping_watched_files_when_cleanup_is_off() {
        let p = plan(
            &show(&[0, 1], 5),
            None,
            Policy {
                lookahead: 1,
                delete_watched: false,
            },
        );
        assert_eq!(p.download, set(&[2, 3]));
        assert!(p.delete.is_empty());
    }

    #[test]
    fn end_of_show_downloads_only_what_remains() {
        let p = plan(&show(&[], 3), Some(2), POLICY);
        assert_eq!(p.download, set(&[2]));
    }

    proptest::proptest! {
        #[test]
        fn plan_never_deletes_what_it_downloads_or_plays(
            watched in proptest::collection::vec(proptest::bool::ANY, 0..30),
            playing in proptest::option::of(0usize..30),
            lookahead in 0usize..5,
        ) {
            let eps: Vec<EpisodeState> = watched
                .iter()
                .enumerate()
                .map(|(file_id, &watched)| EpisodeState { file_id, watched, deleted: false })
                .collect();
            let p = plan(&eps, playing, Policy { lookahead, delete_watched: true });
            proptest::prop_assert!(p.download.is_disjoint(&p.delete));
            if let Some(id) = playing {
                proptest::prop_assert!(!p.delete.contains(&id));
            }
            proptest::prop_assert!(p.download.len() <= lookahead + 1);
        }
    }

    fn cached(id: &str, bytes: u64, last_used_at: u64, pinned: bool) -> Cached<'_> {
        Cached {
            id,
            bytes,
            last_used_at,
            pinned,
        }
    }

    #[test]
    fn nothing_is_evicted_under_the_limit() {
        let all = [cached("a", 40, 1, false), cached("b", 50, 2, false)];
        assert_eq!(evict(&all, 100), [] as [&str; 0]);
    }

    #[test]
    fn least_recently_used_go_first_until_it_fits() {
        let all = [
            cached("new", 50, 30, false),
            cached("old", 50, 10, false),
            cached("mid", 50, 20, false),
        ];
        assert_eq!(evict(&all, 100), ["old"]);
        assert_eq!(evict(&all, 40), ["old", "mid", "new"]);
    }

    #[test]
    fn pinned_downloads_are_never_evicted() {
        let all = [cached("kept", 500, 1, true), cached("other", 50, 2, false)];
        assert_eq!(evict(&all, 100), ["other"]);
    }

    #[test]
    fn offline_expiry_controls_pinning() {
        let now = 1_000_000;
        let seven_days = OfflineExpiry::Days(7).until_secs(now);
        assert!(is_offline_pinned(true, seven_days, now + 86_400));
        assert!(!is_offline_pinned(true, seven_days, now + 8 * 86_400));
        assert!(is_offline_pinned(
            true,
            OfflineExpiry::Forever.until_secs(now),
            now + 999 * 86_400
        ));
        assert!(!is_offline_pinned(false, None, now));
    }

    #[test]
    fn streams_fail_over_when_dead_or_stalled() {
        let secs = std::time::Duration::from_secs;
        let fresh = StreamWatch {
            since_start: secs(10),
            has_metadata: false,
            idle_for: secs(10),
            complete: false,
            waiting_on_viewer: false,
        };
        assert_eq!(stalled(&fresh), None);
        let no_metadata = StreamWatch {
            since_start: secs(45),
            idle_for: secs(45),
            ..fresh
        };
        assert_eq!(stalled(&no_metadata), Some(Stall::NoMetadata));
        let loaded = StreamWatch {
            since_start: secs(100),
            has_metadata: true,
            idle_for: secs(59),
            ..fresh
        };
        assert_eq!(stalled(&loaded), None, "moving within the minute");
        let dead = StreamWatch {
            idle_for: secs(60),
            ..loaded
        };
        assert_eq!(
            stalled(&dead),
            Some(Stall::NoData),
            "even with no peers at all"
        );
        assert_eq!(
            stalled(&StreamWatch {
                complete: true,
                ..dead
            }),
            None,
            "a finished file can't stall"
        );
        assert_eq!(
            stalled(&StreamWatch {
                waiting_on_viewer: true,
                ..dead
            }),
            None,
            "the viewer is picking the file"
        );
    }

    #[test]
    fn race_policy_caps_candidates_and_checks_winner() {
        assert_eq!(race_candidate_count(0), 0);
        assert_eq!(race_candidate_count(2), 2);
        assert_eq!(race_candidate_count(8), 3);

        let est = estimated_bitrate_bps(1_350_000_000, Some(2700.0));
        assert!((est - 500_000.0).abs() < 1.0);
        assert!(!is_race_winner(true, true, est * 1.2, est));
        assert!(!is_race_winner(false, true, est * 2.0, est));
        assert!(is_race_winner(true, true, est * 1.4, est));

        let (head, tail) = head_tail_bytes(1_000_000_000);
        assert_eq!(head, 16 * 1024 * 1024);
        assert_eq!(tail, 8 * 1024 * 1024);
    }
}
