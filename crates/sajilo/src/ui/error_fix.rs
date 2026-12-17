//! The one button an error toast offers: the most likely fix for what went
//! wrong, read from the message. Errors come from many places with their own
//! wording, so this matches words, not exact messages.

use super::Screen;

/// Where the fix button takes the viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    /// Settings, searching for this.
    Settings(&'static str),
    /// Another page.
    Go(Screen),
}

/// Words to look for (any of them, ignoring case), the button's label and
/// where it goes. The first match wins, so narrower rules come first.
const RULES: &[(&[&str], &str, Fix)] = &[
    (
        &["disk is full", "free some space", "no space left"],
        "Open Downloads",
        Fix::Go(Screen::Downloads),
    ),
    (
        &["doesn't seem to be working", "no stream urls"],
        "Other channels",
        Fix::Go(Screen::Tv),
    ),
    (
        &["isn't in your folders"],
        "Check folders",
        Fix::Settings("folders"),
    ),
    (
        &["add-on", "addon"],
        "Check add-ons",
        Fix::Settings("add-ons"),
    ),
    (&["indexer"], "Check indexers", Fix::Settings("indexers")),
    (
        &["debrid", "torbox", "premiumize"],
        "Check debrid",
        Fix::Settings("debrid"),
    ),
    (&["vpn", "proxy"], "Check VPN", Fix::Settings("vpn")),
    (&["tmdb"], "Check TMDB key", Fix::Settings("tmdb")),
    (
        &["trakt", "simkl", "anilist", "myanimelist"],
        "Check accounts",
        Fix::Settings("trakt"),
    ),
    (
        &["opensubtitles", "subdl"],
        "Check subtitle keys",
        Fix::Settings("opensubtitles"),
    ),
];

/// The fix to offer for `message`, with its button label, if one fits.
#[must_use]
pub fn for_message(message: &str) -> Option<(&'static str, Fix)> {
    let lower = message.to_lowercase();
    RULES
        .iter()
        .find(|(words, _, _)| words.iter().any(|w| lower.contains(w)))
        .map(|(_, label, fix)| (*label, fix.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(message: &str) -> Option<Fix> {
        for_message(message).map(|(_, f)| f)
    }

    #[test]
    fn common_errors_get_a_fix() {
        assert_eq!(
            fix("Your disk is full, so downloading stopped. Free some space on the drive"),
            Some(Fix::Go(Screen::Downloads))
        );
        assert_eq!(
            fix("BBC One doesn't seem to be working right now."),
            Some(Fix::Go(Screen::Tv))
        );
        assert_eq!(
            fix("couldn't save the add-on list: denied"),
            Some(Fix::Settings("add-ons"))
        );
        assert_eq!(
            fix("Real-Debrid said the token is invalid"),
            Some(Fix::Settings("debrid"))
        );
        assert_eq!(
            fix("VPN is off: downloads paused"),
            Some(Fix::Settings("vpn"))
        );
    }

    #[test]
    fn unrelated_errors_get_no_button() {
        assert_eq!(fix("couldn't save library: permission denied"), None);
        assert_eq!(fix(""), None);
    }

    /// A rule that searches Settings for nothing would open an empty page.
    #[test]
    fn every_settings_fix_finds_a_setting() {
        for (_, _, fix) in RULES {
            if let Fix::Settings(query) = fix {
                assert!(
                    !super::super::settings_index::search(query).is_empty(),
                    "{query:?} finds no setting"
                );
            }
        }
    }
}
