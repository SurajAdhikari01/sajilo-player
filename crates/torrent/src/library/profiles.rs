//! Local household profiles sharing the same disk cache, add-ons, indexers,
//! and IPTV sources while keeping separate Continue Watching, Watchlist,
//! Favorites, Follow lists, and watched history.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Library, Progress};

/// Identifier of the built-in default profile.
pub const DEFAULT_PROFILE_ID: &str = "default";

/// One local household profile stored inside `library.json` (`VERSION = 2`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HouseholdProfile {
    /// Stable profile identifier.
    pub id: String,
    /// Display name shown in the profile switcher.
    pub name: String,
    /// When true, filters out NSFW Live TV channels.
    pub kids_safe: bool,
    /// Per-title watch state saved when another profile is active.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<ProfileTitleState>,
}

/// Per-profile watch history and lists for a single title.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileTitleState {
    /// Canonical title id.
    pub title_id: String,
    /// Watch progress per video key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub progress: BTreeMap<String, Progress>,
    /// Last watched timestamp (seconds since Unix epoch).
    #[serde(default, skip_serializing_if = "super::is_zero")]
    pub last_watched_at: u64,
    /// On this profile's Watchlist.
    pub watchlist: bool,
    /// On this profile's Favorites.
    pub favorite: bool,
    /// Followed by this profile.
    pub follow: bool,
    /// When it was followed.
    #[serde(default, skip_serializing_if = "super::is_zero")]
    pub followed_at: u64,
}

impl Library {
    /// Ensures at least the built-in `"Default"` profile exists and `active_profile`
    /// points to a valid entry. Existing single-user `library.json` files
    /// seamlessly become `"Default"` with zero migration loss.
    pub fn ensure_default_profile(&mut self) {
        if self.profiles.is_empty() {
            self.profiles.push(HouseholdProfile {
                id: DEFAULT_PROFILE_ID.to_owned(),
                name: "Default".to_owned(),
                kids_safe: false,
                titles: Vec::new(),
            });
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile) {
            self.active_profile = self.profiles[0].id.clone();
        }
    }

    /// The currently active profile metadata.
    #[must_use]
    pub fn active_profile_entry(&self) -> HouseholdProfile {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile)
            .cloned()
            .unwrap_or_else(|| HouseholdProfile {
                id: DEFAULT_PROFILE_ID.to_owned(),
                name: "Default".to_owned(),
                kids_safe: false,
                titles: Vec::new(),
            })
    }

    /// Whether the active profile has Kids/NSFW filtering enabled.
    #[must_use]
    pub fn is_kids_profile(&self) -> bool {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile)
            .is_some_and(|p| p.kids_safe)
    }

    /// Creates a new household profile and returns its id.
    pub fn create_profile(&mut self, name: &str, kids_safe: bool) -> String {
        self.ensure_default_profile();
        let trimmed = name.trim();
        let display = if trimmed.is_empty() {
            format!("Profile {}", self.profiles.len() + 1)
        } else {
            trimmed.to_owned()
        };
        let mut slug: String = display
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if slug.is_empty() {
            "profile".clone_into(&mut slug);
        }
        let mut id = slug.clone();
        let mut n = 2usize;
        while self.profiles.iter().any(|p| p.id == id) {
            id = format!("{slug}-{n}");
            n += 1;
        }
        self.profiles.push(HouseholdProfile {
            id: id.clone(),
            name: display,
            kids_safe,
            titles: Vec::new(),
        });
        id
    }

    /// Switches the active profile, saving the current profile's per-title watch
    /// state and restoring the target profile's state without touching shared
    /// downloads or sources. Returns `true` if the profile changed.
    pub fn switch_profile(&mut self, target_id: &str) -> bool {
        self.ensure_default_profile();
        if self.active_profile == target_id || !self.profiles.iter().any(|p| p.id == target_id) {
            return false;
        }
        let current_snapshot: Vec<ProfileTitleState> = self
            .titles
            .iter()
            .map(|t| ProfileTitleState {
                title_id: t.id.clone(),
                progress: t.progress.clone(),
                last_watched_at: t.last_watched_at,
                watchlist: t.watchlist,
                favorite: t.favorite,
                follow: t.follow,
                followed_at: t.followed_at,
            })
            .collect();
        if let Some(cur) = self
            .profiles
            .iter_mut()
            .find(|p| p.id == self.active_profile)
        {
            cur.titles = current_snapshot;
        }
        let target_titles = self
            .profiles
            .iter()
            .find(|p| p.id == target_id)
            .map(|p| p.titles.clone())
            .unwrap_or_default();
        for title in &mut self.titles {
            if let Some(saved) = target_titles.iter().find(|s| s.title_id == title.id) {
                title.progress.clone_from(&saved.progress);
                title.last_watched_at = saved.last_watched_at;
                title.watchlist = saved.watchlist;
                title.favorite = saved.favorite;
                title.follow = saved.follow;
                title.followed_at = saved.followed_at;
            } else {
                title.progress.clear();
                title.last_watched_at = 0;
                title.watchlist = false;
                title.favorite = false;
                title.follow = false;
                title.followed_at = 0;
            }
        }
        target_id.clone_into(&mut self.active_profile);
        true
    }

    /// Deletes a non-default profile. If it was active, switches to `"default"` first.
    pub fn delete_profile(&mut self, id: &str) -> bool {
        self.ensure_default_profile();
        if id == DEFAULT_PROFILE_ID {
            return false;
        }
        if self.active_profile == id {
            self.switch_profile(DEFAULT_PROFILE_ID);
        }
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        self.profiles.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Download, Title};

    #[test]
    fn switching_profiles_isolates_watch_state_and_shares_downloads() {
        let mut lib = Library::default();
        lib.add_download(
            Download {
                id: "dl1".to_owned(),
                title_id: "tt1".to_owned(),
                ..Download::default()
            },
            Some(Title {
                id: "tt1".to_owned(),
                name: "Movie".to_owned(),
                watchlist: true,
                last_watched_at: 500,
                ..Title::default()
            }),
        );
        let kids = lib.create_profile("Kids", true);
        assert!(lib.switch_profile(&kids));
        assert!(lib.is_kids_profile());
        // Shared download stays intact, but Kids has separate Watchlist/watched state.
        assert_eq!(lib.downloads.len(), 1);
        assert!(
            lib.title("tt1")
                .is_some_and(|t| !t.watchlist && t.last_watched_at == 0)
        );

        // Switching back restores Default's watchlist and watch timestamp.
        assert!(lib.switch_profile(DEFAULT_PROFILE_ID));
        assert!(!lib.is_kids_profile());
        assert!(
            lib.title("tt1")
                .is_some_and(|t| t.watchlist && t.last_watched_at == 500)
        );
    }
}
