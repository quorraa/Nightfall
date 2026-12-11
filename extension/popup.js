/* Nightfall helper: popup. */
'use strict';

const api = globalThis.browser ?? globalThis.chrome;
const ORIGINS = api.runtime.getManifest().host_permissions || [];

const $ = (id) => document.getElementById(id);

const PLAY_SVG = '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11l9-5.5z"/></svg>';
const PAUSE_SVG = '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 2.5h3v11h-3zM9.5 2.5h3v11h-3z"/></svg>';

let portFieldTouched = false;

async function checkAccess() {
  try {
    const has = await api.permissions.contains({ origins: ORIGINS });
    $('access').hidden = !!has;
  } catch (_) {
    $('access').hidden = true;
  }
}

// permissions.request must run straight from the click, before any await.
$('allow').addEventListener('click', () => {
  api.permissions.request({ origins: ORIGINS }).then(
    () => { checkAccess(); refresh(); },
    () => checkAccess(),
  );
});

function renderMedia(media) {
  const list = $('media');
  list.textContent = '';
  $('nothing').hidden = media.length > 0;
  for (const m of media) {
    const li = document.createElement('li');
    const info = document.createElement('div');
    info.className = 'info';
    const title = document.createElement('div');
    title.className = 'title';
    title.textContent = m.title || m.url || 'Untitled';
    title.title = title.textContent;
    const sub = document.createElement('div');
    sub.className = 'sub';
    let host = '';
    try { host = new URL(m.url).hostname; } catch (_) { host = ''; }
    sub.textContent = [m.channel || host, m.muted ? 'muted' : ''].filter(Boolean).join(' · ');
    info.append(title, sub);
    li.append(info);

    if (m.site === 'youtube') {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.innerHTML = m.playing ? PAUSE_SVG : PLAY_SVG;
      btn.setAttribute('aria-label', m.playing ? 'Pause' : 'Play');
      btn.addEventListener('click', async () => {
        btn.disabled = true;
        try {
          await api.runtime.sendMessage({ type: 'popup_toggle', tab: m.tab });
        } finally {
          btn.disabled = false;
          setTimeout(refresh, 250);
        }
      });
      li.append(btn);
    }
    list.append(li);
  }
}

async function refresh() {
  let s;
  try {
    s = await api.runtime.sendMessage({ type: 'popup_status' });
  } catch (e) {
    s = { error: (e && e.message) || String(e) };
  }
  if (!s) return;
  const dot = $('dot');
  if (s.port !== undefined) {
    dot.className = 'dot ' + (s.connected ? 'ok' : 'bad');
    $('conn').textContent = s.connected
      ? `Connected to Nightfall (port ${s.port})`
      : `Not connected to Nightfall (port ${s.port})`;
    if (!portFieldTouched) $('port').value = s.port;
  }
  const err = $('err');
  err.hidden = !(s.error && !s.connected);
  err.textContent = s.error || '';
  if (s.browser) $('browser').textContent = s.browser;
  renderMedia(Array.isArray(s.media) ? s.media : []);
}

$('port').addEventListener('input', () => { portFieldTouched = true; });

$('portForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const port = Number($('port').value);
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    $('port').setCustomValidity('Enter a port from 1 to 65535.');
    $('port').reportValidity();
    return;
  }
  $('port').setCustomValidity('');
  await api.storage.local.set({ port });
  portFieldTouched = false;
  $('saved').hidden = false;
  setTimeout(() => { $('saved').hidden = true; }, 1500);
  $('dot').className = 'dot';
  $('conn').textContent = 'Checking…';
  setTimeout(refresh, 600);
});

checkAccess();
refresh();
setInterval(refresh, 2000);
