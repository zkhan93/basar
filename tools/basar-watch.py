#!/usr/bin/env python3
"""Watch what Basar sees: its events on ZeroMQ, one readable line each.

The vision twin of Raneen's tools/zmq-watch.py. Point it at the ZeroMQ
bridge of a running dataflow (`dora run dataflows/play.yml`) and read along:

    python3 tools/basar-watch.py [--endpoint tcp://127.0.0.1:5560]
                                 [--motion summary|all|off] [--health every|changes|off]

    23:41:07.2  ready      motion  ·  camera test-640x480  640x480
    23:41:07.9  motion       12° left    0° level   box 61–71% × 44–56%  changed 1.1%
    23:41:09.2  health     motion  ·  15.0 fps  ·  skipped 0  ·  latency 7 ms (max 8)
    23:41:12.1  bye        motion stopped cleanly

Motion arrives for every analysed frame, which would scroll everything else
away, so by default (`--motion summary`) a line is printed when motion starts,
when its bearing has moved 15° or more since the last line, and when it stops
(no motion for 1 s). `--motion all` prints every event.

Needs pyzmq: the repo's .venv has it (tools/setup.sh), and Raspberry Pi OS
ships it.
Ctrl-C to stop.
"""

from __future__ import annotations

import argparse
import json
import sys
import time

import zmq

MOVED_DEG = 15.0
STILL_AFTER_S = 1.0


def clock() -> str:
    now = time.time()
    return time.strftime("%H:%M:%S", time.localtime(now)) + f".{int(now * 10) % 10}"


def side(azimuth: float) -> str:
    """'12° left' — azimuth is positive to the left (REP-103, AD-9)."""
    if abs(azimuth) < 0.5:
        return "ahead"
    return f"{abs(azimuth):.0f}° {'left' if azimuth > 0 else 'right'}"


def height(elevation: float) -> str:
    if abs(elevation) < 0.5:
        return "level"
    return f"{abs(elevation):.0f}° {'up' if elevation > 0 else 'down'}"


def motion_line(e: dict, note: str = "") -> str:
    x0, y0, x1, y1 = e.get("box", [0, 0, 0, 0])
    return (
        f"motion     {side(e.get('azimuth', 0)):>10}  {height(e.get('elevation', 0)):>8}   "
        f"box {x0 * 100:.0f}–{x1 * 100:.0f}% × {y0 * 100:.0f}–{y1 * 100:.0f}%  "
        f"changed {e.get('amount', 0) * 100:.1f}%{note}"
    )


def track_line(e: dict) -> str:
    """'appeared  face 3     20° left   8° down   91%' and friends."""
    kind = e.get("type")
    what = f"{e.get('label', 'face')} {e.get('track')}"
    if kind == "fingerprint":
        return f"fingerprint {what:<14} {e.get('model')}  face {e.get('face_px', 0):.0f} px"
    where = f"{side(e.get('azimuth', 0)):>10}  {height(e.get('elevation', 0)):>8}"
    if kind == "disappeared":
        return f"{kind:<10} {what:<14} {where}   seen {e.get('seen_s', 0):.1f} s"
    speed = e.get("velocity_dps")
    going = ""
    if speed and abs(speed[0]) >= 1:
        going = f"   going {'left' if speed[0] > 0 else 'right'} {abs(speed[0]):.0f}°/s"
    return f"{kind:<10} {what:<14} {where}   {e.get('confidence', 0) * 100:.0f}%{going}"


class Health:
    """Turns each node's cumulative counters into rates between its reports."""

    def __init__(self):
        self.last: dict[str, dict] = {}  # node → its previous health

    def line(self, e: dict) -> str:
        node = e.get("node", "?")
        prev = self.last.get(node)
        self.last[node] = e
        received = e.get("frames_received", 0)
        if prev and received < prev.get("frames_received", 0):
            prev = None  # counters went backwards: the node restarted
        dt = (e["ts"] - prev["ts"]) if prev else 0
        if prev and dt >= 1.0:  # a shorter window (the final health) is just noise
            rate = f"{(received - prev.get('frames_received', 0)) / dt:.1f} fps"
        else:
            rate = f"{received} frames"
        lat = e.get("latency_ms")
        parts = [
            node,
            rate,
            f"skipped {e.get('frames_skipped', 0)}",
            *([f"looked at {e['frames_analysed']}"] if "frames_analysed" in e else []),
            f"latency {lat['p50']:.0f} ms (max {lat['max']:.0f})" if lat else "latency —",
        ]
        return "health     " + "  ·  ".join(parts)

    def forget(self, node: str) -> None:
        self.last.pop(node, None)


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--endpoint", default="tcp://127.0.0.1:5560")
    p.add_argument(
        "--motion",
        choices=["off", "summary", "all"],
        default="off",
        help="raw motion: off by default — tracks and unexplained motion say what moved",
    )
    p.add_argument(
        "--health",
        choices=["every", "changes", "off"],
        default="every",
        help="changes: only when the frame rate or drops change",
    )
    p.add_argument(
        "--tracks",
        choices=["changes", "all", "off"],
        default="changes",
        help="faces and objects: changes = appeared/disappeared; all = also moved (with speed) "
        "and fingerprints",
    )
    p.add_argument("--raw", action="store_true", help="print the JSON as it arrives")
    args = p.parse_args()

    # Line-buffered, so piping to a file or grep shows lines as they happen.
    sys.stdout.reconfigure(line_buffering=True)

    ctx = zmq.Context()
    sub = ctx.socket(zmq.SUB)
    sub.connect(args.endpoint)
    sub.setsockopt(zmq.SUBSCRIBE, b"basar.")
    print(f"watching {args.endpoint} — Ctrl-C to stop\n")

    health = Health()
    last_health_key = None
    moving_at: float | None = None  # azimuth of the last motion line printed
    last_motion = 0.0
    quiet_motion = 0
    started = time.monotonic()
    anything = False
    # ZeroMQ drops what a PUB socket sends before a subscriber has finished
    # connecting ("slow joiner"), and the core sends `ready` the moment it
    # starts — so a watcher started first usually misses it. Say who we are
    # hearing from on the first event instead of leaving it a mystery.
    introduced = False

    def out(text: str) -> None:
        print(f"{clock()}  {text}")

    try:
        while True:
            if sub.poll(200):
                _topic, payload = sub.recv_multipart()
                anything = True
                e = json.loads(payload)
                if not introduced and e.get("type") != "ready":
                    out(
                        f"(joined late: `ready` was missed — hearing {e.get('node')} "
                        f"on camera {e.get('camera')})"
                    )
                introduced = True
                if args.raw:
                    out(payload.decode())
                    continue
                kind = e.get("type")
                if kind == "motion":
                    last_motion = time.monotonic()
                    if args.motion == "off":
                        continue
                    az = e.get("azimuth", 0.0)
                    if args.motion == "all":
                        out(motion_line(e))
                    elif moving_at is None:
                        out(motion_line(e, "   ← started"))
                        moving_at, quiet_motion = az, 0
                    elif abs(az - moving_at) >= MOVED_DEG:
                        out(motion_line(e, f"   moved from {side(moving_at)}"))
                        moving_at, quiet_motion = az, 0
                    else:
                        quiet_motion += 1
                elif kind == "health":
                    text = health.line(e)
                    key = (round((e.get("frames_received") or 0) / 30), e.get("frames_skipped"))
                    if args.health == "every" or (
                        args.health == "changes" and key != last_health_key
                    ):
                        out(text)
                    last_health_key = key
                elif kind == "ready":
                    health.forget(e.get("node", "?"))
                    w, h = e.get("resolution", ["?", "?"])
                    print()
                    out(f"ready      {e.get('node')}  ·  camera {e.get('camera')}  {w}x{h}")
                elif kind == "unexplained_motion":
                    edge = f"   at the {e['edge']} edge" if e.get("edge") else ""
                    out(
                        f"UNEXPLAINED {side(e.get('azimuth', 0)):>9}  {height(e.get('elevation', 0)):>8}"
                        f"   something unrecognised moved{edge}"
                    )
                elif kind in ("appeared", "moved", "disappeared", "fingerprint"):
                    if args.tracks == "off" or (
                        args.tracks == "changes" and kind in ("moved", "fingerprint")
                    ):
                        continue
                    out(track_line(e))
                elif kind == "error":
                    out(f"ERROR      {e.get('node')}: {e.get('message')}")
                elif kind == "bye":
                    out(f"bye        {e.get('node')} stopped cleanly")
                    health.forget(e.get("node", "?"))
                    introduced = False
                else:
                    envelope = ("type", "core", "node", "camera", "ts")
                    rest = {k: v for k, v in e.items() if k not in envelope}
                    out(f"{kind:<10} {json.dumps(rest)}")

            if (
                moving_at is not None
                and args.motion == "summary"
                and time.monotonic() - last_motion > STILL_AFTER_S
            ):
                extra = f" ({quiet_motion} similar not shown)" if quiet_motion else ""
                out(f"motion     stopped, last seen {side(moving_at)}{extra}")
                moving_at = None

            if not anything and time.monotonic() - started > 5:
                anything = True  # say it once
                print(
                    "  (nothing after 5 s — is a dataflow with the ZeroMQ bridge running?\n"
                    "   try:  dora run dataflows/play.yml)\n"
                )
    except KeyboardInterrupt:
        print("\nstopped")
    return 0


if __name__ == "__main__":
    sys.exit(main())
