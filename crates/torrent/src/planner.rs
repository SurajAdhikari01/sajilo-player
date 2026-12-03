//! Deciding which episodes to download ahead and which watched ones to delete.
//!
//! This is the "smart" part of the player, kept free of I/O so it is easy to test:
//! give it the episodes in watch order and what is playing, and it says which
//! files should be downloading and which can be removed from disk.

use std::collections::BTreeSet;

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

#[cfg(test)]
mod tests {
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
}
