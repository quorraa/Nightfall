# Sound controls and a sound timer

## Why

The owner falls asleep to something playing on the PC: a video left running in the background,
or a sleep soundscape. Today Nightfall can only put the screens to sleep, so starting the sound,
skipping a track, turning it down or stopping it means getting up or remoting into the PC. The
phone should do it, the same way it already does the screens, without remoting in. Picking or
opening a different video stays a remote-in job.

More controls will come later. This is the first step past the screens: volume and whatever is
already playing.

## Goals

- From the phone: play/pause, next, previous, volume, mute, and see what's playing.
- A sound timer: the sound fades out and pauses, either **with the screens** (same moment as the
  screens timer, including "Now") or on **its own countdown**. A toggle picks which.
- All of it works while the screens are off and never wakes them.

## Non-goals

- Opening, choosing or searching for content (apps, videos, playlists, files).
- Choosing among several things playing at once, or per-app volume. Nightfall controls the
  session Windows itself shows in the volume flyout's media controls, and the master volume.
- Choosing the output device. Volume is the default playback device, whatever it is right now.

## Anti-goals

- Anything that wakes the screens or looks like a person to the night guard. No faked key
  presses or mouse input, ever.
- A sleeper waking to silence because the fade left the volume at zero.

## Approaches

1. **Windows audio and Windows' media sessions, called directly** (chosen). Volume and mute go
   through Core Audio (the default render endpoint's `IAudioEndpointVolume`). Play, pause, next,
   previous and "what's playing" go through the system media session manager
   (`GlobalSystemMediaTransportControlsSessionManager`), the same thing behind the flyout's media
   controls: browsers (YouTube), Spotify and most media apps register with it. It knows the
   title, app and whether it's playing, so the timer can pause explicitly instead of toggling.
   Neither is input, so the screens stay off. Cost: COM and WinRT interfaces written out by hand,
   since Nightfall has no dependencies.
2. Send `WM_APPCOMMAND` media messages to the shell. Far less code, but blind: no title, no play
   state, and some apps ignore them. Not chosen.
3. Fake the media keys with `SendInput`. Ruled out: a key press wakes the screens and disarms
   the night guard, which treats it as a person.

## What the phone shows

A sound strip sits at the top of the panel in the idle, pending and night views (not the scene
sheet):

```
 ▶  Rain sounds for sleeping · Chrome        ⏭
```

- Play/pause on the left, title and app in one line (ellipsis), next on the right.
- When nothing is playing: "Nothing playing", play/next disabled.
- When there is no playback device at all, the strip is hidden.
- Tapping the title opens a **Sound** sheet, built like the scene sheet:

```
 Rain sounds for sleeping
 Chrome
   ⏮     ⏯     ⏭
 🔈 ━━━━━━━●━━━━━  64
 Sound off
 [With the screens ●]
 Off  15 min  30 min  45 min  1 hr  1.5 hr     (shown when the toggle is off)
                                   [Done]
```

- The volume slider sets the level as it moves (throttled); the speaker icon mutes and unmutes.
- **With the screens** is the toggle. On (the default): the sound fades when the screens go off,
  whether that's "Now" or when the screens timer ends, and the separate choices are hidden. Off:
  the choices appear and start or cancel a separate countdown.
- *(Builder's call)* The toggle lives on the PC, not the phone, so two phones and a reloaded page
  agree. Nightfall keeps it in memory, on by default after each start. Flipping it acts at once:
  on, while a screens timer is pending, attaches the fade to that timer and drops any separate
  countdown; off detaches it. The page always shows the PC's state.
- With the toggle on, the idle view shows one quiet line under the slider, "Sound fades too",
  so it's clear before sliding.
- The pending view adds "Sound fades with them" (toggle on) and the strip shows "Fades in
  mm:ss" when a separate countdown is running.
- The night view keeps the strip, so play/pause and the sheet work with the screens off, and
  says "The sound is paused." once a fade has paused it.

## How the fade works

- Ramp the master volume from its current level to 0 over 30 seconds, then pause the current
  session, then put the volume back to where it was. Mute state is left as it was.
- *(Builder's call)* The fade **starts** at the chosen moment: when the screens go off, or when
  the separate countdown ends. "Fades in mm:ss" and `fade.remaining` count down to that start.
- If nothing is playing when the fade starts, nothing happens (logged).
- If the session can't be paused, mute instead and restore the level, so it's silent now and one
  tap brings it back.
- Any sound command from the phone during a fade (volume, mute, play/pause, next, previous)
  cancels the fade, restores the original level, then applies the command.
- Cancelling the screens timer cancels the fade attached to it. A separate countdown is
  cancelled from the sheet ("Off"). Waking the screens does not resume the sound.
- Only one fade can be pending: starting a new one (either kind) replaces the old.

## The API

Added to the JSON API in `http.rs`, same trust rules as today (loopback, home network, Tailscale):

- `GET /api/status` gains `sound`:
  `{"available": bool, "volume": 0-100, "muted": bool,
    "session": null | {"title", "artist", "app", "playing": bool, "can_next", "can_previous"},
    "with_screens": bool,
    "fade": null | {"at": seconds, "remaining": seconds, "with_screens": bool},
    "last": null | {"result": "paused" | "muted" | "nothing_playing" | "cancelled", "at": seconds}}`
  (`with_screens` is the toggle; `last` is how the most recent fade ended, which the night view's
  "The sound is paused." reads, so it survives a reload.)
- `POST /api/sound` with one of `{"action": "play" | "pause" | "toggle" | "next" | "previous" |
  "mute" | "unmute"}` or `{"volume": 0-100}`. Replies with the new `sound` object.
- `POST /api/fade` `{"delay": s}` (0 to 6 h) starts a separate countdown; `POST /api/fade/cancel`
  drops it. `POST /api/fade` `{"with_screens": bool}` sets the toggle (and attaches or detaches as
  above). Each replies with the new `sound` object.
- `POST /api/dim` accepts `"sound": true` to fade with the screens (now, or when its timer ends).

In dry-run mode the sound commands and fades are logged instead of carried out, and status still
reads the real volume and session.

## Constraints

- No dependencies. COM (`CoCreateInstance`, `MMDeviceEnumerator`) and WinRT (`RoInitialize`,
  `RoGetActivationFactory`, HSTRINGs, `IAsyncOperation` results) are declared by hand, like the
  rest of `win.rs`.
- Windows 10 1809 or later (the media session API's minimum); Nightfall already targets 10/11.
- The night guard is unchanged by this: nothing here produces input.
- The phone polls status every 4 s today; sound rides on that poll, and the page updates at once
  after its own commands.

## Risks to check first

The media session manager has to be reachable from Nightfall's process (a desktop app on a plain
thread). The first build step proves that on this PC, reading only (what's playing, the volume),
before the page is touched.

A video app may ask Windows to switch the display on when it starts playing. The owner's call:
that's acceptable. Play stays available in the night view; if the screens come on, the night
guard treats it as a program wake and turns them off again, and the owner can also turn them off
from the phone. Nothing in Nightfall tries to prevent it.

## Left to the builder

Module layout (a sound module with a testable fade timer, like `guard.rs`'s `Env` trait, plus
separate Core Audio and media session code), whether COM lives on one worker thread, the fade's
step size, exact icons and wording beyond the above, the slider's throttle, and how the strip
lays out in landscape.
