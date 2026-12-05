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
"""

from __future__ import annotations

import argparse
import json
import math
import re
import shutil
import sys
import time
from pathlib import Path

import zmq

REPO = Path(__file__).resolve().parent.parent
PEOPLE = REPO / "people"
THRESHOLD = 0.45  # people.rs THRESHOLD: cosine similarity
# protocol/README.md says below ~40 px a fingerprint is a guess — but at the
# user's desk their face is 35–48 px (measured 2026-12-05), and a floor of 40
# dropped most of an enrolment. 32 keeps those, and still drops the far-off.
MIN_FACE_PX = 32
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
    sock.setsockopt(zmq.SUBSCRIBE, b"event")
    return sock


def events(sock: zmq.Socket, until: float):
    """Events until `until`; None every 0.2 s of quiet, so callers can redraw."""
    while time.time() < until:
        yield json.loads(sock.recv_multipart()[-1]) if sock.poll(200) else None


def cosine(a: list[float], b: list[float]) -> float:
    dot = sum(x * y for x, y in zip(a, b))
    na, nb = math.sqrt(sum(x * x for x in a)), math.sqrt(sum(x * x for x in b))
    return dot / (na * nb) if na and nb else 0.0


def load() -> dict[str, dict]:
    out = {}
    for f in sorted(PEOPLE.glob("*.json")):
        try:
            out[f.stem] = json.loads(f.read_text())
        except (OSError, ValueError) as e:
            print(f"{RED}{f.name}: {e}{RESET}")
    return out


def write(name: str, doc: dict) -> None:
    """Atomically: the node polls the folder and must never read half a file."""
    PEOPLE.mkdir(exist_ok=True)
    tmp = PEOPLE / f".{name}.json.part"
    tmp.write_text(json.dumps(doc))
    tmp.rename(PEOPLE / f"{name}.json")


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
    path = PEOPLE / f"{args.name}.json"
    if not path.exists():
        print(f"no one called {args.name!r}")
        return 1
    path.unlink()
    print(f"removed {args.name!r} — the people node forgets them within a second")
    return 0


def cmd_enrol(args) -> int:
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,31}", args.name):
        print("a name is lowercase letters, digits, _ and -, e.g. zeeshan")
        return 2
    sock = subscribe(args.endpoint)
    print(
        f"\n{BOLD}Enrolling {args.name!r}{RESET}: {args.seconds:g} s of your face.\n"
        "Sit where you will be when you use it. Look at the camera, turn your head a "
        "little, look at your desk — the way it will see you.\n"
    )
    # Wait for a face, then follow the biggest one's track.
    track, vectors, sizes, seen_at = None, [], [], 0.0
    print(f"{DIM}waiting for a face…{RESET}", end="", flush=True)
    for e in events(sock, float("inf")):
        if e and e.get("type") == "fingerprint" and e["face_px"] >= MIN_FACE_PX:
            track = e["track"]
            vectors.append(e["vector"])
            sizes.append(e["face_px"])
            break
    end = time.time() + args.seconds
    seen_at = time.time()
    for e in events(sock, end):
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
        print(
            f"\r\033[K  {GREEN}{BOLD}recording{RESET} {end - time.time():4.1f}s │ "
            f"{len(vectors)} fingerprints" + (f" │ face {sizes[-1]:.0f} px" if sizes else ""),
            end="",
            flush=True,
        )
    print()
    if len(vectors) < 5:
        print(
            f"{RED}only {len(vectors)} fingerprints — is the face node fingerprinting every "
            f"second (robot.yml --fingerprint-every 1), and your face in view? Again.{RESET}"
        )
        return 1
    # Drop fingerprints unlike the rest — another face that crept in.
    centre = max(vectors, key=lambda v: sum(cosine(v, w) for w in vectors))
    kept = [v for v in vectors if cosine(v, centre) >= THRESHOLD]
    if len(kept) < len(vectors):
        print(f"{DIM}dropped {len(vectors) - len(kept)} fingerprints unlike the rest{RESET}")
    for name, p in load().items():
        if name == args.name:
            continue
        best = max(
            (cosine(v, w) for v in kept for w in p.get("vectors", [])),
            default=0.0,
        )
        if best >= THRESHOLD:
            print(
                f"{RED}{BOLD}warning:{RESET}{RED} this face looks like {name!r} "
                f"(similarity {best:.2f}) — the two may be confused.{RESET}"
            )
    replaced = (PEOPLE / f"{args.name}.json").exists()
    write(
        args.name,
        {
            "name": args.name,
            "model": "sface-2021dec",
            "enrolled": time.strftime("%Y-%m-%d %H:%M"),
            "vectors": kept,
        },
    )
    print(
        f"{GREEN}{BOLD}{'Replaced' if replaced else 'Registered'} {args.name!r}{RESET} "
        f"({len(kept)} fingerprints). Check it: tools/people.py test"
    )
    return 0


def cmd_test(args) -> int:
    sock = subscribe(args.endpoint)
    people = {n: p.get("vectors", []) for n, p in load().items()}
    print(
        f"{BOLD}Who is in view{RESET} (Ctrl-C to stop): the people node's answer, and how "
        f"similar each face is to each registered person (≥ {THRESHOLD} is them).\n"
    )
    named: dict[int, str | None] = {}
    lines: dict[int, str] = {}
    drawn = 1  # rows the last redraw used
    try:
        for e in events(sock, float("inf")):
            kind = e and e.get("type")
            if kind == "identified":
                named[e["track"]] = e["person"]
            elif kind == "fingerprint":
                sims = sorted(
                    (
                        (max(cosine(e["vector"], v) for v in vs), n)
                        for n, vs in people.items()
                        if vs
                    ),
                    reverse=True,
                )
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
