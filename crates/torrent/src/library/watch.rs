//! What to watch next in a title: the order of its videos, the one to resume and
//! the one after the last finished. Pure functions over the saved library.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use super::{Download, MOVIE_KEY, Title, TitleKind, parse_episode_key};

/// Where a title picks up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpNext {
    /// A video started and not finished: resume it.
    Resume(String),
    /// The video after the last one finished.
    Next(String),
}

impl UpNext {
    /// The video key either way.
    #[must_use]
    pub fn key(&self) -> &str {
        match self {
            Self::Resume(key) | Self::Next(key) => key,
        }
    }
}

/// Every video key known for `title`, in watch order: episodes from its metadata,
/// from its downloads and from its progress. Season 0 (specials) is left out unless
/// it was downloaded or played.
#[must_use]
pub fn watch_order<'a>(
    title: &Title,
    downloads: impl IntoIterator<Item = &'a Download>,
) -> Vec<String> {
    if title.kind == TitleKind::Movie {
        return vec![MOVIE_KEY.to_owned()];
    }
    let mut keys: BTreeSet<String> = title.progress.keys().cloned().collect();
    if let Some(meta) = &title.metadata {
        keys.extend(
            meta.episodes
                .iter()
                .filter(|e| e.season > 0)
                .map(|e| super::episode_key(e.season, e.episode)),
        );
    }
    for download in downloads {
        keys.extend(download.episodes.values().cloned());
        keys.extend(download.overrides.values().cloned());
    }
    keys.remove(MOVIE_KEY);
    let mut keys: Vec<String> = keys.into_iter().collect();
    keys.sort_by(|a, b| compare_keys(a, b));
    keys
}

/// Episodes by season then number, then unnumbered files by index, then anything else.
fn compare_keys(a: &str, b: &str) -> Ordering {
    fn rank(key: &str) -> (u8, u64, u64) {
        if let Some((season, episode)) = parse_episode_key(key) {
            (0, u64::from(season), u64::from(episode))
        } else if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse().ok()) {
            (1, n, 0)
        } else {
            (2, 0, 0)
        }
    }
    rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
}

/// Where `title` picks up, given its videos in watch `order`.
///
/// The most recently played video decides: unfinished means resume it; finished
/// means the first unwatched video after it. A title never played, or finished to
/// the end, has nothing up next.
#[must_use]
pub fn up_next(title: &Title, order: &[String]) -> Option<UpNext> {
    let (key, latest) = title
        .progress
        .iter()
        .filter(|(_, p)| p.last_watched_at > 0 || p.watched || p.position_secs > 0.0)
        .max_by_key(|(_, p)| p.last_watched_at)?;
    if latest.in_progress() {
        return Some(UpNext::Resume(key.clone()));
    }
    if !latest.finished() {
        return None;
    }
    let at = order.iter().position(|k| k == key)?;
    order[at + 1..]
        .iter()
        .find(|k| !title.progress.get(*k).is_some_and(|p| p.watched))
        .map(|k| UpNext::Next(k.clone()))
}

/// How many of the videos in `order` are watched.
#[must_use]
pub fn watched_count(title: &Title, order: &[String]) -> usize {
    order
        .iter()
        .filter(|k| title.progress.get(*k).is_some_and(|p| p.watched))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Progress;
    use crate::metadata::{EpisodeMeta, Metadata};

    fn series(progress: &[(&str, bool, f64, u64)], episodes: &[(u32, u32)]) -> Title {
        Title {
            id: "tt1".to_owned(),
            kind: TitleKind::Series,
            metadata: Some(Metadata {
                episodes: episodes
                    .iter()
                    .map(|&(season, episode)| EpisodeMeta {
                        season,
                        episode,
                        ..EpisodeMeta::default()
                    })
                    .collect(),
                ..Metadata::default()
            }),
            progress: progress
                .iter()
                .map(|&(key, watched, position_secs, last_watched_at)| {
                    (
                        key.to_owned(),
                        Progress {
                            watched,
                            position_secs,
                            duration_secs: 1_000.0,
                            last_watched_at,
                            sync: None,
                            on_trackers: 0,
                        },
                    )
                })
                .collect(),
            ..Title::default()
        }
    }

    #[test]
    fn order_sorts_numerically_and_skips_specials() {
        let title = series(&[], &[(0, 1), (2, 1), (1, 10), (1, 2)]);
        let download = Download {
            episodes: [(5, "f5".to_owned()), (3, "1:1".to_owned())].into(),
            ..Download::default()
        };
        assert_eq!(
            watch_order(&title, [&download]),
            ["1:1", "1:2", "1:10", "2:1", "f5"]
        );
    }

    #[test]
    fn a_film_has_one_video() {
        let title = Title {
            kind: TitleKind::Movie,
            ..Title::default()
        };
        assert_eq!(watch_order(&title, []), [MOVIE_KEY]);
    }

    #[test]
    fn unfinished_latest_is_resumed() {
        let title = series(
            &[("1:1", true, 0.0, 10), ("1:2", false, 300.0, 20)],
            &[(1, 1), (1, 2), (1, 3)],
        );
        let order = watch_order(&title, []);
        assert_eq!(
            up_next(&title, &order),
            Some(UpNext::Resume("1:2".to_owned()))
        );
    }

    #[test]
    fn finished_latest_moves_to_the_next_unwatched() {
        let title = series(
            &[
                ("1:1", true, 0.0, 10),
                ("1:2", true, 0.0, 30),
                ("1:3", true, 0.0, 5),
            ],
            &[(1, 1), (1, 2), (1, 3), (1, 4), (2, 1)],
        );
        let order = watch_order(&title, []);
        assert_eq!(
            up_next(&title, &order),
            Some(UpNext::Next("1:4".to_owned()))
        );
        assert_eq!(watched_count(&title, &order), 3);
    }

    #[test]
    fn stopped_in_the_credits_moves_to_the_next_episode() {
        // 1:2 stopped at 97% (length 1000) without being marked watched.
        let title = series(
            &[("1:1", true, 0.0, 10), ("1:2", false, 970.0, 20)],
            &[(1, 1), (1, 2), (1, 3)],
        );
        let order = watch_order(&title, []);
        assert_eq!(
            up_next(&title, &order),
            Some(UpNext::Next("1:3".to_owned()))
        );
    }

    #[test]
    fn crosses_into_the_next_season() {
        let title = series(&[("1:2", true, 0.0, 10)], &[(1, 1), (1, 2), (2, 1)]);
        let order = watch_order(&title, []);
        assert_eq!(
            up_next(&title, &order),
            Some(UpNext::Next("2:1".to_owned()))
        );
    }

    #[test]
    fn nothing_up_next_when_unplayed_or_finished() {
        let fresh = series(&[], &[(1, 1)]);
        assert_eq!(up_next(&fresh, &watch_order(&fresh, [])), None);
        let done = series(&[("1:1", true, 0.0, 10)], &[(1, 1)]);
        assert_eq!(up_next(&done, &watch_order(&done, [])), None);
    }
}
