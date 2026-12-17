//! LAN casting controller logic: Chromecast (mDNS) and DLNA (SSDP) discovery
//! and playback, and two-way progress sync between the TV/mobile web player
//! and `library.json`.

use std::time::{Duration, Instant};

use anyhow::Context as _;

use crate::cast::chromecast::{self, ChromecastDevice};
use crate::cast::dlna::{self, DlnaDevice, PositionInfo};
use crate::cast::web_player::{ProgressUpdate, WebPlayerParams};
use crate::library::now_secs;
use crate::stream_server;

use super::view::{CastControlAction, CastDeviceView};
use super::{CatalogReply, Controller, episode_label};

/// Chromecasts are listed with this before their id, so they can't be taken
/// for a DLNA device's UDN.
const CHROMECAST_PREFIX: &str = "chromecast:";

/// What casting work done in the background reports.
pub(super) enum CastReply {
    Discovered(anyhow::Result<Vec<DlnaDevice>>, Vec<ChromecastDevice>),
    Started(String, anyhow::Result<()>),
    Position(anyhow::Result<PositionInfo>),
    Error(String),
    ChromecastStarted(String, anyhow::Result<chromecast::Session>),
    ChromecastEvent(String, chromecast::Event),
}

/// The device being cast to.
pub(super) enum ActiveCast {
    Dlna(DlnaDevice),
    /// `session` arrives once the device has loaded the video.
    Chromecast {
        id: String,
        session: Option<chromecast::Session>,
    },
}

/// Both kinds of device as the viewer sees them, Chromecasts first.
fn device_views(chromecasts: &[ChromecastDevice], dlna: &[DlnaDevice]) -> Vec<CastDeviceView> {
    chromecasts
        .iter()
        .map(|d| CastDeviceView {
            udn: format!("{CHROMECAST_PREFIX}{}", d.id),
            friendly_name: d.name.clone(),
            chromecast: true,
        })
        .chain(dlna.iter().map(|d| CastDeviceView {
            udn: d.udn.clone(),
            friendly_name: d.friendly_name.clone(),
            chromecast: false,
        }))
        .collect()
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
            self.home_announced = false;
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
        let Some((title, stream_url, sub_vtt, start_secs)) = self.active_cast_media(server) else {
            server.set_watch_session(None, None);
            self.cast.watch_url = None;
            return;
        };
        let params = WebPlayerParams {
            title,
            subtitle_label: Some("Subtitles".to_owned()),
            stream_url,
            vtt_url: sub_vtt,
            progress_url: server.progress_url(),
            start_secs,
        };
        server.set_watch_session(Some(params), Some(self.cast_progress_tx.clone()));
        self.cast.watch_url = Some(server.watch_url());
    }

    /// Resolves `(display_title, stream_url, optional_vtt_url, start_secs)` for the active video.
    fn active_cast_media(
        &self,
        server: &stream_server::LanServer,
    ) -> Option<(String, String, Option<String>, f64)> {
        if let Some((show_id, file_id)) = &self.playing {
            let loaded = self.loaded.get(show_id)?;
            let video = loaded.videos.iter().find(|v| v.file_id == *file_id)?;
            let torrent_id = loaded.handle.id();
            let stream_url = server.stream_url(torrent_id, *file_id, &video.path);
            let show_title = self
                .library
                .download(show_id)
                .map_or_else(|| show_id.clone(), |d| d.name.clone());
            let title = format!("{show_title} — {}", video.label());
            let sub_vtt = loaded
                .subtitles
                .get(file_id)
                .and_then(|subs| subs.first())
                .map(|sub| {
                    let (_, vtt) = server.register_subtitle(
                        &format!("{torrent_id}-{file_id}"),
                        std::path::PathBuf::from(&sub.path),
                    );
                    vtt
                });
            let start = self
                .player
                .as_ref()
                .and_then(crate::player::Player::time_pos)
                .or_else(|| {
                    self.library
                        .progress(show_id, *file_id)
                        .map(|p| p.position_secs)
                })
                .unwrap_or(0.0);
            return Some((title, stream_url, sub_vtt, start));
        }
        if let (Some((title_id, video_key)), Some(url)) =
            (&self.playing_direct, &self.playing_direct_url)
        {
            let name = self
                .library
                .title(title_id)
                .map_or_else(|| title_id.clone(), |t| t.name.clone());
            let title = format!("{name} — {}", episode_label(video_key));
            let start = self
                .player
                .as_ref()
                .and_then(crate::player::Player::time_pos)
                .or_else(|| {
                    self.library
                        .title(title_id)
                        .and_then(|t| t.progress.get(video_key))
                        .map(|p| p.position_secs)
                })
                .unwrap_or(0.0);
            return Some((title, url.clone(), None, start));
        }
        None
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
            CastReply::Started(udn, result) => self.on_cast_started(&udn, result),
            CastReply::Position(info) => self.on_cast_position(info),
            CastReply::Error(err) => self.cast.error = Some(err),
            CastReply::ChromecastStarted(id, session) => self.on_chromecast_started(&id, session),
            CastReply::ChromecastEvent(id, event) => self.on_chromecast_event(&id, event),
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

    pub(super) async fn cast_to_device(&mut self, udn: &str) -> anyhow::Result<()> {
        self.ensure_lan_server().await?;
        if let Some(id) = udn.strip_prefix(CHROMECAST_PREFIX) {
            return self.cast_to_chromecast(id);
        }
        let device = self
            .cast_devices
            .iter()
            .find(|d| d.udn == udn)
            .cloned()
            .context("cast device no longer available")?;
        let server = self
            .lan_server
            .as_ref()
            .context("LAN server failed to start")?;
        let (title, media_url, sub_vtt, start_secs) = self
            .active_cast_media(server)
            .context("nothing is playing to cast")?;
        // DLNA TVs prefer .srt via CaptionInfo.sec / DIDL-Lite.
        let sub_srt = sub_vtt.map(|v| v.replacen(".vtt", ".srt", 1));

        if let Some(player) = &self.player {
            let _ = player.set_paused(true);
        }
        self.cast.error = None;
        self.cast.active_device = Some(CastDeviceView {
            udn: device.udn.clone(),
            friendly_name: device.friendly_name.clone(),
            chromecast: false,
        });
        self.cast.position_secs = start_secs;
        self.cast.paused = false;
        self.cast_active = Some(ActiveCast::Dlna(device.clone()));
        self.last_cast_poll = Instant::now();

        let tx = self.catalog_tx.clone();
        let control_url = device.control_url;
        let udn = device.udn;
        tokio::spawn(async move {
            let result = dlna::start_and_seek(
                &control_url,
                &media_url,
                &title,
                sub_srt.as_deref(),
                start_secs,
            )
            .await;
            let _closed = tx
                .send(CatalogReply::Cast(CastReply::Started(udn, result)))
                .await;
        });
        Ok(())
    }

    /// Starts playing on a Chromecast; the session arrives as
    /// [`CastReply::ChromecastStarted`].
    fn cast_to_chromecast(&mut self, id: &str) -> anyhow::Result<()> {
        let device = self
            .chromecasts
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .context("cast device no longer available")?;
        let server = self
            .lan_server
            .as_ref()
            .context("LAN server failed to start")?;
        let (title, url, subtitles, start) = self
            .active_cast_media(server)
            .context("nothing is playing to cast")?;
        self.stop_active_cast();
        if let Some(player) = &self.player {
            let _ = player.set_paused(true);
        }
        self.cast.error = None;
        self.cast.active_device = Some(CastDeviceView {
            udn: format!("{CHROMECAST_PREFIX}{}", device.id),
            friendly_name: device.name.clone(),
            chromecast: true,
        });
        self.cast.position_secs = start;
        self.cast.paused = false;
        self.cast_active = Some(ActiveCast::Chromecast {
            id: device.id.clone(),
            session: None,
        });
        let media = chromecast::Media {
            url,
            title,
            subtitles,
            start,
        };
        let tx = self.catalog_tx.clone();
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
        Ok(())
    }

    fn on_chromecast_started(&mut self, id: &str, started: anyhow::Result<chromecast::Session>) {
        let Some(ActiveCast::Chromecast {
            id: active,
            session,
        }) = &mut self.cast_active
        else {
            return;
        };
        if active != id {
            return;
        }
        match started {
            Ok(started) => *session = Some(started),
            Err(e) => {
                self.cast.error = Some(format!("{e:#}"));
                self.cast.active_device = None;
                self.cast_active = None;
            }
        }
    }

    fn on_chromecast_event(&mut self, id: &str, event: chromecast::Event) {
        if !matches!(&self.cast_active, Some(ActiveCast::Chromecast { id: active, .. }) if active == id)
        {
            return;
        }
        match event {
            chromecast::Event::Status(status) => {
                let duration = status.duration.unwrap_or(self.cast.duration_secs);
                self.cast.duration_secs = duration;
                self.cast.position_secs = status.position;
                self.cast.paused = status.paused;
                self.record_cast_progress(status.position, duration);
            }
            chromecast::Event::Ended(why) => {
                self.cast.error = why;
                self.cast.active_device = None;
                self.cast_active = None;
            }
        }
    }

    /// Stops whatever is being cast to, without resuming locally.
    fn stop_active_cast(&mut self) {
        match self.cast_active.take() {
            Some(ActiveCast::Dlna(device)) => {
                tokio::spawn(async move {
                    let _ = dlna::stop(&device.control_url).await;
                });
            }
            // Dropping the session stops it.
            Some(ActiveCast::Chromecast { .. }) | None => {}
        }
    }

    fn on_cast_started(&mut self, udn: &str, result: anyhow::Result<()>) {
        if let Err(e) = result
            && matches!(&self.cast_active, Some(ActiveCast::Dlna(d)) if d.udn == udn)
        {
            self.cast.error = Some(format!("{e:#}"));
            self.cast.active_device = None;
            self.cast_active = None;
        }
    }

    pub(super) fn cast_control(&mut self, action: CastControlAction) {
        let device = match &self.cast_active {
            Some(ActiveCast::Dlna(device)) => device,
            Some(ActiveCast::Chromecast { session, .. }) => {
                let control = match action {
                    CastControlAction::Play => chromecast::Control::Play,
                    CastControlAction::Pause => chromecast::Control::Pause,
                    CastControlAction::Seek(secs) => chromecast::Control::Seek(secs),
                    CastControlAction::Stop => chromecast::Control::Stop,
                };
                if let Some(session) = session {
                    session.send(control);
                }
                match action {
                    CastControlAction::Play => self.cast.paused = false,
                    CastControlAction::Pause => self.cast.paused = true,
                    CastControlAction::Seek(secs) => self.cast.position_secs = secs.max(0.0),
                    CastControlAction::Stop => {
                        self.cast.active_device = None;
                        self.cast_active = None;
                    }
                }
                return;
            }
            None => return,
        };
        let control_url = device.control_url.clone();
        let tx = self.catalog_tx.clone();
        match action {
            CastControlAction::Play => {
                self.cast.paused = false;
                tokio::spawn(async move {
                    if let Err(e) = dlna::play(&control_url).await {
                        let _closed = tx
                            .send(CatalogReply::Cast(CastReply::Error(format!("{e:#}"))))
                            .await;
                    }
                });
            }
            CastControlAction::Pause => {
                self.cast.paused = true;
                tokio::spawn(async move {
                    if let Err(e) = dlna::pause(&control_url).await {
                        let _closed = tx
                            .send(CatalogReply::Cast(CastReply::Error(format!("{e:#}"))))
                            .await;
                    }
                });
            }
            CastControlAction::Seek(secs) => {
                self.cast.position_secs = secs.max(0.0);
                tokio::spawn(async move {
                    if let Err(e) = dlna::seek(&control_url, secs).await {
                        let _closed = tx
                            .send(CatalogReply::Cast(CastReply::Error(format!("{e:#}"))))
                            .await;
                    }
                });
            }
            CastControlAction::Stop => {
                self.cast.active_device = None;
                self.cast_active = None;
                tokio::spawn(async move {
                    if let Err(e) = dlna::stop(&control_url).await {
                        let _closed = tx
                            .send(CatalogReply::Cast(CastReply::Error(format!("{e:#}"))))
                            .await;
                    }
                });
            }
        }
    }

    /// Stops the active cast and resumes local `mpv` at the synced position.
    pub(super) fn stop_cast_and_resume_local(&mut self) {
        self.stop_active_cast();
        self.cast.active_device = None;
        if let Some(player) = &self.player {
            if self.cast.position_secs > 0.5 {
                let _ = player.seek_to(self.cast.position_secs);
            }
            let _ = player.set_paused(false);
        }
    }

    /// Polls `GetPositionInfo` every 3 s while casting to a DLNA renderer.
    pub(super) fn poll_cast_position(&mut self) {
        // Chromecasts report their status themselves.
        let Some(ActiveCast::Dlna(device)) = &self.cast_active else {
            return;
        };
        if self.last_cast_poll.elapsed() < Duration::from_secs(3) {
            return;
        }
        self.last_cast_poll = Instant::now();
        let control_url = device.control_url.clone();
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let info = dlna::get_position_info(&control_url).await;
            let _closed = tx.send(CatalogReply::Cast(CastReply::Position(info))).await;
        });
    }

    fn on_cast_position(&mut self, info: anyhow::Result<PositionInfo>) {
        let Ok(info) = info else {
            return;
        };
        if info.duration_secs > 0.0 {
            self.cast.duration_secs = info.duration_secs;
        }
        self.cast.position_secs = info.rel_time_secs;
        if !info.transport_state.is_empty() {
            self.cast.paused = info.transport_state.eq_ignore_ascii_case("PAUSED_PLAYBACK");
        }
        self.record_cast_progress(info.rel_time_secs, info.duration_secs);
    }

    pub(super) fn on_web_progress(&mut self, update: &ProgressUpdate) {
        self.cast.position_secs = update.position_secs;
        if update.duration_secs > 0.0 {
            self.cast.duration_secs = update.duration_secs;
        }
        self.cast.paused = update.paused;
        self.cast.phone_playing_at = (!update.paused).then(std::time::Instant::now);
        self.cast.phone_video.clone_from(&self.playing);
        if !update.paused
            && let Some(player) = &self.player
        {
            let _ = player.set_paused(true);
        }
        self.record_cast_progress(update.position_secs, update.duration_secs);
    }

    /// Writes synced cast progress straight back into `library.json` v2.
    fn record_cast_progress(&mut self, secs: f64, duration_secs: f64) {
        if !worth_recording(secs) {
            return;
        }
        let now = now_secs();
        if let Some((show_id, file_id)) = self.playing.clone() {
            if let Ok(progress) = self.progress_mut(&show_id, file_id) {
                if duration_secs > 0.0 {
                    progress.duration_secs = duration_secs;
                }
                progress.record_position(secs, now);
                self.dirty = true;
            }
            return;
        }
        if let Some((title_id, key)) = self.playing_direct.clone()
            && let Some(title) = self.library.title_mut(&title_id)
        {
            let progress = title.progress.entry(key).or_default();
            if duration_secs > 0.0 {
                progress.duration_secs = duration_secs;
            }
            progress.record_position(secs, now);
            title.last_watched_at = now;
            self.dirty = true;
        }
    }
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
