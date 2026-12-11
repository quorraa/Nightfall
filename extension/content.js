/*
 * Nightfall helper: content script for www.youtube.com and music.youtube.com.
 *
 * Reports the page's player state to the background. Commands that act on the
 * page run through scripting.executeScript from the background, so this file
 * only watches and reports. It may be injected again into a tab that already
 * has an older copy (extension reload); the newest copy tears the old one down.
 */
(() => {
  'use strict';

  const api = globalThis.browser ?? globalThis.chrome;
  if (!api || !api.runtime) return;

  const previous = globalThis.__nightfallHelper;
  if (previous && typeof previous.teardown === 'function') {
    try {
      previous.teardown();
    } catch (_) {
      // old copy already dead
    }
  }

  const isMusic = location.hostname === 'music.youtube.com';
  const MEDIA_EVENTS = ['play', 'playing', 'pause', 'ended', 'volumechange', 'durationchange', 'loadedmetadata', 'emptied', 'seeked'];
  const TIME_THROTTLE_MS = 5000;

  let alive = true;
  let lastKey = '';
  let lastSentAt = 0;
  let soonTimer = null;

  function findVideo() {
    return (
      document.querySelector('#movie_player video.html5-main-video') ||
      document.querySelector('video.html5-main-video') ||
      document.querySelector('#movie_player video')
    );
  }

  function videoId() {
    try {
      const u = new URL(location.href);
      return u.pathname === '/watch' ? u.searchParams.get('v') || '' : '';
    } catch (_) {
      return '';
    }
  }

  function cleanTitle(t) {
    return String(t || '')
      .replace(/^\(\d+\+?\)\s*/, '')
      .replace(/\s+-\s+YouTube( Music)?\s*$/, '')
      .trim();
  }

  function channelFromDom() {
    const sel = isMusic
      ? ['ytmusic-player-bar .byline a', 'ytmusic-player-bar .byline']
      : [
          'ytd-watch-metadata #owner #channel-name a',
          'ytd-watch-metadata ytd-channel-name a',
          '#owner #channel-name a',
          'ytd-video-owner-renderer #channel-name a',
          'ytd-video-owner-renderer ytd-channel-name',
        ];
    for (const s of sel) {
      const el = document.querySelector(s);
      const t = el && el.textContent && el.textContent.trim();
      if (t) return isMusic ? t.split('•')[0].trim() : t;
    }
    return '';
  }

  function mediaMetadata() {
    try {
      const m = navigator.mediaSession && navigator.mediaSession.metadata;
      if (!m) return null;
      const art = Array.from(m.artwork || []);
      const last = art.length ? art[art.length - 1].src : '';
      return { title: m.title || '', artist: m.artist || '', art: last || '' };
    } catch (_) {
      return null;
    }
  }

  function read() {
    const v = findVideo();
    const id = videoId();
    const playing = !!v && !v.paused && !v.ended;
    const hasSource = !!v && !!(v.currentSrc || v.src);
    const miniplayer = !isMusic && !!document.querySelector('ytd-app[miniplayer-is-active]');
    const media = !!v && (!!id || playing || (isMusic && hasSource) || (miniplayer && hasSource));
    const meta = mediaMetadata();

    let title = '';
    if (isMusic) title = (meta && meta.title) || cleanTitle(document.title);
    else title = (id && cleanTitle(document.title)) || (meta && meta.title) || cleanTitle(document.title);

    let thumb = null;
    if (id) thumb = `https://i.ytimg.com/vi/${id}/hqdefault.jpg`;
    else if (meta && /^https:\/\//.test(meta.art)) thumb = meta.art;

    return {
      media,
      title,
      channel: (meta && meta.artist) || channelFromDom(),
      playing,
      muted: !!v && v.muted,
      time: v && Number.isFinite(v.currentTime) ? v.currentTime : null,
      duration: v && Number.isFinite(v.duration) && v.duration > 0 ? v.duration : null,
      thumb,
      video: id,
    };
  }

  function push(force) {
    if (!alive) return;
    if (!api.runtime || !api.runtime.id) {
      teardown(); // extension was reloaded or removed
      return;
    }
    const state = read();
    const { time, ...rest } = state;
    const key = JSON.stringify(rest);
    if (!force && key === lastKey) return;
    lastKey = key;
    lastSentAt = Date.now();
    try {
      const p = api.runtime.sendMessage({ type: 'nightfall_yt', state });
      if (p && typeof p.catch === 'function') p.catch(() => {});
    } catch (_) {
      teardown();
    }
  }

  function pushSoon() {
    clearTimeout(soonTimer);
    soonTimer = setTimeout(() => push(true), 150);
  }

  function onMediaEvent(e) {
    if (e.target instanceof HTMLMediaElement && e.target === findVideo()) pushSoon();
  }

  function onTimeUpdate(e) {
    if (!(e.target instanceof HTMLMediaElement) || e.target !== findVideo()) return;
    if (Date.now() - lastSentAt >= TIME_THROTTLE_MS) push(true);
  }

  function onNavigate() {
    lastKey = '';
    pushSoon();
  }

  function onMessage(msg, sender, sendResponse) {
    if (msg && msg.type === 'nightfall_ping') {
      push(true);
      sendResponse({ ok: true });
    }
    return undefined;
  }

  // Media events don't bubble, but capture listeners on document see them,
  // so this survives YouTube swapping the <video> element.
  for (const ev of MEDIA_EVENTS) document.addEventListener(ev, onMediaEvent, true);
  document.addEventListener('timeupdate', onTimeUpdate, true);
  document.addEventListener('yt-navigate-finish', onNavigate, true);
  window.addEventListener('yt-navigate-finish', onNavigate, true);
  window.addEventListener('popstate', onNavigate, true);
  api.runtime.onMessage.addListener(onMessage);

  // Catches URL and title changes the events above miss (SPA navigation,
  // YouTube Music track changes). Only sends when something changed.
  const ticker = setInterval(() => push(false), 1000);

  function teardown() {
    alive = false;
    clearInterval(ticker);
    clearTimeout(soonTimer);
    for (const ev of MEDIA_EVENTS) document.removeEventListener(ev, onMediaEvent, true);
    document.removeEventListener('timeupdate', onTimeUpdate, true);
    document.removeEventListener('yt-navigate-finish', onNavigate, true);
    window.removeEventListener('yt-navigate-finish', onNavigate, true);
    window.removeEventListener('popstate', onNavigate, true);
    try {
      api.runtime.onMessage.removeListener(onMessage);
    } catch (_) {
      // context gone
    }
    if (globalThis.__nightfallHelper && globalThis.__nightfallHelper.teardown === teardown) {
      globalThis.__nightfallHelper = null;
    }
  }

  globalThis.__nightfallHelper = { teardown };
  push(true);
})();
