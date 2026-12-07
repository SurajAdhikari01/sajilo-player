//! Media server integrations (Jellyfin, Emby, and Plex).

pub mod jellyfin;
pub mod plex;

use serde::{Deserialize, Serialize};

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
}
