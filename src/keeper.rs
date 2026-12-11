//! Keeps Nightfall running. The sign-in task starts `nightfall.exe --serve`, which only
//! watches: it runs the server as a second copy of itself (`--worker <pid>`) and starts it
//! again if it crashes, since Task Scheduler's "restart on failure" only covers a task that
//! fails to start. The server exits when the watcher goes, so stopping the task (the manage
//! window, an update, removing Nightfall) still stops everything.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

/// The server's exit code for "don't start me again": a problem a restart can't fix (the
/// port taken by another program, a bad port number), already explained in the log.
pub const GIVE_UP: i32 = 64;

/// A run this long counts as having worked, so the next crash restarts quickly again.
const HEALTHY: Duration = Duration::from_secs(120);

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn WaitForSingleObject(handle: isize, ms: u32) -> u32;
}

const SYNCHRONIZE: u32 = 0x0010_0000;
const INFINITE: u32 = 0xFFFF_FFFF;

/// Run the server and keep it running. Returns the exit code to leave with.
pub fn run(args: &[String]) -> i32 {
    let Ok(exe) = std::env::current_exe() else {
        crate::error!("couldn't find nightfall.exe to start the server");
        return 1;
    };
    let me = std::process::id().to_string();
    let mut quick_crashes = 0;
    loop {
        let started = Instant::now();
        let since = SystemTime::now();
        let status = Command::new(&exe).args(args).arg("--worker").arg(&me).status();
        let code = match status {
            Ok(s) => s.code().unwrap_or(1),
            Err(e) => {
                crate::error!("couldn't start the server: {e}");
                return 1;
            }
        };
        let Some((wait, streak)) = next_start(code, started.elapsed(), quick_crashes) else {
            return code;
        };
        quick_crashes = streak;
        crate::error!("Nightfall stopped unexpectedly ({}); starting it again in {}s", describe(code), wait.as_secs());
        if let Some(dump) = crash_dump_since(since) {
            crate::info!("Windows saved a crash report: {}", dump.display());
        }
        std::thread::sleep(wait);
    }
}

/// When the server exited with `code` after running for `ran`, following `streak` quick
/// crashes in a row: how long to wait before starting it again and the new streak, or None
/// to stop (it was stopped on purpose, or gave up).
fn next_start(code: i32, ran: Duration, streak: u32) -> Option<(Duration, u32)> {
    if code == 0 || code == GIVE_UP {
        return None;
    }
    let streak = if ran >= HEALTHY { 0 } else { streak + 1 };
    let wait = match streak {
        0 | 1 => 1,
        2 => 5,
        3 => 15,
        _ => 60,
    };
    Some((Duration::from_secs(wait), streak))
}

/// "access violation 0xC0000005", or "exit code 3".
fn describe(code: i32) -> String {
    let status = code as u32;
    if !(0xC000_0000..0xD000_0000).contains(&status) {
        return format!("exit code {code}");
    }
    let name = match status {
        0xC000_0005 => "access violation",
        0xC000_00FD => "stack overflow",
        0xC000_0374 => "heap corruption",
        0xC000_0409 => "stack buffer overrun",
        0xC000_001D => "illegal instruction",
        0xC000_0094 => "division by zero",
        _ => "crash",
    };
    format!("{name} 0x{status:08X}")
}

/// The crash dump Windows Error Reporting wrote for nightfall.exe after `since`, if any.
/// (The installer turns these on for nightfall.exe; they land in %LOCALAPPDATA%\CrashDumps.)
fn crash_dump_since(since: SystemTime) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("CrashDumps");
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().starts_with("nightfall.exe"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(at, _)| *at >= since)
        .max_by_key(|(at, _)| *at)
        .map(|(_, path)| path)
}

/// In the server: exit as soon as the watcher with this process id does.
pub fn exit_with(watcher: u32) {
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, watcher) };
    if handle == 0 {
        crate::warning!("the watcher (process {watcher}) is gone; stopping");
        std::process::exit(0);
    }
    let watching = std::thread::Builder::new().name("watcher".into()).spawn(move || {
        unsafe { WaitForSingleObject(handle, INFINITE) };
        std::process::exit(0);
    });
    if let Err(e) = watching {
        crate::warning!("couldn't watch the watcher: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn stops_when_stopped_on_purpose() {
        assert_eq!(next_start(0, SECOND, 0), None);
        assert_eq!(next_start(GIVE_UP, SECOND, 0), None);
    }

    #[test]
    fn restarts_after_a_crash_or_a_kill() {
        let access_violation = 0xC000_0005u32 as i32;
        assert_eq!(next_start(access_violation, HEALTHY * 100, 0), Some((SECOND, 0)));
        assert_eq!(next_start(1, HEALTHY * 100, 0), Some((SECOND, 0))); // Task Manager's End task
        assert_eq!(next_start(101, HEALTHY * 100, 0), Some((SECOND, 0))); // a panic on the main thread
    }

    #[test]
    fn waits_longer_when_it_keeps_crashing_and_forgets_after_a_good_run() {
        let quick = SECOND;
        let waits: Vec<u64> = (0..6)
            .scan(0, |streak, _| {
                let (wait, s) = next_start(-1, quick, *streak).unwrap();
                *streak = s;
                Some(wait.as_secs())
            })
            .collect();
        assert_eq!(waits, [1, 5, 15, 60, 60, 60]);
        assert_eq!(next_start(-1, HEALTHY, 9), Some((SECOND, 0)));
    }

    #[test]
    fn names_crashes() {
        assert_eq!(describe(0xC000_0005u32 as i32), "access violation 0xC0000005");
        assert_eq!(describe(0xC000_0374u32 as i32), "heap corruption 0xC0000374");
        assert_eq!(describe(0xC000_0135u32 as i32), "crash 0xC0000135");
        assert_eq!(describe(3), "exit code 3");
        assert_eq!(describe(-1), "exit code -1"); // killed with TerminateProcess(-1)
    }
}
