//! Media server integrations (Jellyfin, Emby, and Plex).

pub mod jellyfin;
pub mod plex;

use serde::{Deserialize, Serialize};

use crate::library::TitleKind;

/// Supported media server backends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerKind {
    /// Jellyfin media server.
    #[default]
    Jellyfin,
    /// Emby media server.
    Emby,
    /// Plex media server.
    Plex,
}

impl ServerKind {
    /// Display name shown in Settings.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Jellyfin => "Jellyfin",
            Self::Emby => "Emby",
            Self::Plex => "Plex",
        }
    }

    /// URL path prefix (`""` for Jellyfin/Plex, `"/emby"` for Emby).
    #[must_use]
    pub const fn api_prefix(self) -> &'static str {
        match self {
            Self::Jellyfin | Self::Plex => "",
            Self::Emby => "/emby",
        }
    }
}

/// One connected media server stored in `Settings`.
///
/// Only the access token is stored; passwords are never persisted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaServer {
    /// Stable id (`jellyfin:https://...`).
    pub id: String,
    /// Jellyfin or Emby.
    pub kind: ServerKind,
    /// Display name (server name or host).
    pub name: String,
    /// Base URL (`https://media.example.com`).
    pub url: String,
    /// Authenticated user id.
    pub user_id: String,
    /// Access token returned by `AuthenticateByName`.
    pub token: String,
    /// Other addresses it may answer at (Plex): at home, from outside, relayed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_urls: Vec<String>,
}

/// A video file on a server and what the server knows of the viewer.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerVideo {
    /// The server's id for it.
    pub item_id: String,
    /// Where it plays from.
    pub url: String,
    /// Whether it was watched.
    pub played: bool,
    /// Resume position in seconds.
    pub position_secs: f64,
    /// Its length in seconds, 0 when unknown.
    pub duration_secs: f64,
    /// When it was last played, in seconds since the Unix epoch; 0 if never.
    pub seen_at: u64,
}

/// A film or series on a server.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerItem {
    /// The server's id for it.
    pub item_id: String,
    /// The library's id: `tmdb:…` when the server knows it, else its own.
    pub title_id: String,
    /// Its `TMDB` id.
    pub tmdb_id: Option<u64>,
    /// Its `IMDb` id.
    pub imdb_id: Option<String>,
    /// Film or series.
    pub kind: TitleKind,
    /// Display name.
    pub name: String,
    /// The film itself; a series has [`ServerEpisode`]s.
    pub video: Option<ServerVideo>,
}

/// One episode on a server.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerEpisode {
    /// Season number.
    pub season: u32,
    /// Episode number.
    pub episode: u32,
    /// Its file.
    pub video: ServerVideo,
}

/// Where the viewer is in a video, for telling its server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    /// Playback started.
    Started,
    /// Still playing.
    Progress,
    /// The viewer left it.
    Stopped,
    /// It was watched to the end.
    Finished,
}

/// Tells `server` where the viewer is in one of its videos.
///
/// # Errors
/// Fails when the server can't be reached or turns it down.
pub async fn report(
    server: &MediaServer,
    item_id: &str,
    state: PlayState,
    position_secs: f64,
    duration_secs: f64,
) -> anyhow::Result<()> {
    match server.kind {
        ServerKind::Plex => {
            plex::report(server, item_id, state, position_secs, duration_secs).await
        }
        ServerKind::Jellyfin | ServerKind::Emby => {
            jellyfin::report(server, item_id, state, position_secs).await
        }
    }
}

/// Lists the films and series on `server`.
///
/// # Errors
/// Fails when the server can't be reached or turns it down.
pub async fn list_items(server: &MediaServer) -> anyhow::Result<Vec<ServerItem>> {
    match server.kind {
        ServerKind::Plex => plex::list_items(server).await,
        ServerKind::Jellyfin | ServerKind::Emby => jellyfin::list_items(server).await,
    }
}

/// Lists the episodes of a series on `server`.
///
/// # Errors
/// Fails when the server can't be reached or turns it down.
pub async fn list_episodes(
    server: &MediaServer,
    item_id: &str,
) -> anyhow::Result<Vec<ServerEpisode>> {
    match server.kind {
        ServerKind::Plex => plex::list_episodes(server, item_id).await,
        ServerKind::Jellyfin | ServerKind::Emby => jellyfin::list_episodes(server, item_id).await,
    }
}
