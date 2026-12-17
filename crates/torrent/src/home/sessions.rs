//! Signed-in devices: who each one is, what it is, and what it's doing, plus
//! the lockout that slows down guessing a PIN.
//!
//! Every time is in Unix seconds and passed in, so all of this is testable.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::Who;

/// A device that hasn't been heard from for this long is no longer connected
/// (pages check in every 15 s, players every 5 s).
pub const CONNECTED_FOR: u64 = 45;

/// A device that hasn't been back for this long has to sign in again.
pub const FORGOTTEN_AFTER: u64 = 60 * 60 * 24 * 90;

/// Wrong PINs allowed before a profile is locked for a while.
pub const PIN_TRIES: u32 = 5;

/// How long a profile stays locked after too many wrong PINs.
pub const LOCKED_FOR: u64 = 60;

/// What a device is doing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    /// Looking through the library.
    #[default]
    Browsing,
    /// Playing a video.
    Watching(Watching),
}

/// The video a device is playing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Watching {
    /// The video's key (`media::item_key`).
    pub key: String,
    /// "Title · S01E02" as the viewer sees it.
    pub label: String,
    /// Where it is, in seconds.
    pub position_secs: f64,
    /// The video's length, in seconds.
    pub duration_secs: f64,
    /// Paused rather than playing.
    pub paused: bool,
}

/// A signed-in device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// The secret in the device's cookie.
    pub token: String,
    /// A short id the computer shows and signs out by; never a secret.
    pub id: String,
    /// Who signed in.
    pub who: Who,
    /// "iPhone", "Android phone", "Mac"… from its browser.
    pub device: String,
    /// The address it last came from.
    pub address: String,
    /// When it signed in.
    pub signed_in_at: u64,
    /// When it was last heard from.
    pub last_seen: u64,
    /// What it's doing.
    #[serde(skip)]
    pub activity: Activity,
    /// A guest's place in each video (by key), kept only for this session.
    #[serde(skip)]
    pub guest_progress: HashMap<String, (f64, f64, u64)>,
}

impl Session {
    /// Heard from recently enough to count as connected at `now`.
    #[must_use]
    pub const fn connected(&self, now: u64) -> bool {
        now.saturating_sub(self.last_seen) < CONNECTED_FOR
    }

    /// Playing (not paused) and connected at `now`.
    #[must_use]
    pub const fn playing(&self, now: u64) -> bool {
        matches!(&self.activity, Activity::Watching(w) if !w.paused) && self.connected(now)
    }
}

/// Every signed-in device, by token.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sessions {
    /// By cookie token.
    pub by_token: HashMap<String, Session>,
}

impl Sessions {
    /// Signs a device in as `who` and returns its session.
    pub fn sign_in(
        &mut self,
        token: String,
        who: Who,
        user_agent: &str,
        address: &str,
        now: u64,
    ) -> &Session {
        let id = short_id(&token);
        let session = Session {
            token: token.clone(),
            id,
            who,
            device: device_name(user_agent),
            address: address.to_owned(),
            signed_in_at: now,
            last_seen: now,
            activity: Activity::Browsing,
            guest_progress: HashMap::new(),
        };
        self.by_token.entry(token).insert_entry(session).into_mut()
    }

    /// The session holding `token`, marked as seen now from `address`.
    pub fn touch(&mut self, token: &str, address: &str, now: u64) -> Option<&mut Session> {
        let session = self.by_token.get_mut(token)?;
        session.last_seen = now;
        if session.address != address {
            address.clone_into(&mut session.address);
        }
        Some(session)
    }

    /// Signs out the device with short id `id`. True when there was one.
    pub fn sign_out_id(&mut self, id: &str) -> bool {
        let before = self.by_token.len();
        self.by_token.retain(|_, s| s.id != id);
        self.by_token.len() != before
    }

    /// Forgets devices gone for [`FORGOTTEN_AFTER`] and those whose profile
    /// may no longer sign in. True when any went.
    pub fn prune(&mut self, still_allowed: impl Fn(&Who) -> bool, now: u64) -> bool {
        let before = self.by_token.len();
        self.by_token.retain(|_, s| {
            now.saturating_sub(s.last_seen) < FORGOTTEN_AFTER && still_allowed(&s.who)
        });
        self.by_token.len() != before
    }

    /// Sessions in the order the computer lists them: connected first, then
    /// most recently seen.
    #[must_use]
    pub fn listed(&self, now: u64) -> Vec<&Session> {
        let mut list: Vec<&Session> = self.by_token.values().collect();
        list.sort_by(|a, b| {
            b.connected(now)
                .cmp(&a.connected(now))
                .then(b.last_seen.cmp(&a.last_seen))
                .then(a.id.cmp(&b.id))
        });
        list
    }
}

/// A short public id derived from a session token (the first 8 hex digits of
/// its FNV-1a hash), so the token itself never leaves the server.
#[must_use]
pub fn short_id(token: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in token.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:08x}", hash >> 32)
}

/// A friendly name for the device behind `user_agent`.
#[must_use]
pub fn device_name(user_agent: &str) -> String {
    let ua = user_agent.to_ascii_lowercase();
    let name = if ua.contains("iphone") {
        "iPhone"
    } else if ua.contains("ipad") {
        "iPad"
    } else if ua.contains("smart-tv")
        || ua.contains("smarttv")
        || ua.contains("tizen")
        || ua.contains("webos")
        || ua.contains("bravia")
        || ua.contains("android tv")
        || ua.contains("googletv")
        || ua.contains("; aft")
    {
        "TV"
    } else if ua.contains("android") {
        if ua.contains("mobile") {
            "Android phone"
        } else {
            "Android tablet"
        }
    } else if ua.contains("macintosh") || ua.contains("mac os x") {
        // iPads ask for desktop sites as a Mac, but have a touch screen; the
        // page can't tell the server that, so it stays "Mac".
        "Mac"
    } else if ua.contains("windows") {
        "Windows PC"
    } else if ua.contains("cros") {
        "Chromebook"
    } else if ua.contains("linux") {
        "Linux computer"
    } else {
        "Browser"
    };
    name.to_owned()
}

/// Wrong-PIN counts per profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lockout {
    /// Profile id → (wrong tries in a row, time of the last).
    failures: HashMap<String, (u32, u64)>,
}

impl Lockout {
    /// Seconds until `profile` may be tried again, or `None` when it may now.
    #[must_use]
    pub fn wait(&self, profile: &str, now: u64) -> Option<u64> {
        let &(tries, last) = self.failures.get(profile)?;
        let until = last + LOCKED_FOR;
        (tries >= PIN_TRIES && now < until).then(|| until - now)
    }

    /// Records a wrong PIN for `profile`.
    pub fn failed(&mut self, profile: &str, now: u64) {
        let entry = self.failures.entry(profile.to_owned()).or_insert((0, now));
        if entry.0 >= PIN_TRIES && now >= entry.1 + LOCKED_FOR {
            // The lock ran out: the next round of tries starts afresh.
            entry.0 = 0;
        }
        entry.0 += 1;
        entry.1 = now;
    }

    /// Forgets the wrong tries for `profile` after a right PIN.
    pub fn succeeded(&mut self, profile: &str) {
        self.failures.remove(profile);
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    #[test]
    fn devices_are_named_from_their_browser() {
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15";
        let pixel = "Mozilla/5.0 (Linux; Android 15; Pixel 8) AppleWebKit/537.36 Chrome/131 Mobile Safari/537.36";
        let tab =
            "Mozilla/5.0 (Linux; Android 14; SM-X710) AppleWebKit/537.36 Chrome/131 Safari/537.36";
        let tv = "Mozilla/5.0 (SMART-TV; LINUX; Tizen 8.0) AppleWebKit/537.36";
        assert_eq!(device_name(iphone), "iPhone");
        assert_eq!(device_name(pixel), "Android phone");
        assert_eq!(device_name(tab), "Android tablet");
        assert_eq!(device_name(tv), "TV");
        assert_eq!(
            device_name("Mozilla/5.0 (Windows NT 10.0; Win64; x64)"),
            "Windows PC"
        );
        assert_eq!(device_name(""), "Browser");
    }

    #[test]
    fn sessions_track_and_list_devices() {
        let mut sessions = Sessions::default();
        let id = sessions
            .sign_in("t1".into(), Who::Guest, "iPhone", "10.0.0.5", 100)
            .id
            .clone();
        sessions.sign_in("t2".into(), Who::Profile("mom".into()), "", "10.0.0.6", 50);
        assert_eq!(id, short_id("t1"));
        assert_ne!(id, "t1");
        let now = 120;
        let listed = sessions.listed(now);
        assert_eq!(listed[0].token, "t1");
        assert!(!listed[1].connected(now));
        assert!(sessions.touch("t2", "10.0.0.9", now).is_some());
        assert_eq!(sessions.by_token["t2"].address, "10.0.0.9");
        assert!(sessions.touch("nope", "x", now).is_none());
        assert!(sessions.sign_out_id(&id));
        assert!(!sessions.sign_out_id(&id));
    }

    #[test]
    fn playing_needs_a_recent_unpaused_report() {
        let mut sessions = Sessions::default();
        sessions.sign_in("t".into(), Who::Guest, "", "", 0);
        let session = sessions.touch("t", "", 10).expect("session");
        session.activity = Activity::Watching(Watching {
            paused: false,
            ..Watching::default()
        });
        let session = &sessions.by_token["t"];
        assert!(session.playing(20));
        assert!(!session.playing(10 + CONNECTED_FOR));
    }

    #[test]
    fn pruning_forgets_old_and_disallowed_devices() {
        let mut sessions = Sessions::default();
        sessions.sign_in("old".into(), Who::Guest, "", "", 0);
        sessions.sign_in(
            "mom".into(),
            Who::Profile("mom".into()),
            "",
            "",
            FORGOTTEN_AFTER,
        );
        sessions.sign_in(
            "kid".into(),
            Who::Profile("kid".into()),
            "",
            "",
            FORGOTTEN_AFTER,
        );
        let changed = sessions.prune(
            |who| *who != Who::Profile("kid".into()),
            FORGOTTEN_AFTER + 1,
        );
        assert!(changed);
        assert_eq!(sessions.by_token.len(), 1);
        assert!(sessions.by_token.contains_key("mom"));
    }

    #[test]
    fn too_many_wrong_pins_lock_a_profile_for_a_while() {
        let mut lock = Lockout::default();
        for i in 0..PIN_TRIES {
            assert_eq!(lock.wait("kid", 100), None);
            lock.failed("kid", 100 + u64::from(i));
        }
        let last = 100 + u64::from(PIN_TRIES - 1);
        assert_eq!(lock.wait("kid", last), Some(LOCKED_FOR));
        assert_eq!(lock.wait("mom", last), None);
        assert_eq!(lock.wait("kid", last + LOCKED_FOR), None);
        lock.failed("kid", last + LOCKED_FOR);
        assert_eq!(lock.wait("kid", last + LOCKED_FOR), None);
        lock.succeeded("kid");
        assert_eq!(lock.wait("kid", last + LOCKED_FOR), None);
    }
}
