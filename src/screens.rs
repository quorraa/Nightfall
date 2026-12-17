//! Other ways to put the screens to bed than switching them off: dim them (and put every
//! monitor's brightness back afterwards), or show a calm scene on each one. Either ends when
//! someone uses the PC, the phone wakes the screens, or a scene page reports a touch.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::display::{self, Monitor};
use crate::scene_profiles;

/// How dark the dim layer is (0-255) on monitors whose brightness Nightfall can't lower,
/// and on top of the lowered brightness on those it can.
const DIM_ALPHA: u8 = 175;
const DIM_ALPHA_OVER_DDC: u8 = 110;
/// Input in the first moments after dimming is ignored (a mouse settling, a key let go).
const GRACE: Duration = Duration::from_secs(2);

enum Active {
    Normal,
    Dim { stop: Arc<AtomicBool>, thread: Option<JoinHandle<()>> },
    Scene { id: String, children: Vec<Child>, since: Instant },
}

static ACTIVE: Mutex<Active> = Mutex::new(Active::Normal);

fn active() -> std::sync::MutexGuard<'static, Active> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// "normal", "dim" or "scene", and the scene's id.
pub fn current() -> (&'static str, Option<String>) {
    let mut a = active();
    if let Active::Scene { since, .. } = &*a {
        // Closed by hand (Alt+F4)? Then it's over.
        if since.elapsed() > Duration::from_secs(20) && !crate::cfg().dry_run && scene_windows().is_empty() {
            *a = Active::Normal;
        }
    }
    match &*a {
        Active::Normal => ("normal", None),
        Active::Dim { .. } => ("dim", None),
        Active::Scene { id, .. } => ("scene", Some(id.clone())),
    }
}

/// Put the screens back as they were: brightness restored, scenes closed.
pub fn restore() {
    drop(end_current());
}

/// Start putting the screens back; the thread doing it, to wait for before dimming or showing
/// a scene again (a new dim must not read the old one's lowered brightness as the normal one,
/// and a new scene's Edge must not be handed to the old one while it shuts down).
fn end_current() -> Option<JoinHandle<()>> {
    let previous = std::mem::replace(&mut *active(), Active::Normal);
    match previous {
        Active::Normal => None,
        Active::Dim { stop, thread } => {
            stop.store(true, Ordering::SeqCst);
            thread
        }
        Active::Scene { children, .. } => close_scenes(children),
    }
}

fn end_and_wait() {
    if let Some(t) = end_current() {
        let _ = t.join();
    }
}

// --- Dimming ------------------------------------------------------------------------------

fn saved_path() -> PathBuf {
    crate::data_dir().join("brightness.txt")
}

pub fn dim() -> io::Result<()> {
    end_and_wait();
    if crate::cfg().dry_run {
        crate::info!("dry run: would dim the screens");
        *active() = Active::Dim { stop: Arc::new(AtomicBool::new(false)), thread: None };
        return Ok(());
    }
    let stop = Arc::new(AtomicBool::new(false));
    // Hold the lock while starting so the thread's own end can't run before it's recorded.
    let mut a = active();
    let s = stop.clone();
    let thread = std::thread::Builder::new().name("dim".into()).spawn(move || dim_until_woken(s))?;
    *a = Active::Dim { stop, thread: Some(thread) };
    Ok(())
}

fn dim_until_woken(stop: Arc<AtomicBool>) {
    display::per_monitor_dpi();
    let monitors = display::monitors();
    let saved: Vec<Vec<Option<(u32, u32, u32)>>> = monitors.iter().map(display::brightness).collect();
    save_brightness(&monitors, &saved);
    let (mut ddc, mut plain) = (Vec::new(), Vec::new());
    for (m, b) in monitors.iter().zip(&saved) {
        if b.iter().any(Option::is_some) {
            let lowest: Vec<Option<u32>> = b.iter().map(|v| v.map(|(min, _, _)| min)).collect();
            if !display::set_brightness(m, &lowest) {
                crate::warning!("{} didn't take the lower brightness", m.device);
            }
            ddc.push(m.clone());
        } else {
            plain.push(m.clone());
        }
    }
    let mut layers = display::overlays(&plain, DIM_ALPHA);
    layers.extend(display::overlays(&ddc, DIM_ALPHA_OVER_DDC));
    crate::info!("screens dimmed ({} by brightness, {} by a dark layer)", ddc.len(), plain.len());

    let started = Instant::now();
    let mut seen = crate::win::last_input_tick();
    loop {
        display::pump();
        if stop.load(Ordering::SeqCst) {
            crate::info!("undimming");
            break;
        }
        let tick = crate::win::last_input_tick();
        if started.elapsed() < GRACE {
            seen = tick;
        } else if tick != seen {
            crate::info!("someone used the PC; undimming");
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    display::close_overlays(&layers);
    // Look the monitors up again: one switched off or unplugged meanwhile has a new handle.
    let now = display::monitors();
    let mut all_back = true;
    for (m, b) in monitors.iter().zip(&saved) {
        let back: Vec<Option<u32>> = b.iter().map(|v| v.map(|(_, cur, _)| cur)).collect();
        if back.iter().all(Option::is_none) {
            continue;
        }
        let ok = now.iter().find(|n| n.device == m.device).is_some_and(|n| display::set_brightness(n, &back));
        if !ok {
            crate::warning!("{} didn't take its brightness back; Nightfall tries again when it next starts", m.device);
            all_back = false;
        }
    }
    if all_back {
        let _ = fs::remove_file(saved_path());
    }
    let mut a = active();
    if matches!(&*a, Active::Dim { stop: s, .. } if Arc::ptr_eq(s, &stop)) {
        *a = Active::Normal;
    }
}

/// "\\.\DISPLAY2<TAB>0<TAB>35" for each physical monitor that answered, so the brightness
/// comes back even if Nightfall stops while dimmed.
fn save_brightness(monitors: &[Monitor], values: &[Levels]) {
    let text = brightness_lines(monitors.iter().map(|m| m.device.as_str()).zip(values));
    if !text.is_empty() {
        let _ = fs::write(saved_path(), text);
    }
}

/// Each physical monitor's (min, current, max) brightness, or None if it doesn't say.
type Levels = Vec<Option<(u32, u32, u32)>>;

fn brightness_lines<'a>(list: impl Iterator<Item = (&'a str, &'a Levels)>) -> String {
    let mut text = String::new();
    for (device, b) in list {
        for (i, v) in b.iter().enumerate() {
            if let Some((_, cur, _)) = v {
                text += &format!("{device}\t{i}\t{cur}\n");
            }
        }
    }
    text
}

fn parse_brightness(text: &str) -> Vec<(String, usize, u32)> {
    text.lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            Some((p.next()?.to_string(), p.next()?.parse().ok()?, p.next()?.parse().ok()?))
        })
        .collect()
}

/// At startup: if Nightfall stopped while the screens were dimmed, put the brightness back.
pub fn restore_saved_brightness() {
    let Ok(text) = fs::read_to_string(saved_path()) else { return };
    let saved = parse_brightness(&text);
    display::per_monitor_dpi();
    for m in display::monitors() {
        let n = display::brightness(&m).len();
        let mut values = vec![None; n];
        for (device, i, v) in &saved {
            if *device == m.device && *i < n {
                values[*i] = Some(*v);
            }
        }
        if values.iter().any(Option::is_some) {
            display::set_brightness(&m, &values);
            crate::info!("put the brightness of {} back after a restart", m.device);
        }
    }
    let _ = fs::remove_file(saved_path());
}

// --- Scenes ------------------------------------------------------------------------------

/// A scene id as the page names them: lowercase letters, digits and dashes.
pub fn valid_scene(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn edge() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            candidates.push(PathBuf::from(base).join(r"Microsoft\Edge\Application\msedge.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn window_title(n: usize) -> String {
    format!("Nightfall screen {n}")
}

fn scene_windows() -> Vec<display::Window> {
    display::windows().into_iter().filter(|w| w.exe == "msedge.exe" && w.title.starts_with("Nightfall screen")).collect()
}

/// Show scene `id` full screen on every monitor, one Edge window each.
pub fn show_scene(id: &str) -> io::Result<()> {
    if !valid_scene(id) {
        return Err(io::Error::other(format!("no such scene: {id:?}")));
    }
    end_and_wait();
    if crate::cfg().dry_run {
        crate::info!("dry run: would show the {id} scene on the screens");
        *active() = Active::Scene { id: id.into(), children: vec![], since: Instant::now() };
        return Ok(());
    }
    let edge = edge().ok_or_else(|| io::Error::other("Microsoft Edge isn't installed, and scenes need it"))?;
    display::per_monitor_dpi();
    let monitors = display::monitors();
    let port = crate::cfg().port;
    let mut children = Vec::new();
    for (n, m) in monitors.iter().enumerate() {
        let url = format!("http://127.0.0.1:{port}/screen.html?scene={id}&monitor={n}");
        let profile = scene_profiles::root().join(n.to_string());
        let child = Command::new(&edge)
            .arg(format!("--app={url}"))
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(format!("--window-position={},{}", m.rect.left, m.rect.top))
            .arg(format!("--window-size={},{}", m.rect.width(), m.rect.height()))
            .args([
                "--start-fullscreen",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                "--autoplay-policy=no-user-gesture-required",
                "--disable-features=msEdgeSidebarV2,msUndersideButton,Translate,msImplicitSignin",
            ])
            .args(scene_profiles::EDGE_FLAGS)
            .spawn();
        match child {
            Ok(c) => children.push(c),
            Err(e) => crate::error!("could not start Edge for a scene: {e}"),
        }
    }
    if children.is_empty() {
        return Err(io::Error::other("Edge didn't start"));
    }
    *active() = Active::Scene { id: id.into(), children, since: Instant::now() };
    crate::info!("showing the {id} scene on {} screen(s)", monitors.len());
    std::thread::spawn(move || place_scene_windows(monitors));
    Ok(())
}

/// Edge may open a window on the wrong monitor when monitors have different scaling: put
/// each one exactly over its monitor as it appears.
fn place_scene_windows(monitors: Vec<Monitor>) {
    display::per_monitor_dpi();
    let started = Instant::now();
    let mut placed = vec![false; monitors.len()];
    while started.elapsed() < Duration::from_secs(15) && placed.iter().any(|p| !p) {
        std::thread::sleep(Duration::from_millis(250));
        let windows = scene_windows();
        for (n, m) in monitors.iter().enumerate() {
            if placed[n] {
                continue;
            }
            if let Some(w) = windows.iter().find(|w| w.title == window_title(n)) {
                display::cover(w.hwnd, m.rect);
                placed[n] = true;
            }
        }
    }
    if placed.iter().any(|p| !p) {
        crate::warning!("not every scene window appeared");
    }
}

fn close_scenes(mut children: Vec<Child>) -> Option<JoinHandle<()>> {
    if crate::cfg().dry_run {
        crate::info!("dry run: would close the scene windows");
        return None;
    }
    for w in scene_windows() {
        display::close_window(w.hwnd);
    }
    Some(std::thread::spawn(move || {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(3) && children.iter_mut().any(|c| matches!(c.try_wait(), Ok(None))) {
            std::thread::sleep(Duration::from_millis(100));
        }
        for c in &mut children {
            if matches!(c.try_wait(), Ok(None)) {
                let _ = c.kill();
            }
        }
        crate::info!("scene windows closed");
        scene_profiles::trim_when_closed();
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_survives_a_round_trip() {
        let a = vec![None, Some((0, 35, 100))];
        let b = vec![Some((10, 80, 100))];
        let text = brightness_lines([(r"\\.\DISPLAY1", &a), (r"\\.\DISPLAY2", &b)].into_iter());
        assert_eq!(text, "\\\\.\\DISPLAY1\t1\t35\n\\\\.\\DISPLAY2\t0\t80\n");
        assert_eq!(
            parse_brightness(&text),
            [(r"\\.\DISPLAY1".to_string(), 1, 35), (r"\\.\DISPLAY2".to_string(), 0, 80)]
        );
        assert!(parse_brightness("junk\nx\ty\n").is_empty());
    }

    #[test]
    fn scene_ids_are_plain() {
        assert!(valid_scene("aurora"));
        assert!(valid_scene("deep-sea-2"));
        for bad in ["", "Aurora", "../x", "a b", "a&monitor=9", &"a".repeat(41)] {
            assert!(!valid_scene(bad), "{bad}");
        }
    }
}
