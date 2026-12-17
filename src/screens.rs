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
    let (mut ddc, mut plain) = (Vec::new(), Vec::new());
    {
        let _b = brightness_lock();
        let before = read_owed();
        let mut owed = Vec::new();
        for m in &monitors {
            let levels = display::brightness(m);
            for (i, v) in levels.iter().enumerate() {
                if let Some((min, cur, _)) = v {
                    let prev = before.iter().find(|o| o.device == m.device && o.index == i);
                    owed.push(Owed { device: m.device.clone(), index: i, normal: normal_level(prev, *cur), dimmed: Some(*min) });
                }
            }
            if levels.iter().any(Option::is_some) {
                let lowest: Vec<Option<u32>> = levels.iter().map(|v| v.map(|(min, _, _)| min)).collect();
                if !display::set_brightness(m, &lowest) {
                    crate::warning!("{} didn't take the lower brightness", m.device);
                }
                ddc.push(m.clone());
            } else {
                plain.push(m.clone());
            }
        }
        // Still owed to a monitor that didn't answer just now: keep it.
        let unanswered: Vec<Owed> =
            before.into_iter().filter(|b| !owed.iter().any(|o| o.device == b.device && o.index == b.index)).collect();
        owed.extend(unanswered);
        write_owed(&owed);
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
    {
        let _b = brightness_lock();
        if crate::win::displays_on_for().is_some_and(|d| d >= WAKE_SETTLE) {
            pay_back();
        } else {
            // Woken by someone while the screens were asleep: a monitor still waking up says
            // yes to a brightness and then ignores it. They get it once they're on.
            crate::info!("the screens are still waking; their brightness goes back once they're on");
        }
    }
    let mut a = active();
    if matches!(&*a, Active::Dim { stop: s, .. } if Arc::ptr_eq(s, &stop)) {
        *a = Active::Normal;
    }
}

/// How long the displays must have been on before a monitor is trusted to take a brightness.
pub const WAKE_SETTLE: Duration = Duration::from_secs(3);
/// Tries at putting the brightness back, a second apart; the try after a set checks it.
const PAY_BACK_TRIES: u32 = 6;

/// Held while reading, lowering or putting back brightness, so a dim never reads a level
/// that a put-back is busy changing.
static BRIGHTNESS: Mutex<()> = Mutex::new(());

fn brightness_lock() -> std::sync::MutexGuard<'static, ()> {
    BRIGHTNESS.lock().unwrap_or_else(|e| e.into_inner())
}

/// One physical monitor's brightness, owed back after a dim. It stays in brightness.txt
/// until the monitor reads back `normal`, so neither a restart nor a monitor that ignored
/// the first try loses it.
#[derive(Debug, PartialEq, Clone)]
struct Owed {
    device: String,
    index: usize,
    normal: u32,
    /// The level the dim set; None in files from before 2.4.3.
    dimmed: Option<u32>,
}

#[derive(Debug, PartialEq)]
enum Step {
    Done,
    Set(u32),
    /// Changed by hand since the dim: leave it.
    Forget,
    /// Didn't answer (asleep, busy): try again later.
    Wait,
}

fn step(o: &Owed, now: Option<u32>) -> Step {
    match now {
        None => Step::Wait,
        Some(v) if v == o.normal => Step::Done,
        Some(v) if o.dimmed.is_none_or(|d| d == v) => Step::Set(o.normal),
        Some(_) => Step::Forget,
    }
}

/// The level to call normal when dimming: one still owed, if the monitor is still at the
/// level that dim left it at; otherwise what it reads now.
fn normal_level(owed: Option<&Owed>, now: u32) -> u32 {
    match owed {
        Some(o) if o.dimmed.is_none_or(|d| d == now) => o.normal,
        _ => now,
    }
}

/// "\\.\DISPLAY2<TAB>0<TAB>80<TAB>0": device, physical monitor, normal level, dimmed level.
fn owed_lines(list: &[Owed]) -> String {
    list.iter()
        .map(|o| match o.dimmed {
            Some(d) => format!("{}\t{}\t{}\t{d}\n", o.device, o.index, o.normal),
            None => format!("{}\t{}\t{}\n", o.device, o.index, o.normal),
        })
        .collect()
}

fn parse_owed(text: &str) -> Vec<Owed> {
    text.lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            let (device, index, normal) = (p.next()?.to_string(), p.next()?.parse().ok()?, p.next()?.parse().ok()?);
            let dimmed = match p.next() {
                Some(d) => Some(d.parse().ok()?),
                None => None,
            };
            Some(Owed { device, index, normal, dimmed })
        })
        .collect()
}

fn read_owed() -> Vec<Owed> {
    fs::read_to_string(saved_path()).map(|t| parse_owed(&t)).unwrap_or_default()
}

fn write_owed(list: &[Owed]) {
    if list.is_empty() {
        let _ = fs::remove_file(saved_path());
    } else {
        let _ = fs::write(saved_path(), owed_lines(list));
    }
}

/// Put back the brightness brightness.txt says is owed, checking each monitor takes it.
/// Call with the brightness lock held.
fn pay_back() {
    let mut left = read_owed();
    for attempt in 0..PAY_BACK_TRIES {
        if left.is_empty() {
            break;
        }
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        // Looked up each time: a monitor that was asleep or unplugged has a new handle.
        let monitors = display::monitors();
        let mut still = Vec::new();
        for o in left {
            let Some(m) = monitors.iter().find(|m| m.device == o.device) else {
                still.push(o);
                continue;
            };
            let levels = display::brightness(m);
            match step(&o, levels.get(o.index).copied().flatten().map(|(_, cur, _)| cur)) {
                Step::Done => crate::info!("{} is back at brightness {}", o.device, o.normal),
                Step::Forget => crate::info!("{} was set by hand since the dim; leaving it", o.device),
                Step::Wait => still.push(o),
                Step::Set(v) => {
                    let mut values = vec![None; levels.len()];
                    values[o.index] = Some(v);
                    display::set_brightness(m, &values);
                    still.push(o); // checked on the next try
                }
            }
        }
        left = still;
    }
    for o in &left {
        crate::warning!("{} hasn't taken its brightness back yet; Nightfall tries again when the screens next come on", o.device);
    }
    write_owed(&left);
}

/// The displays came on a moment ago: pay back brightness a dim still owes, unless a dim is on.
pub fn displays_woke() {
    if crate::cfg().dry_run {
        return;
    }
    display::per_monitor_dpi();
    let _b = brightness_lock();
    if matches!(*active(), Active::Dim { .. }) || read_owed().is_empty() {
        return;
    }
    pay_back();
}

/// At startup: if Nightfall stopped while the screens were dimmed, put the brightness back.
pub fn restore_saved_brightness() {
    display::per_monitor_dpi();
    let _b = brightness_lock();
    if !read_owed().is_empty() {
        crate::info!("putting back brightness from before a restart");
        pay_back();
    }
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

    fn owed(device: &str, index: usize, normal: u32, dimmed: Option<u32>) -> Owed {
        Owed { device: device.into(), index, normal, dimmed }
    }

    #[test]
    fn owed_brightness_survives_a_round_trip() {
        let list = [owed(r"\\.\DISPLAY1", 1, 35, Some(0)), owed(r"\\.\DISPLAY2", 0, 80, Some(10))];
        let text = owed_lines(&list);
        assert_eq!(text, "\\\\.\\DISPLAY1\t1\t35\t0\n\\\\.\\DISPLAY2\t0\t80\t10\n");
        assert_eq!(parse_owed(&text), list);
        // Files from before 2.4.3 have no dimmed level.
        assert_eq!(parse_owed("\\\\.\\DISPLAY2\t0\t80\n"), [owed(r"\\.\DISPLAY2", 0, 80, None)]);
        assert!(parse_owed("junk\nx\ty\n").is_empty());
    }

    /// The night of 17 December: the undim was sent while the screens were still asleep and
    /// lost, so the monitor sat at the dim level. Dimming again must not take that for normal.
    #[test]
    fn a_dim_keeps_brightness_that_never_came_back() {
        let still_owed = owed(r"\\.\DISPLAY2", 0, 80, Some(0));
        assert_eq!(normal_level(Some(&still_owed), 0), 80);
        // Changed by hand since: what it is now is normal.
        assert_eq!(normal_level(Some(&still_owed), 55), 55);
        assert_eq!(normal_level(None, 40), 40);
    }

    #[test]
    fn brightness_goes_back_only_to_a_monitor_still_dimmed() {
        let o = owed(r"\\.\DISPLAY2", 0, 80, Some(0));
        assert_eq!(step(&o, None), Step::Wait, "asleep or not answering: try again later");
        assert_eq!(step(&o, Some(0)), Step::Set(80));
        assert_eq!(step(&o, Some(80)), Step::Done);
        assert_eq!(step(&o, Some(55)), Step::Forget, "someone set it by hand");
        let old_file = owed(r"\\.\DISPLAY2", 0, 80, None);
        assert_eq!(step(&old_file, Some(55)), Step::Set(80));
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
