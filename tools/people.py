#!/usr/bin/env python3
"""Register, remove, list and check the people Basar knows (AD-16).

    .venv/bin/python tools/people.py enrol <name> [--seconds 30]
    .venv/bin/python tools/people.py list
    .venv/bin/python tools/people.py remove <name>
    .venv/bin/python tools/people.py test

A person is `people/<name>.json`: a few fingerprints of their face, as the
faces node takes them. `basar-people` reads the folder again whenever it
changes, so `enrol` and `remove` take effect at once; it then names faces
(`identified`), and the gestures node, with `--people registered`, listens
only to registered people's hands.

`enrol` watches for one face — the biggest in view — and collects its
fingerprints for `--seconds` while you sit as you will when using the robot:
look at the camera, turn your head a little, look at your desk. Not in git:
these are your family's faces.

`test` shows, live, each face in view: who the people node says it is, and
how similar its fingerprints are to each registered person.

Needs the dataflow running (the faces node; for `test`, the people node).
The enrolment itself is `tools/registry.py`, shared with the web app (`web/`).
"""

from __future__ import annotations

import argparse
import shutil
import sys

import registry
from registry import COLOUR, PEOPLE, Busy, Lock

THRESHOLD = registry.PERSON_THRESHOLD
GREEN, RED, YELLOW, BOLD, DIM, RESET = (
    COLOUR.GREEN,
    COLOUR.RED,
    COLOUR.YELLOW,
    COLOUR.BOLD,
    COLOUR.DIM,
    COLOUR.RESET,
)


def load() -> dict[str, dict]:
    return registry.load(PEOPLE, lambda m: print(f"{RED}{m}{RESET}"))


def cmd_list(_args) -> int:
    people = load()
    if not people:
        print("no one registered — anyone's gestures count. tools/people.py enrol <name>")
        return 0
    for name, p in people.items():
        print(
            f"  {BOLD}{name:16}{RESET} {len(p.get('vectors', []))} fingerprints, "
            f"enrolled {p.get('enrolled', '?')}"
        )
    return 0


def cmd_remove(args) -> int:
    if not registry.remove(PEOPLE, args.name):
        print(f"no one called {args.name!r}")
        return 1
    print(f"removed {args.name!r} — the people node forgets them within a second")
    return 0


def cmd_enrol(args) -> int:
    if not registry.valid_name(args.name):
        print("a name is lowercase letters, digits, _ and -, e.g. zeeshan")
        return 2
    # A lock as gestures have: the web app can enrol too, and two
    # enrolments at once would each take whichever face was biggest.
    try:
        with Lock(PEOPLE, args.name, ".enrolling"):
            poll = registry.zmq_poll(args.endpoint, b"event")
            return registry.show(registry.enrol(poll, args.name, args.seconds))
    except Busy as e:
        raise SystemExit(str(e).replace("recording", "enrolling")) from None


def cmd_test(args) -> int:
    poll = registry.zmq_poll(args.endpoint, b"event")
    people = {n: p.get("vectors", []) for n, p in load().items()}
    print(
        f"{BOLD}Who is in view{RESET} (Ctrl-C to stop): the people node's answer, and how "
        f"similar each face is to each registered person (≥ {THRESHOLD} is them).\n"
    )
    named: dict[int, str | None] = {}
    lines: dict[int, str] = {}
    drawn = 1  # rows the last redraw used
    try:
        for e in registry.events(poll, float("inf"), 0.2):
            kind = e and e.get("type")
            if kind == "identified":
                named[e["track"]] = e["person"]
            elif kind == "fingerprint":
                sims = registry.similarities(people, e["vector"])
                who = named.get(e["track"], "…")
                tag = (
                    f"{GREEN}{BOLD}{who}{RESET}"
                    if who not in (None, "…")
                    else f"{YELLOW}no one registered{RESET}"
                    if who is None
                    else f"{DIM}…{RESET}"
                )
                near = "  ".join(f"{n} {s:.2f}" for s, n in sims[:3]) or "nobody registered"
                lines[e["track"]] = f"face {e['track']:4} ({e['face_px']:3.0f} px): {tag}  │ {near}"
            elif kind == "disappeared" and e.get("label") == "face":
                lines.pop(e["track"], None)
                named.pop(e["track"], None)
            elif kind == "people":
                print(f"\r\033[K{DIM}people node has: {e['names']}{RESET}")
                drawn = 1
            elif kind in ("gesture_armed", "gesture"):
                what = "● ARMED" if kind == "gesture_armed" else f"★ {e['name']}"
                print(f"\r\033[K{what} by {e.get('person') or 'someone unregistered'}")
                drawn = 1
            # One line per face, redrawn in place: on one line, three faces
            # ran past the terminal's width, wrapped, and every redraw left
            # a copy behind (2026-12-05).
            rows = list(lines.values()) or [f"{DIM}no face{RESET}"]
            width = shutil.get_terminal_size().columns
            up = f"\033[{drawn - 1}F" if drawn > 1 else "\r"
            print(up + "".join(f"\033[K  {r[: width + 20]}\n" for r in rows[:-1]), end="")
            print(f"\033[K  {rows[-1][: width + 20]}", end="")
            if len(rows) < drawn:
                print("\033[J", end="")
            drawn = len(rows)
            sys.stdout.flush()
    except KeyboardInterrupt:
        print()
    return 0


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--endpoint", default="tcp://127.0.0.1:5560")
    sub = p.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("enrol")
    e.add_argument("name")
    e.add_argument("--seconds", type=float, default=30.0)
    sub.add_parser("list")
    rm = sub.add_parser("remove")
    rm.add_argument("name")
    sub.add_parser("test")
    args = p.parse_args()
    return {"enrol": cmd_enrol, "list": cmd_list, "remove": cmd_remove, "test": cmd_test}[args.cmd](
        args
    )


if __name__ == "__main__":
    sys.exit(main())
