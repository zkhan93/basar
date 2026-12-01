#!/usr/bin/env python3
"""A motion analyser in Python — a second implementation of protocol/README.md.

Not a product: it exists so the conformance harness is never only tested
against itself, and so the contract is proven runnable by more than one
implementation. It does what a version-2 analyser must, plainly:

* reads `camera.json`, publishes `ready`;
* checks every frame against the contract (§2) — a bad one is an `error`
  and exit 1;
* compares each frame with the last one *it* saw on a coarse grid of
  samples, per colour channel, and reports the changed region's bearing;
* `health` every 2 s and once before `bye`.

The bearing maths is written out here again rather than imported from
`protocol/bearing.py`, on purpose: two independent copies that agree are
evidence; one copy imported twice is not.

    inputs:  frame   (queue_size: 1)
    outputs: event
    args:    --camera <camera.json> [--slow SECONDS] [--name motion]

`--slow` adds a delay per frame, to exercise dora dropping frames for it.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
import time

import numpy as np
import pyarrow as pa
from dora import Node

GRID = 8  # sample every 8th pixel in each direction: 80×60 at 640×480
THRESHOLD = 40  # change in any one channel that counts as "changed"
MIN_CHANGED = 3  # samples; fewer is noise
HEALTH_EVERY = 2.0


class Analyser:
    def __init__(self, camera: dict, node: Node, name: str):
        self.node, self.name = node, name
        self.id = camera["id"]
        self.width, self.height = camera["resolution"]
        k = camera["intrinsics"]
        self.fx, self.fy, self.cx, self.cy = k["fx"], k["fy"], k["cx"], k["cy"]
        m = camera.get("mount", {})
        self.yaw = math.radians(m.get("yaw_deg", 0.0))
        self.pitch = math.radians(m.get("pitch_deg", 0.0))
        self.roll = math.radians(m.get("roll_deg", 0.0))
        self.previous: np.ndarray | None = None
        self.received = self.skipped = 0
        self.last_seq: int | None = None
        self.latencies: list[float] = []

    def emit(self, kind: str, **fields) -> None:
        event = {"type": kind, "core": "basar", "node": self.name, "camera": self.id}
        event.update(ts=round(time.time(), 3), **fields)
        self.node.send_output("event", pa.array([json.dumps(event)]))

    # -- pixel → bearing, written independently of protocol/bearing.py ------
    def bearing(self, u: float, v: float) -> tuple[float, float]:
        x, y, z = 1.0, (self.cx - u) / self.fx, (self.cy - v) / self.fy
        c, s = math.cos(self.roll), math.sin(self.roll)
        y, z = c * y - s * z, s * y + c * z  # roll about x
        c, s = math.cos(self.pitch), math.sin(self.pitch)
        x, z = c * x + s * z, -s * x + c * z  # pitch about y
        c, s = math.cos(self.yaw), math.sin(self.yaw)
        x, y = c * x - s * y, s * x + c * y  # yaw about z
        az = math.degrees(math.atan2(y, x))
        el = math.degrees(math.atan2(z, math.hypot(x, y)))
        return (az + 360.0 if az <= -180.0 else az), el

    # -- the contract's checks (§2) -------------------------------------------
    def check(self, meta: dict, value: pa.Array) -> tuple[int, int, np.ndarray]:
        for key in ("encoding", "width", "height", "seq", "captured_ns"):
            if key not in meta:
                raise ValueError(f"frame metadata lacks `{key}`")
        if meta["encoding"] != "rgb8":
            raise ValueError(f"frame encoding is {meta['encoding']!r}, not 'rgb8'")
        if (meta["width"], meta["height"]) != (self.width, self.height):
            raise ValueError(
                f"frame is {meta['width']}x{meta['height']}, camera says {self.width}x{self.height}"
            )
        pixels = value.to_numpy(zero_copy_only=False)
        if pixels.size != self.width * self.height * 3:
            raise ValueError(f"frame has {pixels.size} bytes, not {self.width * self.height * 3}")
        return meta["seq"], meta["captured_ns"], pixels.reshape(self.height, self.width, 3)

    # -- motion ----------------------------------------------------------------
    def analyse(self, seq: int, captured_ns: int, image: np.ndarray) -> None:
        self.received += 1
        if self.last_seq is not None and seq > self.last_seq + 1:
            self.skipped += seq - self.last_seq - 1
        self.last_seq = seq
        # Every channel, not a brightness sum: a red square on a grey-blue
        # background can have the same R+G+B (the crossing scene is built
        # that way on purpose), and a brightness-only detector is blind to it.
        current = image[GRID // 2 :: GRID, GRID // 2 :: GRID].astype(np.int16)
        if self.previous is not None:
            changed = np.abs(current - self.previous).max(axis=2) > THRESHOLD
            if changed.sum() >= MIN_CHANGED:
                rows, cols = np.nonzero(changed)
                x0, x1 = cols.min() * GRID, min((cols.max() + 1) * GRID, self.width)
                y0, y1 = rows.min() * GRID, min((rows.max() + 1) * GRID, self.height)
                az, el = self.bearing((x0 + x1) / 2, (y0 + y1) / 2)
                box = [
                    round(float(b), 4)
                    for b in (x0 / self.width, y0 / self.height, x1 / self.width, y1 / self.height)
                ]
                amount = round(float(changed.sum()) / changed.size, 4)
                # One region: this double does not separate areas, which the
                # contract allows (regions may be one); the Rust one does.
                region = {
                    "box": box,
                    "azimuth": round(az, 1),
                    "elevation": round(el, 1),
                    "amount": amount,
                }
                self.emit("motion", captured_ns=captured_ns, regions=[region], **region)
                self.latencies.append((time.monotonic_ns() - captured_ns) / 1e6)
        self.previous = current

    def health(self) -> None:
        lat, self.latencies = sorted(self.latencies), []
        self.emit(
            "health",
            frames_received=self.received,
            frames_skipped=self.skipped,
            latency_ms={"p50": round(lat[len(lat) // 2], 1), "max": round(lat[-1], 1)}
            if lat
            else None,
        )


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("--camera", required=True)
    p.add_argument("--slow", type=float, default=0.0)
    p.add_argument("--name", default="motion", help="the node id, for the envelope")
    args = p.parse_args()

    node = Node()
    try:
        with open(args.camera) as f:
            analyser = Analyser(json.load(f), node, args.name)
    except (OSError, ValueError, KeyError) as e:
        event = {"type": "error", "core": "basar", "node": args.name, "camera": None}
        event.update(ts=time.time(), message=f"camera file {args.camera}: {e}")
        node.send_output("event", pa.array([json.dumps(event)]))
        return 2
    analyser.emit("ready", protocol=2, resolution=[analyser.width, analyser.height])

    next_health = time.monotonic() + HEALTH_EVERY
    for event in node:
        if event["type"] == "STOP":
            break
        if event["type"] == "INPUT":
            try:
                frame = analyser.check(event["metadata"], event["value"])
            except ValueError as e:
                analyser.emit("error", message=str(e))
                return 1
            analyser.analyse(*frame)
            if args.slow:
                time.sleep(args.slow)
        if time.monotonic() >= next_health:
            analyser.health()
            next_health += HEALTH_EVERY
    analyser.health()
    analyser.emit("bye")
    return 0


if __name__ == "__main__":
    sys.exit(main())
