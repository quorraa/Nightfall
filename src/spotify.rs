//! Spotify from the phone: search, the owner's playlists, and playing a result on this PC's
//! Spotify app, through Spotify's Web API.
//!
//! The owner registers their own Spotify app (developer.spotify.com, free) and gives Nightfall
//! its Client ID. Sign-in uses PKCE, so there is no client secret. The refresh token is kept
//! in %LOCALAPPDATA%\Nightfall\spotify.dat, encrypted for this Windows user (DPAPI), and never
//! logged.
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::fs;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::json::{self, Value};
use crate::net;

const SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing \
                      playlist-read-private playlist-read-collaborative user-library-read";

struct State {
    client_id: Option<String>,
    refresh: Option<String>,
    access: Option<(String, Instant)>,
    login: Option<(String, String)>, // (state, verifier) while a sign-in is under way
    loaded: bool,
}

static STATE: Mutex<State> = Mutex::new(State { client_id: None, refresh: None, access: None, login: None, loaded: false });

fn state() -> std::sync::MutexGuard<'static, State> {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !s.loaded {
        s.loaded = true;
        if let Some((id, refresh)) = load() {
            s.client_id = Some(id).filter(|i| !i.is_empty());
            s.refresh = Some(refresh).filter(|r| !r.is_empty());
        }
    }
    s
}

pub fn redirect_uri() -> String {
    format!("http://127.0.0.1:{}/spotify/callback", crate::cfg().port)
}

/// `{"configured", "connected", "redirect_uri"}` for the phone.
pub fn status_json() -> String {
    let s = state();
    format!(
        "{{\"configured\": {}, \"connected\": {}, \"redirect_uri\": {}}}",
        s.client_id.is_some(),
        s.refresh.is_some(),
        json::string(&redirect_uri())
    )
}

pub fn valid_client_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn set_client_id(id: &str) -> Result<(), String> {
    let id = id.trim();
    if !valid_client_id(id) {
        return Err("That doesn't look like a Spotify Client ID (32 letters and digits).".into());
    }
    let mut s = state();
    if s.client_id.as_deref() != Some(id) {
        s.refresh = None;
        s.access = None;
    }
    s.client_id = Some(id.to_string());
    save(&s);
    Ok(())
}

pub fn disconnect() {
    let mut s = state();
    s.refresh = None;
    s.access = None;
    save(&s);
    crate::info!("Spotify disconnected");
}

/// Open Spotify's sign-in page in this PC's browser. It comes back to /spotify/callback.
pub fn sign_in_on_pc() -> Result<(), String> {
    let url = {
        let mut s = state();
        let Some(id) = s.client_id.clone() else { return Err("Add your Spotify Client ID first.".into()) };
        let verifier = net::base64url(&crate::cert::random::<48>().map_err(|e| e.to_string())?);
        let nonce = net::base64url(&crate::cert::random::<16>().map_err(|e| e.to_string())?);
        let challenge = net::base64url(&crate::cert::sha256(verifier.as_bytes()).map_err(|e| e.to_string())?);
        s.login = Some((nonce.clone(), verifier));
        format!(
            "https://accounts.spotify.com/authorize?response_type=code&client_id={id}&scope={}&redirect_uri={}\
             &code_challenge_method=S256&code_challenge={challenge}&state={nonce}",
            net::encode(SCOPES),
            net::encode(&redirect_uri())
        )
    };
    crate::win::shell_open(&url);
    crate::info!("opened Spotify sign-in in the browser");
    Ok(())
}

/// The page Spotify sends the browser back to, with ?code=…&state=… (or ?error=…).
pub fn callback(query: &str) -> Result<(), String> {
    let param = |name: &str| {
        query.split('&').find_map(|p| p.strip_prefix(name).and_then(|v| v.strip_prefix('='))).map(percent_decode)
    };
    if let Some(err) = param("error") {
        return Err(format!("Spotify said: {err}"));
    }
    let (code, nonce) = (param("code").unwrap_or_default(), param("state").unwrap_or_default());
    let (id, verifier) = {
        let mut s = state();
        // Only the matching answer uses up the sign-in; a stray or old one leaves it waiting.
        let matches = s.login.as_ref().is_some_and(|(n, _)| !nonce.is_empty() && *n == nonce);
        match (matches.then(|| s.login.take()).flatten(), s.client_id.clone()) {
            (Some((_, v)), Some(id)) => (id, v),
            _ => return Err("This sign-in link is old. Start again from the phone.".into()),
        }
    };
    let form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={id}&code_verifier={verifier}",
        net::encode(&code),
        net::encode(&redirect_uri())
    );
    let tokens = token_request(&form).map_err(|e| e.to_string())?;
    let mut s = state();
    s.refresh = tokens.1.or(s.refresh.take());
    s.access = Some((tokens.0, Instant::now() + tokens.2));
    save(&s);
    crate::info!("Spotify connected");
    Ok(())
}

enum TokenError {
    /// Spotify answered no: its error code and description.
    Refused(String),
    Other(String),
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            TokenError::Refused(why) => write!(f, "Spotify refused the sign-in ({why})."),
            TokenError::Other(e) => f.write_str(e),
        }
    }
}

/// (access token, new refresh token if any, lifetime)
fn token_request(form: &str) -> Result<(String, Option<String>, Duration), TokenError> {
    let reply = net::request(
        "POST",
        "https://accounts.spotify.com/api/token",
        &["Content-Type: application/x-www-form-urlencoded".into()],
        form.as_bytes(),
    )
    .map_err(|e| TokenError::Other(format!("Couldn't reach Spotify ({e}).")))?;
    let v = json::parse(&reply.text()).ok_or(TokenError::Other("Spotify's answer wasn't readable.".into()))?;
    if reply.status != 200 {
        let code = text(&v, &["error"]).unwrap_or_default();
        let desc = text(&v, &["error_description"]).unwrap_or_default();
        return Err(TokenError::Refused(format!("{code}: {desc}")));
    }
    let access = text(&v, &["access_token"]).ok_or(TokenError::Other("Spotify sent no access token.".into()))?;
    let lifetime = match v.get("expires_in") {
        Some(Value::Num(n)) => Duration::from_secs_f64((*n - 60.0).max(60.0)),
        _ => Duration::from_secs(600),
    };
    Ok((access, text(&v, &["refresh_token"]), lifetime))
}

fn access_token() -> Result<String, String> {
    let (id, refresh) = {
        let s = state();
        if let Some((token, until)) = &s.access {
            if Instant::now() < *until {
                return Ok(token.clone());
            }
        }
        match (s.client_id.clone(), s.refresh.clone()) {
            (Some(id), Some(r)) => (id, r),
            _ => return Err("Spotify isn't connected yet.".into()),
        }
    };
    let form = format!("grant_type=refresh_token&refresh_token={}&client_id={id}", net::encode(&refresh));
    let (access, new_refresh, lifetime) = match token_request(&form) {
        Ok(t) => t,
        Err(TokenError::Refused(why)) if why.contains("invalid_grant") || why.contains("revoked") => {
            // Signed out on Spotify's side (access removed, password changed): show the
            // sign-in again rather than a connected Spotify that can't do anything.
            let mut s = state();
            s.refresh = None;
            s.access = None;
            save(&s);
            crate::info!("Spotify sign-in no longer valid");
            return Err("Spotify signed Nightfall out. Sign in again from the Spotify tab.".into());
        }
        Err(e) => return Err(e.to_string()),
    };
    let mut s = state();
    if let Some(r) = new_refresh {
        s.refresh = Some(r);
        save(&s);
    }
    s.access = Some((access.clone(), Instant::now() + lifetime));
    Ok(access)
}

fn api(method: &str, path: &str, body: Option<&str>) -> Result<(u16, Value), String> {
    let token = access_token()?;
    let mut headers = vec![format!("Authorization: Bearer {token}")];
    if body.is_some() {
        headers.push("Content-Type: application/json".into());
    }
    let url = format!("https://api.spotify.com{path}");
    let reply = net::request(method, &url, &headers, body.unwrap_or("").as_bytes()).map_err(|e| format!("Couldn't reach Spotify ({e})."))?;
    if reply.status == 401 {
        state().access = None;
    }
    let v = json::parse(&reply.text()).unwrap_or(Value::Null);
    Ok((reply.status, v))
}

fn api_error(status: u16, v: &Value) -> String {
    let msg = text(v, &["error", "message"]).unwrap_or_default();
    format!("Spotify answered {status}{}{msg}", if msg.is_empty() { "" } else { ": " })
}

// --- Search ------------------------------------------------------------------------------

/// Results for the phone: {"tracks": [...], "playlists": [...], "albums": [...], "artists": [...]}.
pub fn search(q: &str) -> Result<String, String> {
    let path = format!("/v1/search?type=track,playlist,album,artist&limit=10&q={}", net::encode(q));
    let (status, v) = api("GET", &path, None)?;
    if status != 200 {
        return Err(api_error(status, &v));
    }
    Ok(results_json(&v))
}

/// The owner's playlists, for an empty search.
pub fn playlists() -> Result<String, String> {
    let (status, v) = api("GET", "/v1/me/playlists?limit=30", None)?;
    if status != 200 {
        return Err(api_error(status, &v));
    }
    let items = list(&v, &["items"]).iter().filter_map(playlist_json).collect::<Vec<_>>();
    Ok(format!("{{\"tracks\": [], \"playlists\": [{}], \"albums\": [], \"artists\": []}}", items.join(", ")))
}

fn results_json(v: &Value) -> String {
    let tracks: Vec<String> = list(v, &["tracks", "items"])
        .iter()
        .filter_map(|t| {
            Some(format!(
                "{{\"uri\": {}, \"name\": {}, \"by\": {}, \"album\": {}, \"image\": {}, \"duration_ms\": {}}}",
                json::string(&text(t, &["uri"])?),
                json::string(&text(t, &["name"]).unwrap_or_default()),
                json::string(&artists(t)),
                json::string(&text(t, &["album", "name"]).unwrap_or_default()),
                image(t.get("album").unwrap_or(&Value::Null)),
                match t.get("duration_ms") {
                    Some(Value::Num(n)) => json::number(*n),
                    _ => "0".into(),
                }
            ))
        })
        .collect();
    let playlists: Vec<String> = list(v, &["playlists", "items"]).iter().filter_map(playlist_json).collect();
    let albums: Vec<String> = list(v, &["albums", "items"])
        .iter()
        .filter_map(|a| {
            Some(format!(
                "{{\"uri\": {}, \"name\": {}, \"by\": {}, \"image\": {}}}",
                json::string(&text(a, &["uri"])?),
                json::string(&text(a, &["name"]).unwrap_or_default()),
                json::string(&artists(a)),
                image(a)
            ))
        })
        .collect();
    let artist_list: Vec<String> = list(v, &["artists", "items"])
        .iter()
        .filter_map(|a| {
            Some(format!(
                "{{\"uri\": {}, \"name\": {}, \"image\": {}}}",
                json::string(&text(a, &["uri"])?),
                json::string(&text(a, &["name"]).unwrap_or_default()),
                image(a)
            ))
        })
        .collect();
    format!(
        "{{\"tracks\": [{}], \"playlists\": [{}], \"albums\": [{}], \"artists\": [{}]}}",
        tracks.join(", "),
        playlists.join(", "),
        albums.join(", "),
        artist_list.join(", ")
    )
}

fn playlist_json(p: &Value) -> Option<String> {
    Some(format!(
        "{{\"uri\": {}, \"name\": {}, \"by\": {}, \"image\": {}}}",
        json::string(&text(p, &["uri"])?),
        json::string(&text(p, &["name"]).unwrap_or_default()),
        json::string(&text(p, &["owner", "display_name"]).unwrap_or_default()),
        image(p)
    ))
}

fn artists(v: &Value) -> String {
    list(v, &["artists"]).iter().filter_map(|a| text(a, &["name"])).collect::<Vec<_>>().join(", ")
}

/// The smallest image at least 160 px wide (the list shows them small), as JSON.
fn image(v: &Value) -> String {
    let imgs = list(v, &["images"]);
    let size = |i: &Value| match i.get("width") {
        Some(Value::Num(n)) => *n,
        _ => 0.0,
    };
    let pick = imgs.iter().filter(|i| size(i) >= 160.0).min_by(|a, b| size(a).total_cmp(&size(b))).or(imgs.first());
    pick.and_then(|i| text(i, &["url"])).map_or("null".into(), |u| json::string(&u))
}

fn walk<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, k| v.get(k))
}

fn text(v: &Value, path: &[&str]) -> Option<String> {
    match walk(v, path)? {
        Value::Str(s) => Some(s.clone()),
        _ => None,
    }
}

fn list<'a>(v: &'a Value, path: &[&str]) -> &'a [Value] {
    match walk(v, path) {
        Some(Value::Arr(items)) => items,
        _ => &[],
    }
}

// --- Playing -----------------------------------------------------------------------------

pub fn valid_uri(uri: &str) -> bool {
    let mut parts = uri.split(':');
    parts.next() == Some("spotify")
        && matches!(parts.next(), Some("track" | "album" | "playlist" | "artist"))
        && parts.next().is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        && parts.next().is_none()
}

/// Play a track, album, playlist or artist on this PC's Spotify app. Ok carries a note for
/// the phone when it only opened it there.
pub fn play(uri: &str) -> Result<String, String> {
    if !valid_uri(uri) {
        return Err("That isn't something Spotify can play.".into());
    }
    if crate::cfg().dry_run {
        crate::info!("dry run: would play {uri} on Spotify");
        return Ok(String::new());
    }
    let device = match this_pc_device()? {
        Some(d) => d,
        None => {
            crate::win::shell_open("spotify:");
            crate::info!("started Spotify to play {uri}");
            wait_for_device()?.ok_or("Spotify on this PC didn't show up. Is it signed in?")?
        }
    };
    let body = if uri.starts_with("spotify:track:") {
        format!("{{\"uris\": [{}]}}", json::string(uri))
    } else {
        format!("{{\"context_uri\": {}}}", json::string(uri))
    };
    let path = format!("/v1/me/player/play?device_id={}", net::encode(&device));
    let (status, v) = api("PUT", &path, Some(&body))?;
    match status {
        200..=299 => {
            crate::info!("playing {uri} on Spotify");
            Ok(String::new())
        }
        403 => {
            // Playing from the phone needs Premium; open it in the app instead.
            crate::win::shell_open(uri);
            Ok("Opened in Spotify on the PC. Starting it from the phone needs Spotify Premium.".into())
        }
        _ => Err(api_error(status, &v)),
    }
}

/// This PC's Spotify device id, if the app is running and signed in.
fn this_pc_device() -> Result<Option<String>, String> {
    let (status, v) = api("GET", "/v1/me/player/devices", None)?;
    if status != 200 {
        return Err(api_error(status, &v));
    }
    let host = crate::cfg().host.to_ascii_lowercase();
    let devices = list(&v, &["devices"]);
    let named = |d: &&Value| text(d, &["name"]).is_some_and(|n| n.to_ascii_lowercase() == host);
    let computer = |d: &&Value| text(d, &["type"]).is_some_and(|t| t.eq_ignore_ascii_case("computer"));
    let pick = devices.iter().find(named).or_else(|| devices.iter().find(computer));
    Ok(pick.and_then(|d| text(d, &["id"])))
}

fn wait_for_device() -> Result<Option<String>, String> {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(1000));
        if let Some(d) = this_pc_device()? {
            return Ok(Some(d));
        }
    }
    Ok(None)
}

// --- Keeping the sign-in -----------------------------------------------------------------

#[repr(C)]
struct DATA_BLOB {
    cbData: u32,
    pbData: *mut u8,
}

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        input: *const DATA_BLOB, description: *const u16, entropy: *const DATA_BLOB, reserved: *mut c_void,
        prompt: *mut c_void, flags: u32, output: *mut DATA_BLOB,
    ) -> i32;
    fn CryptUnprotectData(
        input: *const DATA_BLOB, description: *mut *mut u16, entropy: *const DATA_BLOB, reserved: *mut c_void,
        prompt: *mut c_void, flags: u32, output: *mut DATA_BLOB,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(mem: *mut c_void) -> *mut c_void;
}

const CRYPTPROTECT_UI_FORBIDDEN: u32 = 1;

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = DATA_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = DATA_BLOB { cbData: 0, pbData: null_mut() };
    let ok = unsafe {
        if protect {
            CryptProtectData(&input, null(), null(), null_mut(), null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null_mut(), null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData.cast()) };
    Some(bytes)
}

fn file() -> std::path::PathBuf {
    crate::data_dir().join("spotify.dat")
}

fn save(s: &State) {
    let plain = format!("{}\n{}", s.client_id.as_deref().unwrap_or(""), s.refresh.as_deref().unwrap_or(""));
    match dpapi(plain.as_bytes(), true) {
        Some(sealed) => {
            if let Err(e) = fs::write(file(), sealed) {
                crate::error!("could not keep the Spotify sign-in: {e}");
            }
        }
        None => crate::error!("could not encrypt the Spotify sign-in"),
    }
}

fn load() -> Option<(String, String)> {
    let sealed = fs::read(file()).ok()?;
    let plain = String::from_utf8(dpapi(&sealed, false)?).ok()?;
    let (id, refresh) = plain.split_once('\n')?;
    Some((id.to_string(), refresh.to_string()))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 3 <= b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_are_checked() {
        assert!(valid_uri("spotify:track:4uLU6hMCjMI75M1A2tKUQC"));
        assert!(valid_uri("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"));
        for bad in ["spotify:track:", "spotify:show:x", "https://x", "spotify:track:a b", "spotify:track:a:b", ""] {
            assert!(!valid_uri(bad), "{bad}");
        }
    }

    #[test]
    fn client_ids_are_checked() {
        assert!(valid_client_id("0123456789abcdef0123456789ABCDEF"));
        assert!(!valid_client_id("0123456789abcdef"));
        assert!(!valid_client_id("0123456789abcdef0123456789abcdeg"));
    }

    #[test]
    fn search_results_are_trimmed_for_the_phone() {
        let sample = r#"{
          "tracks": {"items": [{"uri": "spotify:track:1", "name": "Rain", "duration_ms": 61000,
                     "artists": [{"name": "A"}, {"name": "B"}],
                     "album": {"name": "Weather", "images": [{"url": "big", "width": 640}, {"url": "mid", "width": 300}, {"url": "tiny", "width": 64}]}}]},
          "playlists": {"items": [null, {"uri": "spotify:playlist:2", "name": "Sleep", "owner": {"display_name": "Spotify"}, "images": []}]},
          "albums": {"items": []},
          "artists": {"items": [{"uri": "spotify:artist:3", "name": "Brian Eno", "images": [{"url": "eno", "width": 160}]}]}
        }"#;
        let out = json::parse(&results_json(&json::parse(sample).unwrap())).expect("JSON");
        let track = &list(&out, &["tracks"])[0];
        assert_eq!(text(track, &["by"]).as_deref(), Some("A, B"));
        assert_eq!(text(track, &["image"]).as_deref(), Some("mid"));
        assert_eq!(text(track, &["album"]).as_deref(), Some("Weather"));
        let playlists = list(&out, &["playlists"]);
        assert_eq!(playlists.len(), 1, "null entries skipped");
        assert_eq!(playlists[0].get("image"), Some(&Value::Null));
        assert_eq!(text(&list(&out, &["artists"])[0], &["image"]).as_deref(), Some("eno"));
    }

    #[test]
    fn query_values_are_decoded() {
        assert_eq!(percent_decode("a%20b+c%2Fd"), "a b c/d");
        assert_eq!(percent_decode("bad%zz"), "bad%zz");
    }

    #[test]
    fn sign_ins_round_trip_through_dpapi() {
        let sealed = dpapi(b"secret-ish", true).expect("protect");
        assert_ne!(sealed, b"secret-ish");
        assert_eq!(dpapi(&sealed, false).as_deref(), Some(&b"secret-ish"[..]));
    }
}
