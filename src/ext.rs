//! The browser helper extensions (extension/): each tells Nightfall what's playing in its
//! browser and long-polls for commands from the phone (search YouTube, play, pause, focus a
//! tab). Several browsers can be connected at once; the phone picks one, or Nightfall picks
//! the one that is playing.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::json::{self, Value};

/// A browser not heard from for this long is gone.
const STALE: Duration = Duration::from_secs(45);
/// How long a poll waits for a command.
const POLL: Duration = Duration::from_secs(20);

struct Ext {
    id: String,
    browser: String,
    media: Vec<Value>,
    seen: Instant,
    queue: Vec<String>,
}

struct Broker {
    exts: Vec<Ext>,
    next: u64,
    results: Vec<(u64, Result<Value, String>)>,
}

static BROKER: Mutex<Broker> = Mutex::new(Broker { exts: Vec::new(), next: 1, results: Vec::new() });
static CHANGED: Condvar = Condvar::new();

fn broker() -> std::sync::MutexGuard<'static, Broker> {
    BROKER.lock().unwrap_or_else(|e| e.into_inner())
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

fn num_of(v: &Value, key: &str) -> Option<f64> {
    match v.get(key) {
        Some(Value::Num(n)) => Some(*n),
        _ => None,
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl Broker {
    fn forget_stale(&mut self) {
        self.exts.retain(|e| e.seen.elapsed() < STALE);
    }

    fn ext(&mut self, id: &str) -> Option<&mut Ext> {
        self.exts.iter_mut().find(|e| e.id == id)
    }

    /// The browser to use: the one asked for (id or name), else one playing YouTube, else
    /// one with YouTube open, else the one heard from last.
    fn pick(&mut self, want: Option<&str>) -> Option<usize> {
        self.forget_stale();
        if let Some(w) = want.filter(|w| !w.is_empty()) {
            return self.exts.iter().position(|e| e.id == w || e.browser.eq_ignore_ascii_case(w));
        }
        let youtube = |e: &Ext, playing: bool| {
            e.media.iter().any(|m| str_of(m, "site").as_deref() == Some("youtube") && (!playing || m.get("playing") == Some(&Value::Bool(true))))
        };
        self.exts
            .iter()
            .position(|e| youtube(e, true))
            .or_else(|| self.exts.iter().position(|e| youtube(e, false)))
            .or_else(|| (0..self.exts.len()).max_by_key(|&i| self.exts[i].seen))
    }
}

// --- From the extensions ------------------------------------------------------------------

/// POST /api/ext/state
pub fn state(data: &Value) -> Result<(), String> {
    let id = str_of(data, "id").filter(|i| valid_id(i)).ok_or("Missing id.")?;
    let browser = str_of(data, "browser").unwrap_or_else(|| "Browser".into()).chars().take(30).collect::<String>();
    let media = match data.get("media") {
        Some(Value::Arr(items)) => items.iter().take(50).map(|m| json::parse(&json::write(m)).unwrap_or(Value::Null)).collect(),
        _ => vec![],
    };
    let mut b = broker();
    match b.ext(&id) {
        Some(e) => {
            e.browser = browser;
            e.media = media;
            e.seen = Instant::now();
        }
        None => {
            crate::info!("{browser} helper connected");
            b.exts.push(Ext { id, browser, media, seen: Instant::now(), queue: vec![] });
        }
    }
    CHANGED.notify_all();
    Ok(())
}

/// POST /api/ext/poll: the commands waiting for this extension, after up to POLL seconds.
pub fn poll(data: &Value) -> Result<String, String> {
    let id = str_of(data, "id").filter(|i| valid_id(i)).ok_or("Missing id.")?;
    let deadline = Instant::now() + POLL;
    let mut b = broker();
    loop {
        if let Some(e) = b.ext(&id) {
            e.seen = Instant::now();
            if !e.queue.is_empty() {
                let cmds = std::mem::take(&mut e.queue);
                return Ok(format!("{{\"commands\": [{}]}}", cmds.join(", ")));
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok("{\"commands\": []}".into());
        }
        b = CHANGED.wait_timeout(b, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// POST /api/ext/result
pub fn result(data: &Value) -> Result<(), String> {
    let Some(cmd) = num_of(data, "cmd") else { return Err("Missing cmd.".into()) };
    let outcome = if data.get("ok") == Some(&Value::Bool(true)) {
        Ok(data.get("data").map_or(Value::Obj(vec![]), |d| json::parse(&json::write(d)).unwrap_or(Value::Null)))
    } else {
        Err(str_of(data, "error").unwrap_or_else(|| "The browser couldn't do that.".into()))
    };
    let mut b = broker();
    b.results.push((cmd as u64, outcome));
    if b.results.len() > 50 {
        let _ = b.results.remove(0); // answers nobody waited for
    }
    CHANGED.notify_all();
    Ok(())
}

// --- From the phone -----------------------------------------------------------------------

/// The connected browsers and what's playing in them, for /api/status.
pub fn status_json() -> String {
    let mut b = broker();
    b.forget_stale();
    let items: Vec<String> = b
        .exts
        .iter()
        .map(|e| {
            format!(
                "{{\"id\": {}, \"browser\": {}, \"media\": [{}]}}",
                json::string(&e.id),
                json::string(&e.browser),
                e.media.iter().map(json::write).collect::<Vec<_>>().join(", ")
            )
        })
        .collect();
    format!("[{}]", items.join(", "))
}

/// The browser name of an extension (by id or name), as `pick` would choose it.
pub fn browser_name(want: Option<&str>) -> Option<String> {
    let mut b = broker();
    let i = b.pick(want)?;
    Some(b.exts[i].browser.clone())
}

/// Send a command (a JSON object's fields after "kind") to a browser and wait for its answer.
pub fn command(want: Option<&str>, kind: &str, fields: &str, wait: Duration) -> Result<Value, String> {
    let mut b = broker();
    let Some(i) = b.pick(want) else {
        return Err("No browser helper is connected. Install the Nightfall helper extension in your browser.".into());
    };
    let n = b.next;
    b.next += 1;
    let extra = if fields.is_empty() { String::new() } else { format!(", {fields}") };
    b.exts[i].queue.push(format!("{{\"cmd\": {n}, \"kind\": {}{extra}}}", json::string(kind)));
    CHANGED.notify_all();
    let deadline = Instant::now() + wait;
    loop {
        if let Some(pos) = b.results.iter().position(|(c, _)| *c == n) {
            return b.results.remove(pos).1;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            // Don't leave it queued to surprise the browser later. (The list may have changed
            // while waiting, so look in every queue, not at index i.)
            let tag = format!("{{\"cmd\": {n},");
            for e in &mut b.exts {
                e.queue.retain(|c| !c.starts_with(&tag));
            }
            return Err("The browser didn't answer in time.".into());
        }
        b = CHANGED.wait_timeout(b, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reset() -> std::sync::MutexGuard<'static, ()> {
        static SERIAL: Mutex<()> = Mutex::new(());
        let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        *broker() = Broker { exts: vec![], next: 1, results: vec![] };
        g
    }

    fn report(id: &str, browser: &str, media: &str) {
        let body = format!(r#"{{"id": "{id}", "browser": "{browser}", "media": {media}}}"#);
        state(&json::parse(&body).unwrap()).unwrap();
    }

    #[test]
    fn the_playing_browser_is_picked() {
        let _g = reset();
        report("a", "Edge", r#"[{"site": "youtube", "playing": false, "tab": 1}]"#);
        report("b", "Chrome", r#"[{"site": "youtube", "playing": true, "tab": 2}]"#);
        report("c", "Firefox", "[]");
        assert_eq!(browser_name(None).as_deref(), Some("Chrome"));
        assert_eq!(browser_name(Some("edge")).as_deref(), Some("Edge"));
        assert_eq!(browser_name(Some("c")).as_deref(), Some("Firefox"));
        assert_eq!(browser_name(Some("Opera")), None);
    }

    #[test]
    fn commands_round_trip() {
        let _g = reset();
        report("a", "Chrome", "[]");
        let ext = std::thread::spawn(|| {
            let got = poll(&json::parse(r#"{"id": "a"}"#).unwrap()).unwrap();
            let v = json::parse(&got).unwrap();
            let Some(Value::Arr(cmds)) = v.get("commands") else { panic!("{got}") };
            assert_eq!(str_of(&cmds[0], "kind").as_deref(), Some("youtube_search"));
            assert_eq!(str_of(&cmds[0], "q").as_deref(), Some("rain"));
            let n = num_of(&cmds[0], "cmd").unwrap();
            result(&json::parse(&format!(r#"{{"id": "a", "cmd": {n}, "ok": true, "data": {{"results": []}}}}"#)).unwrap()).unwrap();
        });
        let data = command(None, "youtube_search", r#""q": "rain""#, Duration::from_secs(5)).unwrap();
        ext.join().unwrap();
        assert!(matches!(data.get("results"), Some(Value::Arr(_))));
    }

    #[test]
    fn no_browser_is_a_clear_error() {
        let _g = reset();
        let err = command(None, "youtube_search", "", Duration::from_millis(10)).unwrap_err();
        assert!(err.contains("helper extension"), "{err}");
    }

    #[test]
    fn unanswered_commands_are_withdrawn() {
        let _g = reset();
        report("a", "Chrome", "[]");
        assert!(command(None, "focus", r#""tab": 1"#, Duration::from_millis(50)).is_err());
        assert!(broker().exts[0].queue.is_empty());
    }
}
