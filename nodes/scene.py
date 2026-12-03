#!/usr/bin/env python3
"""A camera node that films a synthetic scene — for tests and demos.

It stands where a real camera node stands (protocol/README.md §1): one frame
per `tick` input, sent on its `frame` output as RGB24 with the metadata the
contract requires, `captured_ns` stamped from the wall clock (CLOCK_REALTIME,
AD-5) as it is sent. `--encoding jpeg` sends each frame as a JPEG instead, as
the Pi's camera node does when the analysers are on another machine (§2.3).
Pace comes from the dataflow's timer, so speed is the timer's interval.

    inputs:  tick   (dora/timer/millis/<1000 / fps>)
    outputs: frame
    args:    --scene <scene.json> --camera <camera.json>
             [--loop] [--truth <file.jsonl>] [--skip-frames N] [--encoding rgb8|jpeg]
             [--corrupt encoding|resolution|length|metadata]

`--truth` writes one line per frame sent — its seq, captured_ns and where
every object was drawn — which is how the conformance harness knows the
right answer for the frame each event names. `--skip-frames N` leaves out
every Nth frame while still counting it, as a camera that drops frames
does. `--corrupt` breaks frame 5 in one way, to check that analysers refuse
it.
"""

from __future__ import annotations

import argparse
import io
import json
import sys
import time
from pathlib import Path

import numpy as np
import pyarrow as pa
from dora import Node

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "protocol"))

from bearing import Camera
from scene import Scene

CORRUPT_AT = 5


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--scene", required=True)
    p.add_argument("--camera", required=True)
    p.add_argument("--loop", action="store_true", help="play forever")
    p.add_argument("--truth", help="write what was drawn in each frame sent (JSON lines)")
    p.add_argument("--skip-frames", type=int, default=0)
    p.add_argument("--corrupt", choices=["encoding", "resolution", "length", "metadata"])
    p.add_argument("--encoding", choices=["rgb8", "jpeg"], default="rgb8")
    args = p.parse_args()

    cam = Camera.load(args.camera)
    scene = Scene.load(args.scene, cam.width, cam.height)
    # Render once, play many times: pure-Python rendering is slow on a Pi.
    frames = [np.frombuffer(scene.render(f), dtype=np.uint8) for f in range(scene.frames)]
    if args.encoding == "jpeg":
        frames = [jpeg(f, cam.width, cam.height) for f in frames]
    truth = open(args.truth, "w") if args.truth else None  # noqa: SIM115

    node = Node()
    seq = 0
    for event in node:
        if event["type"] != "INPUT":
            continue
        f = seq % scene.frames
        if not args.loop and seq >= scene.frames:
            break
        if args.skip_frames and seq % args.skip_frames == args.skip_frames - 1:
            seq += 1  # the camera dropped it: counted, never sent
            continue
        pixels, meta = (
            frames[f],
            {
                "encoding": args.encoding,
                "width": cam.width,
                "height": cam.height,
                "seq": seq,
                "captured_ns": time.time_ns(),
            },
        )
        if args.corrupt and seq == CORRUPT_AT:
            pixels, meta = corrupt(args.corrupt, pixels, meta)
        node.send_output("frame", pa.array(pixels), meta)
        if truth:
            placed = [[o.id, *o.centre] for o in scene.placed(f)]
            line = {"seq": seq, "captured_ns": meta.get("captured_ns"), "placed": placed}
            truth.write(json.dumps(line) + "\n")
            truth.flush()
        seq += 1
    return 0


def jpeg(pixels: np.ndarray, width: int, height: int) -> np.ndarray:
    """One frame as a JPEG — quality 90, near what the Pi's camera sends."""
    from PIL import Image

    out = io.BytesIO()
    Image.fromarray(pixels.reshape(height, width, 3), "RGB").save(out, "JPEG", quality=90)
    return np.frombuffer(out.getvalue(), dtype=np.uint8)


def corrupt(how: str, pixels: np.ndarray, meta: dict) -> tuple[np.ndarray, dict]:
    if how == "encoding":
        return pixels, {**meta, "encoding": "bgr8"}
    if how == "resolution":  # self-consistent, but not this camera's size
        return np.zeros(320 * 240 * 3, np.uint8), {**meta, "width": 320, "height": 240}
    if how == "length":
        return pixels[:-3], meta
    return pixels, {k: v for k, v in meta.items() if k != "captured_ns"}


if __name__ == "__main__":
    sys.exit(main())
