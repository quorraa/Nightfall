/*
 * Nightfall helper: read search results out of a YouTube results page.
 *
 * Classic script with no dependencies. The background loads it with
 * importScripts (Chromium service worker) or as an earlier entry in
 * background.scripts (Firefox). Node can require() it for tests.
 */
(function (root) {
  'use strict';

  const MARKERS = [
    'var ytInitialData = ',
    'window["ytInitialData"] = ',
    "window['ytInitialData'] = ",
    'ytInitialData = ',
  ];

  function searchUrl(q) {
    return 'https://www.youtube.com/results?search_query=' + encodeURIComponent(q);
  }

  // Index of the brace that closes the object opening at `start`, or -1.
  function matchBrace(s, start) {
    let depth = 0;
    let inString = false;
    for (let i = start; i < s.length; i++) {
      const c = s.charCodeAt(i);
      if (inString) {
        if (c === 92 /* \ */) i++;
        else if (c === 34 /* " */) inString = false;
        continue;
      }
      if (c === 34) inString = true;
      else if (c === 123 /* { */) depth++;
      else if (c === 125 /* } */) {
        depth--;
        if (depth === 0) return i;
      }
    }
    return -1;
  }

  // Decode a quoted JS string literal starting at `start`; returns the text.
  function readJsString(s, start) {
    const quote = s[start];
    let out = '';
    for (let i = start + 1; i < s.length; i++) {
      const c = s[i];
      if (c === quote) return out;
      if (c !== '\\') { out += c; continue; }
      const n = s[++i];
      if (n === 'x') { out += String.fromCharCode(parseInt(s.substr(i + 1, 2), 16)); i += 2; }
      else if (n === 'u') { out += String.fromCharCode(parseInt(s.substr(i + 1, 4), 16)); i += 4; }
      else if (n === 'n') out += '\n';
      else if (n === 'r') out += '\r';
      else if (n === 't') out += '\t';
      else if (n === 'b') out += '\b';
      else if (n === 'f') out += '\f';
      else out += n;
    }
    throw new Error('Unterminated string');
  }

  function extractInitialData(html) {
    for (const marker of MARKERS) {
      let at = html.indexOf(marker);
      while (at !== -1) {
        let i = at + marker.length;
        while (i < html.length && /\s/.test(html[i])) i++;
        if (html[i] === '{') {
          const end = matchBrace(html, i);
          if (end > i) return JSON.parse(html.slice(i, end + 1));
        } else if (html[i] === "'" || html[i] === '"') {
          return JSON.parse(readJsString(html, i));
        }
        at = html.indexOf(marker, at + 1);
      }
    }
    return null;
  }

  function text(t) {
    if (!t) return '';
    if (typeof t === 'string') return t;
    if (typeof t.simpleText === 'string') return t.simpleText;
    if (Array.isArray(t.runs)) return t.runs.map((r) => (r && r.text) || '').join('');
    if (typeof t.content === 'string') return t.content;
    return '';
  }

  function bestThumb(renderer, id) {
    const list = (renderer.thumbnail && renderer.thumbnail.thumbnails) || [];
    let best = null;
    for (const th of list) {
      if (!th || typeof th.url !== 'string') continue;
      if (!best || (th.width || 0) > (best.width || 0)) best = th;
    }
    let url = best ? best.url : '';
    if (url.startsWith('//')) url = 'https:' + url;
    if (url.startsWith('http://')) url = 'https://' + url.slice(7);
    if (!url.startsWith('https://')) url = 'https://i.ytimg.com/vi/' + id + '/hqdefault.jpg';
    return url;
  }

  function isLive(r) {
    const badges = Array.isArray(r.badges) ? r.badges : [];
    for (const b of badges) {
      const m = b && b.metadataBadgeRenderer;
      if (m && (m.style === 'BADGE_STYLE_TYPE_LIVE_NOW' || /^live/i.test(m.label || ''))) return true;
    }
    const overlays = Array.isArray(r.thumbnailOverlays) ? r.thumbnailOverlays : [];
    for (const o of overlays) {
      const s = o && o.thumbnailOverlayTimeStatusRenderer;
      if (s && s.style === 'LIVE') return true;
    }
    return false;
  }

  function isShort(r) {
    const nav = r.navigationEndpoint || {};
    if (nav.reelWatchEndpoint) return true;
    const url = (((nav.commandMetadata || {}).webCommandMetadata) || {}).url || '';
    return url.startsWith('/shorts/');
  }

  function toResult(r) {
    const id = typeof r.videoId === 'string' ? r.videoId : '';
    if (!id) return null;
    if (isShort(r)) return null;
    if (r.upcomingEventData) return null; // premiere or stream that hasn't started: can't play yet
    let duration = text(r.lengthText);
    if (!duration && isLive(r)) duration = 'LIVE';
    return {
      id,
      title: text(r.title),
      channel: text(r.ownerText) || text(r.longBylineText) || text(r.shortBylineText),
      duration,
      views: text(r.shortViewCountText) || text(r.viewCountText),
      thumb: bestThumb(r, id),
    };
  }

  // Every videoRenderer anywhere under `node`, in document order.
  function findVideoRenderers(node, out, depth) {
    if (!node || typeof node !== 'object' || depth > 40) return out;
    if (Array.isArray(node)) {
      for (const x of node) findVideoRenderers(x, out, depth + 1);
      return out;
    }
    for (const k of Object.keys(node)) {
      if (k === 'videoRenderer' && node[k] && typeof node[k] === 'object') out.push(node[k]);
      else findVideoRenderers(node[k], out, depth + 1);
    }
    return out;
  }

  function collect(renderers, limit) {
    const out = [];
    const seen = new Set();
    for (const r of renderers) {
      const res = toResult(r);
      if (!res || seen.has(res.id)) continue;
      seen.add(res.id);
      out.push(res);
      if (out.length >= limit) break;
    }
    return out;
  }

  function parseResults(data, max) {
    const limit = max || 20;
    const primary = ((((data || {}).contents || {}).twoColumnSearchResultsRenderer || {}).primaryContents) || null;
    const sections = ((primary || {}).sectionListRenderer || {}).contents;
    if (!Array.isArray(sections)) {
      throw new Error('YouTube changed its results page; no search results section found.');
    }
    const direct = [];
    for (const section of sections) {
      const items = (section && section.itemSectionRenderer && section.itemSectionRenderer.contents) || [];
      for (const item of items) if (item && item.videoRenderer) direct.push(item.videoRenderer);
    }
    const out = collect(direct, limit);
    if (out.length) return out;
    // Layout variant: videos nested in shelves or other wrappers.
    return collect(findVideoRenderers(primary, [], 0), limit);
  }

  function parseSearchHtml(html, max) {
    if (typeof html !== 'string' || !html) throw new Error('YouTube sent an empty page.');
    let data;
    try {
      data = extractInitialData(html);
    } catch (e) {
      throw new Error('Could not read the YouTube results page (' + (e && e.message ? e.message : e) + ').');
    }
    if (!data) {
      if (/consent\.youtube\.com|consent\.google\./.test(html)) {
        throw new Error('YouTube is asking for cookie consent. Open youtube.com in this browser once and accept or reject cookies.');
      }
      throw new Error('Could not find the search results in the YouTube page.');
    }
    return { results: parseResults(data, max) };
  }

  const NightfallYT = { searchUrl, extractInitialData, parseResults, parseSearchHtml };
  root.NightfallYT = NightfallYT;
  if (typeof module === 'object' && module && module.exports) module.exports = NightfallYT;
})(typeof globalThis !== 'undefined' ? globalThis : this);
