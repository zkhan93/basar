"""The web app's JSON API: register, remove and list gestures and people, and
watch recordings and live matching — served by the web node beside the page
and the stream, so one process does it all (`nodes/webwatch.py`).

    GET    /api/gestures              the registered gestures (no landmarks)
    POST   /api/gestures              {name, kind: pose|swipe, role, takes, direction}
    DELETE /api/gestures/<name>
    GET    /api/people                names and counts, never the fingerprints
    POST   /api/people                {name, seconds, add}: enrol, or add samples
    DELETE /api/people/<name>
    GET    /api/people/<name>/samples each sample's index and face crop (or null)
    GET    /api/people/<name>/crops/<file>.jpg
    DELETE /api/people/<name>/samples/<index>
    GET    /api/job                   the recording now, or the last one
    POST   /api/job/cancel
    GET    /api/gestures/live         SSE: each hand's nearest gesture, and the node's decisions
    GET    /api/people/live           SSE: each face, who it is, how like each person

A recording runs in a thread, its steps sent to every open page on
`/events` (kind `job`) — the same steps, and the same words, the tools
print in a terminal (`tools/registry.py`). It holds the same lock files as
the tools, so a terminal and a browser never record at once. It reads the
dataflow's events through a tap on this node's inputs, not ZeroMQ.

The pure part — what a request does to the folders — needs no dora and no
server, and is tested in protocol/tests/test_webapi.py.
"""

from __future__ import annotations

import queue
import sys
import threading
import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))

# tools/, beside this folder: the recording logic, shared with the command line.
import registry
from registry import PLAIN, Busy, Lock

# A recording nobody finishes — the browser closed while it waited for a
# hand — would hold the lock, and the terminal's recorder, for ever.
MAX_JOB_S = 300.0
LIVE_EVERY_S = 0.12  # live status lines to the browser at most ~8 a second
ROLES = ("command", "wake", "ignore")


class Taps:
    """Every event this node's inputs receive, copied to whoever listens:
    a recording, or a page's live view. A listener that stops reading loses
    events, never the node."""

    def __init__(self):
        self.lock = threading.Lock()
        self.queues: list[queue.Queue] = []

    def put(self, e: dict) -> None:
        with self.lock:
            for q in self.queues:
                try:
                    q.put_nowait(e)
                except queue.Full:
                    pass

    @contextmanager
    def tap(self) -> Iterator[Callable[[float], dict | None]]:
        q: queue.Queue = queue.Queue(maxsize=2000)
        with self.lock:
            self.queues.append(q)

        def poll(timeout_s: float) -> dict | None:
            try:
                return q.get(timeout=timeout_s)
            except queue.Empty:
                return None

        try:
            yield poll
        finally:
            with self.lock:
                self.queues.remove(q)


class Problem(Exception):
    """A request that cannot be done: its HTTP status and why."""

    def __init__(self, code: int, message: str):
        super().__init__(message)
        self.code = code


class Api:
    def __init__(
        self,
        taps: Taps,
        broadcast: Callable[[dict], None],
        gestures: Path = registry.GESTURES,
        people: Path = registry.PEOPLE,
        names: Callable[[], dict] = dict,
        crop: Callable[[int, int], bytes | None] | None = None,
    ):
        self.taps = taps
        self.broadcast = broadcast
        self.gestures = gestures
        self.people = people
        # Faces track → who, as the viewer already knows it: the people node
        # names a track once, so a live view opened later would never hear it.
        self.names = names
        # The face behind a fingerprint, from the web node's memory of the
        # faces node's `crop` output: saved beside each enrolled sample.
        self.crop = crop
        self.lock = threading.Lock()
        self.job: dict | None = None
        self.cancel = threading.Event()
        self.ids = 0

    # -- requests ------------------------------------------------------------
    def get(self, path: str) -> dict:
        if path == "/api/gestures":
            rows = registry.gesture_rows(self.gestures)
            return {
                "gestures": rows,
                "threshold": registry.GESTURE_THRESHOLD,
                "recording": self.lock_holder(self.gestures / ".recording"),
            }
        if path == "/api/people":
            return {
                "people": registry.person_rows(self.people),
                "threshold": registry.PERSON_THRESHOLD,
                "recording": self.lock_holder(self.people / ".enrolling"),
            }
        if path == "/api/job":
            return {"job": self.public()}
        if path.startswith("/api/people/") and path.endswith("/samples"):
            name = path[len("/api/people/") : -len("/samples")]
            rows = registry.person_samples(self.people, name)
            if rows is None:
                raise Problem(404, f"no person called {name!r}")
            for r in rows:
                r["crop"] = f"/api/people/{name}/crops/{r['crop']}" if r["crop"] else None
            return {"name": name, "samples": rows}
        raise Problem(404, "no such thing")

    def person_crop(self, path: str) -> bytes | None:
        """/api/people/<name>/crops/<file>.jpg — a sample's face, if it is one."""
        name, _, file = path[len("/api/people/") :].partition("/crops/")
        found = registry.crop_file(self.people, name, file)
        return found.read_bytes() if found else None

    def post(self, path: str, body: dict) -> dict:
        if path == "/api/gestures":
            return self.add_gesture(body)
        if path == "/api/people":
            name = self.name_of(body)
            seconds = float(body.get("seconds") or 30)
            if not 5 <= seconds <= 120:
                raise Problem(400, "between 5 and 120 seconds")
            add = bool(body.get("add"))
            if add and registry.person_samples(self.people, name) is None:
                raise Problem(404, f"no person called {name!r} to add to")
            lock = Lock(self.people, name, ".enrolling")
            return self.start(
                "enrol",
                name,
                lock,
                lambda poll: registry.enrol(
                    poll, name, seconds, self.people, PLAIN, crop=self.crop, add=add
                ),
            )
        if path == "/api/job/cancel":
            self.cancel.set()
            return {"job": self.public()}
        raise Problem(404, "no such thing")

    def delete(self, path: str) -> dict:
        if path.startswith("/api/people/") and "/samples/" in path:
            name, _, index = path[len("/api/people/") :].partition("/samples/")
            if self.job and self.job["state"] == "running" and self.job["name"] == name:
                raise Problem(409, f"{name!r} is being enrolled: wait for it to finish")
            left = registry.remove_sample(self.people, name, int(index) if index.isdigit() else -1)
            if left is None:
                raise Problem(404, f"no sample {index} of {name!r}")
            return {"removed": int(index), "left": left}
        for prefix, folder, what in (
            ("/api/gestures/", self.gestures, "gesture"),
            ("/api/people/", self.people, "person"),
        ):
            if path.startswith(prefix):
                name = path[len(prefix) :]
                if not registry.remove(folder, name):
                    raise Problem(404, f"no {what} called {name!r}")
                return {"removed": name}
        raise Problem(404, "no such thing")

    def add_gesture(self, body: dict) -> dict:
        name = self.name_of(body)
        kind = body.get("kind", "pose")
        if kind == "swipe" and body.get("direction"):
            # Named, not shown: nothing to record, so no job — the answer now.
            if body["direction"] not in registry.DIRECTIONS:
                raise Problem(400, f"a direction is one of {', '.join(registry.DIRECTIONS)}")
            done = registry.add_swipe(self.gestures, name, body["direction"], c=PLAIN)
            if done["stage"] != "done":
                raise Problem(409, done["text"])
            return {"done": done}
        lock = Lock(self.gestures, name)
        if kind == "swipe":
            return self.start(
                "swipe",
                name,
                lock,
                lambda poll: registry.record_swipe(poll, name, self.gestures, PLAIN),
            )
        if kind != "pose":
            raise Problem(400, "a gesture is a pose or a swipe")
        role = body.get("role", "command")
        if role not in ROLES:
            raise Problem(400, f"a role is one of {', '.join(ROLES)}")
        takes = int(body.get("takes") or 3)
        if not 1 <= takes <= 10:
            raise Problem(400, "between 1 and 10 takes")
        return self.start(
            role,
            name,
            lock,
            lambda poll: registry.record_pose(poll, name, role, takes, self.gestures, PLAIN),
        )

    @staticmethod
    def name_of(body: dict) -> str:
        name = str(body.get("name", "")).strip()
        if not registry.valid_name(name):
            raise Problem(400, "a name is lowercase letters, digits, _ and -, e.g. thumbs_up")
        return name

    @staticmethod
    def lock_holder(path: Path) -> str | None:
        """Who holds a recording lock — the terminal, perhaps — or None."""
        try:
            name, _, pid = path.read_text().partition(" ")
        except OSError:
            return None
        alive = pid.strip().isdigit() and Path(f"/proc/{pid.strip()}").exists()
        return name if alive else None

    # -- the recording -------------------------------------------------------
    def start(self, what: str, name: str, lock: Lock, progress) -> dict:
        """Takes the lock here, in the request, so a second recording is
        refused (409) at once rather than failing later in its thread."""
        with self.lock:
            if self.job and self.job["state"] == "running":
                raise Problem(409, f"already recording {self.job['name']!r}: finish that first")
            try:
                lock.__enter__()
            except Busy as e:
                raise Problem(409, str(e)) from None
            self.ids += 1
            self.cancel.clear()
            self.job = {
                "id": self.ids,
                "what": what,
                "name": name,
                "state": "running",
                "started": time.time(),
                "lines": [],
                "live": None,
            }
        threading.Thread(target=self.run, args=(lock, progress), daemon=True).start()
        return {"job": self.public()}

    def run(self, lock: Lock, progress) -> None:
        job, sent = self.job, 0.0
        try:
            with self.taps.tap() as poll:
                steps = progress(poll)
                for s in steps:
                    if self.cancel.is_set() or time.time() - job["started"] > MAX_JOB_S:
                        steps.close()
                        job["state"] = "cancelled"
                        job["lines"].append(
                            "cancelled — nothing was changed"
                            if self.cancel.is_set()
                            else f"stopped after {MAX_JOB_S:g} s — nothing was changed"
                        )
                        break
                    text = s["text"].strip()
                    if s["live"]:
                        job["live"] = {**s, "text": text}
                        if time.monotonic() - sent < LIVE_EVERY_S:
                            continue
                    else:
                        job["live"] = None
                        job["lines"].append(text)
                        if s["stage"] in ("done", "failed"):
                            job["state"] = s["stage"]
                    sent = time.monotonic()
                    self.broadcast({"kind": "job", "job": self.public()})
                else:
                    if job["state"] == "running":
                        job["state"] = "failed"
        except Exception as e:  # noqa: BLE001 — a recording's bug must not kill the node
            job["state"] = "failed"
            job["lines"].append(f"failed: {e}")
            print(f"webapi: recording {job['name']!r} failed: {e!r}", file=sys.stderr)
        finally:
            lock.__exit__(None, None, None)
            job["live"] = None
            self.broadcast({"kind": "job", "job": self.public()})

    def public(self) -> dict | None:
        return dict(self.job) if self.job else None

    # -- live views ------------------------------------------------------------
    def gestures_live(self) -> Iterator[dict | None]:
        """Each hand's nearest registered pose, as `gestures.py test` shows
        it, and what the gestures node decides; None on quiet, for a
        keep-alive. The registry is read again every 2 s: it may change."""
        matcher, loaded, sent = None, 0.0, {}
        with self.taps.tap() as poll:
            while True:
                if time.monotonic() - loaded > 2.0:
                    matcher = registry.Matcher(registry.load(self.gestures))
                    loaded = time.monotonic()
                e = poll(15.0)
                kind = e and e.get("type")
                if kind == "hand_pose":
                    track = e.get("track")
                    if time.monotonic() - sent.get(track, 0.0) < LIVE_EVERY_S:
                        continue
                    sent[track] = time.monotonic()
                    near = matcher.nearest(e.get("landmarks") or [], e.get("side", "right"))
                    d, name, role = near or (None, None, None)
                    yield {
                        "kind": "hand",
                        "track": track,
                        "side": e.get("side"),
                        "nearest": name,
                        "role": role,
                        "distance": None if d is None else round(d, 3),
                        "match": d is not None and d <= registry.GESTURE_THRESHOLD,
                    }
                elif kind == "disappeared" and e.get("label") == "hand":
                    sent.pop(e.get("track"), None)
                    yield {"kind": "gone", "track": e.get("track")}
                elif kind in ("gesture_armed", "gesture", "gesture_disarmed", "gestures"):
                    yield {"kind": "event", "event": e}
                elif e is None:
                    yield None

    def people_live(self) -> Iterator[dict | None]:
        """Each face in view: who the people node says it is, and how like
        each registered person its fingerprint is, as `people.py test`."""
        people, loaded = {}, 0.0
        named: dict = self.names()
        with self.taps.tap() as poll:
            while True:
                if time.monotonic() - loaded > 2.0:
                    people = {
                        n: p.get("vectors", []) for n, p in registry.load(self.people).items()
                    }
                    loaded = time.monotonic()
                e = poll(15.0)
                kind = e and e.get("type")
                if kind == "identified":
                    named[e.get("track")] = e.get("person")
                    yield {"kind": "identified", "track": e.get("track"), "person": e.get("person")}
                elif kind == "fingerprint":
                    sims = registry.similarities(people, e.get("vector") or [])
                    yield {
                        "kind": "face",
                        "track": e.get("track"),
                        "face_px": e.get("face_px"),
                        # absent: not decided yet; None: no one registered
                        **({"person": named[e["track"]]} if e.get("track") in named else {}),
                        "similar": [[n, round(s, 3)] for s, n in sims[:3]],
                    }
                elif kind == "disappeared" and e.get("label") == "face":
                    named.pop(e.get("track"), None)
                    yield {"kind": "gone", "track": e.get("track")}
                elif kind == "people":
                    yield {"kind": "event", "event": e}
                elif e is None:
                    yield None
