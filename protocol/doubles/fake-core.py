#!/usr/bin/env python3
"""A stand-in core in Python — a second implementation of protocol/README.md.

Not a product: it exists so the conformance harness is never only tested
against itself, and so the contract is proven runnable before the Rust core
exists. It does what a v1 core must, plainly:

* connects to the frame socket, reads `camera.json`, writes `ready`;
* a reader thread takes every frame and keeps **only the newest** (§2.2);
* a motion analyser takes the newest frame whenever it is free, compares it
  with the last frame *it* analysed on a coarse grid of samples, and reports
  the changed region's bearing (§5.2) — skipping frames when it is slow,
  never queueing them;
* `health` every 2 s and once before `bye`; `bye` on stdin EOF or `quit`.

The bearing maths is written out here again rather than imported from
`protocol/bearing.py`, on purpose: two independent copies that agree are
evidence; one copy imported twice is not.

    fake-core.py --frame-socket <path> --camera <camera.json> [--slow 0.2]

`--slow` adds a delay per analysis, to exercise frame skipping.
"""

from __future__ import annotations

import argparse
import json
import math
import socket
import struct
import sys
import threading
import time

HEADER = struct.Struct("<4sIQHHIII")
GRID = 8  # sample every 8th pixel in each direction: 80×60 at 640×480
THRESHOLD = 40  # change in any one channel that counts as "changed"
MIN_CHANGED = 3  # samples; fewer is noise
HEALTH_EVERY = 2.0

out_lock = threading.Lock()


def emit(event: dict) -> None:
    line = json.dumps(event, separators=(",", ":"))
    with out_lock:
        sys.stdout.write(line + "\n")
        sys.stdout.flush()


class Core:
    def __init__(self, camera: dict):
        self.camera = camera
        self.id = camera["id"]
        self.width, self.height = camera["resolution"]
        k = camera["intrinsics"]
        self.fx, self.fy, self.cx, self.cy = k["fx"], k["fy"], k["cx"], k["cy"]
        m = camera.get("mount", {})
        self.yaw = math.radians(m.get("yaw_deg", 0.0))
        self.pitch = math.radians(m.get("pitch_deg", 0.0))
        self.roll = math.radians(m.get("roll_deg", 0.0))

        self.lock = threading.Condition()
        self.newest: tuple[int, int, bytes, int] | None = None  # seq, ns, pixels, stride
        self.received = 0
        self.seq_gaps = 0
        self.last_seq: int | None = None
        self.analysed = 0
        self.latencies: list[float] = []
        self.stopping = False
        self.failed: str | None = None

    def event(self, kind: str, **fields) -> dict:
        return {"type": kind, "core": "basar", "camera": self.id, "ts": time.time(), **fields}

    # -- pixel → bearing, written independently of protocol/bearing.py ------
    def bearing(self, u: float, v: float) -> tuple[float, float]:
        x, y, z = 1.0, (self.cx - u) / self.fx, (self.cy - v) / self.fy
        # roll about x
        c, s = math.cos(self.roll), math.sin(self.roll)
        y, z = c * y - s * z, s * y + c * z
        # pitch about y
        c, s = math.cos(self.pitch), math.sin(self.pitch)
        x, z = c * x + s * z, -s * x + c * z
        # yaw about z
        c, s = math.cos(self.yaw), math.sin(self.yaw)
        x, y = c * x - s * y, s * x + c * y
        az = math.degrees(math.atan2(y, x))
        el = math.degrees(math.atan2(z, math.hypot(x, y)))
        return (az + 360.0 if az <= -180.0 else az), el

    # -- the frame reader ----------------------------------------------------
    def read_frames(self, conn: socket.socket) -> None:
        f = conn.makefile("rb")
        try:
            while not self.stopping:
                head = f.read(HEADER.size)
                if not head:
                    if not self.stopping:
                        self.fail("the frame socket closed")
                    return
                if len(head) < HEADER.size:
                    return self.fail("frame socket closed mid-header")
                magic, seq, ns, w, h, stride, size, flags = HEADER.unpack(head)
                if magic != b"BSR1":
                    return self.fail(f"bad magic {magic!r}: the frame stream is out of step")
                if (w, h) != (self.width, self.height):
                    return self.fail(
                        f"frame is {w}x{h}, camera.json says {self.width}x{self.height}"
                    )
                if flags != 0:
                    return self.fail(f"frame flags {flags} not supported in protocol 1")
                if stride < w * 3 or size != stride * h:
                    return self.fail(f"stride {stride} / bytes {size} do not fit {w}x{h}")
                pixels = f.read(size)
                if len(pixels) < size:
                    return self.fail("frame socket closed mid-frame")
                with self.lock:
                    self.received += 1
                    if self.last_seq is not None and seq > self.last_seq + 1:
                        self.seq_gaps += seq - self.last_seq - 1
                    self.last_seq = seq
                    self.newest = (seq, ns, pixels, stride)  # the newest wins
                    self.lock.notify_all()
        except OSError as e:
            if not self.stopping:
                self.fail(f"frame socket: {e}")

    def fail(self, message: str) -> None:
        with self.lock:
            if self.failed is None:
                self.failed = message
            self.lock.notify_all()

    # -- the motion analyser -------------------------------------------------
    def samples(self, pixels: bytes, stride: int) -> list[bytes]:
        # Every channel, not a brightness sum: a red square on a grey-blue
        # background can have the same R+G+B (the crossing scene is built
        # that way on purpose), and a brightness-only detector is blind to it.
        out = []
        for y in range(GRID // 2, self.height, GRID):
            row = y * stride
            for x in range(GRID // 2, self.width, GRID):
                i = row + x * 3
                out.append(pixels[i : i + 3])
        return out

    def analyse(self, slow: float) -> None:
        cols = len(range(GRID // 2, self.width, GRID))
        previous: list[int] | None = None
        seen_seq = -1
        while True:
            with self.lock:
                while (
                    not self.stopping
                    and self.failed is None
                    and (self.newest is None or self.newest[0] == seen_seq)
                ):
                    self.lock.wait(0.2)
                if self.stopping or self.failed is not None:
                    return
                seq, ns, pixels, stride = self.newest
            seen_seq = seq
            current = self.samples(pixels, stride)
            if slow:
                time.sleep(slow)
            with self.lock:
                self.analysed += 1
            if previous is not None:
                changed = [
                    i
                    for i, (a, b) in enumerate(zip(previous, current))
                    if max(abs(a[0] - b[0]), abs(a[1] - b[1]), abs(a[2] - b[2])) > THRESHOLD
                ]
                if len(changed) >= MIN_CHANGED:
                    xs = [i % cols for i in changed]
                    ys = [i // cols for i in changed]
                    x0, x1 = min(xs) * GRID, (max(xs) + 1) * GRID
                    y0, y1 = min(ys) * GRID, (max(ys) + 1) * GRID
                    x1, y1 = min(x1, self.width), min(y1, self.height)
                    az, el = self.bearing((x0 + x1) / 2, (y0 + y1) / 2)
                    emit(
                        self.event(
                            "motion",
                            captured_ns=ns,
                            box=[
                                round(x0 / self.width, 4),
                                round(y0 / self.height, 4),
                                round(x1 / self.width, 4),
                                round(y1 / self.height, 4),
                            ],
                            azimuth=round(az, 1),
                            elevation=round(el, 1),
                            amount=round(len(changed) / len(current), 4),
                        )
                    )
                    with self.lock:
                        self.latencies.append((time.monotonic_ns() - ns) / 1e6)
            previous = current

    def health(self) -> dict:
        with self.lock:
            lat = sorted(self.latencies)
            self.latencies = []
            return self.event(
                "health",
                frames_received=self.received,
                frames_analysed={"motion": self.analysed},
                seq_gaps=self.seq_gaps,
                latency_ms={"p50": round(lat[len(lat) // 2], 1), "max": round(lat[-1], 1)}
                if lat
                else None,
            )


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("--frame-socket", required=True)
    p.add_argument("--camera", required=True)
    p.add_argument("--slow", type=float, default=0.0)
    args = p.parse_args()

    try:
        with open(args.camera) as f:
            camera = json.load(f)
        core = Core(camera)
    except (OSError, ValueError, KeyError) as e:
        emit(
            {
                "type": "error",
                "core": "basar",
                "camera": None,
                "ts": time.time(),
                "message": f"camera file {args.camera}: {e}",
            }
        )
        return 2

    conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        conn.connect(args.frame_socket)
    except OSError as e:
        emit(core.event("error", message=f"frame socket {args.frame_socket}: {e}"))
        return 2

    emit(
        core.event(
            "ready",
            protocol=1,
            resolution=[core.width, core.height],
            analysers=["motion"],
            backend="python-double",
        )
    )

    threading.Thread(target=core.read_frames, args=(conn,), daemon=True).start()
    analyser = threading.Thread(target=core.analyse, args=(args.slow,), daemon=True)
    analyser.start()

    done = threading.Event()

    def commands():
        for line in sys.stdin:
            try:
                cmd = json.loads(line).get("cmd")
            except (ValueError, AttributeError):
                cmd = None
            if cmd == "ping":
                emit(core.event("pong"))
            elif cmd == "quit":
                break
            elif cmd != "snapshot":
                emit(core.event("error", message=f"unknown command: {line.strip()[:60]}"))
        done.set()  # EOF means quit

    threading.Thread(target=commands, daemon=True).start()

    next_health = time.monotonic() + HEALTH_EVERY
    while not done.is_set():
        if core.failed:
            emit(core.event("error", message=core.failed))
            return 1
        if time.monotonic() >= next_health:
            emit(core.health())
            next_health += HEALTH_EVERY
        done.wait(0.05)

    with core.lock:
        core.stopping = True
        core.lock.notify_all()
    analyser.join(timeout=2)
    emit(core.health())
    emit(core.event("bye"))
    conn.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
