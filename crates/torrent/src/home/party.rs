//! Watch together: devices on the Wi-Fi playing the same video in step.
//!
//! Each device plays its own copy; the server keeps one clock for the group
//! (where the video was, playing or paused, and when that was said), and
//! every device checks it every second or two and catches up when it drifts.
//! Anyone in the group may pause, play or seek, for everyone.

use std::collections::HashMap;

use serde::Serialize;

/// A member not heard from for this long (ms) has left.
pub const GONE_AFTER_MS: u64 = 20_000;

/// The session the computer hosts groups as, from the Watch together page.
pub const COMPUTER: &str = "computer";

/// Groups at most, so a stuck page can't make endless ones.
pub const MAX_PARTIES: usize = 16;

/// Someone in a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    /// Their name.
    pub name: String,
    /// Their device ("iPhone").
    pub device: String,
    /// Last heard from (ms).
    #[serde(skip)]
    pub seen_ms: u64,
    /// Joined (ms).
    #[serde(skip)]
    pub joined_ms: u64,
}

/// A group watching one video.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Party {
    /// Code to join it by.
    pub id: String,
    /// The video's item key.
    pub key: String,
    /// The video's title id, for who may see it.
    pub title_id: String,
    /// "Show · S1E2".
    pub label: String,
    /// Who started it.
    pub host: String,
    /// The starting device's session id: it may change how the group syncs.
    #[serde(skip)]
    pub host_session: String,
    /// Everyone pauses, plays and seeks together, held tight (on), or the
    /// host leads and others may pause just for themselves (off).
    pub together: bool,
    /// Where the video was when last set, in seconds.
    pub position_secs: f64,
    /// Paused when last set.
    pub paused: bool,
    /// When it was last set (ms).
    pub at_ms: u64,
    /// Goes up with every change, so a device knows it missed one.
    pub version: u64,
    /// By session id.
    pub members: HashMap<String, Member>,
}

impl Party {
    /// The host left: the member who joined first leads now.
    fn hand_over(&mut self) {
        let next = self
            .members
            .iter()
            .min_by(|a, b| a.1.joined_ms.cmp(&b.1.joined_ms).then(a.0.cmp(b.0)));
        if let Some((session, member)) = next {
            self.host_session = session.clone();
            self.host = member.name.clone();
            self.version += 1;
        }
    }

    /// Where the video should be at `now_ms`.
    #[must_use]
    pub fn expected_secs(&self, now_ms: u64) -> f64 {
        if self.paused {
            self.position_secs
        } else {
            #[expect(
                clippy::cast_precision_loss,
                reason = "milliseconds since the last change are small"
            )]
            let gone = now_ms.saturating_sub(self.at_ms) as f64 / 1000.0;
            self.position_secs + gone
        }
    }
}

/// How a group asks for a video to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Play {
    /// Where, in seconds.
    pub position_secs: f64,
    /// Paused.
    pub paused: bool,
}

/// Every group.
#[derive(Debug, Default)]
pub struct Parties {
    by_id: HashMap<String, Party>,
}

/// What starting a group needs.
#[derive(Debug, Clone)]
pub struct Start {
    /// The starting device's session id.
    pub session: String,
    /// Its name and device.
    pub member: Member,
    /// The video.
    pub key: String,
    /// Its title id.
    pub title_id: String,
    /// "Show · S1E2".
    pub label: String,
    /// Where it is.
    pub play: Play,
    /// Everyone pauses together.
    pub together: bool,
}

impl Parties {
    /// Starts a group with `start`'s device in it, leaving any other group
    /// it was in. Returns its code.
    pub fn start(&mut self, start: Start, now_ms: u64) -> Option<String> {
        self.leave_all(&start.session);
        self.prune(now_ms);
        if self.by_id.len() >= MAX_PARTIES {
            return None;
        }
        let id = loop {
            let id = code();
            if !self.by_id.contains_key(&id) {
                break id;
            }
        };
        let mut member = start.member;
        member.seen_ms = now_ms;
        member.joined_ms = now_ms;
        self.by_id.insert(
            id.clone(),
            Party {
                id: id.clone(),
                key: start.key,
                title_id: start.title_id,
                label: start.label,
                host: member.name.clone(),
                host_session: start.session.clone(),
                together: start.together,
                position_secs: start.play.position_secs,
                paused: start.play.paused,
                at_ms: now_ms,
                version: 1,
                members: HashMap::from([(start.session, member)]),
            },
        );
        Some(id)
    }

    /// Adds the device to group `id`, leaving any other.
    pub fn join(
        &mut self,
        id: &str,
        session: &str,
        mut member: Member,
        now_ms: u64,
    ) -> Option<&Party> {
        if !self.by_id.contains_key(id) {
            return None;
        }
        for (other_id, party) in &mut self.by_id {
            if other_id != id {
                party.members.remove(session);
            }
        }
        member.seen_ms = now_ms;
        let party = self.by_id.get_mut(id)?;
        member.joined_ms = party
            .members
            .get(session)
            .map_or(now_ms, |old| old.joined_ms);
        party.members.insert(session.to_owned(), member);
        self.by_id.retain(|_, p| !p.members.is_empty());
        self.by_id.get(id)
    }

    /// The device in group `id` checks in.
    pub fn seen(&mut self, id: &str, session: &str, now_ms: u64) -> Option<&Party> {
        let party = self.by_id.get_mut(id)?;
        party.members.get_mut(session)?.seen_ms = now_ms;
        Some(party)
    }

    /// A device in group `id` paused, played or seeked.
    pub fn set(&mut self, id: &str, session: &str, play: Play, now_ms: u64) -> Option<&Party> {
        if !play.position_secs.is_finite() || play.position_secs < 0.0 {
            return None;
        }
        let party = self.by_id.get_mut(id)?;
        party.members.get_mut(session)?.seen_ms = now_ms;
        if !party.together && party.host_session != session {
            // The host leads: someone else's pause is just theirs.
            return Some(party);
        }
        party.position_secs = play.position_secs;
        party.paused = play.paused;
        party.at_ms = now_ms;
        party.version += 1;
        Some(party)
    }

    /// The host turns "everyone pauses together" on or off.
    pub fn set_together(
        &mut self,
        id: &str,
        session: &str,
        on: bool,
        now_ms: u64,
    ) -> Option<&Party> {
        let party = self.by_id.get_mut(id)?;
        if party.host_session != session {
            return None;
        }
        party.members.get_mut(session)?.seen_ms = now_ms;
        party.together = on;
        party.version += 1;
        Some(party)
    }

    /// The device leaves group `id`; an empty group ends. If the host
    /// leaves, the longest-standing member takes over.
    pub fn leave(&mut self, id: &str, session: &str) {
        if let Some(party) = self.by_id.get_mut(id) {
            party.members.remove(session);
            if party.members.is_empty() {
                self.by_id.remove(id);
            } else if party.host_session == session {
                party.hand_over();
            }
        }
    }

    /// The device leaves every group.
    pub fn leave_all(&mut self, session: &str) {
        for party in self.by_id.values_mut() {
            if party.members.remove(session).is_some() && party.host_session == session {
                party.hand_over();
            }
        }
        self.by_id.retain(|_, p| !p.members.is_empty());
    }

    /// Drops members not heard from, and groups left empty.
    pub fn prune(&mut self, now_ms: u64) {
        for party in self.by_id.values_mut() {
            party
                .members
                .retain(|_, m| now_ms.saturating_sub(m.seen_ms) < GONE_AFTER_MS);
            if !party.members.contains_key(&party.host_session) {
                party.hand_over();
            }
        }
        self.by_id.retain(|_, p| !p.members.is_empty());
    }

    /// Every group, newest first.
    #[must_use]
    pub fn all(&self) -> Vec<&Party> {
        let mut all: Vec<&Party> = self.by_id.values().collect();
        all.sort_by_key(|p| std::cmp::Reverse(p.at_ms));
        all
    }

    /// Group `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Party> {
        self.by_id.get(id)
    }

    /// Ends group `id` for everyone.
    pub fn end(&mut self, id: &str) {
        self.by_id.remove(id);
    }

    /// The computer is still there: keeps the groups it hosts open.
    pub fn computer_seen(&mut self, now_ms: u64) {
        for party in self.by_id.values_mut() {
            if let Some(member) = party.members.get_mut(COMPUTER) {
                member.seen_ms = now_ms;
            }
        }
    }
}

/// What the computer offers to watch together: one video per title, the
/// one to watch next (the first not finished), titles watched most recently
/// first. `items` come grouped by title, in episode order.
#[must_use]
#[expect(clippy::implicit_hasher, reason = "called with the server's own map")]
pub fn picks<'a>(
    items: &'a [super::media::MediaItem],
    progress: &HashMap<String, super::media::ItemProgress>,
) -> Vec<&'a super::media::MediaItem> {
    let finished = |p: &super::media::ItemProgress| {
        p.watched || (p.duration_secs > 0.0 && p.position_secs >= p.duration_secs * 0.92)
    };
    let mut order: Vec<&str> = Vec::new();
    let mut by_title: HashMap<&str, Vec<&super::media::MediaItem>> = HashMap::new();
    for item in items {
        let list = by_title.entry(item.title_id.as_str()).or_default();
        if list.is_empty() {
            order.push(item.title_id.as_str());
        }
        list.push(item);
    }
    let mut picks: Vec<(u64, &super::media::MediaItem)> = order
        .into_iter()
        .filter_map(|id| {
            let list = by_title.get(id)?;
            let newest = list
                .iter()
                .filter_map(|i| progress.get(&i.key).map(|p| p.last_watched_at))
                .max()
                .unwrap_or(0);
            // After the last one watched, the next not finished.
            let from = list
                .iter()
                .enumerate()
                .filter(|(_, i)| {
                    progress
                        .get(&i.key)
                        .is_some_and(|p| p.last_watched_at == newest && newest > 0)
                })
                .map(|(n, _)| n)
                .next()
                .unwrap_or(0);
            let next = list[from..]
                .iter()
                .find(|i| !progress.get(&i.key).is_some_and(finished))
                .or_else(|| list.first())?;
            Some((newest, *next))
        })
        .collect();
    picks.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.title.cmp(&b.1.title)));
    picks.into_iter().map(|(_, item)| item).collect()
}

/// A short code to join by: four digits are easy to say across a room.
fn code() -> String {
    let mut bytes = [0_u8; 2];
    if getrandom::fill(&mut bytes).is_err() {
        bytes = [0x12, 0x34];
    }
    format!("{:04}", u16::from_le_bytes(bytes) % 10_000)
}

/// Milliseconds since the Unix epoch.
#[must_use]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    fn member(name: &str) -> Member {
        Member {
            name: name.to_owned(),
            device: "iPhone".to_owned(),
            seen_ms: 0,
            joined_ms: 0,
        }
    }

    fn start(parties: &mut Parties, session: &str, now: u64) -> String {
        parties
            .start(
                Start {
                    session: session.to_owned(),
                    member: member(session),
                    key: "k".to_owned(),
                    title_id: "tt1".to_owned(),
                    label: "Show".to_owned(),
                    play: Play {
                        position_secs: 100.0,
                        paused: false,
                    },
                    together: true,
                },
                now,
            )
            .unwrap_or_default()
    }

    #[test]
    fn the_clock_runs_while_playing_and_stops_when_paused() {
        let mut parties = Parties::default();
        let id = start(&mut parties, "a", 1_000);
        assert_eq!(id.len(), 4);
        let party = parties.get(&id).cloned().expect("started");
        assert!((party.expected_secs(3_500) - 102.5).abs() < 1e-9);
        let paused = Play {
            position_secs: 50.0,
            paused: true,
        };
        let v = parties.set(&id, "a", paused, 4_000).map(|p| p.version);
        assert_eq!(v, Some(2));
        let party = parties.get(&id).cloned().expect("still there");
        assert!((party.expected_secs(60_000) - 50.0).abs() < 1e-9);
    }

    #[test]
    fn only_members_may_steer() {
        let mut parties = Parties::default();
        let id = start(&mut parties, "a", 0);
        let play = Play {
            position_secs: 5.0,
            paused: false,
        };
        assert!(parties.set(&id, "b", play, 1).is_none());
        assert!(parties.join(&id, "b", member("b"), 2).is_some());
        assert!(parties.set(&id, "b", play, 3).is_some());
        let bad = Play {
            position_secs: f64::NAN,
            paused: false,
        };
        assert!(parties.set(&id, "b", bad, 4).is_none());
    }

    #[test]
    fn joining_one_group_leaves_the_last() {
        let mut parties = Parties::default();
        let first = start(&mut parties, "a", 0);
        let second = start(&mut parties, "b", 0);
        parties.join(&second, "a", member("a"), 1);
        assert!(parties.get(&first).is_none(), "a left; nobody was in it");
        assert_eq!(parties.get(&second).map(|p| p.members.len()), Some(2));
    }

    #[test]
    fn quiet_members_drop_and_empty_groups_end() {
        let mut parties = Parties::default();
        let id = start(&mut parties, "a", 0);
        parties.join(&id, "b", member("b"), 0);
        parties.seen(&id, "b", GONE_AFTER_MS);
        parties.prune(GONE_AFTER_MS + 1);
        assert_eq!(parties.get(&id).map(|p| p.members.len()), Some(1));
        parties.leave(&id, "b");
        assert!(parties.get(&id).is_none());
    }

    #[test]
    fn when_the_host_leads_only_the_host_steers() {
        let mut parties = Parties::default();
        let id = start(&mut parties, "a", 0);
        let _ = parties.join(&id, "b", member("b"), 10);
        assert!(
            parties.set_together(&id, "b", false, 20).is_none(),
            "only the host"
        );
        assert!(parties.set_together(&id, "a", false, 20).is_some());
        let pause = Play {
            position_secs: 5.0,
            paused: true,
        };
        let v = parties
            .set(&id, "b", pause, 30)
            .map(|p| (p.paused, p.version));
        assert_eq!(v, Some((false, 2)), "b's pause is just b's");
        let v = parties
            .set(&id, "a", pause, 40)
            .map(|p| (p.paused, p.version));
        assert_eq!(v, Some((true, 3)));
    }

    #[test]
    fn when_the_host_leaves_the_first_to_join_leads() {
        let mut parties = Parties::default();
        let id = start(&mut parties, "a", 0);
        let _ = parties.join(&id, "c", member("c"), 20);
        let _ = parties.join(&id, "b", member("b"), 10);
        let _ = parties.join(&id, "b", member("b"), 30);
        parties.leave(&id, "a");
        let host = parties
            .get(&id)
            .map(|p| (p.host.clone(), p.host_session.clone()));
        assert_eq!(
            host,
            Some(("b".to_owned(), "b".to_owned())),
            "b joined first and kept its place"
        );
    }

    fn item(title: &str, key: &str) -> super::super::media::MediaItem {
        super::super::media::MediaItem {
            key: key.to_owned(),
            title_id: title.to_owned(),
            title: title.to_owned(),
            ..Default::default()
        }
    }

    fn played(at: u64, watched: bool) -> super::super::media::ItemProgress {
        super::super::media::ItemProgress {
            position_secs: if watched { 100.0 } else { 10.0 },
            duration_secs: 100.0,
            watched,
            last_watched_at: at,
        }
    }

    #[test]
    fn picks_offer_what_to_watch_next_newest_first() {
        let items = vec![
            item("A", "a1"),
            item("A", "a2"),
            item("A", "a3"),
            item("B", "b1"),
            item("C", "c1"),
            item("C", "c2"),
        ];
        let progress = HashMap::from([
            ("a1".to_owned(), played(5, true)),
            ("c1".to_owned(), played(9, false)),
        ]);
        let keys: Vec<&str> = picks(&items, &progress)
            .iter()
            .map(|i| i.key.as_str())
            .collect();
        assert_eq!(keys, ["c1", "a2", "b1"]);
    }

    #[test]
    fn the_computer_keeps_its_groups_open() {
        let mut parties = Parties::default();
        let start = Start {
            session: COMPUTER.to_owned(),
            member: member("This computer"),
            key: "k".to_owned(),
            title_id: "t".to_owned(),
            label: "Show".to_owned(),
            play: Play {
                position_secs: 0.0,
                paused: true,
            },
            together: true,
        };
        let id = parties.start(start, 0).unwrap_or_default();
        parties.computer_seen(GONE_AFTER_MS);
        parties.prune(GONE_AFTER_MS + 1);
        assert!(parties.get(&id).is_some());
        parties.end(&id);
        assert!(parties.get(&id).is_none());
    }
}
