//! Every episode of the series being watched, whichever torrent holds it. A
//! season often comes as one torrent per episode, so the one playing knows only
//! itself.

use torrent::controller::{EpisodeView, ShowView, Snapshot};
use torrent::library::episode_key;

/// Stands in for the file of an episode the playing torrent doesn't hold.
/// Playing it finds the copy on this computer, or else a stream.
pub(super) const ELSEWHERE: usize = usize::MAX;

fn number(e: &EpisodeView) -> Option<(u32, u32)> {
    e.season.zip(e.episode)
}

/// The other torrents of the title `show` belongs to.
fn others<'a>(snap: &'a Snapshot, show: &'a ShowView) -> impl Iterator<Item = &'a ShowView> {
    snap.shows
        .iter()
        .filter(|s| show.title_id.is_some() && s.title_id == show.title_id && s.id != show.id)
}

/// `show` with the episodes of the title's other torrents, and those that are
/// in none, from its details.
pub(super) fn whole_series(snap: &Snapshot, show: &ShowView) -> ShowView {
    let mut queue = show.clone();
    if !show.is_series {
        return queue;
    }
    for ep in others(snap, show).flat_map(|s| &s.episodes) {
        let Some(key) = number(ep) else { continue };
        let known = queue.episodes.iter_mut().find(|e| number(e) == Some(key));
        let Some(known) = known else {
            queue.episodes.push(elsewhere(ep));
            continue;
        };
        let watched = known.watched || ep.watched;
        let better = !ep.deleted && (known.deleted || known.downloaded < ep.downloaded);
        if better && !known.playing {
            *known = elsewhere(ep);
        }
        known.watched = watched;
    }
    let title = snap
        .detail
        .title
        .as_ref()
        .filter(|t| Some(&t.id) == show.title_id.as_ref());
    if let Some(title) = title
        && let Some(meta) = &title.metadata
        && let Some(template) = show.episodes.first()
    {
        for episode in &meta.episodes {
            let key = (episode.season, episode.episode);
            if queue.episodes.iter().any(|e| number(e) == Some(key)) {
                continue;
            }
            let seen = title.progress.get(&episode_key(key.0, key.1));
            queue.episodes.push(EpisodeView {
                file_name: episode.name.clone(),
                label: format!("S{:02}E{:02}", key.0, key.1),
                title: Some(episode.name.clone()),
                season: Some(key.0),
                episode: Some(key.1),
                still_url: episode.still_url.clone(),
                overview: None,
                runtime_mins: episode.runtime,
                aired: episode.aired.clone(),
                coming: episode.coming(),
                watched: seen.is_some_and(|p| p.watched),
                position_secs: seen.map_or(0.0, |p| p.position_secs),
                duration_secs: seen.map_or(0.0, |p| p.duration_secs),
                size: 0,
                downloaded: 0,
                deleted: false,
                pieces: Vec::new(),
                ..elsewhere(template)
            });
        }
    }
    if queue.episodes.len() > show.episodes.len() {
        queue.episodes.sort_by_key(|e| (e.season, e.episode));
    }
    queue
}

/// Where episode `key` of `show`'s series can be played from without looking for
/// it: a whole copy in any of its torrents. With `any`, one still being fetched
/// or already deleted will do.
pub(super) fn copy_of(
    snap: &Snapshot,
    show: &ShowView,
    key: (u32, u32),
    any: bool,
) -> Option<(String, usize)> {
    let whole = |e: &EpisodeView| !e.deleted && e.size > 0 && e.downloaded >= e.size;
    let copies = || {
        snap.shows
            .iter()
            .filter(|s| s.id == show.id || (show.title_id.is_some() && s.title_id == show.title_id))
            .flat_map(|s| s.episodes.iter().map(move |e| (s, e)))
            .filter(|(_, e)| number(e) == Some(key))
    };
    copies()
        .find(|(_, e)| whole(e))
        .or_else(|| copies().find(|(_, e)| any && !e.deleted))
        .or_else(|| copies().find(|_| any))
        .map(|(s, e)| (s.id.clone(), e.file_id))
}

fn elsewhere(ep: &EpisodeView) -> EpisodeView {
    EpisodeView {
        file_id: ELSEWHERE,
        playing: false,
        ..ep.clone()
    }
}

/// The episode after the one playing, in watch order: the download that holds
/// it, and its file there.
pub(super) fn next_episode(snap: &Snapshot) -> Option<(String, usize)> {
    let (show_id, file_id) = snap.now_playing.as_ref()?;
    // A movie's other files are extras, not what comes next.
    let show = snap
        .shows
        .iter()
        .find(|s| &s.id == show_id && s.is_series)?;
    let at = show.episodes.iter().position(|e| e.file_id == *file_id)?;
    let playing = show.episodes.get(at)?;
    let here = show.episodes.get(at + 1);
    let as_here = here.map(|e| (show_id.clone(), e.file_id));
    let Some((season, episode)) = number(playing) else {
        return as_here;
    };
    // The very next number in the same torrent: nothing can come between.
    if here.is_some_and(|e| !e.deleted && number(e) == Some((season, episode + 1))) {
        return as_here;
    }
    let queue = whole_series(snap, show);
    let next = queue
        .episodes
        .iter()
        .position(|e| number(e) == Some((season, episode)))
        .and_then(|at| queue.episodes.get(at + 1))
        .and_then(number)?;
    others(snap, show)
        .find_map(|s| {
            let e = s
                .episodes
                .iter()
                .find(|e| !e.deleted && number(e) == Some(next))?;
            Some((s.id.clone(), e.file_id))
        })
        .or_else(|| as_here.filter(|_| here.and_then(number) == Some(next)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(id: &str, episodes: &[(u32, u32, usize, bool)]) -> ShowView {
        ShowView {
            id: id.to_owned(),
            title_id: Some("tmdb:tv:1".to_owned()),
            is_series: true,
            episodes: episodes
                .iter()
                .map(|&(season, episode, file_id, watched)| EpisodeView {
                    file_id,
                    season: Some(season),
                    episode: Some(episode),
                    watched,
                    deleted: watched,
                    size: 10,
                    downloaded: 10,
                    ..EpisodeView::default()
                })
                .collect(),
            ..ShowView::default()
        }
    }

    /// A season one torrent, and season two as a torrent for each episode.
    fn snap(playing: (&str, usize)) -> Snapshot {
        Snapshot {
            shows: vec![
                show("one", &[(1, 1, 0, true), (1, 2, 1, false)]),
                show("two-1", &[(2, 1, 0, true)]),
                show("two-2", &[(2, 2, 0, false)]),
                show("two-3", &[(2, 3, 0, false)]),
            ],
            now_playing: Some((playing.0.to_owned(), playing.1)),
            ..Snapshot::default()
        }
    }

    #[test]
    fn the_list_holds_every_torrents_episodes() {
        let snap = snap(("two-2", 0));
        let playing = snap.shows.get(2).cloned().unwrap_or_default();
        let queue = whole_series(&snap, &playing);
        let listed: Vec<_> = queue
            .episodes
            .iter()
            .map(|e| (number(e), e.watched, e.file_id == ELSEWHERE))
            .collect();
        assert_eq!(
            listed,
            [
                (Some((1, 1)), true, true),
                (Some((1, 2)), false, true),
                (Some((2, 1)), true, true),
                (Some((2, 2)), false, false),
                (Some((2, 3)), false, true),
            ]
        );
    }

    #[test]
    fn a_copy_in_any_torrent_is_found() {
        let mut snap = snap(("two-2", 0));
        let playing = snap.shows.get(2).cloned().unwrap_or_default();
        let copy = |snap: &Snapshot, key, any| copy_of(snap, &playing, key, any);
        assert_eq!(copy(&snap, (1, 2), false), Some(("one".to_owned(), 1)));
        assert_eq!(copy(&snap, (2, 3), false), Some(("two-3".to_owned(), 0)));
        // Watched and deleted, or half fetched: only when nothing better is known.
        assert_eq!(copy(&snap, (2, 1), false), None);
        assert_eq!(copy(&snap, (2, 1), true), Some(("two-1".to_owned(), 0)));
        if let Some(e) = snap.shows.get_mut(3).and_then(|s| s.episodes.get_mut(0)) {
            e.downloaded = 5;
        }
        assert_eq!(copy(&snap, (2, 3), false), None);
        assert_eq!(copy(&snap, (2, 9), true), None);
    }

    #[test]
    fn next_goes_on_in_another_torrent() {
        let next = |show, file| next_episode(&snap((show, file)));
        assert_eq!(next("one", 0), Some(("one".to_owned(), 1)));
        assert_eq!(next("two-2", 0), Some(("two-3".to_owned(), 0)));
        assert_eq!(next("two-3", 0), None);
        // The one after was watched and deleted: it isn't jumped over.
        assert_eq!(next("one", 1), None);
    }
}
