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
The recording itself is `tools/registry.py`, shared with the web app (`web/`):
both hold the same lock, so only one of them records at a time.
"""

from __future__ import annotations

import argparse
import sys
import time

import registry
from registry import (
    COLOUR,
    GESTURES,
    SWIPE_PALMS,
    Busy,
    Lock,
    Matcher,
    palm_at,
)

THRESHOLD = registry.GESTURE_THRESHOLD
GREEN, RED, YELLOW, BOLD, DIM, RESET = (
    COLOUR.GREEN,
    COLOUR.RED,
    COLOUR.YELLOW,
    COLOUR.BOLD,
    COLOUR.DIM,
    COLOUR.RESET,
)


def load() -> dict[str, dict]:
    return registry.load(GESTURES, lambda m: print(f"{RED}{m}{RESET}"))


def valid(name: str) -> bool:
    if registry.valid_name(name):
        return True
    print("a name is lowercase letters, digits, _ and -, e.g. thumbs_up")
    return False


def locked(name: str, progress) -> int:
    """`progress` shown while holding the recording lock, shared with the
    web app: one recorder at a time, whichever starts it."""
    try:
        with Lock(GESTURES, name):
            return registry.show(progress)
    except Busy as e:
        raise SystemExit(str(e)) from None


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
    if not registry.valid_name(args.name):
        print("a name is lowercase letters, digits, _ and -, e.g. swipe_right")
        return 2
    done = registry.add_swipe(GESTURES, args.name, args.direction)
    print(done["text"])
    return 0 if done["stage"] == "done" else 1


def cmd_record_swipe(args) -> int:
    if not registry.valid_name(args.name):
        print("a name is lowercase letters, digits, _ and -, e.g. swipe_right")
        return 2
    return locked(args.name, registry.record_swipe(registry.zmq_poll(args.endpoint), args.name))


def cmd_remove(args) -> int:
    if not registry.remove(GESTURES, args.name):
        print(f"no gesture called {args.name!r}")
        return 1
    print(f"removed {args.name!r} — the gestures node forgets it within a second")
    return 0


def cmd_record(args) -> int:
    if not valid(args.name):
        return 2
    role = "wake" if args.wake else "ignore" if args.ignore else "command"
    poll = registry.zmq_poll(args.endpoint)
    return locked(args.name, registry.record_pose(poll, args.name, role, args.takes))


def cmd_test(args) -> int:
    poll = registry.zmq_poll(args.endpoint)
    gestures = load()
    matcher = Matcher(gestures)
    if not gestures:
        print("no gestures yet — record some first")
        return 1
    print(
        f"{BOLD}Trying gestures{RESET} (Ctrl-C to stop). The line shows the nearest gesture;"
        f" under {THRESHOLD} it matches.\n"
    )
    swipes = matcher.swipes
    if swipes:
        print(f"{DIM}swipes: {', '.join(f'{d} → {n}' for d, n in swipes.items())}{RESET}")
    last, seen_at = "", 0.0
    armed = None  # (track, x, y) where the armed palm started
    try:
        for e in registry.events(poll, float("inf"), 0.1):
            kind = e and e.get("type")
            if kind == "hand_pose":
                if not registry.normalise(e["landmarks"], e["side"]):
                    continue
                seen_at = time.time()
                near = matcher.nearest(e["landmarks"], e["side"])
                if not near:
                    continue  # only swipes registered: nothing to be near
                d, name, role = near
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
    sw.add_argument("--direction", required=True, choices=registry.DIRECTIONS)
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
