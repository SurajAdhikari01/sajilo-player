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

    /// The computer sets group `id` playing or paused at a place, for
    /// everyone: it runs the server, so it may steer any group.
    pub fn steer(&mut self, id: &str, play: Play, now_ms: u64) -> Option<&Party> {
        if !play.position_secs.is_finite() || play.position_secs < 0.0 {
            return None;
        }
        let party = self.by_id.get_mut(id)?;
        party.position_secs = play.position_secs;
        party.paused = play.paused;
        party.at_ms = now_ms;
        party.version += 1;
        Some(party)
    }

    /// Drops members not heard from, and groups left empty. The computer
    /// runs the server, so it never goes quiet: it leaves only when asked.
    pub fn prune(&mut self, now_ms: u64) {
        for party in self.by_id.values_mut() {
            party.members.retain(|session, m| {
                session == COMPUTER || now_ms.saturating_sub(m.seen_ms) < GONE_AFTER_MS
            });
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
}

/// How the computer's own player stands, for [`follow`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Local {
    /// Where it is, in seconds.
    pub position_secs: f64,
    /// Paused by the person here.
    pub paused: bool,
    /// Buffering or seeking: where it says it is means nothing yet.
    pub busy: bool,
}

/// What the computer last saw of its own player, and the group's change it
/// matches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Followed {
    /// The group's version then.
    pub version: u64,
    /// Where the player was or was sent.
    pub position_secs: f64,
    /// Paused then, or as it was told to be.
    pub paused: bool,
    /// When (ms).
    pub at_ms: u64,
    /// The player was just moved: until then, what it says is the move
    /// settling, not the person here.
    pub settle_until_ms: u64,
}

impl Followed {
    /// What to remember after `step`: `version` is the group's version once
    /// the step was taken (a told change raises it).
    #[must_use]
    pub fn after(
        step: Step,
        last: Option<&Self>,
        local: Local,
        version: u64,
        now_ms: u64,
    ) -> Option<Self> {
        let seen = Self {
            version,
            position_secs: local.position_secs,
            paused: local.paused,
            at_ms: now_ms,
            settle_until_ms: 0,
        };
        match step {
            Step::Move {
                paused, seek_to, ..
            } => {
                let moved = seek_to.is_some() || paused != local.paused;
                Some(Self {
                    position_secs: seek_to.unwrap_or(local.position_secs),
                    paused,
                    settle_until_ms: if moved { now_ms + SETTLE_MS } else { 0 },
                    ..seen
                })
            }
            Step::Tell(_) => Some(seen),
            // Still settling: keep what the move expects.
            Step::Wait if last.is_some_and(|l| now_ms < l.settle_until_ms) => last.copied(),
            // Buffering, or paused just here: carry on from where it is.
            Step::Wait => last.map(|l| Self {
                version: l.version,
                ..seen
            }),
        }
    }
}

/// What the computer's player should do next in a group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Leave it for now.
    Wait,
    /// Match the group: pause or play, seek if far off, and play a touch
    /// faster or slower to close a small gap.
    Move {
        /// Paused or not.
        paused: bool,
        /// Where to seek, when far off.
        seek_to: Option<f64>,
        /// Playback speed.
        speed: f64,
    },
    /// The person here paused, played or skipped: tell the group.
    Tell(Play),
}

/// A gap this big (seconds) is closed by seeking; smaller ones by speed.
pub const SEEK_PAST: f64 = 3.0;
/// A gap under this (seconds) is left alone.
pub const NUDGE_PAST: f64 = 0.3;
/// The player moved this much (seconds) more than playing explains: a skip.
const JUMPED_PAST: f64 = 2.5;
/// How long a move takes to show in what the player reports (ms).
pub const SETTLE_MS: u64 = 2_500;

/// Lines the player up with `party`, wherever `local` is now.
fn line_up(party: &Party, local: Local, now_ms: u64) -> Step {
    let want = party.expected_secs(now_ms);
    let drift = local.position_secs - want;
    let gap = drift.abs();
    if party.paused {
        // Seeking a paused picture costs nothing: hold it exact.
        return Step::Move {
            paused: true,
            seek_to: (gap > 0.25).then_some(want),
            speed: 1.0,
        };
    }
    let (seek_to, speed) = if gap > SEEK_PAST {
        (Some(want), 1.0)
    } else if gap > NUDGE_PAST {
        // Ahead: a touch slower; behind: a touch faster.
        let step = 0.03f64.mul_add(gap, 0.02).min(0.08);
        (None, if drift > 0.0 { 1.0 - step } else { 1.0 + step })
    } else {
        (None, 1.0)
    };
    Step::Move {
        paused: false,
        seek_to,
        speed,
    }
}

/// What the computer's player does next in `party`, given what it last saw
/// (`last`, none on joining) and where the player is now.
///
/// A change from the group wins and moves the player. Otherwise a pause,
/// play or skip by the person here goes to the group, when the group lets
/// the computer steer; when it doesn't, a pause here is just here. Drift
/// is closed quietly.
#[must_use]
pub fn follow(party: &Party, last: Option<&Followed>, local: Local, now_ms: u64) -> Step {
    let Some(last) = last.filter(|l| l.version == party.version) else {
        return line_up(party, local, now_ms);
    };
    if local.busy || now_ms < last.settle_until_ms {
        return Step::Wait;
    }
    let leads = party.together || party.host_session == COMPUTER;
    #[expect(
        clippy::cast_precision_loss,
        reason = "milliseconds between ticks are small"
    )]
    let ran = if last.paused {
        0.0
    } else {
        now_ms.saturating_sub(last.at_ms) as f64 / 1000.0
    };
    let skipped = (local.position_secs - (last.position_secs + ran)).abs() > JUMPED_PAST;
    let toggled = local.paused != last.paused;
    if leads && (toggled || skipped) {
        return Step::Tell(Play {
            position_secs: local.position_secs,
            paused: local.paused,
        });
    }
    if !leads && local.paused && !party.paused {
        // The host leads; a pause here is just here.
        return Step::Wait;
    }
    line_up(party, local, now_ms)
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
        parties.prune(GONE_AFTER_MS * 10);
        assert!(parties.get(&id).is_some(), "the computer never goes quiet");
        parties.end(&id);
        assert!(parties.get(&id).is_none());
    }

    #[test]
    fn the_computer_steers_any_group() {
        let mut parties = Parties::default();
        let id = start(&mut parties, "phone", 0);
        let _ = parties.set_together(&id, "phone", false, 0);
        let pause = Play {
            position_secs: 42.0,
            paused: true,
        };
        let state = parties.steer(&id, pause, 10).map(|p| (p.paused, p.version));
        assert_eq!(state, Some((true, 3)), "not a member, not the host");
        assert!(parties.steer("nope", pause, 10).is_none());
    }

    fn group(paused: bool, at_secs: f64, together: bool, host: &str) -> Party {
        Party {
            id: "1234".to_owned(),
            key: "k".to_owned(),
            title_id: "t".to_owned(),
            label: "Show".to_owned(),
            host: host.to_owned(),
            host_session: host.to_owned(),
            together,
            position_secs: at_secs,
            paused,
            at_ms: 0,
            version: 5,
            members: HashMap::new(),
        }
    }

    const fn here(position_secs: f64, paused: bool) -> Local {
        Local {
            position_secs,
            paused,
            busy: false,
        }
    }

    #[test]
    fn joining_lines_the_player_up_with_the_group() {
        // Paused group: pause here too, exactly there.
        let paused = group(true, 600.0, true, COMPUTER);
        assert_eq!(
            follow(&paused, None, here(12.0, false), 1_000),
            Step::Move {
                paused: true,
                seek_to: Some(600.0),
                speed: 1.0
            }
        );
        // Playing group, far off: seek to where it is by now.
        let playing = group(false, 600.0, true, COMPUTER);
        let step = follow(&playing, None, here(12.0, true), 2_000);
        assert!(
            matches!(step, Step::Move { paused: false, seek_to: Some(at), .. } if (at - 602.0).abs() < 1e-9),
            "{step:?}"
        );
    }

    #[test]
    fn small_gaps_close_by_speed_big_ones_by_seeking() {
        let playing = group(false, 100.0, true, COMPUTER);
        let ahead = follow(&playing, None, here(101.0, false), 0);
        assert!(
            matches!(ahead, Step::Move { seek_to: None, speed, .. } if speed < 1.0),
            "ahead plays slower: {ahead:?}"
        );
        let behind = follow(&playing, None, here(99.0, false), 0);
        assert!(
            matches!(behind, Step::Move { seek_to: None, speed, .. } if speed > 1.0 && speed <= 1.08),
            "behind plays faster, gently: {behind:?}"
        );
        assert_eq!(
            follow(&playing, None, here(100.1, false), 0),
            Step::Move {
                paused: false,
                seek_to: None,
                speed: 1.0
            }
        );
    }

    fn seen(position_secs: f64, paused: bool, at_ms: u64) -> Followed {
        Followed {
            version: 5,
            position_secs,
            paused,
            at_ms,
            settle_until_ms: 0,
        }
    }

    #[test]
    fn a_pause_or_skip_here_goes_to_the_group() {
        let playing = group(false, 100.0, true, "phone");
        let last = seen(100.0, false, 0);
        assert_eq!(
            follow(&playing, Some(&last), here(101.0, true), 1_000),
            Step::Tell(Play {
                position_secs: 101.0,
                paused: true
            })
        );
        assert_eq!(
            follow(&playing, Some(&last), here(400.0, false), 1_000),
            Step::Tell(Play {
                position_secs: 400.0,
                paused: false
            })
        );
        // Playing on as expected: nothing to tell.
        assert!(matches!(
            follow(&playing, Some(&last), here(101.0, false), 1_000),
            Step::Move { .. }
        ));
    }

    #[test]
    fn a_change_from_the_group_wins_over_the_player() {
        let mut paused = group(true, 50.0, true, "phone");
        paused.version = 6;
        let last = seen(100.0, false, 0);
        assert_eq!(
            follow(&paused, Some(&last), here(101.0, false), 1_000),
            Step::Move {
                paused: true,
                seek_to: Some(50.0),
                speed: 1.0
            }
        );
    }

    #[test]
    fn a_move_settles_before_the_player_is_believed() {
        let paused = group(true, 600.0, true, COMPUTER);
        let local = here(12.0, false);
        let step = follow(&paused, None, local, 0);
        let last = Followed::after(step, None, local, 5, 0).expect("remembered");
        assert_eq!(last.settle_until_ms, SETTLE_MS);
        // A second later mpv still says "playing at 12": not the person here.
        assert_eq!(
            follow(&paused, Some(&last), here(12.5, false), 1_000),
            Step::Wait
        );
        let kept = Followed::after(Step::Wait, Some(&last), here(12.5, false), 5, 1_000);
        assert_eq!(kept, Some(last));
        // Settled where it was sent.
        let step = follow(&paused, Some(&last), here(600.0, true), SETTLE_MS + 1);
        assert_eq!(
            step,
            Step::Move {
                paused: true,
                seek_to: None,
                speed: 1.0
            }
        );
    }

    #[test]
    fn buffering_never_pulls_the_group_back() {
        let playing = group(false, 100.0, true, COMPUTER);
        let mut last = seen(100.0, false, 0);
        // Stalled for five seconds at 100.
        for t in 1..=5 {
            let local = Local {
                position_secs: 100.0,
                paused: false,
                busy: true,
            };
            let step = follow(&playing, Some(&last), local, t * 1000);
            assert_eq!(step, Step::Wait);
            last = Followed::after(step, Some(&last), local, 5, t * 1000).expect("kept");
        }
        // Playing again, five seconds behind: catch up, don't tell.
        let step = follow(&playing, Some(&last), here(100.5, false), 5_500);
        assert!(
            matches!(
                step,
                Step::Move {
                    seek_to: Some(_),
                    ..
                }
            ),
            "{step:?}"
        );
    }

    #[test]
    fn when_a_phone_leads_a_pause_here_is_just_here() {
        let playing = group(false, 100.0, false, "phone");
        let last = seen(100.0, false, 0);
        let step = follow(&playing, Some(&last), here(101.0, true), 1_000);
        assert_eq!(step, Step::Wait);
        let last = Followed::after(step, Some(&last), here(101.0, true), 5, 1_000).expect("kept");
        // Playing again: back in step with the host.
        let step = follow(&playing, Some(&last), here(101.0, false), 30_000);
        assert!(
            matches!(
                step,
                Step::Move {
                    seek_to: Some(_),
                    ..
                }
            ),
            "{step:?}"
        );
    }
}
