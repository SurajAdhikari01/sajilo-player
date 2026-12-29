//! Keeps the viewer's own devices the same: what changed on one, a phone or a
//! computer, is taken over by the others the next time they meet.
//!
//! The library is laid out as small records ([`records`]): one setting, one
//! add-on, one episode's place. A [`Ledger`] remembers each record as it last
//! was and when it changed, so nothing that edits the library has to know about
//! syncing. Devices swap the records that are new to the other, removals
//! included, and for each one the latest change wins.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::addon::store::{AddonStore, InstalledAddon};
use crate::library::profiles::{HouseholdProfile, ProfileTitleState};
use crate::library::{Library, Origin, Progress, Settings, Title, WatchEvent};
use crate::player::TrackMemory;
use crate::sync_merge::{put_state, take_state};
use crate::words::SavedWord;

/// Parts of a record's name are kept apart by this; no id or address has it.
const SEP: char = '\u{1f}';

/// How long a removal is remembered. A device away for longer brings the
/// removed thing back.
const KEEP_REMOVALS_MS: u64 = 180 * 24 * 60 * 60 * 1000;

/// Settings about one device: its disk, screen, sound and network.
const THIS_DEVICE: [&str; 44] = [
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
    "notify_new_episode",
    "notify_ready_download",
    "notify_reminders",
    "lookahead",
    "prefetch_whole_show",
    "delete_watched",
    "cache_limit_gb",
    "min_free_gb",
    "downloads_at_once",
    "download_schedule",
    "pause_on_metered",
    "seeding_policy",
    "peer_transport",
    "public_trackers",
    "offline_mode",
    "output_delays",
    "ui_scale",
    "compact",
    "big_screen",
    "reduce_motion",
    "video_fit",
    "shader_preset",
    "anime_upscale",
    "smooth_motion",
    "smooth_motion_interpolation",
    "hover_previews",
    "ambient_light",
    "wheel_volume",
    "whisper_model",
    "discord",
    "check_updates",
    // Kept with each profile, as `style`.
    "subtitle_style",
];

/// Settings that sign in to something. They go along only if the viewer said
/// so when the devices were linked.
const SIGN_INS: [&str; 16] = [
    "tmdb_api_key",
    "opensubtitles_api_key",
    "subdl_api_key",
    "mdblist_api_key",
    "debrid_service",
    "debrid_token",
    "debrid_accounts",
    "trakt",
    "simkl",
    "anilist",
    "mal",
    "translator",
    "servers",
    "webdav_shares",
    "indexers",
    "iptv_sources",
];

/// What a title remembers for whoever watches it.
const TITLE_FIELDS: [&str; 9] = [
    "preferred_audio_lang",
    "preferred_subtitle_lang",
    "profile",
    "subtitle_style",
    "look",
    "speed",
    "reminders",
    "anime",
    "anime_audio",
];

/// One record as it last was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// When it changed, in milliseconds since the Unix epoch; never earlier
    /// than a change this device had already seen.
    pub at: u64,
    /// The device that changed it; settles two changes at the same moment.
    pub by: String,
    /// What it holds; `None` once removed.
    pub value: Option<Value>,
    /// This device's own count when it was written down, so that another can
    /// ask for what came after.
    pub seq: u64,
}

/// A record sent to another device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// The record's name.
    pub key: String,
    /// See [`Entry::at`].
    pub at: u64,
    /// See [`Entry::by`].
    pub by: String,
    /// See [`Entry::value`].
    pub value: Option<Value>,
}

/// Every record this device knows of, with when it changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ledger {
    /// This device's id.
    pub device: String,
    /// Tells this ledger from one begun again: its count starts over.
    pub born: u64,
    /// Sign-ins go along too.
    pub sign_ins: bool,
    /// The records by name.
    pub entries: BTreeMap<String, Entry>,
    seq: u64,
    latest: u64,
}

impl Ledger {
    /// An empty ledger for `device`. With `sign_ins`, API keys and accounts go
    /// along with the rest.
    #[must_use]
    pub fn new(device: String, sign_ins: bool) -> Self {
        Self {
            device,
            sign_ins,
            ..Self::default()
        }
    }

    /// The count another device should ask from next time.
    #[must_use]
    pub const fn seq(&self) -> u64 {
        self.seq
    }

    /// Writes down what changed in the library since the last time. Returns
    /// whether anything did.
    ///
    /// On the first call everything is new here but may be years old. It gets
    /// the earliest time there is, `first`, so that a later link never passes
    /// it off as a change made just now; episodes have the time they were seen.
    pub fn note(
        &mut self,
        library: &Library,
        addons: &AddonStore,
        now_ms: u64,
        first: u64,
    ) -> bool {
        let records = records(library, addons, self.sign_ins);
        let fresh = self.entries.is_empty();
        let before = self.seq;
        let at = now_ms.max(self.latest + 1);
        for (key, value) in &records {
            let known = self.entries.get(key);
            // Details of a title are looked up by each device; only that it is
            // there counts.
            let same = known.is_some_and(|e| {
                e.value.as_ref() == Some(value) || (e.value.is_some() && is_title(key))
            });
            if same {
                continue;
            }
            let seen = value["last_watched_at"].as_u64().unwrap_or(0) * 1000;
            let at = if fresh { seen.max(first) } else { at };
            let device = self.device.clone();
            self.write(key.clone(), at, device, Some(value.clone()));
        }
        let gone: Vec<String> = self
            .entries
            .iter()
            .filter(|(key, e)| {
                e.value.is_some()
                    && !is_title(key)
                    && !records.contains_key(*key)
                    && (self.sign_ins || !is_sign_in(key))
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in gone {
            let device = self.device.clone();
            self.write(key, at, device, None);
        }
        let old = now_ms.saturating_sub(KEEP_REMOVALS_MS);
        self.entries.retain(|_, e| e.value.is_some() || e.at > old);
        self.seq != before
    }

    /// The records written down after count `since`, for another device.
    /// Without `sign_ins` on both sides, those stay here.
    #[must_use]
    pub fn since(&self, since: u64, sign_ins: bool) -> Vec<Change> {
        self.entries
            .iter()
            .filter(|(key, e)| e.seq > since && ((sign_ins && self.sign_ins) || !is_sign_in(key)))
            .map(|(key, e)| Change {
                key: key.clone(),
                at: e.at,
                by: e.by.clone(),
                value: e.value.clone(),
            })
            .collect()
    }

    /// Takes over the changes that are later than what is known here, in the
    /// library too. Call [`Self::note`] first, so that nothing changed here is
    /// lost. Returns how many were taken.
    pub fn take(
        &mut self,
        changes: Vec<Change>,
        library: &mut Library,
        addons: &mut AddonStore,
    ) -> usize {
        let mut taken: Vec<Change> = changes
            .into_iter()
            .filter(|c| !is_this_device(&c.key) && (self.sign_ins || !is_sign_in(&c.key)))
            .filter(|c| {
                self.entries
                    .get(&c.key)
                    .is_none_or(|e| (c.at, &c.by) > (e.at, &e.by))
            })
            .collect();
        // Profiles come before what they watched, and titles too.
        taken.sort_by_key(|c| rank(&c.key));
        for c in &taken {
            self.write(c.key.clone(), c.at, c.by.clone(), c.value.clone());
        }
        let mut settings = Map::new();
        for change in &taken {
            self.apply(change, library, addons, &mut settings);
        }
        set_fields(&mut library.settings, settings);
        library.history.sort_by_key(|e| e.at);
        library.words.sort_by_key(|w| w.at);
        // What the library made of them is what counts as known: an older
        // version may drop a field, and that is no change to send back.
        let now = records(library, addons, self.sign_ins);
        for change in taken.iter().filter(|c| !is_title(&c.key)) {
            if let Some(entry) = self.entries.get_mut(&change.key) {
                entry.value = now.get(&change.key).cloned();
            }
        }
        taken.len()
    }

    fn write(&mut self, key: String, at: u64, by: String, value: Option<Value>) {
        self.seq += 1;
        self.latest = self.latest.max(at);
        let seq = self.seq;
        self.entries.insert(key, Entry { at, by, value, seq });
    }

    fn apply(
        &self,
        change: &Change,
        library: &mut Library,
        addons: &mut AddonStore,
        settings: &mut Map<String, Value>,
    ) {
        let value = change.value.as_ref();
        let parts: Vec<&str> = change.key.split(SEP).collect();
        match parts[..] {
            ["set", name] => {
                settings.insert(
                    name.to_owned(),
                    value.cloned().unwrap_or_else(|| usual(name)),
                );
            }
            ["addon", url] => apply_addon(addons, url, value),
            ["who", id] => apply_profile(library, id, value),
            ["style", id] => {
                let style = value.and_then(read);
                if id == library.active_profile {
                    library.settings.subtitle_style = style.unwrap_or_default();
                } else if let Some(p) = library.profiles.iter_mut().find(|p| p.id == id) {
                    p.subtitle_style = style;
                }
            }
            ["seen", who, title, video] => {
                let place: Option<Progress> = value.and_then(read);
                self.with_state(library, who, title, place.is_some(), |state| {
                    if let Some(place) = place {
                        state.last_watched_at = state.last_watched_at.max(place.last_watched_at);
                        state.progress.insert(video.to_owned(), place);
                    } else {
                        state.progress.remove(video);
                    }
                });
            }
            ["mark", who, title, name] => {
                self.with_state(library, who, title, value.is_some(), |state| {
                    apply_mark(state, name, value);
                });
            }
            ["title", id, name] if TITLE_FIELDS.contains(&name) => {
                if let Some(at) = self.title_at(library, id, value.is_some())
                    && let Some(title) = library.titles.get_mut(at)
                {
                    let value = value.cloned().unwrap_or_else(|| usual_of::<Title>(name));
                    set_fields(title, Map::from_iter([(name.to_owned(), value)]));
                }
            }
            ["channel", id] => {
                library.iptv_favorites.retain(|c| c != id);
                if value.is_some() {
                    library.iptv_favorites.push(id.to_owned());
                }
            }
            ["from", title, video] => self.apply_origin(library, title, video, value),
            ["word", word] => {
                library.words.retain(|w| w.word != word);
                library.words.extend(value.and_then(read::<SavedWord>));
            }
            ["event", ..] => {
                library.history.retain(|e| event_key(e) != change.key);
                library.history.extend(value.and_then(read::<WatchEvent>));
            }
            _ => {}
        }
    }

    /// Where title `id` is in the library; added from its own record if `add`.
    fn title_at(&self, library: &mut Library, id: &str, add: bool) -> Option<usize> {
        let known = library.titles.iter().position(|t| shared_id(t) == id);
        if known.is_some() || !add {
            return known;
        }
        let record = self.entries.get(&key(&["title", id]))?;
        library.titles.push(record.value.as_ref().and_then(read)?);
        Some(library.titles.len() - 1)
    }

    fn apply_origin(&self, library: &mut Library, title: &str, video: &str, to: Option<&Value>) {
        let Some(at) = self.title_at(library, title, to.is_some()) else {
            return;
        };
        let title_id = library.titles[at].id.clone();
        if let Some(origin) = to.and_then(read::<Origin>) {
            library.set_origin(Origin { title_id, ..origin });
        } else {
            library
                .origins
                .retain(|o| o.title_id != title_id || o.video_key != video);
        }
    }

    fn with_state(
        &self,
        library: &mut Library,
        who: &str,
        title: &str,
        add: bool,
        change: impl FnOnce(&mut ProfileTitleState),
    ) {
        let Some(at) = self.title_at(library, title, add) else {
            return;
        };
        if who == library.active_profile {
            let title = &mut library.titles[at];
            let mut state = take_state(title);
            change(&mut state);
            put_state(title, state);
            return;
        }
        let id = library.titles[at].id.clone();
        if let Some(state) = library.saved_state(who, &id) {
            change(state);
        }
    }
}

/// The library and add-ons as records by name. Only what differs from a new
/// library is listed: a setting put back to its usual value is gone from here.
#[must_use]
pub fn records(library: &Library, addons: &AddonStore, sign_ins: bool) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let mut put = |parts: &[&str], value: Value| {
        out.insert(key(parts), value);
    };
    let new = fields(&Settings::default());
    for (name, value) in fields(&library.settings) {
        let skip = THIS_DEVICE.contains(&name.as_str())
            || (!sign_ins && SIGN_INS.contains(&name.as_str()));
        if !skip && new.get(&name) != Some(&value) {
            put(&["set", &name], value);
        }
    }
    for addon in &addons.addons {
        put(&["addon", &addon.manifest_url], json!(addon));
    }
    for profile in &library.profiles {
        let active = profile.id == library.active_profile;
        let who = HouseholdProfile {
            titles: Vec::new(),
            subtitle_style: None,
            ..profile.clone()
        };
        put(&["who", &profile.id], json!(who));
        let style = if active {
            Some(library.settings.subtitle_style)
        } else {
            profile.subtitle_style
        };
        if let Some(style) = style.filter(|s| *s != crate::player::SubtitleStyle::default()) {
            put(&["style", &profile.id], json!(style));
        }
    }
    let new_title = fields(&Title::default());
    let by_id: BTreeMap<&str, &str> = library
        .titles
        .iter()
        .map(|t| (t.id.as_str(), shared_id(t)))
        .collect();
    let mut wanted = HashSet::new();
    for title in &library.titles {
        let id = shared_id(title);
        let state = take_state(&mut title.clone());
        if put_marks(&mut put, &library.active_profile, id, &state) {
            wanted.insert(id);
        }
        for (name, value) in fields(title) {
            if TITLE_FIELDS.contains(&name.as_str()) && new_title.get(&name) != Some(&value) {
                put(&["title", id, &name], value);
                wanted.insert(id);
            }
        }
    }
    for profile in &library.profiles {
        if profile.id == library.active_profile {
            continue;
        }
        for state in &profile.titles {
            if let Some(id) = by_id.get(state.title_id.as_str())
                && put_marks(&mut put, &profile.id, id, state)
            {
                wanted.insert(id);
            }
        }
    }
    for origin in &library.origins {
        if let Some(id) = by_id.get(origin.title_id.as_str()) {
            let bare = Origin {
                title_id: String::new(),
                ..origin.clone()
            };
            put(&["from", id, &origin.video_key], json!(bare));
            wanted.insert(id);
        }
    }
    for title in &library.titles {
        let id = shared_id(title);
        if wanted.contains(id) {
            put(&["title", id], json!(bare(title)));
        }
    }
    for channel in &library.iptv_favorites {
        put(&["channel", channel], Value::Bool(true));
    }
    for word in &library.words {
        put(&["word", &word.word], json!(word));
    }
    for event in &library.history {
        put(&[&event_key(event)], json!(event));
    }
    out
}

/// Lists what profile `who` did with a title; false if nothing.
fn put_marks(
    put: &mut impl FnMut(&[&str], Value),
    who: &str,
    title: &str,
    state: &ProfileTitleState,
) -> bool {
    let mut any = false;
    for (video, place) in &state.progress {
        put(&["seen", who, title, video], json!(place));
        any = true;
    }
    let marks = [
        ("watchlist", state.watchlist.then_some(Value::Bool(true))),
        ("favorite", state.favorite.then_some(Value::Bool(true))),
        ("follow", state.follow.then(|| json!(state.followed_at))),
        (
            "tracks",
            (!state.tracks.is_empty()).then(|| json!(state.tracks)),
        ),
        (
            "hidden",
            (state.continue_hidden_at > 0).then(|| json!(state.continue_hidden_at)),
        ),
    ];
    for (name, value) in marks {
        if let Some(value) = value {
            put(&["mark", who, title, name], value);
            any = true;
        }
    }
    any
}

fn apply_mark(state: &mut ProfileTitleState, name: &str, value: Option<&Value>) {
    match name {
        "watchlist" => state.watchlist = value.is_some(),
        "favorite" => state.favorite = value.is_some(),
        "follow" => {
            state.follow = value.is_some();
            state.followed_at = value.and_then(Value::as_u64).unwrap_or(0);
        }
        "tracks" => state.tracks = value.and_then(read::<TrackMemory>).unwrap_or_default(),
        "hidden" => state.continue_hidden_at = value.and_then(Value::as_u64).unwrap_or(0),
        _ => {}
    }
}

fn apply_addon(addons: &mut AddonStore, url: &str, value: Option<&Value>) {
    let at = addons.addons.iter().position(|a| a.manifest_url == url);
    match (at, value.and_then(read::<InstalledAddon>)) {
        (Some(at), Some(addon)) => addons.addons[at] = addon,
        (None, Some(addon)) => addons.addons.push(addon),
        (Some(at), None) if value.is_none() => {
            addons.addons.remove(at);
        }
        _ => {}
    }
}

fn apply_profile(library: &mut Library, id: &str, value: Option<&Value>) {
    let known = library.profiles.iter().position(|p| p.id == id);
    match (known, value) {
        (Some(at), Some(value)) => {
            if let Some(theirs) = read::<HouseholdProfile>(value) {
                let ours = &mut library.profiles[at];
                *ours = HouseholdProfile {
                    titles: std::mem::take(&mut ours.titles),
                    subtitle_style: ours.subtitle_style.take(),
                    ..theirs
                };
            }
        }
        (None, Some(value)) => library.profiles.extend(read::<HouseholdProfile>(value)),
        // Never from under whoever is using it.
        (Some(_), None) if id != library.active_profile => {
            library.delete_profile(id);
        }
        _ => {}
    }
}

/// A title without what one device keeps about it.
fn bare(title: &Title) -> Title {
    Title {
        id: title.id.clone(),
        kind: title.kind,
        name: title.name.clone(),
        imdb_id: title.imdb_id.clone(),
        metadata: title.metadata.clone(),
        added_at: title.added_at,
        ..Title::default()
    }
}

/// The id both devices know a title by: each may have found it elsewhere.
pub(crate) fn shared_id(title: &Title) -> &str {
    title
        .imdb_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .unwrap_or(&title.id)
}

fn event_key(event: &WatchEvent) -> String {
    let at = event.at.to_string();
    key(&["event", &event.profile, &event.title, &event.key, &at])
}

fn key(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

/// The name of a title itself, not of something it remembers.
fn is_title(key: &str) -> bool {
    key.strip_prefix("title")
        .and_then(|k| k.strip_prefix(SEP))
        .is_some_and(|k| !k.contains(SEP))
}

fn setting(key: &str) -> Option<&str> {
    key.strip_prefix("set")?.strip_prefix(SEP)
}

fn is_sign_in(key: &str) -> bool {
    setting(key).is_some_and(|name| SIGN_INS.contains(&name))
}

fn is_this_device(key: &str) -> bool {
    setting(key).is_some_and(|name| THIS_DEVICE.contains(&name))
}

fn rank(key: &str) -> u8 {
    if key.starts_with("who") {
        0
    } else {
        1 + u8::from(!is_title(key))
    }
}

fn read<T: DeserializeOwned>(value: &Value) -> Option<T> {
    T::deserialize(value).ok()
}

fn fields(of: &impl Serialize) -> Map<String, Value> {
    match serde_json::to_value(of) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

fn usual(setting: &str) -> Value {
    usual_of::<Settings>(setting)
}

fn usual_of<T: Default + Serialize>(name: &str) -> Value {
    fields(&T::default()).remove(name).unwrap_or(Value::Null)
}

/// Sets fields of `on` by name. One that this version can't read is left out,
/// and the others still count.
fn set_fields<T: Serialize + DeserializeOwned>(on: &mut T, new: Map<String, Value>) {
    for (name, value) in new {
        let mut all = fields(on);
        if value.is_null() {
            all.remove(&name);
        } else {
            all.insert(name, value);
        }
        if let Ok(read) = serde_json::from_value(Value::Object(all)) {
            *on = read;
        }
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;
    use crate::library::TitleKind;

    struct Device {
        library: Library,
        addons: AddonStore,
        ledger: Ledger,
    }

    impl Device {
        fn new(name: &str, sign_ins: bool) -> Self {
            let mut library = Library::default();
            library.ensure_default_profile();
            Self {
                library,
                addons: AddonStore::default(),
                ledger: Ledger::new(name.to_owned(), sign_ins),
            }
        }

        fn note(&mut self, now: u64) -> bool {
            self.ledger.note(&self.library, &self.addons, now, 1)
        }

        /// Takes what `other` has that is new; both have noted their own.
        fn take(&mut self, other: &Self) -> usize {
            let changes = other.ledger.since(0, self.ledger.sign_ins);
            self.ledger
                .take(changes, &mut self.library, &mut self.addons)
        }

        fn title(&mut self, id: &str) -> &mut Title {
            self.library.title_mut(id).expect("title")
        }
    }

    fn meet(a: &mut Device, b: &mut Device, now: u64) {
        a.note(now);
        b.note(now);
        a.take(b);
        b.take(a);
    }

    fn film(id: &str) -> Title {
        Title {
            id: id.to_owned(),
            kind: TitleKind::Movie,
            name: "Film".to_owned(),
            ..Title::default()
        }
    }

    fn addon(url: &str) -> InstalledAddon {
        let manifest = json!({ "id": url, "name": "A", "version": "1.0.0" });
        read(&json!({ "manifest_url": url, "manifest": manifest, "enabled": true, "allow_local": false }))
            .expect("addon")
    }

    #[test]
    fn a_new_phone_gets_everything_and_both_end_up_the_same() {
        let (mut pc, mut phone) = (Device::new("pc", false), Device::new("phone", false));
        pc.library.titles.push(film("tt1"));
        pc.title("tt1").watchlist = true;
        pc.title("tt1").speed = Some(1.5);
        let place = Progress {
            position_secs: 90.0,
            last_watched_at: 50,
            ..Progress::default()
        };
        pc.title("tt1").progress.insert("movie".to_owned(), place);
        pc.library.settings.subtitle_languages = "ne,en".to_owned();
        pc.library.settings.tmdb_api_key = "secret".to_owned();
        pc.library.settings.volume = 12.0;
        pc.library.iptv_favorites.push("news".to_owned());
        pc.addons.addons.push(addon("https://a.test/manifest.json"));
        phone.library.titles.push(film("tt2"));
        phone.title("tt2").favorite = true;

        meet(&mut pc, &mut phone, 100_000);

        assert_eq!(phone.title("tt1").progress["movie"].position_secs, 90.0);
        assert!(phone.title("tt1").watchlist && phone.title("tt1").speed == Some(1.5));
        assert!(pc.title("tt2").favorite);
        assert_eq!(phone.library.settings.subtitle_languages, "ne,en");
        assert_eq!(phone.addons, pc.addons);
        assert_eq!(phone.library.iptv_favorites, ["news"]);
        // Its own volume stays, and keys stay unless asked for.
        assert_ne!(phone.library.settings.volume, 12.0);
        assert_eq!(phone.library.settings.tmdb_api_key, "");
        assert_eq!(
            records(&pc.library, &pc.addons, false),
            records(&phone.library, &phone.addons, false)
        );
        // Nothing is left to say, and what was taken is no change of its own.
        assert!(!pc.note(200_000) && !phone.note(200_000));
        assert_eq!((pc.take(&phone), phone.take(&pc)), (0, 0));
    }

    #[test]
    fn the_latest_change_wins_and_removals_travel() {
        let (mut pc, mut phone) = (Device::new("pc", false), Device::new("phone", false));
        pc.library.titles.push(film("tt1"));
        pc.title("tt1").watchlist = true;
        pc.addons.addons.push(addon("https://a.test/manifest.json"));
        meet(&mut pc, &mut phone, 1_000);

        // Apart: each changes something, and both the same setting.
        phone.title("tt1").watchlist = false;
        phone.addons.addons.clear();
        phone.library.settings.subtitle_languages = "ne".to_owned();
        phone.note(2_000);
        pc.library.settings.subtitle_languages = "fr".to_owned();
        pc.library.settings.autoplay_next = !pc.library.settings.autoplay_next;
        let autoplay = pc.library.settings.autoplay_next;
        pc.note(3_000);
        meet(&mut pc, &mut phone, 4_000);

        assert!(!pc.title("tt1").watchlist && pc.addons.addons.is_empty());
        assert_eq!(phone.library.settings.subtitle_languages, "fr");
        assert_eq!(phone.library.settings.autoplay_next, autoplay);

        // Back to the usual value is a change too.
        pc.library.settings = Settings::default();
        meet(&mut pc, &mut phone, 5_000);
        assert_eq!(phone.library.settings, Settings::default());
    }

    #[test]
    fn keys_go_along_only_when_both_said_so() {
        for (ours, theirs) in [(true, true), (true, false), (false, true)] {
            let (mut pc, mut phone) = (Device::new("pc", ours), Device::new("phone", theirs));
            pc.library.settings.tmdb_api_key = "secret".to_owned();
            phone.library.settings.subdl_api_key = "mine".to_owned();
            meet(&mut pc, &mut phone, 1_000);
            let both = ours && theirs;
            assert_eq!(phone.library.settings.tmdb_api_key == "secret", both);
            assert_eq!(pc.library.settings.subdl_api_key == "mine", both);
            assert_eq!(pc.library.settings.tmdb_api_key, "secret");
        }
    }

    #[test]
    fn each_profile_keeps_its_own() {
        let (mut pc, mut phone) = (Device::new("pc", false), Device::new("phone", false));
        pc.library.profiles.push(HouseholdProfile {
            id: "mom".to_owned(),
            name: "Mom".to_owned(),
            ..HouseholdProfile::default()
        });
        pc.library.titles.push(film("tt1"));
        assert!(pc.library.set_saved_watchlist("mom", "tt1", true));
        meet(&mut pc, &mut phone, 1_000);
        assert!(phone.library.watchlist_of("mom").contains("tt1"));
        assert!(!phone.title("tt1").watchlist);

        // The phone is Mom's: what is active there is hers.
        assert!(phone.library.switch_profile("mom"));
        assert!(!phone.note(1_500), "using another profile changes nothing");
        phone.title("tt1").favorite = true;
        // Deleted on the computer, but in use on the phone.
        assert!(pc.library.delete_profile("mom"));
        meet(&mut pc, &mut phone, 2_000);
        assert_eq!(phone.library.active_profile, "mom");
        assert!(!pc.title("tt1").favorite);
    }

    #[test]
    fn a_title_found_elsewhere_is_the_same_title() {
        let (mut pc, mut phone) = (Device::new("pc", false), Device::new("phone", false));
        pc.library.titles.push(Title {
            imdb_id: Some("tt1".to_owned()),
            watchlist: true,
            ..film("tmdb:movie:7")
        });
        phone.library.titles.push(film("tt1"));
        meet(&mut pc, &mut phone, 1_000);
        assert_eq!(phone.library.titles.len(), 1);
        assert!(phone.title("tt1").watchlist);
    }

    #[test]
    fn only_what_is_new_is_sent() {
        let mut pc = Device::new("pc", false);
        pc.library.titles.push(film("tt1"));
        pc.title("tt1").watchlist = true;
        pc.note(1_000);
        let had = pc.ledger.seq();
        pc.title("tt1").favorite = true;
        // A clock set back doesn't make a change older than the last one.
        pc.note(10);
        let new = pc.ledger.since(had, false);
        assert_eq!(new.len(), 1);
        assert!(new[0].key.ends_with("favorite") && new[0].at > 1);
    }

    #[test]
    fn every_listed_setting_exists() {
        let mut all = fields(&Settings::default());
        // Left out of the file while empty.
        for name in [
            "vpn_interface",
            "socks5_proxy",
            "download_schedule",
            "output_delays",
            "subdl_api_key",
            "mdblist_api_key",
            "debrid_accounts",
            "trakt",
            "simkl",
            "anilist",
            "mal",
            "servers",
            "webdav_shares",
        ] {
            all.entry(name).or_insert(Value::Null);
        }
        for name in THIS_DEVICE.iter().chain(&SIGN_INS).copied() {
            assert!(all.contains_key(name), "{name}");
        }
    }
}
