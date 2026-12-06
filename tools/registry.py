"""What Basar has registered — gestures and people — and how to record them.

The one copy of the recording logic, used by the command line
(`tools/gestures.py`, `tools/people.py`) and by the web app's node
(`nodes/webapi.py`). Before the web app it lived in the two tools; a second
copy in the node would have drifted the first time a threshold changed.

Each recording is a generator of progress steps, so the caller decides how
to show it: the tools print each step's `text` (a `live` one redrawn in
place, the rest as lines), the web node sends the steps to the browser as
they are. Events come from a `poll(timeout_s) -> dict | None` callable,
not a socket: the tools poll ZeroMQ (`zmq_poll`), the node a queue the
dataflow fills — so it needs no ZeroMQ of its own.

A recording does not take the lock itself: the caller holds `Lock` around
it, so the web node can refuse a second recording (409) before it starts.

`basar-gestures` and `basar-people` re-read the folders every second, so a
file written or removed here takes effect with no restart.
"""

from __future__ import annotations

import json
import math
import os
import re
import shutil
import time
import urllib.request
from collections.abc import Callable, Iterator
from pathlib import Path
from types import SimpleNamespace

REPO = Path(__file__).resolve().parent.parent
GESTURES = REPO / "gestures"
PEOPLE = REPO / "people"
NAME = re.compile(r"[a-z0-9][a-z0-9_-]{0,31}")

# ── gestures: the numbers gesture.rs uses ─────────────────────────────────
RESOLUTION = (640, 360)  # cameras/pi-bot-imx708-wide.json
GESTURE_THRESHOLD = 0.35  # gesture.rs THRESHOLD: mean point distance, in palm sizes
SWIPE_PALMS = 1.0  # gesture.rs SWIPE_PALMS
SWIPE_WINDOW_S = 1.0  # gesture.rs SWIPE_WINDOW_S
TAKE_S = 1.5
EVERY = 3  # keep every 3rd pose of a take: 15 fps → ~8 samples a take
DIRECTIONS = ("left", "right", "up", "down")

# ── people: the numbers people.rs uses ────────────────────────────────────
PERSON_THRESHOLD = 0.45  # people.rs THRESHOLD: cosine similarity
# protocol/README.md says below ~40 px a fingerprint is a guess — but at the
# user's desk their face is 35–48 px (measured 2026-12-05), and a floor of 40
# dropped most of an enrolment. 32 keeps those, and still drops the far-off.
MIN_FACE_PX = 32

# A step's text is coloured for a terminal and plain for the browser: the
# same words either way, chosen here once.
COLOUR = SimpleNamespace(
    GREEN="\033[32m", RED="\033[31m", YELLOW="\033[33m", BOLD="\033[1m", DIM="\033[2m",
    RESET="\033[0m",
)  # fmt: skip
PLAIN = SimpleNamespace(GREEN="", RED="", YELLOW="", BOLD="", DIM="", RESET="")

Poll = Callable[[float], "dict | None"]
Progress = Iterator[dict]


def step(stage: str, text: str, live: bool = False, **fields) -> dict:
    """One progress step: `live` ones are a status line, redrawn in place;
    a recording ends with stage `done` or `failed`."""
    return {"stage": stage, "text": text, "live": live, **fields}


def valid_name(name: str) -> bool:
    return bool(NAME.fullmatch(name))


def events(poll: Poll, until: float, quiet_s: float) -> Iterator[dict | None]:
    """Events until `until`, or None every `quiet_s` of quiet, so callers can redraw."""
    while time.time() < until:
        yield poll(quiet_s)


def zmq_poll(endpoint: str, topic: bytes = b"basar.") -> Poll:
    """A `poll` reading the bridge's events from ZeroMQ, for the tools."""
    import zmq  # here: the web node reads its events from the dataflow instead

    sock = zmq.Context().socket(zmq.SUB)
    sock.connect(endpoint)
    sock.setsockopt(zmq.SUBSCRIBE, topic)

    def poll(timeout_s: float) -> dict | None:
        if sock.poll(round(timeout_s * 1000)):
            return json.loads(sock.recv_multipart()[-1])
        return None

    return poll


class Busy(Exception):
    """Someone else is recording."""


class Lock:
    """One recorder at a time. Two at once each recorded the same hand — an
    open palm went into both `open_palm` and `fist` (2026-12-03). A file,
    not a lock in memory, so the command line and the web node see each
    other's; it names a pid, so a recorder that died does not hold it."""

    def __init__(self, folder: Path, name: str, file: str = ".recording"):
        self.path = folder / file
        self.name = name

    def __enter__(self):
        self.path.parent.mkdir(exist_ok=True)
        if self.path.exists():
            name, _, pid = self.path.read_text().partition(" ")
            if pid.strip().isdigit() and Path(f"/proc/{pid.strip()}").exists():
                raise Busy(f"already recording {name!r} (pid {pid.strip()}): finish that first")
        self.path.write_text(f"{self.name} {os.getpid()}")
        return self

    def __exit__(self, *_):
        self.path.unlink(missing_ok=True)


def load(folder: Path, warn: Callable[[str], None] = lambda _: None) -> dict[str, dict]:
    out = {}
    for f in sorted(folder.glob("*.json")):
        try:
            out[f.stem] = json.loads(f.read_text())
        except (OSError, ValueError) as e:
            warn(f"{f.name}: {e}")
    return out


def write(folder: Path, name: str, doc: dict, indent: int | None = None) -> None:
    """Atomically: the node polls the folder and must never read half a file."""
    folder.mkdir(exist_ok=True)
    tmp = folder / f".{name}.json.part"
    tmp.write_text(json.dumps(doc, indent=indent))
    tmp.rename(folder / f"{name}.json")


def remove(folder: Path, name: str) -> bool:
    """False if there was no such file. The name is checked first: it
    arrives from the web too, and `../x` must not reach outside the folder.
    A person's face crops (`people/<name>/`) go with them."""
    path = folder / f"{name}.json"
    if not valid_name(name) or not path.exists():
        return False
    path.unlink()
    if (folder / name).is_dir():
        shutil.rmtree(folder / name)
    return True


# ── gestures ──────────────────────────────────────────────────────────────


def normalise(landmarks: list, side: str) -> list[tuple[float, float]] | None:
    """gesture.rs `normalise`, again: the wrist at the origin, palm-sized,
    left hands mirrored. Written twice on purpose, like the bearing maths:
    `test` shows what the node will compare, without asking the node."""
    w, h = RESOLUTION
    p = [(x * w, y * h) for x, y, *_ in landmarks]
    if len(p) != 21:
        return None
    palm = (sum(math.dist(p[0], p[i]) for i in (5, 9, 13, 17)) + math.dist(p[5], p[17])) / 5
    if palm < 1e-6:
        return None
    m = -1.0 if side == "left" else 1.0
    return [(m * (x - p[0][0]) / palm, (y - p[0][1]) / palm) for x, y in p]


def palm_at(landmarks: list) -> tuple[float, float, float]:
    """gesture.rs `observe`, again: the palm's centre (wrist and finger
    bases) and size, in pixels."""
    w, h = RESOLUTION
    p = [(x * w, y * h) for x, y, *_ in landmarks]
    idx = (0, 5, 9, 13, 17)
    cx, cy = sum(p[i][0] for i in idx) / 5, sum(p[i][1] for i in idx) / 5
    palm = (sum(math.dist(p[0], p[i]) for i in (5, 9, 13, 17)) + math.dist(p[5], p[17])) / 5
    return cx, cy, palm


def distance(a, b) -> float:
    return sum(math.dist(p, q) for p, q in zip(a, b)) / 21


def match(recorded, seen) -> float:
    """gesture.rs `match_distance`: the nearer of the pose and its mirror
    image — a side-on hand's left-or-right is often guessed wrong."""
    return min(distance(recorded, seen), distance(recorded, [(-x, y) for x, y in seen]))


def clean(take: list[dict]) -> list[dict]:
    """Drops samples far from the rest of their take — the hand on its way
    into or out of the pose: kept are those within 0.4 palm sizes of the
    take's most central sample."""
    poses = [normalise(s["landmarks"], s["side"]) for s in take]
    if len(poses) < 3:
        return take
    centre = min(poses, key=lambda p: sum(match(p, q) for q in poses))
    return [s for s, p in zip(take, poses) if match(centre, p) <= 0.4]


# What each direction name is in the picture, for a person to check.
PICTURE = {
    "left": "rightward across the picture",
    "right": "leftward across the picture",
    "up": "up the picture",
    "down": "down the picture",
}


def direction_of(dx: float, dy: float) -> str:
    """gesture.rs's names for a movement in the image: the person's own
    directions if they faced the camera, so the image's right is `left`."""
    if abs(dx) >= abs(dy):
        return "left" if dx > 0 else "right"
    return "up" if dy < 0 else "down"


def gesture_rows(folder: Path = GESTURES) -> list[dict]:
    """The registered gestures as the web lists them: no landmarks."""
    rows = []
    for name, g in load(folder).items():
        rows.append(
            {
                "name": name,
                "role": g.get("role", "command"),
                "kind": g.get("kind", "pose"),
                "direction": g.get("direction"),
                "samples": len(g.get("samples", [])),
                "recorded": g.get("recorded"),
            }
        )
    return rows


class Matcher:
    """The nearest registered pose to a hand, as `test` shows it."""

    def __init__(self, gestures: dict[str, dict]):
        self.poses = {}
        for name, g in gestures.items():
            poses = [
                normalise(s["landmarks"], s.get("side", "right")) for s in g.get("samples", [])
            ]
            self.poses[name] = (g.get("role", "command"), [p for p in poses if p])
        self.swipes = {
            g.get("direction"): n for n, g in gestures.items() if g.get("kind") == "swipe"
        }

    def nearest(self, landmarks: list, side: str) -> tuple[float, str, str] | None:
        """(distance, name, role) of the nearest pose, or None with no pose to be near."""
        pose = normalise(landmarks, side)
        if not pose:
            return None
        near = sorted(
            (min(match(s, pose) for s in samples), name, role)
            for name, (role, samples) in self.poses.items()
            if samples
        )
        return near[0] if near else None


def check_swipe(folder: Path, name: str, direction: str) -> str | None:
    """Why `name` cannot be the `direction` swipe, or None if it can."""
    for other, g in load(folder).items():
        if g.get("kind") == "swipe" and g.get("direction") == direction and other != name:
            return (
                f"{other!r} is already the {direction} swipe — remove it first "
                f"(tools/gestures.py remove {other}): one name per direction"
            )
    return None


def add_swipe(folder: Path, name: str, direction: str, shown: bool = False, c=COLOUR) -> dict:
    """Registers a swipe by its direction: a `done` or `failed` step."""
    problem = check_swipe(folder, name, direction)
    if problem:
        return step("failed", problem)
    replaced = (folder / f"{name}.json").exists()
    write(
        folder,
        name,
        {
            "name": name,
            "role": "command",
            "kind": "swipe",
            "direction": direction,
            "recorded": time.strftime("%Y-%m-%d %H:%M"),
        },
        indent=1,
    )
    return step(
        "done",
        f"{c.GREEN}{c.BOLD}{'Replaced' if replaced else 'Registered'} {name!r}{c.RESET}: "
        + (
            "after the wake gesture, sweep that hand the way you showed. "
            if shown
            else f"after the wake gesture, move that hand to your {direction}. "
        )
        + "Try it: tools/gestures.py test",
        replaced=replaced,
        direction=direction,
    )


def _wait_for_hand(poll: Poll, hold_s: float, c) -> Iterator[dict | tuple]:
    """Waits, however long, until one hand has been in view for `hold_s`;
    yields `waiting` steps, then the hand's track as a tuple. The take
    follows that hand only — not a second one in view."""
    track, since, seen_at = None, None, 0.0
    for e in events(poll, float("inf"), 0.1):
        if e and e.get("type") == "hand_pose" and track in (None, e["track"]):
            seen_at, track = time.time(), e["track"]
            since = since or seen_at
        if time.time() - seen_at > 0.5:
            since, track = None, None
        if since and time.time() - since >= hold_s:
            yield (track, seen_at)
            return
        yield step("waiting", f"  {c.DIM}waiting for your hand…{c.RESET}", live=True)


def record_pose(
    poll: Poll, name: str, role: str, takes: int = 3, folder: Path = GESTURES, c=COLOUR
) -> Progress:
    """Records a held pose (`role` command, wake or ignore) in `takes` takes."""
    yield step(
        "start",
        f"\n{c.BOLD}Recording {role} gesture {name!r}{c.RESET}: {takes} takes of "
        f"{TAKE_S:g} s.\nUse one hand; hold the pose still while it says HOLD.\n"
        "Each take waits until it sees your hand, then counts down 3 s.\n",
        takes=takes,
    )
    samples: list[dict] = []
    take = 0
    while take < takes:
        yield step(
            "take",
            f"{c.YELLOW}{c.BOLD}▶ Take {take + 1}/{takes}{c.RESET}: get your hand into the pose…",
            take=take + 1,
        )
        n = 0
        # Wait, however long, until a hand is in view: the countdown starts
        # only then (it ran take after take into an empty room, 2026-12-03).
        for got_hand in _wait_for_hand(poll, 0.5, c):
            if isinstance(got_hand, tuple):
                track, seen_at = got_hand
            else:
                yield got_hand
        countdown = time.time() + 3.0
        for e in events(poll, countdown, 0.1):
            if e and e.get("type") == "hand_pose" and e["track"] == track:
                seen_at = time.time()
            seen = time.time() - seen_at < 0.5
            hand = (
                f"{c.GREEN}{c.BOLD}hand seen{c.RESET}"
                if seen
                else f"{c.RED}{c.BOLD}no hand{c.RESET}"
            )
            left = countdown - time.time()
            yield step(
                "countdown",
                f"  starting in {left:3.1f}s  │ {hand}",
                live=True,
                left=left,
                hand=seen,
            )
        got: list[dict] = []
        end = time.time() + TAKE_S
        for e in events(poll, end, 0.1):
            if e and e.get("type") == "hand_pose" and e["track"] == track:
                n += 1
                seen_at = time.time()
                if n % EVERY == 1:
                    got.append({"side": e["side"], "landmarks": e["landmarks"]})
            seen = time.time() - seen_at < 0.5
            hand = (
                f"{c.GREEN}{c.BOLD}HOLD{c.RESET}"
                if seen
                else f"{c.RED}{c.BOLD}no hand — hold it up!{c.RESET}"
            )
            left = end - time.time()
            yield step(
                "hold",
                f"  {hand} {left:3.1f}s  │ {len(got)} samples",
                live=True,
                left=left,
                hand=seen,
                samples=len(got),
            )
        kept = clean(got)
        if len(kept) < 3:
            yield step(
                "unsteady",
                f"  {c.RED}only {len(kept)} steady samples — hold the pose still; again.{c.RESET}",
            )
            continue
        samples += kept
        take += 1
        dropped = f", {len(got) - len(kept)} unsteady dropped" if len(kept) < len(got) else ""
        yield step(
            "took", f"  {c.GREEN}✓ take {take}: {len(kept)} samples{dropped}{c.RESET}", take=take
        )
        if take < takes:
            yield step("relax", f"  {c.DIM}relax, and vary it a little for the next one{c.RESET}")
            time.sleep(1.5)
    # Too like a gesture already registered? Then the two would be confused.
    mine = [normalise(s["landmarks"], s["side"]) for s in samples]
    for other, g in load(folder).items():
        # Two ignore poses alike are harmless: either way, nothing happens.
        if other == name or (role == "ignore" and g.get("role") == "ignore"):
            continue
        theirs = [normalise(s["landmarks"], s.get("side", "right")) for s in g.get("samples", [])]
        theirs = [q for q in theirs if q]
        if not theirs:
            continue  # a swipe: nothing to look like
        near = [min(match(q, p) for q in theirs) for p in mine if p]
        close = sum(d <= GESTURE_THRESHOLD for d in near)
        if near and close > len(near) / 3:
            yield step(
                "warning",
                f"{c.RED}{c.BOLD}warning:{c.RESET}{c.RED} {close} of {len(near)} samples look "
                f"like {other!r} — the two will be confused. Make them more different, or "
                f"remove one (tools/gestures.py remove {other}).{c.RESET}",
                like=other,
            )
    if role == "wake":
        # One wake gesture at a time: the old one becomes a command.
        for other, g in load(folder).items():
            if g.get("role") == "wake" and other != name:
                g["role"] = "command"
                write(folder, other, g, indent=1)
                yield step(
                    "demoted",
                    f"{c.YELLOW}{other!r} was the wake gesture; it is a command now{c.RESET}",
                )
    replaced = (folder / f"{name}.json").exists()
    write(
        folder,
        name,
        {
            "name": name,
            "role": role,
            "kind": "pose",
            "resolution": list(RESOLUTION),
            "recorded": time.strftime("%Y-%m-%d %H:%M"),
            "samples": samples,
        },
        indent=1,
    )
    yield step(
        "done",
        f"\n{c.GREEN}{c.BOLD}{'Replaced' if replaced else 'Registered'} {name!r}{c.RESET} "
        f"({role}, {len(samples)} samples). Try it: tools/gestures.py test",
        replaced=replaced,
    )


def record_swipe(poll: Poll, name: str, folder: Path = GESTURES, c=COLOUR) -> Progress:
    """A swipe shown, not named: for someone side-on to the camera (the
    user, at a desk with the camera beside it, 2026-12-03), "my right" is
    no fixed way across the image. Shown twice; the two must agree."""
    yield step(
        "start",
        f"\n{c.BOLD}Recording swipe {name!r}{c.RESET}: show the movement twice.\n"
        "Hold your hand up still; when it says MOVE, sweep it the way you mean, "
        "the way you will when using it.\n",
    )
    shown: list[str] = []
    while len(shown) < 2:
        yield step(
            "show",
            f"{c.YELLOW}{c.BOLD}▶ Show {len(shown) + 1}/2{c.RESET}: hand up, still…",
            show=len(shown) + 1,
        )
        for got_hand in _wait_for_hand(poll, 1.0, c):
            if isinstance(got_hand, tuple):
                track = got_hand[0]
            else:
                yield got_hand
        # Judged as the node judges it: the first moment the hand is far
        # enough from where it started, and straight enough. Not the
        # farthest point of the window — after a sweep the hand drops to
        # the desk, and that drop was taken for the swipe ("went
        # different ways", "went diagonally"; the logged palm positions,
        # 2026-12-04).
        start, hit = None, None
        most = 0.0
        end = time.time() + SWIPE_WINDOW_S + 0.5
        for e in events(poll, end, 0.1):
            if e and e.get("type") == "hand_pose" and e["track"] == track:
                x, y, palm = palm_at(e["landmarks"])
                start = start or (x, y, palm)
                dx, dy = x - start[0], y - start[1]
                along, across = max(abs(dx), abs(dy)), min(abs(dx), abs(dy))
                most = max(most, along / start[2])
                if along / start[2] >= SWIPE_PALMS and along >= 2 * across:
                    hit = (dx, dy, along / start[2])
                    break
            left = end - time.time()
            yield step(
                "move",
                f"  {c.GREEN}{c.BOLD}MOVE{c.RESET} {left:3.1f}s │ {most:3.1f} palms",
                live=True,
                left=left,
                palms=most,
            )
        if not hit:
            yield step(
                "not_swipe",
                f"  {c.RED}not a swipe: {most:3.1f} palms at most — sweep at least "
                f"{SWIPE_PALMS:g}, straight, within a second; again.{c.RESET}",
            )
            continue
        dx, dy, palms = hit
        shown.append(direction_of(dx, dy))
        yield step(
            "shown",
            f"  {c.GREEN}✓ {palms:3.1f} palms, {PICTURE[shown[-1]]}{c.RESET}",
            direction=shown[-1],
        )
        time.sleep(1.0)
    if shown[0] != shown[1]:
        yield step(
            "failed",
            f"{c.RED}the two went different ways ({PICTURE[shown[0]]}, then "
            f"{PICTURE[shown[1]]}) — run it again; nothing was changed.{c.RESET}",
        )
        return
    yield add_swipe(folder, name, shown[0], shown=True, c=c)


# ── people ────────────────────────────────────────────────────────────────


def cosine(a: list[float], b: list[float]) -> float:
    dot = sum(x * y for x, y in zip(a, b))
    na, nb = math.sqrt(sum(x * x for x in a)), math.sqrt(sum(x * x for x in b))
    return dot / (na * nb) if na and nb else 0.0


def person_rows(folder: Path = PEOPLE) -> list[dict]:
    """The registered people as the web lists them: names and counts, never
    the fingerprints themselves (AD-16: they stay in this folder)."""
    return [
        {
            "name": n,
            "fingerprints": len(p.get("vectors", [])),
            "crops": sum(1 for c in p.get("crops", []) if c),
            "enrolled": p.get("enrolled"),
        }
        for n, p in load(folder).items()
    ]


# A person's samples: `vectors[i]` is a fingerprint, `crops[i]` the file in
# `people/<name>/` holding the face it was taken from — or null, for samples
# enrolled before crops existed (2026-12-05) or whose face was not to hand.
# Two lists side by side, not a list of objects, so `people.rs`, which reads
# only `vectors`, needed no change.


def person_samples(folder: Path, name: str) -> list[dict] | None:
    """Each sample's index and face file (or None); None if no such person."""
    if not valid_name(name) or not (folder / f"{name}.json").exists():
        return None
    p = json.loads((folder / f"{name}.json").read_text())
    crops = p.get("crops", [])
    return [
        {"index": i, "crop": crops[i] if i < len(crops) else None}
        for i in range(len(p.get("vectors", [])))
    ]


def crop_file(folder: Path, name: str, file: str) -> Path | None:
    """A person's face crop, if it is one: nothing outside their folder."""
    if not valid_name(name) or not re.fullmatch(r"[0-9a-z_-]+\.jpg", file):
        return None
    path = folder / name / file
    return path if path.is_file() else None


def remove_sample(folder: Path, name: str, index: int) -> int | None:
    """Removes one sample — a blink, someone else's face — and its crop.
    Returns how many are left (removing the last removes the person), or
    None if there is no such person or sample."""
    if not valid_name(name) or not (folder / f"{name}.json").exists():
        return None
    p = json.loads((folder / f"{name}.json").read_text())
    vectors, crops = p.get("vectors", []), p.get("crops", [])
    if not 0 <= index < len(vectors):
        return None
    crops += [None] * (len(vectors) - len(crops))
    vectors.pop(index)
    gone = crops.pop(index)
    if gone and (path := crop_file(folder, name, gone)):
        path.unlink()
    if not vectors:
        remove(folder, name)
        return 0
    write(folder, name, {**p, "vectors": vectors, "crops": crops})
    return len(vectors)


def http_crop(web: str = "http://127.0.0.1:8095") -> Callable[[int, int], bytes | None]:
    """The face behind a fingerprint, from the web node (the faces node's
    `crop` reaches only it: pixels stay off ZeroMQ, AD-2). For the command
    line; the web node looks in its own memory instead."""

    def crop(track: int, captured_ns: int) -> bytes | None:
        try:
            with urllib.request.urlopen(
                f"{web}/api/crops/{track}/{captured_ns}.jpg", timeout=2
            ) as r:
                return r.read()
        except OSError:
            return None

    return crop


def similarities(people: dict[str, list], vector: list[float]) -> list[tuple[float, str]]:
    """How like each registered person a fingerprint is, most like first."""
    return sorted(
        ((max(cosine(vector, v) for v in vs), n) for n, vs in people.items() if vs),
        reverse=True,
    )


def enrol(
    poll: Poll,
    name: str,
    seconds: float = 30.0,
    folder: Path = PEOPLE,
    c=COLOUR,
    crop: Callable[[int, int], bytes | None] | None = None,
    add: bool = False,
) -> Progress:
    """Collects one face's fingerprints for `seconds`: the biggest in view.
    `crop` finds the face each was taken from, saved beside it; `add` keeps
    the person's samples and adds these, to improve an enrolment."""
    before = load(folder).get(name) if add else None
    if add and not before:
        yield step("failed", f"{c.RED}no one called {name!r} to add to — enrol them first{c.RESET}")
        return
    yield step(
        "start",
        f"\n{c.BOLD}{'Adding to' if add else 'Enrolling'} {name!r}{c.RESET}: "
        f"{seconds:g} s of your face.\n"
        "Sit where you will be when you use it. Look at the camera, turn your head a "
        "little, look at your desk — the way it will see you.\n",
        seconds=seconds,
    )
    # Wait for a face, then follow the biggest one's track.
    track, vectors, sizes, seen = None, [], [], []
    yield step("waiting", f"{c.DIM}waiting for a face…{c.RESET}", live=True)
    for e in events(poll, float("inf"), 0.2):
        if e and e.get("type") == "fingerprint" and e["face_px"] >= MIN_FACE_PX:
            track = e["track"]
            vectors.append(e["vector"])
            sizes.append(e["face_px"])
            seen.append((e["track"], e.get("captured_ns", 0)))
            break
        # A step on quiet too, though the terminal shows nothing new: the
        # web node checks for a cancel between steps.
        yield step("waiting", f"{c.DIM}waiting for a face…{c.RESET}", live=True)
    end = time.time() + seconds
    seen_at = time.time()
    for e in events(poll, end, 0.2):
        # The same face — or, when its track was lost, the next one big
        # enough (a turned head can end a track).
        if (
            e
            and e.get("type") == "fingerprint"
            and (e["track"] == track or time.time() - seen_at > 2)
            and e["face_px"] >= MIN_FACE_PX
        ):
            track, seen_at = e["track"], time.time()
            vectors.append(e["vector"])
            sizes.append(e["face_px"])
            seen.append((e["track"], e.get("captured_ns", 0)))
        left = end - time.time()
        yield step(
            "recording",
            f"  {c.GREEN}{c.BOLD}recording{c.RESET} {left:4.1f}s │ "
            f"{len(vectors)} fingerprints" + (f" │ face {sizes[-1]:.0f} px" if sizes else ""),
            live=True,
            left=left,
            fingerprints=len(vectors),
        )
    if len(vectors) < 5:
        yield step(
            "failed",
            f"{c.RED}only {len(vectors)} fingerprints — is the face node fingerprinting every "
            f"second (robot.yml --fingerprint-every 1), and your face in view? Again.{c.RESET}",
        )
        return
    # Drop fingerprints unlike the rest — another face that crept in. When
    # adding, "the rest" includes the samples the person already has.
    old_vectors = before.get("vectors", []) if before else []
    pool = vectors + old_vectors
    centre = max(pool, key=lambda v: sum(cosine(v, w) for w in pool))
    keep = [i for i, v in enumerate(vectors) if cosine(v, centre) >= PERSON_THRESHOLD]
    kept = [vectors[i] for i in keep]
    if len(kept) < len(vectors):
        yield step(
            "dropped",
            f"{c.DIM}dropped {len(vectors) - len(kept)} fingerprints unlike the rest{c.RESET}",
        )
    for other, p in load(folder).items():
        if other == name:
            continue
        best = max((cosine(v, w) for v in kept for w in p.get("vectors", [])), default=0.0)
        if best >= PERSON_THRESHOLD:
            yield step(
                "warning",
                f"{c.RED}{c.BOLD}warning:{c.RESET}{c.RED} this face looks like {other!r} "
                f"(similarity {best:.2f}) — the two may be confused.{c.RESET}",
                like=other,
            )
    replaced = (folder / f"{name}.json").exists() and not add
    if replaced and (folder / name).is_dir():
        shutil.rmtree(folder / name)  # the old samples' faces go with them
    files = save_crops(folder, name, [seen[i] for i in keep], crop)
    old_crops = before.get("crops", []) if before else []
    old_crops = old_crops + [None] * (len(old_vectors) - len(old_crops))
    write(
        folder,
        name,
        {
            "name": name,
            "model": "sface-2021dec",
            "enrolled": (before or {}).get("enrolled") or time.strftime("%Y-%m-%d %H:%M"),
            "updated": time.strftime("%Y-%m-%d %H:%M"),
            "vectors": old_vectors + kept,
            "crops": old_crops + files,
        },
    )
    faces = sum(1 for f in files if f)
    verb = "Added to" if add else "Replaced" if replaced else "Registered"
    yield step(
        "done",
        f"{c.GREEN}{c.BOLD}{verb} {name!r}{c.RESET} ({len(kept)} fingerprints"
        + (f", {len(old_vectors) + len(kept)} in all" if add else "")
        + f"; {faces} with their face). Check it: tools/people.py test",
        replaced=replaced,
    )


def save_crops(
    folder: Path, name: str, seen: list[tuple[int, int]], crop: Callable | None
) -> list[str | None]:
    """Each sample's face, as `people/<name>/<captured_ns>.jpg`; None where
    the face was not to hand (no web node, or it had moved on)."""
    files: list[str | None] = []
    for track, captured_ns in seen:
        data = crop(track, captured_ns) if crop else None
        if not data:
            files.append(None)
            continue
        (folder / name).mkdir(parents=True, exist_ok=True)
        file = f"{captured_ns}.jpg"
        (folder / name / file).write_bytes(data)
        files.append(file)
    return files


def show(progress: Progress) -> int:
    """Prints a recording's steps the way the tools always have — live ones
    redrawn on one line — and returns its exit code: 0 done, 1 failed."""
    live, last = False, None
    for s in progress:
        last = s
        if s["live"]:
            print(f"\r\033[K{s['text']}", end="", flush=True)
            live = True
            continue
        if live:
            print()
            live = False
        print(s["text"])
    if live:
        print()
    return 0 if last and last["stage"] == "done" else 1
