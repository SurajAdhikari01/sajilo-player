//! Meeting the viewer's other devices: what changed goes both ways, one tells
//! the other what it plays, and a video is fetched from the device that has it.
//!
//! A video both devices want travels as part of its torrent: the other device
//! is one more person who has it, and the nearest. So when it is switched off
//! the video goes on from everyone else.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::mpsc;

use super::{Controller, StreamRequest};
use crate::device_sync::{Ledger, shared_id};
use crate::engine::Engine;
use crate::home::party::now_ms;
use crate::library::{Origin, now_secs, parse_episode_key};
use crate::link_pin::{self, Offer, Shown};
use crate::linked::{self, Code, Door, Keys, Link, Links, Mark, Meet, Playing, Visit};
use crate::streams::{Candidate, Source};

/// How often two devices meet while something plays on either.
const WATCHING: Duration = Duration::from_secs(2);
/// How often otherwise.
const RESTING: Duration = Duration::from_secs(4);
/// The longest wait before trying a device that didn't answer again.
const LONGEST: Duration = Duration::from_secs(30);
/// A device not heard from for this long is away.
const AWAY: Duration = Duration::from_secs(12);
/// How often a device that isn't where it was is looked for.
const LOOK_EVERY: Duration = Duration::from_secs(300);
/// How often the ledger is brought up to date while a video plays.
const NOTE_EVERY: Duration = Duration::from_secs(10);
/// How long a torrent another device asked for is shared.
const LENT_FOR: Duration = Duration::from_secs(90);
/// Places closer than this are the same.
const SAME_PLACE: f64 = 5.0;

/// The viewer's other devices as the app shows them.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LinkedView {
    /// Linked devices, oldest first.
    pub devices: Vec<LinkedDevice>,
    /// The link in the code another device can scan now.
    pub code: Option<String>,
    /// The PIN to type on another device instead of scanning.
    pub pin: Option<String>,
    /// A device showing the PIN typed here is being looked for.
    pub looking: bool,
    /// How linking goes, or what went wrong.
    pub message: Option<String>,
}

/// One linked device.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LinkedDevice {
    /// The link's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// API keys and accounts go along too.
    pub sign_ins: bool,
    /// It answers right now.
    pub here: bool,
    /// When it was last met, in seconds since the Unix epoch.
    pub met_at: u64,
    /// What plays there, for the profile in use here.
    pub playing: Option<Playing>,
}

/// What another device said last.
struct Heard {
    at: Instant,
    /// Where its torrents are.
    torrents: Option<SocketAddr>,
    playing: Option<Playing>,
    /// How far it has read this device's ledger.
    read: Mark,
}

/// What came of calling on a device.
pub(super) struct Reply {
    link: String,
    /// It was told that it is unlinked.
    told_gone: bool,
    found: anyhow::Result<(SocketAddr, Meet)>,
}

/// Everything about linked devices.
pub(super) struct Linked {
    path: PathBuf,
    ledger_path: PathBuf,
    links: Links,
    ledger: Ledger,
    /// The time given to what was here before anything was linked.
    first: u64,
    keys: Keys,
    door: Option<Door>,
    visits: (mpsc::Sender<Visit>, mpsc::Receiver<Visit>),
    replies: (mpsc::UnboundedSender<Reply>, mpsc::UnboundedReceiver<Reply>),
    http: Option<reqwest::Client>,
    /// The PIN shown with the code.
    offer: Offer,
    /// What came of looking for a device by its PIN.
    pins: (
        mpsc::UnboundedSender<anyhow::Result<Code>>,
        mpsc::UnboundedReceiver<anyhow::Result<Code>>,
    ),
    looking: bool,
    heard: HashMap<String, Heard>,
    calling: HashSet<String>,
    /// Calls in a row a device didn't answer, and when the last one was.
    missed: HashMap<String, (u32, Instant)>,
    /// Unlinked devices that called and were told so in the answer. One that
    /// got it no longer knows the link, and answers no more calls.
    told: HashSet<String>,
    looked: Option<Instant>,
    /// Devices to tell that their video goes on here.
    take_over: HashSet<String>,
    /// Torrents other devices asked for, and when.
    lent: HashMap<String, Instant>,
    /// Torrents asked of other devices, and when they were last told.
    introduced: HashMap<String, Instant>,
    noted: Option<Instant>,
    /// The library changed since the ledger was brought up to date.
    pub(super) stale: bool,
    unsaved: bool,
    saved: Instant,
    code: Option<(String, String, u64)>,
    message: Option<String>,
    /// The video whose torrent was last written down, and when.
    origin_at: Option<(String, Instant)>,
}

impl Linked {
    pub(super) fn beside(data_dir: &Path) -> Self {
        let path = data_dir.join("links.json");
        let ledger_path = data_dir.join("ledger.json");
        let links = Links::load(&path).unwrap_or_else(|e| {
            tracing::warn!(error = format!("{e:#}"), "linked devices are lost");
            Links::default()
        });
        let ledger = std::fs::read(&ledger_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            ledger_path,
            links,
            ledger,
            first: 1,
            keys: Keys::default(),
            door: None,
            visits: mpsc::channel(16),
            replies: mpsc::unbounded_channel(),
            http: None,
            offer: Offer::default(),
            pins: mpsc::unbounded_channel(),
            looking: false,
            heard: HashMap::new(),
            calling: HashSet::new(),
            missed: HashMap::new(),
            told: HashSet::new(),
            looked: None,
            take_over: HashSet::new(),
            lent: HashMap::new(),
            introduced: HashMap::new(),
            noted: None,
            stale: true,
            unsaved: false,
            saved: Instant::now(),
            code: None,
            message: None,
            origin_at: None,
        }
    }

    /// Another device is watching this torrent, so it goes on being shared.
    pub(super) fn wants(&self, torrent: &str) -> bool {
        self.lent
            .get(torrent)
            .is_some_and(|at| at.elapsed() < LENT_FOR)
    }

    /// Waits for a device to come by, or for the answer of one called on.
    pub(super) async fn next(&mut self) -> Event {
        tokio::select! {
            Some(visit) = self.visits.1.recv() => Event::Visit(visit),
            Some(reply) = self.replies.1.recv() => Event::Reply(reply),
            Some(found) = self.pins.1.recv() => Event::Found(found),
            else => std::future::pending().await,
        }
    }

    fn is_here(&self, link: &str) -> bool {
        self.heard.get(link).is_some_and(|h| h.at.elapsed() < AWAY)
    }

    fn view(&self, profile: &str) -> LinkedView {
        LinkedView {
            devices: self
                .links
                .linked()
                .map(|l| {
                    let here = self.is_here(&l.id);
                    LinkedDevice {
                        id: l.id.clone(),
                        name: l.name.clone(),
                        sign_ins: l.sign_ins,
                        here,
                        met_at: l.met_at,
                        playing: self
                            .heard
                            .get(&l.id)
                            .filter(|_| here)
                            .and_then(|h| h.playing.clone())
                            .filter(|p| p.profile == profile),
                    }
                })
                .collect(),
            code: self.code.as_ref().map(|(_, url, _)| url.clone()),
            pin: self.code.as_ref().and_then(|_| {
                let shown = self.offer.lock().ok()?;
                shown.as_ref().map(|s| s.pin.clone())
            }),
            looking: self.looking,
            message: self.message.clone(),
        }
    }

    /// Stops showing the code and its PIN.
    fn put_away_code(&mut self) -> Option<String> {
        if let Ok(mut offer) = self.offer.lock() {
            *offer = None;
        }
        self.code.take().map(|(id, _, _)| id)
    }

    /// Whether the PIN was guessed at until it stopped working.
    fn pin_is_used_up(&self) -> bool {
        self.offer
            .lock()
            .is_ok_and(|o| o.as_ref().is_some_and(|s| s.tries == 0))
    }

    /// The keys that open the door: every link's.
    fn hand_out_keys(&self) {
        if let Ok(mut keys) = self.keys.write() {
            *keys = self
                .links
                .links
                .iter()
                .map(|l| (l.id.clone(), l.key.clone()))
                .collect();
        }
    }

    /// Drops an unlinked device that knows it is unlinked.
    fn forget(&mut self, id: &str) {
        self.told.remove(id);
        self.missed.remove(id);
        self.links.links.retain(|l| l.id != id);
        self.hand_out_keys();
        self.unsaved = true;
    }

    /// Whether `link` should be called on now.
    fn is_due(&self, link: &Link, playing_here: bool) -> bool {
        if link.addresses.is_empty() || self.calling.contains(&link.id) {
            return false;
        }
        // The device showing a code waits to be scanned.
        if link.open_until.is_some() {
            return false;
        }
        if self.take_over.contains(&link.id) {
            return true;
        }
        if let Some((misses, at)) = self.missed.get(&link.id) {
            let wait = Duration::from_secs(3 * u64::from((*misses).min(10))).min(LONGEST);
            return at.elapsed() >= wait;
        }
        self.heard.get(&link.id).is_none_or(|h| {
            let watching = playing_here || h.playing.is_some();
            h.at.elapsed() >= if watching { WATCHING } else { RESTING }
        })
    }

    fn client(&mut self) -> anyhow::Result<reqwest::Client> {
        if let Some(http) = &self.http {
            return Ok(http.clone());
        }
        let http = linked::client()?;
        self.http = Some(http.clone());
        Ok(http)
    }

    fn save(&mut self, now: bool) {
        if !self.unsaved || !(now || self.saved.elapsed() >= Duration::from_secs(10)) {
            return;
        }
        self.unsaved = false;
        self.saved = Instant::now();
        let (links, path) = (self.links.clone(), self.path.clone());
        let (ledger, ledger_path) = (self.ledger.clone(), self.ledger_path.clone());
        let write = move || {
            let saved = links
                .save(&path)
                .and_then(|()| linked::write_private(&ledger_path, &serde_json::to_vec(&ledger)?));
            if let Err(e) = saved {
                tracing::warn!(error = format!("{e:#}"), "saving linked devices");
            }
        };
        if now {
            write();
        } else {
            tokio::task::spawn_blocking(write);
        }
    }
}

/// Something from a linked device.
pub(super) enum Event {
    /// It came by.
    Visit(Visit),
    /// It answered, or didn't.
    Reply(Reply),
    /// A device showing the PIN typed here, or why there is none.
    Found(anyhow::Result<Code>),
}

impl Controller {
    pub(super) fn linked_view(&self) -> LinkedView {
        let mut view = self.linked.view(&self.library.active_profile);
        // By the id the title has here, to open it by.
        for playing in view.devices.iter_mut().filter_map(|d| d.playing.as_mut()) {
            if let Some(id) = self.title_shared_as(&playing.title_id) {
                playing.title_id = id;
            }
        }
        view
    }

    /// Shows a code for another device to scan.
    pub(super) async fn show_link_code(&mut self, sign_ins: bool) {
        self.hide_link_code();
        self.linked.message = None;
        if let Err(e) = self.make_link_code(sign_ins).await {
            self.linked.message = Some(format!("Couldn't make a code: {}", crate::plain::why(&e)));
        }
    }

    async fn make_link_code(&mut self, sign_ins: bool) -> anyhow::Result<()> {
        self.begin_ledger(2);
        self.open_door().await?;
        let port = self.linked.door.as_ref().map_or(0, |d| d.port);
        let at: Vec<SocketAddr> = linked::own_addresses()
            .into_iter()
            .map(|ip| SocketAddr::from((ip, port)))
            .collect();
        anyhow::ensure!(!at.is_empty(), "this device isn't on a home network");
        let code = Code::new(&linked::device_name(), sign_ins, at)?;
        let until = now_secs() + linked::CODE_LASTS_SECS;
        let shown = Shown::new(code.url())?;
        if let Ok(mut offer) = self.linked.offer.lock() {
            *offer = Some(shown);
        }
        self.linked.code = Some((code.id.clone(), code.url(), until));
        self.linked.links.links.push(code.link(Some(until)));
        self.linked.hand_out_keys();
        Ok(())
    }

    /// Takes the code away; it stops working.
    pub(super) fn hide_link_code(&mut self) {
        if let Some(id) = self.linked.put_away_code() {
            self.linked
                .links
                .links
                .retain(|l| l.id != id || l.met_at > 0);
            self.linked.hand_out_keys();
        }
    }

    /// Links to the device whose code says `url`.
    pub(super) async fn link_with(&mut self, url: &str) {
        let Some(code) = Code::parse(url) else {
            self.linked.message = Some("That isn't a code from Sajilo.".to_owned());
            return;
        };
        self.link_to(code).await;
    }

    /// Looks on this network for the device showing `typed`, to link to it.
    pub(super) fn link_with_pin(&mut self, typed: &str) {
        if self.linked.looking {
            return;
        }
        let Some(pin) = link_pin::clean(typed) else {
            self.linked.message = Some("A PIN has six digits.".to_owned());
            return;
        };
        let http = match self.linked.client() {
            Ok(http) => http,
            Err(e) => {
                self.linked.message = Some(crate::plain::why(&e));
                return;
            }
        };
        self.linked.looking = true;
        self.linked.message = Some("Looking for the other device…".to_owned());
        let own = self.linked.door.as_ref().map(|d| d.port);
        let tx = self.linked.pins.0.clone();
        tokio::spawn(async move {
            let found = link_pin::find(&http, &pin, own).await;
            let _closed_receiver_is_fine = tx.send(found);
        });
    }

    async fn link_to(&mut self, code: Code) {
        if self.linked.links.get(&code.id).is_some() {
            return;
        }
        self.begin_ledger(1);
        if let Err(e) = self.open_door().await {
            tracing::warn!(
                error = format!("{e:#}"),
                "other devices can't call on this one"
            );
        }
        self.linked.message = Some(format!("Linking with {}…", code.name));
        self.linked.links.links.push(code.link(None));
        self.linked.hand_out_keys();
        self.linked.unsaved = true;
        self.meet_due();
    }

    /// Unlinks a device, here and, once it hears, there.
    pub(super) fn unlink(&mut self, id: &str) {
        self.linked.heard.remove(id);
        let met = self.linked.links.get(id).is_some_and(|l| l.met_at > 0);
        if met {
            if let Some(link) = self.linked.links.get_mut(id) {
                link.gone_at = Some(now_secs());
            }
        } else {
            self.linked.links.links.retain(|l| l.id != id);
        }
        self.linked.hand_out_keys();
        self.linked.unsaved = true;
    }

    /// The viewer goes on here with what plays on device `id`: it pauses, and
    /// its place is this device's.
    pub(super) fn take_over(&mut self, id: &str) {
        let Some(playing) = self.linked.heard.get(id).and_then(|h| h.playing.clone()) else {
            return;
        };
        if let Some(title) = self.title_shared_as(&playing.title_id)
            && playing.position >= 1.0
        {
            let profile = self.library.active_profile.clone();
            self.dirty |= self.library.record_progress_as(
                &profile,
                &title,
                &playing.video_key,
                playing.position,
                playing.duration,
                now_secs(),
            );
        }
        self.linked.take_over.insert(id.to_owned());
        self.meet_due();
    }

    /// The library's id of the title other devices know as `shared`.
    fn title_shared_as(&self, shared: &str) -> Option<String> {
        self.library
            .titles
            .iter()
            .find(|t| shared_id(t) == shared || t.id == shared)
            .map(|t| t.id.clone())
    }

    fn begin_ledger(&mut self, first: u64) {
        if self.linked.ledger.born == 0 {
            let id = crate::torznab_server::new_api_key();
            self.linked.ledger = Ledger::new(id, false);
            self.linked.ledger.born = now_ms();
            self.linked.first = first;
            self.linked.stale = true;
        }
    }

    async fn open_door(&mut self) -> anyhow::Result<()> {
        if self.linked.door.is_none() {
            let (keys, visits) = (self.linked.keys.clone(), self.linked.visits.0.clone());
            let offer = Arc::clone(&self.linked.offer);
            self.linked.door = Some(linked::open_door(keys, offer, visits).await?);
        }
        self.linked.client()?;
        Ok(())
    }

    /// Once a second: meets the devices due, and tidies up.
    pub(super) async fn tick_linked(&mut self) {
        if self.linked.links.links.is_empty() {
            self.linked.door = None;
            self.linked.save(false);
            return;
        }
        if self.linked.door.is_none() {
            self.linked.hand_out_keys();
            if let Err(e) = self.open_door().await {
                tracing::warn!(error = format!("{e:#}"), "linked devices can't be met");
                return;
            }
        }
        let now = now_secs();
        if self.linked.code.as_ref().is_some_and(|c| c.2 < now) {
            self.linked.put_away_code();
        }
        if self.linked.pin_is_used_up() {
            self.hide_link_code();
            self.linked.message = Some("That PIN was tried too often. Show a new one.".to_owned());
        }
        if self.linked.links.tidy(now) {
            self.linked.hand_out_keys();
            self.linked.unsaved = true;
        }
        if self.dirty {
            self.linked.stale = true;
        }
        self.linked.lent.retain(|_, at| at.elapsed() < LENT_FOR);
        self.remember_origin();
        self.meet_due();
        self.look_for_moved();
        self.linked.save(false);
    }

    pub(super) fn close_linked(&mut self) {
        if self.linked.ledger.born > 0 {
            self.linked.stale = true;
            self.linked.noted = None;
            self.settle_ledger();
            self.linked.unsaved = true;
            self.linked.save(true);
        }
    }

    /// Writes down which torrent the playing video comes from and who sends it
    /// best, so that another device can carry on with it even when this one is
    /// off.
    fn remember_origin(&mut self) {
        if !self.position_trusted || self.private.is_some() {
            return;
        }
        let (Some((hash, file)), Some((title_id, video_key))) =
            (self.playing.clone(), self.playing_key())
        else {
            return;
        };
        let token = format!("{hash}#{file}");
        if self.linked.origin_at.as_ref().is_some_and(|(of, at)| {
            // Soon after the start again, once it shows who sends well.
            let known = self
                .library
                .origin(&title_id, &video_key)
                .is_some_and(|o| !o.peers.is_empty());
            let wait = if known { 600 } else { 20 };
            *of == token && at.elapsed() < Duration::from_secs(wait)
        }) {
            return;
        }
        let Some(loaded) = self.loaded.get(&hash) else {
            return;
        };
        self.linked.origin_at = Some((token, Instant::now()));
        let mut peers = Engine::best_peers(&loaded.handle);
        let before = self.library.origin(&title_id, &video_key);
        if let Some(before) = before.filter(|o| o.hash == hash) {
            // A copy already here is sent by nobody; who did is still known.
            if peers.is_empty() {
                peers.clone_from(&before.peers);
            }
        }
        let origin = Origin {
            title_id,
            video_key,
            name: loaded.handle.name().unwrap_or_default(),
            link: Engine::magnet(&loaded.handle),
            hash,
            file,
            peers,
        };
        if self.library.set_origin(origin) {
            self.dirty = true;
        }
    }

    /// The torrent `request`'s video was last watched from, here or on another
    /// device, when it isn't in the library here.
    pub(super) fn same_as_elsewhere(&self, request: &StreamRequest) -> Option<Candidate> {
        if self.linked.links.linked().next().is_none() || self.prefer_release.is_some() {
            return None;
        }
        let origin = self.library.origin(&request.title.id, &request.video_key)?;
        let candidate = Candidate {
            title: origin.name.clone(),
            detail: String::new(),
            sources: vec!["Your other device".to_owned()],
            source: Source::Torrent {
                infohash: Some(origin.hash.clone()),
                link: origin.link.clone(),
                file_idx: Some(origin.file),
                trackers: Vec::new(),
                season_pack: false,
            },
            quality: crate::streams::quality_of(&origin.name),
            size: None,
            seeders: None,
            local: false,
            from_addon: false,
            from_indexer: false,
            binge_group: None,
            rejected: None,
            blocked: None,
            why_won: None,
        };
        let mut checked = vec![candidate];
        self.rank_streams(&request.title.id, &request.video_key, &mut checked);
        let candidate = checked.pop()?;
        if candidate.blocked.is_some() {
            return None;
        }
        // The devices themselves first, then who sent it to them.
        let mut peers: Vec<SocketAddr> = self
            .linked
            .heard
            .values()
            .filter(|h| h.at.elapsed() < AWAY)
            .filter_map(|h| h.torrents)
            .collect();
        peers.extend(&origin.peers);
        self.engine.introduce(&origin.hash, &peers);
        Some(candidate)
    }

    /// Torrents being played, or about to be.
    fn torrents_wanted(&self) -> Vec<String> {
        let mut want: Vec<String> = self.playing.iter().map(|(hash, _)| hash.clone()).collect();
        if let Some(failover) = &self.failover
            && let Source::Torrent {
                infohash: Some(hash),
                ..
            } = &failover.candidate.source
        {
            want.push(hash.to_ascii_lowercase());
        }
        want.sort_unstable();
        want.dedup();
        want
    }

    fn playing_for_others(&self) -> Option<Playing> {
        if !self.position_trusted || self.private.is_some() {
            return None;
        }
        let (title_id, video_key) = self.playing_key()?;
        let title = self.library.title(&title_id)?;
        let meta = title.metadata.as_ref();
        let state = self.player.as_ref()?.state();
        let state = state.borrow();
        Some(Playing {
            profile: self.library.active_profile.clone(),
            title_id: shared_id(title).to_owned(),
            name: title.name.clone(),
            episode: parse_episode_key(&video_key)
                .map(|(s, e)| format!("S{s:02}E{e:02}"))
                .unwrap_or_default(),
            video_key,
            picture: meta.and_then(|m| m.backdrop_url.clone().or_else(|| m.poster_url.clone())),
            position: state.position,
            duration: state.duration,
            paused: state.paused,
        })
    }

    /// Brings the ledger up to date with the library.
    fn settle_ledger(&mut self) {
        // What is watched privately is for nobody else.
        if self.private.is_some() || self.linked.ledger.born == 0 {
            return;
        }
        let playing = self.playing.is_some() || self.playing_direct.is_some();
        let due = self
            .linked
            .noted
            .is_none_or(|at| playing && at.elapsed() >= NOTE_EVERY);
        if !self.linked.stale && !due {
            return;
        }
        self.linked.stale = false;
        self.linked.noted = Some(Instant::now());
        self.linked.ledger.sign_ins = self
            .linked
            .links
            .links
            .iter()
            .any(|l| l.sign_ins && l.gone_at.is_none());
        let changed =
            self.linked
                .ledger
                .note(&self.library, &self.addons, now_ms(), self.linked.first);
        self.linked.unsaved |= changed;
    }

    /// What to say to the device linked by `id`; `read` is how far it is known
    /// to have read, and without it nothing new is sent yet.
    fn words_for(&mut self, id: &str, n: u64, read: Option<Mark>) -> Meet {
        self.settle_ledger();
        let mut meet = Meet {
            n,
            name: linked::device_name(),
            port: self.linked.door.as_ref().map_or(0, |d| d.port),
            torrent_port: self.engine.listen_port(),
            playing: self.playing_for_others(),
            want: self.torrents_wanted(),
            take_over: self.linked.take_over.contains(id),
            ..Meet::default()
        };
        let Some(link) = self.linked.links.get(id) else {
            return meet;
        };
        if link.gone_at.is_some() {
            return Meet {
                n,
                gone: true,
                ..Meet::default()
            };
        }
        meet.read = link.read;
        if let Some(read) = read.filter(|_| self.private.is_none()) {
            let ledger = &self.linked.ledger;
            let since = if read.ledger == ledger.born {
                read.seq
            } else {
                0
            };
            meet.changes = ledger.since(since, link.sign_ins);
            meet.upto = Mark {
                ledger: ledger.born,
                seq: ledger.seq(),
            };
        }
        meet
    }

    /// Calls on every device it is time for.
    fn meet_due(&mut self) {
        let Some(http) = self.linked.http.clone() else {
            return;
        };
        let playing = self.playing.is_some() || self.playing_direct.is_some();
        let due: Vec<String> = self
            .linked
            .links
            .links
            .iter()
            .filter(|l| self.linked.is_due(l, playing))
            .map(|l| l.id.clone())
            .collect();
        for id in due {
            let read = self.linked.heard.get(&id).map(|h| h.read);
            let Some(link) = self.linked.links.get_mut(&id) else {
                continue;
            };
            link.sent = now_ms().max(link.sent + 1);
            let (n, link) = (link.sent, link.clone());
            let meet = self.words_for(&id, n, read);
            self.linked.calling.insert(id.clone());
            let (http, tx) = (http.clone(), self.linked.replies.0.clone());
            tokio::spawn(async move {
                let found = linked::visit(&http, &link, &meet).await;
                let _closed_receiver_is_fine = tx.send(Reply {
                    link: id,
                    told_gone: meet.gone,
                    found,
                });
            });
        }
    }

    /// Looks through the network for devices that aren't where they were.
    fn look_for_moved(&mut self) {
        let lost: Vec<Link> = self
            .linked
            .links
            .links
            .iter()
            .filter(|l| {
                l.open_until.is_none()
                    && l.gone_at.is_none()
                    && self.linked.missed.get(&l.id).is_some_and(|m| m.0 >= 2)
            })
            .cloned()
            .collect();
        let looked = self
            .linked
            .looked
            .is_some_and(|at| at.elapsed() < LOOK_EVERY);
        let Some(http) = self.linked.http.clone() else {
            return;
        };
        if lost.is_empty() || looked {
            return;
        }
        self.linked.looked = Some(Instant::now());
        let mut asked = Vec::new();
        for link in lost {
            if let Some(kept) = self.linked.links.get_mut(&link.id) {
                kept.sent = now_ms().max(kept.sent + 1);
                let n = kept.sent;
                let meet = self.words_for(&link.id, n, None);
                asked.push((link, meet));
            }
        }
        let tx = self.linked.replies.0.clone();
        tokio::spawn(async move {
            let places = linked::neighbours(&linked::own_addresses(), linked::KNOWN_PORTS[0]);
            let open = linked::listening(places).await;
            for (link, meet) in asked {
                let there = Link {
                    addresses: open.clone(),
                    ..link
                };
                if let Ok(found) = linked::visit(&http, &there, &meet).await {
                    let _closed_receiver_is_fine = tx.send(Reply {
                        link: there.id,
                        told_gone: meet.gone,
                        found: Ok(found),
                    });
                }
            }
        });
    }

    pub(super) async fn on_linked(&mut self, event: Event) -> anyhow::Result<()> {
        match event {
            Event::Visit(visit) => self.on_visit(visit).await,
            Event::Reply(reply) => self.on_reply(reply).await,
            Event::Found(found) => {
                self.linked.looking = false;
                match found {
                    Ok(code) => self.link_to(code).await,
                    Err(e) => self.linked.message = Some(e.to_string()),
                }
                self.publish();
                Ok(())
            }
        }
    }

    async fn on_visit(&mut self, visit: Visit) -> anyhow::Result<()> {
        let Visit {
            link: id,
            from,
            meet,
            answer,
        } = visit;
        let now = now_secs();
        let Some(link) = self.linked.links.get_mut(&id) else {
            return Ok(());
        };
        // Each number counts once: a recorded message is worth nothing. A code
        // works only as long as it shows.
        if meet.n <= link.heard || link.open_until.is_some_and(|until| until < now) {
            return Ok(());
        }
        link.heard = meet.n;
        let (n, read) = (meet.n, meet.read);
        let at = SocketAddr::from((from, meet.port));
        self.hear(&id, at, meet).await?;
        let words = self.words_for(&id, n, Some(read));
        self.linked.take_over.remove(&id);
        let gone = words.gone;
        if answer.send(words).is_ok() && gone {
            self.linked.told.insert(id);
        }
        self.publish();
        Ok(())
    }

    async fn on_reply(&mut self, reply: Reply) -> anyhow::Result<()> {
        let Reply {
            link: id,
            told_gone,
            found,
        } = reply;
        self.linked.calling.remove(&id);
        match found {
            Ok((at, meet)) => {
                self.linked.take_over.remove(&id);
                // It was told that it is unlinked: nothing is left to say.
                if self
                    .linked
                    .links
                    .get(&id)
                    .is_some_and(|l| l.gone_at.is_some())
                {
                    // Unlinked while this call was under way: the next one says so.
                    if !told_gone {
                        return Ok(());
                    }
                    self.linked.forget(&id);
                    return Ok(());
                }
                self.hear(&id, at, meet).await?;
            }
            Err(_) if self.linked.told.contains(&id) => self.linked.forget(&id),
            Err(e) => {
                let missed = self
                    .linked
                    .missed
                    .entry(id.clone())
                    .or_insert_with(|| (0, Instant::now()));
                *missed = (missed.0 + 1, Instant::now());
                let tries = missed.0;
                tracing::debug!(
                    error = format!("{e:#}"),
                    tries,
                    "a linked device didn't answer"
                );
                let new = self.linked.links.get(&id).filter(|l| l.met_at == 0);
                if let Some(name) = new.map(|l| l.name.clone())
                    && tries >= 3
                {
                    self.linked.message = Some(format!(
                        "Couldn't reach {name}. Are both devices on the same Wi-Fi?"
                    ));
                    self.unlink(&id);
                }
            }
        }
        self.publish();
        Ok(())
    }

    /// Takes in what the device linked by `id` said from `at`.
    async fn hear(&mut self, id: &str, at: SocketAddr, meet: Meet) -> anyhow::Result<()> {
        if meet.gone {
            let name = self.linked.links.get(id).map(|l| l.name.clone());
            self.linked.links.links.retain(|l| l.id != id);
            self.linked.heard.remove(id);
            self.linked.hand_out_keys();
            self.linked.unsaved = true;
            if let Some(name) = name {
                self.set_notice(format!("{name} is no longer linked."), None);
            }
            return Ok(());
        }
        let Some(link) = self.linked.links.get_mut(id) else {
            return Ok(());
        };
        let new = link.met_at == 0;
        let day = |secs: u64| secs / 60;
        let now = now_secs();
        self.linked.unsaved |= day(link.met_at) != day(now);
        link.met_at = now;
        link.open_until = None;
        link.name = linked::clean_name(&meet.name);
        if at.port() != 0 && link.addresses.first() != Some(&at) {
            link.addresses.retain(|a| *a != at);
            link.addresses.insert(0, at);
            link.addresses.truncate(4);
            self.linked.unsaved = true;
        }
        let name = link.name.clone();
        self.linked.missed.remove(id);
        self.linked.heard.insert(
            id.to_owned(),
            Heard {
                at: Instant::now(),
                torrents: meet
                    .torrent_port
                    .map(|port| SocketAddr::from((at.ip(), port))),
                playing: meet.playing,
                read: meet.read,
            },
        );
        if new {
            if self.linked.code.as_ref().is_some_and(|c| c.0 == id) {
                self.linked.put_away_code();
            }
            self.linked.message = None;
            self.linked.unsaved = true;
            self.set_notice(format!("Linked with {name}."), None);
        }
        // A message from before this device had read anything of the other's
        // ledger brings none of it along.
        if meet.upto.ledger != 0 && self.private.is_none() {
            self.take_changes(meet.changes).await?;
            if let Some(link) = self.linked.links.get_mut(id)
                && link.read != meet.upto
            {
                link.read = meet.upto;
                self.linked.unsaved = true;
            }
        }
        self.lend(&meet.want).await;
        self.borrow_from(id);
        self.follow_place(id, meet.take_over, &name);
        Ok(())
    }

    async fn take_changes(
        &mut self,
        changes: Vec<crate::device_sync::Change>,
    ) -> anyhow::Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        // What changed here since goes first, so that the later one wins.
        self.linked.stale = true;
        self.settle_ledger();
        let settings = self.library.settings.clone();
        let addons = self.addons.clone();
        let taken = self
            .linked
            .ledger
            .take(changes, &mut self.library, &mut self.addons);
        if taken == 0 {
            return Ok(());
        }
        tracing::info!(taken, "changes from a linked device");
        self.linked.unsaved = true;
        self.dirty = true;
        if self.addons != addons {
            self.save_addons();
        }
        if self.library.settings != settings {
            let theirs = std::mem::replace(&mut self.library.settings, settings);
            self.settings_rev += 1;
            Box::pin(self.use_settings(theirs)).await?;
        }
        Ok(())
    }

    /// Shares the torrents another device is watching for as long as it does,
    /// though they had been shared enough.
    async fn lend(&mut self, want: &[String]) {
        for hash in want {
            let paused = self.library.download(hash).is_none_or(|d| d.paused);
            let Some(loaded) = self.loaded.get(hash).filter(|_| !paused) else {
                continue;
            };
            let handle = loaded.handle.clone();
            let new = self
                .linked
                .lent
                .insert(hash.clone(), Instant::now())
                .is_none();
            if new
                && self.rested.remove(hash).is_some()
                && let Err(e) = self.engine.resume(&handle).await
            {
                tracing::warn!(error = format!("{e:#}"), "sharing with a linked device");
            }
        }
    }

    /// Has what plays here fetched from device `id` too.
    fn borrow_from(&mut self, id: &str) {
        let Some(at) = self.linked.heard.get(id).and_then(|h| h.torrents) else {
            return;
        };
        for hash in self.torrents_wanted() {
            let key = format!("{id}{hash}");
            let told = self.linked.introduced.get(&key);
            if told.is_none_or(|t| t.elapsed() >= Duration::from_secs(15)) {
                self.engine.introduce(&hash, &[at]);
                self.linked.introduced.insert(key, Instant::now());
            }
        }
    }

    /// The viewer went on with the video open here on device `id`: pause when
    /// they said so, and offer its place when they come back.
    fn follow_place(&mut self, id: &str, take_over: bool, name: &str) {
        let paused = self
            .player
            .as_ref()
            .is_none_or(|p| p.state().borrow().paused);
        if take_over && !paused {
            if let Some(player) = &self.player
                && let Err(e) = player.set_paused(true)
            {
                tracing::warn!(error = format!("{e:#}"), "pausing for a linked device");
            }
            self.set_notice(format!("Playing on {name} now."), None);
        } else if !paused {
            return;
        }
        let Some((title, key)) = self.playing_key() else {
            return;
        };
        let profile = &self.library.active_profile;
        let there = self
            .linked
            .heard
            .get(id)
            .and_then(|h| h.playing.as_ref())
            .filter(|p| {
                p.profile == *profile
                    && p.video_key == key
                    && self.title_shared_as(&p.title_id).as_deref() == Some(title.as_str())
            })
            .map(|p| p.position);
        // Closed there since, its place came with the changes.
        let kept = self
            .library
            .title(&title)
            .and_then(|t| t.progress.get(&key))
            .map(|p| p.position_secs);
        let here = self
            .player
            .as_ref()
            .map_or(0.0, |p| p.state().borrow().position);
        if let Some(place) = there.or(kept).filter(|p| (p - here).abs() > SAME_PLACE) {
            self.cast.phone_secs = place;
            self.cast.phone_video = self.playing_token();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::leave::tests::{controller, request};
    use super::*;
    use anyhow::Context as _;

    /// Lets two devices meet until `done`, or fails.
    async fn meet_until(
        a: &mut Controller,
        b: &mut Controller,
        done: impl Fn(&Controller, &Controller) -> bool,
    ) -> anyhow::Result<()> {
        for _ in 0..200 {
            if done(a, b) {
                return Ok(());
            }
            a.tick_linked().await;
            b.tick_linked().await;
            tokio::select! {
                event = a.linked.next() => a.on_linked(event).await?,
                event = b.linked.next() => b.on_linked(event).await?,
                () = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
        let one = |c: &Controller| {
            let l = &c.linked;
            let read: Vec<_> = l.links.links.iter().map(|l| (l.met_at, l.read)).collect();
            let (titles, missed) = (c.library.titles.len(), l.missed.len());
            format!(
                "{titles} titles, {missed} missed, {read:?}, {:?}",
                l.message
            )
        };
        anyhow::bail!("the devices got no further than {} / {}", one(a), one(b))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_phone_carries_on_with_what_the_computer_played() -> anyhow::Result<()> {
        let (home, pocket) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let mut computer = Box::pin(controller(home.path())).await?;
        let mut phone = Box::pin(controller(pocket.path())).await?;
        let profile = "me".to_owned();
        for c in [&mut computer, &mut phone] {
            c.library.active_profile.clone_from(&profile);
        }

        let play = StreamRequest {
            auto_play: true,
            ..request()
        };
        let id = play.title.id.clone();
        computer.library.titles.push(play.title.clone());
        let peer: SocketAddr = "203.0.113.5:6881".parse()?;
        let hash = "08ada5a7a6183aae1e09d831df6748d566095a10";
        computer.library.set_origin(Origin {
            title_id: id.clone(),
            video_key: play.video_key.clone(),
            hash: hash.to_owned(),
            name: "The.Film.1080p".to_owned(),
            link: format!("magnet:?xt=urn:btih:{hash}"),
            file: 0,
            peers: vec![peer],
        });
        computer.library.record_progress_as(
            &profile,
            &id,
            &play.video_key,
            600.0,
            5400.0,
            now_secs(),
        );
        computer.library.settings.subtitle_languages = "ne".to_owned();

        // The code's own addresses may not reach this machine from itself.
        computer.begin_ledger(2);
        computer.open_door().await?;
        let port = computer.linked.door.as_ref().map_or(0, |d| d.port);
        let code = Code::new(
            "Computer",
            false,
            vec![SocketAddr::from(([127, 0, 0, 1], port))],
        )?;
        let until = now_secs() + 60;
        computer.linked.code = Some((code.id.clone(), code.url(), until));
        let link = code.id.clone();
        let url = code.url();
        computer.linked.links.links.push(code.link(Some(until)));
        computer.linked.hand_out_keys();
        phone.link_with("sajilo://title/tt1").await;
        assert!(phone.linked.message.is_some(), "not a code to link with");
        phone.link_with(&url).await;

        meet_until(&mut computer, &mut phone, |_, p| {
            p.library.title(&id).is_some()
        })
        .await
        .context("the film")?;
        assert_eq!(computer.linked_view().code, None, "a code works once");
        let shown = phone.linked_view();
        assert!(shown.devices.len() == 1 && shown.devices[0].here);
        let place = |c: &Controller| {
            let title = c.library.title(&id)?;
            Some(title.progress.get(&play.video_key)?.position_secs)
        };
        assert_eq!(place(&phone), Some(600.0));
        assert_eq!(phone.library.settings.subtitle_languages, "ne");
        let same = phone.same_as_elsewhere(&play);
        assert_eq!(same.map(|c| c.key()), Some(hash.to_owned()));
        assert_eq!(phone.library.origins[0].peers, [peer]);

        // Further on the phone, and the computer knows.
        let (key, at) = (play.video_key.clone(), now_secs() + 1);
        phone
            .library
            .record_progress_as(&profile, &id, &key, 1500.0, 5400.0, at);
        phone.dirty = true;
        meet_until(&mut computer, &mut phone, |c, _| place(c) == Some(1500.0))
            .await
            .context("the new place")?;

        // Unlinked on one, gone from both.
        phone.unlink(&link);
        phone.linked.heard.clear();
        meet_until(&mut computer, &mut phone, |c, p| {
            c.linked.links.links.is_empty() && p.linked.links.links.is_empty()
        })
        .await
        .context("unlinking")?;
        assert!(phone.library.title(&id).is_some(), "what was shared stays");
        Ok(())
    }
}
