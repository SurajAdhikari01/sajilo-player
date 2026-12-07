//! Draws mpv's video into an OpenGL texture that egui shows like any other image.
//!
//! mpv renders each new frame into a framebuffer we own; the framebuffer's texture
//! is registered with egui once, so the video can be placed anywhere in the layout.
#![expect(
    unsafe_code,
    reason = "creating and resizing the OpenGL framebuffer goes through glow, whose calls are unsafe FFI; nothing else in the app needs unsafe"
)]

use std::ffi::{CStr, CString, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context as _;
use eframe::egui;
use glow::HasContext as _;
use libmpv2::Mpv;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType};

type ProcAddress = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

/// Hands eframe's GL function loader to mpv.
struct GlLoader(ProcAddress);

fn get_proc_address(loader: &GlLoader, name: &str) -> *mut c_void {
    CString::new(name).map_or(std::ptr::null_mut(), |name| (loader.0)(&name).cast_mut())
}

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

/// mpv's render context plus the texture it draws into.
pub struct VideoSurface {
    gl: Arc<glow::Context>,
    render: RenderContext<'static>,
    new_frame: Arc<AtomicBool>,
    target: Option<Target>,
    has_fresh_frame: bool,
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
        let mut render = mpv
            .create_render_context(vec![
                RenderParam::ApiType(RenderParamApiType::OpenGl),
                RenderParam::InitParams(OpenGLInitParams {
                    get_proc_address,
                    ctx: GlLoader(loader),
                }),
            ])
            .map_err(|e| anyhow::anyhow!("connecting mpv to OpenGL: {e}"))?;
        let new_frame = Arc::new(AtomicBool::new(true));
        let (flag, ctx) = (new_frame.clone(), cc.egui_ctx.clone());
        render.set_update_callback(move || {
            flag.store(true, Ordering::Release);
            ctx.request_repaint();
        });
        Ok(Self {
            gl,
            render,
            new_frame,
            target: None,
            has_fresh_frame: false,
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
            let fbo = i32::try_from(target.framebuffer.0.get()).unwrap_or(0);
            // SAFETY: eframe's GL context is current; `GlStateGuard` restores FBO,
            // viewport, scissor, blend, and active texture unit on drop.
            unsafe {
                let _guard = GlStateGuard::save(&self.gl);
                if let Err(e) = self.render.render::<GlLoader>(fbo, size[0], size[1], false) {
                    tracing::warn!(error = %e, "mpv render");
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
            self.render.report_swap();
        }
        self.has_fresh_frame.then_some(target.id)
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
        let gl = &self.gl;
        // SAFETY: all calls run on the UI thread with eframe's GL context current; the
        // objects are owned by this struct and only bound temporarily.
        let (framebuffer, texture) = unsafe {
            let texture = match &self.target {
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

            let framebuffer = match &self.target {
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
        let id = self
            .target
            .as_ref()
            .map_or_else(|| frame.register_native_glow_texture(texture), |t| t.id);
        self.target = Some(Target {
            framebuffer,
            texture,
            id,
            size,
        });
        Ok(true)
    }
}
