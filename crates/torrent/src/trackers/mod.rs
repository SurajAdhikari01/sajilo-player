//! Two-way sync of what was watched, resume points and the Watchlist with
//! Trakt (`B2`) and Simkl (`B3`).
//!
//! [`plan`] decides what to do next, [`trakt`] and [`simkl`] talk to the
//! services, and the controller runs one errand at a time.

pub mod plan;
pub mod simkl;
pub mod trakt;

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::library::{Progress, Title, TitleKind, parse_episode_key};

/// A tracking service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Service {
    /// trakt.tv
    Trakt,
    /// simkl.com
    Simkl,
}

impl Service {
    /// Both services.
    pub const ALL: [Self; 2] = [Self::Trakt, Self::Simkl];

    /// The name shown to the viewer.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Trakt => "Trakt",
            Self::Simkl => "Simkl",
        }
    }

    /// Its mark in [`Progress::on_trackers`] and [`Title::listed_on`].
    #[must_use]
    pub const fn bit(self) -> u8 {
        match self {
            Self::Trakt => 1,
            Self::Simkl => 2,
        }
    }
}

/// The ids a service knows a film or series by.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Ids {
    /// `TMDB` id. Simkl writes it as text, Trakt as a number.
    #[serde(
        deserialize_with = "number_or_text",
        skip_serializing_if = "Option::is_none"
    )]
    pub tmdb: Option<u64>,
    /// `IMDb` id (`tt…`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imdb: Option<String>,
}

impl Ids {
    /// Whether a service can find anything with them.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.tmdb.is_none() && self.imdb.is_none()
    }

    /// The ids of a title in the library.
    #[must_use]
    pub fn of(title: &Title) -> Self {
        let meta = title.metadata.as_ref();
        let imdb = title
            .imdb_id
            .clone()
            .or_else(|| meta.and_then(|m| m.imdb_id.clone()))
            .or_else(|| title.id.starts_with("tt").then(|| title.id.clone()));
        let tmdb = title
            .id
            .strip_prefix("tmdb:")
            .and_then(|rest| rest.split_once(':'))
            .and_then(|(_, id)| id.parse().ok())
            .or_else(|| meta.and_then(|m| m.tmdb_id));
        Self { tmdb, imdb }
    }
}

fn number_or_text<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u64>, D::Error> {
    Ok(match Option::<Value>::deserialize(from)? {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    })
}

/// A film or series as a service describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTitle {
    /// Film or series.
    pub kind: TitleKind,
    /// Its name, empty when the service sent none.
    pub name: String,
    /// Year of release.
    pub year: Option<u16>,
    /// What to find it by.
    pub ids: Ids,
}

/// What a service knows about one film or episode.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackerProgress {
    /// The film or series.
    pub title: RemoteTitle,
    /// Season and episode, for a series.
    pub episode: Option<(u32, u32)>,
    /// Whether it was watched to the end.
    pub watched: bool,
    /// How far in it was left, `0..=1`; services don't say it in seconds.
    pub fraction: f64,
    /// Its usual length, to turn `fraction` into a position.
    pub runtime_secs: Option<f64>,
    /// When, in seconds since the Unix epoch.
    pub updated_at: u64,
}

/// Everything read from a service in one go.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pulled {
    /// The service's own mark of its latest change.
    pub activity: String,
    /// Watched and half-watched videos.
    pub progress: Vec<TrackerProgress>,
    /// Titles on the viewer's watchlist there.
    pub watchlist: Vec<RemoteTitle>,
}

/// One film or episode on its way to a service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outgoing {
    /// Film or series.
    pub kind: TitleKind,
    /// What the service finds it by.
    pub ids: Ids,
    /// Season and episode; `None` for a film or a whole series.
    pub episode: Option<(u32, u32)>,
    /// When it was watched; 0 when nobody knows.
    pub at: u64,
}

impl Outgoing {
    /// Video `key` of `title`, unless no service could find it.
    #[must_use]
    pub fn video(title: &Title, key: &str, at: u64) -> Option<Self> {
        let ids = Ids::of(title);
        let episode = match title.kind {
            TitleKind::Movie => None,
            TitleKind::Series => Some(parse_episode_key(key)?),
        };
        (!ids.is_empty()).then_some(Self {
            kind: title.kind,
            ids,
            episode,
            at,
        })
    }

    /// The whole of `title`, for lists.
    #[must_use]
    pub fn whole(title: &Title) -> Option<Self> {
        let ids = Ids::of(title);
        (!ids.is_empty()).then_some(Self {
            kind: title.kind,
            ids,
            episode: None,
            at: 0,
        })
    }
}

/// What the viewer did that the library itself doesn't show any more, kept
/// until the service has heard of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outbox {
    /// Videos left half-way: title id and video key.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<(String, String)>,
    /// Videos marked unwatched by hand.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unwatched: Vec<Outgoing>,
    /// Titles taken off the Watchlist.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unlisted: Vec<Outgoing>,
}

/// Stored Trakt OAuth credentials in `Settings`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TraktAuth {
    /// OAuth access token.
    pub access_token: String,
    /// OAuth refresh token. It works once: each renewal brings a new one.
    pub refresh_token: String,
    /// Unix timestamp (seconds) when `access_token` expires.
    pub expires_at: u64,
    /// Optional user-supplied client id override.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_id: String,
    /// Optional user-supplied client secret override.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_secret: String,
    /// Last synced `last_activities` timestamp.
    #[serde(default)]
    pub last_activity: String,
    /// The profile that connected it; empty means the first one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// What Trakt hasn't heard of yet.
    pub outbox: Outbox,
}

/// Stored Simkl OAuth credentials in `Settings`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SimklAuth {
    /// OAuth access token.
    pub access_token: String,
    /// Optional user-supplied client id override.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_id: String,
    /// Last synced `/sync/activities` timestamp (mandatory before `/sync/all-items`).
    #[serde(default)]
    pub last_activity: String,
    /// The profile that connected it; empty means the first one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// What Simkl hasn't heard of yet.
    pub outbox: Outbox,
}

/// The service no longer takes the token.
#[derive(Debug)]
pub struct SignedOut;

impl std::fmt::Display for SignedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the sign-in ended; connect it again in Settings")
    }
}

impl std::error::Error for SignedOut {}

/// The service asked for a pause of this many seconds.
#[derive(Debug)]
pub struct SlowDown(pub u64);

impl std::fmt::Display for SlowDown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "asked Sajilo to slow down; trying again in {}s", self.0)
    }
}

impl std::error::Error for SlowDown {}

/// Merges what a service knows into the viewer's own [`Progress`].
///
/// - Watched always beats unwatched.
/// - Otherwise the newer of the two wins, and the viewer's own on a tie.
/// - A place without a known length says nothing: it can't be resumed.
#[must_use]
pub fn merge_progress(local: Progress, remote: &TrackerProgress) -> Progress {
    if remote.watched {
        if local.watched {
            return local;
        }
        return Progress {
            watched: true,
            position_secs: 0.0,
            last_watched_at: local.last_watched_at.max(remote.updated_at),
            ..local
        };
    }
    if local.watched || remote.updated_at <= local.last_watched_at {
        return local;
    }
    // Versions before 0.8 stored a length of one second.
    let Some(length) = Some(local.duration_secs)
        .filter(|d| *d > 1.0)
        .or(remote.runtime_secs)
    else {
        return local;
    };
    Progress {
        position_secs: length * remote.fraction.clamp(0.0, 1.0),
        duration_secs: length,
        last_watched_at: remote.updated_at,
        ..local
    }
}

/// An ISO-8601 UTC time, as both services write them.
fn iso(secs: u64) -> Option<String> {
    let stamp = jiff::Timestamp::from_second(i64::try_from(secs).ok()?).ok()?;
    Some(stamp.to_string())
}

/// `{movies, shows}` as both services take it, episodes gathered under their
/// series. `when` writes the time something was watched.
fn body(items: &[Outgoing], when: impl Fn(u64) -> Option<String>, tmdb_seasons: bool) -> Value {
    let dated = |mut entry: Value, at: u64| {
        if let Some(at) = when(at) {
            entry["watched_at"] = json!(at);
        }
        entry
    };
    let mut movies = Vec::new();
    let mut shows: BTreeMap<&Ids, BTreeMap<u32, Vec<Value>>> = BTreeMap::new();
    for item in items {
        match (item.kind, item.episode) {
            (TitleKind::Movie, _) => movies.push(dated(json!({ "ids": item.ids }), item.at)),
            (TitleKind::Series, Some((season, episode))) => shows
                .entry(&item.ids)
                .or_default()
                .entry(season)
                .or_default()
                .push(dated(json!({ "number": episode }), item.at)),
            (TitleKind::Series, None) => {
                shows.entry(&item.ids).or_default();
            }
        }
    }
    let shows: Vec<Value> = shows
        .into_iter()
        .map(|(ids, seasons)| {
            let mut show = json!({ "ids": ids });
            if !seasons.is_empty() {
                show["seasons"] = seasons
                    .into_iter()
                    .map(|(number, episodes)| json!({ "number": number, "episodes": episodes }))
                    .collect();
                if tmdb_seasons {
                    show["use_tmdb_seasons"] = json!(true);
                }
            }
            show
        })
        .collect();
    json!({ "movies": movies, "shows": shows })
}

/// A place in a video as the services' player endpoints take it.
fn place_body(item: &Outgoing, percent: f64) -> Value {
    match item.episode {
        Some((season, number)) => json!({
            "show": { "ids": item.ids },
            "episode": { "season": season, "number": number },
            "progress": percent,
        }),
        None => json!({ "movie": { "ids": item.ids }, "progress": percent }),
    }
}

fn http() -> anyhow::Result<reqwest::Client> {
    use anyhow::Context as _;
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("building an HTTP client")
}

/// The seconds in a `Retry-After` header, a minute without one.
fn retry_after(answer: &reqwest::Response) -> SlowDown {
    let secs = answer
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(60);
    SlowDown(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(watched: bool, fraction: f64, updated_at: u64) -> TrackerProgress {
        TrackerProgress {
            title: RemoteTitle {
                kind: TitleKind::Movie,
                name: "Heat".to_owned(),
                year: Some(1995),
                ids: Ids::default(),
            },
            episode: None,
            watched,
            fraction,
            runtime_secs: Some(6000.0),
            updated_at,
        }
    }

    fn local(watched: bool, position_secs: f64, last_watched_at: u64) -> Progress {
        Progress {
            watched,
            position_secs,
            duration_secs: 1800.0,
            last_watched_at,
            ..Progress::default()
        }
    }

    #[test]
    fn watched_beats_unwatched_and_newer_beats_older() {
        let merged = merge_progress(local(false, 300.0, 200), &remote(true, 0.0, 100));
        assert!(merged.watched);
        assert_eq!(merged.last_watched_at, 200);

        let merged = merge_progress(local(false, 300.0, 200), &remote(false, 0.5, 500));
        assert!(!merged.watched);
        assert!((merged.position_secs - 900.0).abs() < 1e-9);
        assert_eq!(merged.last_watched_at, 500);

        for kept in [local(true, 0.0, 400), local(false, 300.0, 1000)] {
            assert_eq!(merge_progress(kept.clone(), &remote(false, 0.5, 999)), kept);
        }
    }

    #[test]
    fn a_place_is_only_taken_over_when_it_can_be_resumed() {
        let merged = merge_progress(Progress::default(), &remote(false, 0.425, 5));
        assert!((merged.position_secs - 2550.0).abs() < 1e-9);
        assert!(merged.resume_from(0.9).is_some());

        let mut unknown = remote(false, 0.425, 5);
        unknown.runtime_secs = None;
        assert_eq!(
            merge_progress(Progress::default(), &unknown),
            Progress::default()
        );
    }

    #[test]
    fn ids_are_read_as_text_or_number() {
        for tmdb in ["\"1399\"", "1399"] {
            let ids: Ids =
                serde_json::from_str(&format!("{{\"tmdb\":{tmdb}}}")).unwrap_or_default();
            assert_eq!(ids.tmdb, Some(1399));
        }
    }
}
