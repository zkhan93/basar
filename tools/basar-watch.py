#!/usr/bin/env python3
"""Watch what Basar sees: its events on ZeroMQ, one readable line each.

The vision twin of Raneen's tools/zmq-watch.py. Point it at a running core
(started with `--zmq-pub`) and read along:

    python3 tools/basar-watch.py [--endpoint tcp://127.0.0.1:5560]
                                 [--motion summary|all|off] [--health every|changes|off]

    23:41:07.2  ready      test-640x480  640x480  analysers: motion  backend: none
    23:41:07.9  motion       12° left    0° level   box 61–71% × 44–56%  changed 1.1%
    23:41:09.2  health     15.0 fps in  ·  motion 15.0/s  ·  drops: shell 0  ·  latency 4 ms
    23:41:12.1  bye

Motion arrives for every analysed frame, which would scroll everything else
away, so by default (`--motion summary`) a line is printed when motion starts,
when its bearing has moved 15° or more since the last line, and when it stops
(no motion for 1 s). `--motion all` prints every event.

Needs pyzmq (Raspberry Pi OS ships it; elsewhere `uv run --with pyzmq`).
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


class Health:
    """Turns cumulative counters into rates between two health events."""

    def __init__(self):
        self.last: dict | None = None

    def line(self, e: dict) -> str:
        prev, self.last = self.last, e
        if prev and e.get("frames_received", 0) < prev.get("frames_received", 0):
            prev = None  # counters went backwards: a new session (no `bye` was heard)
        dt = (e["ts"] - prev["ts"]) if prev else 0
        received = e.get("frames_received", 0)
        analysed = e.get("frames_analysed") or {}
        if prev and dt >= 1.0:  # a shorter window (the final health) is just noise
            fps = (received - prev.get("frames_received", 0)) / dt
            before = prev.get("frames_analysed") or {}
            per = [f"{k} {(v - before.get(k, 0)) / dt:.1f}/s" for k, v in sorted(analysed.items())]
        else:
            fps, per = None, [f"{k} {v} total" for k, v in sorted(analysed.items())]
        lat = e.get("latency_ms")
        parts = [
            f"{fps:.1f} fps in" if fps is not None else f"{received} frames in",
            *(per or ["no analysers"]),
            f"drops: shell {e.get('seq_gaps', 0)}",
            f"latency {lat['p50']:.0f} ms (max {lat['max']:.0f})" if lat else "latency —",
        ]
        return "health     " + "  ·  ".join(parts)


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--endpoint", default="tcp://127.0.0.1:5560")
    p.add_argument("--motion", choices=["summary", "all", "off"], default="summary")
    p.add_argument(
        "--health",
        choices=["every", "changes", "off"],
        default="every",
        help="changes: only when the frame rate or drops change",
    )
    p.add_argument("--raw", action="store_true", help="print the JSON as it arrives")
    args = p.parse_args()

    # Line-buffered, so piping to a file or grep shows lines as they happen.
    sys.stdout.reconfigure(line_buffering=True)

    ctx = zmq.Context()
    sub = ctx.socket(zmq.SUB)
    sub.connect(args.endpoint)
    sub.setsockopt(zmq.SUBSCRIBE, b"event")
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
                    out(f"(joined late: `ready` was missed — this is camera {e.get('camera')})")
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
                    key = (round((e.get("frames_received") or 0) / 30), e.get("seq_gaps"))
                    if args.health == "every" or (
                        args.health == "changes" and key != last_health_key
                    ):
                        out(text)
                    last_health_key = key
                elif kind == "ready":
                    health.last = None
                    w, h = e.get("resolution", ["?", "?"])
                    analysers = ", ".join(e.get("analysers") or []) or "none yet"
                    print()
                    out(
                        f"ready      {e.get('camera')}  {w}x{h}  analysers: {analysers}  "
                        f"backend: {e.get('backend')}"
                    )
                elif kind == "error":
                    out(f"ERROR      {e.get('message')}")
                elif kind == "bye":
                    out("bye        the core stopped cleanly")
                    health.last = None  # the next session's counters start again
                    introduced = False
                else:
                    rest = {k: v for k, v in e.items() if k not in ("type", "core", "camera", "ts")}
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
                    "  (nothing after 5 s — is a core running with --zmq-pub on this endpoint?\n"
                    "   try:  python3 tools/play-scene.py)\n"
                )
    except KeyboardInterrupt:
        print("\nstopped")
    return 0


if __name__ == "__main__":
    sys.exit(main())
