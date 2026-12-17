import { createScene } from './scene.js';
import { SCENES, sceneById } from './scenes/index.js';
import { setupControls } from './controls.js';

const $ = (s) => document.querySelector(s);
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;

// ---------- Home-screen app height ----------
// iOS home-screen apps can report a layout viewport a strip shorter than the screen, which
// leaves a gap at the bottom. Size the page to the full screen there (screen.* never swaps on
// rotation, so landscape height is screen.width). Only iOS (navigator.standalone), and only
// when the gap is a strip: Android counts its own bars in screen.height, and an iPad window
// in Split View or Stage Manager is meant to be shorter than the screen.
function syncAppHeight() {
  const root = document.documentElement;
  if (!navigator.standalone) return root.style.removeProperty('--app-h');
  const portrait = matchMedia('(orientation: portrait)').matches;
  const full = portrait ? screen.height : screen.width;
  const gap = full - window.innerHeight;
  if (gap <= 0 || gap > 140) return root.style.removeProperty('--app-h');
  root.style.setProperty('--app-h', `${full}px`);
}
syncAppHeight();
for (const ev of ['resize', 'orientationchange', 'pageshow']) window.addEventListener(ev, syncAppHeight);
window.visualViewport?.addEventListener('resize', syncAppHeight);
requestAnimationFrame(() => requestAnimationFrame(syncAppHeight));

// The scene you picked last time on this device (?scene= overrides it).
const SCENE_KEY = 'nightfall.scene';
const savedScene = () => { try { return localStorage.getItem(SCENE_KEY); } catch { return null; } };
let sceneId = sceneById(new URLSearchParams(location.search).get('scene') || savedScene()).id;

let scene = null;
try {
  scene = await createScene($('#sky'), { reducedMotion, sceneId });
} catch (err) {
  console.warn('WebGL unavailable, using a flat sky', err);
  document.body.style.background = 'radial-gradient(120% 70% at 50% 100%, #1d1a3f, #05060f)';
}
const sceneDo = (fn) => scene && fn(scene);

const ui = {
  host: $('#host'), hostName: $('#hostName'), clock: $('#clock'), line: $('#line'),
  panel: $('#panel'), slider: $('#slider'), knob: $('#knob'), sliderLabel: $('#sliderLabel'),
  countdown: $('#countdown'), message: $('#message'), nightSub: $('#nightSub'),
};

let controls = null;       // sound, media and screens mode (controls.js), set up below

const state = {
  mode: 'idle',           // idle | pending | night
  delay: 0,
  host: 'your PC',
  skew: 0,                // server clock minus ours, seconds
  pending: null,
  dryRun: false,
  busy: false,
};

// ---------- Clock ----------
const timeFmt = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });

function renderClock() {
  const now = new Date();
  const parts = timeFmt.formatToParts(now);
  const main = parts.filter((p) => p.type !== 'dayPeriod').map((p) => p.value).join('').trim();
  const period = parts.find((p) => p.type === 'dayPeriod');
  ui.clock.innerHTML = period ? `${main}<small>${period.value}</small>` : main;
  const h = now.getHours();
  ui.line.textContent =
    h < 5 ? 'It’s late. Let the screens sleep.'
    : h < 18 ? 'Rest your eyes for a while.'
    : h < 21 ? 'Wind down when you’re ready.'
    : 'Let the screens sleep.';
}
renderClock();
setInterval(renderClock, 1000);

// ---------- Layout hook: the hills sit just above the controls ----------
// (A phone on its side puts the controls in a side column, so the land stays low.)
const phoneLandscape = matchMedia('(orientation: landscape) and (max-height: 520px) and (min-aspect-ratio: 3/2)');
function syncGround() {
  if (phoneLandscape.matches) return sceneDo((s) => s.setGround(0.8));
  // The tallest of the views that share the panel, plus the sound strip, leaving out the
  // sheets: they are passing overlays, and framing the land above them would lift the horizon
  // for good.
  const views = ui.panel.querySelectorAll(':scope > .view:not(.view-scenes):not(.sheet), :scope > .strip:not([hidden])');
  const top = Math.min(...[...views].map((v) => v.getBoundingClientRect().top));
  const h = document.getElementById('sky').clientHeight || document.body.clientHeight || window.innerHeight;
  sceneDo((s) => s.setGround(Math.max(0.45, Math.min(0.85, top / h))));
}
phoneLandscape.addEventListener('change', syncGround);
new ResizeObserver(syncGround).observe(ui.panel);
window.addEventListener('resize', syncGround);

// ---------- API ----------
async function api(path, body) {
  const res = await fetch(path, {
    method: body ? 'POST' : 'GET',
    headers: body ? { 'Content-Type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined,
    cache: 'no-store',
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error || `The PC answered ${res.status}.`);
  return data;
}

function say(text, tone = '') {
  ui.message.textContent = text;
  ui.message.dataset.tone = tone;
}

function setOnline(ok) {
  ui.host.dataset.state = ok ? 'online' : 'offline';
  ui.hostName.textContent = ok ? state.host : `Can’t reach ${state.host}`;
}

// ---------- Modes ----------
function setMode(mode) {
  if (state.mode === mode) return;
  state.mode = mode;
  document.body.dataset.mode = mode;
  if (mode !== 'idle' && document.body.dataset.sheet !== 'media') openSheet(null);
  sceneDo((s) => s.setNight(mode === 'night'));
  if (mode === 'idle') sceneDo((s) => s.setLamp(1));
  if (mode === 'night') {
    sceneDo((s) => s.setLamp(0));
    showNightText();
  }
  resetSlider(false);
}

// What bedtime did (or will do) to the screens: the server's record, else this phone's choice.
let lastScreens = null;
function screensNow() {
  const mine = controls.screens();
  if (state.pending?.mode) return { mode: state.pending.mode, scene: state.pending.scene || mine.scene };
  if (lastScreens?.mode) return lastScreens;
  return mine;
}
function showNightText() {
  const { mode, scene } = screensNow();
  ui.nightSub.textContent = state.dryRun
    ? `Test mode: the screens on ${state.host} stayed as they were.`
    : controls.words(mode, scene).night(state.host);
}

function applyStatus(s) {
  state.host = s.host || state.host;
  state.dryRun = !!s.dry_run;
  state.skew = s.now - Date.now() / 1000;
  setOnline(true);
  if (s.last?.mode) lastScreens = { mode: s.last.mode, scene: s.last.scene };
  controls.apply(s);
  if (s.pending) {
    state.pending = s.pending;
    const { mode, scene } = screensNow();
    $('#pendingLabel').textContent = controls.words(mode, scene).pending;
    if (state.mode !== 'night') setMode('pending');
  } else {
    const wasPending = state.mode === 'pending';
    state.pending = null;
    if (wasPending) setMode(s.last?.action === 'dim' ? 'night' : 'idle');
  }
  tickCountdown();
}

async function refresh() {
  try {
    applyStatus(await api('/api/status'));
  } catch {
    setOnline(false);
  }
}

async function run(path, body, after) {
  if (state.busy) return;
  state.busy = true;
  try {
    const s = await api(path, body);
    after?.(s);
    applyStatus(s);
  } catch (err) {
    setOnline(false);
    if (state.mode !== 'idle') setMode('idle');
    say(err instanceof TypeError ? `Can’t reach ${state.host}. Check that Nightfall is running on it.` : err.message, 'error');
    resetSlider(true);
  } finally {
    state.busy = false;
  }
}

function turnOff(delay) {
  const { mode, scene } = controls.screens();
  const body = { delay, mode, ...(mode === 'scene' ? { scene } : {}) };
  lastScreens = { mode, scene };
  if (delay === 0) {
    setMode('night');
    run('/api/dim', body);
  } else {
    run('/api/dim', body, () => {
      const at = timeFmt.format(new Date(Date.now() + delay * 1000));
      say(controls.words(mode, scene).at(at));
    });
  }
}

// ---------- Scenes ----------
const sceneList = $('#sceneList');
const sceneName = $('#sceneName');
const sceneButtons = SCENES.map((s) => {
  const b = document.createElement('button');
  b.setAttribute('role', 'radio');
  b.dataset.scene = s.id;
  b.innerHTML = `<span class="name"></span><span class="desc"></span>
    <svg class="tick" viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>`;
  b.querySelector('.name').textContent = s.name;
  b.querySelector('.desc').textContent = s.line;
  b.addEventListener('click', () => pickScene(s.id));
  sceneList.appendChild(b);
  return b;
});
function showScene(id) {
  sceneButtons.forEach((b) => {
    const on = b.dataset.scene === id;
    b.setAttribute('aria-checked', String(on));
    b.tabIndex = on ? 0 : -1;
  });
  sceneName.textContent = sceneById(id).name;
}
function pickScene(id) {
  if (id === sceneId) return;
  sceneId = id;
  showScene(id);
  try { localStorage.setItem(SCENE_KEY, id); } catch { /* private mode: just this visit */ }
  sceneDo((s) => s.setScene(id));
}
// One sheet at a time takes the panel's place: scenes (this phone's sky), screens (what
// bedtime does to the PC's monitors) or media.
const sheetOpener = { scenes: '#sceneBtn', screens: '#modeBtn', media: '#strip .strip-text' };
function openSheet(name) {
  const was = document.body.dataset.sheet;
  if (name) document.body.dataset.sheet = name;
  else delete document.body.dataset.sheet;
  if (name === 'scenes') sceneButtons.find((b) => b.getAttribute('aria-checked') === 'true')?.focus({ preventScroll: true });
  else if (name) document.querySelector(`.view-${name} [aria-checked="true"], .view-${name} [aria-selected="true"]`)?.focus({ preventScroll: true });
  else if (was && document.activeElement?.closest('.view')) $(sheetOpener[was])?.focus({ preventScroll: true });
  if (name) controls.onSheet(name);
  if (!name) refreshSlider();
}
const openScenes = (open) => openSheet(open ? 'scenes' : null);
sceneList.addEventListener('keydown', (e) => {
  const step = e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1 : e.key === 'ArrowUp' || e.key === 'ArrowLeft' ? -1 : 0;
  if (!step) return;
  e.preventDefault();
  const i = SCENES.findIndex((s) => s.id === sceneId);
  const next = sceneButtons[(i + step + SCENES.length) % SCENES.length];
  next.focus();
  pickScene(next.dataset.scene);
});
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && document.body.dataset.sheet) openSheet(null); });
showScene(sceneId);
if (SCENES.length < 2 || !scene) $('#sceneBtn').hidden = true;
// Chrome on Android installs the app only over https, which needs the phone to trust this PC
// first; setup.html walks through that.
if (/Android/.test(navigator.userAgent) && location.protocol === 'http:' && !matchMedia('(display-mode: standalone)').matches) {
  $('#installLink').hidden = false;
}

// The screens just came on: a warm glow rises from the horizon and the line under the clock
// says so for a few seconds.
let wokeTimer = 0;
function showWoke() {
  $('#wokeText').textContent = state.dryRun ? 'Test mode: screens unchanged' : 'Screens awake';
  const body = document.body;
  body.classList.remove('just-woke');
  void body.offsetWidth; // restart the animations when woken twice in a row
  body.classList.add('just-woke');
  clearTimeout(wokeTimer);
  wokeTimer = setTimeout(() => body.classList.remove('just-woke'), 4200);
}

const actions = {
  wake: () => run('/api/wake', {}, () => { setMode('idle'); say(''); showWoke(); }),
  cancel: () => run('/api/cancel', {}, () => { setMode('idle'); say('Timer cancelled.'); }),
  now: () => turnOff(0),
  done: () => { setMode('idle'); say(''); },
  scenes: () => openScenes(true),
  closeScenes: () => openScenes(false),
  closeSheet: () => openSheet(null),
};
controls = setupControls({ api, openSheet, refresh });
Object.assign(actions, controls.actions);
document.addEventListener('click', (e) => {
  const btn = e.target.closest('[data-action]');
  if (btn && !btn.disabled) actions[btn.dataset.action]?.();
});

// ---------- Countdown ----------
function tickCountdown() {
  if (state.mode !== 'pending' || !state.pending) return;
  const remaining = Math.max(0, state.pending.fire_at - (Date.now() / 1000 + state.skew));
  const m = Math.floor(remaining / 60), s = Math.floor(remaining % 60);
  ui.countdown.textContent = `${m}:${String(s).padStart(2, '0')}`;
  // The cabin lamp burns down with the timer.
  sceneDo((sc) => sc.setLamp(0.15 + 0.85 * (remaining / Math.max(1, state.pending.total))));
  if (remaining <= 0) {
    state.pending = null;
    setMode('night');
    setTimeout(refresh, 1500);
  }
}
setInterval(tickCountdown, 250);

// ---------- When ----------
const choices = [...document.querySelectorAll('.when [role="radio"]')];
function choose(btn) {
  choices.forEach((b) => b.setAttribute('aria-checked', String(b === btn)));
  state.delay = Number(btn.dataset.delay);
  refreshSlider();
}
function refreshSlider() {
  const btn = choices.find((b) => b.getAttribute('aria-checked') === 'true');
  if (!btn || !controls) return;
  const w = controls.words();
  const when = btn.textContent.trim();
  ui.sliderLabel.textContent = state.delay === 0 ? w.slide : w.slideIn(when);
  ui.knob.setAttribute('aria-label', ui.sliderLabel.textContent.replace(/^Slide to /, '').replace(/^./, (c) => c.toUpperCase()));
}
refreshSlider();
choices.forEach((b, i) => {
  b.tabIndex = b.getAttribute('aria-checked') === 'true' ? 0 : -1;
  b.addEventListener('click', () => choose(b));
  b.addEventListener('keydown', (e) => {
    const step = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
    if (!step) return;
    const next = choices[(i + step + choices.length) % choices.length];
    choices.forEach((c) => (c.tabIndex = c === next ? 0 : -1));
    next.focus();
    choose(next);
  });
});

// ---------- Slider ----------
let drag = null;
const maxX = () => ui.slider.clientWidth - ui.knob.offsetWidth - 12;

function setSlider(x) {
  const p = Math.max(0, Math.min(1, x / maxX()));
  ui.slider.style.setProperty('--x', `${p * maxX()}px`);
  ui.slider.style.setProperty('--p', p);
  if (state.mode === 'idle') sceneDo((s) => s.setLamp(1 - 0.75 * p));   // drag dims the lamp
  return p;
}

function resetSlider(animate) {
  ui.slider.classList.toggle('springing', animate);
  setSlider(0);
  if (animate) setTimeout(() => ui.slider.classList.remove('springing'), 500);
}

function complete() {
  ui.slider.classList.add('springing');
  setSlider(maxX());
  setTimeout(() => turnOff(state.delay), 220);
}

ui.knob.addEventListener('pointerdown', (e) => {
  if (state.busy) return;
  ui.slider.classList.remove('springing');
  ui.knob.setPointerCapture(e.pointerId);
  drag = { start: e.clientX, p: 0 };
});
ui.knob.addEventListener('pointermove', (e) => {
  if (drag) drag.p = setSlider(e.clientX - drag.start);
});
const release = () => {
  if (!drag) return;
  const done = drag.p > 0.9;
  drag = null;
  done ? complete() : resetSlider(true);
};
ui.knob.addEventListener('pointerup', release);
ui.knob.addEventListener('pointercancel', release);
ui.knob.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); complete(); }
});

// ---------- Parallax: drag the sky, or move the mouse ----------
let sky = null;
const canvas = $('#sky');
canvas.addEventListener('pointerdown', (e) => { sky = { x: e.clientX, y: e.clientY }; });
window.addEventListener('pointerup', () => { sky = null; });
window.addEventListener('pointermove', (e) => {
  if (e.pointerType === 'mouse' && !sky) {
    sceneDo((s) => s.setParallax((e.clientX / innerWidth - 0.5) * 1.2, (0.5 - e.clientY / innerHeight) * 0.6));
  } else if (sky) {
    sceneDo((s) => s.setParallax(((e.clientX - sky.x) / innerWidth) * 2.4, 0));
  }
});

// ---------- Keep in sync with other devices ----------
refresh();
setInterval(() => { if (!document.hidden) refresh(); }, 4000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) refresh(); });
