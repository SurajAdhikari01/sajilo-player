//! Two-way watch-progress and watchlist sync with Trakt (`B2`) and Simkl (`B3`).

pub mod simkl;
pub mod trakt;

use serde::{Deserialize, Serialize};

use crate::library::{Progress, TitleKind};

/// Normalized remote progress record from Trakt or Simkl.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackerProgress {
    /// `TMDB` id of the movie or series.
    pub tmdb_id: u64,
    /// Movie or series.
    pub kind: TitleKind,
    /// Season number for series episodes.
    pub season: Option<u32>,
    /// Episode number for series episodes.
    pub episode: Option<u32>,
    /// Whether the remote tracker considers it watched.
    pub watched: bool,
    /// Resume position in seconds.
    pub position_secs: f64,
    /// Total duration in seconds, if known.
    pub duration_secs: f64,
    /// Unix timestamp (seconds) of the remote update.
    pub updated_at: u64,
}

/// Stored Trakt OAuth credentials in `Settings`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TraktAuth {
    /// OAuth access token.
    pub access_token: String,
    /// OAuth refresh token.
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
    /// Last synced `/sync/activities` payload timestamp (mandatory before `/sync/all-items`).
    #[serde(default)]
    pub last_activity: String,
}

/// Pure two-way merge between local [`Progress`] and a remote [`TrackerProgress`].
///
/// Rules:
/// - Watched always beats unwatched.
/// - Otherwise, the newer timestamp wins.
/// - Local progress is never lost if timestamps are equal.
#[must_use]
pub fn merge_progress(local: Progress, remote: &TrackerProgress) -> Progress {
    if local.watched && !remote.watched {
        return local;
    }
    if remote.watched && !local.watched {
        return Progress {
            watched: true,
            position_secs: 0.0,
            duration_secs: local.duration_secs.max(remote.duration_secs),
            last_watched_at: local.last_watched_at.max(remote.updated_at),
            ..local
        };
    }
    if remote.updated_at > local.last_watched_at {
        Progress {
            watched: remote.watched || local.watched,
            position_secs: if remote.watched {
                0.0
            } else {
                remote.position_secs
            },
            duration_secs: local.duration_secs.max(remote.duration_secs),
            last_watched_at: remote.updated_at,
            ..local
        }
    } else {
        local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_prefers_watched_and_newer_timestamp() {
        let local_unwatched = Progress {
            watched: false,
            position_secs: 300.0,
            duration_secs: 1800.0,
            last_watched_at: 200,
            ..Progress::default()
        };
        let remote_watched = TrackerProgress {
            tmdb_id: 1,
            kind: TitleKind::Movie,
            season: None,
            episode: None,
            watched: true,
            position_secs: 0.0,
            duration_secs: 1800.0,
            updated_at: 100,
        };
        let merged = merge_progress(local_unwatched.clone(), &remote_watched);
        assert!(merged.watched);
        assert_eq!(merged.last_watched_at, 200);

        let remote_newer = TrackerProgress {
            watched: false,
            position_secs: 900.0,
            updated_at: 500,
            ..remote_watched
        };
        let merged2 = merge_progress(local_unwatched, &remote_newer);
        assert!(!merged2.watched);
        assert!((merged2.position_secs - 900.0).abs() < f64::EPSILON);
        assert_eq!(merged2.last_watched_at, 500);
    }

    #[test]
    fn merge_never_loses_local_watched_or_newer_local() {
        let local_watched = Progress {
            watched: true,
            position_secs: 0.0,
            duration_secs: 1800.0,
            last_watched_at: 400,
            ..Progress::default()
        };
        let remote_unwatched = TrackerProgress {
            tmdb_id: 1,
            kind: TitleKind::Movie,
            season: None,
            episode: None,
            watched: false,
            position_secs: 100.0,
            duration_secs: 1800.0,
            updated_at: 999,
        };
        let merged = merge_progress(local_watched.clone(), &remote_unwatched);
        assert!(merged.watched);
        assert_eq!(merged, local_watched);
    }
}
