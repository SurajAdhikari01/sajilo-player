//! Home sharing: this computer as a media server for the house.
//!
//! Any phone, tablet or computer on the same Wi-Fi opens the address Sajilo
//! shows (the computer's IP), picks a household
//! profile (with its PIN, if it has one) or continues as a guest, and browses
//! and plays the library in the browser. Scanning the code in Sajilo signs the
//! phone straight in as the profile in use on the computer.
//!
//! What each profile and the guest may see is set in Settings › Home sharing.
//! Each profile keeps its own place in every video; a guest's is kept only
//! while their session lasts, so a visitor never changes what the computer's
//! viewer has watched (or what gets deleted once watched).

pub mod discovery;
pub mod gate;
pub mod hls;
pub mod media;
pub mod pages;
pub mod party;
pub mod routes;
pub mod sessions;

use serde::{Deserialize, Serialize};

/// Which titles someone may see and play.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleAccess {
    /// The whole library.
    #[default]
    Everything,
    /// Only these title ids.
    Only(Vec<String>),
}

impl TitleAccess {
    /// Whether title `title_id` is allowed.
    #[must_use]
    pub fn allows(&self, title_id: &str) -> bool {
        match self {
            Self::Everything => true,
            Self::Only(ids) => ids.iter().any(|id| id == title_id),
        }
    }

    /// Whether this is the default (everything), for skipping it when saved.
    #[must_use]
    pub const fn is_everything(&self) -> bool {
        matches!(self, Self::Everything)
    }
}

/// Settings › Home sharing, saved in `library.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeSharing {
    /// Serve the library to the house; turned on the first time the viewer
    /// opens the phone code, and started with the app from then on.
    pub enabled: bool,
    /// The name devices see; empty uses "Sajilo".
    pub name: String,
    /// Anyone on the Wi-Fi may continue as a guest, without a profile.
    pub guest: bool,
    /// What a guest may see.
    pub guest_access: TitleAccess,
    /// A device the computer hasn't seen must ask, and someone here allows
    /// it. Devices allowed before, and phones that scan the code on this
    /// screen, come straight in.
    pub ask_new_devices: bool,
}

impl Default for HomeSharing {
    fn default() -> Self {
        Self {
            enabled: false,
            name: String::new(),
            guest: true,
            guest_access: TitleAccess::Everything,
            ask_new_devices: true,
        }
    }
}

impl HomeSharing {
    /// The name shown on the sign-in page and announced on the network.
    #[must_use]
    pub fn display_name(&self) -> &str {
        let name = self.name.trim();
        if name.is_empty() { "Sajilo" } else { name }
    }
}

/// A household profile's home-sharing rules, kept with the profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileSharing {
    /// Not offered on other devices: it can only be used on this computer.
    pub hidden: bool,
    /// What it may see on other devices.
    #[serde(skip_serializing_if = "TitleAccess::is_everything")]
    pub access: TitleAccess,
    /// May search for new titles on other devices and have the computer get
    /// them (only with access to everything).
    pub browse: bool,
}

impl Default for ProfileSharing {
    fn default() -> Self {
        Self {
            hidden: false,
            access: TitleAccess::Everything,
            browse: true,
        }
    }
}

impl ProfileSharing {
    /// Whether these are the defaults, for skipping them when saved.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Who a signed-in device is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// A household profile, by id.
    Profile(String),
    /// A guest.
    Guest,
}

impl Who {
    /// The profile's id, for one.
    #[must_use]
    pub fn profile(&self) -> Option<&str> {
        match self {
            Self::Profile(id) => Some(id),
            Self::Guest => None,
        }
    }
}

/// A profile as devices see it on the sign-in page, with what the server
/// needs to check its PIN and filter the library.
#[expect(clippy::struct_excessive_bools, reason = "independent switches")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Profile id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Avatar colour index.
    pub avatar: u8,
    /// The stored PIN hash (`library::profiles::pin_hash`), if it has a PIN.
    pub pin: Option<String>,
    /// What it may see.
    pub access: TitleAccess,
    /// The profile in use on the computer: signing in by the code there
    /// becomes this profile.
    pub owner: bool,
    /// Shown on the sign-in page. A hidden profile is still the one the
    /// computer's code signs in as while it's in use there.
    pub listed: bool,
    /// May find new titles and have the computer get them.
    pub browse: bool,
    /// A Kids profile: only titles rated for children.
    pub kids: bool,
}

/// Everything the server needs to know about who may sign in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Directory {
    /// The server's name.
    pub name: String,
    /// What a guest may see; `None` when guests aren't allowed.
    pub guest: Option<TitleAccess>,
    /// Profiles offered on other devices.
    pub members: Vec<Member>,
    /// New devices must ask to join.
    pub ask: bool,
}

impl Directory {
    /// What `who` may see, or `None` when they may no longer sign in (the
    /// profile was removed or hidden, or guests were turned off).
    #[must_use]
    pub fn access(&self, who: &Who) -> Option<&TitleAccess> {
        match who {
            Who::Guest => self.guest.as_ref(),
            Who::Profile(id) => self.member(id).map(|m| &m.access),
        }
    }

    /// The profile with id `id`, if offered.
    #[must_use]
    pub fn member(&self, id: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.id == id)
    }

    /// The profile in use on the computer.
    #[must_use]
    pub fn owner(&self) -> Option<&Member> {
        self.members.iter().find(|m| m.owner)
    }

    /// The name shown for `who`.
    #[must_use]
    pub fn name_of(&self, who: &Who) -> String {
        match who {
            Who::Guest => "Guest".to_owned(),
            Who::Profile(id) => self
                .member(id)
                .map_or_else(|| "Someone".to_owned(), |m| m.name.clone()),
        }
    }
}

/// Builds the [`Directory`] from the library's settings and profiles.
#[must_use]
pub fn directory(library: &crate::library::Library) -> Directory {
    let sharing = &library.settings.home_sharing;
    Directory {
        name: sharing.display_name().to_owned(),
        guest: sharing.guest.then(|| sharing.guest_access.clone()),
        ask: sharing.ask_new_devices,
        members: library
            .profiles
            .iter()
            .filter(|p| !p.sharing.hidden || p.id == library.active_profile)
            .map(|p| Member {
                id: p.id.clone(),
                name: p.name.clone(),
                avatar: p.avatar,
                pin: p.pin.clone(),
                access: p.sharing.access.clone(),
                owner: p.id == library.active_profile,
                listed: !p.sharing.hidden,
                browse: p.sharing.browse,
                kids: p.kids_safe,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_lists_only_what_was_chosen() {
        assert!(TitleAccess::Everything.allows("tt1"));
        let only = TitleAccess::Only(vec!["tt1".to_owned()]);
        assert!(only.allows("tt1"));
        assert!(!only.allows("tt2"));
    }

    #[test]
    fn removed_profiles_and_guests_lose_access() {
        let dir = Directory {
            name: "Sajilo".to_owned(),
            guest: None,
            members: vec![Member {
                id: "mom".to_owned(),
                name: "Mom".to_owned(),
                avatar: 1,
                pin: None,
                access: TitleAccess::Everything,
                owner: false,
                listed: true,
                browse: true,
                kids: false,
            }],
            ask: true,
        };
        assert!(dir.access(&Who::Guest).is_none());
        assert!(dir.access(&Who::Profile("mom".to_owned())).is_some());
        assert!(dir.access(&Who::Profile("gone".to_owned())).is_none());
        assert_eq!(dir.name_of(&Who::Guest), "Guest");
    }

    #[test]
    fn the_computers_profile_is_offered_even_when_hidden() {
        let mut library = crate::library::Library::default();
        library.ensure_default_profile();
        let kids = library.create_profile("Kids", true);
        for p in &mut library.profiles {
            p.sharing.hidden = true;
        }
        let dir = directory(&library);
        assert_eq!(dir.members.len(), 1);
        assert!(dir.owner().is_some_and(|m| !m.listed));
        assert!(dir.member(&kids).is_none());
    }
}
