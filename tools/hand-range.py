#!/usr/bin/env python3
"""How far away does Basar still find a hand? A guided test, for a person.

Walks you through standing at 1, 2, 3 and 4 m with an open palm raised, and
shows live, a few times a second, whether the hands node finds your hand,
how big it is, and how far away you seem (from your face's size and the
camera's focal length — rough: the camera file's fx is not measured). At
each distance it saves the web view's frame, and at the end prints a table.

    .venv/bin/python tools/hand-range.py [--endpoint tcp://127.0.0.1:5560]
        [--web http://127.0.0.1:8095] [--out DIR] [--distances 1,2,3,4]

Needs the dataflow running (hands node and web view). PLAN.md phase B4.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import urllib.request
from pathlib import Path

import zmq

FX = 259.0  # cameras/pi-bot-imx708-wide.json — from the datasheet, not measured
FACE_M = 0.15  # a face is ~15 cm across, about what YuNet's box spans
WALK_S = 6.0  # time to get to the next distance
MEASURE_S = 12.0  # then this long counted
GREEN, RED, YELLOW, BOLD, DIM, RESET = (
    "\033[32m",
    "\033[31m",
    "\033[33m",
    "\033[1m",
    "\033[2m",
    "\033[0m",
)


def frame(web: str, path: Path) -> None:
    """Saves one frame of the web view's live stream, boxes and all."""
    try:
        r = urllib.request.urlopen(f"{web}/stream", timeout=5)
        buf = b""
        while (a := buf.find(b"\xff\xd8")) < 0 or buf.find(b"\xff\xd9", a) < 0:
            buf += r.read(4096)
        path.write_bytes(buf[a : buf.find(b"\xff\xd9", a) + 2])
    except OSError as e:
        print(f"\n{DIM}(could not save a frame: {e}){RESET}")


def med(xs: list[float]) -> float | None:
    return sorted(xs)[len(xs) // 2] if xs else None


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--endpoint", default="tcp://127.0.0.1:5560")
    p.add_argument("--web", default="http://127.0.0.1:8095")
    p.add_argument("--out", default=".", help="where frames and results.json go")
    p.add_argument("--distances", default="1,2,3,4")
    args = p.parse_args()
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    distances = [float(d) for d in args.distances.split(",")]

    sock = zmq.Context().socket(zmq.SUB)
    sock.connect(args.endpoint)
    sock.setsockopt(zmq.SUBSCRIBE, b"")
    # Live state, updated from every event.
    last_pose = last_face = 0.0
    hand_px = face_px = None

    def pump(until: float, on_pose=None, on_face=None) -> None:
        nonlocal last_pose, last_face, hand_px, face_px
        while time.time() < until:
            if not sock.poll(50):
                return
            e = json.loads(sock.recv_multipart()[-1])
            kind, label = e.get("type"), e.get("label")
            if kind == "hand_pose":
                last_pose, hand_px = time.time(), (e["box"][2] - e["box"][0]) * 640
                if on_pose:
                    on_pose(hand_px)
            elif label == "face" and kind in ("appeared", "moved") or kind == "fingerprint":
                w = e["face_px"] if kind == "fingerprint" else (e["box"][2] - e["box"][0]) * 640
                last_face, face_px = time.time(), w
                if on_face:
                    on_face(w)

    def status(head: str, left: float, extra: str = "") -> None:
        now = time.time()
        if now - last_pose < 0.5:
            hand = f"{GREEN}{BOLD}HAND FOUND{RESET} {hand_px:4.0f} px"
        else:
            hand = f"{RED}{BOLD}no hand   {RESET}        "
        you = (
            f"you ≈ {FX * FACE_M / face_px:3.1f} m (face {face_px:3.0f} px)"
            if face_px and now - last_face < 3
            else f"{DIM}face not seen{RESET}            "
        )
        print(f"\r  {head} {left:4.1f}s  │ {hand} │ {you} {extra}   ", end="", flush=True)

    print(f"\n{BOLD}Hand range test{RESET} — hold one hand up, open palm towards the camera,")
    print("the whole time. Watch this line: green means Basar sees your hand.\n")
    results = []
    for i, d in enumerate(distances):
        print(f"\n{YELLOW}{BOLD}▶ Go to about {d:g} m from the camera{RESET}, palm up.")
        end = time.time() + (10.0 if i == 0 else WALK_S)
        while time.time() < end:
            pump(min(end, time.time() + 0.25))
            status(f"{YELLOW}walk{RESET}", end - time.time())
        print(f"\n  {BOLD}Hold still — measuring at {d:g} m{RESET}")
        got = {"poses": 0, "hand_px": [], "face_px": []}
        end = time.time() + MEASURE_S
        saved = False
        while time.time() < end:
            pump(
                min(end, time.time() + 0.25),
                on_pose=lambda w, got=got: (
                    got.__setitem__("poses", got["poses"] + 1),
                    got["hand_px"].append(w),
                ),
                on_face=lambda w, got=got: got["face_px"].append(w),
            )
            if not saved and end - time.time() < MEASURE_S / 2:
                frame(args.web, out / f"range-{d:g}m.jpg")
                saved = True
            status(f"{BOLD}{d:g} m{RESET}", end - time.time(), f"│ {got['poses']} poses")
        r = {
            "asked_m": d,
            "poses": got["poses"],
            "found_share": round(min(1.0, got["poses"] / (MEASURE_S * 15)), 2),
            "hand_px": med(got["hand_px"]),
            "face_px": med(got["face_px"]),
            "estimated_m": round(FX * FACE_M / med(got["face_px"]), 1) if got["face_px"] else None,
        }
        results.append(r)
        mark = f"{GREEN}found{RESET}" if r["poses"] >= 10 else f"{RED}not found{RESET}"
        print(f"\n  → {mark}: {r['poses']} poses in {MEASURE_S:g}s")

    print(f"\n\n{BOLD}  asked   seemed   hand found   hand size{RESET}")
    for r in results:
        seemed = f"{r['estimated_m']:.1f} m" if r["estimated_m"] else "  —  "
        size = f"{r['hand_px']:.0f} px" if r["hand_px"] else "—"
        print(f"  {r['asked_m']:4g} m  {seemed:>7}   {r['found_share'] * 100:5.0f}%       {size}")
    (out / "results.json").write_text(json.dumps(results, indent=2))
    print(f"\n{DIM}frames and results.json in {out}{RESET}\nDone — thanks!")
    return 0


if __name__ == "__main__":
    sys.exit(main())
