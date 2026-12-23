//! macOS video output: a `CAOpenGLLayer` with a half-float back buffer placed under the
//! transparent egui view. With a PQ colour space and extended dynamic range enabled the system
//! shows real HDR highlights on XDR / HDR displays instead of a tone-mapped picture.

#![allow(deprecated)] // OpenGL on macOS

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{class, define_class, msg_send, AnyThread, Encoding, RefEncode};
use objc2_core_foundation::CGRect;
use objc2_quartz_core::{CALayer, CAOpenGLLayer};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::mpv::{GetProc, Mpv, Renderer};

/// Opaque C types with the names the Objective-C runtime knows them by.
#[repr(C)]
struct CglContextObj(c_void);
#[repr(C)]
struct CglPixelFormatObj(c_void);
#[repr(C)]
struct CvTimeStamp(c_void);
type CglContext = *mut CglContextObj;
type CglPixelFormat = *mut CglPixelFormatObj;

unsafe impl RefEncode for CglContextObj {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("_CGLContextObject", &[]));
}
unsafe impl RefEncode for CglPixelFormatObj {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("_CGLPixelFormatObject", &[]));
}
unsafe impl RefEncode for CvTimeStamp {
    const ENCODING_REF: Encoding = {
        use Encoding::{Double, LongLong, Short, Struct, UInt, ULongLong, Int};
        const SMPTE: Encoding = Struct("CVSMPTETime", &[Short, Short, UInt, UInt, UInt, Short, Short, Short, Short]);
        Encoding::Pointer(&Struct("?", &[UInt, Int, LongLong, ULongLong, Double, LongLong, SMPTE, ULongLong, ULongLong]))
    };
}

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(attribs: *const c_int, pix: *mut CglPixelFormat, n: *mut c_int) -> c_int;
    fn CGLCreateContext(pix: CglPixelFormat, share: CglContext, ctx: *mut CglContext) -> c_int;
    fn CGLRetainPixelFormat(pix: CglPixelFormat) -> CglPixelFormat;
    fn CGLRetainContext(ctx: CglContext) -> CglContext;
    fn CGLSetCurrentContext(ctx: CglContext) -> c_int;
    fn CGLGetCurrentContext() -> CglContext;
    fn CGLLockContext(ctx: CglContext) -> c_int;
    fn CGLUnlockContext(ctx: CglContext) -> c_int;
    fn CGLSetParameter(ctx: CglContext, pname: c_int, params: *const c_int) -> c_int;
    fn glGetIntegerv(name: u32, out: *mut c_int);
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glClear(mask: u32);
    fn glFlush();
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;
    static kCGColorSpaceITUR_2100_PQ: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *mut c_void;
    fn CGColorSpaceRelease(cs: *mut c_void);
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    static kCAContentsFormatRGBA16Float: *const AnyObject;
}

/// The one GL context of the layer. `renderer` is filled in once mpv has been attached to it.
struct Gl {
    pix: CglPixelFormat,
    ctx: CglContext,
    renderer: Mutex<Option<Renderer>>,
}
unsafe impl Send for Gl {}
unsafe impl Sync for Gl {}

static GL: OnceLock<Gl> = OnceLock::new();

/// Makes a context current and puts the previous one (egui's, on the main thread) back afterwards.
struct Current {
    ctx: CglContext,
    previous: CglContext,
}

impl Current {
    fn new(ctx: CglContext) -> Current {
        unsafe {
            CGLLockContext(ctx);
            let previous = CGLGetCurrentContext();
            CGLSetCurrentContext(ctx);
            Current { ctx, previous }
        }
    }
}

impl Drop for Current {
    fn drop(&mut self) {
        unsafe {
            CGLSetCurrentContext(self.previous);
            CGLUnlockContext(self.ctx);
        }
    }
}

define_class!(
    #[unsafe(super(CAOpenGLLayer, CALayer))]
    #[name = "KinoraVideoLayer"]
    struct Layer;

    impl Layer {
        #[unsafe(method(copyCGLPixelFormatForDisplayMask:))]
        fn copy_pix(&self, _mask: u32) -> CglPixelFormat {
            GL.get().map_or(std::ptr::null_mut(), |g| unsafe { CGLRetainPixelFormat(g.pix) })
        }

        #[unsafe(method(copyCGLContextForPixelFormat:))]
        fn copy_ctx(&self, _pf: CglPixelFormat) -> CglContext {
            GL.get().map_or(std::ptr::null_mut(), |g| unsafe { CGLRetainContext(g.ctx) })
        }

        #[unsafe(method(canDrawInCGLContext:pixelFormat:forLayerTime:displayTime:))]
        fn can_draw(&self, _c: CglContext, _p: CglPixelFormat, _t: f64, _ts: *const CvTimeStamp) -> Bool {
            Bool::YES
        }

        #[unsafe(method(drawInCGLContext:pixelFormat:forLayerTime:displayTime:))]
        fn draw(&self, ctx: CglContext, _p: CglPixelFormat, _t: f64, _ts: *const CvTimeStamp) {
            let Some(g) = GL.get() else { return };
            let _current = Current::new(ctx);
            unsafe {
                let (mut fbo, mut vp) = (0, [0 as c_int; 4]);
                glGetIntegerv(0x8CA6, &mut fbo); // GL_FRAMEBUFFER_BINDING
                glGetIntegerv(0x0BA2, vp.as_mut_ptr()); // GL_VIEWPORT
                match g.renderer.lock().ok().as_deref() {
                    Some(Some(r)) => {
                        r.render(fbo, vp[2], vp[3], 16);
                        glFlush();
                        r.report_swap();
                    }
                    _ => {
                        glClearColor(0.0, 0.0, 0.0, 1.0);
                        glClear(0x4000);
                        glFlush();
                    }
                }
            }
        }
    }
);

/// `Retained<Layer>` that may be displayed from the render thread (Core Animation allows it).
struct SendLayer(Retained<Layer>);
unsafe impl Send for SendLayer {}
unsafe impl Sync for SendLayer {}

pub struct VideoLayer {
    layer: Arc<SendLayer>,
    view: *mut AnyObject,
    hdr: AtomicBool,
}

fn create_gl() -> Result<(), String> {
    if GL.get().is_some() {
        return Ok(());
    }
    // 3.2 core profile, accelerated, double buffer, 64-bit float colour,
    // offline renderers and automatic GPU switching allowed.
    let attrs: [c_int; 10] = [99, 0x3200, 73, 5, 8, 64, 58, 96, 101, 0];
    unsafe {
        let (mut pix, mut n, mut ctx) = (std::ptr::null_mut(), 0, std::ptr::null_mut());
        if CGLChoosePixelFormat(attrs.as_ptr(), &mut pix, &mut n) != 0 || pix.is_null() {
            return Err("no floating-point pixel format".into());
        }
        if CGLCreateContext(pix, std::ptr::null_mut(), &mut ctx) != 0 || ctx.is_null() {
            return Err("CGLCreateContext failed".into());
        }
        let one: c_int = 1;
        CGLSetParameter(ctx, 222, &one); // swap interval
        let _ = GL.set(Gl { pix, ctx, renderer: Mutex::new(None) });
    }
    Ok(())
}

impl VideoLayer {
    pub fn new(cc: &eframe::CreationContext<'_>, mpv: &Arc<Mpv>) -> Result<VideoLayer, String> {
        let RawWindowHandle::AppKit(h) = cc.window_handle().map_err(|e| e.to_string())?.as_raw() else {
            return Err("not an AppKit window".into());
        };
        create_gl()?;
        let gl = GL.get().ok_or("no GL")?;
        let renderer = unsafe {
            let _current = Current::new(gl.ctx);
            let lib = libloading::Library::new("/System/Library/Frameworks/OpenGL.framework/OpenGL").map_err(|e| e.to_string())?;
            let get: GetProc = Arc::new(move |name| {
                lib.get::<*const c_void>(name.to_bytes_with_nul()).map_or(std::ptr::null(), |s| *s)
            });
            Renderer::new(mpv.clone(), get, None)?
        };

        // Wakes the render thread for every new frame.
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let s = signal.clone();
        renderer.on_update(move || {
            if let Ok(mut g) = s.0.lock() {
                *g = true;
            }
            s.1.notify_one();
        });
        *gl.renderer.lock().map_err(|_| "poisoned")? = Some(renderer);

        let view = h.ns_view.as_ptr() as *mut AnyObject;
        let layer: Retained<Layer> = unsafe { msg_send![Layer::alloc(), init] };
        unsafe {
            let window: *mut AnyObject = msg_send![view, window];
            let frame_view: *mut AnyObject = msg_send![view, superview];
            if window.is_null() || frame_view.is_null() {
                return Err("window is not ready".into());
            }
            let scale: f64 = msg_send![window, backingScaleFactor];
            let _: () = msg_send![&*layer, setAsynchronous: false];
            let _: () = msg_send![&*layer, setNeedsDisplayOnBoundsChange: true];
            let _: () = msg_send![&*layer, setContentsScale: scale];
            let _: () = msg_send![&*layer, setOpaque: true];
            let _: () = msg_send![&*layer, setContentsFormat: kCAContentsFormatRGBA16Float];

            // A sibling view right below egui's view, resized together with it.
            let frame: CGRect = msg_send![view, frame];
            let cls: &AnyClass = class!(NSView);
            let host: *mut AnyObject = msg_send![cls, alloc];
            let host: *mut AnyObject = msg_send![host, initWithFrame: frame];
            let _: () = msg_send![host, setLayer: &*layer];
            let _: () = msg_send![host, setWantsLayer: true];
            let _: () = msg_send![host, setAutoresizingMask: 18usize]; // width | height
            let _: () = msg_send![frame_view, addSubview: host, positioned: -1isize, relativeTo: view];
        }

        let layer = Arc::new(SendLayer(layer));
        let l = layer.clone();
        std::thread::Builder::new()
            .name("video".into())
            .spawn(move || loop {
                {
                    let Ok(mut g) = signal.0.lock() else { return };
                    while !*g {
                        let Ok(n) = signal.1.wait(g) else { return };
                        g = n;
                    }
                    *g = false;
                }
                let new_frame = GL
                    .get()
                    .and_then(|g| g.renderer.lock().ok().map(|r| r.as_ref().is_none_or(|r| r.update())))
                    .unwrap_or(false);
                if new_frame {
                    objc2::rc::autoreleasepool(|_| unsafe {
                        let _: () = msg_send![&*l.0, display];
                        let _: () = msg_send![class!(CATransaction), flush];
                    });
                }
            })
            .map_err(|e| e.to_string())?;

        let out = VideoLayer { layer, view, hdr: AtomicBool::new(true) };
        out.set_hdr(false);
        Ok(out)
    }

    /// How much brighter than SDR white the current display can get. Main thread only.
    pub fn headroom(&self) -> f32 {
        unsafe {
            let window: *mut AnyObject = msg_send![self.view, window];
            if window.is_null() {
                return 1.0;
            }
            let screen: *mut AnyObject = msg_send![window, screen];
            if screen.is_null() {
                return 1.0;
            }
            let scale: f64 = msg_send![window, backingScaleFactor];
            let cur: f64 = msg_send![&*self.layer.0, contentsScale];
            if scale != cur {
                // moved between Retina and non-Retina displays
                let _: () = msg_send![&*self.layer.0, setContentsScale: scale];
            }
            let v: f64 = msg_send![screen, maximumPotentialExtendedDynamicRangeColorComponentValue];
            v as f32
        }
    }

    /// Fades the window's close / minimise / zoom buttons together with the controls.
    pub fn set_title_buttons_alpha(&self, alpha: f32) {
        unsafe {
            let window: *mut AnyObject = msg_send![self.view, window];
            if window.is_null() {
                return;
            }
            for kind in 0..3usize {
                let b: *mut AnyObject = msg_send![window, standardWindowButton: kind];
                if !b.is_null() {
                    let _: () = msg_send![b, setAlphaValue: alpha as f64];
                }
            }
        }
    }

    pub fn set_hdr(&self, on: bool) {
        if self.hdr.swap(on, Ordering::Relaxed) == on {
            return;
        }
        unsafe {
            let cs = CGColorSpaceCreateWithName(if on { kCGColorSpaceITUR_2100_PQ } else { kCGColorSpaceSRGB });
            let l = &*self.layer.0;
            // CGColorSpaceRef arguments are plain pointers; objc2 would insist on the exact encoding.
            let send: unsafe extern "C" fn(*const Layer, objc2::runtime::Sel, *mut c_void) =
                std::mem::transmute(objc2::ffi::objc_msgSend as *const c_void);
            send(l, objc2::sel!(setColorspace:), cs);
            let _: () = msg_send![l, setWantsExtendedDynamicRangeContent: on];
            let _: () = msg_send![l, setNeedsDisplay];
            CGColorSpaceRelease(cs);
        }
    }
}

/// Frees mpv's renderer; must happen before the player core is destroyed.
pub fn shutdown() {
    if let Some(g) = GL.get() {
        let _current = Current::new(g.ctx);
        if let Ok(mut r) = g.renderer.lock() {
            *r = None;
        }
    }
}

