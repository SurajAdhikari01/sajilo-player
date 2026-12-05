//! Hover previews: a second, muted mpv that plays a title inside its card.
//!
//! Cards ask for a preview through egui's temporary data ([`Request`]); the app
//! loads it after a short hover, and once frames arrive the card draws them
//! ([`Showing`]). Leaving the card stops playback so nothing keeps streaming.

use eframe::egui;
use libmpv2::Mpv;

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

pub struct Preview {
    mpv: &'static Mpv,
    surface: VideoSurface,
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
        Ok(Self {
            mpv,
            surface,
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
            let _shown_as_no_preview = self.mpv.set_property("start", request.start.as_str());
            let _shown_as_no_preview = self.mpv.command("loadfile", &[&request.url, "replace"]);
            let _shown_as_no_preview = self.mpv.set_property("pause", false);
            self.loaded = Some(request.url.clone());
        }

        let playing = self.loaded.as_ref() == Some(&request.url)
            && self.mpv.get_property::<f64>("time-pos").is_ok()
            && !self
                .mpv
                .get_property::<bool>("paused-for-cache")
                .unwrap_or(true)
            && self.mpv.get_property::<i64>("video-params/w").is_ok();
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
            let _already_stopped_is_fine = self.mpv.command("stop", &[]);
        }
    }
}
