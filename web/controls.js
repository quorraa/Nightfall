// Sound, media (Spotify, YouTube in the browser helpers) and the screens' bedtime mode.
// app.js owns the page; this module owns the strip, the media sheet and the screens sheet.
import { SCREEN_SCENES, screenSceneById } from './screens/index.js';

const $ = (s) => document.querySelector(s);
const timeFmt = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });

export function setupControls({ api, openSheet, refresh }) {
  let status = null;

  // ---------- Small helpers ----------
  const el = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  };
  const hint = (node, text, tone = '') => { node.textContent = text || ''; node.dataset.tone = tone; };
  async function send(path, body, { quiet = false, hintNode = null } = {}) {
    try {
      const data = await api(path, body);
      if (data && 'sound' in data && 'host' in data) apply(data);
      return data;
    } catch (err) {
      const text = err instanceof TypeError ? 'Can’t reach the PC.' : err.message;
      if (hintNode) hint(hintNode, text, 'error');
      else if (!quiet) hint($('#fadeHint'), text, 'error');
      return null;
    }
  }

  // ---------- Screens mode ----------
  const MODE_KEY = 'nightfall.screens';
  const load = () => { try { return JSON.parse(localStorage.getItem(MODE_KEY)) || {}; } catch { return {}; } };
  let screens = { mode: 'off', scene: SCREEN_SCENES[0]?.id, ...load() };
  if (!['off', 'dim', 'scene'].includes(screens.mode)) screens.mode = 'off';
  screens.scene = screenSceneById(screens.scene).id;

  const modeButtons = [...document.querySelectorAll('#modeList [role="radio"]')];
  const sceneChips = $('#screenSceneList');
  const chipButtons = SCREEN_SCENES.map((s) => {
    const b = el('button', '', s.name);
    b.setAttribute('role', 'radio');
    b.dataset.scene = s.id;
    b.title = s.line;
    b.addEventListener('click', () => { screens.scene = s.id; saveScreens(); });
    sceneChips.appendChild(b);
    return b;
  });
  modeButtons.forEach((b) => b.addEventListener('click', () => { screens.mode = b.dataset.mode; saveScreens(); }));
  $('#previewBtn')?.remove();

  function saveScreens() {
    try { localStorage.setItem(MODE_KEY, JSON.stringify(screens)); } catch { /* this visit only */ }
    showScreens();
  }
  function modeLabel() {
    if (screens.mode === 'dim') return 'Dim';
    if (screens.mode === 'scene') return screenSceneById(screens.scene).name;
    return 'Turn off';
  }
  function showScreens() {
    modeButtons.forEach((b) => {
      const on = b.dataset.mode === screens.mode;
      b.setAttribute('aria-checked', String(on));
      b.tabIndex = on ? 0 : -1;
    });
    chipButtons.forEach((b) => b.setAttribute('aria-checked', String(b.dataset.scene === screens.scene)));
    sceneChips.hidden = screens.mode !== 'scene';
    $('#sceneModeDesc').textContent = screens.mode === 'scene'
      ? screenSceneById(screens.scene).line
      : 'A slow night scene on every screen';
    $('#modeName').textContent = modeLabel();
  }
  showScreens();

  // The words the rest of the page uses for what bedtime does to the screens.
  const words = (mode = screens.mode, scene = screens.scene) => ({
    slide: mode === 'dim' ? 'Slide to dim the screens' : mode === 'scene' ? `Slide to show ${screenSceneById(scene).name}` : 'Slide to turn off the screens',
    slideIn: (when) => mode === 'dim' ? `Slide to dim in ${when}` : mode === 'scene' ? `Slide to show it in ${when}` : `Slide to turn off in ${when}`,
    pending: mode === 'dim' ? 'Screens dim in' : mode === 'scene' ? `${screenSceneById(scene).name} starts in` : 'Screens turn off in',
    at: (t) => mode === 'dim' ? `Screens dim at ${t}.` : mode === 'scene' ? `${screenSceneById(scene).name} starts at ${t}.` : `Screens turn off at ${t}.`,
    night: (host) => mode === 'dim' ? `The screens on ${host} are dimmed.`
      : mode === 'scene' ? `${host} is showing ${screenSceneById(scene).name}.`
      : `The screens on ${host} are off.`,
  });

  // ---------- Sound strip and Playing tab ----------
  const strip = $('#strip');
  const volume = $('#volume');
  let volumeHeld = 0;        // ignore the PC's volume until this time (we just moved it)
  let volumeTimer = 0;

  function showVolume(v) {
    volume.value = v;
    volume.style.setProperty('--fill', `${v}%`);
    $('#volNum').textContent = v;
  }
  volume.addEventListener('input', () => {
    const v = Number(volume.value);
    showVolume(v);
    volumeHeld = Date.now() + 2500;
    clearTimeout(volumeTimer);
    volumeTimer = setTimeout(() => send('/api/sound', { volume: v }, { quiet: true }), 120);
  });

  const media = (action) => send('/api/sound', { action });
  const fadeChoices = [...document.querySelectorAll('#fadeChoices [role="radio"]')];
  fadeChoices.forEach((b) => b.addEventListener('click', () => {
    const d = Number(b.dataset.fade);
    if (d === 0) send('/api/fade/cancel', {});
    else send('/api/fade', { delay: d });
  }));

  function fadeText(snd) {
    const f = snd.fade;
    if (f?.fading) return 'Sound is fading out…';
    if (f && f.at) return `Sound off at ${timeFmt.format(new Date(f.at * 1000))}${f.with_screens ? ', with the screens' : ''}.`;
    if (snd.with_screens) return 'Sound fades out when the screens go dark.';
    return '';
  }

  function showSound(snd) {
    strip.hidden = !snd.available;
    const sess = snd.session;
    const playing = !!sess?.playing;
    for (const b of [$('#stripPlay'), $('#npPlay')]) {
      b.dataset.playing = String(playing);
      b.disabled = !sess;
      b.setAttribute('aria-label', playing ? 'Pause' : 'Play');
    }
    $('#stripNext').disabled = !sess?.can_next;
    $('#npNext').disabled = !sess?.can_next;
    $('#npPrev').disabled = !sess?.can_previous;
    $('#stripTitle').textContent = sess?.title || (sess ? sess.app : 'Nothing playing');
    const by = [sess?.artist, sess?.app].filter(Boolean).join(' · ');
    $('#stripSub').textContent = fadeText(snd) && !snd.fade?.fading && snd.fade ? fadeText(snd) : (by || 'Sound');
    $('#npTitle').textContent = sess?.title || (sess ? sess.app : 'Nothing playing');
    $('#npSub').textContent = by;
    if (Date.now() > volumeHeld) showVolume(snd.volume);
    const mute = $('#muteBtn');
    mute.dataset.muted = String(!!snd.muted);
    mute.setAttribute('aria-label', snd.muted ? 'Unmute' : 'Mute');
    const ws = $('#withScreens');
    ws.setAttribute('aria-checked', String(!!snd.with_screens));
    $('#fadeChoices').hidden = !!snd.with_screens;
    const at = snd.fade && !snd.fade.with_screens ? snd.fade : null;
    fadeChoices.forEach((b) => {
      const d = Number(b.dataset.fade);
      b.setAttribute('aria-checked', String(d === 0 ? !at : false));
    });
    const h = $('#fadeHint');
    if (h.dataset.tone !== 'error' || Date.now() > (h._until || 0)) hint(h, fadeText(snd));
  }

  // ---------- What's playing in the browsers ----------
  const MAX_KEY = 'nightfall.moveMaximized';
  let moveMaximized = (() => { try { return localStorage.getItem(MAX_KEY) !== 'false'; } catch { return true; } })();
  const fmtTime = (s) => {
    if (s == null) return '';
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = String(Math.floor(s % 60)).padStart(2, '0');
    return h ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`;
  };

  // Rebuilt only when something it shows changed, so a tap never lands on a button that was
  // just replaced. The play position is left out of that test: it ticks on every poll.
  let bmKey = '';
  let bmNote = '';
  // tab -> time until which polls leave its seek bar alone (being dragged, or just moved)
  const seekHold = new Map();
  const timeText = (t, d) => (d ? ` · ${fmtTime(t)} / ${fmtTime(d)}` : '');
  function showPosition(card, time, duration) {
    const label = card.querySelector('.bm-time');
    if (label) label.textContent = timeText(time, duration);
    const bar = card.querySelector('.bm-seek input');
    if (bar && duration) {
      bar.max = String(Math.max(1, Math.floor(duration)));
      bar.value = String(Math.floor(time || 0));
      bar.style.setProperty('--fill', `${Math.min(100, ((time || 0) / duration) * 100)}%`);
    }
  }
  // [-5s] ----o------ [+5s] under a video: drag to a time, or step five seconds either way.
  function seekBar(m, call) {
    const wrap = el('div', 'bm-seek');
    const card = () => wrap.closest('.bm');
    const hold = () => seekHold.set(m.tab, Date.now() + 2500);
    let at = m.time || 0;
    const bar = el('input');
    bar.type = 'range';
    bar.min = '0';
    bar.step = '1';
    bar.setAttribute('aria-label', 'Position');
    const jump = (by) => {
      const btn = el('button', 'round small', by < 0 ? `−${-by}s` : `+${by}s`);
      btn.setAttribute('aria-label', by < 0 ? `Back ${-by} seconds` : `Forward ${by} seconds`);
      btn.addEventListener('click', () => {
        hold();
        at = Math.max(0, Math.min(m.duration, Number(bar.value) + by));
        showPosition(card(), at, m.duration);
        call('/api/browser/control', { action: 'seek', by });
      });
      return btn;
    };
    bar.addEventListener('input', () => {
      hold();
      showPosition(card(), Number(bar.value), m.duration);
    });
    bar.addEventListener('change', () => {
      hold();
      call('/api/browser/control', { action: 'seek', to: Number(bar.value) });
    });
    wrap.append(jump(-5), bar, jump(5));
    bar.max = String(Math.max(1, Math.floor(m.duration)));
    bar.value = String(Math.floor(at));
    bar.style.setProperty('--fill', `${Math.min(100, (at / m.duration) * 100)}%`);
    return wrap;
  }

  function showBrowserMedia() {
    const box = $('#browserMedia');
    const items = [];
    for (const b of status?.browsers || []) for (const m of b.media || []) items.push({ b, m });
    const monitors = status?.monitors || [];
    const key = JSON.stringify([items.map(({ b, m }) => [b.id, m.tab, m.title, m.playing, m.muted, m.site, m.thumb]), monitors.length, moveMaximized]);
    if (key === bmKey) {
      for (const { m } of items) {
        const card = box.querySelector(`[data-tab="${m.tab}"]`);
        if (card && Date.now() > (seekHold.get(m.tab) || 0)) showPosition(card, m.time, m.duration);
      }
      return;
    }
    bmKey = key;
    box.replaceChildren();
    if (!items.length) return;
    if (monitors.length > 1) {
      const sw = el('button', 'switch');
      sw.setAttribute('role', 'switch');
      sw.setAttribute('aria-checked', String(moveMaximized));
      sw.append(el('span', '', 'Move maximized'), el('i'));
      sw.addEventListener('click', () => {
        moveMaximized = !moveMaximized;
        try { localStorage.setItem(MAX_KEY, String(moveMaximized)); } catch { /* fine */ }
        sw.setAttribute('aria-checked', String(moveMaximized));
        bmKey = '';
      });
      box.append(sw);
    }
    const note = el('p', 'hint', bmNote);
    const say = (text, tone = '') => { bmNote = text; hint(note, text, tone); };
    for (const { b, m } of items.slice(0, 4)) {
      const card = el('div', 'bm');
      card.dataset.tab = m.tab;
      const head = el('div', 'bm-head');
      if (m.thumb) {
        const img = el('img');
        img.src = m.thumb; img.alt = ''; img.loading = 'lazy'; img.referrerPolicy = 'no-referrer';
        head.append(img);
      } else head.append(el('span'));
      const t = el('div');
      t.append(el('div', 'bm-title', m.title || 'A tab'));
      const sub = el('div', 'bm-sub', `${b.browser}${m.channel ? ` · ${m.channel}` : ''}`);
      sub.append(el('span', 'bm-time', timeText(m.time, m.duration)));
      t.append(sub);
      head.append(t);
      const row = el('div', 'bm-actions');
      const act = (label, fn) => {
        const btn = el('button', '', label);
        btn.addEventListener('click', async () => {
          btn.disabled = true;
          say('');
          try { await fn(); } finally { btn.disabled = false; }
        });
        row.append(btn);
      };
      const id = { browser: b.id, tab: m.tab };
      const call = async (path, body) => {
        try {
          const r = await api(path, { ...id, ...body });
          if (r?.note) say(r.note);
          setTimeout(refresh, 500);
        } catch (err) {
          say(err instanceof TypeError ? 'Can’t reach the PC.' : err.message, 'error');
        }
      };
      if (m.site === 'youtube') {
        act(m.playing ? 'Pause' : 'Play', () => call('/api/browser/control', { action: 'toggle' }));
        act('Next', () => call('/api/browser/control', { action: 'next' }));
        act('Full screen', () => call('/api/browser/fullscreen', { on: true }));
      }
      act(m.muted ? 'Unmute tab' : 'Mute tab', () => call('/api/browser/control', { action: m.muted ? 'unmute' : 'mute' }));
      if (monitors.length > 1) {
        monitors.forEach((_, i) => act(`To screen ${i + 1}`, () => call('/api/browser/move', { monitor: i, maximize: moveMaximized })));
      }
      card.append(head);
      if (m.duration) card.append(seekBar(m, call));
      card.append(row);
      box.append(card);
    }
    box.append(note);
  }

  // ---------- Tabs ----------
  const tabs = [...document.querySelectorAll('.view-media [role="tab"]')];
  let tab = 'playing';
  function showTab(name) {
    tab = name;
    tabs.forEach((t) => t.setAttribute('aria-selected', String(t.dataset.tab === name)));
    document.querySelectorAll('.view-media .tab-body').forEach((b) => { b.hidden = b.dataset.body !== name; });
    if (name === 'spotify') showSpotify(true);
    if (name === 'youtube') showYouTube();
  }
  tabs.forEach((t) => t.addEventListener('click', () => showTab(t.dataset.tab)));

  // ---------- Results ----------
  function resultRow({ image, name, sub, side, video }, onPick) {
    const r = el('button', `result${video ? ' video' : ''}`);
    if (image) {
      const img = el('img');
      img.src = image; img.alt = ''; img.loading = 'lazy'; img.referrerPolicy = 'no-referrer';
      r.append(img);
    } else r.append(el('span', 'ph'));
    const t = el('span', 't');
    t.append(el('span', 'n', name), el('span', 's', sub || ''));
    r.append(t, el('span', 'd', side || ''));
    r.addEventListener('click', async () => {
      if (r.getAttribute('aria-busy') === 'true') return;
      r.setAttribute('aria-busy', 'true');
      try { await onPick(); } finally { r.removeAttribute('aria-busy'); }
    });
    return r;
  }

  // ---------- Spotify ----------
  const spResults = $('#spotifyResults');
  let spLoaded = false;
  const spNote = el('p', 'hint');
  let spEditing = false;   // "Use a different Client ID": keep the form up until it's saved
  function showSpotify(opening = false) {
    const sp = status?.spotify || { configured: false, connected: false };
    const configured = sp.configured && !spEditing;
    $('#spotifySetup').hidden = configured;
    $('#spotifySignin').hidden = !configured || sp.connected;
    $('#spotifySearch').hidden = !sp.connected;
    if (sp.redirect_uri) $('#redirectUri').textContent = sp.redirect_uri;
    if (opening && sp.connected && !spLoaded) { spLoaded = true; spotifySearch(''); }
  }
  async function spotifySearch(q) {
    spResults.replaceChildren(el('p', 'hint', q ? 'Searching…' : 'Your playlists…'));
    const data = await send('/api/spotify/search', { q }, { hintNode: spNote });
    spResults.replaceChildren();
    if (!data) { spResults.append(spNote); return; }
    const pick = (uri) => async () => {
      hint(spNote, 'Starting it on the PC…');
      const r = await send('/api/spotify/play', { uri }, { hintNode: spNote });
      if (r) { hint(spNote, r.note || 'Playing on the PC.'); setTimeout(refresh, 1200); }
    };
    const section = (title, items, map) => {
      if (!items?.length) return;
      spResults.append(el('h3', '', title));
      for (const it of items) spResults.append(resultRow(map(it), pick(it.uri)));
    };
    spResults.append(spNote);
    hint(spNote, '');
    const dur = (ms) => (ms ? fmtTime(ms / 1000) : '');
    section('Songs', data.tracks, (t) => ({ image: t.image, name: t.name, sub: t.by, side: dur(t.duration_ms) }));
    section('Playlists', data.playlists, (p) => ({ image: p.image, name: p.name, sub: p.by }));
    section('Albums', data.albums, (a) => ({ image: a.image, name: a.name, sub: a.by }));
    section('Artists', data.artists, (a) => ({ image: a.image, name: a.name, sub: 'Artist' }));
    if (![data.tracks, data.playlists, data.albums, data.artists].some((x) => x?.length)) hint(spNote, 'Nothing found.');
  }
  $('#spotifyForm').addEventListener('submit', (e) => {
    e.preventDefault();
    $('#spotifyQ').blur();
    spotifySearch($('#spotifyQ').value.trim());
  });

  // ---------- YouTube ----------
  const ytResults = $('#ytResults');
  const ytNote = el('p', 'hint');
  let browserChoice = '';
  function showYouTube() {
    const list = status?.browsers || [];
    $('#ytMissing').hidden = list.length > 0;
    $('#ytForm').hidden = list.length === 0;
    const pickBox = $('#browserPick');
    pickBox.hidden = list.length < 2;
    if (!list.some((b) => b.id === browserChoice)) browserChoice = '';
    // "Auto" lets the PC pick: the browser playing YouTube, else one with it open.
    pickBox.replaceChildren(...[{ id: '', browser: 'Auto' }, ...list].map((b) => {
      const btn = el('button', '', b.browser);
      btn.setAttribute('role', 'radio');
      btn.setAttribute('aria-checked', String(b.id === browserChoice));
      btn.addEventListener('click', () => { browserChoice = b.id; showYouTube(); });
      return btn;
    }));
  }
  $('#ytForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const q = $('#ytQ').value.trim();
    if (!q) return;
    $('#ytQ').blur();
    ytResults.replaceChildren(el('p', 'hint', 'Searching…'));
    const browser = browserChoice || undefined;
    const data = await send('/api/youtube/search', { q, browser }, { hintNode: ytNote });
    ytResults.replaceChildren(ytNote);
    if (!data) return;
    hint(ytNote, data.results?.length ? '' : 'Nothing found.');
    for (const v of data.results || []) {
      ytResults.append(resultRow(
        { image: v.thumb, name: v.title, sub: [v.channel, v.views].filter(Boolean).join(' · '), side: v.duration, video: true },
        async () => {
          hint(ytNote, 'Opening it on the PC…');
          const r = await send('/api/youtube/play', { video: v.id, browser }, { hintNode: ytNote });
          if (r) {
            hint(ytNote, r.playing === false ? 'Opened. Press play on the PC if it waits.' : 'Playing on the PC.');
            setTimeout(refresh, 1500);
          }
        },
      ));
    }
  });

  // ---------- Actions ----------
  const actions = {
    media: () => { openSheet('media'); showTab(tab); },
    screens: () => openSheet('screens'),
    soundToggle: () => media('toggle'),
    soundNext: () => media('next'),
    soundPrev: () => media('previous'),
    soundMute: () => send('/api/sound', { action: status?.sound?.muted ? 'unmute' : 'mute' }),
    toggleWithScreens: () => send('/api/fade', { with_screens: !status?.sound?.with_screens }),
    spotifySaveClient: async () => {
      const id = $('#clientId').value.trim();
      const r = await send('/api/spotify/client', { client_id: id }, { hintNode: $('#spotifySetup .hint') });
      if (r) { spEditing = false; status = { ...status, spotify: r }; showSpotify(true); }
    },
    spotifySignin: async () => {
      const r = await send('/api/spotify/signin', {}, { hintNode: $('#spotifySignin .hint') });
      if (r) hint($('#spotifySignin .hint'), 'The sign-in page is open on the PC. Approve it there, then come back here.');
    },
    spotifyReset: () => { spEditing = true; showSpotify(); },
    spotifyDisconnect: async () => {
      const r = await send('/api/spotify/disconnect', {}, { hintNode: spNote });
      if (r) { spLoaded = false; spResults.replaceChildren(); status = { ...status, spotify: r }; showSpotify(); }
    },
  };

  function apply(s) {
    status = s;
    if (s.sound) showSound(s.sound);
    else strip.hidden = true;
    if (document.body.dataset.sheet === 'media') {
      showBrowserMedia();
      if (tab === 'spotify') showSpotify(true);
      if (tab === 'youtube' && !document.activeElement?.closest('#browserPick')) showYouTube();
    }
  }

  return {
    actions,
    apply,
    onSheet: (name) => { if (name === 'media') { bmKey = ''; showBrowserMedia(); } },
    screens: () => ({ ...screens }),
    words,
  };
}
