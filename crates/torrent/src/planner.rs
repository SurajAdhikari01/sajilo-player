//! Deciding which episodes to download ahead and which watched ones to delete.
//!
//! This is the "smart" part of the player, kept free of I/O so it is easy to test:
//! give it the episodes in watch order and what is playing, and it says which
//! files should be downloading and which can be removed from disk.

use std::collections::BTreeSet;
use std::time::Duration;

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
    /// The torrent pieces holding it, as a half-open range; empty when unknown.
    /// Neighbouring files usually share the piece where one ends and the next
    /// begins.
    pub pieces: (u32, u32),
}

impl EpisodeState {
    /// Whether the two files have a torrent piece in common.
    const fn shares_a_piece(&self, other: &Self) -> bool {
        self.pieces.0 < other.pieces.1 && other.pieces.0 < self.pieces.1
    }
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

/// Seconds after which resuming a series shows a "Previously on" recap card (7 days).
pub const PREVIOUSLY_ON_GAP_SECS: u64 = 7 * 86_400;

/// Returns `true` when resuming a series after more than 7 days since the last watch.
#[must_use]
pub const fn show_previously(last_played_at: u64, now: u64) -> bool {
    last_played_at > 0 && now.saturating_sub(last_played_at) > PREVIOUSLY_ON_GAP_SECS
}

/// Plans downloads and deletions for one show.
///
/// `episodes` must be in watch order. The anchor is the episode playing now, or the
/// first unwatched one when nothing is playing, so the next episode is always ready.
/// The anchor plus the next `lookahead` unwatched episodes are downloaded. With
/// `delete_watched`, every watched episode that is not playing and still on disk is
/// deleted, except one that shares a torrent piece with an episode still needed:
/// playing, downloading, or not watched yet (even if it finished downloading).
/// Deleting it would make that piece fail its check, so the next episode's first
/// (or last) megabytes would be fetched again just as it starts, and on a disk
/// without sparse files writing them refills the deleted file with zeros first.
/// It goes once its neighbour is watched too.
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
                    && !episodes.iter().any(|n| {
                        let needed = download.contains(&n.file_id)
                            || Some(n.file_id) == playing
                            || (!n.watched && !n.deleted);
                        n.file_id != e.file_id && needed && e.shares_a_piece(n)
                    })
            })
            .map(|e| e.file_id)
            .collect()
    } else {
        BTreeSet::new()
    };

    Plan { download, delete }
}

/// Adds the episodes the viewer asked for by name to what is downloaded, however
/// far ahead they are. A watched one, or one cleaned up since, doesn't come back.
pub fn add_asked(plan: &mut Plan, episodes: &[EpisodeState], asked: &BTreeSet<usize>) {
    plan.download.extend(
        episodes
            .iter()
            .filter(|e| asked.contains(&e.file_id) && !e.watched && !e.deleted)
            .map(|e| e.file_id),
    );
}

/// What to plan of a film's torrent: the film first, then what is playing or was
/// watched. Its extras are fetched only when the viewer opens one.
#[must_use]
pub fn film_only(
    videos: &[EpisodeState],
    film: Option<usize>,
    playing: Option<usize>,
) -> Vec<EpisodeState> {
    let mut kept: Vec<EpisodeState> = videos
        .iter()
        .filter(|v| Some(v.file_id) == film || Some(v.file_id) == playing || v.watched)
        .copied()
        .collect();
    kept.sort_by_key(|v| Some(v.file_id) != film);
    kept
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

/// The release a viewer is bingeing, locked for the series so the episodes
/// fetched ahead match the one they chose: same release when possible, else the
/// same resolution and audio language.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Binge {
    /// The add-on's `bingeGroup`, when it gave one.
    pub group: Option<String>,
    /// Who made the release (`NTb`, `SubsPlease`).
    pub release_group: Option<String>,
    /// Its resolution (`1080p`).
    pub quality: Option<String>,
    /// Audio languages its name tags (`it`, `multi`); empty for the original.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
    /// Its video codec (`hevc`, `avc`, `av1`), when named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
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
    /// Audio languages its name tags.
    pub languages: &'a [String],
    /// Its video codec.
    pub codec: Option<&'a str>,
    /// Seeders, when known.
    pub seeders: Option<u32>,
}

/// How closely a stream picked by [`pick_binge`] continues the binge, closest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BingeMatch {
    /// The add-on put it in the same `bingeGroup`.
    SameGroup,
    /// Same release group at the same resolution.
    SameRelease,
    /// Another release at the same resolution, in the same audio language.
    SameQuality,
    /// The best healthy release in the same audio language, never at a higher
    /// resolution than the one chosen.
    Nearest,
}

/// Resolution order, for "never above the one chosen": 0 when unknown.
fn resolution_rank(quality: Option<&str>) -> u8 {
    match quality.map(str::to_ascii_lowercase).as_deref() {
        Some("2160p" | "4k") => 4,
        Some("1080p") => 3,
        Some("720p") => 2,
        Some("480p") => 1,
        _ => 0,
    }
}

/// Whether a release tagged `offered` plays in the audio of one tagged `wanted`:
/// a multi-audio release always does; untagged means the original (or English).
#[must_use]
pub fn languages_match(wanted: &[String], offered: &[String]) -> bool {
    let multi = |l: &[String]| l.iter().any(|x| x == "multi");
    if multi(offered) {
        return true;
    }
    let spoken =
        |l: &[String]| -> Vec<String> { l.iter().filter(|x| *x != "multi").cloned().collect() };
    let (wanted, offered) = (spoken(wanted), spoken(offered));
    if wanted.is_empty() {
        return offered.is_empty() || offered.iter().any(|l| l == "en");
    }
    offered.iter().any(|l| wanted.contains(l))
}

/// Which of `offers` (best first) continues `binge`, and how closely.
///
/// In order: the same `bingeGroup`; the same release group at the same
/// resolution; the same resolution and audio language (same codec first); then
/// the best in the same audio language at a resolution no higher than the one
/// chosen. A release nobody seeds is never picked. `None` rather than a release
/// in another language or above the chosen quality.
#[must_use]
pub fn pick_binge(binge: &Binge, offers: &[Offer<'_>]) -> Option<(usize, BingeMatch)> {
    let healthy = |o: &&Offer<'_>| o.seeders != Some(0);
    let find = |pred: &dyn Fn(&Offer<'_>) -> bool| {
        offers
            .iter()
            .enumerate()
            .filter(|(_, o)| healthy(o))
            .find(|(_, o)| pred(o))
            .map(|(i, _)| i)
    };
    let speaks = |o: &Offer<'_>| languages_match(&binge.languages, o.languages);
    // A group can be as wide as "1080p": it says nothing about a dub.
    if let Some(group) = binge.group.as_deref()
        && let Some(i) =
            find(&|o| o.binge_group == Some(group) && (binge.languages.is_empty() || speaks(o)))
    {
        return Some((i, BingeMatch::SameGroup));
    }
    let same_quality = |o: &Offer<'_>| {
        o.quality.map(str::to_ascii_lowercase)
            == binge.quality.as_deref().map(str::to_ascii_lowercase)
    };
    if let Some(release_group) = binge.release_group.as_deref()
        && let Some(i) = find(&|o| {
            o.release_group
                .is_some_and(|g| g.eq_ignore_ascii_case(release_group))
                && same_quality(o)
        })
    {
        return Some((i, BingeMatch::SameRelease));
    }
    if binge.quality.is_some() {
        let same_codec = |o: &Offer<'_>| binge.codec.is_some() && o.codec == binge.codec.as_deref();
        if let Some(i) = find(&|o| same_quality(o) && speaks(o) && same_codec(o))
            .or_else(|| find(&|o| same_quality(o) && speaks(o)))
        {
            return Some((i, BingeMatch::SameQuality));
        }
    }
    let ceiling = resolution_rank(binge.quality.as_deref());
    offers
        .iter()
        .enumerate()
        .filter(|(_, o)| healthy(o) && speaks(o))
        .filter(|(_, o)| ceiling == 0 || resolution_rank(o.quality) <= ceiling)
        // Closest resolution below the chosen one, best ranked among equals.
        .min_by_key(|(i, o)| (std::cmp::Reverse(resolution_rank(o.quality)), *i))
        .map(|(i, _)| (i, BingeMatch::Nearest))
}

/// Seconds after playback recovers from a stall before fetching ahead resumes.
pub const PREFETCH_RECOVER_SECS: f32 = 20.0;

/// Buffered seconds under which a download slower than the video is falling behind.
const BEHIND_SECS: f64 = 20.0;
/// Buffered seconds that say it has caught up again.
const CAUGHT_UP_SECS: f64 = 40.0;
/// How far past the bitrate a download must be to catch up on a short buffer.
const CATCHING_UP_RATIO: f64 = 1.3;

/// Whether the video on screen is falling behind.
///
/// Little is buffered and it downloads slower than it plays (both rates in
/// bytes a second). Once behind (`was`), it stays so until the buffer has clearly grown, so other downloads
/// don't stop and start every second.
#[must_use]
pub fn falls_behind(was: bool, ahead_secs: f64, rate_bps: f64, bitrate_bps: f64) -> bool {
    if was {
        let safe = ahead_secs >= BEHIND_SECS && rate_bps >= bitrate_bps * CATCHING_UP_RATIO;
        ahead_secs < CAUGHT_UP_SECS && !safe
    } else {
        ahead_secs < BEHIND_SECS && rate_bps < bitrate_bps
    }
}

/// Whether downloads ahead of the viewer should pause for the video on screen.
///
/// They pause while it starts, while it stalls or is `behind` (see
/// [`falls_behind`]), and for [`PREFETCH_RECOVER_SECS`] after a stall clears
/// (`since_recovered`), so it gets all the bandwidth.
#[must_use]
pub fn yield_prefetch(
    starting: bool,
    stalled: bool,
    behind: bool,
    since_recovered: Option<f32>,
) -> bool {
    starting || stalled || behind || since_recovered.is_some_and(|s| s < PREFETCH_RECOVER_SECS)
}

/// How far the video being watched has come, and what it still lacks.
#[derive(Debug, Clone, Copy)]
pub struct Watched {
    /// Bytes of it still to fetch.
    pub left: u64,
    /// It plays or is about to, here or on a TV; else it was left unfinished.
    pub on_screen: bool,
    /// How much of it was seen, 0 to 1.
    pub seen: f64,
    /// It downloads slower than it plays (see [`falls_behind`]).
    pub behind: bool,
    /// People it is being fetched from.
    pub peers: u32,
}

/// Whether the rest of its title waits for the video being watched.
///
/// It does until all of that video is here. One that only just keeps up lets the
/// next one begin near its end, so that has its opening in time; one left on a
/// torrent with nobody there holds nothing up.
#[must_use]
pub fn watched_comes_first(video: &Watched) -> bool {
    if video.left == 0 {
        false
    } else if video.on_screen {
        video.behind || video.seen < NEXT_WARM_SHARE
    } else {
        video.peers > 0
    }
}

/// Which videos of a torrent to keep once one of them is streamed.
///
/// A pack (more than one numbered episode) keeps every numbered episode, so the
/// planner can fetch the next ones from the same torrent; any other torrent keeps
/// only the video played.
#[must_use]
pub fn kept_after_stream(
    videos: &[crate::episode::VideoFile],
    played: usize,
) -> std::collections::BTreeSet<usize> {
    let numbered: std::collections::BTreeSet<usize> = videos
        .iter()
        .filter(|v| v.number.is_some())
        .map(|v| v.file_id)
        .collect();
    if numbered.len() > 1 && numbered.contains(&played) {
        numbered
    } else {
        std::collections::BTreeSet::from([played])
    }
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

/// What the viewer asked to download from a series' episode list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum GrabScope {
    /// Every aired, unwatched episode of this season.
    Season(u32),
    /// The next this many episodes the viewer hasn't got, after the last one
    /// watched.
    Next(usize),
}

/// The episodes to fetch for a download the viewer asked for.
///
/// `episodes` are `(season, airing)` in air order. Episodes not aired yet are
/// left out (those with no known air date are kept: many add-ons give none),
/// and so are watched ones and those held already, which [`GrabScope::Next`]
/// passes over: with the next ten here, it goes on after them.
#[must_use]
pub fn to_download(episodes: &[(u32, Airing<'_>)], today: i64, scope: GrabScope) -> Vec<String> {
    let aired = |e: &Airing<'_>| e.aired.is_none_or(|d| d <= today);
    let picked: Vec<&Airing<'_>> = match scope {
        GrabScope::Season(season) => episodes
            .iter()
            .filter(|(s, e)| *s == season && !e.watched && !e.held && aired(e))
            .map(|(_, e)| e)
            .collect(),
        GrabScope::Next(n) => {
            let start = episodes
                .iter()
                .rposition(|(_, e)| e.watched)
                .map_or(0, |last| last + 1);
            episodes
                .iter()
                .skip(start)
                .map(|(_, e)| e)
                .filter(|e| !e.watched && !e.held && aired(e))
                .take(n)
                .collect()
        }
    };
    picked.into_iter().map(|e| e.key.to_owned()).collect()
}

/// Bytes per minute of video assumed when nothing of a title is on disk yet:
/// about a 1080p web release.
const BYTES_PER_MINUTE: u64 = 25_000_000;
/// Episode length assumed when the metadata gives none.
const DEFAULT_RUNTIME_MINS: u32 = 45;
/// Space always left free on the drive.
pub const DISK_RESERVE: u64 = 2_000_000_000;

/// About how many bytes `count` more episodes take: the average of the title's
/// episodes already known (`known`, their sizes), else from their running time.
#[must_use]
pub fn estimate_bytes(known: &[u64], runtime_mins: Option<u32>, count: usize) -> u64 {
    let count = count as u64;
    let sizes: Vec<u64> = known.iter().copied().filter(|b| *b > 0).collect();
    let each = if sizes.is_empty() {
        u64::from(
            runtime_mins
                .filter(|m| *m > 0)
                .unwrap_or(DEFAULT_RUNTIME_MINS),
        ) * BYTES_PER_MINUTE
    } else {
        sizes.iter().sum::<u64>() / sizes.len() as u64
    };
    each.saturating_mul(count)
}

/// Source kind of an available copy for a film or episode, ordered from best
/// to lowest priority for one-click playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKind {
    /// Local file from the viewer's folders.
    LocalFile,
    /// Direct-play stream from a connected Jellyfin / Emby / `WebDAV` server.
    Server,
    /// Already-downloaded torrent file in Sajilo's cache.
    DownloadedTorrent,
    /// Instant debrid stream.
    Debrid,
    /// New P2P or add-on stream.
    Stream,
}

impl CopyKind {
    const fn priority(self) -> u8 {
        match self {
            Self::LocalFile => 0,
            Self::Server => 1,
            Self::DownloadedTorrent => 2,
            Self::Debrid => 3,
            Self::Stream => 4,
        }
    }
}

/// Picks the index of the best copy to play:
/// local file > server > downloaded torrent > debrid > new stream.
#[must_use]
pub fn best_copy(copies: &[CopyKind]) -> Option<usize> {
    copies
        .iter()
        .enumerate()
        .min_by_key(|(_, kind)| kind.priority())
        .map(|(idx, _)| idx)
}

/// Whether `needed` more bytes fit on a drive with `free` bytes, keeping
/// [`DISK_RESERVE`] free. Unknown free space never warns.
#[must_use]
pub const fn fits_on_disk(free: Option<u64>, needed: u64) -> bool {
    has_free_space(free, 0, needed)
}

/// Whether `needed` more bytes can be downloaded without dropping free disk
/// space below `min_free_gb` (or [`DISK_RESERVE`] when `min_free_gb == 0`).
#[must_use]
pub const fn has_free_space(free: Option<u64>, min_free_gb: u32, needed: u64) -> bool {
    let reserve = if min_free_gb > 0 {
        (min_free_gb as u64).saturating_mul(1_000_000_000)
    } else {
        DISK_RESERVE
    };
    match free {
        Some(free) => needed.saturating_add(reserve) <= free,
        None => true,
    }
}

/// One download in the queue, in the viewer's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Queued<'a> {
    /// Download id.
    pub id: &'a str,
    /// The viewer paused it.
    pub paused: bool,
    /// Playing or about to: it always runs, and takes no place in the queue.
    pub busy: bool,
    /// It still has bytes to fetch.
    pub wants: bool,
}

/// The downloads allowed to transfer now.
///
/// They are the first `at_once` with bytes to fetch (0 for no limit), anything
/// playing, and finished ones (they only serve what they have). Paused ones
/// wait unless they are playing.
#[must_use]
pub fn downloads_to_run<'a>(queue: &[Queued<'a>], at_once: usize) -> BTreeSet<&'a str> {
    let mut slots = if at_once == 0 { usize::MAX } else { at_once };
    let mut run = BTreeSet::new();
    for q in queue {
        let runs = if q.busy {
            true
        } else if q.paused {
            false
        } else if !q.wants {
            true
        } else if slots > 0 {
            slots -= 1;
            true
        } else {
            false
        };
        if runs {
            run.insert(q.id);
        }
    }
    run
}

/// Where a title kept for offline viewing stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineState {
    /// Kept, with no end or more than a day left.
    Kept,
    /// Expires within a day: this many seconds left.
    ExpiresSoon(u64),
    /// Its time ran out.
    Expired,
}

/// How long until an offline title expires warns the viewer.
pub const EXPIRY_WARNING_SECS: u64 = 86_400;

/// Where offline protection ending at `until` stands at `now` (both Unix seconds).
#[must_use]
pub const fn offline_state(until: Option<u64>, now: u64) -> OfflineState {
    match until {
        Some(until) if until <= now => OfflineState::Expired,
        Some(until) if until - now <= EXPIRY_WARNING_SECS => OfflineState::ExpiresSoon(until - now),
        None | Some(_) => OfflineState::Kept,
    }
}

/// "Expires in 3 days", "Expires in 5 h", "Expires in 20 min", or "Expired".
#[must_use]
pub fn expires_label(until: u64, now: u64) -> String {
    let left = until.saturating_sub(now);
    if left == 0 {
        return "Expired".to_owned();
    }
    let days = left / 86_400;
    let hours = left / 3600;
    if days >= 2 {
        format!("Expires in {days} days")
    } else if hours >= 2 {
        format!("Expires in {hours} h")
    } else if left >= 3600 {
        "Expires in 1 h".to_owned()
    } else {
        format!("Expires in {} min", left.div_ceil(60))
    }
}

/// The reminders due today: episodes (`key`, the day they air) that have aired.
/// Unknown days are never due.
#[must_use]
pub fn due_reminders<'a>(reminders: &[(&'a str, Option<i64>)], today: i64) -> Vec<&'a str> {
    reminders
        .iter()
        .filter(|(_, day)| day.is_some_and(|d| d <= today))
        .map(|(key, _)| *key)
        .collect()
}

/// A condition in a profile's stream rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cond {
    /// Minimum resolution (`2160p`, `1080p`, `720p`, `480p`).
    MinResolution(String),
    /// Maximum resolution (`2160p`, `1080p`, `720p`, `480p`).
    MaxResolution(String),
    /// Release must be HDR or Dolby Vision.
    Hdr,
    /// Release name contains codec (`x265`, `AV1`, `x264`).
    Codec(String),
    /// Release name contains audio tag (`Atmos`, `DTS`, `5.1`, `7.1`).
    Audio(String),
    /// Release name contains language tag.
    Language(String),
    /// Minimum size in MB.
    MinSizeMb(u64),
    /// Maximum size in MB.
    MaxSizeMb(u64),
    /// Release group name.
    ReleaseGroup(String),
    /// Cached / instant-play (HTTP, debrid, or already downloaded).
    Cached,
    /// Minimum torrent seeders.
    MinSeeders(u32),
    /// Case-insensitive regex on the release name.
    Regex(String),
}

impl Cond {
    /// Plain-English label for UI chips and rejection reasons.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::MinResolution(r) => format!("Resolution ≥ {r}"),
            Self::MaxResolution(r) => format!("Resolution ≤ {r}"),
            Self::Hdr => "HDR / DV".to_owned(),
            Self::Codec(c) => format!("Codec {c}"),
            Self::Audio(a) => format!("Audio {a}"),
            Self::Language(l) => format!("Language {l}"),
            Self::MinSizeMb(mb) => format!("Size ≥ {mb} MB"),
            Self::MaxSizeMb(mb) => format!("Size ≤ {mb} MB"),
            Self::ReleaseGroup(g) => format!("Group {g}"),
            Self::Cached => "Cached / instant".to_owned(),
            Self::MinSeeders(n) => format!("Seeders ≥ {n}"),
            Self::Regex(pat) => format!("Matches /{pat}/"),
        }
    }

    /// Whether `release` (and `cached` status) satisfies this condition.
    #[must_use]
    pub fn matches(&self, release: &Release<'_>, cached: bool) -> bool {
        let tokens = words(release.name);
        match self {
            Self::MinResolution(min) => {
                let Some(got) = release.quality.and_then(cond_resolution_rank) else {
                    return false;
                };
                cond_resolution_rank(min).is_some_and(|req| got >= req)
            }
            Self::MaxResolution(max) => {
                let Some(got) = release.quality.and_then(cond_resolution_rank) else {
                    return true;
                };
                cond_resolution_rank(max).is_some_and(|cap| got <= cap)
            }
            Self::Hdr => ["hdr", "hdr10", "hdr10+", "dv", "dolby"]
                .iter()
                .any(|w| contains_words(&tokens, w)),
            Self::Codec(c) => contains_words(&tokens, c),
            Self::Audio(a) => contains_words(&tokens, a),
            Self::Language(l) => contains_words(&tokens, l),
            Self::MinSizeMb(mb) => {
                release.season_pack
                    || release
                        .size
                        .is_none_or(|b| b >= mb.saturating_mul(1024 * 1024))
            }
            Self::MaxSizeMb(mb) => {
                release.season_pack
                    || release
                        .size
                        .is_none_or(|b| b <= mb.saturating_mul(1024 * 1024))
            }
            Self::ReleaseGroup(g) => contains_words(&tokens, g),
            Self::Cached => cached,
            Self::MinSeeders(n) => release.seeders.is_none_or(|s| s >= *n),
            Self::Regex(pat) => regex::RegexBuilder::new(pat)
                .case_insensitive(true)
                .build()
                .is_ok_and(|re| re.is_match(release.name)),
        }
    }
}

/// Ordered tie-breaker keys for stream ranking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortKey {
    /// Cached / instant streams first.
    Cached,
    /// Higher profile-preferred resolution first.
    Resolution,
    /// HDR / Dolby Vision first.
    Hdr,
    /// Smaller file size first.
    Size,
    /// More seeders first.
    Seeders,
    /// Preferred codec / release words first.
    Codec,
    /// Preferred language first.
    Language,
    /// Add-on streams before raw indexers.
    Addon,
}

/// Declarative stream rules extending a [`QualityProfile`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// Conditions every accepted stream must satisfy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub require: Vec<Cond>,
    /// Conditions that immediately reject a stream.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<Cond>,
    /// Ordered preference keys for ranking accepted streams.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prefer: Vec<SortKey>,
    /// Deduplicate identical releases across add-ons and indexers.
    #[serde(default)]
    pub dedupe: bool,
}

fn cond_resolution_rank(res: &str) -> Option<u8> {
    if res.eq_ignore_ascii_case("2160p") || res.eq_ignore_ascii_case("4k") {
        Some(4)
    } else if res.eq_ignore_ascii_case("1080p") {
        Some(3)
    } else if res.eq_ignore_ascii_case("720p") {
        Some(2)
    } else if res.eq_ignore_ascii_case("480p") {
        Some(1)
    } else {
        None
    }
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
    /// Declarative stream rules (require, exclude, prefer, dedupe).
    #[serde(default)]
    pub rules: Rules,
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
            rules: Rules::default(),
        }
    }
}

impl QualityProfile {
    /// Built-in "Balanced" preset.
    #[must_use]
    pub fn balanced_1080p() -> Self {
        Self {
            id: "balanced-1080p".to_owned(),
            name: "Balanced".to_owned(),
            resolutions: ["1080p", "720p", "2160p"].map(str::to_owned).to_vec(),
            max_size_mb: 8_000,
            reject_words: "CAM, TS, HDCAM".to_owned(),
            rules: Rules {
                prefer: vec![SortKey::Cached, SortKey::Resolution, SortKey::Seeders],
                dedupe: true,
                ..Rules::default()
            },
            ..Self::default()
        }
    }

    /// Built-in "Best quality" preset.
    #[must_use]
    pub fn best_4k_hdr() -> Self {
        Self {
            id: "best-4k-hdr".to_owned(),
            name: "Best quality".to_owned(),
            resolutions: ["2160p", "1080p", "720p"].map(str::to_owned).to_vec(),
            prefer_words: "HDR, DV, Atmos, x265".to_owned(),
            reject_words: "CAM, TS, HDCAM".to_owned(),
            rules: Rules {
                prefer: vec![
                    SortKey::Resolution,
                    SortKey::Hdr,
                    SortKey::Codec,
                    SortKey::Seeders,
                ],
                dedupe: true,
                ..Rules::default()
            },
            ..Self::default()
        }
    }

    /// Built-in "Small and fast" preset.
    #[must_use]
    pub fn small_and_fast() -> Self {
        Self {
            id: "small-and-fast".to_owned(),
            name: "Small and fast".to_owned(),
            resolutions: ["1080p", "720p", "480p"].map(str::to_owned).to_vec(),
            max_size_mb: 4_000,
            reject_words: "CAM, TS, HDCAM, REMUX".to_owned(),
            prefer_words: "x265, HEVC".to_owned(),
            rules: Rules {
                prefer: vec![SortKey::Cached, SortKey::Size, SortKey::Seeders],
                dedupe: true,
                ..Rules::default()
            },
            ..Self::default()
        }
    }

    /// Built-in "Data saver" preset.
    #[must_use]
    pub fn data_saver_720p() -> Self {
        Self {
            id: "data-saver-720p".to_owned(),
            name: "Data saver".to_owned(),
            resolutions: ["720p", "480p", "1080p"].map(str::to_owned).to_vec(),
            max_size_mb: 2_500,
            reject_words: "CAM, TS, HDCAM, REMUX".to_owned(),
            rules: Rules {
                prefer: vec![SortKey::Size, SortKey::Cached, SortKey::Seeders],
                dedupe: true,
                ..Rules::default()
            },
            ..Self::default()
        }
    }

    /// The four built-in plain-English presets.
    #[must_use]
    pub fn presets() -> [Self; 4] {
        [
            Self::best_4k_hdr(),
            Self::balanced_1080p(),
            Self::small_and_fast(),
            Self::data_saver_720p(),
        ]
    }
}

/// How long a title marked for offline playback stays protected from cache eviction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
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
        self.assess_with_cached(release, true)
    }

    /// Accepts `release` (knowing whether it is `cached`) with its score, or
    /// rejects it with a plain-English reason.
    ///
    /// # Errors
    /// The reason, when the profile or its [`Rules`] rejects it.
    pub fn assess_with_cached(&self, release: &Release<'_>, cached: bool) -> Result<Score, String> {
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
        for cond in &self.rules.require {
            if !cond.matches(release, cached) {
                return Err(format!("Missing rule: {}", cond.label()));
            }
        }
        for cond in &self.rules.exclude {
            if cond.matches(release, cached) {
                return Err(format!("Excluded: {}", cond.label()));
            }
        }
        Ok(Score {
            resolution: listed.map_or(0, |i| self.resolutions.len() - i),
            preferred: word_list(&self.prefer_words)
                .filter(|w| contains_words(&tokens, w))
                .count(),
        })
    }
}

/// Plain-English explanation of why the winning release was picked first.
#[must_use]
pub fn explain_winner(release: &Release<'_>, cached: bool, profile: &QualityProfile) -> String {
    let mut reasons = Vec::new();
    if cached {
        reasons.push("cached / instant".to_owned());
    }
    if let Some(q) = release.quality {
        reasons.push(q.to_owned());
    }
    if Cond::Hdr.matches(release, cached) {
        reasons.push("HDR".to_owned());
    }
    if let Some(size) = release.size {
        #[expect(clippy::cast_precision_loss, reason = "display-only GB formatting")]
        let gb = size as f64 / 1_000_000_000.0;
        if gb >= 1.0 {
            reasons.push(format!("{gb:.1} GB"));
        } else {
            reasons.push(format!("{} MB", size / 1_000_000));
        }
    }
    if let Some(seeders) = release.seeders {
        reasons.push(format!("{seeders} seeders"));
    }
    if reasons.is_empty() {
        format!("Best match for “{}”", profile.name)
    } else {
        format!("Won for “{}”: {}", profile.name, reasons.join(" · "))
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
/// Finding the first peer of a small swarm often takes most of a minute.
pub const METADATA_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a stream may go without a new byte while nobody is connected.
pub const QUIET_ALONE: Duration = Duration::from_secs(30);

/// How long it may go without a new byte while peers are connected: a peer
/// often queues a new downloader for half a minute before it sends anything.
pub const QUIET_WITH_PEERS: Duration = Duration::from_secs(60);

/// The longest a stream may go without a new byte, however much is buffered.
pub const STALL_TIMEOUT: Duration = Duration::from_secs(120);

/// How long a stream may go without a new byte before it fails over.
///
/// [`QUIET_WITH_PEERS`] while any of `peers` is connected, else [`QUIET_ALONE`],
/// plus the `buffer_ahead` seconds of video the player still holds, at most
/// [`STALL_TIMEOUT`]: real swarms are slow, and moving on starts the wait over.
#[must_use]
pub fn stall_timeout(buffer_ahead: f64, peers: u32) -> Duration {
    let quiet = if peers > 0 {
        QUIET_WITH_PEERS
    } else {
        QUIET_ALONE
    };
    let secs = (quiet.as_secs_f64() + buffer_ahead.max(0.0)).min(STALL_TIMEOUT.as_secs_f64());
    Duration::from_secs_f64(secs)
}

/// What is known about a stream that was just started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StreamWatch {
    /// Time since the stream was chosen.
    pub since_start: Duration,
    /// The torrent's file list is known (it loaded).
    pub has_metadata: bool,
    /// Time since the video last gained a byte (or since it loaded).
    pub idle_for: Duration,
    /// The whole video is on disk.
    pub complete: bool,
    /// The viewer is still picking which file is the episode.
    pub waiting_on_viewer: bool,
    /// Seconds of video the player has buffered ahead of the play head.
    pub buffer_ahead: f64,
    /// Peers connected right now.
    pub peers: u32,
}

/// Why a stream is given up on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stall {
    /// The torrent's file list never arrived.
    NoMetadata,
    /// The video stopped downloading (or never started).
    NoData,
    /// Nobody connected has a part that is about to play.
    Incomplete,
}

impl Stall {
    /// Why, for the viewer.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::NoMetadata => "no peers sent its file list in a minute",
            Self::NoData => "it stopped downloading",
            Self::Incomplete => "nobody sharing it had all of it",
        }
    }
}

/// How long a stall keeps a release blocked, or ranked last: a swarm that was
/// dead tonight may be fine tomorrow.
pub const STALL_BLOCK_SECS: u64 = 24 * 60 * 60;

/// What a stall does to the release that stalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StallVerdict {
    /// Skip it: its swarm is dead (no file list, or no peer ever connected).
    Block,
    /// Rank it last: peers were there, just slow.
    Demote,
}

/// What a `stall` says about the release, given the most peers it had
/// connected at once while it was watched.
#[must_use]
pub const fn stall_verdict(stall: Stall, peers: u32) -> StallVerdict {
    match stall {
        Stall::NoData | Stall::Incomplete if peers > 0 => StallVerdict::Demote,
        Stall::NoMetadata | Stall::NoData | Stall::Incomplete => StallVerdict::Block,
    }
}

/// What the viewer is told when a stream is given up for another; `peers` is
/// the most it had at once.
#[must_use]
pub const fn switch_notice(stall: Stall, peers: u32) -> &'static str {
    match stall {
        Stall::Incomplete => "Nobody sharing that version has all of it. Trying another…",
        _ if peers == 0 => "Nobody is sharing that version right now. Trying another…",
        Stall::NoMetadata | Stall::NoData => "That source stopped responding. Trying another…",
    }
}

/// Where second `position` of a `duration` second video is in its `len` bytes,
/// taking them as evenly spread.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "an estimate inside the file"
)]
pub fn byte_at(position: f64, duration: f64, len: u64) -> u64 {
    if duration <= 0.0 {
        return 0;
    }
    ((position / duration).clamp(0.0, 1.0) * len as f64) as u64
}

/// The second that plays byte `at`: the other way round of [`byte_at`].
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "an estimate inside the file")]
pub fn secs_at(at: u64, duration: f64, len: u64) -> f64 {
    if len == 0 {
        return 0.0;
    }
    at as f64 / len as f64 * duration
}

/// Seconds to wait so that the `left` bytes come in before they are needed.
///
/// `play_left` is the seconds of video to go. 0 when the download is far enough
/// ahead; `None` when hardly anything arrives or it would take over an hour.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a rough wait, capped at an hour"
)]
pub fn wait_to_finish(left: u64, rate_bps: f64, play_left: f64) -> Option<u32> {
    // Speeds go up and down: count on a bit less.
    const COUNT_ON: f64 = 0.9;
    if left == 0 {
        return Some(0);
    }
    if rate_bps < WAIT_MIN_RATE {
        return None;
    }
    let wait = (left as f64 / (rate_bps * COUNT_ON) - play_left).max(0.0);
    (wait <= WAIT_MAX_SECS).then_some(wait.ceil() as u32)
}

/// How long a video falls behind before the player offers to wait.
const OFFER_AFTER: Duration = Duration::from_secs(10);
/// A shorter wait isn't worth a question.
const OFFER_MIN_WAIT: u32 = 30;

/// Whether to offer a wait, `behind` for this long and `wait` seconds to go.
/// Without a known wait there is still a lighter version to offer.
#[must_use]
pub fn offers_wait(behind: Option<Duration>, wait: Option<u32>) -> bool {
    behind.is_some_and(|at| at >= OFFER_AFTER) && wait.is_none_or(|w| w >= OFFER_MIN_WAIT)
}

/// How long a piece has to be missing from everyone before it counts: people
/// come and go.
const GAP_PATIENCE: Duration = Duration::from_secs(120);
/// How close playback may come to it.
const GAP_NEAR_SECS: f64 = 60.0;

/// Whether to leave a version because a piece `ahead` seconds on has been
/// missing from everyone for `missing_for`.
#[must_use]
pub fn leave_before_gap(ahead: f64, missing_for: Duration) -> bool {
    missing_for >= GAP_PATIENCE && ahead <= GAP_NEAR_SECS
}

/// How far through an episode the next one must have its opening buffered.
pub const NEXT_WARM_SHARE: f64 = 0.85;

/// Seconds of the next episode's opening to hold by then.
pub const NEXT_WARM_SECS: f64 = 30.0;

/// Whether the next episode needs its opening fetched now.
///
/// True once playback is [`NEXT_WARM_SHARE`] through a `duration`-second video
/// while the next one, a `next_len` byte file, holds less than
/// [`NEXT_WARM_SECS`] of video without a gap from its start (`next_run` bytes).
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an estimated byte count, well inside u64"
)]
pub fn next_needs_warming(position: f64, duration: f64, next_run: u64, next_len: u64) -> bool {
    if duration <= 0.0 || position < duration * NEXT_WARM_SHARE {
        return false;
    }
    let want = (estimated_bitrate_bps(next_len, None) * NEXT_WARM_SECS) as u64;
    next_run < want.min(next_len)
}

/// Seconds of video the player's stream queues ahead of its read position.
pub const READAHEAD_SECS: f64 = 30.0;

/// The least the player's stream queues ahead: librqbit's own default.
pub const READAHEAD_MIN: u64 = 32 * 1024 * 1024;

/// The most the player's stream queues ahead, for high-bitrate files.
pub const READAHEAD_MAX: u64 = 256 * 1024 * 1024;

/// How many bytes the player's stream of a `file_len` byte video queues ahead.
///
/// About [`READAHEAD_SECS`] of video at its estimated bitrate, kept between
/// [`READAHEAD_MIN`] and [`READAHEAD_MAX`].
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an estimated byte count, well inside u64"
)]
pub fn play_readahead(file_len: u64) -> u64 {
    let want = (estimated_bitrate_bps(file_len, None) * READAHEAD_SECS) as u64;
    want.clamp(READAHEAD_MIN, READAHEAD_MAX)
}

/// How many bytes a background read of `range_len` bytes queues ahead.
///
/// Only the range itself, up to [`READAHEAD_MIN`], so priming reads don't
/// queue pieces past what they fetch and compete with the play head.
#[must_use]
pub fn range_readahead(range_len: u64) -> u64 {
    range_len.clamp(1, READAHEAD_MIN)
}

/// Maximum number of ranked candidates raced in parallel on click-to-play.
pub const MAX_RACE_CANDIDATES: usize = 3;

/// Seconds the loading bar spends on its "racing sources" stretch. Only the bar:
/// no candidate is dropped for being slow to find peers, and the first to buffer
/// the start of the video wins.
pub const RACE_HANDSHAKE_SECS: f32 = 2.0;

/// Seconds a freeze may last while data still arrives, before moving on.
pub const FREEZE_MAX_SECS: f32 = 120.0;

/// A playback freeze, seen once a second while the stream is watched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Freeze {
    /// Seconds playback has been frozen waiting for data.
    pub frozen_for: f32,
    /// Seconds since the video last gained a byte.
    pub idle_for: f32,
    /// Peers connected right now.
    pub peers: u32,
}

/// Whether a freeze mid-video should move playback to the next stream.
///
/// Only once nothing has arrived for as long as [`stall_timeout`] allows, or
/// after [`FREEZE_MAX_SECS`] of waiting: a slow stream that still delivers is
/// worth waiting for until then.
#[must_use]
pub fn switch_on_freeze(freeze: &Freeze) -> bool {
    let quiet = stall_timeout(0.0, freeze.peers).as_secs_f32();
    freeze.frozen_for.min(freeze.idle_for) >= quiet || freeze.frozen_for >= FREEZE_MAX_SECS
}

/// The download rate, smoothed: `previous` moved part of the way to `sample`
/// (both bytes a second), so one slow second doesn't read as a slow swarm.
#[must_use]
pub fn smoothed_rate(previous: f64, sample: f64) -> f64 {
    0.3_f64.mul_add(sample - previous, previous)
}

/// How many seconds mpv buffers before it resumes after running dry
/// (`cache-pause-wait`), from the download rate and the video's bitrate.
///
/// Both rates are bytes a second. A download that keeps up gets mpv's usual 1 s. One that
/// can't gets up to 8 s, so the viewer sits through one longer pause instead of
/// a stop every second. Rounded to half seconds so it changes only when the
/// swarm does.
#[must_use]
pub fn cache_pause_wait(rate_bps: f64, bitrate_bps: f64) -> f64 {
    const KEEPS_UP: f64 = 1.3;
    const FLOOR: f64 = 0.5;
    if bitrate_bps <= 0.0 {
        return PAUSE_WAIT_MIN_SECS;
    }
    let ratio = (rate_bps / bitrate_bps).clamp(FLOOR, KEEPS_UP);
    let share = (KEEPS_UP - ratio) / (KEEPS_UP - FLOOR);
    let wait = share.mul_add(
        PAUSE_WAIT_MAX_SECS - PAUSE_WAIT_MIN_SECS,
        PAUSE_WAIT_MIN_SECS,
    );
    (wait * 2.0).round() / 2.0
}

/// mpv's own `cache-pause-wait`: used whenever the download keeps up.
pub const PAUSE_WAIT_MIN_SECS: f64 = 1.0;
/// The longest `cache_pause_wait` asks for, on a swarm at half the bitrate or less.
pub const PAUSE_WAIT_MAX_SECS: f64 = 8.0;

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

/// Computes `(head_bytes, tail_bytes)` (~0.5% head capped at 2 MiB, ~0.25% tail capped at 1 MiB)
/// so container headers (`moov` / `Cues`) and the first few seconds arrive fast.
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
    let head = ((file_size as f64) * 0.005).round() as u64;
    let tail = ((file_size as f64) * 0.0025).round() as u64;
    let head = head.clamp(256 * 1024, 2 * 1024 * 1024).min(file_size);
    let tail = tail
        .clamp(128 * 1024, 1024 * 1024)
        .min(file_size.saturating_sub(head));
    (head, tail)
}

/// Number of top ranked candidates to race (at most `MAX_RACE_CANDIDATES`).
#[must_use]
pub fn race_candidate_count(available: usize) -> usize {
    available.min(MAX_RACE_CANDIDATES)
}

/// Seconds without a file list after which a racing source no longer counts
/// against [`MAX_RACE_CANDIDATES`]: another joins, and it may still win.
pub const RACE_SILENT_SECS: f32 = 10.0;

/// The most sources racing at once, silent ones included.
pub const RACE_MOST: usize = 8;

/// Seconds a race goes on when none of its sources has sent a file list and
/// there is nothing else to try.
pub const RACE_GIVE_UP_SECS: f32 = 90.0;

/// How many more sources may join a race where `running` are in it, `silent` of
/// them without a file list for [`RACE_SILENT_SECS`].
#[must_use]
pub const fn race_room(running: usize, silent: usize) -> usize {
    let talking = running.saturating_sub(silent);
    let free = MAX_RACE_CANDIDATES.saturating_sub(talking);
    let most = RACE_MOST.saturating_sub(running);
    if free < most { free } else { most }
}

/// Whether a race is lost: nothing left to try or wait for, and either every
/// source fell out or none has sent a file list for [`RACE_GIVE_UP_SECS`].
#[must_use]
pub fn race_lost(running: usize, silent_secs: Option<f32>, more_may_come: bool) -> bool {
    !more_may_come && (running == 0 || silent_secs.is_some_and(|s| s >= RACE_GIVE_UP_SECS))
}

/// The video in a torrent to play for `video_key`.
///
/// That is the file the source named, else the one numbered as that episode, else
/// (for a movie, or a torrent with one unnumbered video) the largest. `None` when
/// the torrent holds videos but none is that episode, so a season pack never plays
/// the wrong one.
#[must_use]
pub fn pick_video<'a>(
    videos: &'a [crate::episode::VideoFile],
    file_idx: Option<usize>,
    video_key: &str,
) -> Option<&'a crate::episode::VideoFile> {
    if let Some(found) = file_idx.and_then(|idx| videos.iter().find(|v| v.file_id == idx)) {
        return Some(found);
    }
    let Some((season, episode)) = crate::library::parse_episode_key(video_key) else {
        return videos.iter().max_by_key(|v| v.len);
    };
    videos
        .iter()
        .find(|v| {
            v.number
                .is_some_and(|n| n.season == season && n.episode == episode)
        })
        .or_else(|| match videos {
            [only] if only.number.is_none() => Some(only),
            _ => None,
        })
}

/// Seconds into a video below which playback starts from the beginning.
pub const RESUME_MIN_SECS: f64 = 15.0;

/// How long a release Sajilo added to a debrid account stays there: long
/// enough to finish the episode, rewind or come back to it the same day.
pub const DEBRID_KEEP_SECS: u64 = 12 * 3600;

/// Whether a release added to a debrid account at `added_at` should be taken
/// back out at `now`. The one playing (`playing`) always stays.
#[must_use]
pub const fn debrid_expired(added_at: u64, now: u64, playing: bool) -> bool {
    !playing && now.saturating_sub(added_at) >= DEBRID_KEEP_SECS
}

/// Which of `count` episodes to shuffle to: any but the one playing
/// (`current`), from a random `seed`. `None` when there is nothing else.
#[must_use]
pub fn shuffle_pick(count: usize, current: Option<usize>, seed: u64) -> Option<usize> {
    let others = count - usize::from(current.is_some_and(|c| c < count));
    if others == 0 {
        return None;
    }
    let pick = usize::try_from(seed % others as u64).unwrap_or(0);
    // Step over the one playing.
    Some(match current {
        Some(c) if pick >= c => pick + 1,
        _ => pick,
    })
}

/// Share of a video after which, with no credits mark, what is left counts as
/// the end credits.
pub const CREDITS_SHARE: f64 = 0.95;

/// Whether leaving a video at `position` means it was watched.
///
/// It was left in its end credits, from the marks when known, else its last
/// 5%. Like the streaming services, a video is only marked watched as the viewer moves on
/// (the next episode, Stop, closing the player) or when it runs to its end,
/// never while it is still playing.
#[must_use]
pub fn watched_on_leaving(position: f64, duration: f64, credits: Option<f64>) -> bool {
    if duration <= 0.0 || position <= 0.0 {
        return false;
    }
    let credits = credits
        .filter(|&c| c > duration * 0.5 && c < duration)
        .unwrap_or(duration * CREDITS_SHARE);
    position >= credits
}

/// Seconds before a video's end within which mpv reaching the end is believed.
pub const REAL_END_SECS: f64 = 90.0;
/// Share of a video past which mpv reaching the end is believed.
pub const REAL_END_SHARE: f64 = 0.92;
/// Bytes from the start of a video that must be here for it to play from this
/// computer without looking for a stream.
const OPENING_HERE: u64 = 8 * 1024 * 1024;

/// Whether a copy on this computer is played rather than a stream looked for:
/// all of its `len` bytes are here, or its opening is (`opening` bytes in a row).
#[must_use]
pub const fn starts_from_here(len: u64, have: u64, opening: u64) -> bool {
    len > 0 && (have >= len || opening >= OPENING_HERE)
}

/// How many times one video reloads after ending too early before the end is
/// believed after all, so a file shorter than it says can't loop forever.
pub const FALSE_END_RELOADS: u32 = 3;

/// Whether mpv reaching the end of a video at `position` is the real end.
///
/// When a stream starves for long enough, the player gives up reading and
/// reports the end of the file. That must not mark the episode watched or skip
/// to the next one. The same goes for a file that is all here: a drive that
/// stops answering for a moment ends it just as early. It is the real end when
/// playback reached the last 90 s or the last 8%. With an unknown length, only
/// a complete file counts.
#[must_use]
pub fn is_real_end(position: f64, duration: f64, file_complete: bool) -> bool {
    if duration <= 0.0 {
        return file_complete;
    }
    position >= duration - REAL_END_SECS || position >= duration * REAL_END_SHARE
}

/// Bytes fetched before a resume point: mpv starts at the keyframe before it.
const RESUME_BEFORE: u64 = 4 * 1024 * 1024;
/// Bytes fetched after a resume point: the first seconds of playback.
const RESUME_AFTER: u64 = 8 * 1024 * 1024;

/// The bytes of a `file_len` byte video to fetch first when playback resumes
/// `position_secs` in.
///
/// That way the video doesn't wait a second time after it opens.
/// `duration_secs` (from an earlier watch) places the point exactly; without
/// it, an estimated bitrate does. `None` when playback starts at the beginning.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a byte offset estimate, clamped to the file"
)]
pub fn resume_window(
    file_len: u64,
    position_secs: f64,
    duration_secs: Option<f64>,
) -> Option<std::ops::Range<u64>> {
    if file_len == 0 || position_secs < RESUME_MIN_SECS {
        return None;
    }
    let share = duration_secs.filter(|d| *d >= 60.0).map_or_else(
        || position_secs * estimated_bitrate_bps(file_len, None) / file_len as f64,
        |duration| position_secs / duration,
    );
    let center = (share.clamp(0.0, 1.0) * file_len as f64) as u64;
    let start = center.saturating_sub(RESUME_BEFORE);
    let end = center.saturating_add(RESUME_AFTER).min(file_len);
    (start < end).then_some(start..end)
}

/// Whether a race candidate can start: it holds `head_run` bytes without a gap
/// from the start of its file, and `resume_run` from the start of its resume
/// window.
///
/// It needs the headers and opening second, plus (when resuming, `resume_bytes` > 0)
/// the first couple of megabytes of the window around the resume point, which
/// are fetched alongside. Counting gapless runs, not all bytes held, keeps a
/// source with scattered pieces from winning a race it can't play.
#[must_use]
pub fn race_ready(head_run: u64, start: RaceStart, resume_run: u64, resume_bytes: u64) -> bool {
    head_run >= start.buffer.max(start.headers) && resume_run >= resume_bytes.min(RACE_START_CAP)
}

/// Bytes a race entry still needs before [`race_ready`] says yes.
#[must_use]
pub fn race_missing(head_run: u64, start: RaceStart, resume_run: u64, resume_bytes: u64) -> u64 {
    start.buffer.max(start.headers).saturating_sub(head_run)
        + resume_bytes.min(RACE_START_CAP).saturating_sub(resume_run)
}

/// Below this many bytes a second a wait can't be worked out.
const WAIT_MIN_RATE: f64 = 4096.0;
/// Waits longer than this say nothing useful as a number.
const WAIT_MAX_SECS: f64 = 3600.0;

/// About how many seconds `missing` bytes take at `rate_bps` bytes a second;
/// `None` when hardly anything arrives or it would take over an hour.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a rough wait, capped at an hour"
)]
pub fn wait_secs(missing: u64, rate_bps: f64) -> Option<u32> {
    if rate_bps < WAIT_MIN_RATE {
        return None;
    }
    let secs = (missing as f64 / rate_bps).ceil();
    (secs <= WAIT_MAX_SECS).then_some(secs as u32)
}

/// How long a race's runner-up stays on hand after the winner starts playing.
pub const STANDBY_SECS: f32 = 60.0;

/// How far past the bitrate the winner must download before the standby pauses.
pub const STANDBY_PAUSE_RATIO: f64 = 1.5;

/// What to do with a race's runner-up, kept to take over should the winner stall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandbyAction {
    /// Keep downloading the opening, ready to play.
    Keep,
    /// Pause it: the winner is well ahead. It keeps its file list and pieces.
    Pause,
    /// Let it go.
    Drop,
}

/// What to do with the standby, `age_secs` after the winner started.
///
/// `winner_keeps_up` is how many times the bitrate the winner downloads at;
/// `None` once the winner is no longer watched (it finished downloading, or
/// the viewer moved on).
#[must_use]
pub fn standby_action(age_secs: f32, winner_keeps_up: Option<f64>) -> StandbyAction {
    match winner_keeps_up {
        None => StandbyAction::Drop,
        Some(_) if age_secs >= STANDBY_SECS => StandbyAction::Drop,
        Some(ratio) if ratio >= STANDBY_PAUSE_RATIO => StandbyAction::Pause,
        Some(_) => StandbyAction::Keep,
    }
}

/// How long the other sources get, once one is ready, to show they're faster.
pub const RACE_GRACE_SECS: f32 = 1.0;

/// How good a racing source looks, mostly how far its download outruns the video.
///
/// That is its download rate over the video's bitrate (both bytes a second),
/// capped at 4, plus a little for each connected peer (up to 50) and each
/// seeder the release listed (up to 500).
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "small counts")]
pub fn race_score(rate_bps: f64, bitrate_bps: f64, peers: usize, seeders: Option<u32>) -> f64 {
    let keeps_up = if bitrate_bps > 0.0 {
        (rate_bps / bitrate_bps).clamp(0.0, 4.0)
    } else {
        0.0
    };
    let seeders = f64::from(seeders.unwrap_or(0).min(500));
    0.0002f64.mul_add(seeders, 0.01f64.mul_add(peers.min(50) as f64, keeps_up))
}

/// Which ready source wins the race, given `(entry, score)` for each ready one.
///
/// None while nothing is ready, or while sources still loading have had less
/// than [`RACE_GRACE_SECS`] since the first was ready. Otherwise the best score,
/// the first listed on a tie.
#[must_use]
pub fn race_winner(
    ready: &[(usize, f64)],
    waited_secs: f32,
    others_loading: bool,
) -> Option<usize> {
    if others_loading && waited_secs < RACE_GRACE_SECS {
        return None;
    }
    ready
        .iter()
        .fold(None::<(usize, f64)>, |best, &(i, score)| match best {
            Some((_, top)) if top >= score => best,
            _ => Some((i, score)),
        })
        .map(|(i, _)| i)
}

/// Most bytes a race waits for before playing, past the container headers.
pub const RACE_START_CAP: u64 = 2 * 1024 * 1024;

/// Header bytes a race needs before mpv can open the file.
pub const RACE_HEADER_CAP: u64 = 512 * 1024;

/// What a racing candidate must have downloaded from the start of its file to win.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RaceStart {
    /// Bytes for mpv to read the container headers.
    pub headers: u64,
    /// Bytes for the opening second or so of video, headers included.
    pub buffer: u64,
}

/// How much of a `file_len` byte video (with `head_bytes` of headers primed) a
/// race needs before it plays: the headers plus about a second of video, never
/// more than [`RACE_START_CAP`] nor the file itself.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an estimated byte rate, well inside u64"
)]
pub fn race_start_bytes(file_len: u64, head_bytes: u64) -> RaceStart {
    let headers = head_bytes.min(RACE_HEADER_CAP).min(file_len);
    let one_second = estimated_bitrate_bps(file_len, None) as u64;
    let buffer = (one_second + headers).min(RACE_START_CAP).min(file_len);
    RaceStart {
        headers,
        buffer: buffer.max(headers),
    }
}

/// `part` as a percentage of `whole`, 0 to 100; 100 when `whole` is 0.
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "a display percentage")]
pub fn percent_of(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        return 100.0;
    }
    (part as f32 / whole as f32 * 100.0).clamp(0.0, 100.0)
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
    let limit = stall_timeout(watch.buffer_ahead, watch.peers);
    (watch.idle_for >= limit).then_some(Stall::NoData)
}

/// How long a direct link may send nothing while the viewer waits for it.
const DIRECT_SILENT: Duration = Duration::from_secs(20);

/// What to try for a direct link that went silent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectStall {
    /// Open the same link again, at the same place.
    Reload,
    /// Ask for a new link: this one may have run out.
    FreshLink,
    /// Play another version.
    NextSource,
}

/// What to do about a direct link that has sent nothing for `silent` while the
/// viewer waits, after `tries` attempts. A slow link that still sends is left alone.
#[must_use]
pub fn direct_stall(silent: Duration, tries: u32) -> Option<DirectStall> {
    (silent >= DIRECT_SILENT).then_some(match tries {
        0 => DirectStall::Reload,
        1 => DirectStall::FreshLink,
        _ => DirectStall::NextSource,
    })
}

/// How long to wait before starting a torrent that stopped on an error once
/// more, after `tries` starts in a row; `None` once it isn't worth trying.
#[must_use]
pub const fn revive_wait(tries: u32) -> Option<Duration> {
    match tries {
        0..=2 => Some(Duration::from_secs(30)),
        3..=4 => Some(Duration::from_secs(2 * 60)),
        5..=7 => Some(Duration::from_secs(10 * 60)),
        _ => None,
    }
}

/// Current VPN guard state for torrent downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VpnState {
    /// Downloads are allowed to run normally.
    #[default]
    Running,
    /// Downloads were paused because the required VPN interface went down.
    PausedByVpn,
}

/// Action the controller should take when the VPN interface status changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VpnAction {
    /// Pause all active torrent downloads immediately.
    Pause,
    /// Resume torrent downloads that were paused by the VPN guard.
    Resume,
    /// Leave torrent downloads in their current state.
    None,
}

/// Pure state machine deciding whether to pause or resume torrents for the VPN guard (`C2`).
///
/// When `guard_enabled` is false, any session paused by the guard is resumed.
#[must_use]
pub const fn vpn_action(state: VpnState, guard_enabled: bool, iface_up: bool) -> VpnAction {
    if !guard_enabled {
        return match state {
            VpnState::PausedByVpn => VpnAction::Resume,
            VpnState::Running => VpnAction::None,
        };
    }
    match (state, iface_up) {
        (VpnState::Running, false) => VpnAction::Pause,
        (VpnState::PausedByVpn, true) => VpnAction::Resume,
        (VpnState::Running, true) | (VpnState::PausedByVpn, false) => VpnAction::None,
    }
}

/// Whether `local_hour` (`0..=23`) falls inside `schedule` (`C3`).
///
/// `None` or equal start/end hours allow downloads around the clock. When
/// `start_hour > end_hour` (e.g. `22..6`), the window wraps past midnight.
#[must_use]
pub const fn in_schedule_window(
    schedule: Option<crate::library::DownloadSchedule>,
    local_hour: u8,
) -> bool {
    let Some(win) = schedule else {
        return true;
    };
    let start = win.start_hour % 24;
    let end = win.end_hour % 24;
    let hour = local_hour % 24;
    if start == end {
        return true;
    }
    if start < end {
        hour >= start && hour < end
    } else {
        hour >= start || hour < end
    }
}

/// Whether background downloads are allowed right now given the schedule and metered state (`C3`).
#[must_use]
pub const fn can_background_download(
    schedule: Option<crate::library::DownloadSchedule>,
    local_hour: u8,
    pause_on_metered: bool,
    is_metered: bool,
) -> bool {
    if pause_on_metered && is_metered {
        return false;
    }
    in_schedule_window(schedule, local_hour)
}

/// Whether a finished torrent has reached its seeding limit (`C3`).
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "upload/download byte ratio only needs f64 precision"
)]
pub fn should_stop_seeding(
    policy: crate::library::SeedingPolicy,
    finished: bool,
    uploaded_bytes: u64,
    downloaded_bytes: u64,
    seeded_secs: u64,
) -> bool {
    if !finished {
        return false;
    }
    match policy {
        crate::library::SeedingPolicy::Off => false,
        crate::library::SeedingPolicy::UntilRatio(target) => {
            if target <= 0.0 {
                return true;
            }
            downloaded_bytes > 0
                && (uploaded_bytes as f64 / downloaded_bytes as f64) >= f64::from(target)
        }
        crate::library::SeedingPolicy::ForHours(hours) => {
            seeded_secs >= u64::from(hours).saturating_mul(3600)
        }
    }
}

/// A download's planned files, as `(bytes done, bytes planned)`, just arrived.
///
/// They were incomplete on the last check and are complete now. Nothing fires
/// on the first check (the app just started) or for an empty plan.
#[must_use]
pub const fn just_finished(before: Option<(u64, u64)>, now: (u64, u64)) -> bool {
    let (done, total) = now;
    match before {
        Some((was_done, was_total)) => total > 0 && done >= total && was_done < was_total,
        None => false,
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_download_finishes_once() {
        // Arriving: not yet.
        assert!(!just_finished(Some((10, 100)), (50, 100)));
        // The last bytes land.
        assert!(just_finished(Some((90, 100)), (100, 100)));
        // Still complete on the next check: no second notice.
        assert!(!just_finished(Some((100, 100)), (100, 100)));
        // Complete when the app starts: nothing new happened.
        assert!(!just_finished(None, (100, 100)));
        // Nothing planned.
        assert!(!just_finished(Some((0, 0)), (0, 0)));
    }

    #[test]
    fn a_slow_swarm_buffers_longer_before_resuming() {
        let bitrate = 500_000.0;
        // Keeps up: mpv's usual second.
        assert!((cache_pause_wait(650_000.0, bitrate) - 1.0).abs() < f64::EPSILON);
        assert!((cache_pause_wait(5_000_000.0, bitrate) - 1.0).abs() < f64::EPSILON);
        // Half the bitrate or worse: the longest wait.
        assert!((cache_pause_wait(250_000.0, bitrate) - 8.0).abs() < f64::EPSILON);
        assert!((cache_pause_wait(0.0, bitrate) - 8.0).abs() < f64::EPSILON);
        // In between, in half seconds.
        let mid = cache_pause_wait(450_000.0, bitrate);
        assert!(mid > 1.0 && mid < 8.0, "{mid}");
        let halves = mid * 2.0;
        assert!((halves.round() - halves).abs() < f64::EPSILON);
        // No bitrate known: leave mpv alone.
        assert!((cache_pause_wait(0.0, 0.0) - 1.0).abs() < f64::EPSILON);
    }
    #[test]
    fn a_stall_mid_episode_is_not_the_end() {
        use super::is_real_end;
        let length = 2580.0;
        assert!(!is_real_end(600.0, length, false), "stalled at 10 minutes");
        assert!(!is_real_end(600.0, length, true), "the drive didn't answer");
        assert!(is_real_end(2500.0, length, false), "in the last 90 s");
        assert!(is_real_end(2400.0, length, false), "past 92%");
        assert!(!is_real_end(2300.0, length, false), "before the credits");
    }

    #[test]
    fn a_copy_here_plays_once_its_opening_is_here() {
        use super::starts_from_here;
        let (len, mb) = (600 << 20, 1 << 20);
        assert!(
            starts_from_here(len, len, 0),
            "all of it, however it was read"
        );
        assert!(starts_from_here(len, 20 * mb, 20 * mb));
        assert!(!starts_from_here(len, 20 * mb, 0), "only a later part");
        assert!(!starts_from_here(0, 0, 0), "not known yet");
    }

    #[test]
    fn an_unknown_length_trusts_only_a_complete_file() {
        use super::is_real_end;
        assert!(!is_real_end(600.0, 0.0, false));
        assert!(is_real_end(600.0, 0.0, true));
    }

    #[test]
    fn leaving_in_the_credits_counts_as_watched() {
        use super::watched_on_leaving;
        // A 43 minute episode whose credits start at 41:30.
        let length = 2580.0;
        assert!(watched_on_leaving(2500.0, length, Some(2490.0)));
        assert!(
            !watched_on_leaving(2400.0, length, Some(2490.0)),
            "before the credits"
        );
        // Without a mark, the last 5%.
        assert!(watched_on_leaving(2460.0, length, None));
        assert!(
            !watched_on_leaving(2300.0, length, None),
            "90% is not enough"
        );
        // A mark in the first half is no credits mark.
        assert!(!watched_on_leaving(1000.0, length, Some(900.0)));
        // Nothing known, or never started.
        assert!(!watched_on_leaving(2500.0, 0.0, None));
        assert!(!watched_on_leaving(0.0, length, None));
    }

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
            languages: &[],
            codec: None,
            seeders: None,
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
            ..Binge::default()
        };
        let offers = [
            offer(None, Some("ETHEL"), Some("2160p")),
            offer(None, Some("ntb"), Some("720p")),
            offer(None, Some("NTb"), Some("1080p")),
            offer(Some("torrentio|1080p|NTb"), Some("NTb"), Some("1080p")),
        ];
        // The add-on's group wins over a name match.
        assert_eq!(
            pick_binge(&binge, &offers),
            Some((3, BingeMatch::SameGroup))
        );
        // Without it, the same group at the same resolution, case aside.
        assert_eq!(
            pick_binge(&binge, &offers[..3]),
            Some((2, BingeMatch::SameRelease))
        );
        // No 1080p left: the nearest below, never the 4K one above.
        assert_eq!(
            pick_binge(&binge, &offers[..2]),
            Some((1, BingeMatch::Nearest))
        );
        assert_eq!(pick_binge(&binge, &offers[..1]), None);
    }

    #[test]
    fn a_wide_group_never_changes_the_language() {
        let (english, russian) = (["en".to_owned()], ["ru".to_owned()]);
        let binge = Binge {
            group: Some("torrentio|1080p".into()),
            quality: Some("1080p".into()),
            languages: english.to_vec(),
            ..Binge::default()
        };
        let dub = Offer {
            languages: &russian,
            ..offer(Some("torrentio|1080p"), None, Some("1080p"))
        };
        let original = Offer {
            languages: &english,
            ..dub
        };
        assert_eq!(
            pick_binge(&binge, &[dub, original]),
            Some((1, BingeMatch::SameGroup))
        );
        assert_eq!(pick_binge(&binge, &[dub]), None);
    }

    #[test]
    fn falls_back_to_the_same_resolution_and_language() {
        let italian = vec!["it".to_owned()];
        let english = vec!["en".to_owned()];
        let multi = vec!["multi".to_owned()];
        let binge = Binge {
            release_group: Some("NTb".into()),
            quality: Some("1080p".into()),
            languages: italian.clone(),
            codec: Some("hevc".into()),
            ..Binge::default()
        };
        let with = |quality, languages: &'static [String], codec, seeders| Offer {
            languages,
            codec,
            seeders,
            ..offer(None, Some("Other"), quality)
        };
        let english: &'static [String] = english.leak();
        let italian: &'static [String] = italian.leak();
        let multi: &'static [String] = multi.leak();
        let offers = [
            with(Some("1080p"), english, Some("hevc"), Some(90)),
            with(Some("1080p"), italian, Some("avc"), Some(0)),
            with(Some("1080p"), italian, Some("avc"), Some(5)),
            with(Some("1080p"), italian, Some("hevc"), Some(3)),
        ];
        // Same resolution and language, same codec first; dead and English ones never.
        assert_eq!(
            pick_binge(&binge, &offers),
            Some((3, BingeMatch::SameQuality))
        );
        assert_eq!(
            pick_binge(&binge, &offers[..3]),
            Some((2, BingeMatch::SameQuality))
        );
        assert_eq!(pick_binge(&binge, &offers[..2]), None);
        // A multi-audio release carries the language too.
        let dual = [with(Some("720p"), multi, None, None)];
        assert_eq!(pick_binge(&binge, &dual), Some((0, BingeMatch::Nearest)));
        // Nothing known about the release: the best healthy in the original language.
        let unknown = Binge::default();
        assert_eq!(
            pick_binge(&unknown, &offers),
            Some((0, BingeMatch::Nearest))
        );
    }

    #[test]
    fn matches_audio_languages() {
        let v = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(languages_match(&v(&[]), &v(&[])));
        assert!(languages_match(&v(&[]), &v(&["en"])));
        assert!(!languages_match(&v(&[]), &v(&["it"])));
        assert!(languages_match(&v(&["it"]), &v(&["en", "it"])));
        assert!(!languages_match(&v(&["it"]), &v(&[])));
        assert!(languages_match(&v(&["it"]), &v(&["multi"])));
        assert!(languages_match(&v(&["multi"]), &v(&[])));
    }

    #[test]
    fn the_next_episode_waits_for_all_of_the_one_being_watched() {
        let watching = Watched {
            left: 360_000_000,
            on_screen: true,
            seen: 0.02,
            behind: false,
            peers: 25,
        };
        assert!(watched_comes_first(&watching));
        assert!(!watched_comes_first(&Watched {
            left: 0,
            ..watching
        }));
        let ending = Watched {
            seen: 0.9,
            ..watching
        };
        assert!(!watched_comes_first(&ending), "time for the next opening");
        assert!(watched_comes_first(&Watched {
            behind: true,
            ..ending
        }));
        let left = Watched {
            on_screen: false,
            ..watching
        };
        assert!(watched_comes_first(&left), "left halfway");
        assert!(!watched_comes_first(&Watched { peers: 0, ..left }));
    }

    #[test]
    fn yields_bandwidth_while_playback_starts_or_stalls() {
        assert!(yield_prefetch(true, false, false, None));
        assert!(yield_prefetch(false, true, false, None));
        assert!(yield_prefetch(false, false, true, None));
        assert!(yield_prefetch(false, false, false, Some(5.0)));
        let recovered = Some(PREFETCH_RECOVER_SECS);
        assert!(!yield_prefetch(false, false, false, recovered));
        assert!(!yield_prefetch(false, false, false, None));
    }

    #[test]
    fn a_slow_video_with_little_buffered_is_behind_until_it_caught_up() {
        let bitrate = 500_000.0;
        assert!(falls_behind(false, 10.0, 300_000.0, bitrate));
        assert!(!falls_behind(false, 10.0, 600_000.0, bitrate), "keeps up");
        assert!(!falls_behind(false, 60.0, 0.0, bitrate), "plenty buffered");
        assert!(falls_behind(true, 25.0, 550_000.0, bitrate), "not safe yet");
        assert!(!falls_behind(true, 25.0, 700_000.0, bitrate));
        assert!(!falls_behind(true, 40.0, 300_000.0, bitrate));
    }

    #[test]
    fn picks_the_video_for_an_episode() {
        use crate::episode::{EpisodeNumber, VideoFile};
        let video = |file_id, number: Option<(u32, u32)>, len| VideoFile {
            file_id,
            path: format!("v{file_id}.mkv"),
            len,
            number: number.map(|(season, episode)| EpisodeNumber { season, episode }),
        };
        let pack = [
            video(0, Some((1, 1)), 12),
            video(1, Some((1, 2)), 10),
            video(2, None, 1),
        ];
        assert_eq!(pick_video(&pack, None, "1:2").map(|v| v.file_id), Some(1));
        assert_eq!(
            pick_video(&pack, Some(2), "1:2").map(|v| v.file_id),
            Some(2)
        );
        // A pack without the episode is never played as it.
        assert_eq!(pick_video(&pack, None, "1:5"), None);
        assert_eq!(pick_video(&[], None, "1:5"), None);
        // One unnumbered video is the episode; a movie is the biggest file.
        let single = [video(4, None, 7)];
        assert_eq!(pick_video(&single, None, "3:3").map(|v| v.file_id), Some(4));
        assert_eq!(pick_video(&pack, None, "movie").map(|v| v.file_id), Some(0));

        assert_eq!(kept_after_stream(&pack, 1), BTreeSet::from([0, 1]));
        assert_eq!(kept_after_stream(&pack, 2), BTreeSet::from([2]));
        assert_eq!(kept_after_stream(&single, 4), BTreeSet::from([4]));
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

    #[test]
    fn debrid_releases_leave_the_account_after_half_a_day() {
        let added = 1_000;
        assert!(!debrid_expired(added, added + 3600, false));
        assert!(debrid_expired(added, added + DEBRID_KEEP_SECS, false));
        // Never while it plays, and a clock gone backwards keeps it.
        assert!(!debrid_expired(added, added + DEBRID_KEEP_SECS * 3, true));
        assert!(!debrid_expired(added, 0, false));
    }

    #[test]
    fn shuffle_never_repeats_the_episode_playing() {
        for seed in 0..50 {
            let pick = shuffle_pick(5, Some(2), seed);
            assert!(pick.is_some_and(|p| p < 5 && p != 2), "{pick:?}");
        }
        assert_eq!(shuffle_pick(1, Some(0), 7), None);
        assert_eq!(shuffle_pick(0, None, 7), None);
        assert_eq!(shuffle_pick(3, None, 4), Some(1));
        // Every other episode can come up.
        let seen: std::collections::BTreeSet<_> = (0..20)
            .filter_map(|s| shuffle_pick(4, Some(0), s))
            .collect();
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), vec![1, 2, 3]);
    }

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
                pieces: aligned(file_id),
            })
            .collect()
    }

    /// Ten pieces per file, none shared.
    fn aligned(file_id: usize) -> (u32, u32) {
        let start = u32::try_from(file_id).unwrap_or(0) * 10;
        (start, start + 10)
    }

    /// Like `show`, but each file's last piece is the next one's first.
    fn show_sharing(watched: &[usize], count: usize) -> Vec<EpisodeState> {
        let mut eps = show(watched, count);
        for e in &mut eps {
            e.pieces.1 += 1;
        }
        eps
    }

    #[test]
    fn keeps_a_watched_file_while_the_next_one_needs_their_shared_piece() {
        // Watching 2; 0 and 1 are watched. 1 shares a piece with 2, 0 with 1 only.
        let p = plan(&show_sharing(&[0, 1], 10), Some(2), POLICY);
        assert_eq!(p.download, set(&[2, 3, 4]));
        assert_eq!(p.delete, set(&[0]));
        // Once 2 is watched and 3 plays, 1 goes and 2 stays for 3.
        let p = plan(&show_sharing(&[0, 1, 2], 10), Some(3), POLICY);
        assert_eq!(p.delete, set(&[0, 1]));
        // Unknown pieces share nothing.
        let mut eps = show_sharing(&[0, 1], 10);
        eps[1].pieces = (0, 0);
        assert_eq!(plan(&eps, Some(2), POLICY).delete, set(&[0, 1]));
    }

    #[test]
    fn keeps_a_watched_file_while_a_downloaded_next_one_is_unwatched() {
        // Nothing plays; 0 and 1 are watched and 2, unwatched, is already on disk
        // but nothing is downloading ahead of it: 1 still stays for 2.
        let policy = Policy {
            lookahead: 0,
            delete_watched: true,
        };
        let p = plan(&show_sharing(&[0, 1], 10), None, policy);
        assert_eq!(p.download, set(&[2]));
        assert_eq!(p.delete, set(&[0]));
        // Watched out of order: 5 is watched but 4 and 6 are not, so 5 stays.
        let p = plan(&show_sharing(&[5], 10), Some(1), POLICY);
        assert!(!p.delete.contains(&5));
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
                .map(|(file_id, &watched)| {
                    let start = u32::try_from(file_id).unwrap_or(0) * 10;
                    EpisodeState { file_id, watched, deleted: false, pieces: (start, start + 11) }
                })
                .collect();
            let p = plan(&eps, playing, Policy { lookahead, delete_watched: true });
            proptest::prop_assert!(p.download.is_disjoint(&p.delete));
            // Nothing deleted shares a piece with something downloading or unwatched.
            for d in &p.delete {
                for n in &eps {
                    if p.download.contains(&n.file_id) || !n.watched {
                        proptest::prop_assert!(!eps[*d].shares_a_piece(n));
                    }
                }
            }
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
            buffer_ahead: 60.0,
            peers: 0,
        };
        assert_eq!(stalled(&fresh), None);
        let no_metadata = StreamWatch {
            since_start: secs(60),
            idle_for: secs(60),
            ..fresh
        };
        assert_eq!(stalled(&no_metadata), Some(Stall::NoMetadata));
        let loaded = StreamWatch {
            since_start: secs(200),
            has_metadata: true,
            idle_for: secs(89),
            ..fresh
        };
        assert_eq!(stalled(&loaded), None, "a minute still buffered");
        let dead = StreamWatch {
            idle_for: secs(90),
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
    fn a_slow_start_gets_proper_time() {
        let secs = std::time::Duration::from_secs;
        let starting = StreamWatch {
            since_start: secs(100),
            has_metadata: true,
            idle_for: secs(29),
            complete: false,
            waiting_on_viewer: false,
            buffer_ahead: 0.0,
            peers: 0,
        };
        let idle = |idle_for, peers| {
            stalled(&StreamWatch {
                idle_for: secs(idle_for),
                peers,
                ..starting
            })
        };
        assert_eq!(idle(29, 0), None, "someone may still turn up");
        assert_eq!(idle(30, 0), Some(Stall::NoData), "nobody is there");
        assert_eq!(idle(59, 1), None, "waiting its turn with a peer");
        assert_eq!(idle(60, 1), Some(Stall::NoData));
        let no_file_list = |since_start| {
            stalled(&StreamWatch {
                since_start: secs(since_start),
                has_metadata: false,
                ..starting
            })
        };
        assert_eq!(no_file_list(59), None, "the file list may still come");
        assert_eq!(no_file_list(60), Some(Stall::NoMetadata));
    }

    #[test]
    fn waits_longer_the_more_is_buffered() {
        assert_eq!(stall_timeout(0.0, 0), QUIET_ALONE);
        assert_eq!(stall_timeout(-3.0, 0), QUIET_ALONE);
        assert_eq!(stall_timeout(0.0, 3), QUIET_WITH_PEERS);
        assert_eq!(
            stall_timeout(15.0, 0),
            QUIET_ALONE + std::time::Duration::from_secs(15)
        );
        assert_eq!(stall_timeout(600.0, 3), STALL_TIMEOUT);
    }

    #[test]
    fn a_freeze_spares_any_swarm_that_still_delivers() {
        let freeze = |frozen_for, idle_for, peers| Freeze {
            frozen_for,
            idle_for,
            peers,
        };
        assert!(!switch_on_freeze(&freeze(5.0, 60.0, 0)), "just froze");
        assert!(!switch_on_freeze(&freeze(29.0, 29.0, 0)));
        assert!(switch_on_freeze(&freeze(30.0, 30.0, 0)), "nobody is there");
        assert!(!switch_on_freeze(&freeze(45.0, 45.0, 2)), "peers may send");
        assert!(switch_on_freeze(&freeze(60.0, 60.0, 2)));
        assert!(!switch_on_freeze(&freeze(90.0, 1.0, 1)), "slow, but coming");
        assert!(
            switch_on_freeze(&freeze(FREEZE_MAX_SECS, 0.0, 1)),
            "waited enough"
        );
    }

    #[test]
    fn smooths_the_download_rate() {
        assert!((smoothed_rate(0.0, 1000.0) - 300.0).abs() < 1e-9);
        assert!((smoothed_rate(1000.0, 1000.0) - 1000.0).abs() < 1e-9);
        assert!((smoothed_rate(1000.0, 0.0) - 700.0).abs() < 1e-9);
    }

    #[test]
    fn fetches_around_the_resume_point_first() {
        const MIB: u64 = 1024 * 1024;
        let len = 1000 * MIB;
        // From the start: nothing extra.
        assert_eq!(resume_window(len, 5.0, Some(2700.0)), None);
        // Half way through, by the remembered duration.
        let window = resume_window(len, 1350.0, Some(2700.0)).unwrap_or_default();
        assert!(window.contains(&(500 * MIB)));
        assert_eq!(window.start, 500 * MIB - 4 * MIB);
        assert_eq!(window.end, 500 * MIB + 8 * MIB);
        // Near the end it stops at the file's end.
        let window = resume_window(len, 2699.0, Some(2700.0)).unwrap_or_default();
        assert_eq!(window.end, len);
        // Without a duration, the estimate still lands inside the file.
        let window = resume_window(len, 600.0, None).unwrap_or_default();
        assert!(window.start > 0 && window.end <= len);

        // A resume waits for a little of that window too, never the whole of it.
        let start = race_start_bytes(len, 2 * MIB);
        assert!(race_ready(start.buffer, start, 0, 0));
        assert!(!race_ready(start.buffer, start, 0, 12 * MIB));
        assert!(!race_ready(start.buffer, start, MIB, 12 * MIB));
        assert!(race_ready(start.buffer, start, RACE_START_CAP, 12 * MIB));
        // Bytes past a gap don't count.
        assert!(!race_ready(start.buffer - 1, start, RACE_START_CAP, 0));
    }

    #[test]
    fn the_wait_ends_once_the_rest_comes_in_in_time() {
        const MIB: u64 = 1024 * 1024;
        // 900 MiB at 0.45 MiB a second (0.5 counted a bit lower) take 2,000 s.
        let rate = 0.5 * 1024.0 * 1024.0;
        assert_eq!(wait_to_finish(900 * MIB, rate, 1_800.0), Some(200));
        assert_eq!(wait_to_finish(900 * MIB, rate, 2_500.0), Some(0));
        assert_eq!(wait_to_finish(0, 0.0, 10.0), Some(0), "all here");
        assert_eq!(wait_to_finish(MIB, 0.0, 10.0), None);
        let behind = Some(Duration::from_secs(12));
        assert!(offers_wait(behind, Some(200)));
        assert!(offers_wait(behind, None));
        assert!(!offers_wait(behind, Some(5)), "not worth asking");
        assert!(!offers_wait(Some(Duration::from_secs(2)), Some(200)));
        assert!(!offers_wait(None, Some(200)));
    }

    #[test]
    fn a_version_is_left_only_shortly_before_a_piece_nobody_has() {
        let long = Duration::from_secs(130);
        assert!(leave_before_gap(40.0, long));
        assert!(!leave_before_gap(600.0, long), "far off: somebody may come");
        assert!(!leave_before_gap(40.0, Duration::from_secs(20)));
        assert_eq!(byte_at(50.0, 100.0, 1_000), 500);
        assert!((secs_at(500, 100.0, 1_000) - 50.0).abs() < 1e-9);
        assert!(switch_notice(Stall::NoMetadata, 0).starts_with("Nobody is sharing"));
        assert!(switch_notice(Stall::NoData, 3).contains("stopped responding"));
    }

    #[test]
    fn the_wait_comes_from_what_is_missing_and_the_speed() {
        const MIB: u64 = 1024 * 1024;
        let start = race_start_bytes(700 * MIB, 2 * MIB);
        assert_eq!(race_missing(start.buffer, start, 0, 0), 0);
        assert_eq!(race_missing(start.buffer - 10, start, 0, 0), 10);
        assert_eq!(
            race_missing(start.buffer, start, MIB, 90 * MIB),
            RACE_START_CAP - MIB
        );
        assert_eq!(wait_secs(MIB, 100.0 * 1024.0), Some(11));
        assert_eq!(wait_secs(0, 50_000.0), Some(0));
        assert_eq!(wait_secs(MIB, 0.0), None, "nothing arrives");
        assert_eq!(wait_secs(u64::MAX, 50_000.0), None, "no useful number");
    }

    #[test]
    fn the_next_episode_is_warmed_late_in_this_one() {
        let len = 1_350_000_000; // 500 kB/s over 45 minutes: 15 MB for 30 s.
        assert!(!next_needs_warming(1000.0, 2700.0, 0, len), "too early");
        assert!(next_needs_warming(2400.0, 2700.0, 0, len));
        assert!(next_needs_warming(2400.0, 2700.0, 14_000_000, len));
        assert!(!next_needs_warming(2400.0, 2700.0, 15_000_000, len));
        assert!(!next_needs_warming(2400.0, 0.0, 0, len), "length unknown");
        // A tiny file only needs itself.
        assert!(!next_needs_warming(2400.0, 2700.0, 1000, 1000));
    }

    #[test]
    fn the_play_head_reads_ahead_by_bitrate_and_background_reads_by_range() {
        const MIB: u64 = 1024 * 1024;
        // 1.35 GB over 45 minutes is 15 MB for 30 s: the floor.
        assert_eq!(play_readahead(1_350_000_000), READAHEAD_MIN);
        // 13.5 GB: 150 MB.
        assert_eq!(play_readahead(13_500_000_000), 150_000_000);
        assert_eq!(play_readahead(60_000_000_000), READAHEAD_MAX);
        assert_eq!(play_readahead(0), READAHEAD_MIN);
        assert_eq!(range_readahead(2 * MIB), 2 * MIB);
        assert_eq!(range_readahead(500 * MIB), READAHEAD_MIN);
        assert_eq!(range_readahead(0), 1);
    }

    #[test]
    fn only_a_dead_swarm_is_blocked() {
        assert_eq!(stall_verdict(Stall::NoMetadata, 0), StallVerdict::Block);
        assert_eq!(stall_verdict(Stall::NoMetadata, 3), StallVerdict::Block);
        assert_eq!(stall_verdict(Stall::NoData, 0), StallVerdict::Block);
        assert_eq!(stall_verdict(Stall::NoData, 4), StallVerdict::Demote);
    }

    #[test]
    fn a_standby_waits_a_minute_and_rests_once_the_winner_is_well_ahead() {
        assert_eq!(standby_action(5.0, Some(0.8)), StandbyAction::Keep);
        assert_eq!(standby_action(5.0, Some(1.2)), StandbyAction::Keep);
        assert_eq!(standby_action(5.0, Some(1.6)), StandbyAction::Pause);
        assert_eq!(standby_action(STANDBY_SECS, Some(0.5)), StandbyAction::Drop);
        assert_eq!(standby_action(5.0, None), StandbyAction::Drop);
    }

    #[test]
    fn the_fastest_ready_source_wins_after_a_short_grace() {
        let bitrate = 500_000.0;
        let slow = race_score(300_000.0, bitrate, 40, Some(900));
        let fast = race_score(1_500_000.0, bitrate, 5, None);
        assert!(fast > slow, "{fast} vs {slow}");
        // Peers and seeders only break ties.
        assert!(race_score(bitrate, bitrate, 20, None) > race_score(bitrate, bitrate, 2, None));
        assert!(race_score(bitrate, bitrate, 2, Some(100)) > race_score(bitrate, bitrate, 2, None));
        // Rates far past the bitrate are all as good.
        let huge = race_score(50_000_000.0, bitrate, 0, None);
        assert!((huge - race_score(2_000_000.0, bitrate, 0, None)).abs() < f64::EPSILON);
        assert!(race_score(1.0, 0.0, 0, None).abs() < f64::EPSILON);

        assert_eq!(race_winner(&[], 5.0, false), None);
        // Others still loading get a second.
        assert_eq!(race_winner(&[(2, 1.0)], 0.4, true), None);
        assert_eq!(race_winner(&[(2, 1.0)], RACE_GRACE_SECS, true), Some(2));
        // With nothing else loading there's no reason to wait.
        assert_eq!(race_winner(&[(2, 1.0)], 0.0, false), Some(2));
        assert_eq!(
            race_winner(&[(0, 1.0), (1, 3.0), (2, 2.0)], 2.0, true),
            Some(1)
        );
        assert_eq!(race_winner(&[(0, 2.0), (1, 2.0)], 2.0, false), Some(0));
    }

    #[test]
    fn silent_sources_make_room_and_a_race_always_ends() {
        assert_eq!(race_room(3, 0), 0);
        assert_eq!(race_room(1, 0), 2, "a later search reply fills the rest");
        assert_eq!(race_room(3, 3), 3);
        assert_eq!(race_room(6, 6), 2, "never more than eight at once");
        assert_eq!(race_room(8, 8), 0);
        assert!(!race_lost(0, None, true), "a search is still running");
        assert!(race_lost(0, None, false));
        assert!(!race_lost(3, Some(30.0), false), "slow ones get their time");
        assert!(race_lost(3, Some(RACE_GIVE_UP_SECS), false));
        assert!(!race_lost(3, None, false), "one of them has its file list");
    }

    #[test]
    fn race_policy_caps_candidates_and_sizes_the_start() {
        assert_eq!(race_candidate_count(0), 0);
        assert_eq!(race_candidate_count(2), 2);
        assert_eq!(race_candidate_count(8), 3);

        let est = estimated_bitrate_bps(1_350_000_000, Some(2700.0));
        assert!((est - 500_000.0).abs() < 1.0);

        // A 1 GB episode: the headers plus about a second (~370 kB) of video.
        let start = race_start_bytes(1_000_000_000, 2 * 1024 * 1024);
        assert_eq!(start.headers, RACE_HEADER_CAP);
        assert_eq!(start.buffer, RACE_HEADER_CAP + 370_370);
        // A 60 GB remux is capped.
        assert_eq!(
            race_start_bytes(60_000_000_000, 2 << 20).buffer,
            RACE_START_CAP
        );
        let tiny = race_start_bytes(100_000, 50_000);
        assert_eq!(
            tiny,
            RaceStart {
                headers: 50_000,
                buffer: 100_000
            }
        );
        assert_eq!(race_start_bytes(0, 0).buffer, 0);

        assert!((percent_of(5, 10) - 50.0).abs() < f32::EPSILON);
        assert!((percent_of(20, 10) - 100.0).abs() < f32::EPSILON);
        assert!((percent_of(0, 0) - 100.0).abs() < f32::EPSILON);

        let (head, tail) = head_tail_bytes(1_000_000_000);
        assert_eq!(head, 2 * 1024 * 1024);
        assert_eq!(tail, 1024 * 1024);
    }
}

#[cfg(test)]
mod download_tests {
    use super::*;

    fn ep(key: &str, aired: Option<i64>, watched: bool, held: bool) -> Airing<'_> {
        Airing {
            key,
            aired,
            watched,
            held,
        }
    }

    #[test]
    fn a_season_download_takes_its_aired_unwatched_episodes() {
        let episodes = [
            (1, ep("1:1", Some(10), true, false)),
            (1, ep("1:2", Some(11), false, true)),
            (1, ep("1:3", None, false, false)),
            (2, ep("2:1", Some(20), false, false)),
            (2, ep("2:2", Some(99), false, false)),
        ];
        assert_eq!(to_download(&episodes, 50, GrabScope::Season(1)), ["1:3"]);
        // 2:2 has not aired.
        assert_eq!(to_download(&episodes, 50, GrabScope::Season(2)), ["2:1"]);
        assert_eq!(to_download(&episodes, 50, GrabScope::Season(3)).len(), 0);
    }

    #[test]
    fn next_n_counts_from_the_last_watched_and_passes_over_held_ones() {
        let episodes = [
            (1, ep("1:1", Some(1), true, false)),
            (1, ep("1:2", Some(2), false, true)),
            (1, ep("1:3", Some(3), false, false)),
            (1, ep("1:4", Some(4), false, false)),
            (1, ep("1:5", Some(99), false, false)),
        ];
        assert_eq!(to_download(&episodes, 10, GrabScope::Next(1)), ["1:3"]);
        assert_eq!(
            to_download(&episodes, 10, GrabScope::Next(9)),
            ["1:3", "1:4"]
        );
        // Nothing watched: from the first.
        let fresh = [(1, ep("1:1", Some(1), false, false))];
        assert_eq!(to_download(&fresh, 10, GrabScope::Next(1)), ["1:1"]);
    }

    #[test]
    fn an_episode_asked_for_is_fetched_however_far_ahead() {
        let states: Vec<EpisodeState> = (0..10)
            .map(|file_id| EpisodeState {
                file_id,
                watched: file_id == 8,
                deleted: file_id == 7,
                pieces: (0, 0),
            })
            .collect();
        let policy = Policy {
            lookahead: 3,
            delete_watched: true,
        };
        let mut p = plan(&states, None, policy);
        assert_eq!(p.download, BTreeSet::from([0, 1, 2, 3]));
        add_asked(&mut p, &states, &BTreeSet::from([5, 7, 8, 9]));
        assert_eq!(p.download, BTreeSet::from([0, 1, 2, 3, 5, 9]));
    }

    #[test]
    fn estimates_from_what_is_known_else_running_time() {
        assert_eq!(estimate_bytes(&[1_000, 3_000, 0], None, 2), 4_000);
        assert_eq!(estimate_bytes(&[], Some(20), 1), 20 * BYTES_PER_MINUTE);
        assert_eq!(estimate_bytes(&[], None, 2), 90 * BYTES_PER_MINUTE);
        assert!(fits_on_disk(None, u64::MAX));
        assert!(fits_on_disk(Some(DISK_RESERVE + 10), 10));
        assert!(!fits_on_disk(Some(DISK_RESERVE + 10), 11));
        assert!(has_free_space(Some(12_000_000_000), 10, 2_000_000_000));
        assert!(!has_free_space(Some(11_000_000_000), 10, 2_000_000_000));
        assert!(has_free_space(None, 100, u64::MAX));
        assert_eq!(best_copy(&[]), None);
        assert_eq!(
            best_copy(&[
                CopyKind::Stream,
                CopyKind::Debrid,
                CopyKind::DownloadedTorrent,
                CopyKind::Server,
            ]),
            Some(3)
        );
        assert_eq!(
            best_copy(&[CopyKind::Server, CopyKind::LocalFile, CopyKind::Debrid]),
            Some(1)
        );
    }

    #[test]
    fn the_queue_runs_the_first_ones_and_anything_playing() {
        let q = |id, paused, busy, wants| Queued {
            id,
            paused,
            busy,
            wants,
        };
        let queue = [
            q("done", false, false, false),
            q("a", false, false, true),
            q("paused", true, false, true),
            q("b", false, false, true),
            q("c", false, false, true),
            q("playing", true, true, true),
        ];
        let run = downloads_to_run(&queue, 2);
        assert_eq!(
            run.into_iter().collect::<Vec<_>>(),
            ["a", "b", "done", "playing"]
        );
        let all = downloads_to_run(&queue, 0);
        assert!(all.contains("c") && !all.contains("paused"));
    }

    #[test]
    fn reminders_come_due_once_aired() {
        let reminders = [("1:1", Some(10)), ("1:2", Some(11)), ("1:3", None)];
        assert_eq!(due_reminders(&reminders, 10), ["1:1"]);
        assert_eq!(due_reminders(&reminders, 99), ["1:1", "1:2"]);
    }

    #[test]
    fn offline_expiry_warns_a_day_ahead() {
        assert_eq!(offline_state(None, 5), OfflineState::Kept);
        assert_eq!(offline_state(Some(100_000), 0), OfflineState::Kept);
        assert_eq!(
            offline_state(Some(80_000), 0),
            OfflineState::ExpiresSoon(80_000)
        );
        assert_eq!(offline_state(Some(10), 10), OfflineState::Expired);
        assert_eq!(expires_label(3 * 86_400 + 5, 0), "Expires in 3 days");
        assert_eq!(expires_label(30 * 3600, 0), "Expires in 30 h");
        assert_eq!(expires_label(3700, 0), "Expires in 1 h");
        assert_eq!(expires_label(61, 0), "Expires in 2 min");
        assert_eq!(expires_label(5, 9), "Expired");
    }

    #[test]
    fn previously_on_triggers_after_seven_days() {
        let week = 7 * 86_400;
        assert!(!show_previously(0, week * 2));
        assert!(!show_previously(100, 100 + week));
        assert!(show_previously(100, 100 + week + 1));
    }

    #[test]
    fn vpn_guard_state_machine_pauses_and_resumes_cleanly() {
        use super::{VpnAction, VpnState, vpn_action};

        assert_eq!(vpn_action(VpnState::Running, true, true), VpnAction::None);
        assert_eq!(vpn_action(VpnState::Running, true, false), VpnAction::Pause);
        assert_eq!(
            vpn_action(VpnState::PausedByVpn, true, false),
            VpnAction::None
        );
        assert_eq!(
            vpn_action(VpnState::PausedByVpn, true, true),
            VpnAction::Resume
        );
        // Disabling the guard while paused resumes downloads.
        assert_eq!(
            vpn_action(VpnState::PausedByVpn, false, false),
            VpnAction::Resume
        );
        assert_eq!(vpn_action(VpnState::Running, false, false), VpnAction::None);
    }

    #[test]
    fn schedule_window_handles_daytime_and_overnight_wraps() {
        use super::{can_background_download, in_schedule_window};
        use crate::library::DownloadSchedule;

        assert!(in_schedule_window(None, 14));

        let day = Some(DownloadSchedule {
            start_hour: 9,
            end_hour: 17,
        });
        assert!(!in_schedule_window(day, 8));
        assert!(in_schedule_window(day, 9));
        assert!(in_schedule_window(day, 16));
        assert!(!in_schedule_window(day, 17));

        let night = Some(DownloadSchedule {
            start_hour: 23,
            end_hour: 6,
        });
        assert!(!in_schedule_window(night, 22));
        assert!(in_schedule_window(night, 23));
        assert!(in_schedule_window(night, 0));
        assert!(in_schedule_window(night, 5));
        assert!(!in_schedule_window(night, 6));

        let all_day = Some(DownloadSchedule {
            start_hour: 5,
            end_hour: 5,
        });
        assert!(in_schedule_window(all_day, 12));

        assert!(!can_background_download(None, 12, true, true));
        assert!(can_background_download(None, 12, false, true));
        assert!(can_background_download(day, 12, true, false));
        assert!(!can_background_download(day, 20, true, false));
    }

    #[test]
    fn seeding_policy_stops_only_when_finished_and_limit_reached() {
        use super::should_stop_seeding;
        use crate::library::SeedingPolicy;

        assert!(!should_stop_seeding(
            SeedingPolicy::Off,
            true,
            10_000,
            1_000,
            100_000
        ));
        assert!(!should_stop_seeding(
            SeedingPolicy::UntilRatio(1.0),
            false,
            2_000,
            1_000,
            0
        ));
        assert!(!should_stop_seeding(
            SeedingPolicy::UntilRatio(1.5),
            true,
            1_400,
            1_000,
            0
        ));
        assert!(should_stop_seeding(
            SeedingPolicy::UntilRatio(1.5),
            true,
            1_500,
            1_000,
            0
        ));
        assert!(!should_stop_seeding(
            SeedingPolicy::ForHours(2),
            true,
            0,
            1_000,
            7_199
        ));
        assert!(should_stop_seeding(
            SeedingPolicy::ForHours(2),
            true,
            0,
            1_000,
            7_200
        ));
    }

    #[test]
    fn a_silent_direct_link_is_reloaded_renewed_and_then_replaced() {
        let silent = Duration::from_secs(20);
        assert_eq!(direct_stall(Duration::from_secs(19), 0), None);
        assert_eq!(direct_stall(silent, 0), Some(DirectStall::Reload));
        assert_eq!(direct_stall(silent, 1), Some(DirectStall::FreshLink));
        assert_eq!(direct_stall(silent, 2), Some(DirectStall::NextSource));
    }

    #[test]
    fn a_torrent_that_cannot_start_is_tried_less_and_less_and_then_left() {
        assert_eq!(revive_wait(1), Some(Duration::from_secs(30)));
        assert_eq!(revive_wait(4), Some(Duration::from_secs(120)));
        assert_eq!(revive_wait(8), None);
    }
}
