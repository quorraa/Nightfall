# Nightfall helper (browser extension)

A small extension that lets Nightfall's phone page work with the browser on this PC, so you don't have to remote in:

- **Search YouTube** from the phone. The search runs in this browser with your YouTube account, so results match what you'd see at the desk.
- **See what's playing**: every YouTube and YouTube Music tab (playing or paused), plus any other tab that is making sound.
- **Control it**: play, pause, next, previous, seek, mute. Open a video, or bring its tab to the front so Nightfall can make it fullscreen.

No video goes to the phone. The extension only talks to Nightfall on this PC (`http://127.0.0.1`), and only Nightfall talks to the phone.

You can install it in several browsers (Chrome, Edge, Brave, Firefox and others). Each copy reports which browser it is in, and the phone picks which one to use.

## Install

### Chrome, Edge, Brave (and other Chromium browsers)

1. Open `chrome://extensions` (Edge: `edge://extensions`, Brave: `brave://extensions`).
2. Turn on **Developer mode**.
3. Click **Load unpacked** and pick this `extension` folder.
4. Pin "Nightfall helper" if you want its button on the toolbar.

Chrome may warn that `background.scripts` needs manifest version 2. That entry is for Firefox; Chrome ignores it.

### Firefox (121 or newer)

1. Open `about:debugging`.
2. Click **This Firefox**, then **Load Temporary Add-on…**, and pick `manifest.json` in this folder.
3. Open the extension's toolbar button. If it shows **Allow access**, click it and accept. Firefox doesn't grant site access to extensions until you allow it.

A temporary add-on is removed when Firefox restarts. To keep it installed it has to be signed by Mozilla, which this folder doesn't cover.

## Port

The extension expects Nightfall at `http://127.0.0.1:39847`. If Nightfall uses a different port, open the extension's button, enter the port and click **Save**. The setting is stored separately in each browser.

The button also shows whether the extension is connected to Nightfall, which browser it detected, and what's playing in this browser, with a play/pause button for each YouTube tab.

## Files

- `manifest.json`: Manifest V3, one file for Chromium and Firefox.
- `background.js`: talks to Nightfall (`/api/ext/state`, `/api/ext/poll`, `/api/ext/result`) and carries out the phone's commands.
- `ytsearch.js`: reads search results out of a YouTube results page.
- `content.js`: runs on youtube.com and music.youtube.com and reports what the player is doing.
- `popup.html`, `popup.css`, `popup.js`: the toolbar button.
- `icons/`: `icon.svg` is the source; the PNGs are rendered from it.
