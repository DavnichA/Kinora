//! Wayland video output for HDR displays: a 10-bit surface below the transparent interface,
//! described to the compositor as BT.2020 PQ through the `color-management-v1` protocol
//! (KDE Plasma 6, GNOME 48 and newer). X11 has no way to show HDR.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::Arc;

use eframe::egui;
use libloading::Library;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_output::WlOutput, wl_region::WlRegion, wl_registry::WlRegistry, wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface, wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_output_v1::WpColorManagementOutputV1,
    wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
    wp_color_management_surface_v1::WpColorManagementSurfaceV1,
    wp_color_manager_v1::{self, Feature, Primaries, RenderIntent, TransferFunction, WpColorManagerV1},
    wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
    wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
    wp_image_description_v1::{self, WpImageDescriptionV1},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

use crate::mpv::{GetProc, Mpv, NativeDisplay, Renderer};

// ───────────────────────────── protocol state ─────────────────────────────

/// What an image description is for.
#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    /// Our PQ picture.
    Ours,
    /// Asked from the compositor: what the display can do.
    Display,
}

#[derive(Default)]
struct State {
    parametric: bool,
    pq: bool,
    bt2020: bool,
    ours: Option<WpImageDescriptionV1>,
    /// Peak brightness relative to SDR white, while being received and final.
    reference: f32,
    max: f32,
    target: f32,
    headroom: f32,
    /// The next description replaces the brightness known so far.
    replace: bool,
    /// The window moved to another display.
    changed: bool,
}

impl Dispatch<WpColorManagerV1, ()> for State {
    fn event(s: &mut Self, _: &WpColorManagerV1, e: wp_color_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wp_color_manager_v1::Event::*;
        match e {
            SupportedFeature { feature: WEnum::Value(Feature::Parametric) } => s.parametric = true,
            SupportedTfNamed { tf: WEnum::Value(TransferFunction::St2084Pq) } => s.pq = true,
            SupportedPrimariesNamed { primaries: WEnum::Value(Primaries::Bt2020) } => s.bt2020 = true,
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionV1, Purpose> for State {
    fn event(s: &mut Self, d: &WpImageDescriptionV1, e: wp_image_description_v1::Event, p: &Purpose, _: &Connection, q: &QueueHandle<Self>) {
        use wp_image_description_v1::Event::*;
        match (e, p) {
            (Ready { .. } | Ready2 { .. }, Purpose::Ours) => s.ours = Some(d.clone()),
            (Ready { .. } | Ready2 { .. }, Purpose::Display) => {
                (s.reference, s.max, s.target) = (0.0, 0.0, 0.0);
                d.get_information(q, ());
                d.destroy();
            }
            (Failed { .. }, _) => d.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for State {
    fn event(s: &mut Self, _: &WpImageDescriptionInfoV1, e: wp_image_description_info_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wp_image_description_info_v1::Event::*;
        match e {
            Luminances { max_lum, reference_lum, .. } => (s.max, s.reference) = (max_lum as f32, reference_lum as f32),
            TargetLuminance { max_lum, .. } => s.target = max_lum as f32,
            Done => {
                let peak = if s.target > 0.0 { s.target } else { s.max };
                // several displays are asked at start: remember the best one
                let h = if s.reference > 0.0 { peak / s.reference } else { 1.0 };
                s.headroom = if std::mem::take(&mut s.replace) { h } else { s.headroom.max(h) };
            }
            _ => {}
        }
    }
}

impl Dispatch<WpColorManagementSurfaceFeedbackV1, ()> for State {
    fn event(s: &mut Self, _: &WpColorManagementSurfaceFeedbackV1, e: wp_color_management_surface_feedback_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wp_color_management_surface_feedback_v1::Event::*;
        if matches!(e, PreferredChanged { .. } | PreferredChanged2 { .. }) {
            s.changed = true;
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wayland_client::protocol::wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlSubcompositor);
delegate_noop!(State: WlSubsurface);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpColorManagementSurfaceV1);
delegate_noop!(State: WpImageDescriptionCreatorParamsV1);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore WlOutput);
delegate_noop!(State: ignore WpColorManagementOutputV1);

/// Asked before the window is created, because only then it can be made transparent.
pub fn any_hdr_display() -> bool {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("WAYLAND_SOCKET").is_none() {
        return false;
    }
    // a socket passed by the parent can be used only once: leave it to the window
    if std::env::var_os("WAYLAND_SOCKET").is_some() {
        return false;
    }
    probe().unwrap_or(1.0) > 1.05
}

fn probe() -> Option<f32> {
    let conn = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
    let q = queue.handle();
    let manager: WpColorManagerV1 = globals.bind(&q, 1..=1, ()).ok()?;
    let mut s = State::default();
    for g in globals.contents().clone_list() {
        if g.interface == WlOutput::interface().name {
            let o: WlOutput = globals.registry().bind(g.name, 1, &q, ());
            manager.get_output(&o, &q, ()).get_image_description(&q, Purpose::Display);
        }
    }
    // supported features; "ready"; the description itself
    for _ in 0..3 {
        queue.roundtrip(&mut s).ok()?;
    }
    (s.parametric && s.pq && s.bt2020).then_some(s.headroom)
}

// ───────────────────────────── EGL ─────────────────────────────

type Ptr = *mut c_void;

macro_rules! egl {
    ($($name:ident : fn($($arg:ty),*) -> $ret:ty;)*) => {
        #[allow(non_snake_case)]
        struct Egl { $($name: unsafe extern "C" fn($($arg),*) -> $ret,)* _lib: Library }
        #[allow(non_snake_case)]
        impl Egl {
            fn load() -> Result<Egl, String> {
                unsafe {
                    let lib = Library::new("libEGL.so.1").map_err(|e| e.to_string())?;
                    $(let $name = *lib.get::<unsafe extern "C" fn($($arg),*) -> $ret>(concat!(stringify!($name), "\0").as_bytes()).map_err(|e| e.to_string())?;)*
                    Ok(Egl { $($name,)* _lib: lib })
                }
            }
        }
    };
}

egl! {
    eglGetProcAddress: fn(*const c_char) -> Ptr;
    eglGetCurrentDisplay: fn() -> Ptr;
    eglGetCurrentContext: fn() -> Ptr;
    eglGetCurrentSurface: fn(c_int) -> Ptr;
    eglBindAPI: fn(u32) -> u32;
    eglQueryAPI: fn() -> u32;
    eglChooseConfig: fn(Ptr, *const c_int, *mut Ptr, c_int, *mut c_int) -> u32;
    eglGetConfigAttrib: fn(Ptr, Ptr, c_int, *mut c_int) -> u32;
    eglCreateContext: fn(Ptr, Ptr, Ptr, *const c_int) -> Ptr;
    eglCreateWindowSurface: fn(Ptr, Ptr, Ptr, *const c_int) -> Ptr;
    eglMakeCurrent: fn(Ptr, Ptr, Ptr, Ptr) -> u32;
    eglSwapInterval: fn(Ptr, c_int) -> u32;
    eglSwapBuffers: fn(Ptr, Ptr) -> u32;
    eglDestroySurface: fn(Ptr, Ptr) -> u32;
    eglDestroyContext: fn(Ptr, Ptr) -> u32;
}

const DRAW: c_int = 0x3059;
const READ: c_int = 0x305A;
const OPENGL_API: u32 = 0x30A2;

struct WlEgl {
    resize: unsafe extern "C" fn(Ptr, c_int, c_int, c_int, c_int),
    destroy: unsafe extern "C" fn(Ptr),
    _lib: Library,
}

/// Puts egui's context back when dropped.
struct Restore<'a> {
    egl: &'a Egl,
    api: u32,
    saved: [Ptr; 4],
}

impl Restore<'_> {
    fn new(egl: &Egl) -> Restore<'_> {
        unsafe {
            let saved = [(egl.eglGetCurrentDisplay)(), (egl.eglGetCurrentSurface)(DRAW), (egl.eglGetCurrentSurface)(READ), (egl.eglGetCurrentContext)()];
            Restore { egl, api: (egl.eglQueryAPI)(), saved }
        }
    }
}

impl Drop for Restore<'_> {
    fn drop(&mut self) {
        let [d, draw, read, c] = self.saved;
        unsafe {
            (self.egl.eglBindAPI)(self.api);
            (self.egl.eglMakeCurrent)(d, draw, read, c);
        }
    }
}

// ───────────────────────────── the layer ─────────────────────────────

struct Inner {
    egl: Arc<Egl>,
    wl_egl: WlEgl,
    display: Ptr,
    context: Ptr,
    surface: Ptr,
    window: Ptr,
    renderer: Option<Renderer>,
    size: (i32, i32),
    /// The surface has a picture; it must be removed when nothing is playing.
    mapped: bool,

    queue: EventQueue<State>,
    state: State,
    conn: Connection,
    child: WlSurface,
    sub: WlSubsurface,
    viewport: WpViewport,
    color: WpColorManagementSurfaceV1,
    feedback: WpColorManagementSurfaceFeedbackV1,
    hdr: bool,
}

pub struct VideoSurface(RefCell<Inner>);

impl VideoSurface {
    pub fn new(cc: &eframe::CreationContext<'_>, mpv: &Arc<Mpv>) -> Result<VideoSurface, String> {
        let text = |e: &dyn std::fmt::Display| e.to_string();
        let RawDisplayHandle::Wayland(dh) = cc.display_handle().map_err(|e| text(&e))?.as_raw() else { return Err("not Wayland".into()) };
        let RawWindowHandle::Wayland(wh) = cc.window_handle().map_err(|e| text(&e))?.as_raw() else { return Err("not Wayland".into()) };
        let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(dh.display.as_ptr().cast()) });
        let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| text(&e))?;
        let q = queue.handle();
        let compositor: WlCompositor = globals.bind(&q, 1..=4, ()).map_err(|e| text(&e))?;
        let subcompositor: WlSubcompositor = globals.bind(&q, 1..=1, ()).map_err(|e| text(&e))?;
        let viewporter: WpViewporter = globals.bind(&q, 1..=1, ()).map_err(|e| text(&e))?;
        let manager: WpColorManagerV1 = globals.bind(&q, 1..=1, ()).map_err(|e| text(&e))?;
        let mut state = State::default();
        queue.roundtrip(&mut state).map_err(|e| text(&e))?;
        if !(state.parametric && state.pq && state.bt2020) {
            return Err("the compositor does not support HDR surfaces".into());
        }

        let parent = unsafe { ObjectId::from_ptr(WlSurface::interface(), wh.surface.as_ptr().cast()) }.map_err(|e| text(&e))?;
        let parent = WlSurface::from_id(&conn, parent).map_err(|e| text(&e))?;
        let child = compositor.create_surface(&q, ());
        let sub = subcompositor.get_subsurface(&child, &parent, &q, ());
        sub.place_below(&parent);
        sub.set_desync();
        // the mouse belongs to the interface
        let nothing = compositor.create_region(&q, ());
        child.set_input_region(Some(&nothing));
        nothing.destroy();
        let viewport = viewporter.get_viewport(&child, &q, ());
        let color = manager.get_surface(&child, &q, ());
        let feedback = manager.get_surface_feedback(&parent, &q, ());
        feedback.get_preferred_parametric(&q, Purpose::Display);
        let creator = manager.create_parametric_creator(&q, ());
        creator.set_tf_named(TransferFunction::St2084Pq);
        creator.set_primaries_named(Primaries::Bt2020);
        creator.create(&q, Purpose::Ours);
        for _ in 0..2 {
            queue.roundtrip(&mut state).map_err(|e| text(&e))?;
        }
        if state.ours.is_none() {
            return Err("the compositor refused the HDR description".into());
        }

        let egl = Arc::new(Egl::load()?);
        let (wl_egl, window) = unsafe {
            let lib = Library::new("libwayland-egl.so.1").map_err(|e| text(&e))?;
            type Create = unsafe extern "C" fn(Ptr, c_int, c_int) -> Ptr;
            let create = *lib.get::<Create>(b"wl_egl_window_create\0").map_err(|e| text(&e))?;
            let resize = *lib.get(b"wl_egl_window_resize\0").map_err(|e| text(&e))?;
            let destroy = *lib.get(b"wl_egl_window_destroy\0").map_err(|e| text(&e))?;
            (WlEgl { resize, destroy, _lib: lib }, create(child.id().as_ptr().cast(), 16, 16))
        };
        let restore = Restore::new(&egl);
        let display = restore.saved[0];
        if display.is_null() || window.is_null() {
            return Err("no EGL display".into());
        }
        let (context, surface) = unsafe {
            (egl.eglBindAPI)(OPENGL_API);
            // window surface, desktop OpenGL, 10 bits per colour
            let want = [0x3033, 0x0004, 0x3040, 0x0008, 0x3024, 10, 0x3023, 10, 0x3022, 10, 0x3038];
            let (mut configs, mut n) = ([std::ptr::null_mut(); 64], 0);
            (egl.eglChooseConfig)(display, want.as_ptr(), configs.as_mut_ptr(), 64, &mut n);
            let red = |c: Ptr| {
                let mut v = 0;
                (egl.eglGetConfigAttrib)(display, c, 0x3024, &mut v);
                v
            };
            // deeper formats come first in the list and may be floating point, which PQ does not need
            let config = configs[..n.max(0) as usize].iter().copied().find(|c| red(*c) == 10).ok_or("no 10-bit output format")?;
            let context = (egl.eglCreateContext)(display, config, std::ptr::null_mut(), [0x3098, 3, 0x30FB, 2, 0x3038].as_ptr());
            let surface = (egl.eglCreateWindowSurface)(display, config, window, std::ptr::null());
            if context.is_null() || surface.is_null() || (egl.eglMakeCurrent)(display, surface, surface, context) == 0 {
                return Err("could not create the HDR surface".into());
            }
            // never wait for the display here: the interface does that
            (egl.eglSwapInterval)(display, 0);
            (context, surface)
        };
        let e = egl.clone();
        let get: GetProc = Arc::new(move |name: &CStr| unsafe { (e.eglGetProcAddress)(name.as_ptr()) } as *const c_void);
        let renderer = Renderer::new(mpv.clone(), get, Some(NativeDisplay::Wayland(dh.display.as_ptr())))?;
        let ctx = cc.egui_ctx.clone();
        renderer.on_update(move || ctx.request_repaint());
        drop(restore);
        Ok(VideoSurface(RefCell::new(Inner {
            egl,
            wl_egl,
            display,
            context,
            surface,
            window,
            renderer: Some(renderer),
            size: (16, 16),
            mapped: false,
            queue,
            state,
            conn,
            child,
            sub,
            viewport,
            color,
            feedback,
            hdr: false,
        })))
    }

    /// Draws the current frame below the interface; `rect` is the whole window.
    pub fn paint(&self, rect: egui::Rect, scale: f32) {
        let i = &mut *self.0.borrow_mut();
        let size = ((rect.width() * scale).round().max(1.0) as i32, (rect.height() * scale).round().max(1.0) as i32);
        let _restore = Restore::new(&i.egl);
        unsafe {
            (i.egl.eglBindAPI)(OPENGL_API);
            if (i.egl.eglMakeCurrent)(i.display, i.surface, i.surface, i.context) == 0 {
                return;
            }
            if size != i.size {
                i.size = size;
                (i.wl_egl.resize)(i.window, size.0, size.1, 0, 0);
                i.viewport.set_destination(rect.width().round().max(1.0) as i32, rect.height().round().max(1.0) as i32);
            }
            if let Some(r) = &i.renderer {
                r.render(0, size.0, size.1, 10);
            }
            (i.egl.eglSwapBuffers)(i.display, i.surface);
            if let Some(r) = &i.renderer {
                r.report_swap();
            }
        }
        i.mapped = true;
        let _ = i.conn.flush();
    }

    /// Nothing is playing: take the last picture away.
    pub fn hide(&self) {
        let i = &mut *self.0.borrow_mut();
        if i.mapped {
            i.mapped = false;
            i.child.attach(None, 0, 0);
            i.child.commit();
            let _ = i.conn.flush();
        }
    }

    pub fn headroom(&self) -> f32 {
        let i = &mut *self.0.borrow_mut();
        let _ = i.queue.dispatch_pending(&mut i.state);
        if std::mem::take(&mut i.state.changed) {
            i.state.replace = true;
            i.feedback.get_preferred_parametric(&i.queue.handle(), Purpose::Display);
            let _ = i.conn.flush();
        }
        i.state.headroom.max(1.0)
    }

    pub fn set_hdr(&self, on: bool) {
        let i = &mut *self.0.borrow_mut();
        i.hdr = on;
        match (&i.state.ours, on) {
            (Some(d), true) => i.color.set_image_description(d, RenderIntent::Perceptual),
            _ => i.color.unset_image_description(),
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let restore = Restore::new(&self.egl);
        unsafe {
            (self.egl.eglBindAPI)(OPENGL_API);
            (self.egl.eglMakeCurrent)(self.display, self.surface, self.surface, self.context);
            self.renderer = None;
        }
        drop(restore);
        unsafe {
            (self.egl.eglDestroySurface)(self.display, self.surface);
            (self.egl.eglDestroyContext)(self.display, self.context);
            (self.wl_egl.destroy)(self.window);
        }
        self.color.destroy();
        self.feedback.destroy();
        self.viewport.destroy();
        self.sub.destroy();
        self.child.destroy();
        let _ = self.conn.flush();
    }
}
