//! Where the picture is drawn.
//!
//! * macOS: a floating-point Core Animation layer *below* the (transparent) interface, so HDR
//!   video reaches the display's extended range. See `macos_video`.
//! * Windows with an HDR display: mpv's Direct3D renderer in a window behind the interface, see
//!   `win_video`.
//! * Linux with an HDR display on Wayland: an HDR surface below the interface, see `wayland_video`.
//! * Otherwise: inside egui's own GL surface; HDR is tone-mapped to SDR.

use std::sync::Arc;

use eframe::{egui, egui_glow, glow};

use crate::mpv::{GetProc, Mpv, NativeDisplay, Renderer};

pub enum Output {
    Inline(Arc<Renderer>),
    #[cfg(target_os = "macos")]
    Layer(crate::macos_video::VideoLayer),
    #[cfg(windows)]
    Window(crate::win_video::VideoWindow),
    #[cfg(target_os = "linux")]
    Surface(crate::wayland_video::VideoSurface),
}

/// An HDR display is connected and the window has to be transparent, with the picture behind it.
pub fn picture_behind() -> bool {
    use std::sync::OnceLock;
    static ANSWER: OnceLock<bool> = OnceLock::new();
    *ANSWER.get_or_init(|| {
        if std::env::var_os("KINORA_INLINE_VIDEO").is_some() {
            return false;
        }
        if cfg!(target_os = "macos") || std::env::var_os("KINORA_HDR_WINDOW").is_some() {
            return true;
        }
        #[cfg(windows)]
        return crate::win_video::any_hdr_display();
        #[cfg(target_os = "linux")]
        return crate::wayland_video::any_hdr_display();
        #[allow(unreachable_code)]
        false
    })
}

fn native_display(cc: &eframe::CreationContext<'_>) -> Option<NativeDisplay> {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    match cc.display_handle().ok()?.as_raw() {
        RawDisplayHandle::Xlib(h) => h.display.map(|d| NativeDisplay::X11(d.as_ptr())),
        RawDisplayHandle::Wayland(h) => Some(NativeDisplay::Wayland(h.display.as_ptr())),
        _ => None,
    }
}

/// What drawing inside the interface needs.
#[derive(Clone)]
pub struct Inline {
    get: GetProc,
    display: Option<NativeDisplay>,
    ctx: egui::Context,
}

impl Inline {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Inline, String> {
        let get = cc.get_proc_address.clone().ok_or("no OpenGL context")?;
        Ok(Inline { get, display: native_display(cc), ctx: cc.egui_ctx.clone() })
    }
}

impl Output {
    pub fn new(cc: &eframe::CreationContext<'_>, mpv: &Arc<Mpv>) -> Result<Output, String> {
        #[cfg(target_os = "macos")]
        if picture_behind() {
            match crate::macos_video::VideoLayer::new(cc, mpv) {
                Ok(l) => return Ok(Output::Layer(l)),
                Err(e) => eprintln!("kinora: no HDR layer ({e}), using the built-in renderer"),
            }
        }
        #[cfg(windows)]
        if picture_behind() {
            match crate::win_video::VideoWindow::new(cc) {
                Ok(w) => {
                    // Direct3D, HDR when the display has it on, Dolby Vision metadata applied
                    for (k, v) in [("wid", w.id().as_str()), ("vo", "gpu-next"), ("gpu-context", "d3d11")] {
                        if let Err(e) = mpv.set(k, v) {
                            eprintln!("kinora: {k}={v}: {e}");
                        }
                    }
                    return Ok(Output::Window(w));
                }
                Err(e) => eprintln!("kinora: no HDR window ({e}), using the built-in renderer"),
            }
        }
        #[cfg(target_os = "linux")]
        if picture_behind() {
            match crate::wayland_video::VideoSurface::new(cc, mpv) {
                Ok(s) => return Ok(Output::Surface(s)),
                Err(e) => eprintln!("kinora: no HDR surface ({e}), using the built-in renderer"),
            }
        }
        Self::inline(Inline::new(cc)?, mpv)
    }

    fn inline(i: Inline, mpv: &Arc<Mpv>) -> Result<Output, String> {
        let r = Renderer::new(mpv.clone(), i.get, i.display)?;
        r.on_update(move || i.ctx.request_repaint());
        Ok(Output::Inline(Arc::new(r)))
    }

    /// mpv's own renderer could not start: draw inside the interface instead.
    pub fn fall_back(&mut self, i: Inline, mpv: &Arc<Mpv>) -> bool {
        if !self.is_mpv_window() {
            return false;
        }
        let Ok(new) = Self::inline(i, mpv) else { return false };
        mpv.try_set("vo", "libmpv");
        *self = new;
        true
    }

    /// mpv renders by itself and takes care of HDR, Dolby Vision and tone mapping.
    pub fn is_mpv_window(&self) -> bool {
        #[cfg(windows)]
        return matches!(self, Output::Window(_));
        #[cfg(not(windows))]
        false
    }

    /// No video is shown at the moment.
    pub fn hide(&self) {
        #[cfg(target_os = "linux")]
        if let Output::Surface(s) = self {
            s.hide();
        }
    }
    /// Paints (or leaves a hole for) the video covering `rect`, the whole window.
    pub fn paint(&self, ui: &egui::Ui, rect: egui::Rect) {
        match self {
            Output::Inline(r) => {
                let r = r.clone();
                let cb = egui_glow::CallbackFn::new(move |info, painter| {
                    use glow::HasContext;
                    let gl = painter.gl();
                    let fbo = unsafe { gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING) };
                    let vp = info.viewport_in_pixels();
                    unsafe { gl.disable(glow::SCISSOR_TEST) };
                    r.render(fbo, vp.width_px, vp.height_px, 8);
                    r.report_swap();
                    unsafe {
                        gl.bind_framebuffer(
                            glow::FRAMEBUFFER,
                            std::num::NonZeroU32::new(fbo as u32).map(glow::NativeFramebuffer),
                        );
                        // the picture must be opaque even if the window has an alpha channel
                        gl.color_mask(false, false, false, true);
                        gl.clear_color(0.0, 0.0, 0.0, 1.0);
                        gl.clear(glow::COLOR_BUFFER_BIT);
                        gl.color_mask(true, true, true, true);
                    }
                });
                ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(cb) });
            }
            #[cfg(target_os = "macos")]
            Output::Layer(_) => {
                let _ = (ui, rect);
            }
            #[cfg(windows)]
            Output::Window(_) => {}
            #[cfg(target_os = "linux")]
            Output::Surface(s) => s.paint(rect, ui.ctx().pixels_per_point()),
        }
    }

    /// Brightness headroom of the screen the window is on (1.0 = SDR only).
    pub fn headroom(&self) -> f32 {
        match self {
            Output::Inline(_) => 1.0,
            #[cfg(target_os = "macos")]
            Output::Layer(l) => l.headroom(),
            #[cfg(windows)]
            Output::Window(w) => if w.on_hdr_display() { 4.0 } else { 1.0 },
            #[cfg(target_os = "linux")]
            Output::Surface(s) => s.headroom(),
        }
    }

    pub fn set_hdr(&self, on: bool) {
        match self {
            Output::Inline(_) => {
                let _ = on;
            }
            #[cfg(target_os = "macos")]
            Output::Layer(l) => l.set_hdr(on),
            #[cfg(windows)]
            Output::Window(_) => {}
            #[cfg(target_os = "linux")]
            Output::Surface(s) => s.set_hdr(on),
        }
    }
}
