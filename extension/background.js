/*
 * Nightfall helper: background.
 *
 * Classic script. Chromium runs it as the MV3 service worker (and pulls in
 * ytsearch.js with importScripts); Firefox runs it as an event page after
 * ytsearch.js (background.scripts).
 *
 * Talks to Nightfall on http://127.0.0.1:<port>:
 *   POST /api/ext/state   what is playing in this browser (debounced, plus a 15 s heartbeat)
 *   POST /api/ext/poll    long poll for commands from the phone
 *   POST /api/ext/result  the answer to each command
 */
'use strict';
/* global importScripts, NightfallYT */

if (typeof NightfallYT === 'undefined' && typeof importScripts === 'function') {
  importScripts('ytsearch.js');
}

const api = globalThis.browser ?? globalThis.chrome;

const DEFAULT_PORT = 39847;
const YT_HOSTS = new Set(['www.youtube.com', 'music.youtube.com']);
const YT_PATTERNS = ['*://www.youtube.com/*', '*://music.youtube.com/*'];
const POLL_TIMEOUT_MS = 25000; // Nightfall holds a poll up to 20 s
const COMMAND_DEADLINE_MS = 7500; // every command is answered within 8 s
const STATE_DEBOUNCE_MS = 300;
const HEARTBEAT_MS = 15000;
const KEEPALIVE_MS = 20000;
const ALARM = 'nightfall-keepalive';
const BACKOFF_MIN_MS = 2000;
const BACKOFF_MAX_MS = 30000;

const VERSION = api.runtime.getManifest().version;

// ---------------------------------------------------------------- utilities

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function errText(e) {
  if (!e) return 'Unknown error';
  if (typeof e === 'string') return e;
  return e.message || String(e);
}

function withTimeout(promise, ms, message) {
  let timer;
  return Promise.race([
    promise,
    new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error(message)), ms);
    }),
  ]).finally(() => clearTimeout(timer));
}

function numOrNull(v) {
  if (v === null || v === undefined || v === '') return null;
  const n = Number(v);
  return Number.isFinite(n) ? n : null;
}

function validPort(p) {
  const n = Number(p);
  return Number.isInteger(n) && n > 0 && n < 65536;
}

function hostOf(url) {
  try {
    return new URL(url).hostname;
  } catch (_) {
    return '';
  }
}

function isYouTubeUrl(url) {
  return YT_HOSTS.has(hostOf(url));
}

function isWatchUrl(url) {
  try {
    const u = new URL(url);
    return YT_HOSTS.has(u.hostname) && u.pathname === '/watch' && !!u.searchParams.get('v');
  } catch (_) {
    return false;
  }
}

// ---------------------------------------------------------------- settings

let settingsPromise = null;

function getSettings() {
  if (!settingsPromise) {
    settingsPromise = (async () => {
      const got = await api.storage.local.get(['id', 'port']);
      let id = typeof got.id === 'string' && got.id ? got.id : '';
      if (!id) {
        id = crypto.randomUUID();
        await api.storage.local.set({ id });
      }
      const port = validPort(got.port) ? Number(got.port) : DEFAULT_PORT;
      return { id, port };
    })().catch((e) => {
      settingsPromise = null;
      throw e;
    });
  }
  return settingsPromise;
}

api.storage.onChanged.addListener((changes, area) => {
  if (area !== 'local' || !changes.port) return;
  const port = validPort(changes.port.newValue) ? Number(changes.port.newValue) : DEFAULT_PORT;
  if (settingsPromise) {
    settingsPromise = settingsPromise.then((s) => ({ ...s, port }));
  }
  conn.connected = false;
  conn.lastOk = 0;
  kickPoll();
  scheduleState(0);
});

// ---------------------------------------------------------------- browser name

let browserNamePromise = null;

function browserName() {
  if (!browserNamePromise) browserNamePromise = detectBrowser();
  return browserNamePromise;
}

async function detectBrowser() {
  const ua = (globalThis.navigator && navigator.userAgent) || '';
  if (ua.includes('Firefox')) return 'Firefox';
  if (ua.includes('Edg/')) return 'Edge';
  if (ua.includes('OPR/')) return 'Opera';
  if (ua.includes('Vivaldi')) return 'Vivaldi';
  try {
    if (navigator.brave && (await navigator.brave.isBrave())) return 'Brave';
  } catch (_) {
    // not Brave
  }
  const brands = ((navigator.userAgentData && navigator.userAgentData.brands) || []).map((b) => b.brand);
  if (brands.some((b) => /Brave/i.test(b))) return 'Brave';
  if (brands.some((b) => /Opera/i.test(b))) return 'Opera';
  return 'Chrome';
}

// ---------------------------------------------------------------- talking to Nightfall

const conn = { connected: false, lastOk: 0, lastError: '' };

function markOk() {
  conn.connected = true;
  conn.lastOk = Date.now();
  conn.lastError = '';
  // Nightfall is back: don't leave the poll loop sleeping in its backoff.
  if (wakeBackoff) wakeBackoff();
}

function markFail(e) {
  conn.connected = false;
  conn.lastError = errText(e);
}

async function post(path, body, timeoutMs, outerSignal) {
  const { port } = await getSettings();
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  const onAbort = () => ctrl.abort();
  if (outerSignal) {
    if (outerSignal.aborted) ctrl.abort();
    outerSignal.addEventListener('abort', onAbort);
  }
  try {
    const res = await fetch(`http://127.0.0.1:${port}${path}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal: ctrl.signal,
      cache: 'no-store',
      credentials: 'omit',
    });
    if (!res.ok) throw new Error(`Nightfall answered ${res.status} on ${path}`);
    const txt = await res.text();
    return txt ? JSON.parse(txt) : {};
  } catch (e) {
    if (ctrl.signal.aborted && !(outerSignal && outerSignal.aborted)) {
      throw new Error(`No answer from Nightfall on port ${port}`);
    }
    if (e instanceof TypeError) throw new Error(`Can't reach Nightfall on port ${port}`);
    throw e;
  } finally {
    clearTimeout(timer);
    if (outerSignal) outerSignal.removeEventListener('abort', onAbort);
  }
}

// ---------------------------------------------------------------- what is playing

// tabId -> { state, at } as last pushed by content.js
const ytCache = new Map();
// tabId -> time of the last ping/inject attempt
const probedAt = new Map();

async function probeContentScript(tab) {
  const last = probedAt.get(tab.id) || 0;
  if (Date.now() - last < 30000) return;
  probedAt.set(tab.id, Date.now());
  try {
    await api.tabs.sendMessage(tab.id, { type: 'nightfall_ping' });
  } catch (_) {
    await injectContent(tab.id);
  }
}

async function injectContent(tabId) {
  try {
    await api.scripting.executeScript({ target: { tabId }, files: ['content.js'] });
  } catch (_) {
    // no host permission yet, error page, or a tab that is still loading
  }
}

async function injectIntoYouTubeTabs() {
  let tabs = [];
  try {
    tabs = await api.tabs.query({ url: YT_PATTERNS });
  } catch (_) {
    return;
  }
  for (const t of tabs) {
    if (t.discarded) continue;
    probedAt.set(t.id, Date.now());
    injectContent(t.id);
  }
}

async function focusedWindowId() {
  try {
    const wins = await api.windows.getAll();
    const w = wins.find((x) => x.focused);
    return w ? w.id : null;
  } catch (_) {
    return null;
  }
}

async function buildMedia() {
  const [tabs, focusedWin] = await Promise.all([api.tabs.query({}), focusedWindowId()]);
  const media = [];
  const live = new Set();
  for (const t of tabs) {
    live.add(t.id);
    const base = {
      tab: t.id,
      window: t.windowId,
      title: t.title || '',
      url: t.url || '',
      active: !!t.active,
      focused: t.windowId === focusedWin,
    };
    const tabMuted = !!(t.mutedInfo && t.mutedInfo.muted);
    if (isYouTubeUrl(t.url)) {
      const cached = ytCache.get(t.id);
      if (!cached && !t.discarded) probeContentScript(t);
      const s = cached && cached.state;
      if (s && s.media) {
        media.push({
          ...base,
          title: s.title || base.title,
          site: 'youtube',
          playing: !!s.playing,
          muted: !!s.muted || tabMuted,
          time: numOrNull(s.time),
          duration: numOrNull(s.duration),
          channel: s.channel || '',
          thumb: s.thumb || null,
        });
        continue;
      }
      if (!s && t.audible) {
        // Content script hasn't reported yet; show what the tab itself says.
        media.push({
          ...base,
          title: base.title.replace(/^\(\d+\)\s*/, '').replace(/ - YouTube( Music)?$/, ''),
          site: 'youtube',
          playing: true,
          muted: tabMuted,
          time: null,
          duration: null,
          channel: '',
          thumb: null,
        });
        continue;
      }
    }
    if (t.audible) {
      media.push({
        ...base,
        site: 'other',
        playing: true,
        muted: tabMuted,
        time: null,
        duration: null,
        channel: '',
        thumb: null,
      });
    }
  }
  for (const id of ytCache.keys()) if (!live.has(id)) ytCache.delete(id);
  for (const id of probedAt.keys()) if (!live.has(id)) probedAt.delete(id);
  media.sort((a, b) => (b.playing - a.playing) || (b.focused - a.focused) || (b.active - a.active));
  return media;
}

let stateTimer = null;
let stateInFlight = null;
let stateAgain = false;

function scheduleState(delay = STATE_DEBOUNCE_MS) {
  clearTimeout(stateTimer);
  stateTimer = setTimeout(sendState, delay);
}

function sendState() {
  if (stateInFlight) {
    stateAgain = true;
    return stateInFlight;
  }
  stateInFlight = (async () => {
    try {
      const [{ id }, browser, media] = await Promise.all([getSettings(), browserName(), buildMedia()]);
      await post('/api/ext/state', { id, browser, version: VERSION, media }, 5000);
      markOk();
      return true;
    } catch (e) {
      markFail(e);
      return false;
    }
  })().finally(() => {
    stateInFlight = null;
    if (stateAgain) {
      stateAgain = false;
      scheduleState();
    }
  });
  return stateInFlight;
}

// ---------------------------------------------------------------- poll loop

let pollRunning = false;
let pollAbort = null;
let pollKicked = false;
let wakeBackoff = null;

function backoffSleep(ms) {
  return new Promise((resolve) => {
    const timer = setTimeout(done, ms);
    function done() {
      clearTimeout(timer);
      wakeBackoff = null;
      resolve();
    }
    wakeBackoff = done;
  });
}

// Abort the current poll (or skip the backoff) so the loop reconnects now.
function kickPoll() {
  pollKicked = true;
  if (pollAbort) pollAbort.abort();
  if (wakeBackoff) wakeBackoff();
  pollLoop();
}

async function pollLoop() {
  if (pollRunning) return;
  pollRunning = true;
  let backoff = BACKOFF_MIN_MS;
  try {
    for (;;) {
      const started = Date.now();
      pollKicked = false;
      pollAbort = new AbortController();
      try {
        const { id } = await getSettings();
        const res = await post('/api/ext/poll', { id }, POLL_TIMEOUT_MS, pollAbort.signal);
        markOk();
        backoff = BACKOFF_MIN_MS;
        const cmds = res && Array.isArray(res.commands) ? res.commands : [];
        for (const c of cmds) runCommand(c);
        // Guard against a server that answers instantly with nothing.
        if (!cmds.length && Date.now() - started < 250) await sleep(1000);
      } catch (e) {
        if (pollKicked) {
          pollKicked = false;
          continue;
        }
        markFail(e);
        await backoffSleep(backoff);
        backoff = Math.min(backoff * 2, BACKOFF_MAX_MS);
      }
    }
  } finally {
    pollRunning = false;
    pollAbort = null;
  }
}

// ---------------------------------------------------------------- commands

async function runCommand(c) {
  const cmd = c && c.cmd;
  const kind = c && c.kind;
  const { id } = await getSettings();
  let reply;
  try {
    const handler = typeof kind === 'string' && Object.prototype.hasOwnProperty.call(HANDLERS, kind) ? HANDLERS[kind] : null;
    if (!handler) throw new Error(`Unknown command: ${kind}`);
    const data = await withTimeout(Promise.resolve().then(() => handler(c)), COMMAND_DEADLINE_MS, 'The browser took too long.');
    reply = { id, cmd, ok: true, data: data || {} };
  } catch (e) {
    reply = { id, cmd, ok: false, error: errText(e) };
  }
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      await post('/api/ext/result', reply, 4000);
      break;
    } catch (_) {
      await sleep(400);
    }
  }
  scheduleState();
}

async function getTab(tab) {
  const id = numOrNull(tab);
  if (id === null) throw new Error('No tab given.');
  try {
    return await api.tabs.get(id);
  } catch (_) {
    throw new Error('That tab is gone.');
  }
}

async function execInTab(tabId, func, args) {
  const results = await api.scripting.executeScript({
    target: { tabId },
    func,
    args: (args || []).map((a) => (a === undefined ? null : a)),
  });
  const r = results && results[0];
  if (!r) throw new Error('The page did not answer.');
  if (r.error) throw new Error(errText(r.error));
  return r.result;
}

async function youtubeSearch(c) {
  const q = String(c.q == null ? '' : c.q).trim();
  if (!q) throw new Error('Nothing to search for.');
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), 6500);
  let html;
  try {
    const res = await fetch(NightfallYT.searchUrl(q), {
      credentials: 'include',
      cache: 'no-store',
      signal: ctrl.signal,
    });
    if (!res.ok) throw new Error(`YouTube answered ${res.status}.`);
    html = await res.text();
  } catch (e) {
    if (ctrl.signal.aborted) throw new Error('YouTube took too long to answer.');
    if (e instanceof TypeError) throw new Error("Can't reach YouTube from this browser.");
    throw e;
  } finally {
    clearTimeout(timer);
  }
  return NightfallYT.parseSearchHtml(html, 20);
}

async function pickYouTubeTab() {
  const tabs = await api.tabs.query({ url: YT_PATTERNS });
  const playing = tabs.find((t) => {
    const s = ytCache.get(t.id);
    return s ? !!(s.state && s.state.playing) : !!t.audible;
  });
  if (playing) return playing;
  const watch = tabs.filter((t) => isWatchUrl(t.url));
  watch.sort((a, b) => (b.lastAccessed || 0) - (a.lastAccessed || 0));
  return watch[0] || null;
}

function waitForLoad(tabId, videoId, until) {
  return new Promise((resolve) => {
    let done = false;
    const finish = (ok) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      api.tabs.onUpdated.removeListener(onUpdated);
      resolve(ok);
    };
    const loaded = (t) => t && t.status === 'complete' && (t.url || '').includes(videoId);
    const onUpdated = (id, info, t) => {
      if (id === tabId && loaded(t)) finish(true);
    };
    const timer = setTimeout(() => finish(false), Math.max(0, until - Date.now()));
    api.tabs.onUpdated.addListener(onUpdated);
    // The tab may have finished before the listener was added.
    sleep(300)
      .then(() => api.tabs.get(tabId))
      .then((t) => { if (loaded(t)) finish(true); })
      .catch(() => finish(false));
  });
}

// Runs inside the YouTube page (isolated world).
async function ensurePlayingInPage(budget) {
  const end = Date.now() + budget;
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const find = () =>
    document.querySelector('#movie_player video.html5-main-video') ||
    document.querySelector('video.html5-main-video') ||
    document.querySelector('#movie_player video');
  let v = find();
  while ((!v || v.readyState === 0) && Date.now() < end) {
    await wait(150);
    v = find();
  }
  if (!v) return false;
  if (v.paused) {
    try {
      await Promise.race([v.play(), wait(800)]);
    } catch (_) {
      // autoplay blocked; reported as playing: false
    }
  }
  const until = Math.min(end, Date.now() + 1200);
  while (v.paused && Date.now() < until) await wait(150);
  return !v.paused;
}

async function youtubePlay(c) {
  const video = String(c.video == null ? '' : c.video).trim();
  if (!/^[A-Za-z0-9_-]{6,20}$/.test(video)) throw new Error('That is not a YouTube video id.');
  const url = `https://www.youtube.com/watch?v=${video}`;
  const deadline = Date.now() + 7000;

  let target = null;
  if (c.tab !== undefined && c.tab !== null) target = await getTab(c.tab);
  if (!target) target = await pickYouTubeTab();

  let tab;
  if (target) {
    tab = await api.tabs.update(target.id, { url, active: true });
  } else {
    let win = null;
    try {
      win = await api.windows.getLastFocused({ windowTypes: ['normal'] });
    } catch (_) {
      win = null;
    }
    if (win && win.type === 'normal') {
      tab = await api.tabs.create({ windowId: win.id, url, active: true });
    } else {
      const w = await api.windows.create({ url, focused: true });
      tab = w.tabs && w.tabs[0];
      if (!tab) throw new Error('Could not open a tab.');
    }
  }

  await waitForLoad(tab.id, video, deadline - 2500);
  let playing = false;
  try {
    playing = !!(await execInTab(tab.id, ensurePlayingInPage, [Math.max(500, deadline - Date.now() - 300)]));
  } catch (_) {
    playing = false;
  }
  const fresh = await api.tabs.get(tab.id).catch(() => tab);
  return { tab: fresh.id, window: fresh.windowId, playing };
}

// Runs inside the YouTube page (isolated world).
async function controlInPage(action, to, by) {
  const music = location.hostname === 'music.youtube.com';
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const v =
    document.querySelector('#movie_player video.html5-main-video') ||
    document.querySelector('video.html5-main-video') ||
    document.querySelector('#movie_player video') ||
    document.querySelector('video');
  if (!v) return { ok: false, error: 'Nothing is playing in that tab.' };

  const visible = (el) => {
    if (!el || el.offsetParent === null || el.disabled) return false;
    if (el.getAttribute('aria-disabled') === 'true') return false;
    const cs = getComputedStyle(el);
    return cs.display !== 'none' && cs.visibility !== 'hidden';
  };
  const click = (selectors) => {
    for (const s of selectors) {
      const el = document.querySelector(s);
      if (visible(el)) {
        el.click();
        return true;
      }
    }
    return false;
  };
  const play = async () => {
    try {
      await Promise.race([v.play(), wait(1500)]);
    } catch (_) {
      // autoplay blocked
    }
  };
  const clampTime = (t) => {
    let max = Number.isFinite(v.duration) ? v.duration : Infinity;
    if (!Number.isFinite(max) && v.seekable && v.seekable.length) max = v.seekable.end(v.seekable.length - 1);
    return Math.max(0, Math.min(t, max));
  };
  const setMuted = async (want) => {
    if (v.muted === want) return;
    if (!music) {
      const btn = document.querySelector('.ytp-mute-button');
      if (btn) {
        btn.click();
        await wait(60);
      }
    }
    if (v.muted !== want) v.muted = want;
  };

  switch (action) {
    case 'play':
      await play();
      break;
    case 'pause':
      v.pause();
      break;
    case 'toggle':
      if (v.paused) await play();
      else v.pause();
      break;
    case 'next':
      if (!click(music ? ['ytmusic-player-bar .next-button', '.next-button'] : ['.ytp-next-button'])) {
        return { ok: false, error: 'There is no next video here.' };
      }
      break;
    case 'previous':
      if (click(music ? ['ytmusic-player-bar .previous-button', '.previous-button'] : ['.ytp-prev-button'])) break;
      if (v.currentTime > 3) v.currentTime = 0;
      else history.back();
      break;
    case 'seek':
      if (to !== null && Number.isFinite(to)) v.currentTime = clampTime(to);
      else if (by !== null && Number.isFinite(by)) v.currentTime = clampTime(v.currentTime + by);
      else return { ok: false, error: 'Seek needs "to" or "by".' };
      break;
    case 'mute':
      await setMuted(true);
      break;
    case 'unmute':
      await setMuted(false);
      break;
    default:
      return { ok: false, error: `Unknown action: ${action}` };
  }
  await wait(80);
  return {
    ok: true,
    state: {
      playing: !v.paused && !v.ended,
      muted: v.muted,
      time: v.currentTime,
      duration: Number.isFinite(v.duration) ? v.duration : null,
    },
  };
}

const CONTROL_ACTIONS = new Set(['play', 'pause', 'toggle', 'next', 'previous', 'seek', 'mute', 'unmute']);

async function control(c) {
  const action = c.action;
  if (!CONTROL_ACTIONS.has(action)) throw new Error(`Unknown action: ${action}`);
  const tab = await getTab(c.tab);
  if (!isYouTubeUrl(tab.url)) {
    if (action === 'mute' || action === 'unmute') {
      await api.tabs.update(tab.id, { muted: action === 'mute' });
      return { muted: action === 'mute' };
    }
    throw new Error('Only mute works on this site.');
  }
  if (action === 'unmute' && tab.mutedInfo && tab.mutedInfo.muted) {
    await api.tabs.update(tab.id, { muted: false });
  }
  const r = await execInTab(tab.id, controlInPage, [action, numOrNull(c.to), numOrNull(c.by)]);
  if (!r || !r.ok) throw new Error((r && r.error) || 'The page did not answer.');
  return r.state;
}

// Runs inside the page: take keyboard focus away from inputs (the YouTube
// search box) and give it to the player, so a real "f" press reaches it.
function blurInPage() {
  const a = document.activeElement;
  if (a && a !== document.body && typeof a.blur === 'function') a.blur();
  const player = document.querySelector('#movie_player');
  if (player && typeof player.focus === 'function') {
    if (!player.hasAttribute('tabindex')) player.setAttribute('tabindex', '-1');
    player.focus({ preventScroll: true });
  }
  return true;
}

async function focus(c) {
  const tab = await getTab(c.tab);
  await api.tabs.update(tab.id, { active: true });
  const win = await api.windows.get(tab.windowId);
  const upd = { focused: true };
  if (win.state === 'minimized') upd.state = 'normal';
  await api.windows.update(win.id, upd);
  let blurred = false;
  try {
    blurred = !!(await execInTab(tab.id, blurInPage, []));
  } catch (_) {
    blurred = false; // e.g. a browser page we can't script
  }
  const fresh = await api.tabs.get(tab.id);
  return { window: fresh.windowId, title: fresh.title || '', blurred };
}

async function fullscreenState(c) {
  const tab = await getTab(c.tab);
  const fullscreen = await execInTab(tab.id, () => document.fullscreenElement != null, []);
  return { fullscreen: !!fullscreen };
}

async function exitFullscreen(c) {
  const tab = await getTab(c.tab);
  const fullscreen = await execInTab(tab.id, async () => {
    if (document.fullscreenElement) {
      try {
        await document.exitFullscreen();
      } catch (_) {
        // already leaving
      }
    }
    return document.fullscreenElement != null;
  }, []);
  return { fullscreen: !!fullscreen };
}

const HANDLERS = {
  youtube_search: youtubeSearch,
  youtube_play: youtubePlay,
  control,
  focus,
  fullscreen_state: fullscreenState,
  exit_fullscreen: exitFullscreen,
};

// ---------------------------------------------------------------- messages

async function popupStatus() {
  pollLoop();
  if (Date.now() - conn.lastOk > 20000) {
    await withTimeout(sendState(), 3000, 'timeout').catch(() => {});
  }
  const [{ port }, browser, media] = await Promise.all([getSettings(), browserName(), buildMedia()]);
  return {
    connected: conn.connected,
    port,
    browser,
    version: VERSION,
    error: conn.lastError,
    media,
  };
}

api.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (!msg || typeof msg !== 'object' || sender.id !== api.runtime.id) return undefined;

  if (msg.type === 'nightfall_yt') {
    if (sender.tab && typeof sender.tab.id === 'number') {
      ytCache.set(sender.tab.id, { state: msg.state || {}, at: Date.now() });
      scheduleState();
    }
    return undefined;
  }

  // Popup-only messages: never from a content script.
  if (sender.tab) return undefined;

  if (msg.type === 'popup_status') {
    popupStatus().then(sendResponse, (e) => sendResponse({ error: errText(e) }));
    return true;
  }
  if (msg.type === 'popup_toggle') {
    control({ tab: msg.tab, action: 'toggle' }).then(
      (data) => sendResponse({ ok: true, data }),
      (e) => sendResponse({ ok: false, error: errText(e) }),
    );
    return true;
  }
  return undefined;
});

// ---------------------------------------------------------------- tab events

api.tabs.onUpdated.addListener((tabId, info, tab) => {
  if (info.url !== undefined && !isYouTubeUrl(info.url)) {
    ytCache.delete(tabId);
    probedAt.delete(tabId);
  }
  if (
    info.audible !== undefined ||
    info.mutedInfo !== undefined ||
    info.title !== undefined ||
    info.url !== undefined ||
    info.status === 'complete' ||
    info.discarded !== undefined
  ) {
    const relevant =
      info.audible !== undefined ||
      ytCache.has(tabId) ||
      (tab && (isYouTubeUrl(tab.url) || tab.audible));
    if (relevant) {
      scheduleState();
    }
  }
});
api.tabs.onRemoved.addListener((tabId) => {
  const had = ytCache.delete(tabId);
  probedAt.delete(tabId);
  if (had) scheduleState();
  else scheduleState(1000);
});
api.tabs.onActivated.addListener(() => scheduleState());
api.tabs.onAttached.addListener(() => scheduleState());
api.windows.onFocusChanged.addListener(() => scheduleState());

if (api.permissions && api.permissions.onAdded) {
  api.permissions.onAdded.addListener(() => {
    injectIntoYouTubeTabs();
    kickPoll();
    scheduleState(0);
  });
}

// ---------------------------------------------------------------- lifetime

function start() {
  pollLoop();
  scheduleState(500);
}

api.runtime.onInstalled.addListener(() => {
  injectIntoYouTubeTabs();
  start();
});
api.runtime.onStartup.addListener(() => {
  injectIntoYouTubeTabs();
  start();
});

api.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name !== ALARM) return;
  pollLoop(); // no-op when it is already running
  scheduleState(0);
});

(async () => {
  try {
    const existing = await api.alarms.get(ALARM);
    if (!existing) await api.alarms.create(ALARM, { periodInMinutes: 0.5 });
  } catch (_) {
    // alarms unavailable; the intervals below still run while we are alive
  }
})();

// A trivial extension API call every 20 s keeps the MV3 service worker alive.
setInterval(() => {
  try {
    const p = api.runtime.getPlatformInfo();
    if (p && p.catch) p.catch(() => {});
  } catch (_) {
    // ignore
  }
}, KEEPALIVE_MS);
setInterval(() => scheduleState(0), HEARTBEAT_MS);

start();
