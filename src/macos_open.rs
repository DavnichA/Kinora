//! macOS: files opened from Finder ("Open With", double-click, drop on the Dock icon) arrive as an
//! `odoc` Apple event rather than as command-line arguments, and winit does not forward it.
//! This registers a handler that queues the paths for the app to pick up.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::{define_class, msg_send, sel, AnyThread};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSObject, NSString};

static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static REPAINT: OnceLock<eframe::egui::Context> = OnceLock::new();
static HANDLER: OnceLock<usize> = OnceLock::new();

/// FourCharCode helper: b"odoc" -> u32
const fn fcc(s: &[u8; 4]) -> u32 {
    ((s[0] as u32) << 24) | ((s[1] as u32) << 16) | ((s[2] as u32) << 8) | (s[3] as u32)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "KinoraOpenHandler"]
    struct OpenHandler;

    impl OpenHandler {
        #[unsafe(method(handleOpen:withReplyEvent:))]
        fn handle_open(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            // keyDirectObject = '----'
            let Some(list) = event.paramDescriptorForKeyword(fcc(b"----")) else { return };
            let mut paths = Vec::new();
            let n = list.numberOfItems();
            if n == 0 {
                // a single, non-list descriptor
                if let Some(p) = list.fileURLValue().and_then(|u| u.path()) {
                    paths.push(PathBuf::from(p.to_string()));
                }
            }
            for i in 1..=n {
                if let Some(item) = list.descriptorAtIndex(i) {
                    if let Some(p) = item.fileURLValue().and_then(|u| u.path()) {
                        paths.push(PathBuf::from(p.to_string()));
                    }
                }
            }
            if !paths.is_empty() {
                if let Ok(mut q) = PENDING.lock() {
                    q.extend(paths);
                }
                if let Some(ctx) = REPAINT.get() {
                    ctx.request_repaint();
                }
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "KinoraLaunchObserver"]
    struct LaunchObserver;

    impl LaunchObserver {
        #[unsafe(method(appWillFinishLaunching:))]
        fn will_finish(&self, _n: &NSNotification) {
            install();
        }
    }
);

/// Call from `main`, before the event loop starts. AppKit installs its own (no-op) handler for
/// opened documents while it finishes launching, so ours has to be registered at exactly that
/// point (and again after start-up) to also catch the file that launched the app.
pub fn install_at_launch() {
    let obs: Retained<LaunchObserver> = unsafe { msg_send![LaunchObserver::alloc(), init] };
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &obs,
            sel!(appWillFinishLaunching:),
            Some(&NSString::from_str("NSApplicationWillFinishLaunchingNotification")),
            None,
        );
    }
    std::mem::forget(obs);
}

/// Lets the handler wake the UI when files arrive.
pub fn set_repaint(ctx: &eframe::egui::Context) {
    let _ = REPAINT.set(ctx.clone());
}

/// Registers the Apple event handler. Call once, on the main thread, before the event loop starts.
pub fn install() {
    let handler: Retained<OpenHandler> = unsafe { msg_send![OpenHandler::alloc(), init] };
    unsafe {
        NSAppleEventManager::sharedAppleEventManager().setEventHandler_andSelector_forEventClass_andEventID(
            &handler,
            sel!(handleOpen:withReplyEvent:),
            fcc(b"aevt"),
            fcc(b"odoc"),
        );
    }
    // the manager does not retain its handler: keep it alive for the whole run
    // (older handlers are intentionally leaked: the manager holds no reference)
    let _ = HANDLER.set(Retained::into_raw(handler) as usize);
}

/// Files opened since the last call.
pub fn take() -> Vec<PathBuf> {
    PENDING.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}
