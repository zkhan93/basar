"""Synthetic scenes: frames whose truth is known exactly.

A scene is a JSON file — a plain background and solid rectangles moving along
straight lines between keyframes:

    {
      "description": "a red square crosses from right to left",
      "frames": 45, "fps": 15,
      "background": [90, 110, 120],
      "objects": [
        {"id": "square", "color": [230, 40, 40], "size": [60, 60],
         "path": [[0, [560, 240]], [44, [80, 240]]]}
      ]
    }

`path` is a list of `[frame, [u, v]]` keyframes giving the object's **centre**
in continuous pixel coordinates (protocol/README.md §5.1). An object exists
from its first keyframe to its last. Rendering snaps the rectangle to whole
pixels; `truth()` reports the centre of the rectangle as actually drawn, so a
bearing computed from it is exact for that frame.

Why synthetic: no recording can say where something *really* was to a
pixel. This can, so a wrong bearing is the core's fault and not the
fixture's. Stdlib only, and deterministic: the same scene renders the same
bytes on every machine.
"""

from __future__ import annotations

import json
from dataclasses import dataclass


@dataclass(frozen=True)
class Placed:
    """An object as drawn in one frame: whole-pixel rectangle [x0, x1) × [y0, y1)."""

    id: str
    x0: int
    y0: int
    x1: int
    y1: int
    color: tuple[int, int, int]

    @property
    def centre(self) -> tuple[float, float]:
        return (self.x0 + self.x1) / 2, (self.y0 + self.y1) / 2


class Scene:
    def __init__(self, spec: dict, width: int, height: int):
        self.spec = spec
        self.width = width
        self.height = height
        self.frames = int(spec["frames"])
        self.fps = float(spec["fps"])
        self.background = bytes(spec.get("background", [0, 0, 0]))
        self.description = spec.get("description", "")

    @classmethod
    def load(cls, path: str, width: int, height: int) -> Scene:
        with open(path) as f:
            return cls(json.load(f), width, height)

    def placed(self, frame: int) -> list[Placed]:
        """Every object present in `frame`, where it is drawn."""
        out = []
        for obj in self.spec.get("objects", []):
            keys = obj["path"]
            if not keys[0][0] <= frame <= keys[-1][0]:
                continue
            for (fa, (ua, va)), (fb, (ub, vb)) in zip(keys, keys[1:] or keys):
                if fa <= frame <= fb:
                    t = 0.0 if fb == fa else (frame - fa) / (fb - fa)
                    u, v = ua + t * (ub - ua), va + t * (vb - va)
                    break
            w, h = obj["size"]
            x0 = max(0, min(self.width, round(u - w / 2)))
            y0 = max(0, min(self.height, round(v - h / 2)))
            x1 = max(0, min(self.width, x0 + int(w)))
            y1 = max(0, min(self.height, y0 + int(h)))
            if x1 > x0 and y1 > y0:
                out.append(Placed(obj["id"], x0, y0, x1, y1, tuple(obj["color"])))
        return out

    def render(self, frame: int) -> bytes:
        """RGB24, top row first, stride = width × 3."""
        row = self.background * self.width
        buf = bytearray(row * self.height)
        stride = self.width * 3
        for p in self.placed(frame):
            span = bytes(p.color) * (p.x1 - p.x0)
            for y in range(p.y0, p.y1):
                start = y * stride + p.x0 * 3
                buf[start : start + len(span)] = span
        return bytes(buf)
