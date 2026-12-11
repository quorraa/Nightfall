//! What's playing, the volume, and the sound timer: fade the volume out over RAMP seconds,
//! pause, then put the volume back. One thread ("sound") owns the Windows objects; the rest
//! of Nightfall talks to it with `call`.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::time::Duration;

use crate::audio::{Audio, Media, WinAudio};
use crate::json;

#[derive(Debug, PartialEq)]
pub enum Cmd {
    Status,
    Media(Media),
    Volume(u8),
    Mute(bool),
    /// Start a separate countdown: fade in this many seconds.
    FadeIn(f64),
    FadeCancel,
    /// Set the "with the screens" toggle; the screens timer's end time if one is pending.
    WithScreens(bool, Option<f64>),
    /// The screens go off at this time (now, or when their timer ends).
    ScreensAt(f64),
    ScreensCancelled,
}

/// Seconds from full volume to silence.
pub const RAMP: f64 = 30.0;
/// How often the volume steps down while fading.
const STEP: f64 = 0.25;
/// The longest the sound thread sleeps with nothing to do.
const IDLE: f64 = 60.0;

/// A fade waiting to start.
struct Fade {
    at: f64,
    with_screens: bool,
}

/// A fade in progress.
struct Ramp {
    start: f64,
    from: f32,
    with_screens: bool,
}

pub struct Sound<A: Audio> {
    audio: A,
    with_screens: bool,
    fade: Option<Fade>,
    ramp: Option<Ramp>,
    last: Option<(&'static str, f64)>,
}

impl<A: Audio> Sound<A> {
    pub fn new(audio: A) -> Self {
        Sound { audio, with_screens: true, fade: None, ramp: None, last: None }
    }

    /// Carry out a command; returns the `sound` status JSON.
    pub fn handle(&mut self, cmd: Cmd, now: f64) -> String {
        self.tick(now);
        match cmd {
            Cmd::Status => {}
            Cmd::Media(m) => {
                self.interrupt();
                if !self.audio.media(m) {
                    crate::info!("the media app didn't take {m:?}");
                }
            }
            Cmd::Volume(v) => {
                self.interrupt();
                self.audio.set_level(f32::from(v.min(100)) / 100.0);
                // Like the Windows slider: turning it up unmutes.
                if v > 0 && self.audio.level().is_some_and(|(_, muted)| muted) {
                    self.audio.set_mute(false);
                }
            }
            Cmd::Mute(m) => {
                self.interrupt();
                self.audio.set_mute(m);
            }
            Cmd::FadeIn(delay) => {
                self.schedule(now + delay.max(0.0), false);
                crate::info!("sound fades in {delay:.0}s");
            }
            Cmd::FadeCancel => {
                if self.fade.take().is_some() | self.interrupt() {
                    self.last = Some(("cancelled", now));
                    crate::info!("sound timer cancelled");
                }
            }
            Cmd::WithScreens(on, screens_at) => {
                self.with_screens = on;
                if on {
                    // Attach to a pending screens timer; a separate countdown has no place now.
                    self.fade = screens_at.map(|at| Fade { at, with_screens: true });
                } else if self.fade.as_ref().is_some_and(|f| f.with_screens) {
                    self.fade = None;
                }
            }
            Cmd::ScreensAt(at) => {
                if self.with_screens {
                    self.schedule(at, true);
                }
            }
            Cmd::ScreensCancelled => {
                if self.fade.as_ref().is_some_and(|f| f.with_screens) {
                    self.fade = None;
                }
            }
        }
        self.tick(now);
        self.status(now)
    }

    fn schedule(&mut self, at: f64, with_screens: bool) {
        self.interrupt(); // only one fade at a time
        self.fade = Some(Fade { at, with_screens });
    }

    /// Stop a fade in progress and put the volume back. True if there was one.
    fn interrupt(&mut self) -> bool {
        let Some(r) = self.ramp.take() else { return false };
        self.audio.set_level(r.from);
        crate::info!("sound fade stopped; volume back to {:.0}", r.from * 100.0);
        true
    }

    /// Start, step or finish the fade, as the time says.
    pub fn tick(&mut self, now: f64) {
        if let Some(r) = &self.ramp {
            let t = (now - r.start) / RAMP;
            if t < 1.0 {
                self.audio.set_level(r.from * (1.0 - t.max(0.0) as f32));
                return;
            }
            let from = r.from;
            self.ramp = None;
            let result = if self.audio.media(Media::Pause) {
                "paused"
            } else {
                self.audio.set_mute(true);
                "muted"
            };
            self.audio.set_level(from);
            self.last = Some((result, now));
            crate::info!("sound faded out and {result}; volume back to {:.0}", from * 100.0);
            return;
        }
        if !self.fade.as_ref().is_some_and(|f| f.at <= now) {
            return;
        }
        let Some(fade) = self.fade.take() else { return };
        let playing = self.audio.session().is_some_and(|s| s.playing);
        match self.audio.level() {
            Some((from, _)) if playing => {
                self.ramp = Some(Ramp { start: now, from, with_screens: fade.with_screens });
                crate::info!("sound fading out");
            }
            _ => {
                self.last = Some(("nothing_playing", now));
                crate::info!("sound timer: nothing was playing");
            }
        }
    }

    /// Seconds until `tick` has something to do.
    pub fn next_wake(&self, now: f64) -> f64 {
        if self.ramp.is_some() {
            return STEP;
        }
        self.fade.as_ref().map_or(IDLE, |f| (f.at - now).clamp(0.0, IDLE))
    }

    fn status(&mut self, now: f64) -> String {
        let level = self.audio.level();
        let session = match self.audio.session() {
            Some(s) => format!(
                "{{\"title\": {}, \"artist\": {}, \"app\": {}, \"playing\": {}, \"can_next\": {}, \"can_previous\": {}}}",
                json::string(&s.title),
                json::string(&s.artist),
                json::string(&s.app),
                s.playing,
                s.can_next,
                s.can_previous
            ),
            None => "null".into(),
        };
        let fade = match (&self.ramp, &self.fade) {
            (Some(r), _) => format!(
                "{{\"at\": {}, \"remaining\": 0, \"with_screens\": {}, \"fading\": true}}",
                json::number(r.start),
                r.with_screens
            ),
            (None, Some(f)) => format!(
                "{{\"at\": {}, \"remaining\": {}, \"with_screens\": {}, \"fading\": false}}",
                json::number(f.at),
                json::number((f.at - now).max(0.0)),
                f.with_screens
            ),
            (None, None) => "null".into(),
        };
        let last = match self.last {
            Some((result, at)) => format!("{{\"result\": {}, \"at\": {}}}", json::string(result), json::number(at)),
            None => "null".into(),
        };
        let (volume, muted) = level.unwrap_or((0.0, false));
        format!(
            "{{\"available\": {}, \"volume\": {}, \"muted\": {muted}, \"session\": {session}, \"with_screens\": {}, \"fade\": {fade}, \"last\": {last}}}",
            level.is_some(),
            (volume * 100.0).round(),
            self.with_screens
        )
    }
}

// --- The sound thread ----------------------------------------------------------------

type Request = (Cmd, Sender<String>);

const UNAVAILABLE: &str = "{\"available\": false, \"volume\": 0, \"muted\": false, \"session\": null, \
                           \"with_screens\": true, \"fade\": null, \"last\": null}";

static THREAD: OnceLock<Sender<Request>> = OnceLock::new();

/// Send a command to the sound thread (starting it the first time) and return the `sound`
/// status JSON it answers with.
pub fn call(cmd: Cmd) -> String {
    let tx = THREAD.get_or_init(start);
    let (reply, answer) = mpsc::channel();
    if tx.send((cmd, reply)).is_err() {
        return UNAVAILABLE.into();
    }
    answer.recv_timeout(Duration::from_secs(8)).unwrap_or_else(|_| UNAVAILABLE.into())
}

fn start() -> Sender<Request> {
    let (tx, rx) = mpsc::channel::<Request>();
    let spawned = std::thread::Builder::new().name("sound".into()).spawn(move || {
        let mut sound = Sound::new(WinAudio::new());
        loop {
            let wait = Duration::from_secs_f64(sound.next_wake(crate::bedtime::now()));
            let request = rx.recv_timeout(wait);
            // A bug must not take the sound thread (and every later command) down with it.
            let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match request {
                Ok((cmd, reply)) => {
                    let _ = reply.send(sound.handle(cmd, crate::bedtime::now()));
                    true
                }
                Err(RecvTimeoutError::Timeout) => {
                    sound.tick(crate::bedtime::now());
                    true
                }
                Err(RecvTimeoutError::Disconnected) => false,
            }));
            if matches!(step, Ok(false)) {
                return;
            }
        }
    });
    if let Err(e) = spawned {
        crate::error!("could not start the sound thread: {e}");
    }
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Session;
    use crate::json::{self, Value};

    #[derive(Default)]
    struct Fake {
        level: f32,
        muted: bool,
        playing: Option<bool>, // None: no session
        pause_refused: bool,
        log: Vec<String>,
    }

    impl Audio for Fake {
        fn level(&mut self) -> Option<(f32, bool)> {
            Some((self.level, self.muted))
        }
        fn set_level(&mut self, v: f32) -> bool {
            self.level = v;
            self.log.push(format!("level {:.2}", v));
            true
        }
        fn set_mute(&mut self, m: bool) -> bool {
            self.muted = m;
            self.log.push(format!("mute {m}"));
            true
        }
        fn session(&mut self) -> Option<Session> {
            self.playing.map(|playing| Session {
                title: "Rain".into(),
                artist: String::new(),
                app: "Chrome".into(),
                playing,
                can_next: true,
                can_previous: false,
            })
        }
        fn media(&mut self, m: Media) -> bool {
            if m == Media::Pause && self.pause_refused {
                return false;
            }
            if m == Media::Pause {
                self.playing = Some(false);
            }
            self.log.push(format!("{m:?}"));
            true
        }
    }

    fn playing(level: f32) -> Sound<Fake> {
        Sound::new(Fake { level, playing: Some(true), ..Default::default() })
    }

    fn status(s: &mut Sound<Fake>, now: f64) -> Value {
        json::parse(&s.handle(Cmd::Status, now)).expect("status is JSON")
    }

    fn last(s: &mut Sound<Fake>, now: f64) -> Option<String> {
        match status(s, now).get("last")?.get("result")? {
            Value::Str(r) => Some(r.clone()),
            _ => None,
        }
    }

    #[test]
    fn fade_ramps_pauses_and_restores() {
        let mut s = playing(0.6);
        s.handle(Cmd::FadeIn(10.0), 0.0);
        s.tick(9.0);
        assert_eq!(s.audio.level, 0.6, "nothing before the start");
        s.tick(10.0);
        s.tick(25.0);
        assert!((s.audio.level - 0.3).abs() < 0.01, "halfway: {}", s.audio.level);
        s.tick(40.0);
        assert_eq!(s.audio.playing, Some(false), "paused");
        assert_eq!(s.audio.level, 0.6, "level put back");
        assert!(!s.audio.muted);
        assert_eq!(last(&mut s, 41.0).as_deref(), Some("paused"));
        assert!(matches!(status(&mut s, 41.0).get("fade"), Some(Value::Null)));
    }

    #[test]
    fn pause_refused_means_mute() {
        let mut s = playing(0.6);
        s.audio.pause_refused = true;
        s.handle(Cmd::FadeIn(0.0), 0.0);
        s.tick(31.0);
        assert!(s.audio.muted);
        assert_eq!(s.audio.level, 0.6);
        assert_eq!(last(&mut s, 32.0).as_deref(), Some("muted"));
    }

    #[test]
    fn nothing_playing_changes_nothing() {
        let mut s = Sound::new(Fake { level: 0.6, playing: Some(false), ..Default::default() });
        s.handle(Cmd::FadeIn(5.0), 0.0);
        s.tick(5.0);
        s.tick(40.0);
        assert!(s.audio.log.is_empty(), "{:?}", s.audio.log);
        assert_eq!(last(&mut s, 41.0).as_deref(), Some("nothing_playing"));
    }

    #[test]
    fn command_during_ramp_restores_first() {
        let mut s = playing(0.6);
        s.handle(Cmd::FadeIn(0.0), 0.0);
        s.tick(15.0);
        s.audio.log.clear();
        s.handle(Cmd::Volume(20), 15.5);
        assert!(s.audio.log.ends_with(&["level 0.60".to_string(), "level 0.20".to_string()]), "{:?}", s.audio.log);
        s.tick(40.0);
        assert_eq!(s.audio.level, 0.2, "ramp gone");
        assert_eq!(s.audio.playing, Some(true));
    }

    #[test]
    fn toggle_attaches_and_detaches() {
        let mut s = playing(0.6);
        s.handle(Cmd::WithScreens(false, None), 0.0);
        s.handle(Cmd::FadeIn(600.0), 0.0);
        s.handle(Cmd::WithScreens(true, Some(300.0)), 1.0);
        let st = status(&mut s, 1.0);
        let fade = st.get("fade").unwrap();
        assert_eq!(fade.get("at"), Some(&Value::Num(300.0)));
        assert_eq!(fade.get("with_screens"), Some(&Value::Bool(true)));
        assert_eq!(st.get("with_screens"), Some(&Value::Bool(true)));
        s.handle(Cmd::WithScreens(false, Some(300.0)), 2.0);
        assert!(matches!(status(&mut s, 2.0).get("fade"), Some(Value::Null)));
    }

    #[test]
    fn screens_follow_the_toggle() {
        let mut s = playing(0.6);
        s.handle(Cmd::ScreensAt(100.0), 0.0);
        assert!(!matches!(status(&mut s, 0.0).get("fade"), Some(Value::Null)), "on by default");
        s.handle(Cmd::ScreensCancelled, 1.0);
        assert!(matches!(status(&mut s, 1.0).get("fade"), Some(Value::Null)));

        s.handle(Cmd::WithScreens(false, None), 2.0);
        s.handle(Cmd::FadeIn(60.0), 2.0);
        s.handle(Cmd::ScreensCancelled, 3.0);
        assert!(!matches!(status(&mut s, 3.0).get("fade"), Some(Value::Null)), "separate countdown kept");
        s.handle(Cmd::ScreensAt(100.0), 4.0);
        let st = status(&mut s, 4.0);
        assert_eq!(st.get("fade").and_then(|f| f.get("at")), Some(&Value::Num(62.0)), "toggle off: screens don't touch it");
    }

    #[test]
    fn screens_now_start_fading_at_once() {
        let mut s = playing(0.6);
        s.handle(Cmd::ScreensAt(10.0), 10.0);
        s.tick(25.0);
        assert!((s.audio.level - 0.3).abs() < 0.01);
    }

    #[test]
    fn status_json_shape() {
        let mut s = playing(0.64);
        let st = status(&mut s, 0.0);
        assert_eq!(st.get("available"), Some(&Value::Bool(true)));
        assert_eq!(st.get("volume"), Some(&Value::Num(64.0)));
        assert_eq!(st.get("muted"), Some(&Value::Bool(false)));
        assert_eq!(st.get("with_screens"), Some(&Value::Bool(true)));
        assert_eq!(st.get("fade"), Some(&Value::Null));
        assert_eq!(st.get("last"), Some(&Value::Null));
        let session = st.get("session").unwrap();
        assert_eq!(session.get("title"), Some(&Value::Str("Rain".into())));
        assert_eq!(session.get("app"), Some(&Value::Str("Chrome".into())));
        assert_eq!(session.get("playing"), Some(&Value::Bool(true)));
        assert_eq!(session.get("can_next"), Some(&Value::Bool(true)));
        assert_eq!(session.get("can_previous"), Some(&Value::Bool(false)));
    }

    #[test]
    fn wakes_often_only_while_fading() {
        let mut s = playing(0.6);
        assert!(s.next_wake(0.0) >= 30.0);
        s.handle(Cmd::FadeIn(20.0), 0.0);
        assert_eq!(s.next_wake(5.0), 15.0);
        s.tick(20.0);
        assert!(s.next_wake(20.0) <= 0.5);
    }
}
