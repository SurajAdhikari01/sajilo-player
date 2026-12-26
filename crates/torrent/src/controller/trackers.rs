//! Controller integration for Trakt (`B2`) and Simkl (`B3`): sign-in, and one
//! errand at a time to keep both sides the same.

use std::time::{Duration, Instant};

use crate::library::{TitleKind, now_secs};
use crate::trackers::plan::{self, Errand};
use crate::trackers::{
    Outbox, Pulled, Service, SignedOut, SimklAuth, SlowDown, TraktAuth, simkl, trakt,
};

use super::view::TrackersView;
use super::{CatalogReply, Controller};

/// How often the services are asked for news. Asking is one small request
/// when nothing changed.
const SYNC_EVERY: Duration = Duration::from_secs(15 * 60);
/// The first sync waits until the app has settled.
const FIRST_SYNC: Duration = Duration::from_secs(20);
/// Between two errands: Trakt and Simkl both allow one change a second.
const ERRAND_EVERY: Duration = Duration::from_secs(2);
/// After an error, before trying again.
const RETRY_AFTER: Duration = Duration::from_secs(5 * 60);

/// What an errand brought back, with a renewed Trakt sign-in if there was one.
type Outcome = (
    Option<trakt::TraktToken>,
    anyhow::Result<Option<Box<Pulled>>>,
);

pub(super) enum TrackerReply {
    TraktCode(anyhow::Result<trakt::TraktDeviceCode>),
    TraktToken(anyhow::Result<Option<trakt::TraktToken>>),
    SimklPin(anyhow::Result<simkl::SimklPin>),
    SimklToken(anyhow::Result<Option<String>>),
    Done {
        service: Service,
        errand: Errand,
        outcome: Outcome,
    },
    /// Posters found for titles a service brought in: title id and address.
    Posters(Vec<(String, String)>),
}

/// When one service is due.
struct Due {
    fetch_at: Instant,
    /// The next fetch reads everything again.
    full: bool,
    /// Nothing is asked before this: the service was slow or refused.
    quiet_until: Option<Instant>,
}

/// What the controller remembers between errands.
pub(super) struct Desk {
    working: bool,
    /// The viewer asked for what runs now, so Settings shows it.
    by_hand: bool,
    next_errand: Instant,
    next_poll: Instant,
    /// When the sign-in code on screen stops working.
    code_ends: Instant,
    /// What played at the last look: once it changes, it was left.
    playing: Option<(String, String)>,
    due: [Due; 2],
}

impl Desk {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        let due = || Due {
            fetch_at: now + FIRST_SYNC,
            full: false,
            quiet_until: None,
        };
        Self {
            working: false,
            by_hand: false,
            next_errand: now + FIRST_SYNC,
            next_poll: now,
            code_ends: now,
            playing: None,
            due: [due(), due()],
        }
    }

    const fn start(&mut self, by_hand: bool) {
        self.working = true;
        self.by_hand = by_hand;
    }

    const fn due(&mut self, service: Service) -> &mut Due {
        match service {
            Service::Trakt => &mut self.due[0],
            Service::Simkl => &mut self.due[1],
        }
    }

    fn fetch_now(&mut self, service: Service, full: bool) {
        let now = Instant::now();
        self.next_errand = now;
        let due = self.due(service);
        due.fetch_at = now;
        due.full |= full;
        due.quiet_until = None;
    }

    /// A code is on screen: look every `interval` seconds whether it was
    /// entered.
    fn wait_for_code(&mut self, interval: u64, expires_in: u64) {
        let now = Instant::now();
        self.next_poll = now + Duration::from_secs(interval.clamp(5, 60));
        self.code_ends = now + Duration::from_secs(expires_in.clamp(60, 3600));
    }
}

async fn run_trakt(cid: String, auth: TraktAuth, errand: Errand) -> Outcome {
    let mut session = match trakt::Session::open(cid, auth, now_secs()).await {
        Ok(session) => session,
        Err(e) => return (None, Err(e)),
    };
    let result = match &errand {
        Errand::Fetch { full } => match session.pull(*full).await {
            Ok(pulled) => return (session.renewed, Ok(pulled.map(Box::new))),
            Err(e) => Err(e),
        },
        Errand::Unwatched(items) => session.history(items, false).await,
        Errand::Unlisted(items) => session.watchlist(items, false).await,
        Errand::Watched(items) => {
            let items: Vec<_> = items.iter().map(|(_, _, i)| i.clone()).collect();
            session.history(&items, true).await
        }
        Errand::Listed(items) => {
            let items: Vec<_> = items.iter().map(|(_, i)| i.clone()).collect();
            session.watchlist(&items, true).await
        }
        Errand::Place(item, percent) => session.place(item, *percent).await,
    };
    (session.renewed, result.map(|()| None))
}

async fn run_simkl(cid: String, auth: SimklAuth, errand: Errand) -> anyhow::Result<Option<Pulled>> {
    let session = simkl::Session::open(cid, auth.access_token)?;
    match &errand {
        Errand::Fetch { full } => return session.pull(&auth.last_activity, *full).await,
        Errand::Unwatched(items) => session.history(items, false).await?,
        // Simkl has no way to do this alone, so it is never asked.
        Errand::Unlisted(_) => {}
        Errand::Watched(items) => {
            let items: Vec<_> = items.iter().map(|(_, _, i)| i.clone()).collect();
            session.history(&items, true).await?;
        }
        Errand::Listed(items) => {
            let items: Vec<_> = items.iter().map(|(_, i)| i.clone()).collect();
            session.plan_to_watch(&items).await?;
        }
        Errand::Place(item, percent) => session.place(item, *percent).await?,
    }
    Ok(None)
}

impl Controller {
    pub(super) fn trackers_view(&self) -> TrackersView {
        TrackersView {
            trakt_connected: self
                .library
                .settings
                .trakt
                .as_ref()
                .is_some_and(|t| !t.access_token.is_empty()),
            simkl_connected: self
                .library
                .settings
                .simkl
                .as_ref()
                .is_some_and(|s| !s.access_token.is_empty()),
            trakt_code: self
                .trakt_pending
                .as_ref()
                .map(|c| (c.user_code.clone(), c.verification_url.clone())),
            simkl_code: self
                .simkl_pending
                .as_ref()
                .map(|p| (p.user_code.clone(), p.verification_url.clone())),
            status: self.tracker_status.clone(),
            busy: self.tracker_desk.working && self.tracker_desk.by_hand,
        }
    }

    pub(super) fn start_trakt_auth(&mut self, override_id: &str, override_secret: &str) {
        let Some(cid) = trakt::client_id(override_id) else {
            self.tracker_status =
                Some("Add a Trakt Client ID first (or set SAJILO_TRAKT_CLIENT_ID).".to_owned());
            return;
        };
        let auth = self
            .library
            .settings
            .trakt
            .get_or_insert_with(TraktAuth::default);
        if !override_id.trim().is_empty() {
            override_id.trim().clone_into(&mut auth.client_id);
        }
        if !override_secret.trim().is_empty() {
            override_secret.trim().clone_into(&mut auth.client_secret);
        }
        self.dirty = true;
        self.tracker_desk.start(true);
        self.tracker_status = Some("Requesting Trakt code…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = trakt::start_device_code(&cid).await;
            let _ = tx
                .send(CatalogReply::Tracker(TrackerReply::TraktCode(res)))
                .await;
        });
    }

    pub(super) fn poll_trakt_auth(&mut self) {
        if self.tracker_desk.working {
            return;
        }
        let Some(pending) = self.trakt_pending.clone() else {
            return;
        };
        let (ov_id, ov_sec) = self.library.settings.trakt.as_ref().map_or(("", ""), |t| {
            (t.client_id.as_str(), t.client_secret.as_str())
        });
        let Some(cid) = trakt::client_id(ov_id) else {
            return;
        };
        let sec = trakt::client_secret(ov_sec);
        self.tracker_desk.start(true);
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = trakt::poll_device_token(&cid, &sec, &pending.device_code).await;
            let _ = tx
                .send(CatalogReply::Tracker(TrackerReply::TraktToken(res)))
                .await;
        });
    }

    pub(super) fn start_simkl_auth(&mut self, override_id: &str) {
        let Some(cid) = simkl::client_id(override_id) else {
            self.tracker_status =
                Some("Add a Simkl Client ID first (or set SAJILO_SIMKL_CLIENT_ID).".to_owned());
            return;
        };
        let auth = self
            .library
            .settings
            .simkl
            .get_or_insert_with(SimklAuth::default);
        if !override_id.trim().is_empty() {
            override_id.trim().clone_into(&mut auth.client_id);
        }
        self.dirty = true;
        self.tracker_desk.start(true);
        self.tracker_status = Some("Requesting Simkl PIN…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = simkl::start_pin(&cid).await;
            let _ = tx
                .send(CatalogReply::Tracker(TrackerReply::SimklPin(res)))
                .await;
        });
    }

    pub(super) fn poll_simkl_auth(&mut self) {
        if self.tracker_desk.working {
            return;
        }
        let Some(pending) = self.simkl_pending.clone() else {
            return;
        };
        let ov_id = self
            .library
            .settings
            .simkl
            .as_ref()
            .map_or("", |s| s.client_id.as_str());
        let Some(cid) = simkl::client_id(ov_id) else {
            return;
        };
        self.tracker_desk.start(true);
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = simkl::poll_pin(&cid, &pending.user_code).await;
            let _ = tx
                .send(CatalogReply::Tracker(TrackerReply::SimklToken(res)))
                .await;
        });
    }

    /// "Sync now": everything is read again, and whatever is new goes out.
    pub(super) fn sync_trackers(&mut self) {
        if self.private.is_some() {
            self.tracker_status = Some("Not during a private session.".to_owned());
            return;
        }
        let mine = Service::ALL.map(|s| self.library.tracks(s));
        if mine == [false; 2] {
            self.tracker_status =
                Some("These accounts belong to another profile; switch to it to sync.".to_owned());
            return;
        }
        for service in Service::ALL {
            self.tracker_desk.fetch_now(service, true);
        }
        self.tracker_desk.by_hand = true;
        self.tracker_status = Some("Syncing…".to_owned());
        self.tick_trackers();
    }

    /// Once a second: notes a video that was left, looks whether a sign-in
    /// code was entered, and runs the next errand.
    pub(super) fn tick_trackers(&mut self) {
        let playing = self.playing_key();
        if playing != self.tracker_desk.playing {
            let left = std::mem::replace(&mut self.tracker_desk.playing, playing);
            self.note_left(left);
        }
        if self.tracker_desk.working {
            return;
        }
        let now = Instant::now();
        if (self.trakt_pending.is_some() || self.simkl_pending.is_some())
            && now >= self.tracker_desk.next_poll
        {
            self.tracker_desk.next_poll = now + Duration::from_secs(5);
            if now >= self.tracker_desk.code_ends {
                self.trakt_pending = None;
                self.simkl_pending = None;
                self.tracker_status = Some("The code ran out; connect again.".to_owned());
            } else if self.trakt_pending.is_some() {
                self.poll_trakt_auth();
            } else {
                self.poll_simkl_auth();
            }
            return;
        }
        if now < self.tracker_desk.next_errand || self.private.is_some() {
            return;
        }
        self.tracker_desk.next_errand = now + ERRAND_EVERY;
        for service in Service::ALL {
            let due = self.tracker_desk.due(service);
            if due.quiet_until.is_some_and(|until| now < until) {
                continue;
            }
            let fetch = (now >= due.fetch_at).then_some(due.full);
            plan::drop_places(&mut self.library, service, None);
            if let Some(errand) = plan::next_errand(&self.library, service, fetch)
                && self.run_errand(service, errand)
            {
                return;
            }
        }
        self.tracker_desk.by_hand = false;
    }

    /// The viewer left `video`, or quits while it plays.
    fn note_left(&mut self, video: Option<(String, String)>) {
        if let Some((title, key)) = video
            && self.private.is_none()
        {
            self.library.note_left(&title, &key);
        }
    }

    /// The app is closing: what plays now is left, and sent next time.
    pub(super) fn close_trackers(&mut self) {
        let playing = self.playing_key();
        if playing.is_some() {
            self.note_left(playing);
            self.dirty = true;
        }
    }

    fn run_errand(&mut self, service: Service, errand: Errand) -> bool {
        let settings = &self.library.settings;
        let tx = self.catalog_tx.clone();
        let done = move |outcome, errand| {
            CatalogReply::Tracker(TrackerReply::Done {
                service,
                errand,
                outcome,
            })
        };
        match service {
            Service::Trakt => {
                let Some(auth) = settings.trakt.clone() else {
                    return false;
                };
                let Some(cid) = trakt::client_id(&auth.client_id) else {
                    return false;
                };
                tokio::spawn(async move {
                    let outcome = run_trakt(cid, auth, errand.clone()).await;
                    let _closed_receiver_is_fine = tx.send(done(outcome, errand)).await;
                });
            }
            Service::Simkl => {
                let Some(auth) = settings.simkl.clone() else {
                    return false;
                };
                let Some(cid) = simkl::client_id(&auth.client_id) else {
                    return false;
                };
                tokio::spawn(async move {
                    let result = run_simkl(cid, auth, errand.clone()).await;
                    let outcome = (None, result.map(|p| p.map(Box::new)));
                    let _closed_receiver_is_fine = tx.send(done(outcome, errand)).await;
                });
            }
        }
        self.tracker_desk.working = true;
        true
    }

    pub(super) fn handle_tracker_reply(&mut self, reply: TrackerReply) {
        if let TrackerReply::Posters(found) = reply {
            self.add_posters(found);
            return;
        }
        self.tracker_desk.working = false;
        match reply {
            TrackerReply::TraktCode(Ok(code)) => {
                self.tracker_desk
                    .wait_for_code(code.interval, code.expires_in);
                self.tracker_status = Some(format!(
                    "Open {} and enter {}",
                    code.verification_url, code.user_code
                ));
                self.trakt_pending = Some(code);
            }
            TrackerReply::SimklPin(Ok(pin)) => {
                self.tracker_desk
                    .wait_for_code(pin.interval, pin.expires_in);
                self.tracker_status = Some(format!(
                    "Open {} and enter {}",
                    pin.verification_url, pin.user_code
                ));
                self.simkl_pending = Some(pin);
            }
            TrackerReply::TraktToken(Ok(Some(token))) => {
                let profile = self.library.active_profile.clone();
                let auth = self
                    .library
                    .settings
                    .trakt
                    .get_or_insert_with(TraktAuth::default);
                token.store(auth, now_secs());
                auth.profile = profile;
                auth.last_activity = String::new();
                auth.outbox = Outbox::default();
                self.trakt_pending = None;
                self.signed_in(Service::Trakt);
            }
            TrackerReply::SimklToken(Ok(Some(token))) => {
                let profile = self.library.active_profile.clone();
                let auth = self
                    .library
                    .settings
                    .simkl
                    .get_or_insert_with(SimklAuth::default);
                auth.access_token = token;
                auth.profile = profile;
                auth.last_activity = String::new();
                auth.outbox = Outbox::default();
                self.simkl_pending = None;
                self.signed_in(Service::Simkl);
            }
            // Not entered yet: the code stays on screen.
            TrackerReply::TraktToken(Ok(None))
            | TrackerReply::SimklToken(Ok(None))
            | TrackerReply::Posters(_) => {}
            TrackerReply::TraktCode(Err(e)) | TrackerReply::SimklPin(Err(e)) => {
                self.tracker_status = Some(crate::plain::why(&e));
            }
            TrackerReply::TraktToken(Err(e)) => self.sign_in_failed(Service::Trakt, &e),
            TrackerReply::SimklToken(Err(e)) => self.sign_in_failed(Service::Simkl, &e),
            TrackerReply::Done {
                service,
                errand,
                outcome: (renewed, result),
            } => {
                // First of all: the old sign-in no longer works.
                if let Some(token) = renewed
                    && let Some(auth) = self.library.settings.trakt.as_mut()
                    && !auth.access_token.is_empty()
                {
                    token.store(auth, now_secs());
                    self.dirty = true;
                }
                self.errand_done(service, &errand, result);
            }
        }
    }

    fn signed_in(&mut self, service: Service) {
        self.library.forget_tracker(service);
        self.tracker_desk.fetch_now(service, true);
        self.tracker_desk.by_hand = true;
        self.tracker_status = Some(format!("Connected to {}. Syncing…", service.name()));
        self.dirty = true;
    }

    /// A code that was refused is gone; without an answer it is asked again.
    fn sign_in_failed(&mut self, service: Service, e: &anyhow::Error) {
        if e.is::<SlowDown>() || e.chain().any(<dyn std::error::Error>::is::<reqwest::Error>) {
            tracing::debug!(service = service.name(), error = %e, "asking about a sign-in code");
            return;
        }
        match service {
            Service::Trakt => self.trakt_pending = None,
            Service::Simkl => self.simkl_pending = None,
        }
        self.tracker_status = Some(crate::plain::why(e));
    }

    fn errand_done(
        &mut self,
        service: Service,
        errand: &Errand,
        result: anyhow::Result<Option<Box<Pulled>>>,
    ) {
        let now = Instant::now();
        // Another profile, a private session or a disconnect came in between:
        // nothing of this belongs to who is watching now.
        if self.private.is_some() || !self.library.tracks(service) {
            self.tracker_desk
                .fetch_now(service, service == Service::Trakt);
            return;
        }
        let pulled = match result {
            Ok(pulled) => pulled,
            Err(e) => {
                self.errand_failed(service, errand, &e);
                return;
            }
        };
        self.dirty = true;
        plan::sent(&mut self.library, service, errand);
        match errand {
            Errand::Fetch { .. } => {
                let due = self.tracker_desk.due(service);
                due.fetch_at = now + SYNC_EVERY;
                due.full = false;
                let videos = pulled.map_or(0, |p| self.apply_pulled(service, &p));
                if self.tracker_desk.by_hand || videos > 0 {
                    let name = service.name();
                    self.tracker_status = Some(match videos {
                        0 => format!("{name} is up to date."),
                        1 => format!("{name}: 1 video updated."),
                        n => format!("{name}: {n} videos updated."),
                    });
                }
            }
            Errand::Place(item, _) => {
                plan::drop_places(&mut self.library, service, Some(item));
            }
            _ => tracing::info!(service = service.name(), "sent what was watched"),
        }
    }

    fn errand_failed(&mut self, service: Service, errand: &Errand, e: &anyhow::Error) {
        tracing::warn!(
            service = service.name(),
            error = format!("{e:#}"),
            "tracker sync"
        );
        self.tracker_status = Some(format!("{}: {}", service.name(), crate::plain::why(e)));
        let wait = match e.downcast_ref::<SlowDown>() {
            Some(SlowDown(secs)) => Duration::from_secs((*secs).clamp(5, 3600)),
            None => RETRY_AFTER,
        };
        if e.is::<SignedOut>() {
            match service {
                Service::Trakt => {
                    if let Some(auth) = &mut self.library.settings.trakt {
                        auth.access_token.clear();
                        auth.refresh_token.clear();
                    }
                }
                Service::Simkl => {
                    if let Some(auth) = &mut self.library.settings.simkl {
                        auth.access_token.clear();
                    }
                }
            }
            self.dirty = true;
            return;
        }
        let due = self.tracker_desk.due(service);
        due.quiet_until = Some(Instant::now() + wait);
        // The answer got lost, perhaps after the plays were added: look what
        // is there before sending them again. Simkl ignores repeats itself.
        if matches!(errand, Errand::Watched(_)) && service == Service::Trakt {
            due.fetch_at = Instant::now();
            due.full = true;
        }
        // A full watchlist mustn't hold up the rest.
        if let Errand::Listed(_) = errand {
            plan::sent(&mut self.library, service, errand);
            due.quiet_until = None;
        }
    }

    fn apply_pulled(&mut self, service: Service, pulled: &Pulled) -> usize {
        let applied = plan::apply(&mut self.library, service, pulled);
        let mark = pulled.activity.clone();
        match service {
            Service::Trakt => {
                if let Some(auth) = &mut self.library.settings.trakt {
                    auth.last_activity = mark;
                }
            }
            Service::Simkl => {
                if let Some(auth) = &mut self.library.settings.simkl {
                    auth.last_activity = mark;
                }
            }
        }
        tracing::info!(
            service = service.name(),
            videos = applied.videos,
            new_titles = applied.new_titles,
            "tracker sync complete"
        );
        self.fetch_posters(applied.without_poster);
        applied.videos
    }

    /// Looks up posters for titles another service brought in: title id, kind
    /// and `TMDB` id.
    pub(super) fn fetch_posters(&self, wanted: Vec<(String, TitleKind, u64)>) {
        let Some(key) = crate::metadata::tmdb_key(&self.library.settings.tmdb_api_key) else {
            return;
        };
        if wanted.is_empty() {
            return;
        }
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let found = crate::stremio_import::look_up(wanted, |(id, kind, tmdb)| {
                let key = key.clone();
                async move {
                    let poster = crate::metadata::poster(&key, kind, tmdb).await;
                    Some((id, poster.ok()??))
                }
            })
            .await;
            let reply = CatalogReply::Tracker(TrackerReply::Posters(found));
            let _closed_receiver_is_fine = tx.send(reply).await;
        });
    }

    fn add_posters(&mut self, found: Vec<(String, String)>) {
        for (id, poster) in found {
            if let Some(title) = self.library.title_mut(&id) {
                let name = title.name.clone();
                let meta = title
                    .metadata
                    .get_or_insert_with(|| crate::metadata::Metadata {
                        title: name,
                        ..crate::metadata::Metadata::default()
                    });
                meta.poster_url.get_or_insert(poster);
                self.dirty = true;
            }
        }
    }
}
