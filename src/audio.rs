//! Windows sound: the default playback device's volume (Core Audio) and the media session
//! Windows shows in its volume flyout (Windows.Media.Control), both declared by hand.

pub struct Session {
    pub title: String,
    pub artist: String,
    pub app: String,
    pub playing: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Media {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
}

pub trait Audio {
    /// The master level (0 to 1) and mute of the default playback device; None if there is none.
    fn level(&mut self) -> Option<(f32, bool)>;
    fn set_level(&mut self, v: f32) -> bool;
    fn set_mute(&mut self, m: bool) -> bool;
    /// The session Windows' media controls show, if any.
    fn session(&mut self) -> Option<Session>;
    /// True if the app accepted the command.
    fn media(&mut self, m: Media) -> bool;
}

/// A readable name for a media session's app id ("chrome.exe", "Microsoft.ZuneMusic_8wek…!App").
pub fn app_name(aumid: &str) -> String {
    let id = aumid.rsplit(['\\', '/']).next().unwrap_or("");
    let id = id.rsplit('!').next().unwrap_or(""); // packaged apps: Family!AppId
    let id = id.strip_suffix(".exe").or_else(|| id.strip_suffix(".EXE")).unwrap_or(id);
    let id = id.split("._crx_").next().unwrap_or(""); // Chrome's installed web apps
    let id = id.rsplit('.').next().unwrap_or("");
    let known = match id.to_ascii_lowercase().as_str() {
        "msedge" => "Edge",
        "chrome" => "Chrome",
        "firefox" | "308046b0af4a39cb" => "Firefox",
        "vlc" => "VLC",
        "zunemusic" | "zunevideo" | "media.player" => "Media Player",
        "spotify" => "Spotify",
        "brave" => "Brave",
        "opera" => "Opera",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    let looks_like_a_hash = id.len() >= 12 && id.chars().all(|c| c.is_ascii_hexdigit());
    let mut chars = id.chars();
    match chars.next() {
        Some(first) if !looks_like_a_hash => first.to_uppercase().chain(chars).collect(),
        _ => "An app".into(),
    }
}

// --- Windows -------------------------------------------------------------------------
#[allow(non_snake_case, clippy::upper_case_acronyms)]
mod sys {
    use std::ffi::c_void;

    pub type HRESULT = i32;
    pub type Ptr = *mut c_void;

    #[repr(C)]
    pub struct GUID(pub u32, pub u16, pub u16, pub [u8; 8]);

    #[link(name = "ole32")]
    extern "system" {
        pub fn CoCreateInstance(clsid: *const GUID, outer: Ptr, ctx: u32, iid: *const GUID, out: *mut Ptr) -> HRESULT;
    }

    // Linked straight to the DLL: the build tools don't always ship combase.lib.
    #[link(name = "combase", kind = "raw-dylib")]
    extern "system" {
        pub fn RoInitialize(kind: u32) -> HRESULT;
        pub fn RoGetActivationFactory(class: Ptr, iid: *const GUID, out: *mut Ptr) -> HRESULT;
        pub fn WindowsCreateString(s: *const u16, len: u32, out: *mut Ptr) -> HRESULT;
        pub fn WindowsDeleteString(s: Ptr) -> HRESULT;
        pub fn WindowsGetStringRawBuffer(s: Ptr, len: *mut u32) -> *const u16;
    }

    pub const CLSCTX_ALL: u32 = 0x17;
    pub const RO_INIT_MULTITHREADED: u32 = 1;
    pub const CLSID_MM_DEVICE_ENUMERATOR: GUID =
        GUID(0xBCDE_0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
    pub const IID_IMM_DEVICE_ENUMERATOR: GUID =
        GUID(0xA956_64D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
    pub const IID_IAUDIO_ENDPOINT_VOLUME: GUID =
        GUID(0x5CDF_2C82, 0x841E, 0x4546, [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A]);
    pub const IID_IASYNC_INFO: GUID = GUID(0x0000_0036, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    pub const IID_SESSION_MANAGER_STATICS: GUID =
        GUID(0x2050_C4EE, 0x11A0, 0x57DE, [0xAE, 0xD7, 0xC9, 0x7C, 0x70, 0x33, 0x82, 0x45]);
    pub const SESSION_MANAGER_CLASS: &str = "Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager";

    // Vtable slots. IUnknown is 0-2; IInspectable adds 3-5.
    pub const QUERY_INTERFACE: usize = 0;
    pub const RELEASE: usize = 2;
    // IMMDeviceEnumerator, IMMDevice, IAudioEndpointVolume
    pub const GET_DEFAULT_AUDIO_ENDPOINT: usize = 4;
    pub const ACTIVATE: usize = 3;
    pub const SET_MASTER_VOLUME_SCALAR: usize = 7;
    pub const GET_MASTER_VOLUME_SCALAR: usize = 9;
    pub const SET_MUTE: usize = 14;
    pub const GET_MUTE: usize = 15;
    // IAsyncInfo, IAsyncOperation<T>
    pub const ASYNC_STATUS: usize = 7;
    pub const ASYNC_CANCEL: usize = 9;
    pub const GET_RESULTS: usize = 8;
    // GlobalSystemMediaTransportControlsSessionManager(Statics)
    pub const REQUEST_ASYNC: usize = 6;
    pub const GET_CURRENT_SESSION: usize = 6;
    // GlobalSystemMediaTransportControlsSession
    pub const SOURCE_APP: usize = 6;
    pub const MEDIA_PROPERTIES_ASYNC: usize = 7;
    pub const PLAYBACK_INFO: usize = 9;
    pub const TRY_PLAY: usize = 10;
    pub const TRY_PAUSE: usize = 11;
    pub const TRY_SKIP_NEXT: usize = 16;
    pub const TRY_SKIP_PREVIOUS: usize = 17;
    pub const TRY_TOGGLE_PLAY_PAUSE: usize = 20;
    // ...PlaybackInfo, ...PlaybackControls, ...MediaProperties
    pub const CONTROLS: usize = 6;
    pub const PLAYBACK_STATUS: usize = 7;
    pub const IS_NEXT_ENABLED: usize = 12;
    pub const IS_PREVIOUS_ENABLED: usize = 13;
    pub const TITLE: usize = 6;
    pub const ARTIST: usize = 9;
    pub const PLAYING: i32 = 4;
}

use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use sys::*;

/// An interface pointer we own one reference to.
struct Com(Ptr);

impl Drop for Com {
    fn drop(&mut self) {
        let release: unsafe extern "system" fn(Ptr) -> u32 = unsafe { self.slot(RELEASE) };
        unsafe { release(self.0) };
    }
}

impl Com {
    fn new(p: Ptr) -> Option<Com> {
        // Not `then_some(Com(p))`: that builds and drops a Com(null) when p is null, and
        // dropping one calls Release through address 0. The optimizer takes that as proof
        // that p is never null and removes this check.
        if p.is_null() {
            None
        } else {
            Some(Com(p))
        }
    }

    /// The method in vtable slot `i`, typed by the caller.
    unsafe fn slot<F: Copy>(&self, i: usize) -> F {
        let vtable = *(self.0 as *const *const usize);
        std::mem::transmute_copy(&*vtable.add(i))
    }

    /// `HRESULT method(this, T* out)`
    fn get<T: Copy + Default>(&self, i: usize) -> Option<T> {
        let mut out = T::default();
        let f: unsafe extern "system" fn(Ptr, *mut T) -> HRESULT = unsafe { self.slot(i) };
        (unsafe { f(self.0, &mut out) } >= 0).then_some(out)
    }

    /// `HRESULT method(this, IFoo** out)`
    fn object(&self, i: usize) -> Option<Com> {
        let mut out = null_mut();
        let f: unsafe extern "system" fn(Ptr, *mut Ptr) -> HRESULT = unsafe { self.slot(i) };
        if unsafe { f(self.0, &mut out) } < 0 {
            return None;
        }
        Com::new(out)
    }

    /// `HRESULT method(this, HSTRING* out)`
    fn string(&self, i: usize) -> Option<String> {
        let h = self.get::<usize>(i)? as Ptr;
        Some(hstring_take(h))
    }

    fn query(&self, iid: &GUID) -> Option<Com> {
        let mut out = null_mut();
        let f: unsafe extern "system" fn(Ptr, *const GUID, *mut Ptr) -> HRESULT = unsafe { self.slot(QUERY_INTERFACE) };
        if unsafe { f(self.0, iid, &mut out) } < 0 {
            return None;
        }
        Com::new(out)
    }
}

fn hstring_take(h: Ptr) -> String {
    if h.is_null() {
        return String::new();
    }
    let mut len = 0u32;
    let s = unsafe {
        let p = WindowsGetStringRawBuffer(h, &mut len);
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len as usize));
        WindowsDeleteString(h);
        s
    };
    s
}

/// How long a media app gets to answer.
const ASYNC_TIMEOUT: Duration = Duration::from_secs(2);

/// Wait for a WinRT IAsyncOperation to complete. False if it failed or took too long.
fn finished(op: &Com) -> bool {
    let Some(info) = op.query(&IID_IASYNC_INFO) else { return false };
    let deadline = Instant::now() + ASYNC_TIMEOUT;
    loop {
        match info.get::<i32>(ASYNC_STATUS) {
            Some(0) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Some(1) => return true, // completed
            Some(0) => {
                let cancel: unsafe extern "system" fn(Ptr) -> HRESULT = unsafe { info.slot(ASYNC_CANCEL) };
                unsafe { cancel(info.0) };
                crate::warning!("a media app took too long to answer");
                return false;
            }
            _ => return false, // cancelled or error
        }
    }
}

pub struct WinAudio {
    devices: Option<Com>,
    sessions: Option<Com>,
}

// The interface pointers are free-threaded (multithreaded apartment), and only the sound
// thread uses them.
unsafe impl Send for WinAudio {}

impl WinAudio {
    /// Joins the multithreaded apartment on the calling thread, which should be the only one
    /// that uses it.
    pub fn new() -> WinAudio {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let mut devices = null_mut();
        let hr = unsafe {
            CoCreateInstance(&CLSID_MM_DEVICE_ENUMERATOR, null_mut(), CLSCTX_ALL, &IID_IMM_DEVICE_ENUMERATOR, &mut devices)
        };
        if hr < 0 {
            crate::warning!("Windows audio unavailable (0x{hr:08X})");
        }
        WinAudio { devices: Com::new(devices), sessions: None }
    }

    fn endpoint(&self) -> Option<Com> {
        let devices = self.devices.as_ref()?;
        const E_RENDER: i32 = 0;
        const E_MULTIMEDIA: i32 = 1;
        let mut device = null_mut();
        let f: unsafe extern "system" fn(Ptr, i32, i32, *mut Ptr) -> HRESULT = unsafe { devices.slot(GET_DEFAULT_AUDIO_ENDPOINT) };
        if unsafe { f(devices.0, E_RENDER, E_MULTIMEDIA, &mut device) } < 0 {
            return None; // no playback device right now
        }
        let device = Com::new(device)?;
        let mut volume = null_mut();
        let activate: unsafe extern "system" fn(Ptr, *const GUID, u32, Ptr, *mut Ptr) -> HRESULT = unsafe { device.slot(ACTIVATE) };
        if unsafe { activate(device.0, &IID_IAUDIO_ENDPOINT_VOLUME, CLSCTX_ALL, null_mut(), &mut volume) } < 0 {
            return None;
        }
        Com::new(volume)
    }

    fn manager(&mut self) -> Option<&Com> {
        if self.sessions.is_none() {
            self.sessions = request_manager();
        }
        self.sessions.as_ref()
    }

    fn current(&mut self) -> Option<Com> {
        self.manager()?.object(GET_CURRENT_SESSION)
    }
}

fn request_manager() -> Option<Com> {
    let name: Vec<u16> = SESSION_MANAGER_CLASS.encode_utf16().collect();
    let mut class = null_mut();
    unsafe { WindowsCreateString(name.as_ptr(), name.len() as u32, &mut class) };
    let mut statics = null_mut();
    let hr = unsafe { RoGetActivationFactory(class, &IID_SESSION_MANAGER_STATICS, &mut statics) };
    unsafe { WindowsDeleteString(class) };
    if hr < 0 {
        crate::warning!("Windows media sessions unavailable (0x{hr:08X})");
        return None;
    }
    let op = Com::new(statics)?.object(REQUEST_ASYNC)?;
    if !finished(&op) {
        return None;
    }
    op.object(GET_RESULTS)
}

fn dry_run(what: &str) -> bool {
    if crate::cfg().dry_run {
        crate::info!("dry run: would {what}");
        return true;
    }
    false
}

impl Audio for WinAudio {
    fn level(&mut self) -> Option<(f32, bool)> {
        let ep = self.endpoint()?;
        Some((ep.get::<f32>(GET_MASTER_VOLUME_SCALAR)?, ep.get::<i32>(GET_MUTE)? != 0))
    }

    fn set_level(&mut self, v: f32) -> bool {
        let v = v.clamp(0.0, 1.0);
        if dry_run(&format!("set the volume to {:.0}", v * 100.0)) {
            return true;
        }
        let Some(ep) = self.endpoint() else { return false };
        let f: unsafe extern "system" fn(Ptr, f32, *const GUID) -> HRESULT = unsafe { ep.slot(SET_MASTER_VOLUME_SCALAR) };
        unsafe { f(ep.0, v, null()) >= 0 }
    }

    fn set_mute(&mut self, m: bool) -> bool {
        if dry_run(if m { "mute" } else { "unmute" }) {
            return true;
        }
        let Some(ep) = self.endpoint() else { return false };
        let f: unsafe extern "system" fn(Ptr, i32, *const GUID) -> HRESULT = unsafe { ep.slot(SET_MUTE) };
        unsafe { f(ep.0, m as i32, null()) >= 0 }
    }

    fn session(&mut self) -> Option<Session> {
        let s = self.current()?;
        let app = app_name(&s.string(SOURCE_APP).unwrap_or_default());
        let info = s.object(PLAYBACK_INFO);
        let playing = info.as_ref().and_then(|i| i.get::<i32>(PLAYBACK_STATUS)) == Some(PLAYING);
        let controls = info.as_ref().and_then(|i| i.object(CONTROLS));
        let enabled = |slot| controls.as_ref().and_then(|c| c.get::<u8>(slot)).is_some_and(|b| b != 0);
        let (mut title, mut artist) = (String::new(), String::new());
        if let Some(op) = s.object(MEDIA_PROPERTIES_ASYNC) {
            if finished(&op) {
                if let Some(props) = op.object(GET_RESULTS) {
                    title = props.string(TITLE).unwrap_or_default();
                    artist = props.string(ARTIST).unwrap_or_default();
                }
            }
        }
        Some(Session {
            title,
            artist,
            app,
            playing,
            can_next: enabled(IS_NEXT_ENABLED),
            can_previous: enabled(IS_PREVIOUS_ENABLED),
        })
    }

    fn media(&mut self, m: Media) -> bool {
        let (slot, what) = match m {
            Media::Play => (TRY_PLAY, "play"),
            Media::Pause => (TRY_PAUSE, "pause"),
            Media::Toggle => (TRY_TOGGLE_PLAY_PAUSE, "play or pause"),
            Media::Next => (TRY_SKIP_NEXT, "skip to the next track"),
            Media::Previous => (TRY_SKIP_PREVIOUS, "go back a track"),
        };
        if dry_run(what) {
            return true;
        }
        let Some(op) = self.current().and_then(|s| s.object(slot)) else { return false };
        finished(&op) && op.get::<u8>(GET_RESULTS).is_some_and(|ok| ok != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_name_is_readable() {
        assert_eq!(app_name("chrome.exe"), "Chrome");
        assert_eq!(app_name("Spotify.exe"), "Spotify");
        assert_eq!(app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player");
        assert_eq!(app_name("MSEdge"), "Edge");
        assert_eq!(app_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(app_name(r"C:\Program Files\VideoLAN\VLC\vlc.exe"), "VLC");
        assert_eq!(app_name("Chrome._crx_abcdef"), "Chrome");
        assert_eq!(app_name("mpv"), "Mpv");
        assert_eq!(app_name(""), "An app");
    }

    #[test]
    fn guids_are_16_bytes() {
        assert_eq!(std::mem::size_of::<GUID>(), 16);
    }

    /// Windows says "nothing playing" with S_OK and a null session. That has to come back as
    /// None, not as an object whose first call reads address 0 (2.4.0 crashed this way).
    #[test]
    fn a_null_interface_is_none() {
        assert!(Com::new(null_mut()).is_none());
    }

    /// Reads (never changes) this PC's volume and what's playing.
    /// Run with `cargo test -- --ignored reads_this_pcs_sound --nocapture`.
    #[test]
    #[ignore]
    fn reads_this_pcs_sound() {
        let mut a = WinAudio::new();
        let level = a.level();
        println!("level: {level:?}");
        assert!(level.is_some(), "no playback device found");
        let t = Instant::now();
        match a.session() {
            Some(s) => println!(
                "session: {:?} by {:?} in {} (playing {}, next {}, previous {}) in {:?}",
                s.title, s.artist, s.app, s.playing, s.can_next, s.can_previous, t.elapsed()
            ),
            None => println!("no session (manager reachable: {})", a.manager().is_some()),
        }
        assert!(a.manager().is_some(), "media session manager unreachable");
    }
}
