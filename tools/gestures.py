#!/usr/bin/env python3
"""Register, remove, list and try Basar's hand gestures.

    .venv/bin/python tools/gestures.py list
    .venv/bin/python tools/gestures.py record <name> [--wake | --ignore] [--takes 3]
    .venv/bin/python tools/gestures.py record-swipe <name>
    .venv/bin/python tools/gestures.py add-swipe <name> --direction left|right|up|down
    .venv/bin/python tools/gestures.py remove <name>
    .venv/bin/python tools/gestures.py test

A gesture is a held hand pose, saved as `gestures/<name>.json`: a few
recorded examples of the hands node's `hand_pose` landmarks. `basar-gestures`
reads the folder again whenever it changes, so `record` and `remove` take
effect at once. One gesture is the **wake** gesture (`--wake`): hold it ~1 s
to arm, then hold a command ~0.4 s within 4 s (PLAN.md phase C).

An **ignore** pose (`--ignore`) is never a gesture: record the hands that
must *not* arm it — a fist, a relaxed hand — and a pose nearer one of them
than the wake pose is left alone.

A **swipe** is a command too, defined by its direction instead of recorded:
once armed, move the hand that woke it ~1 palm width that way within a
second. `add-swipe` names the direction as if you faced the camera (`right`
is your right); side-on to it, `record-swipe` instead: show the movement
twice and it learns which way that is.

`record` guides you with a countdown and a live line — green when your hand
is seen — and records each take for 1.5 s while you hold the pose; vary it a
little between takes (angle, distance) so it is recognised that way too.
`test` shows, live, which gesture your hand is nearest and how near, and
prints what the node decides (armed, a gesture, disarmed).

Needs the dataflow running (the hands node; for `test`, the gestures node).
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import sys
import time
from pathlib import Path

import zmq

REPO = Path(__file__).resolve().parent.parent
GESTURES = REPO / "gestures"
RESOLUTION = (640, 360)  # cameras/pi-bot-imx708-wide.json
THRESHOLD = 0.35  # gesture.rs THRESHOLD: mean point distance, in palm sizes
SWIPE_PALMS = 1.0  # gesture.rs SWIPE_PALMS
SWIPE_WINDOW_S = 1.0  # gesture.rs SWIPE_WINDOW_S
TAKE_S = 1.5
EVERY = 3  # keep every 3rd pose of a take: 15 fps → ~8 samples a take
GREEN, RED, YELLOW, BOLD, DIM, RESET = (
    "\033[32m",
    "\033[31m",
    "\033[33m",
    "\033[1m",
    "\033[2m",
    "\033[0m",
)


def subscribe(endpoint: str) -> zmq.Socket:
    sock = zmq.Context().socket(zmq.SUB)
    sock.connect(endpoint)
    sock.setsockopt(zmq.SUBSCRIBE, b"")
    return sock


def events(sock: zmq.Socket, until: float):
    """Events from the bridge until `until`, or None every 0.1 s of quiet."""
    while time.time() < until:
        if sock.poll(100):
            yield json.loads(sock.recv_multipart()[-1])
        else:
            yield None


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


def load() -> dict[str, dict]:
    out = {}
    for f in sorted(GESTURES.glob("*.json")):
        try:
            out[f.stem] = json.loads(f.read_text())
        except (OSError, ValueError) as e:
            print(f"{RED}{f.name}: {e}{RESET}")
    return out


def write(name: str, doc: dict) -> None:
    """Atomically: the node polls the folder and must never read half a file."""
    GESTURES.mkdir(exist_ok=True)
    tmp = GESTURES / f".{name}.json.part"
    tmp.write_text(json.dumps(doc, indent=1))
    tmp.rename(GESTURES / f"{name}.json")


# ── commands ──────────────────────────────────────────────────────────────


def cmd_list(_args) -> int:
    gestures = load()
    if not gestures:
        print("no gestures yet — tools/gestures.py record <name> --wake, then some commands")
        return 0
    for name, g in gestures.items():
        role = {"wake": f"{YELLOW}wake{RESET}   ", "ignore": f"{DIM}ignore{RESET} "}.get(
            g.get("role"), "command"
        )
        what = (
            f"swipe {g.get('direction')}"
            if g.get("kind") == "swipe"
            else f"{len(g.get('samples', []))} samples, recorded {g.get('recorded', '?')}"
        )
        print(f"  {role}  {BOLD}{name:16}{RESET} {what}")
    if not any(g.get("role") == "wake" for g in gestures.values()):
        print(f"{RED}no wake gesture: commands will never be recognised{RESET}")
    return 0


def cmd_add_swipe(args) -> int:
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,31}", args.name):
        print("a name is lowercase letters, digits, _ and -, e.g. swipe_right")
        return 2
    for name, g in load().items():
        if g.get("kind") == "swipe" and g.get("direction") == args.direction and name != args.name:
            print(
                f"{name!r} is already the {args.direction} swipe — remove it first "
                f"(tools/gestures.py remove {name}): one name per direction"
            )
            return 1
    replaced = (GESTURES / f"{args.name}.json").exists()
    write(
        args.name,
        {
            "name": args.name,
            "role": "command",
            "kind": "swipe",
            "direction": args.direction,
            "recorded": time.strftime("%Y-%m-%d %H:%M"),
        },
    )
    print(
        f"{GREEN}{BOLD}{'Replaced' if replaced else 'Registered'} {args.name!r}{RESET}: "
        + (
            "after the wake gesture, sweep that hand the way you showed. "
            if getattr(args, "shown", False)
            else f"after the wake gesture, move that hand to your {args.direction}. "
        )
        + "Try it: tools/gestures.py test"
    )
    return 0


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


def cmd_record_swipe(args) -> int:
    """A swipe shown, not named: for someone side-on to the camera (the
    user, at a desk with the camera beside it, 2026-12-03), "my right" is
    no fixed way across the image. Shown twice; the two must agree."""
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,31}", args.name):
        print("a name is lowercase letters, digits, _ and -, e.g. swipe_right")
        return 2
    with Lock(args.name):
        sock = subscribe(args.endpoint)
        print(
            f"\n{BOLD}Recording swipe {args.name!r}{RESET}: show the movement twice.\n"
            "Hold your hand up still; when it says MOVE, sweep it the way you mean, "
            "the way you will when using it.\n"
        )
        shown: list[str] = []
        while len(shown) < 2:
            print(f"{YELLOW}{BOLD}▶ Show {len(shown) + 1}/2{RESET}: hand up, still…")
            track, since, seen_at = None, None, 0.0
            for e in events(sock, float("inf")):
                if e and e.get("type") == "hand_pose" and track in (None, e["track"]):
                    seen_at, track = time.time(), e["track"]
                    since = since or seen_at
                if time.time() - seen_at > 0.5:
                    since, track = None, None
                if since and time.time() - since >= 1.0:
                    break
                print(f"\r\033[K  {DIM}waiting for your hand…{RESET}", end="", flush=True)
            # Judged as the node judges it: the first moment the hand is far
            # enough from where it started, and straight enough. Not the
            # farthest point of the window — after a sweep the hand drops to
            # the desk, and that drop was taken for the swipe ("went
            # different ways", "went diagonally"; the logged palm positions,
            # 2026-12-04).
            start, hit = None, None
            most = 0.0
            end = time.time() + SWIPE_WINDOW_S + 0.5
            for e in events(sock, end):
                if e and e.get("type") == "hand_pose" and e["track"] == track:
                    x, y, palm = palm_at(e["landmarks"])
                    start = start or (x, y, palm)
                    dx, dy = x - start[0], y - start[1]
                    along, across = max(abs(dx), abs(dy)), min(abs(dx), abs(dy))
                    most = max(most, along / start[2])
                    if along / start[2] >= SWIPE_PALMS and along >= 2 * across:
                        hit = (dx, dy, along / start[2])
                        break
                print(
                    f"\r\033[K  {GREEN}{BOLD}MOVE{RESET} {end - time.time():3.1f}s │ "
                    f"{most:3.1f} palms",
                    end="",
                    flush=True,
                )
            if not hit:
                print(
                    f"\n  {RED}not a swipe: {most:3.1f} palms at most — sweep at least "
                    f"{SWIPE_PALMS:g}, straight, within a second; again.{RESET}"
                )
                continue
            dx, dy, palms = hit
            shown.append(direction_of(dx, dy))
            print(f"\n  {GREEN}✓ {palms:3.1f} palms, {PICTURE[shown[-1]]}{RESET}")
            time.sleep(1.0)
        if shown[0] != shown[1]:
            print(
                f"{RED}the two went different ways ({PICTURE[shown[0]]}, then "
                f"{PICTURE[shown[1]]}) — run it again; nothing was changed.{RESET}"
            )
            return 1
        args.direction, args.shown = shown[0], True
        return cmd_add_swipe(args)


def cmd_remove(args) -> int:
    path = GESTURES / f"{args.name}.json"
    if not path.exists():
        print(f"no gesture called {args.name!r}")
        return 1
    path.unlink()
    print(f"removed {args.name!r} — the gestures node forgets it within a second")
    return 0


class Lock:
    """One recorder at a time. Two at once each recorded the same hand — an
    open palm went into both `open_palm` and `fist` (2026-12-03)."""

    def __init__(self, name: str):
        self.path = GESTURES / ".recording"
        self.name = name

    def __enter__(self):
        GESTURES.mkdir(exist_ok=True)
        if self.path.exists():
            name, _, pid = self.path.read_text().partition(" ")
            if pid.strip().isdigit() and Path(f"/proc/{pid.strip()}").exists():
                raise SystemExit(
                    f"already recording {name!r} (pid {pid.strip()}): finish that first"
                )
        self.path.write_text(f"{self.name} {os.getpid()}")
        return self

    def __exit__(self, *_):
        self.path.unlink(missing_ok=True)


def clean(take: list[dict]) -> list[dict]:
    """Drops samples far from the rest of their take — the hand on its way
    into or out of the pose: kept are those within 0.4 palm sizes of the
    take's most central sample."""
    poses = [normalise(s["landmarks"], s["side"]) for s in take]
    if len(poses) < 3:
        return take
    centre = min(poses, key=lambda p: sum(match(p, q) for q in poses))
    return [s for s, p in zip(take, poses) if match(centre, p) <= 0.4]


def cmd_record(args) -> int:
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,31}", args.name):
        print("a name is lowercase letters, digits, _ and -, e.g. thumbs_up")
        return 2
    with Lock(args.name):
        return record(args)


def record(args) -> int:
    sock = subscribe(args.endpoint)
    role = "wake" if args.wake else "ignore" if args.ignore else "command"
    print(
        f"\n{BOLD}Recording {role} gesture {args.name!r}{RESET}: {args.takes} takes of "
        f"{TAKE_S:g} s.\nUse one hand; hold the pose still while it says HOLD.\n"
        "Each take waits until it sees your hand, then counts down 3 s.\n"
    )
    samples: list[dict] = []
    take = 0
    while take < args.takes:
        print(f"{YELLOW}{BOLD}▶ Take {take + 1}/{args.takes}{RESET}: get your hand into the pose…")
        seen_at, n = 0.0, 0
        # Wait, however long, until a hand is in view: the countdown starts
        # only then (it ran take after take into an empty room, 2026-12-03).
        # The take follows that hand only — not a second one in view.
        since, track = None, None
        for e in events(sock, float("inf")):
            if e and e.get("type") == "hand_pose" and track in (None, e["track"]):
                seen_at, track = time.time(), e["track"]
                since = since or seen_at
            if time.time() - seen_at > 0.5:
                since, track = None, None
            if since and time.time() - since >= 0.5:
                break
            print(f"\r\033[K  {DIM}waiting for your hand…{RESET}", end="", flush=True)
        countdown = time.time() + 3.0
        for e in events(sock, countdown):
            if e and e.get("type") == "hand_pose" and e["track"] == track:
                seen_at = time.time()
            hand = (
                f"{GREEN}{BOLD}hand seen{RESET}"
                if time.time() - seen_at < 0.5
                else f"{RED}{BOLD}no hand{RESET}"
            )
            print(
                f"\r\033[K  starting in {countdown - time.time():3.1f}s  │ {hand}",
                end="",
                flush=True,
            )
        got: list[dict] = []
        end = time.time() + TAKE_S
        for e in events(sock, end):
            if e and e.get("type") == "hand_pose" and e["track"] == track:
                n += 1
                seen_at = time.time()
                if n % EVERY == 1:
                    got.append({"side": e["side"], "landmarks": e["landmarks"]})
            hand = (
                f"{GREEN}{BOLD}HOLD{RESET}"
                if time.time() - seen_at < 0.5
                else f"{RED}{BOLD}no hand — hold it up!{RESET}"
            )
            print(
                f"\r\033[K  {hand} {end - time.time():3.1f}s  │ {len(got)} samples",
                end="",
                flush=True,
            )
        kept = clean(got)
        if len(kept) < 3:
            print(f"\n  {RED}only {len(kept)} steady samples — hold the pose still; again.{RESET}")
            continue
        samples += kept
        take += 1
        dropped = f", {len(got) - len(kept)} unsteady dropped" if len(kept) < len(got) else ""
        print(f"\n  {GREEN}✓ take {take}: {len(kept)} samples{dropped}{RESET}")
        if take < args.takes:
            print(f"  {DIM}relax, and vary it a little for the next one{RESET}")
            time.sleep(1.5)
    # Too like a gesture already registered? Then the two would be confused.
    mine = [normalise(s["landmarks"], s["side"]) for s in samples]
    for name, g in load().items():
        # Two ignore poses alike are harmless: either way, nothing happens.
        if name == args.name or (role == "ignore" and g.get("role") == "ignore"):
            continue
        theirs = [normalise(s["landmarks"], s.get("side", "right")) for s in g.get("samples", [])]
        theirs = [q for q in theirs if q]
        if not theirs:
            continue  # a swipe: nothing to look like
        near = [min(match(q, p) for q in theirs) for p in mine if p]
        close = sum(d <= THRESHOLD for d in near)
        if near and close > len(near) / 3:
            print(
                f"{RED}{BOLD}warning:{RESET}{RED} {close} of {len(near)} samples look like "
                f"{name!r} — the two will be confused. Make them more different, or remove "
                f"one (tools/gestures.py remove {name}).{RESET}"
            )
    if role == "wake":
        # One wake gesture at a time: the old one becomes a command.
        for name, g in load().items():
            if g.get("role") == "wake" and name != args.name:
                g["role"] = "command"
                write(name, g)
                print(f"{YELLOW}{name!r} was the wake gesture; it is a command now{RESET}")
    replaced = (GESTURES / f"{args.name}.json").exists()
    write(
        args.name,
        {
            "name": args.name,
            "role": role,
            "kind": "pose",
            "resolution": list(RESOLUTION),
            "recorded": time.strftime("%Y-%m-%d %H:%M"),
            "samples": samples,
        },
    )
    print(
        f"\n{GREEN}{BOLD}{'Replaced' if replaced else 'Registered'} {args.name!r}{RESET} "
        f"({role}, {len(samples)} samples). Try it: tools/gestures.py test"
    )
    return 0


def cmd_test(args) -> int:
    sock = subscribe(args.endpoint)
    gestures = {}
    for name, g in load().items():
        poses = [normalise(s["landmarks"], s.get("side", "right")) for s in g.get("samples", [])]
        gestures[name] = (g.get("role", "command"), [p for p in poses if p])
    if not gestures:
        print("no gestures yet — record some first")
        return 1
    print(
        f"{BOLD}Trying gestures{RESET} (Ctrl-C to stop). The line shows the nearest gesture;"
        f" under {THRESHOLD} it matches.\n"
    )
    swipes = {g.get("direction"): n for n, g in load().items() if g.get("kind") == "swipe"}
    if swipes:
        print(f"{DIM}swipes: {', '.join(f'{d} → {n}' for d, n in swipes.items())}{RESET}")
    last, seen_at = "", 0.0
    armed = None  # (track, x, y) where the armed palm started
    try:
        for e in events(sock, float("inf")):
            kind = e and e.get("type")
            if kind == "hand_pose":
                pose = normalise(e["landmarks"], e["side"])
                if not pose:
                    continue
                seen_at = time.time()
                near = sorted(
                    (min(match(s, pose) for s in samples), name, role)
                    for name, (role, samples) in gestures.items()
                    if samples
                )
                if not near:
                    continue  # only swipes registered: nothing to be near
                d, name, role = near[0]
                mark = (
                    f"{DIM}no match{RESET}"
                    if d > THRESHOLD
                    else f"{DIM}ignored{RESET}"
                    if role == "ignore"
                    else f"{GREEN}{BOLD}MATCH{RESET}"
                )
                tag = {"wake": f"{YELLOW}wake{RESET}", "ignore": f"{DIM}ignore{RESET}"}.get(
                    role, "cmd"
                )
                last = (
                    f"{e['side']:5} hand {e['track']:4} │ nearest {BOLD}{name}{RESET} ({tag}) "
                    f"{d:4.2f} {mark}"
                )
                if armed and armed[0] == e["track"] and swipes:
                    x, y, palm = palm_at(e["landmarks"])
                    if armed[1] is None:
                        armed = (armed[0], x, y)
                    dx = (x - armed[1]) / palm
                    # gesture.rs's naming: the image's right is "left".
                    heads = swipes.get("left" if dx > 0 else "right", "no swipe that way")
                    last += (
                        f" │ {YELLOW}moved {abs(dx):3.1f} palms → {heads}{RESET}"
                        f" (swipe at {SWIPE_PALMS:g})"
                    )
            elif kind == "gesture_armed":
                armed = (e["track"], None, None)
                print(
                    f"\r\033[K{YELLOW}{BOLD}● ARMED{RESET} by {e['side']} hand {e['track']} "
                    f"({e['wake']}) — show a command within {e['armed_s']:g} s"
                )
            elif kind == "gesture":
                armed = None
                how = (
                    f"travelled {e.get('travel')} palms in {e['held_s']} s"
                    if e.get("kind") == "swipe"
                    else f"held {e['held_s']} s, distance {e['distance']}"
                )
                print(
                    f"\r\033[K{GREEN}{BOLD}★ GESTURE {e['name']}{RESET} — {e['side']} hand "
                    f"{e['track']}, {how}"
                )
            elif kind == "gesture_disarmed":
                armed = None
                print(f"\r\033[K{DIM}○ disarmed ({e['reason']}){RESET}")
            elif kind == "gestures":
                print(f"\r\033[K{DIM}node has: wake {e['wake']}, commands {e['commands']}{RESET}")
            line = last if time.time() - seen_at < 0.5 else f"{RED}no hand{RESET}"
            print(f"\r\033[K  {line}", end="", flush=True)
    except KeyboardInterrupt:
        print()
    return 0


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--endpoint", default="tcp://127.0.0.1:5560")
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("list")
    r = sub.add_parser("record")
    r.add_argument("name")
    who = r.add_mutually_exclusive_group()
    who.add_argument("--wake", action="store_true", help="this is the wake gesture")
    who.add_argument("--ignore", action="store_true", help="a pose that must never count")
    r.add_argument("--takes", type=int, default=3)
    rs = sub.add_parser("record-swipe", help="show a swipe's direction (side-on to the camera)")
    rs.add_argument("name")
    sw = sub.add_parser("add-swipe")
    sw.add_argument("name")
    sw.add_argument("--direction", required=True, choices=["left", "right", "up", "down"])
    rm = sub.add_parser("remove")
    rm.add_argument("name")
    sub.add_parser("test")
    args = p.parse_args()
    return {
        "list": cmd_list,
        "record": cmd_record,
        "add-swipe": cmd_add_swipe,
        "record-swipe": cmd_record_swipe,
        "remove": cmd_remove,
        "test": cmd_test,
    }[args.cmd](args)


if __name__ == "__main__":
    sys.exit(main())
