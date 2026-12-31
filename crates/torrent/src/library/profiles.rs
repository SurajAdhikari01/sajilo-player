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
    /// Which of the avatar colours it shows.
    pub avatar: u8,
    /// Hash of the PIN asked before switching to it, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// Per-title watch state saved when another profile is active.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<ProfileTitleState>,
    /// How subtitles look for this profile, saved when another profile is
    /// active; `None` takes whatever the last profile used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_style: Option<crate::player::SubtitleStyle>,
    /// Whether it's offered on phones and what it may see there.
    #[serde(
        default,
        skip_serializing_if = "crate::home::ProfileSharing::is_default"
    )]
    pub sharing: crate::home::ProfileSharing,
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
    /// The audio and subtitle tracks this profile picked. Files from before
    /// tracks were kept per profile leave them with the profile that was active.
    #[serde(default, skip_serializing_if = "crate::player::TrackMemory::is_empty")]
    pub tracks: crate::player::TrackMemory,
    /// When this profile took it off Continue watching.
    #[serde(default, skip_serializing_if = "super::is_zero")]
    pub continue_hidden_at: u64,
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
                ..HouseholdProfile::default()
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
                ..HouseholdProfile::default()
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
        let avatar = u8::try_from(self.profiles.len() % 8).unwrap_or_default();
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
            avatar,
            ..HouseholdProfile::default()
        });
        id
    }

    /// Changes a profile's name, Kids mode and avatar colour.
    pub fn update_profile(&mut self, id: &str, name: &str, kids_safe: bool, avatar: u8) -> bool {
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        let name = name.trim();
        if !name.is_empty() {
            name.clone_into(&mut profile.name);
        }
        profile.kids_safe = kids_safe;
        profile.avatar = avatar;
        true
    }

    /// Sets a profile's PIN (digits only), or removes it with `None`.
    pub fn set_profile_pin(&mut self, id: &str, pin: Option<&str>) -> bool {
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        profile.pin = pin
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| pin_hash(id, p));
        true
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
                tracks: t.tracks.clone(),
                continue_hidden_at: t.continue_hidden_at,
            })
            .collect();
        let style = self.settings.subtitle_style;
        if let Some(cur) = self
            .profiles
            .iter_mut()
            .find(|p| p.id == self.active_profile)
        {
            cur.titles = current_snapshot;
            cur.subtitle_style = Some(style);
        }
        if let Some(own) = self
            .profiles
            .iter()
            .find(|p| p.id == target_id)
            .and_then(|p| p.subtitle_style)
        {
            self.settings.subtitle_style = own;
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
                title.tracks.clone_from(&saved.tracks);
                title.continue_hidden_at = saved.continue_hidden_at;
            } else {
                title.progress.clear();
                title.last_watched_at = 0;
                title.watchlist = false;
                title.favorite = false;
                title.follow = false;
                title.followed_at = 0;
                title.tracks = crate::player::TrackMemory::default();
                title.continue_hidden_at = 0;
            }
        }
        target_id.clone_into(&mut self.active_profile);
        true
    }

    /// Profile `profile_id`'s place in video `key` of title `title_id`: the
    /// library's own for the active profile, the profile's saved state for
    /// the others.
    #[must_use]
    pub fn progress_as(&self, profile_id: &str, title_id: &str, key: &str) -> Option<&Progress> {
        if profile_id == self.active_profile {
            return self.title(title_id)?.progress.get(key);
        }
        self.profiles
            .iter()
            .find(|p| p.id == profile_id)?
            .titles
            .iter()
            .find(|t| t.title_id == title_id)?
            .progress
            .get(key)
    }

    /// Puts back a place written after the library was saved. False when the
    /// library already knows a later one, or the profile or title is gone.
    pub fn put_progress(&mut self, video: &super::journal::Video, progress: Progress) -> bool {
        let at = progress.last_watched_at;
        if self
            .progress_as(&video.profile, &video.title, &video.key)
            .is_some_and(|known| known.last_watched_at >= at)
            || !self.record_progress_as(
                &video.profile,
                &video.title,
                &video.key,
                progress.position_secs,
                progress.duration_secs,
                at,
            )
        {
            return false;
        }
        // As it was, watched or not: that is decided when a video is left.
        let state = if video.profile == self.active_profile {
            self.title_mut(&video.title).map(|t| &mut t.progress)
        } else {
            self.profiles
                .iter_mut()
                .find(|p| p.id == video.profile)
                .and_then(|p| p.titles.iter_mut().find(|t| t.title_id == video.title))
                .map(|t| &mut t.progress)
        };
        if let Some(state) = state {
            state.insert(video.key.clone(), progress);
        }
        true
    }

    /// Records that profile `profile_id` got to `position_secs` of video
    /// `key` of title `title_id` (on another device), marking it watched past
    /// the watched threshold. False when the profile or title is gone.
    pub fn record_progress_as(
        &mut self,
        profile_id: &str,
        title_id: &str,
        key: &str,
        position_secs: f64,
        duration_secs: f64,
        now: u64,
    ) -> bool {
        let threshold = self.settings.watched_threshold;
        let update = |progress: &mut Progress| {
            if duration_secs > 0.0 {
                progress.duration_secs = duration_secs;
            }
            progress.record_position(position_secs, now);
            if progress.duration_secs > 0.0 && position_secs >= progress.duration_secs * threshold {
                progress.watched = true;
            }
        };
        if profile_id == self.active_profile {
            let Some(title) = self.title_mut(title_id) else {
                return false;
            };
            update(title.progress.entry(key.to_owned()).or_default());
            title.last_watched_at = now;
            return true;
        }
        let Some(state) = self.saved_state(profile_id, title_id) else {
            return false;
        };
        update(state.progress.entry(key.to_owned()).or_default());
        state.last_watched_at = now;
        true
    }

    /// What a profile that isn't in use has saved for a title, made if it has
    /// nothing yet. `None` when the profile or title is gone.
    pub(crate) fn saved_state(
        &mut self,
        profile_id: &str,
        title_id: &str,
    ) -> Option<&mut ProfileTitleState> {
        self.title(title_id)?;
        let profile = self.profiles.iter_mut().find(|p| p.id == profile_id)?;
        let known = profile.titles.iter().position(|t| t.title_id == title_id);
        let at = known.unwrap_or_else(|| {
            profile.titles.push(ProfileTitleState {
                title_id: title_id.to_owned(),
                ..ProfileTitleState::default()
            });
            profile.titles.len() - 1
        });
        profile.titles.get_mut(at)
    }

    /// Marks video `key` of title `title_id` watched, or not, for profile
    /// `profile_id`. False when the profile or title is gone.
    pub fn set_watched_as(
        &mut self,
        profile_id: &str,
        title_id: &str,
        key: &str,
        watched: bool,
        now: u64,
    ) -> bool {
        let progress = if profile_id == self.active_profile {
            self.title_mut(title_id).map(|t| &mut t.progress)
        } else {
            self.saved_state(profile_id, title_id)
                .map(|s| &mut s.progress)
        };
        let Some(progress) = progress else {
            return false;
        };
        let place = progress.entry(key.to_owned()).or_default();
        place.watched = watched;
        place.last_watched_at = now;
        if !watched {
            place.position_secs = 0.0;
        }
        true
    }

    /// Puts title `title_id` on the Watchlist of a profile that isn't in use,
    /// or takes it off. False when the profile or title is gone.
    pub fn set_saved_watchlist(&mut self, profile_id: &str, title_id: &str, on: bool) -> bool {
        self.saved_state(profile_id, title_id)
            .map(|state| state.watchlist = on)
            .is_some()
    }

    /// Every profile's Watchlist, by profile id.
    #[must_use]
    pub fn watchlists(
        &self,
    ) -> std::collections::HashMap<String, std::collections::HashSet<String>> {
        let ids = self.profiles.iter().map(|p| &p.id);
        ids.map(|id| (id.clone(), self.watchlist_of(id))).collect()
    }

    /// The ids of the titles on a profile's Watchlist.
    #[must_use]
    pub fn watchlist_of(&self, profile_id: &str) -> std::collections::HashSet<String> {
        if profile_id == self.active_profile {
            let mine = self.titles.iter().filter(|t| t.watchlist);
            return mine.map(|t| t.id.clone()).collect();
        }
        let saved = self.profiles.iter().find(|p| p.id == profile_id);
        saved
            .into_iter()
            .flat_map(|p| &p.titles)
            .filter(|t| t.watchlist)
            .map(|t| t.title_id.clone())
            .collect()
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

/// The stored form of profile `id`'s PIN. A PIN keeps others in the house
/// out of a profile; it is not meant to protect the file it is stored in.
#[must_use]
pub fn pin_hash(id: &str, pin: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in "sajilo-profile-pin\0"
        .bytes()
        .chain(id.bytes())
        .chain(std::iter::once(0))
        .chain(pin.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Download, Title};

    #[test]
    fn other_devices_keep_each_profiles_place_apart() {
        let mut lib = Library::default();
        lib.ensure_default_profile();
        lib.titles.push(Title {
            id: "tt1".to_owned(),
            ..Title::default()
        });
        let mom = lib.create_profile("Mom", false);
        assert!(lib.record_progress_as(&mom, "tt1", "1:1", 600.0, 3000.0, 50));
        assert!(lib.record_progress_as("default", "tt1", "1:1", 120.0, 3000.0, 60));
        let mine = lib
            .progress_as("default", "tt1", "1:1")
            .map(|p| p.position_secs);
        let hers = lib.progress_as(&mom, "tt1", "1:1").map(|p| p.position_secs);
        assert_eq!(mine, Some(120.0));
        assert_eq!(hers, Some(600.0));
        assert!(lib.record_progress_as(&mom, "tt1", "1:1", 2950.0, 3000.0, 70));
        assert!(
            lib.progress_as(&mom, "tt1", "1:1")
                .is_some_and(|p| p.watched)
        );
        assert!(
            !lib.progress_as("default", "tt1", "1:1")
                .is_some_and(|p| p.watched)
        );
        assert!(!lib.record_progress_as(&mom, "gone", "1:1", 1.0, 2.0, 80));
        // Marked on a phone, for its own profile only.
        assert!(lib.set_watched_as(&mom, "tt1", "1:1", false, 90));
        assert!(lib.set_watched_as("default", "tt1", "1:1", true, 90));
        let watched = |who: &str| {
            lib.progress_as(who, "tt1", "1:1")
                .map(|p| (p.watched, p.position_secs))
        };
        assert_eq!(watched(&mom), Some((false, 0.0)));
        assert_eq!(watched("default"), Some((true, 120.0)));
        assert!(lib.set_saved_watchlist(&mom, "tt1", true));
        assert!(lib.watchlist_of(&mom).contains("tt1"));
        assert!(lib.watchlist_of("default").is_empty());
        assert!(!lib.set_saved_watchlist(&mom, "gone", true));
        assert!(!lib.record_progress_as("nobody", "tt1", "1:1", 1.0, 2.0, 80));
    }

    #[test]
    fn pins_are_hashed_per_profile_and_can_be_removed() {
        let mut lib = Library::default();
        let kids = lib.create_profile("Kids", true);
        assert!(lib.set_profile_pin(&kids, Some("1234")));
        let stored = lib
            .profiles
            .iter()
            .find(|p| p.id == kids)
            .and_then(|p| p.pin.clone());
        assert_eq!(stored, Some(pin_hash(&kids, "1234")));
        assert_ne!(stored, Some("1234".to_owned()));
        assert_ne!(pin_hash(&kids, "1234"), pin_hash("other", "1234"));
        assert!(lib.set_profile_pin(&kids, None));
        assert!(lib.profiles.iter().all(|p| p.pin.is_none()));
    }

    #[test]
    fn updating_a_profile_keeps_its_name_when_left_empty() {
        let mut lib = Library::default();
        let id = lib.create_profile("Sam", false);
        assert!(lib.update_profile(&id, "  ", true, 3));
        let p = lib
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .unwrap_or_default();
        assert_eq!((p.name.as_str(), p.kids_safe, p.avatar), ("Sam", true, 3));
    }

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
                tracks: crate::player::TrackMemory {
                    audio: None,
                    subtitle: Some(crate::player::SubtitleChoice::Off),
                    second: None,
                },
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
                .is_some_and(|t| !t.watchlist && t.last_watched_at == 0 && t.tracks.is_empty())
        );

        // Switching back restores Default's watchlist and watch timestamp.
        assert!(lib.switch_profile(DEFAULT_PROFILE_ID));
        assert!(!lib.is_kids_profile());
        assert!(lib.title("tt1").is_some_and(|t| t.watchlist
            && t.last_watched_at == 500
            && t.tracks.subtitle == Some(crate::player::SubtitleChoice::Off)));
    }

    #[test]
    fn each_profile_keeps_its_subtitle_look() {
        let mut lib = Library::default();
        lib.ensure_default_profile();
        lib.settings.subtitle_style.color = 0x00FF_FF00;
        let kids = lib.create_profile("Kids", true);
        // A profile with no look of its own takes the last one.
        assert!(lib.switch_profile(&kids));
        assert_eq!(lib.settings.subtitle_style.color, 0x00FF_FF00);
        lib.settings.subtitle_style.color = 0x00FF_FFFF;
        lib.settings.subtitle_style.outline = 40;
        assert!(lib.switch_profile(DEFAULT_PROFILE_ID));
        assert_eq!(lib.settings.subtitle_style.color, 0x00FF_FF00);
        assert!(lib.switch_profile(&kids));
        assert_eq!(
            (
                lib.settings.subtitle_style.color,
                lib.settings.subtitle_style.outline
            ),
            (0x00FF_FFFF, 40)
        );
    }
}
