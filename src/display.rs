//! Monitors: listing them, their brightness (DDC/CI), dark overlay windows, finding and moving
//! other programs' windows, and pressing a key into one.
#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};

type HWND = isize;
type BOOL = i32;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RECT {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

#[repr(C)]
struct MONITORINFOEXW {
    cbSize: u32,
    rcMonitor: RECT,
    rcWork: RECT,
    dwFlags: u32,
    szDevice: [u16; 32],
}

#[repr(C)]
struct PHYSICAL_MONITOR {
    handle: isize,
    description: [u16; 128],
}

#[repr(C)]
struct KEYBDINPUT {
    wVk: u16,
    wScan: u16,
    dwFlags: u32,
    time: u32,
    dwExtraInfo: usize,
}

#[repr(C)]
struct INPUT {
    kind: u32,
    ki: KEYBDINPUT,
    _pad: [u8; 8], // the union's largest member (MOUSEINPUT) is 8 bytes longer
}

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfnWndProc: unsafe extern "system" fn(HWND, u32, usize, isize) -> isize,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: isize,
    hIcon: isize,
    hCursor: isize,
    hbrBackground: isize,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: usize,
    lParam: isize,
    time: u32,
    pt: [i32; 2],
    lPrivate: u32,
}

type EnumMonitorProc = unsafe extern "system" fn(isize, isize, *mut RECT, isize) -> BOOL;
type EnumWindowsProc = unsafe extern "system" fn(HWND, isize) -> BOOL;

#[link(name = "user32")]
#[allow(clashing_extern_declarations)] // win.rs declares SendInput with its mouse INPUT
extern "system" {
    fn EnumDisplayMonitors(hdc: isize, clip: *const RECT, proc: EnumMonitorProc, data: isize) -> BOOL;
    fn GetMonitorInfoW(monitor: isize, info: *mut MONITORINFOEXW) -> BOOL;
    fn MonitorFromWindow(hwnd: HWND, flags: u32) -> isize;
    fn SetThreadDpiAwarenessContext(ctx: isize) -> isize;
    fn EnumWindows(proc: EnumWindowsProc, data: isize) -> BOOL;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    fn GetWindowTextW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
    fn GetClassNameW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
    fn IsWindowVisible(hwnd: HWND) -> BOOL;
    fn IsIconic(hwnd: HWND) -> BOOL;
    fn IsZoomed(hwnd: HWND) -> BOOL;
    fn GetWindow(hwnd: HWND, cmd: u32) -> HWND;
    fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> BOOL;
    fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, w: i32, h: i32, flags: u32) -> BOOL;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
    fn GetForegroundWindow() -> HWND;
    fn SetForegroundWindow(hwnd: HWND) -> BOOL;
    fn BringWindowToTop(hwnd: HWND) -> BOOL;
    fn AttachThreadInput(attach: u32, to: u32, on: BOOL) -> BOOL;
    fn SendInput(n: u32, inputs: *const INPUT, size: i32) -> u32;
    fn RegisterClassW(wc: *const WNDCLASSW) -> u16;
    fn CreateWindowExW(
        ex_style: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
        parent: HWND, menu: isize, instance: isize, param: *mut c_void,
    ) -> HWND;
    fn DestroyWindow(hwnd: HWND) -> BOOL;
    fn DefWindowProcW(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize;
    fn SetLayeredWindowAttributes(hwnd: HWND, key: u32, alpha: u8, flags: u32) -> BOOL;
    fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> BOOL;
    fn TranslateMessage(msg: *const MSG) -> BOOL;
    fn DispatchMessageW(msg: *const MSG) -> isize;
    fn PostMessageW(hwnd: HWND, msg: u32, w: usize, l: isize) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> isize;
    fn QueryFullProcessImageNameW(process: isize, flags: u32, buf: *mut u16, len: *mut u32) -> BOOL;
    fn CloseHandle(h: isize) -> BOOL;
}

#[link(name = "gdi32")]
extern "system" {
    fn GetStockObject(kind: i32) -> isize;
}

#[link(name = "dxva2", kind = "raw-dylib")]
extern "system" {
    fn GetNumberOfPhysicalMonitorsFromHMONITOR(monitor: isize, n: *mut u32) -> BOOL;
    fn GetPhysicalMonitorsFromHMONITOR(monitor: isize, n: u32, out: *mut PHYSICAL_MONITOR) -> BOOL;
    fn DestroyPhysicalMonitors(n: u32, monitors: *mut PHYSICAL_MONITOR) -> BOOL;
    fn GetMonitorBrightness(monitor: isize, min: *mut u32, cur: *mut u32, max: *mut u32) -> BOOL;
    fn SetMonitorBrightness(monitor: isize, value: u32) -> BOOL;
}

const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
const MONITORINFOF_PRIMARY: u32 = 1;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const GW_OWNER: u32 = 4;
const SW_MAXIMIZE: i32 = 3;
const SW_SHOWNOACTIVATE: i32 = 4;
const SW_RESTORE: i32 = 9;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const INPUT_KEYBOARD: u32 = 1;
const KEYEVENTF_KEYUP: u32 = 0x0002;
const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const LWA_ALPHA: u32 = 2;
const BLACK_BRUSH: i32 = 4;
const PM_REMOVE: u32 = 1;
const WM_CLOSE: u32 = 0x0010;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Work in real pixels on every monitor, whatever their scaling, on this thread.
pub fn per_monitor_dpi() {
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

// --- Monitors ------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Monitor {
    pub handle: isize,
    pub device: String,
    pub rect: RECT,
    pub work: RECT,
    pub primary: bool,
}

/// The monitors, primary first, then left to right. Real pixels (call `per_monitor_dpi` first).
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(handle: isize, _: isize, _: *mut RECT, data: isize) -> BOOL {
        let out = &mut *(data as *mut Vec<Monitor>);
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(handle, &mut info) != 0 {
            let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
            out.push(Monitor {
                handle,
                device: String::from_utf16_lossy(&info.szDevice[..len]),
                rect: info.rcMonitor,
                work: info.rcWork,
                primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        1
    }
    let mut out: Vec<Monitor> = Vec::new();
    unsafe { EnumDisplayMonitors(0, null(), each, &mut out as *mut _ as isize) };
    sort_monitors(&mut out);
    out
}

fn sort_monitors(list: &mut [Monitor]) {
    list.sort_by_key(|m| (!m.primary, m.rect.left, m.rect.top));
}

/// The index in `monitors` of the monitor a window is mostly on.
pub fn monitor_of(hwnd: HWND, monitors: &[Monitor]) -> Option<usize> {
    let h = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    monitors.iter().position(|m| m.handle == h)
}

// --- Brightness (DDC/CI) ---------------------------------------------------------------

/// Each physical monitor behind a display: its brightness as (min, current, max), or None
/// when it doesn't answer DDC/CI (laptop panels, many TVs, some docks).
pub fn brightness(m: &Monitor) -> Vec<Option<(u32, u32, u32)>> {
    with_physical(m, |handles| {
        handles
            .iter()
            .map(|&h| {
                let (mut min, mut cur, mut max) = (0, 0, 0);
                (unsafe { GetMonitorBrightness(h, &mut min, &mut cur, &mut max) } != 0).then_some((min, cur, max))
            })
            .collect()
    })
}

/// Set each physical monitor's brightness (None leaves it alone). True if all took it.
pub fn set_brightness(m: &Monitor, values: &[Option<u32>]) -> bool {
    with_physical(m, |handles| {
        handles.iter().zip(values).all(|(&h, v)| match v {
            Some(v) => unsafe { SetMonitorBrightness(h, *v) != 0 },
            None => true,
        })
    })
}

fn with_physical<T: Default>(m: &Monitor, f: impl FnOnce(&[isize]) -> T) -> T {
    let mut n = 0u32;
    if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(m.handle, &mut n) } == 0 || n == 0 {
        return T::default();
    }
    let mut list: Vec<PHYSICAL_MONITOR> = (0..n).map(|_| PHYSICAL_MONITOR { handle: 0, description: [0; 128] }).collect();
    if unsafe { GetPhysicalMonitorsFromHMONITOR(m.handle, n, list.as_mut_ptr()) } == 0 {
        return T::default();
    }
    let handles: Vec<isize> = list.iter().map(|p| p.handle).collect();
    let out = f(&handles);
    unsafe { DestroyPhysicalMonitors(n, list.as_mut_ptr()) };
    out
}

// --- Overlays --------------------------------------------------------------------------

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    DefWindowProcW(hwnd, msg, w, l)
}

/// Black, click-through, always-on-top windows covering each monitor at `alpha` (0-255).
/// They belong to the calling thread, which must pump messages (`pump`) while they're up.
pub fn overlays(monitors: &[Monitor], alpha: u8) -> Vec<HWND> {
    let class = wide("NightfallDimOverlay");
    unsafe {
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: overlay_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: GetStockObject(BLACK_BRUSH),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc); // fails harmlessly when already registered
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        monitors
            .iter()
            .filter_map(|m| {
                let r = m.rect;
                let hwnd = CreateWindowExW(
                    ex, class.as_ptr(), class.as_ptr(), WS_POPUP, r.left, r.top, r.width(), r.height(), 0, 0, instance,
                    null_mut(),
                );
                if hwnd == 0 {
                    return None;
                }
                SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                Some(hwnd)
            })
            .collect()
    }
}

pub fn close_overlays(windows: &[HWND]) {
    for &w in windows {
        unsafe { DestroyWindow(w) };
    }
}

/// Handle this thread's pending window messages.
pub fn pump() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// --- Other programs' windows -------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Window {
    pub hwnd: HWND,
    pub pid: u32,
    pub exe: String, // "chrome.exe", lowercase
    pub title: String,
    pub class: String,
}

fn process_exe(pid: u32) -> String {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return String::new();
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or("").to_ascii_lowercase()
    }
}

/// Visible top-level windows that have a title, as the taskbar would list them.
pub fn windows() -> Vec<Window> {
    unsafe extern "system" fn each(hwnd: HWND, data: isize) -> BOOL {
        let out = &mut *(data as *mut Vec<Window>);
        if IsWindowVisible(hwnd) == 0 || GetWindow(hwnd, GW_OWNER) != 0 {
            return 1;
        }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        out.push(Window { hwnd, pid, exe: String::new(), title, class });
        1
    }
    let mut out: Vec<Window> = Vec::new();
    unsafe { EnumWindows(each, &mut out as *mut _ as isize) };
    for w in &mut out {
        w.exe = process_exe(w.pid);
    }
    out
}

/// The executables of a browser by the name its extension reports.
pub fn browser_exes(browser: &str) -> &'static [&'static str] {
    match browser.to_ascii_lowercase().as_str() {
        "edge" => &["msedge.exe"],
        "firefox" => &["firefox.exe"],
        "brave" => &["brave.exe"],
        "opera" => &["opera.exe", "opera_gx.exe"],
        "vivaldi" => &["vivaldi.exe"],
        _ => &["chrome.exe"],
    }
}

/// The browser window showing a tab with this title (the window title starts with it).
pub fn find_browser_window(list: &[Window], browser: &str, tab_title: &str) -> Option<Window> {
    let exes = browser_exes(browser);
    let main_window = |w: &&Window| w.class.starts_with("Chrome_WidgetWin") || w.class == "MozillaWindowClass";
    let ours = list.iter().filter(|w| exes.contains(&w.exe.as_str())).filter(main_window);
    let tab_title = tab_title.trim();
    let mut best = None;
    for w in ours {
        if !tab_title.is_empty() && w.title.starts_with(tab_title) {
            return Some(w.clone());
        }
        if best.is_none() {
            best = Some(w.clone());
        }
    }
    // Firefox and some titles get shortened or reworded; any window of the browser will do.
    best
}

/// Move a window to a monitor's work area, keeping its size where it fits; maximize it there
/// if asked. Real pixels: call `per_monitor_dpi` first.
pub fn move_window(hwnd: HWND, to: &Monitor, maximize: bool) -> bool {
    unsafe {
        if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r);
        let target = place(r, to.work);
        let ok = SetWindowPos(
            hwnd,
            0,
            target.left,
            target.top,
            target.width(),
            target.height(),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        ) != 0;
        if maximize {
            ShowWindow(hwnd, SW_MAXIMIZE);
        }
        ok
    }
}

/// Put a window exactly over `rect` (a full-screen window onto another monitor, say).
pub fn cover(hwnd: HWND, rect: RECT) -> bool {
    unsafe {
        SetWindowPos(hwnd, 0, rect.left, rect.top, rect.width(), rect.height(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED) != 0
    }
}

/// A window rectangle the size of `r` (shrunk to fit) centred in `area`.
pub fn place(r: RECT, area: RECT) -> RECT {
    let w = r.width().clamp(200, area.width().max(200));
    let h = r.height().clamp(150, area.height().max(150));
    let left = area.left + (area.width() - w) / 2;
    let top = area.top + (area.height() - h) / 2;
    RECT { left, top, right: left + w, bottom: top + h }
}

pub fn is_maximized(hwnd: HWND) -> bool {
    unsafe { IsZoomed(hwnd) != 0 }
}

/// Bring a window to the front, even though Nightfall isn't the foreground app.
pub fn bring_to_front(hwnd: HWND) -> bool {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, null_mut());
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, 1) != 0;
        BringWindowToTop(hwnd);
        let ok = SetForegroundWindow(hwnd) != 0;
        if attached {
            AttachThreadInput(me, fg_thread, 0);
        }
        ok && GetForegroundWindow() == hwnd
    }
}

/// True while `hwnd` is the window that gets the keyboard.
pub fn is_foreground(hwnd: HWND) -> bool {
    unsafe { GetForegroundWindow() == hwnd }
}

/// Press and release one key (a virtual-key code) in whatever window has the keyboard.
pub fn press_key(vk: u16) {
    let key = |flags| INPUT {
        kind: INPUT_KEYBOARD,
        ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        _pad: [0; 8],
    };
    let inputs = [key(0), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

/// Ask a window to close, as its close button would.
pub fn close_window(hwnd: HWND) {
    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_layouts_match_windows() {
        assert_eq!(size_of::<INPUT>(), 40);
        assert_eq!(size_of::<MONITORINFOEXW>(), 104);
        assert_eq!(size_of::<PHYSICAL_MONITOR>(), 264);
        assert_eq!(size_of::<MSG>(), 48);
    }

    #[test]
    fn windows_are_placed_inside_the_target() {
        let area = RECT { left: 1920, top: 0, right: 3840, bottom: 1040 };
        let small = place(RECT { left: 10, top: 10, right: 1210, bottom: 810 }, area);
        assert_eq!(small, RECT { left: 2280, top: 120, right: 3480, bottom: 920 });
        let huge = place(RECT { left: 0, top: 0, right: 5000, bottom: 3000 }, area);
        assert_eq!(huge, area);
    }

    #[test]
    fn monitors_sort_primary_first_then_left_to_right() {
        let m = |left, primary| Monitor {
            handle: left as isize,
            device: String::new(),
            rect: RECT { left, top: 0, right: left + 100, bottom: 100 },
            work: RECT::default(),
            primary,
        };
        let mut list = vec![m(1920, false), m(-1920, false), m(0, true)];
        sort_monitors(&mut list);
        assert_eq!(list.iter().map(|m| m.rect.left).collect::<Vec<_>>(), [0, -1920, 1920]);
    }

    #[test]
    fn browser_windows_are_matched_by_tab_title() {
        let w = |exe: &str, title: &str| Window {
            hwnd: 1,
            pid: 1,
            exe: exe.into(),
            title: title.into(),
            class: "Chrome_WidgetWin_1".into(),
        };
        let list = [
            w("chrome.exe", "Inbox - Google Chrome"),
            w("chrome.exe", "Rain sounds - YouTube - Google Chrome"),
            w("msedge.exe", "Rain sounds - YouTube - Profile 1 - Microsoft\u{200b} Edge"),
        ];
        assert_eq!(find_browser_window(&list, "Chrome", "Rain sounds - YouTube").unwrap().title, list[1].title);
        assert_eq!(find_browser_window(&list, "Edge", "Rain sounds - YouTube").unwrap().exe, "msedge.exe");
        assert!(find_browser_window(&list, "Firefox", "x").is_none());
    }

    /// Lists this PC's monitors, their brightness and the browser windows. Changes nothing.
    /// Run with `cargo test -- --ignored lists_this_pcs_displays --nocapture`.
    #[test]
    #[ignore]
    fn lists_this_pcs_displays() {
        per_monitor_dpi();
        for m in monitors() {
            println!("{} primary={} {:?} work {:?} brightness {:?}", m.device, m.primary, m.rect, m.work, brightness(&m));
        }
        for w in windows().iter().filter(|w| w.class.starts_with("Chrome_WidgetWin") || w.class == "MozillaWindowClass") {
            println!("{} [{}] {:?}", w.exe, w.class, w.title);
        }
    }
}
