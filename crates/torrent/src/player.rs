//! Video playback through libmpv, embedded in the app window.
//!
//! mpv decodes video and plays audio in-process; the window draws its frames with
//! mpv's render API (see the app's `video` module). One player lives for the whole
//! run. A background thread turns mpv events into [`PlayerEvent`]s for the controller.

use anyhow::Context as _;
use libmpv2::Format;
use libmpv2::events::{Event, PropertyData};
use tokio::sync::mpsc;

pub use libmpv2::Mpv;

/// Something that happened in the player.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// Playback position changed.
    Position {
        /// Seconds from the start.
        secs: f64,
    },
    /// The length of the current file became known.
    Duration {
        /// Total length in seconds.
        secs: f64,
    },
    /// The first frame of a newly loaded file (or after a seek) is on screen.
    Started,
    /// Playback paused to wait for data, or resumed after waiting.
    Buffering {
        /// True while waiting for data.
        stalled: bool,
    },
    /// The current file played to its end.
    Finished,
    /// Playback was stopped and nothing is loaded.
    Closed,
}

/// mpv options: render through the app (`vo=libmpv`), keep the last frame at the end
/// of a file so the app decides what comes next, and buffer generously for torrents.
const OPTIONS: &[(&str, &str)] = &[
    ("vo", "libmpv"),
    ("hwdec", "auto-safe"),
    // Draw frames without waiting for their display time: mpv renders on the UI
    // thread, and its default 50 ms wait made scrolling stutter during playback.
    ("video-timing-offset", "0"),
    ("idle", "yes"),
    ("keep-open", "yes"),
    ("ytdl", "no"),
    ("cache", "yes"),
    ("demuxer-max-bytes", "256MiB"),
    ("demuxer-readahead-secs", "60"),
    ("input-default-bindings", "no"),
    // One clean subtitle look for every file: white text, thin dark outline, soft
    // shadow. "force" also restyles styled (ASS) tracks that ship odd colours.
    ("sub-ass-override", "force"),
    ("sub-font", "Helvetica Neue"),
    ("sub-font-size", "46"),
    ("sub-bold", "no"),
    ("sub-color", "#FFFFFFFF"),
    ("sub-border-style", "outline-and-shadow"),
    ("sub-outline-size", "2.2"),
    ("sub-outline-color", "#E6000000"),
    ("sub-shadow-offset", "1.5"),
    ("sub-shadow-color", "#99000000"),
    ("sub-spacing", "0.3"),
    ("osc", "no"),
    ("terminal", "no"),
];

/// Property observations: (name, format, id).
const OBSERVED: &[(&str, Format, u64)] = &[
    ("time-pos", Format::Double, 1),
    ("duration", Format::Double, 2),
    ("paused-for-cache", Format::Flag, 3),
    ("eof-reached", Format::Flag, 4),
    ("idle-active", Format::Flag, 5),
];

/// Preferred track languages, as mpv language lists (`en,eng`).
pub struct Languages<'a> {
    /// Subtitle languages in order of preference.
    pub subtitles: &'a str,
    /// Audio languages in order of preference; empty keeps the default track.
    pub audio: &'a str,
}

/// The embedded mpv instance.
pub struct Player {
    mpv: &'static Mpv,
}

impl Player {
    /// Starts libmpv and a thread that reports its events on `events`.
    ///
    /// The mpv handle lives until the process exits: the window keeps a render
    /// context that borrows it for the whole run.
    ///
    /// # Errors
    /// Fails when libmpv cannot be initialised.
    pub fn new(events: mpsc::Sender<PlayerEvent>) -> anyhow::Result<Self> {
        let mpv = Mpv::with_initializer(|init| {
            for (name, value) in OPTIONS {
                init.set_option(name, *value)?;
            }
            Ok(())
        })
        .map_err(|e| anyhow::anyhow!("starting libmpv: {e}"))?;
        let mpv: &'static Mpv = Box::leak(Box::new(mpv));

        let client = mpv
            .create_client(Some("sajilo-events"))
            .map_err(|e| anyhow::anyhow!("creating mpv client: {e}"))?;
        for (name, format, id) in OBSERVED {
            client
                .observe_property(name, *format, *id)
                .map_err(|e| anyhow::anyhow!("observing {name}: {e}"))?;
        }
        std::thread::Builder::new()
            .name("mpv-events".into())
            .spawn(move || forward_events(&client, &events))
            .context("starting mpv event thread")?;
        Ok(Self { mpv })
    }

    /// The mpv handle, for the window's renderer and transport controls.
    #[must_use]
    pub const fn mpv(&self) -> &'static Mpv {
        self.mpv
    }

    /// Plays `url`, starting `start_secs` in, titled `title`, with the given external
    /// subtitle files and language preferences.
    ///
    /// # Errors
    /// Fails when mpv rejects the command.
    pub fn load(
        &self,
        url: &str,
        start_secs: f64,
        title: &str,
        subtitles: &[String],
        languages: &Languages<'_>,
    ) -> anyhow::Result<()> {
        let mpv = self.mpv;
        mpv.set_property("start", format!("{start_secs:.1}"))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("force-media-title", title)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("slang", languages.subtitles)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        mpv.set_property("alang", languages.audio)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        // `sub-files` applies to the next file loaded; `change-list ... append` takes one
        // item verbatim, so URLs with ':' are safe.
        mpv.command("change-list", &["sub-files", "clr", ""])
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        for subtitle in subtitles {
            mpv.command("change-list", &["sub-files", "append", subtitle])
                .map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        mpv.command("loadfile", &[url, "replace"])
            .map_err(|e| anyhow::anyhow!("loading video: {e}"))?;
        mpv.set_property("pause", false)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(())
    }

    /// Adds a subtitle file to what is playing and switches to it, without
    /// interrupting playback.
    ///
    /// # Errors
    /// Fails when mpv cannot read the file.
    pub fn add_subtitle(&self, path: &str) -> anyhow::Result<()> {
        self.mpv
            .command("sub-add", &[path, "select"])
            .map_err(|e| anyhow::anyhow!("adding subtitle: {e}"))
    }

    /// Stops playback and unloads the file.
    ///
    /// # Errors
    /// Fails when mpv rejects the command.
    pub fn stop(&self) -> anyhow::Result<()> {
        self.mpv
            .command("stop", &[])
            .map_err(|e| anyhow::anyhow!("stopping video: {e}"))
    }
}

fn forward_events(client: &Mpv, events: &mpsc::Sender<PlayerEvent>) {
    loop {
        let Some(result) = client.wait_event(1.0) else {
            continue;
        };
        let event = match result {
            Ok(Event::Shutdown) => {
                let _closed_receiver_is_fine = events.blocking_send(PlayerEvent::Closed);
                return;
            }
            Ok(event) => map_event(&event),
            Err(e) => {
                tracing::debug!(error = %e, "mpv event");
                None
            }
        };
        if let Some(event) = event
            && events.blocking_send(event).is_err()
        {
            return;
        }
    }
}

/// Turns an mpv event into a player event, ignoring the rest.
fn map_event(event: &Event<'_>) -> Option<PlayerEvent> {
    match event {
        Event::PlaybackRestart => Some(PlayerEvent::Started),
        Event::PropertyChange { name, change, .. } => match (*name, change) {
            ("time-pos", PropertyData::Double(secs)) => Some(PlayerEvent::Position { secs: *secs }),
            ("duration", PropertyData::Double(secs)) => Some(PlayerEvent::Duration { secs: *secs }),
            ("paused-for-cache", PropertyData::Flag(stalled)) => {
                Some(PlayerEvent::Buffering { stalled: *stalled })
            }
            ("eof-reached", PropertyData::Flag(true)) => Some(PlayerEvent::Finished),
            ("idle-active", PropertyData::Flag(true)) => Some(PlayerEvent::Closed),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change<'a>(name: &'a str, change: PropertyData<'a>) -> Event<'a> {
        Event::PropertyChange {
            name,
            change,
            reply_userdata: 0,
        }
    }

    #[test]
    fn maps_properties() {
        assert_eq!(
            map_event(&change("time-pos", PropertyData::Double(12.5))),
            Some(PlayerEvent::Position { secs: 12.5 })
        );
        assert_eq!(
            map_event(&change("duration", PropertyData::Double(1500.0))),
            Some(PlayerEvent::Duration { secs: 1500.0 })
        );
        assert_eq!(
            map_event(&change("paused-for-cache", PropertyData::Flag(true))),
            Some(PlayerEvent::Buffering { stalled: true })
        );
        assert_eq!(map_event(&change("time-pos", PropertyData::None)), None);
    }

    #[test]
    fn end_of_file_and_idle() {
        assert_eq!(
            map_event(&change("eof-reached", PropertyData::Flag(true))),
            Some(PlayerEvent::Finished)
        );
        assert_eq!(
            map_event(&change("eof-reached", PropertyData::Flag(false))),
            None
        );
        assert_eq!(
            map_event(&change("idle-active", PropertyData::Flag(true))),
            Some(PlayerEvent::Closed)
        );
        assert_eq!(
            map_event(&Event::EndFile(libmpv2::mpv_end_file_reason::Eof)),
            None
        );
        assert_eq!(
            map_event(&Event::PlaybackRestart),
            Some(PlayerEvent::Started)
        );
    }
}
