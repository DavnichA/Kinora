//! Windows video output for HDR displays: mpv's own Direct3D 11 renderer (`gpu-next`) in a window
//! that always stays directly behind the transparent interface. Unlike OpenGL it can present HDR,
//! and it applies Dolby Vision and HDR10+ metadata.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The window mpv draws into; 0 = none.
static VIDEO: AtomicIsize = AtomicIsize::new(0);

pub struct VideoWindow {
    main: HWND,
    video: HWND,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2` (Windows 11 24H2).
#[repr(C)]
struct ColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    encoding: i32,
    bits: u32,
    /// 0 = SDR, 1 = wide gamut SDR, 2 = HDR
    mode: i32,
}

fn is_hdr(p: &DISPLAYCONFIG_PATH_INFO) -> bool {
    let header = |kind, size: usize| DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size as u32,
        adapterId: p.targetInfo.adapterId,
        id: p.targetInfo.id,
    };
    unsafe {
        let mut new = ColorInfo2 { header: header(15, size_of::<ColorInfo2>()), flags: 0, encoding: 0, bits: 0, mode: 0 };
        if DisplayConfigGetDeviceInfo(&mut new.header) == 0 {
            return new.mode == 2;
        }
        let mut old: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = std::mem::zeroed();
        old.header = header(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>());
        // bit 1: advanced colour is switched on
        DisplayConfigGetDeviceInfo(&mut old.header) == 0 && old.Anonymous.value & 2 != 0
    }
}

/// Names (`\\.\DISPLAY1`) of the monitors with "Use HDR" switched on.
fn hdr_monitors() -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    unsafe {
        let (mut np, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 {
            return out;
        }
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![std::mem::zeroed(); np as usize];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), std::ptr::null_mut()) != 0 {
            return out;
        }
        for p in paths.iter().take(np as usize).filter(|p| is_hdr(p)) {
            let mut name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
            name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            name.header.adapterId = p.sourceInfo.adapterId;
            name.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut name.header) == 0 {
                out.push(name.viewGdiDeviceName.iter().copied().take_while(|c| *c != 0).collect());
            }
        }
    }
    out
}

pub fn any_hdr_display() -> bool {
    !hdr_monitors().is_empty()
}

/// Puts the video window exactly behind the client area of the main window.
unsafe fn follow(main: HWND) {
    let video = VIDEO.load(Ordering::Relaxed) as HWND;
    if video.is_null() {
        return;
    }
    unsafe {
        if IsIconic(main) != 0 || IsWindowVisible(main) == 0 {
            ShowWindow(video, SW_HIDE);
            return;
        }
        let mut r: RECT = std::mem::zeroed();
        let mut p = POINT { x: 0, y: 0 };
        GetClientRect(main, &mut r);
        ClientToScreen(main, &mut p);
        SetWindowPos(video, main, p.x, p.y, r.right, r.bottom, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
    }
}

unsafe extern "system" fn main_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        let r = DefSubclassProc(h, msg, w, l);
        match msg {
            WM_WINDOWPOSCHANGED | WM_SIZE | WM_SHOWWINDOW | WM_ACTIVATE => follow(h),
            WM_DESTROY => {
                let v = VIDEO.swap(0, Ordering::Relaxed) as HWND;
                if !v.is_null() {
                    DestroyWindow(v);
                }
            }
            _ => {}
        }
        r
    }
}

impl VideoWindow {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<VideoWindow, String> {
        let handle = cc.window_handle().map_err(|e| e.to_string())?;
        let RawWindowHandle::Win32(h) = handle.as_raw() else { return Err("not a Win32 window".into()) };
        let main = h.hwnd.get() as HWND;
        unsafe {
            let class = wide("KinoraVideo");
            let instance = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(DefWindowProcW);
            wc.hInstance = instance;
            wc.lpszClassName = class.as_ptr();
            wc.hbrBackground = GetStockObject(BLACK_BRUSH) as HBRUSH;
            RegisterClassW(&wc);
            // disabled: clicks and focus belong to the interface in front
            let video = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_CLIPCHILDREN | WS_DISABLED,
                0,
                0,
                16,
                16,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null::<c_void>(),
            );
            if video.is_null() {
                return Err("could not create the video window".into());
            }
            VIDEO.store(video as isize, Ordering::Relaxed);
            SetWindowSubclass(main, Some(main_proc), 1, 0);
            follow(main);
            Ok(VideoWindow { main, video })
        }
    }

    /// Value for mpv's `wid` option.
    pub fn id(&self) -> String {
        (self.video as isize as u32).to_string()
    }

    /// The monitor the window is on shows HDR.
    pub fn on_hdr_display(&self) -> bool {
        unsafe {
            let mut mi: MONITORINFOEXW = std::mem::zeroed();
            mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(MonitorFromWindow(self.main, MONITOR_DEFAULTTONEAREST), &mut mi as *mut _ as *mut MONITORINFO) == 0 {
                return false;
            }
            let name: Vec<u16> = mi.szDevice.iter().copied().take_while(|c| *c != 0).collect();
            hdr_monitors().contains(&name)
        }
    }
}

impl Drop for VideoWindow {
    fn drop(&mut self) {
        let v = VIDEO.swap(0, Ordering::Relaxed) as HWND;
        if !v.is_null() {
            unsafe { DestroyWindow(v) };
        }
    }
}
