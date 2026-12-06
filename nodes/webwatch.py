#!/usr/bin/env python3
"""Basar's web app: what it sees — the live frame, detections drawn on it,
and a history of recent events with the frame each one was about — and what
it has registered: gestures and people, recorded, listed and removed here as
with `tools/gestures.py` and `tools/people.py` (`nodes/webapi.py`).

A dora node, wired like an analyser: it takes the camera's `frame` (newest
only) and any analysers' `event` outputs, and serves the app — so it needs
no ZeroMQ and no camera of its own (AD-1). The app itself is a Vue page
built from `web/` into `web/dist/` (`tools/build-web.sh`); this node serves
those files, the MJPEG stream, the event feed and the API, from one port.

    inputs:  frame   (from the camera node, queue_size: 1)
             <any>   (analysers' event outputs: motion/event, …)
    args:    [--host 127.0.0.1] [--port 8095] [--history 60] [--fps 10]
             [--motion summary|all]

    open http://127.0.0.1:8095    (pages: /, /gestures, /people, /health)

It is the one place pixels leave the dataflow, so it binds to localhost
unless told otherwise. On pi-bot it runs with the service and `--host
0.0.0.0`, by the user's choice: anyone on the home network can look, and
there is no login (AD-2 amended, AD-10) — so anyone there can also register
and remove gestures and people (AD-2, amended 2026-12-05). Live JPEGs are encoded only while
a browser watches; the history keeps its thumbnails either way.

The pure parts — which events the history keeps, and drawing boxes — need
no dora and are tested in protocol/tests/test_webwatch.py.
"""

from __future__ import annotations

import argparse
import io
import itertools
import json
import queue
import sys
import threading
import time
from collections import OrderedDict, deque
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw
from webapi import Api, Problem, Taps

# The built app. Not in git: `tools/build-web.sh` makes it (and
# `tools/build-nodes.sh` runs that), so a page edit is never committed twice.
DIST = Path(__file__).resolve().parent.parent / "web" / "dist"
TYPES = {
    ".html": "text/html; charset=utf-8",
    ".js": "text/javascript",
    ".css": "text/css",
    ".svg": "image/svg+xml",
    ".png": "image/png",
    ".ico": "image/x-icon",
    ".json": "application/json",
}
MOVED_DEG = 15.0  # motion is kept in history when it starts, or moves this far
STILL_AFTER_S = 1.0  # …and a "stopped" entry after this long without motion
RECENT_FRAMES = 45  # frames kept to find the one an event names (3 s at 15 fps)
BOX_FRESH_NS = 300_000_000  # a box is drawn on the live view for 0.3 s
# This node's own frame input is queue_size 1 too, so it may have skipped the
# very frame an event names; the nearest one within this is shown instead.
NEAREST_NS = 150_000_000
MOTION, FACE, OBJECT, UNKNOWN = (255, 196, 0), (80, 200, 255), (120, 255, 120), (255, 70, 70)
HAND = (255, 140, 220)
# The 21 hand points joined as bones: the palm, then each finger from its base.
BONES = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 4),
    (0, 5),
    (5, 6),
    (6, 7),
    (7, 8),
    (5, 9),
    (9, 10),
    (10, 11),
    (11, 12),
    (9, 13),
    (13, 14),
    (14, 15),
    (15, 16),
    (13, 17),
    (0, 17),
    (17, 18),
    (18, 19),
    (19, 20),
]
UNEXPLAINED_FRESH_NS = 1_000_000_000  # unexplained motion stays drawn for 1 s
# A live track's latest box, kept until it disappears; a hand's latest pose
# replaces it every frame the hands node looks.
TRACK_EVENTS = {"appeared", "moved", "hand_pose"}


# ── the pure parts ────────────────────────────────────────────────────────


class Policy:
    """Which events go into the history: tracks appearing and disappearing,
    unexplained motion, errors and lifecycle. Raw motion stays out by default
    (`off`): it says pixels changed, not what moved — the tracks and
    unexplained motion say that (protocol §3.4). `summary` keeps its start,
    big moves and end, as basar-watch prints; `all` keeps every one. Health
    goes to the status bar; `moved` and fingerprints to the live view."""

    def __init__(self, motion: str = "summary"):
        self.motion = motion
        self.moving_at: float | None = None
        self.last_motion_ns = 0

    def keep(self, e: dict) -> str | None:
        """A note for the history entry if `e` should be kept, else None."""
        kind = e.get("type")
        if kind in ("health", "moved", "fingerprint", "hand_pose"):
            return None  # health is the status bar; moved and poses are the live view
        if kind != "motion":
            return ""
        self.last_motion_ns = time.monotonic_ns()
        az = float(e.get("azimuth", 0.0))
        if self.motion == "off":
            return None
        if self.motion == "all":
            return ""
        if self.moving_at is None:
            self.moving_at = az
            return "started"
        if abs(az - self.moving_at) >= MOVED_DEG:
            note = f"moved from {side(self.moving_at)}"
            self.moving_at = az
            return note
        return None

    def stopped(self) -> str | None:
        """A 'stopped' note once motion has been quiet for a while."""
        if self.moving_at is not None and (
            time.monotonic_ns() - self.last_motion_ns > STILL_AFTER_S * 1e9
        ):
            note = f"stopped, last seen {side(self.moving_at)}"
            self.moving_at = None
            return note
        return None


def side(azimuth: float) -> str:
    """'12° left' — azimuth is positive to the left (AD-9)."""
    if abs(azimuth) < 0.5:
        return "ahead"
    return f"{abs(azimuth):.0f}° {'left' if azimuth > 0 else 'right'}"


def draw(
    image: np.ndarray, events: list[dict], scale: float = 1.0, labels: bool = True
) -> Image.Image:
    """The frame with every event's box drawn on it, labelled with its bearing."""
    h, w, _ = image.shape
    img = Image.fromarray(image, "RGB")
    if scale != 1.0:
        img = img.resize((max(1, round(w * scale)), max(1, round(h * scale))))
    pen = ImageDraw.Draw(img)
    W, H = img.size
    for e in events:
        box = e.get("box")
        if not box:
            continue
        x0, y0, x1, y1 = box[0] * W, box[1] * H, box[2] * W, box[3] * H
        colour = colour_of(e)
        pen.rectangle([x0, y0, x1 - 1, y1 - 1], outline=colour, width=max(2, round(2 * scale)))
        points = [(p[0] * W, p[1] * H) for p in e.get("landmarks") or []]
        if len(points) == 21:
            for a, b in BONES:
                pen.line([points[a], points[b]], fill=colour, width=max(1, round(2 * scale)))
            for x, y in points:
                r = max(1.5, 2.5 * scale)
                pen.ellipse([x - r, y - r, x + r, y + r], fill=(255, 255, 255))
        if not labels or (e.get("type") == "motion" and "azimuth" not in e):
            continue
        name = e.get("label") or e.get("type")
        if e.get("type") == "unexplained_motion":
            name = "?" + (f" at {e['edge']} edge" if e.get("edge") else "")
        if "track" in e:
            name = f"{name} {e['track']}"
        if e.get("side"):
            name = f"{e['side']} {name}"
        if e.get("person"):
            name = f"{e['person']} · {name}"
        label = f"{name} {side(float(e.get('azimuth', 0)))}"
        speed = e.get("velocity_dps")
        if speed and abs(speed[0]) >= 1:
            label += f" {'<' if speed[0] > 0 else '>'} {abs(speed[0]):.0f}°/s"
        ty = y0 - 12 if y0 >= 12 else y1 + 2
        pen.rectangle([x0, ty, x0 + 6 * len(label) + 4, ty + 11], fill=(0, 0, 0))
        pen.text((x0 + 2, ty), label, fill=colour)
    return img


def nearest(frames, captured_ns: int | None, within_ns: int = NEAREST_NS):
    """(frame, offset_ns) for the frame captured nearest `captured_ns`, or None."""
    if captured_ns is None or not frames:
        return None
    ns, image = min(frames, key=lambda f: abs(f[0] - captured_ns))
    offset = ns - captured_ns
    return (image, offset) if abs(offset) <= within_ns else None


def colour_of(e: dict) -> tuple[int, int, int]:
    if e.get("type") == "motion":
        return MOTION
    if e.get("type") == "unexplained_motion":
        return UNKNOWN
    if e.get("label") == "hand":
        return HAND
    return FACE if e.get("label") == "face" else OBJECT


def jpeg(img: Image.Image, quality: int = 75) -> bytes:
    buf = io.BytesIO()
    img.save(buf, "JPEG", quality=quality)
    return buf.getvalue()


# ── the state shared by the dora loop and the web server ───────────────────


CROPS_KEPT = 300


class Watch:
    def __init__(self, history: int, motion: str):
        self.lock = threading.Condition()
        self.frame: tuple[int, int, np.ndarray] | None = None  # seq, captured_ns, image
        self.recent: deque[tuple[int, np.ndarray]] = deque(maxlen=RECENT_FRAMES)
        self.boxes: list[dict] = []  # the latest motion box per node, for the live view
        self.tracks: dict[tuple, dict] = {}  # (node, track) → its latest appeared/moved
        self.names: dict[int, str | None] = {}  # faces track → who (people node)
        self.unexplained: list[dict] = []  # recent unexplained_motion, for the live view
        self.history: deque[dict] = deque(maxlen=history)
        self.thumbs: dict[int, bytes] = {}
        self.health: dict[str, dict] = {}
        self.policy = Policy(motion)
        # Entry ids start from the clock, so a restarted node never reuses a
        # thumbnail URL a browser has already cached from the previous run.
        self.ids = itertools.count(time.time_ns() // 1_000_000)
        self.clients: list[queue.Queue] = []
        self.live_cache: tuple[int, bytes] | None = None
        self.taps = Taps()  # every event, for a recording or a live view (webapi)
        # (faces track, captured_ns) → JPEG of the face its fingerprint was
        # taken from (the faces node's `crop`): an enrolment saves each
        # sample's face beside its fingerprint. ~5 minutes at a face a second.
        self.crops: OrderedDict[tuple[int, int], bytes] = OrderedDict()

    # -- from dora --------------------------------------------------------
    def on_crop(self, track: int, captured_ns: int, image: np.ndarray) -> None:
        data = jpeg(Image.fromarray(image), quality=90)
        with self.lock:
            self.crops[(track, captured_ns)] = data
            while len(self.crops) > CROPS_KEPT:
                self.crops.popitem(last=False)

    def crop(self, track: int, captured_ns: int) -> bytes | None:
        with self.lock:
            return self.crops.get((track, captured_ns))

    def on_frame(self, seq: int, captured_ns: int, image: np.ndarray) -> None:
        with self.lock:
            self.frame = (seq, captured_ns, image)
            self.recent.append((captured_ns, image))
            self.lock.notify_all()

    def on_event(self, e: dict) -> None:
        self.taps.put(e)
        with self.lock:
            if e.get("type") == "health":
                self.health[e.get("node", "?")] = e
                if isinstance(e.get("tracks"), list):
                    # The node's live tracks: forget any of its tracks not
                    # listed — their `disappeared` was lost, or it restarted.
                    alive = set(e["tracks"])
                    node = e.get("node")
                    self.tracks = {
                        k: v for k, v in self.tracks.items() if k[0] != node or k[1] in alive
                    }
                self.broadcast({"kind": "health", "event": e})
                return
            kind = e.get("type")
            if kind == "identified":
                # The people node names a faces-node track (AD-16): draw it.
                self.names[e.get("track")] = e.get("person")
                face = self.tracks.get(("faces", e.get("track")))
                if face:
                    face["person"] = e.get("person")
            elif kind in TRACK_EVENTS:
                if e.get("label") == "face":
                    e = {**e, "person": self.names.get(e.get("track"))}
                self.tracks[(e.get("node"), e.get("track"))] = e
            elif kind == "disappeared":
                self.tracks.pop((e.get("node"), e.get("track")), None)
                if e.get("label") == "face":
                    self.names.pop(e.get("track"), None)
            elif kind == "motion":
                # Each separate region, unlabelled: raw motion is context.
                regions = e.get("regions") or [e]
                self.boxes = [
                    {"type": "motion", "box": r["box"], "captured_ns": e.get("captured_ns", 0)}
                    for r in regions
                ]
            elif kind == "unexplained_motion":
                self.unexplained = [
                    u
                    for u in self.unexplained
                    if e.get("captured_ns", 0) - u.get("captured_ns", 0) < UNEXPLAINED_FRESH_NS
                ] + [e]
            note = self.policy.keep(e)
            if note is not None:
                self.record(e, note)

    def tick(self) -> None:
        with self.lock:
            note = self.policy.stopped()
            if note:
                self.record({"type": "motion", "node": "motion", "ts": time.time()}, note)

    def record(self, e: dict, note: str) -> None:
        """Adds a history entry, with a thumbnail of the frame it names."""
        entry = {"id": next(self.ids), "event": e, "note": note, "thumb": False, "offset_ms": 0}
        found = nearest(self.recent, e.get("captured_ns"))
        if found is not None:
            image, offset = found
            self.thumbs[entry["id"]] = jpeg(draw(image, [e], 0.5, labels=False), quality=70)
            entry["thumb"], entry["offset_ms"] = True, round(offset / 1e6)
        if len(self.history) == self.history.maxlen:
            self.thumbs.pop(self.history[0]["id"], None)
        self.history.append(entry)
        self.broadcast({"kind": "entry", "entry": entry})

    def broadcast(self, message: dict) -> None:
        for q in list(self.clients):
            try:
                q.put_nowait(message)
            except queue.Full:
                pass  # a browser that stopped reading loses messages, not the node

    # -- for the web server -------------------------------------------------
    def live_jpeg(self, after_seq: int, timeout: float) -> tuple[int, bytes] | None:
        """The newest frame after `after_seq`, with fresh boxes drawn, as JPEG.
        Encoded once per frame however many browsers are watching."""
        with self.lock:
            self.lock.wait_for(lambda: self.frame and self.frame[0] != after_seq, timeout)
            if not self.frame or self.frame[0] == after_seq:
                return None
            seq, ns, image = self.frame
            if self.live_cache and self.live_cache[0] == seq:
                return self.live_cache
            boxes = [b for b in self.boxes if abs(ns - b.get("captured_ns", 0)) < BOX_FRESH_NS]
            boxes += list(self.tracks.values())  # tracks stay drawn until they disappear
            boxes += [
                u
                for u in self.unexplained
                if abs(ns - u.get("captured_ns", 0)) < UNEXPLAINED_FRESH_NS
            ]
        data = jpeg(draw(image, boxes))
        with self.lock:
            self.live_cache = (seq, data)
        return seq, data


def watch_names(watch: Watch) -> dict:
    with watch.lock:
        return dict(watch.names)


# ── the web server ────────────────────────────────────────────────────────


def static_file(path: str, dist: Path = DIST) -> tuple[Path, bool] | None:
    """The built file a GET names, and whether it may be cached; any other
    path is a page of the app (/gestures …), so index.html. None if the app
    is not built. Never a file outside `dist`, whatever the path says."""
    index = dist / "index.html"
    if not index.exists():
        return None
    if path.startswith("/assets/"):
        file = (dist / path.lstrip("/")).resolve()
        if file.is_file() and file.is_relative_to(dist.resolve()):
            # Vite puts a hash of the contents in each asset's name: a new
            # build is a new name, so a browser may keep these for ever.
            return file, True
    return index, False


def make_handler(watch: Watch, fps: float, api: Api):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):  # quiet: dora shows stderr as warnings
            pass

        def do_GET(self):
            path = self.path.split("?")[0]
            if path == "/stream":
                self.stream()
            elif path == "/events":
                self.events()
            elif path.startswith("/api/crops/"):
                # /api/crops/<track>/<captured_ns>.jpg — tools/people.py asks
                # for the face behind each fingerprint it enrols.
                try:
                    track, ns = path[len("/api/crops/") :].removesuffix(".jpg").split("/")
                    data = watch.crop(int(track), int(ns))
                except ValueError:
                    data = None
                self.send(*((200, "image/jpeg", data) if data else (404, "text/plain", b"gone")))
            elif path.startswith("/api/people/") and "/crops/" in path:
                found = api.person_crop(path)
                self.send(*((200, "image/jpeg", found) if found else (404, "text/plain", b"gone")))
            elif path.startswith("/thumb/"):
                with watch.lock:
                    data = watch.thumbs.get(int(path[7:].split(".")[0] or 0))
                self.send(*((200, "image/jpeg", data) if data else (404, "text/plain", b"gone")))
            elif path == "/api/gestures/live":
                self.sse(api.gestures_live())
            elif path == "/api/people/live":
                self.sse(api.people_live())
            elif path.startswith("/api/"):
                self.answer(lambda: api.get(path))
            else:
                found = static_file(path)
                if found is None:
                    self.send(
                        503,
                        "text/plain; charset=utf-8",
                        b"the web app is not built: run tools/build-web.sh\n",
                    )
                    return
                file, immutable = found
                self.send(
                    200,
                    TYPES.get(file.suffix, "application/octet-stream"),
                    file.read_bytes(),
                    "public, max-age=31536000, immutable" if immutable else "no-store",
                )

        def do_POST(self):
            path = self.path.split("?")[0]
            # JSON only: a page elsewhere can POST a form here without asking,
            # but a JSON body needs a CORS preflight, which this server never
            # answers — so only this app can change what is registered.
            if not self.headers.get("Content-Type", "").startswith("application/json"):
                self.json(415, {"error": "send JSON"})
                return
            try:
                length = int(self.headers.get("Content-Length") or 0)
                body = json.loads(self.rfile.read(length) or b"{}") if length else {}
            except ValueError:
                self.json(400, {"error": "not JSON"})
                return
            if not isinstance(body, dict):
                self.json(400, {"error": "send an object"})
                return
            self.answer(lambda: api.post(path, body))

        def do_DELETE(self):
            path = self.path.split("?")[0]
            self.answer(lambda: api.delete(path))

        def answer(self, call) -> None:
            try:
                self.json(200, call())
            except Problem as e:
                self.json(e.code, {"error": str(e)})
            except (TypeError, ValueError) as e:
                self.json(400, {"error": str(e)})

        def json(self, code: int, obj: dict) -> None:
            self.send(code, "application/json", json.dumps(obj).encode())

        def send(self, code: int, kind: str, body: bytes, cache: str = "no-store") -> None:
            self.send_response(code)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", cache)
            self.end_headers()
            self.wfile.write(body)

        def sse(self, messages) -> None:
            """A live view's messages as server-sent events, until the page goes."""
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            try:
                self.wfile.write(b": hello\n\n")
                self.wfile.flush()
                for m in messages:
                    self.wfile.write(
                        b": keep-alive\n\n" if m is None else f"data: {json.dumps(m)}\n\n".encode()
                    )
                    self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                pass
            finally:
                messages.close()  # its tap goes with it

        def stream(self) -> None:
            """MJPEG: every browser <img> understands it, no JavaScript needed."""
            self.send_response(200)
            self.send_header("Content-Type", "multipart/x-mixed-replace; boundary=frame")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            seq, period = -1, 1.0 / fps
            try:
                while True:
                    started = time.monotonic()
                    got = watch.live_jpeg(seq, timeout=2.0)
                    if got is None:
                        continue
                    seq, data = got
                    self.wfile.write(
                        b"--frame\r\nContent-Type: image/jpeg\r\n"
                        + f"Content-Length: {len(data)}\r\n\r\n".encode()
                        + data
                        + b"\r\n"
                    )
                    time.sleep(max(0.0, period - (time.monotonic() - started)))
            except (BrokenPipeError, ConnectionResetError):
                pass

        def events(self) -> None:
            """Server-sent events: the history so far, then each new entry."""
            q: queue.Queue = queue.Queue(maxsize=500)
            with watch.lock:
                hello = {
                    "kind": "hello",
                    "history": list(watch.history),
                    "health": list(watch.health.values()),
                    "job": api.public(),
                }
                watch.clients.append(q)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            try:
                self.wfile.write(f"data: {json.dumps(hello)}\n\n".encode())
                while True:
                    try:
                        message = q.get(timeout=15)
                        self.wfile.write(f"data: {json.dumps(message)}\n\n".encode())
                    except queue.Empty:
                        self.wfile.write(b": keep-alive\n\n")
                    self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                pass
            finally:
                with watch.lock:
                    watch.clients.remove(q)

    return Handler


# ── the dora node ─────────────────────────────────────────────────────────


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--port", type=int, default=8095)
    p.add_argument("--history", type=int, default=60, help="entries kept, with their frames")
    p.add_argument("--fps", type=float, default=10.0, help="live view rate cap")
    p.add_argument("--motion", choices=["off", "summary", "all"], default="off")
    args = p.parse_args()

    from dora import Node  # here, so the pure parts import without dora

    watch = Watch(args.history, args.motion)
    api = Api(watch.taps, watch.broadcast, names=lambda: watch_names(watch), crop=watch.crop)
    server = ThreadingHTTPServer((args.host, args.port), make_handler(watch, args.fps, api))
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(f"webwatch: open http://{args.host}:{args.port}", file=sys.stderr, flush=True)
    if not (DIST / "index.html").exists():
        print("webwatch: the web app is not built: run tools/build-web.sh", file=sys.stderr)

    node = Node()
    while True:
        event = node.next(timeout=0.5)
        watch.tick()
        # `next` returns None both on a timeout and once the stream has ended,
        # so the end is taken from the events instead: STOP, or the camera's
        # input closing — with no camera there is nothing left to show.
        if event is None:
            continue
        if event["type"] == "STOP" or (
            event["type"] == "INPUT_CLOSED" and event.get("id") == "frame"
        ):
            break
        if event["type"] != "INPUT":
            continue
        meta = event["metadata"]
        if event["id"] == "crop":
            try:
                face = event["value"].to_numpy(zero_copy_only=False)
                face = face.reshape(meta["height"], meta["width"], 3).copy()
                watch.on_crop(meta["track"], meta["captured_ns"], face)
            except (KeyError, ValueError) as e:
                print(f"webwatch: skipping a face crop: {e}", file=sys.stderr)
            continue
        if event["id"] == "frame":
            try:
                image = event["value"].to_numpy(zero_copy_only=False)
                image = image.reshape(meta["height"], meta["width"], 3).copy()
            except (KeyError, ValueError) as e:
                print(f"webwatch: skipping a frame it cannot show: {e}", file=sys.stderr)
                continue
            watch.on_frame(meta["seq"], meta["captured_ns"], image)
        else:
            for text in event["value"].to_pylist():
                try:
                    watch.on_event(json.loads(text))
                except (TypeError, ValueError):
                    pass
    server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
