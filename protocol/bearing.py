"""Pixel → bearing, the reference for protocol/README.md §5.2.

The harness uses this to compute the true bearing of a scene object, so it is
written for clarity, not speed. Stdlib only.
"""

from __future__ import annotations

import json
import math
from dataclasses import dataclass


@dataclass(frozen=True)
class Camera:
    id: str
    width: int
    height: int
    fx: float
    fy: float
    cx: float
    cy: float
    yaw: float = 0.0  # radians
    pitch: float = 0.0
    roll: float = 0.0

    @classmethod
    def load(cls, path: str) -> Camera:
        with open(path) as f:
            return cls.from_dict(json.load(f))

    @classmethod
    def from_dict(cls, d: dict) -> Camera:
        width, height = d["resolution"]
        k = d["intrinsics"]
        m = d.get("mount", {})
        return cls(
            id=d["id"],
            width=int(width),
            height=int(height),
            fx=float(k["fx"]),
            fy=float(k["fy"]),
            cx=float(k["cx"]),
            cy=float(k["cy"]),
            yaw=math.radians(m.get("yaw_deg", 0.0)),
            pitch=math.radians(m.get("pitch_deg", 0.0)),
            roll=math.radians(m.get("roll_deg", 0.0)),
        )


def _matmul(a, v):
    return tuple(sum(a[i][j] * v[j] for j in range(3)) for i in range(3))


def bearing(cam: Camera, u: float, v: float) -> tuple[float, float]:
    """(azimuth, elevation) in degrees of continuous pixel (u, v)."""
    d = (1.0, -(u - cam.cx) / cam.fx, -(v - cam.cy) / cam.fy)

    cr, sr = math.cos(cam.roll), math.sin(cam.roll)
    cp, sp = math.cos(cam.pitch), math.sin(cam.pitch)
    cy, sy = math.cos(cam.yaw), math.sin(cam.yaw)
    rx = ((1, 0, 0), (0, cr, -sr), (0, sr, cr))
    ry = ((cp, 0, sp), (0, 1, 0), (-sp, 0, cp))
    rz = ((cy, -sy, 0), (sy, cy, 0), (0, 0, 1))
    x, y, z = _matmul(rz, _matmul(ry, _matmul(rx, d)))

    azimuth = math.degrees(math.atan2(y, x))
    elevation = math.degrees(math.atan2(z, math.hypot(x, y)))
    if azimuth <= -180.0:
        azimuth += 360.0
    return azimuth, elevation


def angle_gap(a: float, b: float) -> float:
    """Smallest absolute difference between two azimuths, in degrees."""
    return abs((a - b + 180.0) % 360.0 - 180.0)
