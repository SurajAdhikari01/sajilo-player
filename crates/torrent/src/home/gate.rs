//! Which devices may join.
//!
//! With "Ask before new devices join" on, a device the computer hasn't seen
//! must knock: the computer shows it with Allow and Deny. Devices that were
//! allowed, signed in before, or scanned the code on the computer's screen
//! (only someone in the room can) come straight in. With it off, anyone on the
//! Wi-Fi may. A device turned away is blocked, whichever way that's set, and
//! never asks again until it's unblocked in Settings (or scans the code).
//!
//! A device is known by a long random cookie it gets on its first visit.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// The cookie that names a device, across sign-ins.
pub const DEVICE_COOKIE: &str = "sajilo_device";

/// A device cookie lasts this long.
pub const DEVICE_FOR: u64 = 400 * 24 * 60 * 60;

/// A knock nobody answered is dropped after this long.
pub const KNOCK_FOR: u64 = 10 * 60;

/// A device allowed to join.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allowed {
    /// What it is ("iPhone"), from its browser.
    pub device: String,
    /// Its address when it was allowed.
    pub address: String,
    /// When (Unix seconds).
    pub at: u64,
}

/// A device asking to join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Knock {
    /// Short id the computer answers it by.
    pub id: String,
    /// What it is ("iPhone").
    pub device: String,
    /// Its address.
    pub address: String,
    /// When it asked (Unix seconds).
    pub at: u64,
}

/// A device the computer knows: allowed or blocked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// Short id to change it by.
    pub id: String,
    /// What it is, where and when.
    pub device: Allowed,
    /// Turned away.
    pub blocked: bool,
}

/// What to do with a known device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Verdict {
    /// Let it in.
    Allow,
    /// Turn it away for good.
    Block,
    /// Forget it: it must ask again.
    Forget,
}

/// Where a device stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// It may sign in.
    Open,
    /// It must ask first.
    Ask,
    /// It asked; the computer hasn't answered.
    Waiting,
    /// The computer blocked it.
    Denied,
}

impl Door {
    /// The name the web app knows it by.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Ask => "ask",
            Self::Waiting => "waiting",
            Self::Denied => "denied",
        }
    }
}

/// Allowed devices (kept between runs) and knocks (not kept).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Gate {
    /// By device cookie.
    allowed: HashMap<String, Allowed>,
    /// Turned away, by device cookie.
    blocked: HashMap<String, Allowed>,
    /// By device cookie.
    #[serde(skip)]
    knocks: HashMap<String, Knock>,
}

impl Gate {
    /// Where the device with cookie `device` stands, when new devices must
    /// ask (`ask`).
    #[must_use]
    pub fn door(&self, device: Option<&str>, ask: bool, now: u64) -> Door {
        if device.is_some_and(|d| self.blocked.contains_key(d)) {
            return Door::Denied;
        }
        if !ask {
            return Door::Open;
        }
        let Some(device) = device else {
            return Door::Ask;
        };
        if self.allowed.contains_key(device) {
            return Door::Open;
        }
        match self.knocks.get(device) {
            Some(k) if now.saturating_sub(k.at) < KNOCK_FOR => Door::Waiting,
            _ => Door::Ask,
        }
    }

    /// Whether `device` was blocked.
    #[must_use]
    pub fn is_blocked(&self, device: &str) -> bool {
        self.blocked.contains_key(device)
    }

    /// Whether `device` was allowed.
    #[must_use]
    pub fn is_allowed(&self, device: &str) -> bool {
        self.allowed.contains_key(device)
    }

    /// Allows `device`, unblocking it. Returns whether that changed anything.
    pub fn allow(&mut self, device: &str, what: &str, address: &str, now: u64) -> bool {
        self.knocks.remove(device);
        self.blocked.remove(device);
        if self.allowed.contains_key(device) {
            return false;
        }
        self.allowed.insert(
            device.to_owned(),
            Allowed {
                device: what.to_owned(),
                address: address.to_owned(),
                at: now,
            },
        );
        true
    }

    /// `device` asks to join. Returns whether this is news for the computer
    /// (a new knock, not a repeat or one already refused).
    pub fn knock(&mut self, device: &str, what: &str, address: &str, now: u64) -> bool {
        if self.allowed.contains_key(device) || self.blocked.contains_key(device) {
            return false;
        }
        if let Some(k) = self.knocks.get(device)
            && now.saturating_sub(k.at) < KNOCK_FOR
        {
            return false;
        }
        self.knocks.insert(
            device.to_owned(),
            Knock {
                id: super::sessions::short_id(device),
                device: what.to_owned(),
                address: address.to_owned(),
                at: now,
            },
        );
        true
    }

    /// The computer answered the knock with id `id`: allowed, or blocked.
    /// Returns whether there was one waiting.
    pub fn answer(&mut self, id: &str, allow: bool, now: u64) -> bool {
        let Some((device, knock)) = self
            .knocks
            .iter()
            .find(|(_, k)| k.id == id)
            .map(|(d, k)| (d.clone(), k.clone()))
        else {
            return false;
        };
        if allow {
            self.allow(&device, &knock.device, &knock.address, now);
        } else {
            self.knocks.remove(&device);
            self.blocked.insert(
                device,
                Allowed {
                    device: knock.device,
                    address: knock.address,
                    at: now,
                },
            );
        }
        true
    }

    /// Every allowed and blocked device, newest first.
    #[must_use]
    pub fn known(&self) -> Vec<Known> {
        let allowed = self.allowed.iter().map(|(d, a)| (d, a, false));
        let blocked = self.blocked.iter().map(|(d, a)| (d, a, true));
        let mut known: Vec<Known> = allowed
            .chain(blocked)
            .map(|(d, a, blocked)| Known {
                id: super::sessions::short_id(d),
                device: a.clone(),
                blocked,
            })
            .collect();
        known.sort_by(|a, b| b.device.at.cmp(&a.device.at).then(a.id.cmp(&b.id)));
        known
    }

    /// Allows, blocks or forgets the known device with id `id`. Returns
    /// whether there was one.
    pub fn judge(&mut self, id: &str, verdict: Verdict, now: u64) -> bool {
        let found = self
            .allowed
            .iter()
            .chain(self.blocked.iter())
            .find(|(d, _)| super::sessions::short_id(d) == id)
            .map(|(d, a)| (d.clone(), a.clone()));
        let Some((device, mut what)) = found else {
            return false;
        };
        self.allowed.remove(&device);
        self.blocked.remove(&device);
        what.at = now;
        match verdict {
            Verdict::Allow => {
                self.allowed.insert(device, what);
            }
            Verdict::Block => {
                self.blocked.insert(device, what);
            }
            Verdict::Forget => {}
        }
        true
    }

    /// Knocks still waiting for an answer, oldest first.
    #[must_use]
    pub fn waiting(&self, now: u64) -> Vec<Knock> {
        let mut waiting: Vec<Knock> = self
            .knocks
            .values()
            .filter(|k| now.saturating_sub(k.at) < KNOCK_FOR)
            .cloned()
            .collect();
        waiting.sort_by_key(|k| k.at);
        waiting
    }

    /// Drops knocks too old to matter. Returns whether any waiting one went.
    pub fn prune(&mut self, now: u64) -> bool {
        let before = self.knocks.len();
        self.knocks
            .retain(|_, k| now.saturating_sub(k.at) < KNOCK_FOR);
        before != self.knocks.len()
    }

    /// Forgets every allowed device: each must ask again.
    pub fn forget_all(&mut self) {
        self.allowed.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anyone_comes_in_when_nobody_asks() {
        let gate = Gate::default();
        assert_eq!(gate.door(None, false, 0), Door::Open);
        assert_eq!(gate.door(Some("d"), false, 0), Door::Open);
        assert_eq!(gate.door(None, true, 0), Door::Ask);
        assert_eq!(gate.door(Some("d"), true, 0), Door::Ask);
    }

    #[test]
    fn a_knock_waits_for_the_computer() {
        let mut gate = Gate::default();
        assert!(gate.knock("d", "iPhone", "10.0.0.5", 100));
        assert!(
            !gate.knock("d", "iPhone", "10.0.0.5", 101),
            "a repeat is no news"
        );
        assert_eq!(gate.door(Some("d"), true, 102), Door::Waiting);
        let waiting = gate.waiting(102);
        assert_eq!(waiting.len(), 1);
        assert!(gate.answer(&waiting[0].id, true, 103));
        assert_eq!(gate.door(Some("d"), true, 104), Door::Open);
        assert_eq!(gate.waiting(104).len(), 0);
        assert_eq!(gate.known().len(), 1);
    }

    #[test]
    fn a_refused_device_stays_blocked_until_unblocked() {
        let mut gate = Gate::default();
        gate.knock("d", "Android phone", "10.0.0.6", 100);
        let id = gate.waiting(100)[0].id.clone();
        assert!(gate.answer(&id, false, 110));
        assert_eq!(gate.door(Some("d"), true, 120), Door::Denied);
        assert_eq!(
            gate.door(Some("d"), false, 120),
            Door::Denied,
            "even when anyone may join"
        );
        assert!(
            !gate.knock("d", "Android phone", "10.0.0.6", 130),
            "it never asks again"
        );
        assert_eq!(gate.waiting(130).len(), 0);
        assert_eq!(
            gate.door(Some("d"), true, 110 + KNOCK_FOR * 10),
            Door::Denied
        );
        let known = gate.known();
        assert_eq!(known.len(), 1);
        assert!(known[0].blocked);
        assert!(gate.judge(&known[0].id, Verdict::Allow, 200));
        assert_eq!(gate.door(Some("d"), true, 201), Door::Open);
        assert!(gate.judge(&known[0].id, Verdict::Forget, 202));
        assert_eq!(gate.door(Some("d"), true, 203), Door::Ask);
        assert!(!gate.judge(&known[0].id, Verdict::Block, 204), "forgotten");
    }

    #[test]
    fn scanning_the_code_unblocks() {
        let mut gate = Gate::default();
        gate.knock("d", "iPhone", "10.0.0.6", 1);
        let id = gate.waiting(1)[0].id.clone();
        gate.answer(&id, false, 2);
        gate.allow("d", "iPhone", "10.0.0.6", 3);
        assert_eq!(gate.door(Some("d"), true, 4), Door::Open);
        assert!(!gate.is_blocked("d"));
    }

    #[test]
    fn unanswered_knocks_expire() {
        let mut gate = Gate::default();
        gate.knock("d", "iPad", "10.0.0.7", 100);
        assert!(gate.prune(100 + KNOCK_FOR));
        assert_eq!(gate.waiting(100 + KNOCK_FOR).len(), 0);
        assert!(!gate.prune(100 + KNOCK_FOR));
    }

    #[test]
    fn forgetting_makes_devices_ask_again() {
        let mut gate = Gate::default();
        gate.allow("d", "Mac", "10.0.0.8", 1);
        assert!(gate.is_allowed("d"));
        gate.forget_all();
        assert_eq!(gate.door(Some("d"), true, 2), Door::Ask);
    }
}
