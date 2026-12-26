//! A year of watching, summed up from the watch history.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::library::{Library, MOVIE_KEY, WatchEvent};

/// Titles and genres named.
const TOP: usize = 5;

/// What a profile watched in a year.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Review {
    /// The year.
    pub year: i64,
    /// Years there is something to say about, newest first.
    pub years: Vec<i64>,
    /// Seconds watched.
    pub secs: u64,
    /// Films finished, each once.
    pub films: usize,
    /// Episodes finished, each once.
    pub episodes: usize,
    /// Different titles watched.
    pub titles: usize,
    /// Days something was watched on.
    pub days: usize,
    /// What was watched longest, first.
    pub top: Vec<TopTitle>,
    /// Genres by time, with their share of it (0 to 1).
    pub genres: Vec<(String, f32)>,
    /// Seconds in each month.
    pub months: [u64; 12],
    /// Seconds in each hour of the day.
    pub hours: [u64; 24],
    /// The day with the most watched (days since 1970), and its seconds.
    pub busiest: Option<(i64, u64)>,
    /// Most days in a row with something watched.
    pub streak: usize,
    /// Most episodes of one series finished in a day: the series and how many.
    pub binge: Option<(String, usize)>,
}

/// A title and how long it was watched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TopTitle {
    /// Title id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its poster.
    pub poster_url: Option<String>,
    /// Seconds watched.
    pub secs: u64,
}

/// Sums up `year` (the newest there is when `None`) of `library`'s history,
/// where `when` gives the day and hour of a time where the viewer is.
#[must_use]
pub fn of(library: &Library, year: Option<i64>, when: impl Fn(u64) -> (i64, usize)) -> Review {
    let history = whole_history(library);
    let events: Vec<(&WatchEvent, i64, usize)> = history
        .iter()
        .filter(|e| e.secs_watched > 0 || e.finished)
        .filter(|e| {
            e.profile == library.active_profile
                || (e.profile.is_empty()
                    && library.active_profile == crate::library::profiles::DEFAULT_PROFILE_ID)
        })
        .map(|e| {
            let (day, hour) = when(e.at);
            (e, day, hour)
        })
        .collect();
    let years: BTreeSet<i64> = events
        .iter()
        .map(|(_, day, _)| crate::calendar::ymd(*day).0)
        .collect();
    let years: Vec<i64> = years.into_iter().rev().collect();
    let Some(year) = year.or_else(|| years.first().copied()) else {
        return Review::default();
    };
    let mut review = Review {
        year,
        years,
        ..Review::default()
    };
    let mut by_title: HashMap<&str, u64> = HashMap::new();
    let mut by_day: BTreeMap<i64, u64> = BTreeMap::new();
    let mut finished: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut binges: BTreeMap<(i64, &str), BTreeSet<&str>> = BTreeMap::new();
    for (event, day, hour) in &events {
        let (in_year, month, _) = crate::calendar::ymd(*day);
        if in_year != year {
            continue;
        }
        review.secs += event.secs_watched;
        *by_title.entry(&event.title).or_default() += event.secs_watched;
        *by_day.entry(*day).or_default() += event.secs_watched;
        if let Some(secs) = usize::try_from(month)
            .ok()
            .and_then(|m| review.months.get_mut(m.checked_sub(1)?))
        {
            *secs += event.secs_watched;
        }
        if let Some(secs) = review.hours.get_mut(*hour) {
            *secs += event.secs_watched;
        }
        if event.finished {
            finished.insert((&event.title, &event.key));
            if event.key != MOVIE_KEY {
                binges
                    .entry((*day, &event.title))
                    .or_default()
                    .insert(&event.key);
            }
        }
    }
    review.films = finished.iter().filter(|(_, key)| *key == MOVIE_KEY).count();
    review.episodes = finished.len() - review.films;
    review.titles = by_title.len();
    review.days = by_day.len();
    // The first of equals, so the answer doesn't change by itself.
    review.busiest = by_day
        .iter()
        .max_by_key(|(day, secs)| (**secs, std::cmp::Reverse(**day)))
        .map(|(day, secs)| (*day, *secs));
    review.streak = streak(by_day.keys().copied());
    review.binge = binges
        .iter()
        .max_by_key(|((day, _), keys)| (keys.len(), std::cmp::Reverse(*day)))
        .filter(|(_, keys)| keys.len() > 1)
        .and_then(|((_, title), keys)| Some((name(library, title)?, keys.len())));
    review.genres = genres(library, &by_title);
    review.top = top(library, by_title);
    review
}

/// The watch history, completed from the places saved with each video: those go
/// back further than the history does. No sitting counts for longer than the
/// video lasts, as older versions went on counting while it was paused.
fn whole_history(library: &Library) -> Vec<WatchEvent> {
    let mut events = library.history.clone();
    for event in &mut events {
        let lasts = library
            .title(&event.title)
            .and_then(|t| t.progress.get(&event.key))
            .map_or(0, |p| whole_secs(p.duration_secs));
        if lasts > 0 {
            event.secs_watched = event.secs_watched.min(lasts);
        }
    }
    let known: std::collections::HashSet<(&str, &str)> = library
        .history
        .iter()
        .map(|e| (e.title.as_str(), e.key.as_str()))
        .collect();
    let earlier = library.titles.iter().flat_map(|title| {
        title
            .progress
            .iter()
            // Marked by hand or told by a service: no place, so not watched here.
            .filter(|(_, p)| p.last_watched_at > 0 && p.duration_secs > 0.0)
            .filter(|(key, _)| !known.contains(&(title.id.as_str(), key.as_str())))
            .map(|(key, p)| WatchEvent {
                profile: library.active_profile.clone(),
                title: title.id.clone(),
                key: key.clone(),
                at: p.last_watched_at,
                secs_watched: whole_secs(if p.watched {
                    p.duration_secs
                } else {
                    p.position_secs.min(p.duration_secs)
                }),
                finished: p.watched,
            })
    });
    let earlier: Vec<WatchEvent> = earlier.collect();
    events.extend(earlier);
    events
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a video's length in seconds, never negative"
)]
const fn whole_secs(secs: f64) -> u64 {
    secs.max(0.0) as u64
}

fn name(library: &Library, id: &str) -> Option<String> {
    let title = library.title(id)?;
    Some(
        title
            .metadata
            .as_ref()
            .map(|m| m.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| title.name.clone()),
    )
}

/// The longest run of days that follow each other in `days`, which are in order.
fn streak(days: impl Iterator<Item = i64>) -> usize {
    let (mut longest, mut run, mut last) = (0, 0, None);
    for day in days {
        run = if last == Some(day - 1) { run + 1 } else { 1 };
        last = Some(day);
        longest = longest.max(run);
    }
    longest
}

fn top(library: &Library, by_title: HashMap<&str, u64>) -> Vec<TopTitle> {
    // A title taken out of the library has no name left to show.
    let mut top: Vec<TopTitle> = by_title
        .into_iter()
        .filter(|(_, secs)| *secs > 0)
        .filter_map(|(id, secs)| {
            Some(TopTitle {
                id: id.to_owned(),
                name: name(library, id)?,
                poster_url: library
                    .title(id)
                    .and_then(|t| t.metadata.as_ref())
                    .and_then(|m| m.poster_url.clone()),
                secs,
            })
        })
        .collect();
    top.sort_by(|a, b| b.secs.cmp(&a.secs).then_with(|| a.name.cmp(&b.name)));
    top.truncate(TOP);
    top
}

fn genres(library: &Library, by_title: &HashMap<&str, u64>) -> Vec<(String, f32)> {
    let mut by_genre: HashMap<&str, u64> = HashMap::new();
    for (id, secs) in by_title {
        for genre in library
            .title(id)
            .and_then(|t| t.metadata.as_ref())
            .map_or(&[][..], |m| m.genres.as_slice())
        {
            *by_genre.entry(genre).or_default() += secs;
        }
    }
    // Of all the time, not of the genres': a title has several.
    let all: u64 = by_title.values().sum();
    let mut genres: Vec<(&str, u64)> = by_genre.into_iter().filter(|(_, s)| *s > 0).collect();
    genres.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    genres
        .into_iter()
        .take(TOP)
        .map(|(genre, secs)| (genre.to_owned(), crate::controller::ratio(secs, all)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Title;
    use crate::metadata::Metadata;

    const HOUR: u64 = 3600;

    fn title(id: &str, genres: &[&str]) -> Title {
        Title {
            id: id.to_owned(),
            name: id.to_uppercase(),
            metadata: Some(Metadata {
                genres: genres.iter().map(|g| (*g).to_owned()).collect(),
                ..Metadata::default()
            }),
            ..Title::default()
        }
    }

    /// On `day` (since 1970) at `hour`.
    fn seen(title: &str, key: &str, day: u64, hour: u64, hours: u64) -> WatchEvent {
        WatchEvent {
            profile: String::new(),
            title: title.to_owned(),
            key: key.to_owned(),
            at: (day * 24 + hour) * HOUR,
            secs_watched: hours * HOUR,
            finished: true,
        }
    }

    fn utc(at: u64) -> (i64, usize) {
        let hours = at / HOUR;
        (
            i64::try_from(hours / 24).unwrap_or(0),
            usize::try_from(hours % 24).unwrap_or(0),
        )
    }

    /// 1 January 2026 is day 20454.
    fn library() -> Library {
        Library {
            active_profile: crate::library::profiles::DEFAULT_PROFILE_ID.to_owned(),
            titles: vec![
                title("film", &["Drama"]),
                title("show", &["Comedy", "Drama"]),
            ],
            history: vec![
                seen("film", MOVIE_KEY, 20_400, 20, 2),
                seen("film", MOVIE_KEY, 20_454, 21, 2),
                seen("film", MOVIE_KEY, 20_455, 21, 1),
                seen("show", "1:1", 20_456, 22, 1),
                seen("show", "1:2", 20_456, 23, 1),
                seen("show", "1:2", 20_456, 23, 1),
                seen("gone", "1:1", 20_500, 9, 1),
            ],
            ..Library::default()
        }
    }

    #[test]
    fn sums_up_one_year() {
        let review = of(&library(), None, utc);
        assert_eq!(
            (review.year, review.years.as_slice()),
            (2026, &[2026, 2025][..])
        );
        assert_eq!(review.secs, 7 * HOUR);
        assert_eq!((review.films, review.episodes), (1, 3));
        assert_eq!((review.titles, review.days), (3, 4));
        assert_eq!(review.streak, 3);
        assert_eq!(review.busiest, Some((20_456, 3 * HOUR)));
        assert_eq!(review.binge, Some(("SHOW".to_owned(), 2)));
        assert_eq!(review.months[0], 6 * HOUR);
        assert_eq!(review.months[1], HOUR);
        assert_eq!(review.hours[21], 3 * HOUR);
        let names: Vec<&str> = review.top.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            ["FILM", "SHOW"],
            "a title no longer here isn't named"
        );
        assert_eq!(review.genres[0].0, "Drama");
        assert!((review.genres[0].1 - 6.0 / 7.0).abs() < 0.01);
    }

    #[test]
    fn saved_places_complete_the_history() {
        use crate::library::Progress;
        let place = |position_secs: f64, duration_secs: f64, watched: bool| Progress {
            watched,
            position_secs,
            duration_secs,
            last_watched_at: 20_456 * 24 * HOUR,
            ..Progress::default()
        };
        let mut show = title("show", &[]);
        show.progress
            .insert("1:1".to_owned(), place(3500.0, 3600.0, true));
        show.progress
            .insert("1:2".to_owned(), place(3500.0, 3600.0, true));
        show.progress
            .insert("1:3".to_owned(), place(600.0, 3600.0, false));
        // Only ticked off.
        show.progress
            .insert("1:4".to_owned(), place(0.0, 0.0, true));
        let library = Library {
            active_profile: crate::library::profiles::DEFAULT_PROFILE_ID.to_owned(),
            titles: vec![show],
            // Left paused for the night by an older version.
            history: vec![seen("show", "1:1", 20_456, 22, 10)],
            ..Library::default()
        };
        let review = of(&library, None, utc);
        assert_eq!(review.episodes, 2);
        assert_eq!(review.secs, 3600 + 3600 + 600);
    }

    #[test]
    fn an_older_year_or_none_at_all() {
        let old = of(&library(), Some(2025), utc);
        assert_eq!((old.films, old.secs, old.streak), (1, 2 * HOUR, 1));
        assert_eq!(old.binge, None);
        assert_eq!(of(&Library::default(), None, utc), Review::default());
        let mut other = library();
        other.active_profile = "someone else".to_owned();
        assert_eq!(of(&other, None, utc), Review::default());
        let empty = of(&library(), Some(1999), utc);
        assert_eq!((empty.secs, empty.busiest), (0, None));
        assert_eq!(empty.years.len(), 2);
    }
}
