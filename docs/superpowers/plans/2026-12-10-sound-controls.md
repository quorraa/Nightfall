# Sound controls Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Control what's playing on the PC (play/pause/next/previous, volume, mute) from the phone, plus a sound timer that fades the sound out with the screens or on its own countdown.

**Architecture:** `audio.rs` holds the hand-written COM/WinRT calls (Core Audio endpoint volume, the system media session manager) behind an `Audio` trait. `sound.rs` holds a testable state machine `Sound<A: Audio>` (toggle, pending fade, 30 s ramp, last result) and one worker thread that owns the COM objects; everything else talks to it through `sound::call(Cmd) -> String` (the `sound` JSON object). `http.rs` adds the endpoints and splices `sound` into `/api/status`. The page gets a sound strip and a Sound sheet.

**Tech Stack:** Rust, no crates; Win32 COM + WinRT by hand. Plain JS/CSS page.

**Spec:** `docs/superpowers/specs/2026-12-10-sound-controls-design.md`

## Global Constraints

- No dependencies. COM/WinRT declared by hand like `win.rs`.
- Nothing produces input (no `SendInput`, no `WM_APPCOMMAND`); the night guard is untouched.
- Fade: ramp current level to 0 over 30 s, pause, restore the level. Pause fails → mute, restore level.
- Dry run (`cfg().dry_run`): sound commands and fades are logged, not carried out; status still reads the real volume and session.
- `with_screens` toggle lives on the PC, in memory, default `true`.
- Delays 0 to 6 h (`http::MAX_DELAY`).
- Never click the slider or sound controls on the live server (port 39847); test on a dry-run copy on another port.
- No commits unless the owner asks.

## Review Focus

1. No playback device, or the media session manager unavailable: status says `available: false` / `session: null`, nothing panics, endpoints answer 200 with the status.
2. Nothing playing when a fade starts: no volume change, `last.result = "nothing_playing"`.
3. A phone command mid-ramp: the level is restored before the command applies (test in Task 2).
4. Toggle flips while a screens timer is pending: on attaches at the timer's time, off drops the attached fade (test in Task 2).
5. A slow or hung app answering a media call: every WinRT async wait has a timeout, so the worker can't hang the page.

---

### Task 1: Windows audio and media sessions (`src/audio.rs`)

**Files:** Create `src/audio.rs`; modify `src/main.rs` (add `mod audio;`).

**Interfaces — Produces:**
```rust
pub struct Session { pub title: String, pub artist: String, pub app: String, pub playing: bool, pub can_next: bool, pub can_previous: bool }
pub enum Media { Play, Pause, Toggle, Next, Previous }
pub trait Audio {
    fn level(&mut self) -> Option<(f32, bool)>;      // master scalar 0..1 and mute; None = no device
    fn set_level(&mut self, v: f32) -> bool;
    fn set_mute(&mut self, m: bool) -> bool;
    fn session(&mut self) -> Option<Session>;
    fn media(&mut self, m: Media) -> bool;           // true if Windows accepted it
}
pub struct WinAudio; impl WinAudio { pub fn new() -> WinAudio } // call on the thread that will use it (RoInitialize MTA)
pub fn app_name(aumid: &str) -> String
```

- [ ] Test `app_name_is_readable`: `"chrome.exe"→"Chrome"`, `"Spotify.exe"→"Spotify"`, `"Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"→"ZuneMusic"`, `"MSEdge"→"Edge"`, `""→"An app"`. Run, see it fail to compile, implement, pass.
- [ ] Implement `WinAudio`: `RoInitialize(1)`; `CoCreateInstance(MMDeviceEnumerator)`; default render endpoint (`eRender`, `eMultimedia`) fetched per call; `IAudioEndpointVolume` slots 7/9/14/15. Media: `RoGetActivationFactory` for `Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager` with statics IID `2050c4ee-11a0-57de-aed7-c97c70338245`, `RequestAsync` (slot 6), poll `IAsyncInfo` (`00000036-…-46`, `get_Status` slot 7) every 10 ms up to 2 s, `GetResults` (slot 8). Session slots: AUMID 6, media props 7, playback info 9, play 10, pause 11, next 16, previous 17, toggle 20. Playback info: controls 6, status 7 (4 = playing); controls: next 12, previous 13. Props: title 6, artist 9. Setters check dry run and log.
- [ ] Ignored test `reads_this_pcs_sound` (read only): prints `level()` and `session()`. Run `cargo test -- --ignored reads_this_pcs_sound --nocapture`. Expected: a level and, with something playing, its title.

### Task 2: The sound controller (`src/sound.rs`)

**Files:** Create `src/sound.rs`; modify `src/main.rs` (`mod sound;`).

**Interfaces — Consumes:** Task 1. **Produces:**
```rust
pub enum Cmd { Status, Media(Media), Volume(u8), Mute(bool), FadeIn(f64), FadeCancel, WithScreens(bool, Option<f64>), ScreensAt(f64), ScreensCancelled }
pub fn call(cmd: Cmd) -> String   // the `sound` JSON object after the command
pub const RAMP: f64 = 30.0;
```
`Sound<A>::handle(cmd, now) -> String`, `tick(now)`, `next_wake(now) -> f64`.

- [ ] Tests (fake audio with a recorded log), each fails first:
  - `fade_ramps_pauses_and_restores`: level 0.6 playing, `FadeIn(10)`; tick at 10 starts; at 25 level ≈ 0.3; at 40 paused, level back to 0.6, last `paused`.
  - `pause_refused_means_mute`: same with `media` returning false → muted, level 0.6, last `muted`.
  - `nothing_playing_changes_nothing`: no session → no `set_level`, last `nothing_playing`.
  - `command_during_ramp_restores_first`: at 25 send `Volume(20)` → log shows restore 0.6 then 0.2; ramp gone.
  - `toggle_attaches_and_detaches`: `WithScreens(false, None)`, `FadeIn(600)`; `WithScreens(true, Some(t+300))` → fade at t+300 with_screens; `WithScreens(false, …)` → fade none.
  - `screens_follow_the_toggle`: `ScreensAt(t)` with toggle on → fade; with toggle off → none; `ScreensCancelled` drops an attached fade only.
  - `status_json_shape`: keys available, volume (0-100 int), muted, session, with_screens, fade, last.
- [ ] Implement; worker thread named `sound` owns `WinAudio`, loop `recv_timeout(next_wake)` then `tick`. `call` lazily starts it and waits up to 5 s for the reply (fallback `{"available": false, …}`).
- [ ] `cargo test` all green.

### Task 3: API (`src/http.rs`, `src/bedtime.rs`)

- [ ] `/api/status` = bedtime status with `"sound": sound::call(Status)` added.
- [ ] `POST /api/sound` `{"action": play|pause|toggle|next|previous|mute|unmute}` or `{"volume": 0-100}`; anything else 400.
- [ ] `POST /api/fade` `{"delay": 0..MAX_DELAY}` or `{"with_screens": bool}` (passes `BEDTIME.pending_at()`); `POST /api/fade/cancel`.
- [ ] `/api/dim`: after scheduling, `ScreensAt(now + delay)` unless body has `"sound": false`. `/api/cancel`: `ScreensCancelled`.
- [ ] All reply with the full status. Doc comment at the top of http.rs lists them.
- [ ] Test `sound_bodies_are_parsed`: a pure `parse_sound(&Value) -> Option<Cmd>` accepts the above and rejects `{"volume": 101}`, `{"action": "dance"}`, `[]`.

### Task 4: The page (`web/index.html`, `web/app.js`, `web/style.css`)

- [ ] Strip (grid row above the views, hidden with a sheet open or no device): play/pause, two lines (title; `app · Fades with the screens` / `Fades in m:ss` / `Sound paused`), next. Tap the text → Sound sheet.
- [ ] Sound sheet (`body[data-sheet="sound"]`, built like the scene sheet): title, app, prev/play/next, mute + range slider + number (throttled 150 ms, polled value ignored while dragging), "Sound off" with switch "With the screens", choices Off/15/30/45 min/1 hr/1.5 hr when the switch is off, Done.
- [ ] Night view adds "The sound is paused." after the dim when `sound.last` is paused/muted and newer than the dim.
- [ ] `syncGround` counts the strip, ignores sheets.

### Task 5: Check it

- [ ] Dry-run copy on port 39848 with `NIGHTFALL_WEB` pointing at `web\`; open in the browser pane at phone size; exercise strip, sheet, slider, toggle, countdown; read the log for "dry run" lines; screenshot.
- [ ] Final whole-change review by a fresh reviewer.
