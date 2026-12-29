//! Draws mpv's video into an OpenGL texture that egui shows like any other image.
//!
//! mpv renders each new frame into a framebuffer we own; the framebuffer's texture
//! is registered with egui once, so the video can be placed anywhere in the layout.
#![expect(
    unsafe_code,
    reason = "creating and resizing the OpenGL framebuffer goes through glow, whose calls are unsafe FFI; mpv's drawing calls are C"
)]

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use eframe::egui;
use glow::HasContext as _;
use libmpv2::Mpv;
use libmpv2_sys as sys;

type ProcAddress = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

/// Hands eframe's GL function loader to mpv.
struct GlLoader(ProcAddress);

/// mpv asking for one OpenGL function by name.
unsafe extern "C" fn gl_function(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: mpv passes back the `GlLoader` given to `Painter::new`, alive until
    // that returns, and a C string.
    let (loader, name) = unsafe { (&*ctx.cast::<GlLoader>(), CStr::from_ptr(name)) };
    (loader.0)(name).cast_mut()
}

type Callback = Box<dyn Fn() + Send + Sync>;

/// mpv saying there is a new picture.
unsafe extern "C" fn new_picture(ctx: *mut c_void) {
    // SAFETY: the callback given to `Painter::new`, freed only after mpv let go of it.
    unsafe { (*ctx.cast::<Callback>())() }
}

/// mpv's drawing half. `libmpv2` has one too, but its `render` always waits for
/// mpv's own video thread, with no limit: when that is held up, so is the window.
struct Painter {
    ctx: *mut sys::mpv_render_context,
    callback: *mut Callback,
}

impl Painter {
    fn new(mpv: &'static Mpv, mut loader: GlLoader, on_new: Callback) -> anyhow::Result<Self> {
        let mut gl = sys::mpv_opengl_init_params {
            get_proc_address: Some(gl_function),
            get_proc_address_ctx: (&raw mut loader).cast(),
        };
        let mut params = [
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                sys::MPV_RENDER_API_TYPE_OPENGL.as_ptr().cast_mut().cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                (&raw mut gl).cast(),
            ),
            END,
        ];
        let mut ctx = std::ptr::null_mut();
        // SAFETY: `params` and what it points to live until the call returns, and
        // `mpv` lives as long as the app.
        let code = unsafe {
            sys::mpv_render_context_create(&raw mut ctx, mpv.ctx.as_ptr(), params.as_mut_ptr())
        };
        anyhow::ensure!(
            code >= 0 && !ctx.is_null(),
            "connecting mpv to OpenGL: error {code}"
        );
        let callback = Box::into_raw(Box::new(on_new));
        // SAFETY: `callback` is freed in `drop`, after the context.
        unsafe {
            sys::mpv_render_context_set_update_callback(ctx, Some(new_picture), callback.cast());
        }
        Ok(Self { ctx, callback })
    }

    /// Draws the newest picture into `fbo`, without waiting for its time or for
    /// mpv. Returns mpv's error code when it can't.
    fn draw(&self, fbo: i32, [w, h]: [i32; 2]) -> Result<(), i32> {
        let mut target = sys::mpv_opengl_fbo {
            fbo,
            w,
            h,
            internal_format: 0,
        };
        let mut wait: c_int = 0;
        let mut params = [
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_FBO,
                (&raw mut target).cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                (&raw mut wait).cast(),
            ),
            END,
        ];
        // SAFETY: the context is alive, OpenGL is current on this thread, and
        // `params` lives until the call returns.
        let code = unsafe { sys::mpv_render_context_render(self.ctx, params.as_mut_ptr()) };
        if code < 0 { Err(code) } else { Ok(()) }
    }

    /// Tells mpv the picture has been handed over.
    fn shown(&self) {
        // SAFETY: the context is alive.
        unsafe { sys::mpv_render_context_report_swap(self.ctx) }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        // SAFETY: made in `new` and not used after this; mpv stops calling the
        // callback before `free` returns.
        unsafe {
            sys::mpv_render_context_free(self.ctx);
            drop(Box::from_raw(self.callback));
        }
    }
}

const fn param(type_: sys::mpv_render_param_type, data: *mut c_void) -> sys::mpv_render_param {
    sys::mpv_render_param { type_, data }
}

/// Ends a list of parameters.
const END: sys::mpv_render_param = param(0, std::ptr::null_mut());

struct Target {
    framebuffer: glow::Framebuffer,
    texture: glow::Texture,
    id: egui::TextureId,
    size: [i32; 2],
}

/// Saves the OpenGL state that `mpv` or our FBO clear mutates and restores it
/// on drop so `eframe`/`egui`'s painter state stays intact across frames.
struct GlStateGuard<'a> {
    gl: &'a glow::Context,
    draw_fbo: Option<glow::Framebuffer>,
    read_fbo: Option<glow::Framebuffer>,
    viewport: [i32; 4],
    scissor_enabled: bool,
    scissor_box: [i32; 4],
    blend_enabled: bool,
    active_texture: u32,
}

impl<'a> GlStateGuard<'a> {
    unsafe fn save(gl: &'a glow::Context) -> Self {
        let fbo_from_i32 = |v: i32| {
            u32::try_from(v)
                .ok()
                .and_then(std::num::NonZeroU32::new)
                .map(glow::NativeFramebuffer)
        };
        // SAFETY: caller ensures the GL context is current.
        unsafe {
            let draw_fbo = fbo_from_i32(gl.get_parameter_i32(glow::DRAW_FRAMEBUFFER_BINDING));
            let read_fbo = fbo_from_i32(gl.get_parameter_i32(glow::READ_FRAMEBUFFER_BINDING));
            let mut viewport = [0_i32; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            let scissor_enabled = gl.is_enabled(glow::SCISSOR_TEST);
            let mut scissor_box = [0_i32; 4];
            gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut scissor_box);
            let blend_enabled = gl.is_enabled(glow::BLEND);
            let active_texture =
                u32::try_from(gl.get_parameter_i32(glow::ACTIVE_TEXTURE)).unwrap_or(glow::TEXTURE0);
            Self {
                gl,
                draw_fbo,
                read_fbo,
                viewport,
                scissor_enabled,
                scissor_box,
                blend_enabled,
                active_texture,
            }
        }
    }
}

impl Drop for GlStateGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: GL context is still current for the duration of the frame.
        unsafe {
            self.gl
                .bind_framebuffer(glow::DRAW_FRAMEBUFFER, self.draw_fbo);
            self.gl
                .bind_framebuffer(glow::READ_FRAMEBUFFER, self.read_fbo);
            self.gl.viewport(
                self.viewport[0],
                self.viewport[1],
                self.viewport[2],
                self.viewport[3],
            );
            if self.scissor_enabled {
                self.gl.enable(glow::SCISSOR_TEST);
            } else {
                self.gl.disable(glow::SCISSOR_TEST);
            }
            self.gl.scissor(
                self.scissor_box[0],
                self.scissor_box[1],
                self.scissor_box[2],
                self.scissor_box[3],
            );
            if self.blend_enabled {
                self.gl.enable(glow::BLEND);
            } else {
                self.gl.disable(glow::BLEND);
            }
            self.gl.active_texture(self.active_texture);
            self.gl.color_mask(true, true, true, true);
        }
    }
}

/// Two small copies of the picture a moment apart, faded from one to the other.
#[derive(Clone, Copy)]
pub struct Ambient {
    pub before: egui::TextureId,
    pub now: egui::TextureId,
    taken: Instant,
}

impl Ambient {
    /// How far the newer copy has come in, 0 to 1.
    pub fn mix(&self) -> f32 {
        (self.taken.elapsed().as_secs_f32() / AMBIENT_EVERY.as_secs_f32()).min(1.0)
    }
}

/// How often the glow takes the picture's colours again.
const AMBIENT_EVERY: Duration = Duration::from_millis(400);

/// The picture is made small in two steps: in one, most of it would be passed over.
const MIDDLE: [i32; 2] = [160, 90];
const SMALL: [i32; 2] = [16, 9];

struct AmbientTargets {
    middle: Target,
    small: [Target; 2],
    /// Which of `small` is newer.
    newer: usize,
    taken: Instant,
}

/// mpv's render context plus the texture it draws into.
pub struct VideoSurface {
    gl: Arc<glow::Context>,
    render: Painter,
    new_frame: Arc<AtomicBool>,
    target: Option<Target>,
    has_fresh_frame: bool,
    ambient: Option<AmbientTargets>,
    drawing: Drawing,
}

/// Time spent drawing the video, which holds up the window meanwhile. Kept so
/// the log can tell whether that is ever what makes a frame slow.
#[derive(Default)]
struct Drawing {
    last: Duration,
    worst: Duration,
    total: Duration,
    pictures: u32,
}

impl Drawing {
    /// Pictures between two lines in the log: about a minute of film.
    const EVERY: u32 = 1500;

    fn note(&mut self, took: Duration) {
        self.last = took;
        self.worst = self.worst.max(took);
        self.total += took;
        self.pictures += 1;
        if self.pictures == Self::EVERY {
            let average_us = (self.total / self.pictures).as_micros();
            let worst_ms = self.worst.as_millis();
            tracing::info!(average_us, worst_ms, "drawing the video");
            *self = Self {
                last: took,
                ..Self::default()
            };
        }
    }
}

impl VideoSurface {
    /// Connects mpv to the window's OpenGL context.
    ///
    /// # Errors
    /// Fails when the window is not using the OpenGL renderer or mpv rejects the context.
    pub fn new(cc: &eframe::CreationContext<'_>, mpv: &'static Mpv) -> anyhow::Result<Self> {
        let gl = cc.gl.clone().context("the window is not using OpenGL")?;
        let loader = cc
            .get_proc_address
            .clone()
            .context("no OpenGL function loader")?;
        let new_frame = Arc::new(AtomicBool::new(true));
        let (flag, ctx) = (new_frame.clone(), cc.egui_ctx.clone());
        let on_new = Box::new(move || {
            flag.store(true, Ordering::Release);
            ctx.request_repaint();
        });
        let render = Painter::new(mpv, GlLoader(loader), on_new)?;
        Ok(Self {
            gl,
            render,
            new_frame,
            target: None,
            has_fresh_frame: false,
            ambient: None,
            drawing: Drawing::default(),
        })
    }

    /// Clears the FBO to opaque black and marks the surface as having no fresh
    /// frame yet, preventing stale frames from flashing when switching titles or
    /// Live TV channels.
    pub fn clear(&mut self) {
        self.has_fresh_frame = false;
        self.new_frame.store(false, Ordering::Release);
        if let Some(target) = &self.target {
            // SAFETY: plain state changes on the context eframe made current for this
            // frame; the framebuffer is ours and owned by this struct.
            unsafe {
                let _guard = GlStateGuard::save(&self.gl);
                self.gl.disable(glow::SCISSOR_TEST);
                self.gl
                    .bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
                self.gl.clear_color(0.0, 0.0, 0.0, 1.0);
                self.gl.clear(glow::COLOR_BUFFER_BIT);
            }
        }
    }

    /// Has the picture drawn again: what is in the texture may be from the
    /// video before the one mpv plays now.
    pub fn draw_again(&mut self) {
        self.has_fresh_frame = false;
        self.new_frame.store(true, Ordering::Release);
    }

    /// Gives back the memory of the last video's picture, once nothing shows it.
    pub fn shrink(&mut self, frame: &mut eframe::Frame) {
        const LEAST: [i32; 2] = [16, 16];
        if self.target.as_ref().is_some_and(|t| t.size != LEAST) {
            self.has_fresh_frame = false;
            if let Err(e) = self.ensure_target(frame, LEAST) {
                tracing::warn!(error = %e, "video texture");
            }
        }
    }

    /// How long the last picture took to draw, once.
    pub const fn take_last_draw(&mut self) -> Duration {
        std::mem::replace(&mut self.drawing.last, Duration::ZERO)
    }

    /// Whether `mpv` has rendered at least one fresh frame since the last `clear()`.
    #[must_use]
    pub const fn has_fresh_frame(&self) -> bool {
        self.has_fresh_frame
    }

    /// Renders the newest frame at `size` pixels when there is one, and returns the
    /// texture to draw. Call once per frame while something is playing.
    pub fn texture(
        &mut self,
        frame: &mut eframe::Frame,
        size: [i32; 2],
    ) -> Option<egui::TextureId> {
        let size = [size[0].clamp(16, 8192), size[1].clamp(16, 8192)];
        let resized = match self.ensure_target(frame, size) {
            Ok(resized) => resized,
            Err(e) => {
                tracing::warn!(error = %e, "video texture");
                return None;
            }
        };
        let target = self.target.as_ref()?;
        let got_new = self.new_frame.swap(false, Ordering::AcqRel);
        if got_new {
            self.has_fresh_frame = true;
        }
        if resized || got_new {
            let started = Instant::now();
            let fbo = i32::try_from(target.framebuffer.0.get()).unwrap_or(0);
            // SAFETY: eframe's GL context is current; `GlStateGuard` restores FBO,
            // viewport, scissor, blend, and active texture unit on drop.
            unsafe {
                let _guard = GlStateGuard::save(&self.gl);
                if let Err(e) = self.render.draw(fbo, size) {
                    tracing::warn!(error = e, "mpv render");
                }
                // mpv's subtitle blending also writes the alpha channel, leaving text partly
                // transparent; egui would then blend the dark page through it, so the text
                // looked dark with a light edge. Force the frame opaque with scissor off.
                self.gl.disable(glow::SCISSOR_TEST);
                self.gl
                    .bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
                self.gl.color_mask(false, false, false, true);
                self.gl.clear_color(0.0, 0.0, 0.0, 1.0);
                self.gl.clear(glow::COLOR_BUFFER_BIT);
            }
            self.render.shown();
            self.drawing.note(started.elapsed());
        }
        self.has_fresh_frame.then_some(target.id)
    }

    /// The picture's colours, for the bars around it. `aspect` is the picture's
    /// width over its height.
    pub fn ambient(&mut self, frame: &mut eframe::Frame, aspect: f64) -> Option<Ambient> {
        let (framebuffer, size) = self
            .target
            .as_ref()
            .filter(|_| self.has_fresh_frame && aspect > 0.0)
            .map(|t| (t.framebuffer, t.size))?;
        let targets = match &mut self.ambient {
            Some(targets) => targets,
            none => {
                let mut make = |size| {
                    // SAFETY: on the UI thread, with eframe's GL context current.
                    unsafe { make_target(&self.gl, frame, None, size) }
                        .inspect_err(|e| tracing::warn!(error = %e, "ambient light"))
                        .ok()
                };
                none.insert(AmbientTargets {
                    middle: make(MIDDLE)?,
                    small: [make(SMALL)?, make(SMALL)?],
                    newer: 0,
                    taken: Instant::now()
                        .checked_sub(AMBIENT_EVERY)
                        .unwrap_or_else(Instant::now),
                })
            }
        };
        if targets.taken.elapsed() >= AMBIENT_EVERY {
            targets.taken = Instant::now();
            targets.newer = 1 - targets.newer;
            let [x, y, right, top] = picture_in(size, aspect);
            // SAFETY: as above; the framebuffers are ours and `GlStateGuard` puts
            // back what was bound.
            unsafe {
                let _guard = GlStateGuard::save(&self.gl);
                self.gl.disable(glow::SCISSOR_TEST);
                copy(&self.gl, framebuffer, [x, y, right, top], &targets.middle);
                copy(
                    &self.gl,
                    targets.middle.framebuffer,
                    [0, 0, MIDDLE[0], MIDDLE[1]],
                    &targets.small[targets.newer],
                );
            }
        }
        Some(Ambient {
            before: targets.small[1 - targets.newer].id,
            now: targets.small[targets.newer].id,
            taken: targets.taken,
        })
    }

    /// The texture with the last frame drawn, even after playback stopped.
    pub fn last_texture(&self) -> Option<egui::TextureId> {
        self.target
            .as_ref()
            .filter(|_| self.has_fresh_frame)
            .map(|t| t.id)
    }

    /// Creates the framebuffer and texture, or resizes the texture's storage in place
    /// so the id registered with egui stays valid. Returns whether anything changed.
    fn ensure_target(&mut self, frame: &mut eframe::Frame, size: [i32; 2]) -> Result<bool, String> {
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return Ok(false);
        }
        // SAFETY: on the UI thread, with eframe's GL context current.
        self.target = Some(unsafe { make_target(&self.gl, frame, self.target.as_ref(), size)? });
        Ok(true)
    }
}

/// Where a picture of `aspect` sits in a frame of `size`: left, bottom, right, top.
fn picture_in([width, height]: [i32; 2], aspect: f64) -> [i32; 4] {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a part of a size that fits"
    )]
    let part = |length: f64, most: i32| (length.round() as i32).clamp(1, most);
    let (w, h) = (f64::from(width), f64::from(height));
    let (pw, ph) = if w / h > aspect {
        (part(h * aspect, width), height)
    } else {
        (width, part(w / aspect, height))
    };
    let (x, y) = ((width - pw) / 2, (height - ph) / 2);
    [x, y, x + pw, y + ph]
}

/// Copies part of one framebuffer over the whole of another, scaled.
///
/// # Safety
/// The GL context must be current and both framebuffers alive.
unsafe fn copy(gl: &glow::Context, from: glow::Framebuffer, part: [i32; 4], to: &Target) {
    // SAFETY: the caller's promise.
    unsafe {
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(from));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(to.framebuffer));
        gl.blit_framebuffer(
            part[0],
            part[1],
            part[2],
            part[3],
            0,
            0,
            to.size[0],
            to.size[1],
            glow::COLOR_BUFFER_BIT,
            glow::LINEAR,
        );
    }
}

/// Makes a framebuffer with a texture of `size` behind it, or gives `old` that
/// size, so the id egui knows it by stays the same.
///
/// # Safety
/// The GL context must be current.
unsafe fn make_target(
    gl: &glow::Context,
    frame: &mut eframe::Frame,
    old: Option<&Target>,
    size: [i32; 2],
) -> Result<Target, String> {
    // SAFETY: all calls run on the UI thread with eframe's GL context current; the
    // objects are owned by this struct and only bound temporarily.
    let (framebuffer, texture) = unsafe {
        let texture = match old {
            Some(t) => t.texture,
            None => gl.create_texture()?,
        };
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            i32::try_from(glow::RGBA8).unwrap_or(0),
            size[0],
            size[1],
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        for (param, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, param, i32::try_from(value).unwrap_or(0));
        }
        gl.bind_texture(glow::TEXTURE_2D, None);

        let framebuffer = match old {
            Some(t) => t.framebuffer,
            None => gl.create_framebuffer()?,
        };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(texture),
            0,
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        (framebuffer, texture)
    };
    let id = old.map_or_else(|| frame.register_native_glow_texture(texture), |t| t.id);
    Ok(Target {
        framebuffer,
        texture,
        id,
        size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glow_leaves_the_bars_out() {
        assert_eq!(picture_in([1600, 900], 2.0), [0, 50, 1600, 850]);
        assert_eq!(picture_in([1600, 900], 1.0), [350, 0, 1250, 900]);
        assert_eq!(picture_in([16, 16], 1000.0), [0, 7, 16, 8]);
    }
}
