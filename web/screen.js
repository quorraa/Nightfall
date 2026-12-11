import { screenSceneById } from './screens/index.js';

// ---------------------------------------------------------------------------------------------
// A full-screen sleep window. Nightfall opens one per monitor at
//   /screen.html?scene=ID&monitor=N[&dim=0.05..1]
// and shows a calm, dark, slowly moving picture instead of turning the screens off. Like a
// screensaver, input (after a 2 s grace) asks Nightfall to stop and fades to black; so does
// /api/status reporting screen_scene: null. Debug: ?hz=60 (default 30 fps), ?seed=N.
//
// Two kinds of scene: the phone's worlds (lake, coast, dunes) run through scene.js in its
// lights-out state; the screen-only ones (screens/*.js) are lighter full-screen pictures that
// share the phone's post pass (bloom, tone mapping, dither) through the runner below.
// ---------------------------------------------------------------------------------------------

const q = new URLSearchParams(location.search);
const monitor = q.get('monitor') || '0';
document.title = `Nightfall screen ${monitor}`;

const def = screenSceneById(q.get('scene'));
const dimQ = parseFloat(q.get('dim'));
const dim = Number.isFinite(dimQ) ? Math.min(1, Math.max(0.05, dimQ)) : 0.6;
const hz = q.get('hz') === '60' ? 60 : 30;
const MAX_DPR = 1.25;
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;

const stage = document.getElementById('stage');
const canvas = document.getElementById('screen');

// The phone's worlds, reframed for a wide monitor with no UI over the ground. lamp: how much of
// the scene's lamp stays lit (the lighthouse keeps a soft beam turning; the cabin and tent are
// dark). ground: where the phone's panel would start; higher puts the horizon lower.
const PHONE = {
  lake: { lamp: 0, ground: 0.78 },
  coast: { lamp: 0.5, ground: 0.78 },
  dunes: { lamp: 0, ground: 0.8 },
};
const OWN = {
  aurora: () => import('./screens/aurora.js'),
  embers: () => import('./screens/embers.js'),
  abyss: () => import('./screens/abyss.js'),
  rain: () => import('./screens/rain.js'),
};

let ctrl = null;          // { halt(), resume() } of whatever is drawing
let woken = false, dark = false;

// ---------- Fades ----------
function fadeTo(opacity, seconds) {
  const el = ctrl ? stage : document.getElementById('fallback');
  el.style.transition = `opacity ${seconds}s ease`;
  el.style.opacity = String(opacity);
}
let haltTimer = 0;
function goDark(seconds) {
  if (dark) return;
  dark = true;
  fadeTo(0, seconds);
  clearTimeout(haltTimer);
  // Once black there's nothing to draw; stop using the GPU.
  haltTimer = setTimeout(() => ctrl?.halt(), seconds * 1000 + 100);
}
function comeBack() {
  if (!dark || woken) return;
  dark = false;
  clearTimeout(haltTimer);
  ctrl?.resume();
  fadeTo(1, 3);
}

// ---------- Wake (like a screensaver) ----------
const t0 = performance.now();
const GRACE = 2000;
let moved = 0, lastX = null, lastY = null;
function wake() {
  if (woken || performance.now() - t0 < GRACE) return;
  woken = true;
  goDark(0.5);
  fetch('/api/screens/stop', {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}', keepalive: true,
  }).catch(() => {});
}
for (const type of ['keydown', 'mousedown', 'wheel', 'touchstart']) {
  addEventListener(type, wake, { passive: true, capture: true });
}
addEventListener('mousemove', (e) => {
  if (performance.now() - t0 < GRACE) { lastX = e.screenX; lastY = e.screenY; return; }
  if (lastX !== null) moved += Math.hypot(e.screenX - lastX, e.screenY - lastY);
  lastX = e.screenX; lastY = e.screenY;
  if (moved > 8) wake();
}, { passive: true, capture: true });
addEventListener('contextmenu', (e) => e.preventDefault());

// ---------- Nightfall says the screens are done ----------
setInterval(async () => {
  try {
    const r = await fetch('/api/status', { cache: 'no-store' });
    if (!r.ok) return;
    const s = await r.json();
    if (!s || typeof s !== 'object' || !('screen_scene' in s)) return;
    if (s.screen_scene === null) goDark(1.5);
    else comeBack();
  } catch { /* offline or not Nightfall: keep showing the picture */ }
}, 5000);

// ---------- Screen-only scenes ----------
// A scene module exports create({ renderer, post, seed, reducedMotion }) returning
//   { scene, camera, budget (pixels at full quality), look?: { exposure, purkinje },
//     setSize(w, h), update(t, dt), dispose?() }
// It draws linear HDR into post.sceneRT; post does bloom, exposure, tone mapping and dither.
async function runOwn(load) {
  const THREE = await import('./vendor/three.module.min.js');
  const { createPost } = await import('./gl/post.js');
  const gl = canvas.getContext('webgl2', {
    antialias: false, alpha: false, depth: false, stencil: false, powerPreference: 'high-performance',
  });
  if (!gl) throw new Error('WebGL2 unavailable');
  const renderer = new THREE.WebGLRenderer({ canvas, context: gl, antialias: false, alpha: false, depth: false, stencil: false });
  renderer.toneMapping = THREE.NoToneMapping;
  renderer.outputColorSpace = THREE.LinearSRGBColorSpace;
  renderer.setClearColor(0x000000, 1);
  const post = createPost(renderer, { msaa: 0 });
  post.uniforms.uFade.value = dim;

  const mod = await load();
  const seed = (+q.get('seed') || 0) + (+monitor || 0);
  const sc = mod.create({ renderer, post, seed, reducedMotion });
  post.uniforms.uExposure.value = sc.look?.exposure ?? 1.25;
  post.uniforms.uPurkinje.value = sc.look?.purkinje ?? 0.3;

  let quality = 1, bufW = 1, bufH = 1;
  function resize() {
    const cssW = Math.max(1, innerWidth), cssH = Math.max(1, innerHeight);
    const dpr = Math.min(devicePixelRatio || 1, MAX_DPR);
    const px = cssW * cssH * dpr * dpr;
    const k = Math.min(1, Math.sqrt((sc.budget * quality) / px));
    bufW = Math.max(1, Math.round(cssW * dpr * k));
    bufH = Math.max(1, Math.round(cssH * dpr * k));
    renderer.setPixelRatio(1);
    renderer.setSize(bufW, bufH, false);
    post.setSize(bufW, bufH);
    sc.setSize(bufW, bufH);
  }
  addEventListener('resize', resize);
  resize();

  function draw() {
    renderer.setRenderTarget(post.sceneRT);
    renderer.clear();
    renderer.render(sc.scene, sc.camera);
    post.render();
  }

  // Seconds since the scene began. Starting a little in gives particles time to fill the frame.
  let t = 20, raf = 0, lastDraw = 0, ema = 1000 / hz, slow = 0, halted = false, frames = 0;
  const interval = 1000 / hz;
  function tick(now) {
    raf = requestAnimationFrame(tick);
    if (lastDraw && now - lastDraw < interval - 2.5) return;
    const dt = lastDraw ? Math.min(0.1, (now - lastDraw) / 1000) : 1 / hz;
    if (lastDraw) {
      // If frames come late for a few seconds (several big monitors on one GPU), draw fewer pixels.
      ema += (now - lastDraw - ema) * 0.05;
      slow = ema > interval * 1.35 ? slow + dt : 0;
      if (slow > 4 && quality > 0.3) { quality *= 0.8; slow = 0; ema = interval; resize(); }
    }
    lastDraw = now;
    t += dt;
    sc.update(t, dt);
    draw();
    frames++;
  }
  function start() { if (!raf && !halted) { lastDraw = 0; raf = requestAnimationFrame(tick); } }
  function stop() { cancelAnimationFrame(raf); raf = 0; }
  document.addEventListener('visibilitychange', () => (document.hidden ? stop() : start()));
  canvas.addEventListener('webglcontextlost', (e) => { e.preventDefault(); stop(); });
  canvas.addEventListener('webglcontextrestored', () => location.reload());

  sc.update(t, 0);
  renderer.compile(sc.scene, sc.camera);
  draw();
  if (!document.hidden) start();
  window.nightfallScreen = {
    renderer, post, scene: sc,
    get size() { return [bufW, bufH, quality]; },
    get frames() { return frames; },
    get running() { return !!raf; },
  };
  return { halt() { halted = true; stop(); }, resume() { halted = false; start(); } };
}

// ---------- Start ----------
async function main() {
  try {
    if (PHONE[def.id]) {
      const { createScene } = await import('./scene.js');
      const p = PHONE[def.id];
      ctrl = await createScene(canvas, {
        reducedMotion, sceneId: def.id,
        screen: { dim, lamp: p.lamp, ground: p.ground, budget: 2.2e6, maxDpr: MAX_DPR },
      });
    } else {
      ctrl = await runOwn(OWN[def.id]);
    }
  } catch (err) {
    console.error('screen scene failed; showing a plain gradient', err);
    ctrl = null;
    document.body.classList.add('no-gl');
  }
  if (!dark) requestAnimationFrame(() => fadeTo(1, 3));
}
main();
