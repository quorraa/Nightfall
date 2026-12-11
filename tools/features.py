"""Record the README media for sound, Spotify, YouTube and the screens: phone stills, monitor
scene stills, and a real-time walkthrough video (MP4, plus a GIF for the README).

Needs a dry-run server (so nothing touches your screens), Playwright for Python and ffmpeg:

    .\\nightfall.exe --port 39848 --dry-run
    uv run --no-project --with playwright python tools/features.py --frames <temp dir>

The page talks to made-up demo data: every /api answer that carries the PC's status gets a fake
host, sound, browsers and Spotify sign-in, and the Spotify and YouTube calls are answered here.
So no real account, tab or song shows up, and nothing plays on the PC.
"""
from __future__ import annotations

import argparse
import asyncio
import base64
import json
import shutil
import subprocess
import time
from pathlib import Path
from urllib.parse import urlparse

from playwright.async_api import async_playwright

SHOWN_HOST = "Living room PC"
PHONE = dict(viewport={"width": 440, "height": 956}, device_scale_factor=2, is_mobile=True, has_touch=True)


# ---------- Made-up artwork (no real covers) ----------

def art(a: str, b: str, motif: str, w: int = 120, h: int = 120) -> str:
    shapes = {
        "moon": f'<circle cx="{w * .68}" cy="{h * .34}" r="{h * .16}" fill="#f4ecd8" opacity=".9"/>',
        "waves": "".join(f'<path d="M0 {h * y:.0f} q{w / 4} -{h * .08:.0f} {w / 2} 0 t{w / 2} 0" '
                         f'stroke="#cfe3ff" stroke-opacity=".5" stroke-width="3" fill="none"/>' for y in (.62, .74, .86)),
        "rain": "".join(f'<path d="M{x} {h * .1:.0f} l-6 22" stroke="#d9e8ff" stroke-opacity=".55" stroke-width="2"/>'
                        for x in range(14, w, 17)),
        "stars": "".join(f'<circle cx="{(i * 37) % w}" cy="{(i * 53) % (h * .7):.0f}" r="{1 + i % 2}" fill="#fff" opacity=".8"/>'
                         for i in range(1, 16)),
        "hills": f'<path d="M0 {h * .78:.0f} Q{w * .3:.0f} {h * .5:.0f} {w * .6:.0f} {h * .72:.0f} T{w} {h * .62:.0f} V{h} H0z" fill="#0b1020" opacity=".8"/>',
        "train": f'<rect x="0" y="{h * .58:.0f}" width="{w}" height="{h * .14:.0f}" fill="#141a2e"/>'
                 + "".join(f'<rect x="{x}" y="{h * .61:.0f}" width="12" height="{h * .06:.0f}" rx="2" fill="#ffd58a" opacity=".85"/>'
                           for x in range(8, w, 22)),
    }
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">'
           f'<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{a}"/>'
           f'<stop offset="1" stop-color="{b}"/></linearGradient></defs><rect width="{w}" height="{h}" fill="url(#g)"/>'
           + "".join(shapes[m] for m in motif.split("+")) + "</svg>")
    return "data:image/svg+xml;base64," + base64.b64encode(svg.encode()).decode()


def thumb(a, b, motif):
    return art(a, b, motif, 160, 90)


TRACKS = [
    dict(uri="demo:t1", name="Night Drive", by="Lumen Coast", duration_ms=214000, image=art("#1d2b64", "#f8a07b", "moon+hills")),
    dict(uri="demo:t2", name="Night Drive (Slow Version)", by="Lumen Coast", duration_ms=261000, image=art("#141e30", "#6a82fb", "moon+waves")),
    dict(uri="demo:t3", name="Driving Home at Night", by="The Quiet Hours", duration_ms=187000, image=art("#2c3e50", "#4ca1af", "stars+hills")),
]
PLAYLISTS = [
    dict(uri="demo:p1", name="Lights Out", by="You", image=art("#0f2027", "#2c5364", "stars+moon")),
    dict(uri="demo:p2", name="Rainy Window", by="You", image=art("#283048", "#859398", "rain")),
    dict(uri="demo:p3", name="Deep Sleep", by="You", image=art("#1a1a40", "#7a4fa0", "waves+stars")),
]
ALBUMS = [dict(uri="demo:a1", name="After Hours Radio", by="Lumen Coast", image=art("#3a1c71", "#ffaf7b", "moon"))]
ARTISTS = [dict(uri="demo:r1", name="Lumen Coast", image=art("#16222a", "#3a6073", "waves"))]
VIDEOS = [
    dict(id="v1", title="Ocean Waves at Night, No Music · 3 Hours", channel="Coastline Sounds", views="2.1M views",
         duration="3:00:00", seconds=10800, thumb=thumb("#0f2027", "#2c5364", "moon+waves")),
    dict(id="v2", title="Waves on a Pebble Beach for Deep Sleep", channel="Slow Shores", views="860K views",
         duration="1:30:12", seconds=5412, thumb=thumb("#1d2b64", "#6dd5ed", "waves")),
    dict(id="v3", title="Night Train Through the Snow · Ambience", channel="Rail Journeys", views="1.4M views",
         duration="2:00:41", seconds=7241, thumb=thumb("#141e30", "#35577d", "train+stars")),
]
RAIN = dict(title="Rain on a Cabin Window · 8 Hours", channel="Quiet Weather", seconds=28800,
            thumb=thumb("#283048", "#859398", "rain+hills"))


class Demo:
    """What the phone sees: one video playing in Chrome, Spotify signed in, two monitors."""

    def __init__(self):
        self.volume, self.muted, self.with_screens = 42, False, True
        self.session = dict(title=RAIN["title"], artist=RAIN["channel"], app="Chrome", playing=True,
                            can_next=True, can_previous=True)
        self.video = dict(RAIN)
        self.v_playing, self.v_muted = True, False
        self.v_at, self.v_since = 1520.0, time.time()

    def v_time(self):
        return self.v_at + (time.time() - self.v_since if self.v_playing else 0)

    def seek(self, to):
        self.v_at, self.v_since = max(0.0, min(self.video["seconds"] - 1, to)), time.time()

    def overlay(self, data: dict) -> dict:
        data.update(host=SHOWN_HOST, dry_run=False)
        data["monitors"] = [dict(primary=True, x=0, y=0, w=2560, h=1440), dict(primary=False, x=2560, y=0, w=1920, h=1080)]
        data["sound"] = dict(available=True, volume=self.volume, muted=self.muted, session=self.session,
                             with_screens=self.with_screens, fade=None, last=None)
        data["browsers"] = [dict(id="demo-chrome", browser="Chrome", media=[dict(
            tab=7, site="youtube", title=self.video["title"], channel=self.video["channel"], thumb=self.video["thumb"],
            playing=self.v_playing, muted=self.v_muted, time=round(self.v_time()), duration=self.video["seconds"])])]
        data["spotify"] = dict(configured=True, connected=True, redirect_uri="http://127.0.0.1:39847/spotify/callback")
        return data

    def play_video(self, v):
        self.video = dict(title=v["title"], channel=v["channel"], seconds=v["seconds"], thumb=v["thumb"])
        self.v_playing = True
        self.seek(0)
        self.session = dict(title=v["title"], artist=v["channel"], app="Chrome", playing=True, can_next=True, can_previous=True)


async def route_api(route, demo: Demo, base: str):
    req = route.request
    path = urlparse(req.url).path
    try:
        body = req.post_data_json or {}
    except Exception:
        body = {}

    async def status():
        resp = await route.fetch(url=f"{base}/api/status", method="GET")
        return demo.overlay(await resp.json())

    async def reply(data):
        await route.fulfill(status=200, content_type="application/json", body=json.dumps(data))

    if path == "/api/sound":
        a = body.get("action")
        s = demo.session
        if a == "toggle":
            s["playing"] = not s["playing"]
            if s["app"] == "Chrome":
                demo.seek(demo.v_time())
                demo.v_playing = s["playing"]
        elif a in ("mute", "unmute"):
            demo.muted = a == "mute"
        if "volume" in body:
            demo.volume = int(body["volume"])
        return await reply(await status())
    if path == "/api/fade":
        if "with_screens" in body:
            demo.with_screens = bool(body["with_screens"])
        return await reply(await status())
    if path == "/api/spotify/search":
        q = (body.get("q") or "").strip()
        if not q:
            return await reply(dict(tracks=[], playlists=PLAYLISTS, albums=[], artists=[]))
        return await reply(dict(tracks=TRACKS, playlists=PLAYLISTS[:1], albums=ALBUMS, artists=ARTISTS))
    if path == "/api/spotify/play":
        t = next((t for t in TRACKS + PLAYLISTS if t["uri"] == body.get("uri")), TRACKS[0])
        demo.seek(demo.v_time())
        demo.v_playing = False
        demo.session = dict(title=t["name"], artist=t["by"], app="Spotify", playing=True, can_next=True, can_previous=True)
        return await reply({})
    if path == "/api/youtube/search":
        return await reply(dict(results=VIDEOS))
    if path == "/api/youtube/play":
        demo.play_video(next((v for v in VIDEOS if v["id"] == body.get("video")), VIDEOS[0]))
        return await reply(dict(playing=True))
    if path == "/api/browser/control":
        a = body.get("action")
        if a == "seek":
            demo.seek(body["to"] if "to" in body else demo.v_time() + body.get("by", 0))
        elif a == "toggle":
            demo.seek(demo.v_time())
            demo.v_playing = not demo.v_playing
        elif a in ("mute", "unmute"):
            demo.v_muted = a == "mute"
        return await reply({})
    if path in ("/api/browser/fullscreen", "/api/browser/move"):
        return await reply({})
    # Anything else goes to the dry-run server; status-shaped answers get the demo overlay.
    resp = await route.fetch()
    try:
        data = await resp.json()
    except Exception:
        return await route.fulfill(response=resp)
    if isinstance(data, dict) and "sound" in data and "host" in data:
        data = demo.overlay(data)
    await route.fulfill(response=resp, body=json.dumps(data), content_type="application/json")


# A ring where each tap lands, so the video shows what was pressed.
TAP_RING = """
addEventListener('pointerdown', (e) => {
  const d = document.createElement('div');
  d.style.cssText = `position:fixed;left:${e.clientX - 22}px;top:${e.clientY - 22}px;width:44px;height:44px;
    border-radius:50%;background:rgba(255,255,255,.28);border:2px solid rgba(255,255,255,.75);pointer-events:none;
    z-index:99999;transition:transform .45s ease-out, opacity .45s ease-out`;
  document.documentElement.appendChild(d);
  requestAnimationFrame(() => { d.style.transform = 'scale(1.5)'; d.style.opacity = '0'; });
  setTimeout(() => d.remove(), 600);
}, true);
"""


async def open_phone(browser, base, query, demo):
    ctx = await browser.new_context(**PHONE, reduced_motion="no-preference")
    await ctx.add_init_script("try { localStorage.clear(); } catch {}")
    page = await ctx.new_page()
    await page.route("**/api/**", lambda r: route_api(r, demo, base))
    await page.goto(f"{base}/?{query}")
    await page.wait_for_function("window.nightfall && document.querySelector('#hostName').textContent.includes('PC')")
    await page.wait_for_function("!document.querySelector('#strip').hidden")
    return ctx, page


async def tap(page, selector, pause=0.0):
    await page.locator(selector).first.tap()
    if pause:
        await asyncio.sleep(pause)


async def type_in(page, selector, text):
    await tap(page, selector, 0.3)
    await page.keyboard.type(text, delay=85)
    await asyncio.sleep(0.35)
    await page.keyboard.press("Enter")


async def stills(browser, base, out: Path):
    """Phone stills of the new screens, with the scene held still (?capture)."""
    demo = Demo()
    ctx, page = await open_phone(browser, base, "capture&seed=7", demo)

    async def step(n=14):
        for _ in range(n):
            await page.evaluate("nightfall.step(1/15)")

    async def snap(name):
        await asyncio.sleep(0.5)  # sheets slide in over a few hundred ms
        await page.screenshot(path=str(out / f"{name}.jpg"), type="jpeg", quality=90)
        print(name)

    await step()
    await snap("phone-sound")
    await tap(page, ".strip-text", 0.6)
    await snap("phone-playing")
    await tap(page, '[role="tab"][data-tab="spotify"]', 0.6)
    await type_in(page, "#spotifyQ", "night drive")
    await page.wait_for_selector("#spotifyResults .result")
    await snap("phone-spotify")
    await tap(page, '[role="tab"][data-tab="youtube"]', 0.4)
    await type_in(page, "#ytQ", "ocean waves")
    await page.wait_for_selector("#ytResults .result")
    await snap("phone-youtube")
    await tap(page, '.view-media [data-action="closeSheet"]', 0.6)
    await tap(page, "#modeBtn", 0.4)
    await tap(page, '#modeList [data-mode="scene"]', 0.3)
    await tap(page, '#screenSceneList [data-scene="rain"]', 0.3)
    await snap("phone-screens")
    await ctx.close()


async def monitor_stills(browser, base, out: Path):
    """What a monitor shows at bedtime, for the scenes the phone doesn't use: screen-<id>.jpg."""
    for scene in ("aurora", "embers", "abyss", "rain"):
        ctx = await browser.new_context(viewport={"width": 1280, "height": 720}, device_scale_factor=1)
        page = await ctx.new_page()

        def showing(name):
            async def handle(route):
                # The page fades itself out when the PC says no scene is showing (the dry run's answer).
                resp = await route.fetch()
                data = await resp.json()
                data["screen_scene"] = name
                await route.fulfill(response=resp, body=json.dumps(data), content_type="application/json")
            return handle

        await page.route("**/api/status", showing(scene))
        await page.goto(f"{base}/screen.html?scene={scene}&seed=7")
        await asyncio.sleep(8)  # it fades in over 3 s; give the particles time to fill the frame
        await page.screenshot(path=str(out / f"screen-{scene}.jpg"), type="jpeg", quality=88)
        print("screen", scene)
        await ctx.close()


async def walkthrough(browser, base, frames: Path):
    """The sheets in real time, recorded with Chromium's screencast."""
    shutil.rmtree(frames, ignore_errors=True)
    frames.mkdir(parents=True)
    demo = Demo()
    ctx, page = await open_phone(browser, base, "seed=7", demo)
    await page.add_init_script(TAP_RING)
    await page.evaluate(TAP_RING)
    cdp = await ctx.new_cdp_session(page)
    shots: list[tuple[float, Path]] = []

    async def on_frame(ev):
        p = frames / f"{len(shots):05d}.jpg"
        p.write_bytes(base64.b64decode(ev["data"]))
        shots.append((ev["metadata"]["timestamp"], p))
        try:
            await cdp.send("Page.screencastFrameAck", {"sessionId": ev["sessionId"]})
        except Exception:
            pass

    cdp.on("Page.screencastFrame", lambda ev: asyncio.ensure_future(on_frame(ev)))
    await asyncio.sleep(1.0)
    await cdp.send("Page.startScreencast", {"format": "jpeg", "quality": 92, "maxWidth": 880, "maxHeight": 1912})
    S = asyncio.sleep

    await S(2.2)                                                   # the lake, a video playing in Chrome
    await tap(page, ".strip-text", 2.0)                            # sound and what's playing
    await tap(page, ".bm-seek button:last-of-type", 0.6)           # +5 s
    await tap(page, ".bm-seek button:last-of-type", 1.2)
    await tap(page, '[role="tab"][data-tab="spotify"]', 1.8)       # your playlists
    await type_in(page, "#spotifyQ", "night drive")
    await S(1.6)
    await tap(page, "#spotifyResults .result", 2.0)                # play a song on the PC
    await tap(page, '[role="tab"][data-tab="playing"]', 2.0)
    await tap(page, '[role="tab"][data-tab="youtube"]', 0.8)
    await type_in(page, "#ytQ", "ocean waves")
    await S(1.6)
    await tap(page, "#ytResults .result", 1.8)                     # play a video in the browser
    await tap(page, '[role="tab"][data-tab="playing"]', 2.2)
    await tap(page, '.view-media [data-action="closeSheet"]', 1.0)
    await tap(page, "#modeBtn", 1.2)                               # what the screens do at bedtime
    await tap(page, '#modeList [data-mode="scene"]', 1.0)
    await tap(page, '#screenSceneList [data-scene="rain"]', 1.4)
    await tap(page, '.view-screens [data-action="closeSheet"]', 1.6)
    await cdp.send("Page.stopScreencast")
    await S(0.5)
    await ctx.close()
    return shots


def encode(shots, frames: Path, mp4: Path, gif: Path, gif_width=300):
    # The screencast sends a frame whenever the page changes; hold each until the next one.
    shots = sorted(shots)
    lines = []
    for (t, p), (t2, _) in zip(shots, shots[1:] + [(shots[-1][0] + 0.5, None)]):
        lines += [f"file '{p.as_posix()}'", f"duration {max(0.001, t2 - t):.4f}"]
    lines.append(f"file '{shots[-1][1].as_posix()}'")
    listing = frames / "frames.txt"
    listing.write_text("\n".join(lines), encoding="utf-8")
    common = ["ffmpeg", "-y", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i", str(listing)]
    subprocess.run(common + ["-vf", "fps=30,scale=trunc(iw/2)*2:trunc(ih/2)*2", "-c:v", "libx264", "-preset", "slow",
                             "-crf", "20", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(mp4)], check=True)
    vf = (f"fps=10,scale={gif_width}:-2:flags=lanczos,split[a][b];"
          "[a]palettegen=max_colors=160:stats_mode=diff[p];"
          "[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle")
    subprocess.run(common + ["-vf", vf, "-loop", "0", str(gif)], check=True)
    for f in (mp4, gif):
        print(f, f"{f.stat().st_size / 1e6:.1f} MB")


async def run(a):
    a.out.mkdir(parents=True, exist_ok=True)
    async with async_playwright() as p:
        # Microsoft Edge, already on every Windows PC, so Playwright needn't download a browser.
        # (Forcing 2x makes the screencast send phone-sharp frames rather than CSS-pixel ones.)
        browser = await p.chromium.launch(channel="msedge",
                                          args=["--use-angle=d3d11", "--ignore-gpu-blocklist", "--enable-gpu",
                                                "--force-device-scale-factor=2"])
        if "stills" in a.only:
            await stills(browser, a.base, a.out)
        if "screens" in a.only:
            await monitor_stills(browser, a.base, a.out)
        shots = await walkthrough(browser, a.base, a.frames) if "video" in a.only else None
        await browser.close()
    if shots:
        encode(shots, a.frames, a.out / "walkthrough.mp4", a.out / "walkthrough.gif")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="http://127.0.0.1:39848")
    ap.add_argument("--out", type=Path, default=Path(__file__).resolve().parent.parent / "docs" / "media")
    ap.add_argument("--frames", type=Path, required=True, help="scratch folder for the video's frames")
    ap.add_argument("--only", default="stills,screens,video", help="any of stills, screens, video")
    asyncio.run(run(ap.parse_args()))


if __name__ == "__main__":
    main()
