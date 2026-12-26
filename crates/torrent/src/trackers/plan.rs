//! What to tell a tracking service next, and how what it knows joins the
//! library. Pure functions; the controller does the talking.

use std::collections::{HashMap, HashSet};

use super::{Ids, Outbox, Outgoing, Pulled, RemoteTitle, Service, merge_progress};
use crate::library::{
    Library, MOVIE_KEY, Progress, Title, TitleKind, episode_key, now_secs,
    profiles::DEFAULT_PROFILE_ID,
};

/// The most videos sent in one request.
const BATCH: usize = 200;

/// One request to a service.
#[derive(Debug, Clone, PartialEq)]
pub enum Errand {
    /// Take videos marked unwatched by hand out of the history.
    Unwatched(Vec<Outgoing>),
    /// Take titles off the watchlist.
    Unlisted(Vec<Outgoing>),
    /// Read what changed there; `full` reads everything again.
    Fetch {
        /// Everything, not only what is new.
        full: bool,
    },
    /// Add watched videos: title id, video key, and what to send.
    Watched(Vec<(String, String, Outgoing)>),
    /// Add titles to the watchlist.
    Listed(Vec<(String, Outgoing)>),
    /// Save where a video was left, in percent.
    Place(Outgoing, f64),
}

impl Library {
    /// What `service` hasn't heard of yet, when it is connected.
    pub const fn outbox_mut(&mut self, service: Service) -> Option<&mut Outbox> {
        match service {
            Service::Trakt => match &mut self.settings.trakt {
                Some(auth) if !auth.access_token.is_empty() => Some(&mut auth.outbox),
                _ => None,
            },
            Service::Simkl => match &mut self.settings.simkl {
                Some(auth) if !auth.access_token.is_empty() => Some(&mut auth.outbox),
                _ => None,
            },
        }
    }

    /// Whether `service` is connected, and by the profile watching now.
    #[must_use]
    pub fn tracks(&self, service: Service) -> bool {
        let (token, profile) = match service {
            Service::Trakt => match &self.settings.trakt {
                Some(auth) => (&auth.access_token, &auth.profile),
                None => return false,
            },
            Service::Simkl => match &self.settings.simkl {
                Some(auth) => (&auth.access_token, &auth.profile),
                None => return false,
            },
        };
        let owner = if profile.is_empty() {
            DEFAULT_PROFILE_ID
        } else {
            profile
        };
        !token.is_empty() && owner == self.active_or_default() && !self.is_kids_profile()
    }

    fn active_or_default(&self) -> &str {
        if self.active_profile.is_empty() {
            DEFAULT_PROFILE_ID
        } else {
            &self.active_profile
        }
    }

    /// Forgets what `service` knew: another account knows nothing yet.
    pub fn forget_tracker(&mut self, service: Service) {
        let keep = !service.bit();
        for title in &mut self.titles {
            title.listed_on &= keep;
            for progress in title.progress.values_mut() {
                progress.on_trackers &= keep;
            }
        }
        for state in self.profiles.iter_mut().flat_map(|p| &mut p.titles) {
            for progress in state.progress.values_mut() {
                progress.on_trackers &= keep;
            }
        }
    }

    /// The viewer left video `key` of `title_id`: services hear how far in.
    pub fn note_left(&mut self, title_id: &str, key: &str) {
        let place = (title_id.to_owned(), key.to_owned());
        for service in Service::ALL {
            if self.tracks(service)
                && let Some(outbox) = self.outbox_mut(service)
                && !outbox.places.contains(&place)
            {
                outbox.places.push(place.clone());
            }
        }
    }

    /// The viewer marked video `key` of `title_id` unwatched: services that
    /// had it as watched take it back. Nothing else ever removes history.
    pub fn note_unwatched(&mut self, title_id: &str, key: &str) {
        let Some(title) = self.title_mut(title_id) else {
            return;
        };
        let item = Outgoing::video(title, key, 0);
        let Some(progress) = title.progress.get_mut(key) else {
            return;
        };
        let known = std::mem::take(&mut progress.on_trackers);
        for service in Service::ALL {
            if known & service.bit() != 0
                && let (Some(item), Some(outbox)) = (item.clone(), self.outbox_mut(service))
            {
                outbox.unwatched.push(item);
            }
        }
    }

    /// `title_id` is leaving the Watchlist. Simkl has no way to take a title
    /// off a list without its history, so it only hears of Trakt.
    pub fn note_unlisted(&mut self, title_id: &str) {
        let Some(title) = self.title_mut(title_id) else {
            return;
        };
        let known = std::mem::take(&mut title.listed_on);
        let item = Outgoing::whole(title);
        if known & Service::Trakt.bit() != 0
            && let (Some(item), Some(outbox)) = (item, self.outbox_mut(Service::Trakt))
        {
            outbox.unlisted.push(item);
        }
    }
}

/// What to do next with `service`. `fetch` is set when a sync is due, to
/// whether everything is read again.
///
/// Removals go before a fetch, which would bring them back, and everything new
/// goes after it: until then nobody knows what the service already has, and
/// sending it again would count a second play.
#[must_use]
pub fn next_errand(library: &Library, service: Service, fetch: Option<bool>) -> Option<Errand> {
    if !library.tracks(service) {
        return None;
    }
    let (outbox, synced_before) = match service {
        Service::Trakt => {
            let auth = library.settings.trakt.as_ref()?;
            (&auth.outbox, !auth.last_activity.is_empty())
        }
        Service::Simkl => {
            let auth = library.settings.simkl.as_ref()?;
            (&auth.outbox, !auth.last_activity.is_empty())
        }
    };
    let batch = |items: &[Outgoing]| items.iter().take(BATCH).cloned().collect();
    if !outbox.unwatched.is_empty() {
        return Some(Errand::Unwatched(batch(&outbox.unwatched)));
    }
    if !outbox.unlisted.is_empty() {
        return Some(Errand::Unlisted(batch(&outbox.unlisted)));
    }
    if let Some(full) = fetch {
        return Some(Errand::Fetch { full });
    }
    if !synced_before {
        return None;
    }
    let bit = service.bit();
    let watched: Vec<_> = library
        .titles
        .iter()
        .flat_map(|title| title.progress.iter().map(move |(key, p)| (title, key, p)))
        .filter(|(_, _, p)| p.watched && p.on_trackers & bit == 0)
        .filter_map(|(title, key, p)| {
            let item = Outgoing::video(title, key, p.last_watched_at)?;
            Some((title.id.clone(), key.clone(), item))
        })
        .take(BATCH)
        .collect();
    if !watched.is_empty() {
        return Some(Errand::Watched(watched));
    }
    let listed: Vec<_> = library
        .titles
        .iter()
        .filter(|t| t.watchlist && t.listed_on & bit == 0)
        // Simkl keeps one state per title: planning a series the viewer is in
        // the middle of would take it off "watching".
        .filter(|t| service == Service::Trakt || t.progress.is_empty())
        .filter_map(|t| Some((t.id.clone(), Outgoing::whole(t)?)))
        .take(BATCH)
        .collect();
    if !listed.is_empty() {
        return Some(Errand::Listed(listed));
    }
    outbox.places.iter().find_map(|(id, key)| {
        let title = library.title(id)?;
        let (item, percent) = place(title, key)?;
        Some(Errand::Place(item, percent))
    })
}

/// Where the viewer is in video `key`, in percent, when that is worth keeping.
fn place(title: &Title, key: &str) -> Option<(Outgoing, f64)> {
    let progress = title.progress.get(key)?;
    if progress.watched || progress.duration_secs <= 1.0 {
        return None;
    }
    let percent = progress.position_secs / progress.duration_secs * 100.0;
    let item = Outgoing::video(title, key, progress.last_watched_at)?;
    (1.0..98.0).contains(&percent).then_some((item, percent))
}

/// Marks what `service` now knows after `errand` went through.
pub fn sent(library: &mut Library, service: Service, errand: &Errand) {
    let bit = service.bit();
    match errand {
        Errand::Unwatched(items) => {
            if let Some(outbox) = library.outbox_mut(service) {
                outbox.unwatched.retain(|i| !items.contains(i));
            }
        }
        Errand::Unlisted(items) => {
            if let Some(outbox) = library.outbox_mut(service) {
                outbox.unlisted.retain(|i| !items.contains(i));
            }
        }
        Errand::Watched(items) => {
            for (id, key, _) in items {
                if let Some(p) = library.title_mut(id).and_then(|t| t.progress.get_mut(key)) {
                    p.on_trackers |= bit;
                }
            }
        }
        Errand::Listed(items) => {
            for (id, _) in items {
                if let Some(title) = library.title_mut(id) {
                    title.listed_on |= bit;
                }
            }
        }
        Errand::Fetch { .. } | Errand::Place(..) => {}
    }
}

/// Drops the noted places that are sent (`item`) or not worth sending.
pub fn drop_places(library: &mut Library, service: Service, item: Option<&Outgoing>) {
    let Some(outbox) = library.outbox_mut(service) else {
        return;
    };
    if outbox.places.is_empty() {
        return;
    }
    let mut places = std::mem::take(&mut outbox.places);
    places.retain(|(id, key)| {
        library
            .title(id)
            .and_then(|t| place(t, key))
            .is_some_and(|(left, _)| {
                item.is_none_or(|sent| {
                    (&sent.ids, sent.kind, sent.episode) != (&left.ids, left.kind, left.episode)
                })
            })
    });
    if let Some(outbox) = library.outbox_mut(service) {
        outbox.places = places;
    }
}

/// What a fetch changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// Videos whose progress changed.
    pub videos: usize,
    /// Titles that are new here.
    pub new_titles: usize,
    /// Titles without a picture yet: id, kind and `TMDB` id.
    pub without_poster: Vec<(String, TitleKind, u64)>,
}

/// Joins what `service` knows with the library.
pub fn apply(library: &mut Library, service: Service, pulled: &Pulled) -> Applied {
    let mut applied = Applied::default();
    let mut index = Index::of(library);
    let mut asked = HashSet::new();
    let bit = service.bit();
    for item in &pulled.progress {
        let key = match (item.title.kind, item.episode) {
            (TitleKind::Movie, _) => MOVIE_KEY.to_owned(),
            (TitleKind::Series, Some((season, episode))) => episode_key(season, episode),
            (TitleKind::Series, None) => continue,
        };
        // A half-watched video nobody can resume doesn't bring its title in.
        if !item.watched && item.runtime_secs.is_none() && index.find(&item.title).is_none() {
            continue;
        }
        let at = title_for(library, &mut index, &item.title, &mut applied, &mut asked);
        let title = &mut library.titles[at];
        let existing = title.progress.get(&key).cloned();
        let mut merged = merge_progress(existing.clone().unwrap_or_default(), item);
        if item.watched {
            merged.on_trackers |= bit;
        }
        if merged == existing.clone().unwrap_or_default() {
            continue;
        }
        let changed = |p: &Progress| {
            p.watched != merged.watched || (p.position_secs - merged.position_secs).abs() > 1.0
        };
        applied.videos += usize::from(existing.as_ref().is_none_or(changed));
        title.last_watched_at = title.last_watched_at.max(merged.last_watched_at);
        title.progress.insert(key, merged);
    }
    for item in &pulled.watchlist {
        let at = title_for(library, &mut index, item, &mut applied, &mut asked);
        let title = &mut library.titles[at];
        title.watchlist = true;
        title.listed_on |= bit;
    }
    applied
}

/// Where each title of the library is, by the ids services use. A history can
/// have ten thousand plays: looking through every title for each would hold
/// the app up.
#[derive(Default)]
pub(crate) struct Index {
    tmdb: HashMap<(bool, u64), usize>,
    imdb: HashMap<(bool, String), usize>,
}

impl Index {
    pub(crate) fn of(library: &Library) -> Self {
        let mut index = Self::default();
        for (at, title) in library.titles.iter().enumerate() {
            index.add(title.kind, Ids::of(title), at);
        }
        index
    }

    pub(crate) fn add(&mut self, kind: TitleKind, ids: Ids, at: usize) {
        let film = kind == TitleKind::Movie;
        if let Some(tmdb) = ids.tmdb {
            self.tmdb.entry((film, tmdb)).or_insert(at);
        }
        if let Some(imdb) = ids.imdb {
            self.imdb.entry((film, imdb)).or_insert(at);
        }
    }

    fn find(&self, remote: &RemoteTitle) -> Option<usize> {
        self.find_ids(remote.kind, &remote.ids)
    }

    pub(crate) fn find_ids(&self, kind: TitleKind, ids: &Ids) -> Option<usize> {
        let film = kind == TitleKind::Movie;
        let found = ids.tmdb.and_then(|id| self.tmdb.get(&(film, id)));
        let other = || self.imdb.get(&(film, ids.imdb.clone()?));
        found.or_else(other).copied()
    }
}

/// The library's copy of `remote`, added when there is none.
fn title_for(
    library: &mut Library,
    index: &mut Index,
    remote: &RemoteTitle,
    applied: &mut Applied,
    asked: &mut HashSet<usize>,
) -> usize {
    let at = index.find(remote).unwrap_or_else(|| {
        let id = remote.ids.tmdb.map_or_else(
            || remote.ids.imdb.clone().unwrap_or_default(),
            |tmdb| format!("tmdb:{}:{tmdb}", remote.kind.tmdb()),
        );
        library.titles.push(Title {
            id,
            kind: remote.kind,
            name: remote.name.clone(),
            imdb_id: remote.ids.imdb.clone(),
            added_at: now_secs(),
            ..Title::default()
        });
        applied.new_titles += 1;
        let at = library.titles.len() - 1;
        index.add(remote.kind, remote.ids.clone(), at);
        at
    });
    let title = &mut library.titles[at];
    // Versions before 0.8 named them "TMDB 1399".
    if !remote.name.is_empty() && (title.name.is_empty() || title.name.starts_with("TMDB ")) {
        title.name.clone_from(&remote.name);
    }
    let pictured = title
        .metadata
        .as_ref()
        .is_some_and(|m| m.poster_url.is_some());
    if let Some(tmdb) = remote.ids.tmdb.filter(|_| !pictured)
        && asked.insert(at)
    {
        let wanted = (title.id.clone(), title.kind, tmdb);
        applied.without_poster.push(wanted);
    }
    at
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;
    use crate::trackers::{TrackerProgress, TraktAuth};

    fn remote(name: &str, tmdb: u64) -> RemoteTitle {
        RemoteTitle {
            kind: TitleKind::Series,
            name: name.to_owned(),
            year: None,
            ids: Ids {
                tmdb: Some(tmdb),
                imdb: None,
            },
        }
    }

    fn seen(tmdb: u64, episode: u32) -> TrackerProgress {
        TrackerProgress {
            title: remote("Dark", tmdb),
            episode: Some((1, episode)),
            watched: true,
            fraction: 0.0,
            runtime_secs: None,
            updated_at: 100,
        }
    }

    /// A viewer with Trakt connected who watched episodes 1 and 2 of "Dark".
    fn library() -> Library {
        let mut library = Library::default();
        library.settings.trakt = Some(TraktAuth {
            access_token: "tok".to_owned(),
            ..TraktAuth::default()
        });
        let mut dark = Title {
            id: "tmdb:tv:70523".to_owned(),
            name: "Dark".to_owned(),
            ..Title::default()
        };
        for key in ["1:1", "1:2"] {
            dark.progress.insert(
                key.to_owned(),
                Progress {
                    watched: true,
                    last_watched_at: 50,
                    ..Progress::default()
                },
            );
        }
        library.titles.push(dark);
        library
    }

    fn synced(library: &mut Library, progress: Vec<TrackerProgress>) -> Applied {
        let pulled = Pulled {
            activity: "now".to_owned(),
            progress,
            watchlist: Vec::new(),
        };
        library
            .settings
            .trakt
            .as_mut()
            .expect("trakt")
            .last_activity = "now".to_owned();
        apply(library, Service::Trakt, &pulled)
    }

    #[test]
    fn nothing_is_sent_before_the_first_fetch_and_nothing_twice() {
        let mut library = library();
        let trakt = Service::Trakt;
        assert_eq!(next_errand(&library, trakt, None), None);
        assert_eq!(
            next_errand(&library, trakt, Some(false)),
            Some(Errand::Fetch { full: false })
        );
        // Trakt already has episode 1 and another one.
        let applied = synced(&mut library, vec![seen(70523, 1), seen(70523, 5)]);
        assert_eq!((applied.videos, applied.new_titles), (1, 0));

        let errand = next_errand(&library, trakt, None).expect("episode 2");
        let Errand::Watched(items) = &errand else {
            unreachable!("{errand:?}");
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].2.episode, Some((1, 2)));
        assert_eq!(items[0].2.at, 50);
        sent(&mut library, trakt, &errand);
        assert_eq!(next_errand(&library, trakt, None), None);
        assert_eq!(next_errand(&library, Service::Simkl, Some(true)), None);
    }

    #[test]
    fn only_marking_unwatched_removes_history_and_it_goes_first() {
        let mut library = library();
        synced(&mut library, vec![seen(70523, 1), seen(70523, 2)]);
        let dark = library.titles[0].id.clone();
        library.titles[0]
            .progress
            .get_mut("1:1")
            .expect("episode")
            .watched = false;
        library.note_unwatched(&dark, "1:1");
        library.note_unwatched(&dark, "1:9");
        let errand = next_errand(&library, Service::Trakt, Some(true)).expect("removal");
        assert!(matches!(&errand, Errand::Unwatched(i) if i.len() == 1));
        sent(&mut library, Service::Trakt, &errand);
        assert_eq!(next_errand(&library, Service::Trakt, None), None);
    }

    #[test]
    fn a_place_goes_out_once_and_a_finished_video_has_none() {
        let mut library = library();
        synced(&mut library, vec![seen(70523, 1), seen(70523, 2)]);
        let dark = library.titles[0].id.clone();
        library.titles[0].progress.insert(
            "1:3".to_owned(),
            Progress {
                position_secs: 600.0,
                duration_secs: 3000.0,
                last_watched_at: 60,
                ..Progress::default()
            },
        );
        library.note_left(&dark, "1:3");
        library.note_left(&dark, "1:1");
        drop_places(&mut library, Service::Trakt, None);
        let Some(Errand::Place(item, percent)) = next_errand(&library, Service::Trakt, None) else {
            unreachable!("a place to send");
        };
        assert_eq!(item.episode, Some((1, 3)));
        assert!((percent - 20.0).abs() < 1e-9);
        drop_places(&mut library, Service::Trakt, Some(&item));
        assert_eq!(next_errand(&library, Service::Trakt, None), None);
    }

    #[test]
    fn another_profile_and_a_new_account_keep_to_themselves() {
        let mut library = library();
        synced(&mut library, vec![seen(70523, 1), seen(70523, 2)]);
        library.settings.trakt.as_mut().expect("trakt").profile = "mom".to_owned();
        assert_eq!(next_errand(&library, Service::Trakt, Some(true)), None);
        library.settings.trakt.as_mut().expect("trakt").profile = String::new();
        library.forget_tracker(Service::Trakt);
        let errand = next_errand(&library, Service::Trakt, None);
        assert!(matches!(errand, Some(Errand::Watched(items)) if items.len() == 2));
    }

    #[test]
    fn titles_from_a_service_have_names_and_ask_for_pictures() {
        let mut library = library();
        library.titles.push(Title {
            id: "tmdb:tv:1399".to_owned(),
            name: "TMDB 1399".to_owned(),
            ..Title::default()
        });
        let mut thrones = seen(1399, 1);
        thrones.title.name = "Game of Thrones".to_owned();
        let mut new = seen(1396, 1);
        new.title.name = "Breaking Bad".to_owned();
        let applied = synced(&mut library, vec![thrones, new.clone(), new]);
        assert_eq!(library.titles[1].name, "Game of Thrones");
        assert_eq!(library.titles[2].name, "Breaking Bad");
        assert_eq!(applied.new_titles, 1);
        assert_eq!(applied.without_poster.len(), 2);
    }

    #[test]
    fn a_title_leaving_the_watchlist_leaves_it_on_trakt() {
        let mut library = library();
        let pulled = Pulled {
            watchlist: vec![remote("Severance", 95396)],
            ..Pulled::default()
        };
        apply(&mut library, Service::Trakt, &pulled);
        assert!(library.titles[1].watchlist);
        library.note_unlisted("tmdb:tv:95396");
        library.remove_title("tmdb:tv:95396");
        let errand = next_errand(&library, Service::Trakt, Some(false));
        assert!(matches!(errand, Some(Errand::Unlisted(items)) if items.len() == 1));
    }
}
