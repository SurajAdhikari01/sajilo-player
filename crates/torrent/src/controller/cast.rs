//! LAN casting controller logic: Chromecast (mDNS) and DLNA (SSDP) discovery
//! and playback, and two-way progress sync between the TV/mobile web player
//! and `library.json`.
//!
//! A cast is a [`CastJob`] of its own, apart from what the player here has
//! loaded, so the viewer can watch the same video or another one meanwhile.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context as _;

use crate::cast::Volume;
use crate::cast::chromecast::{self, ChromecastDevice};
use crate::cast::dlna::{self, DlnaDevice, PositionInfo};
use crate::cast::orders::Video;
use crate::cast::subtitle::{self, Choice};
use crate::cast::web_player::{ProgressUpdate, WebPlayerParams};
use crate::engine::Engine;
use crate::library::now_secs;
use crate::stream_server::{self, LanServer};

use super::view::{CastControlAction, CastDeviceView, CastSubtitles};
use super::{CatalogReply, Controller, episode_label};

/// Chromecasts are listed with this before their id, so they can't be taken
/// for a DLNA device's UDN.
const CHROMECAST_PREFIX: &str = "chromecast:";

/// Position checks in a row that must find a TV stopped before the cast is
/// over: they also say so for a moment while loading.
const STOPPED_CHECKS: u8 = 3;

/// The same for a TV that hasn't begun yet, which may take its time.
const STOPPED_CHECKS_BEFORE: u8 = 10;

/// How long the TV waits for subtitles before it starts without them.
const SUBTITLE_WAIT: Duration = Duration::from_secs(4);

/// How long a device may take to jump to where the video should start.
const SETTLE: Duration = Duration::from_secs(12);

/// What casting work done in the background reports.
pub(super) enum CastReply {
    Discovered(anyhow::Result<Vec<DlnaDevice>>, Vec<ChromecastDevice>),
    /// What became of the order with this number to start a DLNA TV.
    Started(u64, anyhow::Result<()>),
    Position(anyhow::Result<PositionInfo>),
    /// An order the device refused, in words for the viewer.
    Error(String),
    Volume(Volume),
    /// The device was asked to be this loud.
    VolumeSet(Volume, anyhow::Result<()>),
    ChromecastStarted(String, anyhow::Result<chromecast::Session>),
    ChromecastEvent(String, chromecast::Event),
    /// The subtitles of this [`CastJob::round`] took their time: play without
    /// them for now.
    Waited(u64),
    /// The subtitles of this [`CastJob::round`] are ready to send.
    Subtitles(u64, anyhow::Result<PathBuf>),
}

/// The device being cast to.
pub(super) enum ActiveCast {
    Dlna(DlnaDevice),
    /// `session` arrives once the device has loaded the video.
    Chromecast {
        device: ChromecastDevice,
        session: Option<chromecast::Session>,
    },
}

/// Volume changes on their way to a DLNA TV: one at a time, and only the
/// latest after that, so a drag doesn't queue up dozens.
#[derive(Default)]
pub(super) struct VolumeLink {
    busy: bool,
    want: Option<Volume>,
    changed: Option<Instant>,
}

/// What plays on the TV, for the remote.
struct About {
    name: String,
    detail: Option<String>,
    backdrop: Option<String>,
    poster: Option<String>,
}

impl About {
    /// "Show — episode", or a film's name.
    fn full(&self) -> String {
        self.detail.as_ref().map_or_else(
            || self.name.clone(),
            |detail| format!("{} — {detail}", self.name),
        )
    }
}

/// The video on the TV.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// A file of a torrent.
    Download(String, usize),
    /// A stream or a file of the viewer's: its title, episode and where it is.
    Direct {
        title: String,
        key: String,
        url: String,
    },
}

impl Source {
    /// Matches [`Controller::playing_token`].
    fn token(&self) -> String {
        match self {
            Self::Download(show, file) => format!("{show}#{file}"),
            Self::Direct { title, key, .. } => format!("{title}#{key}"),
        }
    }
}

/// One cast, from the first video to the last.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about the TV"
)]
pub(super) struct CastJob {
    source: Source,
    title: String,
    /// Whose place in it is saved.
    profile: String,
    /// What the player here had loaded when casting took over from it, while
    /// it still stands aside for the TV.
    cover: Option<String>,
    /// Where the video starts.
    start: f64,
    /// The device was given the video.
    sent: bool,
    /// It has to be given again, once the device has answered.
    resend: bool,
    /// Subtitles wanted on the TV and their delay.
    wanted: (Choice, f64),
    /// A change seen once; it counts when the next look agrees, so dragging
    /// the delay doesn't restart the TV at every step.
    changing: Option<(Choice, f64)>,
    /// Counts changes of subtitles, so a late answer for old ones is ignored.
    round: u64,
    /// The subtitles, ready to serve.
    subtitles: Option<PathBuf>,
    /// The TV has subtitles now.
    subtitled: bool,
    /// Checks in a row that found the TV stopped.
    stopped: u8,
    /// It has played since it was last given the video.
    played: bool,
    /// When it was last given the video, and from where.
    sent_at: (Instant, f64),
    /// A DLNA TV was told to start and hasn't answered yet; until then it may
    /// still say what the last video did.
    starting: bool,
    /// Times it was asked again to jump to where the video starts.
    jumps: u8,
    /// It got to where the video starts. From then on a jump is the viewer's,
    /// from the TV's own remote, and is left alone.
    there: bool,
    /// When the message on the remote came up.
    error_at: Option<Instant>,
}

/// Both kinds of device as the viewer sees them, Chromecasts first.
fn device_views(chromecasts: &[ChromecastDevice], dlna: &[DlnaDevice]) -> Vec<CastDeviceView> {
    chromecasts
        .iter()
        .map(chromecast_view)
        .chain(dlna.iter().map(dlna_view))
        .collect()
}

fn chromecast_view(device: &ChromecastDevice) -> CastDeviceView {
    CastDeviceView {
        udn: format!("{CHROMECAST_PREFIX}{}", device.id),
        friendly_name: device.name.clone(),
        chromecast: true,
    }
}

fn dlna_view(device: &DlnaDevice) -> CastDeviceView {
    CastDeviceView {
        udn: device.udn.clone(),
        friendly_name: device.friendly_name.clone(),
        chromecast: false,
    }
}

impl Controller {
    /// Ensures the opt-in LAN server is running and returns its watch URL.
    pub(super) async fn ensure_lan_server(&mut self) -> anyhow::Result<()> {
        if self.lan_server.is_none() {
            let server = stream_server::start_lan(
                self.engine.clone(),
                Some(self.home_sessions_path.clone()),
                self.home_reports_tx.clone(),
            )
            .await?;
            self.cast.watch_url = Some(server.watch_url());
            self.lan_server = Some(server);
        }
        self.refresh_lan_watch();
        Ok(())
    }

    /// Updates the LAN web player session to match what is currently playing.
    pub(super) fn refresh_lan_watch(&mut self) {
        let Some(server) = &self.lan_server else {
            self.cast.watch_url = None;
            return;
        };
        let media = self.source_here().and_then(|source| {
            let url = self.cast_url(server, &source, false)?;
            Some((source, url))
        });
        let Some((source, stream_url)) = media else {
            server.set_watch_session(None, None);
            self.cast.watch_url = None;
            return;
        };
        let vtt_url = match subtitle::choose(&self.file.tracks, false) {
            Choice::Read { source, .. } => Some(source),
            _ => self.bundled_subtitle(&source),
        }
        .map(|file| server.register_subtitle("phone", &file).1);
        let params = WebPlayerParams {
            title: self.about(&source).full(),
            subtitle_label: Some("Subtitles".to_owned()),
            stream_url,
            vtt_url,
            progress_url: server.progress_url(),
            start_secs: self.source_position(&source),
        };
        server.set_watch_session(Some(params), Some(self.cast_progress_tx.clone()));
        self.cast.watch_url = Some(server.watch_url());
    }

    /// What the player here has loaded.
    fn source_here(&self) -> Option<Source> {
        if let Some((show, file)) = &self.playing {
            return Some(Source::Download(show.clone(), *file));
        }
        let (title, key) = self.playing_direct.clone()?;
        let url = self.playing_direct_url.clone()?;
        Some(Source::Direct { title, key, url })
    }

    /// The address a device plays `source` from. Files, addresses only this
    /// computer can open and, for TVs that can't do HTTPS, web links go
    /// through the LAN server.
    fn cast_url(&self, server: &LanServer, source: &Source, plain_http: bool) -> Option<String> {
        match source {
            Source::Download(show, file) => {
                let loaded = self.loaded.get(show)?;
                let video = loaded.videos.iter().find(|v| v.file_id == *file)?;
                Some(server.stream_url(loaded.handle.id(), *file, &video.path))
            }
            Source::Direct { url, .. } if needs_relay(url, plain_http) => {
                Some(server.register_media(url))
            }
            Source::Direct { url, .. } => Some(url.clone()),
        }
    }

    /// What `source` is called, and its artwork.
    fn about(&self, source: &Source) -> About {
        let (title, key, fallback) = match source {
            Source::Download(show, file) => {
                let download = self.library.download(show);
                (
                    self.library.title_of(show),
                    download.map(|d| d.video_key(*file)).unwrap_or_default(),
                    download.map_or(show, |d| &d.name),
                )
            }
            Source::Direct { title, key, .. } => (self.library.title(title), key.clone(), title),
        };
        let meta = title.and_then(|t| t.metadata.as_ref());
        let detail = crate::library::parse_episode_key(&key).map(|(season, number)| {
            let label = episode_label(&key);
            meta.and_then(|m| m.episode(season, number))
                .filter(|e| !e.name.is_empty())
                .map_or_else(|| label.clone(), |e| format!("{label} · {}", e.name))
        });
        About {
            name: title.map_or_else(|| fallback.clone(), |t| t.name.clone()),
            detail,
            backdrop: meta.and_then(|m| m.backdrop_url.clone()),
            poster: meta.and_then(|m| m.poster_url.clone()),
        }
    }

    /// Where the player here is in `source`, or where it was left.
    fn source_position(&self, source: &Source) -> f64 {
        let here = (self.playing_token() == Some(source.token()))
            .then(|| {
                self.player
                    .as_ref()
                    .and_then(crate::player::Player::time_pos)
            })
            .flatten();
        let saved = || {
            match source {
                Source::Download(show, file) => self.library.progress(show, *file),
                Source::Direct { title, key, .. } => {
                    self.library.title(title).and_then(|t| t.progress.get(key))
                }
            }
            .and_then(|p| p.resume_from(self.library.settings.watched_threshold))
        };
        here.or_else(saved).unwrap_or(0.0)
    }

    /// The subtitle file that came with the video, in the viewer's languages
    /// if there is one.
    fn bundled_subtitle(&self, source: &Source) -> Option<String> {
        let Source::Download(show, file) = source else {
            return None;
        };
        let loaded = self.loaded.get(show)?;
        let languages = &self.library.settings.subtitle_languages;
        let best = loaded
            .subtitles
            .get(file)?
            .iter()
            .min_by_key(|s| crate::subtitles::bundled_rank(&s.path, languages))?;
        Some(stream_server::url(
            self.stream_addr,
            loaded.handle.id(),
            best.file_id,
            &best.path,
        ))
    }

    pub(super) async fn discover_cast_devices(&mut self) -> anyhow::Result<()> {
        self.ensure_lan_server().await?;
        self.cast.discovering = true;
        self.cast.error = None;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let (found, chromecasts) = tokio::join!(
                dlna::discover(Duration::from_secs(4)),
                chromecast::discover(Duration::from_secs(5)),
            );
            let chromecasts = chromecasts.unwrap_or_else(|e| {
                tracing::warn!(error = format!("{e:#}"), "Chromecast discovery");
                Vec::new()
            });
            let _closed = tx
                .send(CatalogReply::Cast(CastReply::Discovered(
                    found,
                    chromecasts,
                )))
                .await;
        });
        Ok(())
    }

    pub(super) fn on_cast_reply(&mut self, reply: CastReply) {
        match reply {
            CastReply::Discovered(found, chromecasts) => {
                self.on_cast_discovered(found, chromecasts);
            }
            CastReply::Started(order, result) => self.on_cast_started(order, result),
            CastReply::Position(info) => self.on_cast_position(info),
            CastReply::Error(err) => self.say_on_remote(err),
            CastReply::Volume(volume) => self.on_cast_volume(volume),
            CastReply::VolumeSet(volume, result) => self.on_volume_set(volume, result),
            CastReply::ChromecastStarted(id, session) => self.on_chromecast_started(&id, session),
            CastReply::ChromecastEvent(id, event) => self.on_chromecast_event(&id, event),
            CastReply::Waited(round) => {
                if self
                    .cast_job
                    .as_ref()
                    .is_some_and(|j| j.round == round && !j.sent)
                {
                    self.send_cast();
                }
            }
            CastReply::Subtitles(round, file) => self.on_cast_subtitles(round, file),
        }
    }

    fn on_cast_started(&mut self, order: u64, result: anyhow::Result<()>) {
        if !self.cast_orders.is_latest(order) {
            return;
        }
        if let Some(job) = &mut self.cast_job {
            job.starting = false;
        }
        if let Err(e) = result {
            tracing::warn!(error = format!("{e:#}"), "casting to a TV");
            // It may have begun all the same, with nothing here to control it.
            self.stop_active_cast();
            let message = "The TV didn't start the video. Try casting again.";
            self.end_cast(Some(message.to_owned()));
            self.last_error = Some(message.to_owned());
        }
    }

    fn on_cast_discovered(
        &mut self,
        found: anyhow::Result<Vec<DlnaDevice>>,
        chromecasts: Vec<ChromecastDevice>,
    ) {
        self.cast.discovering = false;
        let devices = found.unwrap_or_else(|e| {
            tracing::warn!(error = format!("{e:#}"), "TV search");
            if chromecasts.is_empty() {
                self.cast.error = Some(crate::cast::search_error_message(&e));
            }
            Vec::new()
        });
        self.cast.devices = device_views(&chromecasts, &devices);
        self.cast_devices = devices;
        self.chromecasts = chromecasts;
    }

    /// Casts what plays here, or moves the running cast when nothing does.
    pub(super) async fn cast_to_device(&mut self, udn: &str) -> anyhow::Result<()> {
        self.ensure_lan_server().await?;
        let (active, view) = if let Some(id) = udn.strip_prefix(CHROMECAST_PREFIX) {
            let device = self.chromecasts.iter().find(|d| d.id == id).cloned();
            let device =
                device.context("that TV isn't there any more. Check it is on, then look again")?;
            let view = chromecast_view(&device);
            let session = None;
            (ActiveCast::Chromecast { device, session }, view)
        } else {
            let device = self.cast_devices.iter().find(|d| d.udn == udn).cloned();
            let device =
                device.context("that TV isn't there any more. Check it is on, then look again")?;
            let view = dlna_view(&device);
            (ActiveCast::Dlna(device), view)
        };
        let moved = self.cast_job.take();
        let (source, cover) = match (self.source_here(), moved.as_ref()) {
            (Some(source), _) => (source, self.playing_token()),
            (None, Some(job)) => (job.source.clone(), None),
            (None, None) => anyhow::bail!("nothing is playing to cast"),
        };
        // The TV is further along than the player here, which stood aside.
        let start = if moved.is_some_and(|job| job.source == source) {
            self.cast.position_secs
        } else {
            self.source_position(&source)
        };
        self.stop_active_cast();
        if let Some(player) = &self.player {
            let _ = player.set_paused(true);
        }
        self.cast.error = None;
        self.cast.volume = None;
        self.cast_volume = VolumeLink::default();
        self.cast.active_device = Some(view);
        self.cast_active = Some(active);
        self.cast_profile = Some(self.library.active_profile.clone());
        self.last_cast_poll = Instant::now();
        self.begin_cast(source, cover, start);
        Ok(())
    }

    /// Gives the chosen device `source`, once its subtitles are ready.
    fn begin_cast(&mut self, source: Source, cover: Option<String>, start: f64) {
        let about = self.about(&source);
        let title = about.full();
        // The next episode is still for whoever cast the first.
        let profile = self
            .cast_profile
            .clone()
            .unwrap_or_else(|| self.library.active_profile.clone());
        self.cast.title = about.name;
        self.cast.detail = about.detail;
        self.cast.backdrop_url = about.backdrop;
        self.cast.poster_url = about.poster;
        self.cast.has_next = self.cast_next(&source).is_some();
        self.cast.position_secs = start;
        self.cast.duration_secs = 0.0;
        self.cast.paused = false;
        self.cast_round += 1;
        self.cast_job = Some(CastJob {
            source,
            title,
            profile,
            cover,
            start,
            sent: false,
            resend: false,
            wanted: (Choice::Off, 0.0),
            changing: None,
            round: self.cast_round,
            subtitles: None,
            subtitled: false,
            stopped: 0,
            played: false,
            sent_at: (Instant::now(), start),
            starting: false,
            jumps: 0,
            there: false,
            error_at: None,
        });
        let wanted = self.wanted_subtitles();
        self.set_cast_subtitles(wanted);
    }

    /// The subtitles the TV should show: what is picked in the player while it
    /// holds the same video, else what came with the video.
    fn wanted_subtitles(&self) -> (Choice, f64) {
        let Some(job) = &self.cast_job else {
            return (Choice::Off, 0.0);
        };
        if job.cover.is_some() && self.playing_token() == Some(job.source.token()) {
            let complete = match &job.source {
                Source::Download(show, file) => self.download_complete(show, *file),
                Source::Direct { .. } => true,
            };
            let delay = self.subtitle_delay();
            return (subtitle::choose(&self.file.tracks, complete), delay);
        }
        if job.sent {
            return job.wanted.clone();
        }
        let bundled = self
            .bundled_subtitle(&job.source)
            .map_or(Choice::Off, |source| Choice::Read {
                source,
                label: "Subtitles".to_owned(),
            });
        (bundled, 0.0)
    }

    fn download_complete(&self, show: &str, file: usize) -> bool {
        self.loaded.get(show).is_some_and(|l| {
            let have = Engine::stats(&l.handle).file_progress.get(file).copied();
            l.videos
                .iter()
                .find(|v| v.file_id == file)
                .is_some_and(|v| v.len > 0 && have.unwrap_or(0) >= v.len)
        })
    }

    /// Follows the subtitles picked in the player; called every second.
    fn follow_subtitles(&mut self) {
        let playing = self.playing_token();
        if let Some(job) = &mut self.cast_job
            && job.cover.is_some()
            && job.cover != playing
        {
            // The viewer went on to something else here; the TV keeps going.
            job.cover = None;
        }
        let wanted = self.wanted_subtitles();
        let Some(job) = &mut self.cast_job else {
            return;
        };
        if same(&wanted, &job.wanted) {
            job.changing = None;
        } else if job.changing.as_ref().is_some_and(|c| same(c, &wanted)) {
            job.changing = None;
            self.set_cast_subtitles(wanted);
        } else {
            job.changing = Some(wanted);
        }
    }

    /// Prepares `wanted` for the TV and sends the video (again) when that is
    /// done, or right away when there's nothing to wait for.
    fn set_cast_subtitles(&mut self, wanted: (Choice, f64)) {
        let Some(job) = &mut self.cast_job else {
            return;
        };
        self.cast_round += 1;
        job.round = self.cast_round;
        job.wanted.clone_from(&wanted);
        job.subtitles = None;
        let (choice, delay) = wanted;
        let (from, inside, label) = match choice {
            Choice::Off => {
                self.cast.subtitles = CastSubtitles::Off;
                return self.send_unless_plain();
            }
            Choice::Waiting { label, language } => {
                self.cast.subtitles = CastSubtitles::Waiting(label);
                self.fetch_subtitles_for_cast(&language);
                return self.send_unless_plain();
            }
            Choice::Picture { label, language } => {
                self.cast.subtitles =
                    CastSubtitles::Failed(format!("{label} are pictures, which TVs can't show"));
                self.fetch_subtitles_for_cast(&language);
                return self.send_unless_plain();
            }
            Choice::Read { source, label } => (Some(source), None, label),
            Choice::Inside { index, label } => (self.active_media_source(), Some(index), label),
        };
        let round = self.cast_round;
        self.cast.subtitles = CastSubtitles::Preparing(label);
        let to = self.subtitles_dir.join("cast").join(format!("{round}.srt"));
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let ready = match from {
                Some(from) => subtitle::prepare(&from, inside, delay, &to).await,
                None => Err(anyhow::anyhow!("the video isn't open any more")),
            };
            let _closed = tx
                .send(CatalogReply::Cast(CastReply::Subtitles(
                    round,
                    ready.map(|()| to),
                )))
                .await;
        });
        // Taking them out of a long video reads all of it: play meanwhile.
        if inside.is_some() {
            let tx = self.catalog_tx.clone();
            tokio::spawn(async move {
                tokio::time::sleep(SUBTITLE_WAIT).await;
                let _closed = tx.send(CatalogReply::Cast(CastReply::Waited(round))).await;
            });
        }
    }

    /// Sends the video if the device hasn't got it, or has it with subtitles
    /// that are no longer wanted.
    fn send_unless_plain(&mut self) {
        if self
            .cast_job
            .as_ref()
            .is_some_and(|j| !j.sent || j.subtitled)
        {
            self.send_cast();
        }
    }

    fn on_cast_subtitles(&mut self, round: u64, file: anyhow::Result<PathBuf>) {
        let Some(job) = self.cast_job.as_mut().filter(|j| j.round == round) else {
            return;
        };
        match file {
            Ok(path) => {
                job.subtitles = Some(path);
                let label = match &self.cast.subtitles {
                    CastSubtitles::Preparing(label) => label.clone(),
                    _ => "Subtitles".to_owned(),
                };
                self.cast.subtitles = CastSubtitles::On(label);
                self.send_cast();
            }
            Err(e) => {
                tracing::warn!(error = format!("{e:#}"), "subtitles for the TV");
                self.cast.subtitles =
                    CastSubtitles::Failed("These subtitles couldn't be read".to_owned());
                self.send_unless_plain();
            }
        }
    }

    /// Gives the device the video with the subtitles that are ready, from the
    /// start point the first time and from where it is after that.
    fn send_cast(&mut self) {
        let (Some(job), Some(server), Some(active)) =
            (&mut self.cast_job, &self.lan_server, &self.cast_active)
        else {
            return;
        };
        if let ActiveCast::Chromecast { session: None, .. } = active
            && job.sent
        {
            job.resend = true;
            return;
        }
        let again = job.sent;
        let start = if again {
            self.cast.position_secs
        } else {
            job.start
        };
        job.sent = true;
        job.resend = false;
        job.stopped = 0;
        job.played = false;
        job.sent_at = (Instant::now(), start);
        job.there = false;
        job.jumps = 0;
        job.starting = matches!(active, ActiveCast::Dlna(_));
        job.subtitled = job.subtitles.is_some();
        let name = format!("tv-{}", job.round);
        let subtitles = job
            .subtitles
            .as_ref()
            .map(|p| server.register_subtitle(&name, &p.to_string_lossy()));
        server.set_caption(subtitles.as_ref().map(|(srt, _)| srt.clone()));
        let title = job.title.clone();
        let source = job.source.clone();
        let plain = matches!(active, ActiveCast::Dlna(_));
        let Some(url) = self
            .lan_server
            .as_ref()
            .and_then(|s| self.cast_url(s, &source, plain))
        else {
            self.end_cast(Some("That video isn't ready to cast yet.".to_owned()));
            return;
        };
        let tx = self.catalog_tx.clone();
        match &self.cast_active {
            Some(ActiveCast::Dlna(device)) => {
                let control_url = device.control_url.clone();
                let video = Video {
                    url,
                    title,
                    subtitles: subtitles.map(|(srt, _)| srt),
                    start,
                };
                let orders = Arc::clone(&self.cast_orders);
                let order = orders.next();
                tokio::spawn(async move {
                    let result = orders.start(order, &control_url, &video).await;
                    let _closed = tx
                        .send(CatalogReply::Cast(CastReply::Started(order, result)))
                        .await;
                });
            }
            Some(ActiveCast::Chromecast { device, session }) => {
                let media = chromecast::Media {
                    url,
                    title,
                    subtitles: subtitles.map(|(_, vtt)| vtt),
                    start,
                };
                if let Some(session) = session {
                    session.send(chromecast::Control::Load(media));
                } else {
                    start_chromecast(device.clone(), media, tx);
                }
            }
            None => {}
        }
    }

    fn on_chromecast_started(&mut self, id: &str, started: anyhow::Result<chromecast::Session>) {
        let Some(ActiveCast::Chromecast { device, session }) = &mut self.cast_active else {
            return;
        };
        if device.id != id {
            return;
        }
        match started {
            Ok(started) => {
                *session = Some(started);
                if self.cast_job.as_ref().is_some_and(|j| j.resend) {
                    self.send_cast();
                }
            }
            Err(e) => self.end_cast(Some(format!("{e:#}"))),
        }
    }

    fn on_chromecast_event(&mut self, id: &str, event: chromecast::Event) {
        if !matches!(&self.cast_active, Some(ActiveCast::Chromecast { device, .. }) if device.id == id)
        {
            return;
        }
        match event {
            chromecast::Event::Status(status) => {
                let duration = status.duration.unwrap_or(self.cast.duration_secs);
                self.cast.duration_secs = duration;
                self.cast.paused = status.paused;
                self.on_device_at(status.position, duration);
            }
            chromecast::Event::Volume(volume) => self.on_cast_volume(volume),
            chromecast::Event::Ended(why) => {
                if let Some(ActiveCast::Chromecast { session, .. }) = &mut self.cast_active {
                    *session = None;
                }
                self.on_cast_over(why);
            }
        }
    }

    /// Stops whatever is being cast to, without resuming locally.
    fn stop_active_cast(&mut self) {
        match self.cast_active.take() {
            Some(ActiveCast::Dlna(device)) => {
                let orders = Arc::clone(&self.cast_orders);
                // Ends a start still on its way.
                orders.next();
                tokio::spawn(async move { orders.stop(&device.control_url).await });
            }
            // Dropping the session stops it.
            Some(ActiveCast::Chromecast { .. }) | None => {}
        }
    }

    /// Forgets the cast, whose device has already stopped.
    fn end_cast(&mut self, why: Option<String>) {
        self.cast.error = why;
        self.cast.active_device = None;
        self.cast.volume = None;
        self.cast.subtitles = CastSubtitles::Off;
        self.cast_active = None;
        self.cast_job = None;
    }

    /// The device stopped by itself: the video ended, so the next one plays,
    /// or the viewer stopped it on the TV.
    fn on_cast_over(&mut self, why: Option<String>) {
        let source = self.cast_job.as_ref().map(|j| j.source.clone());
        let at_end = near_end(self.cast.position_secs, self.cast.duration_secs);
        let (Some(source), None, true) = (source, &why, at_end) else {
            self.end_cast(why);
            return;
        };
        self.mark_cast_watched(&source);
        if !(self.library.settings.autoplay_next && self.play_next_on_device(&source)) {
            self.end_cast(None);
        }
    }

    /// Moves the TV to the episode after `source`; false when there is none.
    fn play_next_on_device(&mut self, source: &Source) -> bool {
        let Some(next) = self.cast_next(source) else {
            return false;
        };
        let cover = self.cast_job.take().and_then(|j| j.cover);
        let start = self.source_position(&next);
        self.begin_cast(next, cover, start);
        true
    }

    fn cast_next(&self, source: &Source) -> Option<Source> {
        match source {
            Source::Download(show, file) => {
                let (show, file) = self.next_video(show, *file)?;
                Some(Source::Download(show, file))
            }
            Source::Direct { title, key, .. } => {
                let key = self.next_file(title, key)?;
                let file = self
                    .library
                    .files
                    .iter()
                    .find(|f| f.title_id == *title && f.key == key)?;
                let url = match file.location() {
                    crate::library::Location::Path(path) => path.to_string_lossy().into_owned(),
                    crate::library::Location::Url(url) => url,
                };
                Some(Source::Direct {
                    title: title.clone(),
                    key,
                    url,
                })
            }
        }
    }

    /// The title and video `source` is.
    fn video_of(&self, source: &Source) -> Option<(String, String)> {
        match source {
            Source::Direct { title, key, .. } => Some((title.clone(), key.clone())),
            Source::Download(show, file) => self
                .library
                .download(show)
                .map(|d| (d.title_id.clone(), d.video_key(*file))),
        }
    }

    /// Saves a place for a profile that isn't the one using the app.
    fn record_for(&mut self, profile: &str, source: &Source, secs: f64, duration_secs: f64) {
        if let Some((title, key)) = self.video_of(source)
            && self.library.record_progress_as(
                profile,
                &title,
                &key,
                secs,
                duration_secs,
                now_secs(),
            )
        {
            self.watching(profile, &title, &key, secs);
            self.journal.moved(crate::library::journal::Video {
                profile: profile.to_owned(),
                title,
                key,
            });
        }
    }

    fn mark_cast_watched(&mut self, source: &Source) {
        if let Some(profile) = self.cast_by_someone_else() {
            let end = self.cast.duration_secs;
            self.record_for(&profile, source, end, end);
            if let Some((title, key)) = self.video_of(source) {
                self.sitting_over(&profile, &title, &key, true);
            }
            return;
        }
        let progress = match source {
            Source::Download(show, file) => self.progress_mut(show, *file).ok(),
            Source::Direct { title, key, .. } => self
                .library
                .title_mut(title)
                .and_then(|t| t.progress.get_mut(key)),
        };
        if let Some(progress) = progress {
            progress.watched = true;
            progress.position_secs = 0.0;
            progress.last_watched_at = now_secs();
            self.dirty = true;
        }
        if let Some((title, key)) = self.video_of(source) {
            let profile = self.library.active_profile.clone();
            self.sitting_over(&profile, &title, &key, true);
            self.anime_record_finished(&title, &key);
        }
    }

    pub(super) fn cast_control(&mut self, action: CastControlAction) {
        match action {
            CastControlAction::Play => self.cast.paused = false,
            CastControlAction::Pause => self.cast.paused = true,
            CastControlAction::Seek(secs) => {
                self.cast.position_secs = secs.max(0.0);
                if let Some(job) = &mut self.cast_job {
                    // Asked again if the TV doesn't get there.
                    job.sent_at = (Instant::now(), secs.max(0.0));
                    job.there = false;
                    job.jumps = 0;
                }
            }
            CastControlAction::Stop => {
                self.stop_active_cast();
                self.end_cast(None);
                return;
            }
            CastControlAction::Next => {
                if let Some(source) = self.cast_job.as_ref().map(|j| j.source.clone()) {
                    self.play_next_on_device(&source);
                }
                return;
            }
            CastControlAction::Volume(level) => {
                self.set_cast_volume(Volume {
                    level: level.min(100),
                    muted: false,
                });
                return;
            }
            CastControlAction::Mute(muted) => {
                if let Some(volume) = self.cast.volume {
                    self.set_cast_volume(Volume { muted, ..volume });
                }
                return;
            }
        }
        let url = match &self.cast_active {
            Some(ActiveCast::Dlna(device)) => device.control_url.clone(),
            Some(ActiveCast::Chromecast { session, .. }) => {
                if let Some(session) = session {
                    session.send(match action {
                        CastControlAction::Play => chromecast::Control::Play,
                        CastControlAction::Seek(secs) => chromecast::Control::Seek(secs),
                        _ => chromecast::Control::Pause,
                    });
                }
                return;
            }
            None => return,
        };
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let done = match action {
                CastControlAction::Play => dlna::play(&url).await,
                CastControlAction::Seek(secs) => dlna::seek(&url, secs).await,
                _ => dlna::pause(&url).await,
            };
            if let Err(e) = done {
                tracing::warn!(error = format!("{e:#}"), ?action, "the TV refused");
                let said = if matches!(action, CastControlAction::Seek(_)) {
                    "The TV isn't ready to jump yet. Trying again in a moment."
                } else {
                    "The TV didn't answer that. Try again."
                };
                let _closed = tx
                    .send(CatalogReply::Cast(CastReply::Error(said.to_owned())))
                    .await;
            }
        });
    }

    /// Shows `message` on the remote for a few seconds.
    fn say_on_remote(&mut self, message: String) {
        self.cast.error = Some(message);
        if let Some(job) = &mut self.cast_job {
            job.error_at = Some(Instant::now());
        }
    }

    /// The device said how loud it is. While the viewer changes it, what they
    /// chose counts.
    fn on_cast_volume(&mut self, volume: Volume) {
        let settled = self
            .cast_volume
            .changed
            .is_none_or(|at| at.elapsed() >= VOLUME_SETTLE);
        if self.cast_active.is_some() && !self.cast_volume.busy && settled {
            self.cast.volume = Some(volume);
        }
    }

    fn set_cast_volume(&mut self, to: Volume) {
        let Some(from) = self.cast.volume.filter(|now| *now != to) else {
            return;
        };
        self.cast.volume = Some(to);
        self.cast_volume.changed = Some(Instant::now());
        if let Some(ActiveCast::Chromecast {
            session: Some(session),
            ..
        }) = &self.cast_active
        {
            if from.level != to.level {
                session.send(chromecast::Control::Volume(to.level));
            }
            if from.muted != to.muted {
                session.send(chromecast::Control::Mute(to.muted));
            }
        } else if self.cast_volume.busy {
            self.cast_volume.want = Some(to);
        } else {
            self.send_volume(from, to);
        }
    }

    fn send_volume(&mut self, from: Volume, to: Volume) {
        let Some(ActiveCast::Dlna(device)) = &self.cast_active else {
            return;
        };
        let Some(url) = device.volume_url.clone() else {
            return;
        };
        self.cast_volume.busy = true;
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let result = dlna::set_volume(&url, from, to).await;
            let _closed = tx
                .send(CatalogReply::Cast(CastReply::VolumeSet(to, result)))
                .await;
        });
    }

    fn on_volume_set(&mut self, set: Volume, result: anyhow::Result<()>) {
        self.cast_volume.busy = false;
        let want = self.cast_volume.want.take();
        if let Err(e) = result {
            tracing::warn!(error = format!("{e:#}"), "the TV's volume");
            // The next look at the TV puts the real volume back.
            self.cast_volume.changed = None;
            self.say_on_remote("The TV didn't change its volume.".to_owned());
        } else if let Some(want) = want.filter(|want| *want != set) {
            self.send_volume(set, want);
        }
    }

    /// Lets the player here play too, from where the TV is.
    pub(super) fn watch_here_too(&mut self) {
        if let Some(job) = &mut self.cast_job {
            job.cover = None;
        }
        self.resume_player_at_cast();
    }

    fn resume_player_at_cast(&self) {
        if let Some(player) = &self.player {
            if self.cast.position_secs > 0.5 {
                let _ = player.seek_to(self.cast.position_secs);
            }
            let _ = player.set_paused(false);
        }
    }

    /// Stops the active cast and carries on here from where the TV was.
    pub(super) async fn stop_cast_and_resume_local(&mut self) -> anyhow::Result<()> {
        self.stop_active_cast();
        let job = self.cast_job.take();
        self.end_cast(None);
        let Some(job) = job else {
            return Ok(());
        };
        if self.playing_token() == Some(job.source.token()) {
            self.resume_player_at_cast();
            return Ok(());
        }
        // The TV went on to another episode: its place was saved on the way.
        match job.source {
            Source::Download(show, file) => self.play(&show, file).await,
            Source::Direct { title, key, url } => {
                let Some(title) = self.library.title(&title).cloned() else {
                    return Ok(());
                };
                self.load_direct(&title, &key, &url)
            }
        }
    }

    /// The download a TV is playing from.
    pub(super) fn cast_show(&self) -> Option<&str> {
        match &self.cast_job.as_ref()?.source {
            Source::Download(show, _) => Some(show),
            Source::Direct { .. } => None,
        }
    }

    /// The file of `show` a TV is playing, which has to keep downloading and
    /// stay on disk.
    pub(super) fn cast_file(&self, show: &str) -> Option<usize> {
        match &self.cast_job.as_ref()?.source {
            Source::Download(cast, file) if cast == show => Some(*file),
            _ => None,
        }
    }

    /// `show` is being removed: the TV can't go on with it.
    pub(super) fn stop_cast_of(&mut self, show: &str) {
        if self.cast_file(show).is_some() {
            self.stop_active_cast();
            self.end_cast(None);
        }
    }

    /// Where the phone got to in the video open here.
    pub(super) fn phone_here(&self) -> Option<f64> {
        let video = self.cast.phone_video.as_ref()?;
        (self.playing_token().as_ref() == Some(video)).then_some(self.cast.phone_secs)
    }

    /// Whether the player here stands aside for the TV.
    pub(super) fn cast_covers_player(&self) -> bool {
        self.cast_active.is_some()
            && self
                .cast_job
                .as_ref()
                .is_some_and(|j| j.cover.is_some() && j.cover == self.playing_token())
    }

    /// Follows the cast: its subtitles every second, and where a DLNA TV is
    /// every 3 s.
    pub(super) fn poll_cast_position(&mut self) {
        self.follow_subtitles();
        // Chromecasts report their status themselves.
        let Some(ActiveCast::Dlna(device)) = &self.cast_active else {
            return;
        };
        if self.last_cast_poll.elapsed() < Duration::from_secs(3) {
            return;
        }
        self.last_cast_poll = Instant::now();
        let control_url = device.control_url.clone();
        let volume_url = device.volume_url.clone();
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let info = dlna::get_position_info(&control_url).await;
            let _closed = tx.send(CatalogReply::Cast(CastReply::Position(info))).await;
            if let Some(url) = volume_url
                && let Ok(volume) = dlna::volume(&url).await
            {
                let _closed = tx.send(CatalogReply::Cast(CastReply::Volume(volume))).await;
            }
        });
    }

    fn on_cast_position(&mut self, info: anyhow::Result<PositionInfo>) {
        let (Ok(info), Some(job)) = (info, &mut self.cast_job) else {
            return;
        };
        let state = info.transport_state.to_ascii_uppercase();
        if job.starting {
            return;
        }
        if state == "STOPPED" || state == "NO_MEDIA_PRESENT" {
            job.stopped = job.stopped.saturating_add(1);
            let enough = if job.played {
                STOPPED_CHECKS
            } else {
                STOPPED_CHECKS_BEFORE
            };
            if job.stopped >= enough && job.sent {
                self.on_cast_over(None);
            }
            return;
        }
        job.stopped = 0;
        if job.error_at.is_some_and(|at| at.elapsed() >= MESSAGE_FOR) {
            job.error_at = None;
            self.cast.error = None;
        }
        let begins = !job.played;
        if begins {
            // It is still loading: its time to jump starts once it plays.
            job.sent_at.0 = Instant::now();
        }
        job.played |= state == "PLAYING" || state == "PAUSED_PLAYBACK";
        let (since, from) = job.sent_at;
        job.there |= job.played && !before_jump(info.rel_time_secs, from, since.elapsed());
        // Many TVs refuse to jump until the video really plays, and a torrent
        // can take a while to get there. So ask again.
        if state == "PLAYING"
            && job.jumps < JUMP_TRIES
            && !job.there
            && (begins || since.elapsed() >= JUMP_AGAIN)
            && before_jump(info.rel_time_secs, from, since.elapsed())
            && let Some(ActiveCast::Dlna(device)) = &self.cast_active
        {
            job.jumps += 1;
            job.sent_at.0 = Instant::now();
            let url = device.control_url.clone();
            tokio::spawn(async move {
                if let Err(e) = dlna::seek(&url, from).await {
                    tracing::warn!(error = %e, "the TV won't jump to the saved place yet");
                }
            });
        }
        if info.duration_secs > 0.0 {
            self.cast.duration_secs = info.duration_secs;
        }
        if !state.is_empty() {
            self.cast.paused = state == "PAUSED_PLAYBACK";
        }
        self.on_device_at(info.rel_time_secs, info.duration_secs);
    }

    /// The device said where it is. While it still has to jump to the start
    /// point, that would lose the viewer's place.
    fn on_device_at(&mut self, secs: f64, duration_secs: f64) {
        let settling = self
            .cast_job
            .as_ref()
            .is_some_and(|j| !j.there && before_jump(secs, j.sent_at.1, j.sent_at.0.elapsed()));
        if worth_recording(secs) && !settling {
            self.cast.position_secs = secs;
            self.record_cast_progress(secs, duration_secs);
        }
    }

    pub(super) fn on_web_progress(&mut self, update: &ProgressUpdate) {
        self.cast.phone_playing_at = (!update.paused).then(std::time::Instant::now);
        self.cast.phone_video = self.playing_token();
        self.cast.phone_secs = update.position_secs;
        // A TV at the same time keeps its own place in the view.
        if self.cast_active.is_none() {
            self.cast.position_secs = update.position_secs;
            if update.duration_secs > 0.0 {
                self.cast.duration_secs = update.duration_secs;
            }
            self.cast.paused = update.paused;
        }
        if !update.paused
            && let Some(player) = &self.player
        {
            let _ = player.set_paused(true);
        }
        if let Some(source) = self.source_here() {
            self.record_progress(&source, update.position_secs, update.duration_secs);
        }
    }

    /// The profile that cast, when the app has switched to another since.
    fn cast_by_someone_else(&self) -> Option<String> {
        let profile = &self.cast_job.as_ref()?.profile;
        (*profile != self.library.active_profile).then(|| profile.clone())
    }

    /// Saves where the TV is, unless the same video also plays here: then the
    /// player's own place counts.
    fn record_cast_progress(&mut self, secs: f64, duration_secs: f64) {
        let Some(source) = self.cast_job.as_ref().map(|j| j.source.clone()) else {
            return;
        };
        if let Some(profile) = self.cast_by_someone_else() {
            if worth_recording(secs) {
                self.record_for(&profile, &source, secs, duration_secs);
            }
            return;
        }
        if self.playing_token() == Some(source.token()) && !self.cast_covers_player() {
            return;
        }
        self.record_progress(&source, secs, duration_secs);
    }

    /// Writes synced cast progress straight back into `library.json` v2.
    fn record_progress(&mut self, source: &Source, secs: f64, duration_secs: f64) {
        if !worth_recording(secs) {
            return;
        }
        let now = now_secs();
        let progress = match source {
            Source::Download(show, file) => self.progress_mut(show, *file).ok(),
            Source::Direct { title, key, .. } => self.library.title_mut(title).map(|title| {
                title.last_watched_at = now;
                title.progress.entry(key.clone()).or_default()
            }),
        };
        if let Some(progress) = progress {
            if duration_secs > 0.0 {
                progress.duration_secs = duration_secs;
            }
            progress.record_position(secs, now);
            match source {
                Source::Download(show, file) => self.note_download_place(show, *file, secs),
                Source::Direct { title, key, .. } => {
                    self.note_place(title.clone(), key.clone(), secs);
                }
            }
        }
    }
}

fn start_chromecast(
    device: ChromecastDevice,
    media: chromecast::Media,
    tx: tokio::sync::mpsc::Sender<CatalogReply>,
) {
    tokio::spawn(async move {
        let events = tx.clone();
        let id = device.id.clone();
        let session = chromecast::start(device.addr, media, move |event| {
            let _closed = events.try_send(CatalogReply::Cast(CastReply::ChromecastEvent(
                id.clone(),
                event,
            )));
        })
        .await;
        let _closed = tx
            .send(CatalogReply::Cast(CastReply::ChromecastStarted(
                device.id, session,
            )))
            .await;
    });
}

/// The same subtitles with, near enough, the same delay.
fn same(a: &(Choice, f64), b: &(Choice, f64)) -> bool {
    a.0 == b.0 && (a.1 - b.1).abs() < 0.05
}

/// Whether a device can't open `url` itself: a file here, an address of this
/// computer, or (`plain_http`: a DLNA TV) an HTTPS link. Playlists name their
/// parts by relative links, so they are never relayed.
fn needs_relay(url: &str, plain_http: bool) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return true;
    };
    match parsed.scheme() {
        "http" | "https" => {}
        _ => return true,
    }
    if parsed.path().to_ascii_lowercase().ends_with(".m3u8") {
        return false;
    }
    let here = parsed.host_str().is_some_and(|h| {
        h == "localhost"
            || h.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    here || (plain_http && parsed.scheme() == "https")
}

/// Whether a video that stopped at `position` had ended: within its last 3%,
/// or its last 20 seconds.
fn near_end(position: f64, duration: f64) -> bool {
    duration > 0.0 && (position >= duration * 0.97 || duration - position <= 20.0)
}

/// How often a TV that plays from the start is asked to jump to the saved place.
const JUMP_TRIES: u8 = 5;
/// How long a jump gets before it is asked for again: a TV that is busy
/// jumping still says where it was.
const JUMP_AGAIN: Duration = Duration::from_secs(4);
/// How long a message stays on the remote.
const MESSAGE_FOR: Duration = Duration::from_secs(6);
/// How long after the viewer changed the volume the TV's own word counts again.
const VOLUME_SETTLE: Duration = Duration::from_secs(2);

/// Whether a device at `secs` just hasn't jumped to `from` yet, forward or back.
fn before_jump(secs: f64, from: f64, since: Duration) -> bool {
    since < SETTLE && (secs + 15.0 < from || secs > from + 30.0)
}

/// Whether a position the cast device reported is a real one: TVs report
/// 0:00 while loading and once stopped, which would wipe where the viewer was.
fn worth_recording(secs: f64) -> bool {
    secs.is_finite() && secs >= 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tv_reporting_zero_does_not_wipe_the_position() {
        assert!(!worth_recording(0.0));
        assert!(!worth_recording(0.4));
        assert!(!worth_recording(f64::NAN));
        assert!(worth_recording(1.0));
        assert!(worth_recording(1_234.5));
    }

    #[test]
    fn only_what_a_device_cannot_open_is_relayed() {
        assert!(needs_relay("/Volumes/Films/a.mkv", false));
        assert!(needs_relay("C:\\Films\\a.mkv", false));
        assert!(needs_relay("http://127.0.0.1:9000/a.mkv", false));
        assert!(needs_relay("https://cdn.example/a.mkv", true));
        assert!(!needs_relay("https://cdn.example/a.mkv", false));
        assert!(!needs_relay("http://192.168.1.5/a.mkv", true));
        assert!(!needs_relay("https://cdn.example/live.m3u8", true));
    }

    #[test]
    fn a_device_that_has_yet_to_jump_does_not_lose_the_place() {
        assert!(before_jump(2.0, 1_800.0, Duration::from_secs(3)));
        assert!(!before_jump(1_801.0, 1_800.0, Duration::from_secs(3)));
        assert!(!before_jump(20.0, 1_800.0, Duration::from_secs(20)));
        assert!(before_jump(1_800.0, 60.0, Duration::from_secs(3)), "back");
        assert!(!before_jump(66.0, 60.0, Duration::from_secs(6)));
        assert!(!before_jump(2.0, 0.0, Duration::from_secs(1)));
    }

    #[test]
    fn a_video_stopped_midway_has_not_ended() {
        assert!(near_end(5_990.0, 6_000.0));
        assert!(near_end(1_400.0, 1_420.0));
        assert!(!near_end(3_000.0, 6_000.0));
        assert!(!near_end(100.0, 0.0), "length unknown");
    }

    #[test]
    fn lists_chromecasts_first_with_their_own_ids() {
        let chromecast = ChromecastDevice {
            id: "abc".to_owned(),
            name: "Living Room".to_owned(),
            model: None,
            addr: std::net::SocketAddr::from(([192, 168, 1, 9], 8009)),
        };
        let tv = DlnaDevice {
            udn: "uuid:1".to_owned(),
            friendly_name: "Bedroom TV".to_owned(),
            location: String::new(),
            control_url: String::new(),
            volume_url: None,
        };
        let views = device_views(&[chromecast], &[tv]);
        assert_eq!(
            views
                .iter()
                .map(|v| (v.udn.as_str(), v.chromecast))
                .collect::<Vec<_>>(),
            [("chromecast:abc", true), ("uuid:1", false)]
        );
    }
}
