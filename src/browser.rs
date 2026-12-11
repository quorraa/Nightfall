//! Things done to a browser window from the phone, with the helper extension's help: YouTube
//! full screen (a real "f" key press, which the page needs), and moving the window to another
//! monitor.

use std::time::Duration;

use crate::display;
use crate::ext;
use crate::json::Value;

const ANSWER: Duration = Duration::from_secs(6);
const VK_F: u16 = 0x46;

/// Activate the tab and find its browser window: (browser name, window handle).
fn tab_window(want: Option<&str>, tab: i64) -> Result<(String, isize), String> {
    let browser = ext::browser_name(want).ok_or("No browser helper is connected.")?;
    let data = ext::command(want, "focus", &format!("\"tab\": {tab}"), ANSWER)?;
    let title = match data.get("title") {
        Some(Value::Str(t)) => t.clone(),
        _ => String::new(),
    };
    let title = title.trim();
    if title.is_empty() {
        return Err(format!("{browser} didn't say which window the tab is in."));
    }
    display::per_monitor_dpi();
    // Give the browser a moment to retitle its window after switching tabs. Only the window
    // showing this tab will do: another window of the same browser is the wrong one to move.
    for _ in 0..8 {
        let windows = display::windows();
        if let Some(w) = display::find_browser_window(&windows, &browser, title).filter(|w| w.title.starts_with(title)) {
            return Ok((browser, w.hwnd));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(format!("Couldn't find the {browser} window showing that tab."))
}

/// YouTube full screen on (a key press into the page) or off (the page leaves it itself).
pub fn fullscreen(want: Option<&str>, tab: i64, on: bool) -> Result<String, String> {
    if !on {
        ext::command(want, "exit_fullscreen", &format!("\"tab\": {tab}"), ANSWER)?;
        return Ok("Left full screen.".into());
    }
    if crate::cfg().dry_run {
        let browser = ext::browser_name(want).ok_or("No browser helper is connected.")?;
        crate::info!("dry run: would show tab {tab} of {browser} full screen");
        return Ok("Test mode: nothing changed.".into());
    }
    let (browser, hwnd) = tab_window(want, tab)?;
    display::bring_to_front(hwnd);
    std::thread::sleep(Duration::from_millis(300));
    // The key goes to whatever window is in front, so press it only into the browser.
    if !display::is_foreground(hwnd) {
        crate::warning!("{browser} didn't come to the front; not pressing F");
        return Err(format!("Windows wouldn't bring {browser} to the front. Click it once on the PC, then try again."));
    }
    display::press_key(VK_F);
    std::thread::sleep(Duration::from_millis(900));
    let state = ext::command(want, "fullscreen_state", &format!("\"tab\": {tab}"), ANSWER)?;
    if state.get("fullscreen") == Some(&Value::Bool(true)) {
        crate::info!("{browser}: YouTube full screen");
        Ok("Full screen.".into())
    } else {
        Err("The video didn't go full screen. Is the YouTube player on screen?".into())
    }
}

/// Move the tab's browser window to monitor `n` (as /api/status lists them), maximized there
/// if asked, else as it was.
pub fn move_to(want: Option<&str>, tab: i64, n: usize, maximize: Option<bool>) -> Result<String, String> {
    display::per_monitor_dpi();
    let monitors = display::monitors();
    let target = monitors.get(n).ok_or("That screen isn't connected.")?;
    if crate::cfg().dry_run {
        let browser = ext::browser_name(want).ok_or("No browser helper is connected.")?;
        crate::info!("dry run: would move tab {tab} of {browser} to screen {} (maximize: {maximize:?})", n + 1);
        return Ok("Test mode: nothing changed.".into());
    }
    let (browser, hwnd) = tab_window(want, tab)?;
    let maximize = maximize.unwrap_or_else(|| display::is_maximized(hwnd));
    if display::monitor_of(hwnd, &monitors) == Some(n) && maximize == display::is_maximized(hwnd) {
        return Ok(format!("{browser} is already there."));
    }
    display::move_window(hwnd, target, maximize);
    crate::info!("moved {browser} to screen {}", n + 1);
    Ok(format!("Moved {browser} to screen {}.", n + 1))
}
