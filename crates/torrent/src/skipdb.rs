//! Intro, recap and credits times from `IntroDB` (<https://introdb.app>).
//!
//! A free community database, looked up by `IMDb` id and episode. Used for files
//! whose chapters don't mark them and that the viewer hasn't marked themselves.
//!
//! Reads need no key. Results are cached per episode in the library, so each
//! episode is asked for at most once a month.

use std::time::Duration;

use serde::{Deserialize, Serialize};

const API: &str = "https://api.introdb.app/segments";
const USER_AGENT: &str = concat!("Sajilo v", env!("CARGO_PKG_VERSION"));

/// How long a looked-up answer (including "nobody has timed it") is trusted.
pub const FRESH_SECS: u64 = 30 * 24 * 60 * 60;

/// Longest a believable opening or recap runs.
const MAX_SEGMENT_SECS: f64 = 300.0;

/// What `IntroDB` knows about one episode or film, as (start, end) seconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Segments {
    /// The opening titles.
    pub intro: Option<(f64, f64)>,
    /// The "previously on" recap.
    pub recap: Option<(f64, f64)>,
    /// Where the end credits start.
    pub credits: Option<f64>,
    /// When this was looked up, in seconds since the Unix epoch.
    pub fetched_at: u64,
}

impl Segments {
    /// Still recent enough to use without asking again.
    #[must_use]
    pub const fn fresh(&self, now: u64) -> bool {
        now.saturating_sub(self.fetched_at) < FRESH_SECS
    }
}

/// The query for a film (`episode` is `None`) or an episode.
#[must_use]
pub fn query(imdb_id: &str, episode: Option<(u32, u32)>) -> Vec<(&'static str, String)> {
    let mut params = vec![("imdb_id", imdb_id.to_owned())];
    match episode {
        Some((season, episode)) => {
            params.push(("season", season.to_string()));
            params.push(("episode", episode.to_string()));
        }
        None => params.push(("is_movie", "true".to_owned())),
    }
    params
}

/// Whether `id` looks like an `IMDb` title id (`tt` and 7 or 8 digits).
#[must_use]
pub fn valid_imdb(id: &str) -> bool {
    id.strip_prefix("tt")
        .is_some_and(|n| (7..=8).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Deserialize)]
struct Reply {
    intro: Option<Span>,
    recap: Option<Span>,
    outro: Option<Span>,
}

#[derive(Deserialize)]
struct Span {
    start_sec: f64,
    end_sec: f64,
}

/// Reads an answer from `/segments`. Missing segments (nobody has timed them)
/// come back as `None`; nonsense times are dropped.
///
/// # Errors
/// Fails when the body isn't the expected JSON.
pub fn parse(body: &str, now: u64) -> anyhow::Result<Segments> {
    let reply: Reply = serde_json::from_str(body)?;
    let span = |s: Option<Span>| {
        s.map(|s| (s.start_sec, s.end_sec))
            .filter(|&(start, end)| start >= 0.0 && end > start && end - start <= MAX_SEGMENT_SECS)
    };
    Ok(Segments {
        intro: span(reply.intro),
        recap: span(reply.recap),
        credits: reply.outro.map(|s| s.start_sec).filter(|&s| s > 0.0),
        fetched_at: now,
    })
}

/// Asks `IntroDB` about a film or an episode.
///
/// # Errors
/// Fails on network errors, an error status or an unreadable answer.
pub async fn fetch(
    imdb_id: &str,
    episode: Option<(u32, u32)>,
    now: u64,
) -> anyhow::Result<Segments> {
    anyhow::ensure!(valid_imdb(imdb_id), "not an IMDb id: {imdb_id}");
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?;
    let body = client
        .get(API)
        .query(&query(imdb_id, episode))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    parse(&body, now)
}

/// Fills what the file's chapters and the viewer's marker left open with
/// `IntroDB`'s times, keeping only times that fit inside a file of `duration`
/// seconds (another cut of the episode has other times).
#[must_use]
pub fn merge(
    marks: crate::player::Marks,
    db: Option<&Segments>,
    duration: f64,
) -> crate::player::Marks {
    let Some(db) = db else {
        return marks;
    };
    let fits = |(_, end): (f64, f64)| duration <= 0.0 || end < duration;
    // Credits in the first half of the file belong to a longer cut.
    let credits_fit = |at: f64| duration <= 0.0 || (at > duration * 0.5 && at < duration);
    crate::player::Marks {
        intro: marks.intro.or_else(|| db.intro.filter(|s| fits(*s))),
        recap: marks.recap.or_else(|| db.recap.filter(|s| fits(*s))),
        credits: marks
            .credits
            .or_else(|| db.credits.filter(|c| credits_fit(*c))),
    }
}

/// The marks to skip by, and where the opening came from.
///
/// The file's chapters come first, then `IntroDB`, which times each episode,
/// and last the viewer's marker: one mark for a whole title, so it only fills
/// in for episodes nothing else knows.
#[must_use]
pub fn combine(
    chapters: crate::player::Marks,
    db: Option<&Segments>,
    marker: Option<(f64, f64)>,
    duration: f64,
) -> (crate::player::Marks, Option<crate::player::IntroSource>) {
    use crate::player::IntroSource;
    let merged = merge(chapters, db, duration);
    let marks = merged.with_marker(marker, duration);
    let source = if chapters.intro.is_some() {
        Some(IntroSource::Chapters)
    } else if merged.intro.is_some() {
        Some(IntroSource::IntroDb)
    } else {
        marks.intro.map(|_| IntroSource::Marker)
    };
    (marks, source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Marks;

    const SAMPLE: &str = r#"{
        "imdb_id": "tt0903747", "media_type": "tv", "is_movie": false,
        "season": 1, "episode": 1,
        "intro": {"start_sec": 2.5, "end_sec": 58, "start_ms": 2500, "end_ms": 58000,
                  "confidence": 0.92, "submission_count": 14, "updated_at": "2026-09-12T21:03:17.409Z"},
        "recap": null,
        "outro": {"start_sec": 2810.0, "end_sec": 2900.0},
        "post_credits": null, "no_intro": false, "no_recap": true, "no_outro": false
    }"#;

    #[test]
    fn introdb_comes_before_the_viewers_marker() {
        use crate::player::IntroSource;
        let db = Segments {
            intro: Some((40.0, 90.0)),
            ..Segments::default()
        };
        let marker = Some((10.0, 70.0));
        let none = Marks::default();
        let chaptered = Marks {
            intro: Some((5.0, 60.0)),
            ..Marks::default()
        };
        assert_eq!(
            combine(chaptered, Some(&db), marker, 1400.0),
            (chaptered, Some(IntroSource::Chapters))
        );
        let (marks, from) = combine(none, Some(&db), marker, 1400.0);
        assert_eq!(
            (marks.intro, from),
            (Some((40.0, 90.0)), Some(IntroSource::IntroDb))
        );
        let (marks, from) = combine(none, None, marker, 1400.0);
        assert_eq!(
            (marks.intro, from),
            (Some((10.0, 70.0)), Some(IntroSource::Marker))
        );
        // IntroDB's times for another cut don't fit: the marker fills in.
        let (marks, from) = combine(none, Some(&db), marker, 80.0);
        assert_eq!(
            (marks.intro, from),
            (Some((10.0, 70.0)), Some(IntroSource::Marker))
        );
        assert_eq!(combine(none, None, None, 1400.0).1, None);
    }

    #[test]
    fn reads_segments() {
        let s = parse(SAMPLE, 7).unwrap_or_default();
        assert_eq!(s.intro, Some((2.5, 58.0)));
        assert_eq!(s.recap, None);
        assert_eq!(s.credits, Some(2810.0));
        assert_eq!(s.fetched_at, 7);
    }

    #[test]
    fn nothing_timed_is_an_empty_answer_not_an_error() {
        let body =
            r#"{"imdb_id":"tt1","intro":null,"recap":null,"outro":null,"post_credits":null}"#;
        let s = parse(body, 1).unwrap_or_else(|_| Segments {
            intro: Some((0.0, 1.0)),
            ..Segments::default()
        });
        assert_eq!(
            s,
            Segments {
                fetched_at: 1,
                ..Segments::default()
            }
        );
        assert!(parse("not json", 1).is_err());
    }

    #[test]
    fn drops_nonsense_times() {
        let body = r#"{"intro":{"start_sec":50,"end_sec":10},"recap":{"start_sec":0,"end_sec":900},"outro":{"start_sec":0,"end_sec":1}}"#;
        assert_eq!(parse(body, 0).unwrap_or_default(), Segments::default());
    }

    #[test]
    fn builds_film_and_episode_queries() {
        assert_eq!(
            query("tt0903747", Some((1, 2))),
            vec![
                ("imdb_id", "tt0903747".to_owned()),
                ("season", "1".to_owned()),
                ("episode", "2".to_owned())
            ]
        );
        assert_eq!(query("tt0371746", None)[1], ("is_movie", "true".to_owned()));
        assert!(valid_imdb("tt0903747"));
        assert!(valid_imdb("tt12345678"));
        assert!(!valid_imdb("tt12"));
        assert!(!valid_imdb("tmdb:tv:1399"));
    }

    #[test]
    fn chapters_and_the_viewers_marker_win_over_the_database() {
        let db = Segments {
            intro: Some((5.0, 60.0)),
            recap: Some((0.0, 4.0)),
            credits: Some(2500.0),
            fetched_at: 0,
        };
        let own = Marks {
            intro: Some((10.0, 70.0)),
            ..Marks::default()
        };
        let merged = merge(own, Some(&db), 2700.0);
        assert_eq!(merged.intro, Some((10.0, 70.0)));
        assert_eq!(merged.recap, Some((0.0, 4.0)));
        assert_eq!(merged.credits, Some(2500.0));
        assert_eq!(merge(own, None, 2700.0), own);
    }

    #[test]
    fn ignores_times_that_dont_fit_this_cut() {
        let db = Segments {
            intro: Some((5.0, 60.0)),
            recap: None,
            credits: Some(2500.0),
            fetched_at: 0,
        };
        // A 40-minute file can't have credits at 41:40 or an intro ending past it.
        let short = merge(Marks::default(), Some(&db), 2400.0);
        assert_eq!(short.credits, None);
        let tiny = merge(Marks::default(), Some(&db), 50.0);
        assert_eq!(tiny.intro, None);
        // Credits in the first half belong to another cut too.
        assert_eq!(merge(Marks::default(), Some(&db), 6000.0).credits, None);
    }

    #[test]
    fn answers_go_stale_after_a_month() {
        let s = Segments {
            fetched_at: 1_000,
            ..Segments::default()
        };
        assert!(s.fresh(1_000 + FRESH_SECS - 1));
        assert!(!s.fresh(1_000 + FRESH_SECS));
    }
}
