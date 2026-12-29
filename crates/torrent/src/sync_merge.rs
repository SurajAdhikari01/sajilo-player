//! Joins a backup, or another device's library, into this one: what was
//! watched, lists, profiles, and the settings not chosen here yet.

use std::collections::HashMap;

use serde_json::Value;

use crate::addon::store::AddonStore;
use crate::library::profiles::{HouseholdProfile, ProfileTitleState};
use crate::library::{Library, Settings, Title};
use crate::sync_bundle::{BackupBundle, MergeReport};
use crate::trackers::Ids;
use crate::trackers::plan::Index;

/// Settings that belong to one computer, never taken from another.
const THIS_COMPUTER: [&str; 12] = [
    "download_dir",
    "folders",
    "vpn_interface",
    "socks5_proxy",
    "torznab_server",
    "home_sharing",
    "lan_streaming",
    "fullscreen_screen",
    "volume",
    "muted",
    "onboarding_done",
    "notify_defaults_applied",
];

/// Merges `bundle` into `library` and `addons` without losing local progress.
pub fn merge_bundle(
    library: &mut Library,
    addons: &mut AddonStore,
    bundle: BackupBundle,
) -> MergeReport {
    let mut report = MergeReport::default();
    for addon in bundle.addons.addons {
        let exists = addons
            .addons
            .iter()
            .any(|a| a.manifest.id == addon.manifest.id || a.manifest_url == addon.manifest_url);
        if !exists {
            addons.upsert(addon);
            report.addons_added += 1;
        }
    }
    let theirs = bundle.library;
    report.settings_taken = fill_settings(&mut library.settings, &theirs.settings);

    library.ensure_default_profile();
    for profile in &theirs.profiles {
        if !library.profiles.iter().any(|p| p.id == profile.id) {
            library.profiles.push(HouseholdProfile {
                titles: Vec::new(),
                ..profile.clone()
            });
        }
    }
    // Titles carry the watch state of the profile that was active there. Another
    // device sharing only its titles doesn't say which: then it is this one.
    let viewer = if theirs
        .profiles
        .iter()
        .any(|p| p.id == theirs.active_profile)
    {
        theirs.active_profile
    } else {
        library.active_profile.clone()
    };

    let mut by_id: HashMap<String, usize> = library
        .titles
        .iter()
        .enumerate()
        .map(|(at, t)| (t.id.clone(), at))
        .collect();
    let mut index = Index::of(library);
    for mut title in theirs.titles {
        let state = take_state(&mut title);
        let ids = Ids::of(&title);
        let known = by_id
            .get(&title.id)
            .copied()
            .or_else(|| index.find_ids(title.kind, &ids));
        let their_id = title.id.clone();
        let at = known.unwrap_or_else(|| {
            let at = library.titles.len();
            index.add(title.kind, ids, at);
            library.titles.push(title);
            report.titles_added += 1;
            at
        });
        by_id.insert(their_id, at);
        report.progress_updated += join_state(library, &viewer, at, state);
    }
    for profile in theirs.profiles.into_iter().filter(|p| p.id != viewer) {
        for state in profile.titles {
            if let Some(&at) = by_id.get(&state.title_id) {
                report.progress_updated += join_state(library, &profile.id, at, state);
            }
        }
    }

    for event in theirs.history {
        if !library.history.contains(&event) {
            library.history.push(event);
        }
    }
    library.history.sort_by_key(|e| e.at);
    for word in theirs.words {
        if !library.words.iter().any(|w| w.word == word.word) {
            library.words.push(word);
        }
    }
    library.words.sort_by_key(|w| w.at);
    for channel in theirs.iptv_favorites {
        if !library.iptv_favorites.contains(&channel) {
            library.iptv_favorites.push(channel);
        }
    }
    report
}

/// Takes every setting still at its default here that `theirs` changed. What the
/// viewer chose on this device stays. Returns how many were taken.
fn fill_settings(ours: &mut Settings, theirs: &Settings) -> usize {
    let fields = |settings: &Settings| match serde_json::to_value(settings) {
        Ok(Value::Object(fields)) => fields,
        _ => serde_json::Map::new(),
    };
    let default = fields(&Settings::default());
    let mut merged = fields(ours);
    let mut taken = 0;
    for (name, value) in fields(theirs) {
        if THIS_COMPUTER.contains(&name.as_str()) {
            continue;
        }
        // A field left out of the file is one that is still empty.
        let usual = default.get(&name);
        if merged.get(&name) == usual && usual != Some(&value) {
            merged.insert(name, value);
            taken += 1;
        }
    }
    if taken > 0
        && let Ok(settings) = serde_json::from_value(Value::Object(merged))
    {
        *ours = settings;
        return taken;
    }
    0
}

/// Moves the watch state out of `title`, leaving what every profile shares.
pub fn take_state(title: &mut Title) -> ProfileTitleState {
    ProfileTitleState {
        title_id: title.id.clone(),
        progress: std::mem::take(&mut title.progress),
        last_watched_at: std::mem::take(&mut title.last_watched_at),
        watchlist: std::mem::take(&mut title.watchlist),
        favorite: std::mem::take(&mut title.favorite),
        follow: std::mem::take(&mut title.follow),
        followed_at: std::mem::take(&mut title.followed_at),
        tracks: std::mem::take(&mut title.tracks),
        continue_hidden_at: std::mem::take(&mut title.continue_hidden_at),
    }
}

/// Puts the watch state [`take_state`] took back into `title`.
pub fn put_state(title: &mut Title, state: ProfileTitleState) {
    title.progress = state.progress;
    title.last_watched_at = state.last_watched_at;
    title.watchlist = state.watchlist;
    title.favorite = state.favorite;
    title.follow = state.follow;
    title.followed_at = state.followed_at;
    title.tracks = state.tracks;
    title.continue_hidden_at = state.continue_hidden_at;
}

/// Joins `theirs` into what profile `viewer` did with title number `at`.
/// Returns how many videos changed.
fn join_state(library: &mut Library, viewer: &str, at: usize, theirs: ProfileTitleState) -> usize {
    if viewer == library.active_profile {
        let title = &mut library.titles[at];
        let mut state = take_state(title);
        let changed = join(&mut state, theirs);
        put_state(title, state);
        return changed;
    }
    let title_id = library.titles[at].id.clone();
    let Some(profile) = library.profiles.iter_mut().find(|p| p.id == viewer) else {
        return 0;
    };
    if let Some(state) = profile.titles.iter_mut().find(|t| t.title_id == title_id) {
        return join(state, theirs);
    }
    let mut state = ProfileTitleState {
        title_id,
        ..ProfileTitleState::default()
    };
    let changed = join(&mut state, theirs);
    profile.titles.push(state);
    changed
}

fn join(ours: &mut ProfileTitleState, theirs: ProfileTitleState) -> usize {
    let mut changed = 0;
    for (key, place) in theirs.progress {
        let ours = ours.progress.entry(key).or_default();
        let before = ours.clone();
        ours.merge(place);
        changed += usize::from(before != *ours);
    }
    ours.last_watched_at = ours.last_watched_at.max(theirs.last_watched_at);
    ours.continue_hidden_at = ours.continue_hidden_at.max(theirs.continue_hidden_at);
    ours.watchlist |= theirs.watchlist;
    ours.favorite |= theirs.favorite;
    if theirs.follow && !ours.follow {
        ours.follow = true;
        ours.followed_at = theirs.followed_at;
    }
    if ours.tracks.is_empty() {
        ours.tracks = theirs.tracks;
    }
    changed
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;
    use crate::library::{MOVIE_KEY, Progress, TitleKind};

    fn film(id: &str, imdb: Option<&str>, seen_at: u64) -> Title {
        Title {
            id: id.to_owned(),
            kind: TitleKind::Movie,
            name: "Matrix".to_owned(),
            imdb_id: imdb.map(str::to_owned),
            last_watched_at: seen_at,
            progress: std::iter::once((
                MOVIE_KEY.to_owned(),
                Progress {
                    position_secs: 100.0,
                    last_watched_at: seen_at,
                    ..Progress::default()
                },
            ))
            .collect(),
            ..Title::default()
        }
    }

    fn bundle(library: Library) -> BackupBundle {
        BackupBundle {
            library,
            ..BackupBundle::default()
        }
    }

    #[test]
    fn one_film_under_two_ids_stays_one() {
        let mut ours = Library::default();
        ours.titles
            .push(film("tmdb:movie:603", Some("tt0133093"), 50));
        let mut theirs = Library::default();
        theirs.titles.push(film("tt0133093", None, 200));
        let copy = bundle(theirs);

        let report = merge_bundle(&mut ours, &mut AddonStore::default(), copy.clone());
        assert_eq!((report.titles_added, report.progress_updated), (0, 1));
        assert_eq!(ours.titles.len(), 1);
        assert_eq!(ours.titles[0].last_watched_at, 200);

        // The same backup again changes nothing, and says so.
        let report = merge_bundle(&mut ours, &mut AddonStore::default(), copy);
        assert_eq!(report, MergeReport::default());
    }

    #[test]
    fn each_profile_keeps_its_own_history() {
        let mut theirs = Library::default();
        theirs.titles.push(film("tmdb:movie:603", None, 200));
        let kid = theirs.create_profile("Kid", true);
        theirs.switch_profile(&kid);
        assert_eq!(theirs.active_profile, kid);
        theirs.titles[0].favorite = true;

        let mut ours = Library::default();
        merge_bundle(&mut ours, &mut AddonStore::default(), bundle(theirs));
        assert_eq!(ours.active_profile, "default");
        assert!(!ours.titles[0].favorite, "that was the other profile");
        assert_eq!(ours.titles[0].last_watched_at, 200);
        assert!(ours.switch_profile(&kid), "the profile came along");
        assert!(ours.titles[0].favorite);
        assert!(ours.titles[0].progress.is_empty());
    }

    #[test]
    fn settings_fill_in_what_was_not_chosen_here() {
        let mut ours = Library::default();
        ours.settings.subtitle_languages = "ne".to_owned();
        ours.settings.download_dir = "/here".into();
        let mut theirs = Library::default();
        theirs.settings.subtitle_languages = "fr".to_owned();
        theirs.settings.download_dir = "/there".into();
        theirs.settings.tmdb_api_key = "key".to_owned();
        theirs.settings.auto_skip = !theirs.settings.auto_skip;
        let auto_skip = theirs.settings.auto_skip;

        let report = merge_bundle(&mut ours, &mut AddonStore::default(), bundle(theirs));
        assert_eq!(report.settings_taken, 2);
        assert_eq!(ours.settings.subtitle_languages, "ne");
        assert_eq!(ours.settings.download_dir.to_str().expect("path"), "/here");
        assert_eq!(ours.settings.tmdb_api_key, "key");
        assert_eq!(ours.settings.auto_skip, auto_skip);
    }
}
