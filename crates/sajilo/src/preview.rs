//! Hover previews: a second, muted mpv that plays a title inside its card.
//!
//! Cards ask for a preview through egui's temporary data ([`Request`]); the app
//! loads it after a short hover, and once frames arrive the card draws them
//! ([`Showing`]). Leaving the card stops playback so nothing keeps streaming.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use eframe::egui;
use libmpv2::events::{Event, PropertyData};
use libmpv2::{Format, Mpv};

use crate::video::VideoSurface;

/// Seconds a card must be hovered before its preview starts.
const HOVER_DELAY_SECS: f64 = 0.6;

const OPTIONS: &[(&str, &str)] = &[
    ("vo", "libmpv"),
    ("hwdec", "auto-safe"),
    // Draw frames without waiting for their display time: mpv renders on the UI
    // thread, and its default 50 ms wait made scrolling stutter during playback.
    ("video-timing-offset", "0"),
    ("idle", "yes"),
    ("keep-open", "yes"),
    ("loop-file", "inf"),
    ("mute", "yes"),
    ("aid", "no"),
    ("sid", "no"),
    ("ytdl", "no"),
    ("cache", "yes"),
    ("demuxer-max-bytes", "32MiB"),
    ("input-default-bindings", "no"),
    ("osc", "no"),
    ("terminal", "no"),
];

/// What a hovered card wants previewed, written into egui's temp data each frame.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    /// Stream URL of the video.
    pub url: String,
    /// mpv start position, e.g. `"300"` or `"10%"`.
    pub start: String,
    /// Pixel size to render at.
    pub size: [i32; 2],
}

/// The preview frame available this frame, for the card whose URL matches.
#[expect(dead_code, reason = "kept for hover preview integration")]
#[derive(Clone)]
pub struct Showing {
    pub url: String,
    pub texture: egui::TextureId,
}

fn request_id() -> egui::Id {
    egui::Id::NULL.with("sajilo-preview-request")
}

fn showing_id() -> egui::Id {
    egui::Id::NULL.with("sajilo-preview-showing")
}

/// Called by a hovered card: asks for a preview and returns the frame to draw, if
/// one is ready for this card.
#[expect(dead_code, reason = "kept for hover preview integration")]
pub fn ask(ctx: &egui::Context, request: Request) -> Option<egui::TextureId> {
    let showing = ctx.data(|d| d.get_temp::<Showing>(showing_id()));
    let texture = showing.filter(|s| s.url == request.url).map(|s| s.texture);
    ctx.data_mut(|d| d.insert_temp(request_id(), request));
    texture
}

struct PreviewReady {
    has_time_pos: AtomicBool,
    paused_for_cache: AtomicBool,
    has_video: AtomicBool,
}

impl PreviewReady {
    const fn new() -> Self {
        Self {
            has_time_pos: AtomicBool::new(false),
            paused_for_cache: AtomicBool::new(true),
            has_video: AtomicBool::new(false),
        }
    }

    fn is_playing(&self) -> bool {
        self.has_time_pos.load(Ordering::Acquire)
            && !self.paused_for_cache.load(Ordering::Acquire)
            && self.has_video.load(Ordering::Acquire)
    }
}

enum PreviewCmd {
    Load { url: String, start: String },
    Stop,
}

pub struct Preview {
    surface: VideoSurface,
    ready: Arc<PreviewReady>,
    cmds: mpsc::Sender<PreviewCmd>,
    /// The URL hovered and since when.
    hovered: Option<(String, f64)>,
    loaded: Option<String>,
}

impl Preview {
    /// Starts the preview player on the window's OpenGL context.
    ///
    /// # Errors
    /// Fails when libmpv or the OpenGL connection cannot start.
    pub fn new(cc: &eframe::CreationContext<'_>) -> anyhow::Result<Self> {
        let mpv = Mpv::with_initializer(|init| {
            for (name, value) in OPTIONS {
                init.set_option(name, *value)?;
            }
            Ok(())
        })
        .map_err(|e| anyhow::anyhow!("starting the preview player: {e}"))?;
        let mpv: &'static Mpv = Box::leak(Box::new(mpv));
        let surface = VideoSurface::new(cc, mpv)?;
        let ready = Arc::new(PreviewReady::new());

        let client = mpv
            .create_client(Some("sajilo-preview-events"))
            .map_err(|e| anyhow::anyhow!("creating preview event client: {e}"))?;
        client
            .observe_property("time-pos", Format::Double, 1)
            .map_err(|e| anyhow::anyhow!("observing preview time-pos: {e}"))?;
        client
            .observe_property("paused-for-cache", Format::Flag, 2)
            .map_err(|e| anyhow::anyhow!("observing preview paused-for-cache: {e}"))?;
        client
            .observe_property("video-params/w", Format::Int64, 3)
            .map_err(|e| anyhow::anyhow!("observing preview video-params/w: {e}"))?;

        let ready_events = Arc::clone(&ready);
        std::thread::Builder::new()
            .name("mpv-preview-events".into())
            .spawn(move || watch_preview_events(&client, &ready_events))
            .map_err(|e| anyhow::anyhow!("starting preview event thread: {e}"))?;

        let (cmds, cmd_rx) = mpsc::channel::<PreviewCmd>();
        std::thread::Builder::new()
            .name("mpv-preview-cmd".into())
            .spawn(move || run_preview_cmds(mpv, &cmd_rx))
            .map_err(|e| anyhow::anyhow!("starting preview command thread: {e}"))?;

        Ok(Self {
            surface,
            ready,
            cmds,
            hovered: None,
            loaded: None,
        })
    }

    /// Call at the start of each frame: acts on last frame's request and publishes
    /// the frame cards can draw this time.
    pub fn begin_frame(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let request = ctx.data_mut(|d| {
            let request = d.get_temp::<Request>(request_id());
            d.remove::<Request>(request_id());
            request
        });
        let now = ctx.input(|i| i.time);
        let Some(request) = request else {
            self.hovered = None;
            self.stop();
            ctx.data_mut(|d| d.remove::<Showing>(showing_id()));
            return;
        };
        match &self.hovered {
            Some((url, _)) if *url == request.url => {}
            _ => self.hovered = Some((request.url.clone(), now)),
        }
        let since = self.hovered.as_ref().map_or(now, |(_, since)| *since);
        if now - since < HOVER_DELAY_SECS {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else if self.loaded.as_ref() != Some(&request.url) {
            let _ = self.cmds.send(PreviewCmd::Load {
                url: request.url.clone(),
                start: request.start,
            });
            self.loaded = Some(request.url.clone());
        }

        let playing = self.loaded.as_ref() == Some(&request.url) && self.ready.is_playing();
        let showing = if playing {
            self.surface
                .texture(frame, request.size)
                .map(|texture| Showing {
                    url: request.url,
                    texture,
                })
        } else {
            None
        };
        ctx.data_mut(|d| match showing {
            Some(showing) => {
                d.insert_temp(showing_id(), showing);
            }
            None => {
                d.remove::<Showing>(showing_id());
            }
        });
    }

    fn stop(&mut self) {
        if self.loaded.take().is_some() {
            let _ = self.cmds.send(PreviewCmd::Stop);
        }
    }
}

fn watch_preview_events(client: &Mpv, ready: &PreviewReady) {
    loop {
        let Some(result) = client.wait_event(1.0) else {
            continue;
        };
        match result {
            Ok(Event::Shutdown) => return,
            Ok(Event::StartFile) => {
                ready.has_time_pos.store(false, Ordering::Release);
                ready.has_video.store(false, Ordering::Release);
            }
            Ok(Event::PropertyChange { name, change, .. }) => match (name, change) {
                ("time-pos", PropertyData::Double(_)) => {
                    ready.has_time_pos.store(true, Ordering::Release);
                }
                ("time-pos", PropertyData::None) => {
                    ready.has_time_pos.store(false, Ordering::Release);
                }
                ("paused-for-cache", PropertyData::Flag(stalled)) => {
                    ready.paused_for_cache.store(stalled, Ordering::Release);
                }
                ("video-params/w", PropertyData::Int64(w)) => {
                    ready.has_video.store(w > 0, Ordering::Release);
                }
                ("video-params/w", PropertyData::None) => {
                    ready.has_video.store(false, Ordering::Release);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn run_preview_cmds(mpv: &'static Mpv, rx: &mpsc::Receiver<PreviewCmd>) {
    while let Ok(cmd) = rx.recv() {
        // Coalesce queued commands so rapid hover changes only load the latest URL.
        let mut latest = cmd;
        while let Ok(newer) = rx.try_recv() {
            latest = newer;
        }
        match latest {
            PreviewCmd::Load { url, start } => {
                let _ = mpv.set_property("start", start.as_str());
                let _ = mpv.command("loadfile", &[url.as_str(), "replace"]);
                let _ = mpv.set_property("pause", false);
            }
            PreviewCmd::Stop => {
                let _ = mpv.command("stop", &[]);
            }
        }
    }
}
