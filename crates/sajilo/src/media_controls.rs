//! Media keys and the operating system's now-playing controls: the Windows
//! media overlay (SMTC), Control Center and the Touch Bar on macOS, and MPRIS
//! on Linux, all through `souvlaki`. The app tells it what is playing; it
//! hands back what the viewer pressed.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};

/// How far the plain seek buttons jump.
const SEEK_SECS: f64 = 10.0;

/// A press the app acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum Remote {
    Play,
    Pause,
    Toggle,
    Next,
    /// Start this video again.
    Restart,
    Stop,
    /// Seek by seconds, back when negative.
    SeekBy(f64),
    SeekTo(f64),
    /// 0–100.
    Volume(f64),
    Raise,
    Quit,
}

/// What the controls show.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    /// The show, for an episode.
    pub show: Option<String>,
    pub cover_url: Option<String>,
    pub duration_secs: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    Playing,
    Paused,
    Stopped,
}

pub struct MediaKeys {
    controls: MediaControls,
    rx: mpsc::Receiver<MediaControlEvent>,
    shown: Option<NowPlaying>,
    /// State, position and when they were last sent.
    sent: Option<(PlayState, f64, Instant)>,
}

impl MediaKeys {
    /// Starts listening. `None` when the platform has no such controls (no
    /// D-Bus session on Linux, say): the app runs without them.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let config = PlatformConfig {
            display_name: "Sajilo",
            dbus_name: "sajilo",
            hwnd: window_handle(cc),
        };
        let mut controls = MediaControls::new(config)
            .inspect_err(|e| tracing::warn!(error = ?e, "media keys off"))
            .ok()?;
        let (tx, rx) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        controls
            .attach(move |event| {
                let _closed = tx.send(event);
                ctx.request_repaint();
            })
            .inspect_err(|e| tracing::warn!(error = ?e, "media keys off"))
            .ok()?;
        Some(Self {
            controls,
            rx,
            shown: None,
            sent: None,
        })
    }

    /// Presses since the last call.
    pub fn presses(&self) -> Vec<Remote> {
        self.rx.try_iter().filter_map(|e| remote(&e)).collect()
    }

    /// Shows what is playing, sending only what changed.
    pub fn update(&mut self, playing: Option<&NowPlaying>, state: PlayState, position: f64) {
        if self.shown.as_ref() != playing {
            self.shown = playing.cloned();
            let metadata = playing.map_or_else(MediaMetadata::default, |p| MediaMetadata {
                title: Some(&p.title),
                album: p.show.as_deref(),
                artist: p.show.as_deref(),
                cover_url: p.cover_url.as_deref(),
                duration: (p.duration_secs.is_finite() && p.duration_secs > 0.0)
                    .then(|| Duration::from_secs_f64(p.duration_secs)),
            });
            if let Err(e) = self.controls.set_metadata(metadata) {
                tracing::debug!(error = ?e, "now playing");
            }
            // New metadata resets the position some systems show.
            self.sent = None;
        }
        let now = Instant::now();
        if !needs_update(self.sent, state, position, now) {
            return;
        }
        self.sent = Some((state, position, now));
        let progress = Some(MediaPosition(Duration::from_secs_f64(position.max(0.0))));
        let playback = match state {
            PlayState::Playing => MediaPlayback::Playing { progress },
            PlayState::Paused => MediaPlayback::Paused { progress },
            PlayState::Stopped => MediaPlayback::Stopped,
        };
        if let Err(e) = self.controls.set_playback(playback) {
            tracing::debug!(error = ?e, "now playing state");
        }
    }
}

#[cfg(windows)]
fn window_handle(cc: &eframe::CreationContext<'_>) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

/// Only Windows ties the controls to a window.
#[cfg(not(windows))]
const fn window_handle(_cc: &eframe::CreationContext<'_>) -> Option<*mut std::ffi::c_void> {
    None
}

/// Send the state again when it changed, or when the position no longer
/// matches where steady playback would be (a seek): the system clock runs the
/// progress bar on its own between updates.
fn needs_update(
    sent: Option<(PlayState, f64, Instant)>,
    state: PlayState,
    position: f64,
    now: Instant,
) -> bool {
    let Some((was, at, when)) = sent else {
        return true;
    };
    if was != state {
        return true;
    }
    let expected = if state == PlayState::Playing {
        at + now.duration_since(when).as_secs_f64()
    } else {
        at
    };
    (position - expected).abs() > 2.0
}

fn remote(event: &MediaControlEvent) -> Option<Remote> {
    let seconds = |direction: SeekDirection, secs: f64| match direction {
        SeekDirection::Forward => secs,
        SeekDirection::Backward => -secs,
    };
    Some(match *event {
        MediaControlEvent::Play => Remote::Play,
        MediaControlEvent::Pause => Remote::Pause,
        MediaControlEvent::Toggle => Remote::Toggle,
        MediaControlEvent::Next => Remote::Next,
        MediaControlEvent::Previous => Remote::Restart,
        MediaControlEvent::Stop => Remote::Stop,
        MediaControlEvent::Seek(direction) => Remote::SeekBy(seconds(direction, SEEK_SECS)),
        MediaControlEvent::SeekBy(direction, by) => {
            Remote::SeekBy(seconds(direction, by.as_secs_f64()))
        }
        MediaControlEvent::SetPosition(MediaPosition(at)) => Remote::SeekTo(at.as_secs_f64()),
        MediaControlEvent::SetVolume(volume) => Remote::Volume((volume * 100.0).clamp(0.0, 100.0)),
        MediaControlEvent::Raise => Remote::Raise,
        MediaControlEvent::Quit => Remote::Quit,
        _ => return None,
    })
}

/// Raises the window, for a Raise press or a second launch.
pub fn raise(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_presses_into_player_actions() {
        assert_eq!(remote(&MediaControlEvent::Toggle), Some(Remote::Toggle));
        assert_eq!(remote(&MediaControlEvent::Previous), Some(Remote::Restart));
        assert_eq!(
            remote(&MediaControlEvent::Seek(SeekDirection::Backward)),
            Some(Remote::SeekBy(-10.0))
        );
        assert_eq!(
            remote(&MediaControlEvent::SeekBy(
                SeekDirection::Forward,
                Duration::from_secs(30)
            )),
            Some(Remote::SeekBy(30.0))
        );
        assert_eq!(
            remote(&MediaControlEvent::SetVolume(0.5)),
            Some(Remote::Volume(50.0))
        );
        assert_eq!(remote(&MediaControlEvent::SetShuffle(true)), None);
    }

    #[test]
    fn sends_the_state_only_when_it_changes_or_jumps() {
        let start = Instant::now();
        let later = start + Duration::from_secs(10);
        assert!(needs_update(None, PlayState::Playing, 0.0, start));
        let sent = Some((PlayState::Playing, 100.0, start));
        // Playing on as expected: nothing to send.
        assert!(!needs_update(sent, PlayState::Playing, 110.0, later));
        // A seek.
        assert!(needs_update(sent, PlayState::Playing, 300.0, later));
        // Paused.
        assert!(needs_update(sent, PlayState::Paused, 110.0, later));
        let paused = Some((PlayState::Paused, 100.0, start));
        assert!(!needs_update(paused, PlayState::Paused, 100.0, later));
    }
}
