//! One pending "screens off at" timer plus the last thing that happened.

use std::io;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::json;
use crate::win::{monitors_off, monitors_on};

/// What "putting the screens to bed" means this time.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    Off,
    Dim,
    Scene(String),
}

impl Mode {
    fn perform(&self) -> io::Result<()> {
        match self {
            Mode::Off => {
                crate::screens::restore();
                monitors_off()
            }
            Mode::Dim => {
                wake_if_off();
                crate::screens::dim()
            }
            Mode::Scene(id) => {
                wake_if_off();
                crate::screens::show_scene(id)
            }
        }
    }

    /// `"mode": "scene", "scene": "aurora"`
    fn json(&self) -> String {
        let (mode, scene) = match self {
            Mode::Off => ("off", "null".to_string()),
            Mode::Dim => ("dim", "null".to_string()),
            Mode::Scene(id) => ("scene", json::string(id)),
        };
        format!("\"mode\": \"{mode}\", \"scene\": {scene}")
    }
}

/// Dimming or a scene needs the monitors on, and the guard that keeps them off stood down.
fn wake_if_off() {
    if crate::win::GUARD.is_armed() {
        monitors_on();
    }
}

struct State {
    timer: u64, // bumped to cancel whichever timer thread is waiting
    fire_at: Option<f64>,
    total: f64,
    mode: Mode,
    last: Option<(&'static str, f64)>,
    last_mode: Mode,
}

pub struct Bedtime {
    state: Mutex<State>,
    changed: Condvar,
}

pub static BEDTIME: Bedtime = Bedtime {
    state: Mutex::new(State { timer: 0, fire_at: None, total: 0.0, mode: Mode::Off, last: None, last_mode: Mode::Off }),
    changed: Condvar::new(),
};

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

impl State {
    fn record(&mut self, action: &'static str) {
        self.last = Some((action, now()));
    }

    /// Stop the pending timer, if any. True if there was one.
    fn stop(&mut self, changed: &Condvar) -> bool {
        self.timer += 1;
        changed.notify_all();
        self.fire_at.take().is_some()
    }
}

impl Bedtime {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Put the screens to bed (off, dimmed or showing a scene) now (delay 0) or after
    /// `delay` seconds.
    pub fn dim(&'static self, delay: f64, mode: Mode) -> io::Result<()> {
        {
            let mut s = self.lock();
            s.stop(&self.changed);
            if delay > 0.0 {
                s.total = delay;
                s.fire_at = Some(now() + delay);
                s.mode = mode.clone();
                let timer = s.timer;
                let deadline = Instant::now() + Duration::from_secs_f64(delay);
                std::thread::spawn(move || self.wait_and_fire(timer, deadline));
                s.record("scheduled");
                crate::info!("screens {mode:?} in {delay:.0}s");
                return Ok(());
            }
            s.record("dim");
            s.last_mode = mode.clone();
        }
        mode.perform()
    }

    fn wait_and_fire(&'static self, timer: u64, deadline: Instant) {
        let mut s = self.lock();
        loop {
            if s.timer != timer {
                return; // cancelled or replaced
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            s = self.changed.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        s.fire_at = None;
        s.record("dim");
        s.last_mode = s.mode.clone();
        let mode = s.mode.clone();
        drop(s);
        if let Err(e) = mode.perform() {
            crate::error!("timer could not put the screens to bed ({mode:?}): {e}");
        }
    }

    /// When the pending timer turns the screens off, if one is pending.
    pub fn pending_at(&self) -> Option<f64> {
        self.lock().fire_at
    }

    pub fn cancel(&self) {
        let mut s = self.lock();
        if s.stop(&self.changed) {
            crate::info!("timer cancelled");
        }
        s.record("cancelled");
    }

    pub fn wake(&self) {
        self.lock().record("wake");
        crate::screens::restore();
        monitors_on();
    }

    /// A scene page saw someone at the PC: the scene ends, the screens stay on.
    pub fn scene_ended(&self) {
        self.lock().record("wake");
        crate::screens::restore();
    }

    /// The JSON the page polls: {host, now, pending, last, dry_run}.
    pub fn status(&self) -> String {
        let s = self.lock();
        let t = now();
        let pending = match s.fire_at {
            Some(at) => format!(
                "{{\"fire_at\": {}, \"total\": {}, \"remaining\": {}, {}}}",
                json::number(at),
                json::number(s.total),
                json::number((at - t).max(0.0)),
                s.mode.json()
            ),
            None => "null".into(),
        };
        let last = match s.last {
            Some((action, at)) => {
                format!("{{\"action\": {}, \"at\": {}, {}}}", json::string(action), json::number(at), s.last_mode.json())
            }
            None => "null".into(),
        };
        let cfg = crate::cfg();
        format!(
            "{{\"host\": {}, \"now\": {}, \"pending\": {pending}, \"last\": {last}, \"dry_run\": {}}}",
            json::string(&cfg.host),
            json::number(t),
            cfg.dry_run
        )
    }
}
