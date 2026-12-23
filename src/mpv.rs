//! Minimal safe wrapper around libmpv, loaded at run time.
//!
//! Loading it dynamically (instead of linking) lets the app start and explain what is missing
//! when the library is absent, and keeps the build free of system dependencies.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::Arc;

use libloading::Library;

type Handle = *mut c_void;
type RenderCtx = *mut c_void;

#[repr(C)]
struct RawEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct RawEndFile {
    reason: c_int,
    error: c_int,
    // newer fields are not needed
}

#[repr(C)]
struct RawLog {
    prefix: *const c_char,
    level: *const c_char,
    text: *const c_char,
    log_level: c_int,
}

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct GlInitParams {
    get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    ctx: *mut c_void,
}

#[repr(C)]
struct GlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

macro_rules! api {
    ($($name:ident : fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            _lib: Library,
        }
        impl Api {
            unsafe fn from(lib: Library) -> Result<Api, String> {
                unsafe {
                    $(let $name = *lib
                        .get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>(concat!(stringify!($name), "\0").as_bytes())
                        .map_err(|e| e.to_string())?;)*
                    Ok(Api { $($name,)* _lib: lib })
                }
            }
        }
    };
}

api! {
    mpv_create: fn() -> Handle;
    mpv_initialize: fn(Handle) -> c_int;
    mpv_terminate_destroy: fn(Handle);
    mpv_error_string: fn(c_int) -> *const c_char;
    mpv_free: fn(*mut c_void);
    mpv_set_option_string: fn(Handle, *const c_char, *const c_char) -> c_int;
    mpv_set_property_string: fn(Handle, *const c_char, *const c_char) -> c_int;
    mpv_get_property_string: fn(Handle, *const c_char) -> *mut c_char;
    mpv_observe_property: fn(Handle, u64, *const c_char, c_int) -> c_int;
    mpv_command: fn(Handle, *mut *const c_char) -> c_int;
    mpv_command_async: fn(Handle, u64, *mut *const c_char) -> c_int;
    mpv_request_log_messages: fn(Handle, *const c_char) -> c_int;
    mpv_wait_event: fn(Handle, f64) -> *mut RawEvent;
    mpv_set_wakeup_callback: fn(Handle, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void);
    mpv_render_context_create: fn(*mut RenderCtx, Handle, *mut RenderParam) -> c_int;
    mpv_render_context_set_update_callback: fn(RenderCtx, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void);
    mpv_render_context_update: fn(RenderCtx) -> u64;
    mpv_render_context_render: fn(RenderCtx, *mut RenderParam) -> c_int;
    mpv_render_context_report_swap: fn(RenderCtx);
    mpv_render_context_free: fn(RenderCtx);
}

fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("KINORA_LIBMPV") {
        v.push(PathBuf::from(p));
    }
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf()));
    if cfg!(target_os = "macos") {
        if let Some(d) = &exe_dir {
            v.push(d.join("../Frameworks/libmpv.2.dylib"));
        }
        for p in ["/opt/homebrew/lib/libmpv.2.dylib", "/usr/local/lib/libmpv.2.dylib", "/opt/local/lib/libmpv.2.dylib"] {
            v.push(p.into());
        }
    } else if cfg!(windows) {
        // Only the folder of the executable: never pick up a DLL from the current directory.
        if let Some(d) = &exe_dir {
            for n in ["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"] {
                v.push(d.join(n));
            }
        }
    } else {
        if let Some(d) = &exe_dir {
            v.push(d.join("lib/libmpv.so.2"));
        }
        v.push("libmpv.so.2".into());
        v.push("libmpv.so.1".into());
    }
    v
}

fn load_api() -> Result<Api, String> {
    let mut last = String::from("libmpv not found");
    for c in candidates() {
        if c.is_absolute() && !c.exists() {
            continue;
        }
        match unsafe { Library::new(&c) } {
            Ok(lib) => match unsafe { Api::from(lib) } {
                Ok(a) => return Ok(a),
                Err(e) => last = format!("{}: {e}", c.display()),
            },
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

type Callback = Box<dyn Fn() + Send + Sync>;

unsafe extern "C" fn trampoline(data: *mut c_void) {
    let cb = unsafe { &*(data as *const Callback) };
    cb();
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    FileLoaded,
    /// Playback of the file ended by itself (`None`) or with an error.
    EndFile(Option<String>),
    /// An observed property or the video configuration changed.
    Changed,
    Restarted,
    Log(String),
}

pub struct Mpv {
    api: Api,
    h: Handle,
}

// libmpv's client API is thread-safe, except for mpv_wait_event (only called by the UI thread).
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

fn cs(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

impl Mpv {
    pub fn new(options: &[(&str, &str)]) -> Result<Arc<Mpv>, String> {
        let api = load_api()?;
        // libmpv refuses to start with a non-C numeric locale.
        #[cfg(unix)]
        unsafe {
            libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
        }
        let h = unsafe { (api.mpv_create)() };
        if h.is_null() {
            return Err("mpv_create failed".into());
        }
        let m = Mpv { api, h };
        for (k, v) in options {
            let (ck, cv) = (cs(k), cs(v));
            let e = unsafe { (m.api.mpv_set_option_string)(m.h, ck.as_ptr(), cv.as_ptr()) };
            if e < 0 {
                // Not fatal: options differ slightly between mpv versions.
                eprintln!("kinora: option {k}={v}: {}", m.err(e));
            }
        }
        m.check(unsafe { (m.api.mpv_initialize)(m.h) })?;
        let lvl = cs("error");
        unsafe { (m.api.mpv_request_log_messages)(m.h, lvl.as_ptr()) };
        Ok(Arc::new(m))
    }

    fn err(&self, e: c_int) -> String {
        unsafe { CStr::from_ptr((self.api.mpv_error_string)(e)) }.to_string_lossy().into_owned()
    }

    fn check(&self, e: c_int) -> Result<(), String> {
        if e < 0 { Err(self.err(e)) } else { Ok(()) }
    }

    pub fn set(&self, name: &str, value: &str) -> Result<(), String> {
        let (n, v) = (cs(name), cs(value));
        self.check(unsafe { (self.api.mpv_set_property_string)(self.h, n.as_ptr(), v.as_ptr()) })
    }

    /// `set` for things that may legitimately be unavailable at the moment.
    pub fn try_set(&self, name: &str, value: &str) {
        let _ = self.set(name, value);
    }

    pub fn get(&self, name: &str) -> Option<String> {
        let n = cs(name);
        unsafe {
            let p = (self.api.mpv_get_property_string)(self.h, n.as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.api.mpv_free)(p as *mut c_void);
            Some(s)
        }
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        self.get(name)?.parse().ok()
    }

    pub fn get_flag(&self, name: &str) -> bool {
        self.get(name).as_deref() == Some("yes")
    }

    pub fn get_json(&self, name: &str) -> Option<serde_json::Value> {
        serde_json::from_str(&self.get(name)?).ok()
    }

    fn with_args<R>(args: &[&str], f: impl FnOnce(*mut *const c_char) -> R) -> R {
        let owned: Vec<CString> = args.iter().map(|a| cs(a)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        f(ptrs.as_mut_ptr())
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        self.check(Self::with_args(args, |p| unsafe { (self.api.mpv_command)(self.h, p) }))
    }

    /// Fire-and-forget: does not block the UI on a busy player core.
    pub fn command_async(&self, args: &[&str]) {
        Self::with_args(args, |p| unsafe { (self.api.mpv_command_async)(self.h, 0, p) });
    }

    pub fn observe(&self, name: &str) {
        let n = cs(name);
        unsafe { (self.api.mpv_observe_property)(self.h, 0, n.as_ptr(), 0) };
    }

    /// Called from arbitrary threads when events are waiting. Set once; the closure lives forever.
    pub fn on_wakeup(&self, f: impl Fn() + Send + Sync + 'static) {
        let cb: Box<Callback> = Box::new(Box::new(f));
        unsafe { (self.api.mpv_set_wakeup_callback)(self.h, Some(trampoline), Box::into_raw(cb) as *mut c_void) };
    }

    /// Events waiting in the queue. Must only be called from one thread.
    pub fn poll(&self) -> Vec<Event> {
        let mut out = Vec::new();
        loop {
            let e = unsafe { &*(self.api.mpv_wait_event)(self.h, 0.0) };
            match e.event_id {
                0 => break,
                2 if !e.data.is_null() => {
                    let l = unsafe { &*(e.data as *const RawLog) };
                    let s = |p| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
                    out.push(Event::Log(format!("[{}] {}", s(l.prefix), s(l.text).trim_end())));
                }
                7 if !e.data.is_null() => {
                    let d = unsafe { &*(e.data as *const RawEndFile) };
                    match d.reason {
                        0 => out.push(Event::EndFile(None)),
                        4 => out.push(Event::EndFile(Some(self.err(d.error)))),
                        _ => {} // stopped / replaced / redirected by us
                    }
                }
                8 => out.push(Event::FileLoaded),
                17 | 18 | 22 => {
                    if out.last() != Some(&Event::Changed) {
                        out.push(Event::Changed)
                    }
                }
                21 => out.push(Event::Restarted),
                _ => {}
            }
        }
        out
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe { (self.api.mpv_terminate_destroy)(self.h) };
    }
}

/// OpenGL renderer. All methods must be called with the same GL context current.
pub struct Renderer {
    mpv: Arc<Mpv>,
    ctx: RenderCtx,
}

unsafe impl Send for Renderer {}
unsafe impl Sync for Renderer {}

pub type GetProc = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

unsafe extern "C" fn get_proc(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    let f = unsafe { &*(ctx as *const GetProc) };
    f(unsafe { CStr::from_ptr(name) }) as *mut c_void
}

/// Native display handle, lets libmpv use zero-copy hardware decoding on Linux.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum NativeDisplay {
    X11(*mut c_void),
    Wayland(*mut c_void),
}

impl Renderer {
    pub fn new(mpv: Arc<Mpv>, get: GetProc, display: Option<NativeDisplay>) -> Result<Renderer, String> {
        let get = Box::new(get);
        let mut init = GlInitParams { get_proc_address: get_proc, ctx: &*get as *const GetProc as *mut c_void };
        let mut params = vec![
            RenderParam { kind: 1, data: c"opengl".as_ptr() as *mut c_void },
            RenderParam { kind: 2, data: &mut init as *mut _ as *mut c_void },
        ];
        match display {
            Some(NativeDisplay::X11(d)) => params.push(RenderParam { kind: 8, data: d }),
            Some(NativeDisplay::Wayland(d)) => params.push(RenderParam { kind: 9, data: d }),
            None => {}
        }
        params.push(RenderParam { kind: 0, data: std::ptr::null_mut() });
        let mut ctx: RenderCtx = std::ptr::null_mut();
        let e = unsafe { (mpv.api.mpv_render_context_create)(&mut ctx, mpv.h, params.as_mut_ptr()) };
        mpv.check(e)?;
        // libmpv only resolves functions during creation, but keep the resolver alive regardless.
        std::mem::forget(get);
        Ok(Renderer { mpv, ctx })
    }

    /// `f` runs on libmpv's threads and must not call back into it.
    pub fn on_update(&self, f: impl Fn() + Send + Sync + 'static) {
        let cb: Box<Callback> = Box::new(Box::new(f));
        unsafe {
            (self.mpv.api.mpv_render_context_set_update_callback)(self.ctx, Some(trampoline), Box::into_raw(cb) as *mut c_void)
        };
    }

    /// True if a new frame should be drawn.
    #[allow(dead_code)]
    pub fn update(&self) -> bool {
        unsafe { (self.mpv.api.mpv_render_context_update)(self.ctx) & 1 != 0 }
    }

    pub fn render(&self, fbo: i32, w: i32, h: i32, depth: i32) {
        let mut target = GlFbo { fbo, w, h, internal_format: 0 };
        let mut flip: c_int = 1;
        let mut depth: c_int = depth;
        // Never wait for the frame's display time: it would stall the interface.
        let mut block: c_int = 0;
        let mut params = [
            RenderParam { kind: 3, data: &mut target as *mut _ as *mut c_void },
            RenderParam { kind: 4, data: &mut flip as *mut _ as *mut c_void },
            RenderParam { kind: 5, data: &mut depth as *mut _ as *mut c_void },
            RenderParam { kind: 12, data: &mut block as *mut _ as *mut c_void },
            RenderParam { kind: 0, data: std::ptr::null_mut() },
        ];
        unsafe { (self.mpv.api.mpv_render_context_render)(self.ctx, params.as_mut_ptr()) };
    }

    pub fn report_swap(&self) {
        unsafe { (self.mpv.api.mpv_render_context_report_swap)(self.ctx) };
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            (self.mpv.api.mpv_render_context_set_update_callback)(self.ctx, None, std::ptr::null_mut());
            (self.mpv.api.mpv_render_context_free)(self.ctx);
        }
    }
}
