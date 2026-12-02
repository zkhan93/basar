"""The web watcher's pure parts: what the history keeps, and what it draws.

The node itself needs dora and a browser; these do not, and they are where
the decisions are.
"""

from __future__ import annotations

import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "nodes"))

import webwatch
from webwatch import Policy, draw, nearest


def motion(az: float, ns: int = 0) -> dict:
    return {"type": "motion", "azimuth": az, "box": [0.25, 0.25, 0.5, 0.5], "captured_ns": ns}


def test_motion_is_summarised_started_moved_then_quiet():
    p = Policy("summary")
    assert p.keep(motion(-20.0)) == "started"
    assert p.keep(motion(-15.0)) is None  # 5° is not a move
    assert p.keep(motion(0.0)) == "moved from 20° right"
    assert p.stopped() is None  # it moved just now


def test_motion_stopped_after_a_quiet_second(monkeypatch):
    p = Policy("summary")
    p.keep(motion(10.0))
    later = p.last_motion_ns + int(1.5e9)
    monkeypatch.setattr(webwatch.time, "monotonic_ns", lambda: later)
    assert p.stopped() == "stopped, last seen 10° left"
    assert p.stopped() is None  # said once


def test_raw_motion_can_stay_out_of_history_but_unexplained_motion_never_does():
    p = Policy("off")
    assert p.keep(motion(-20.0)) is None
    assert p.keep({"type": "unexplained_motion", "azimuth": 40.0}) == ""
    assert p.keep({"type": "appeared", "label": "person", "track": 1}) == ""
    assert p.keep({"type": "moved", "label": "person", "track": 1}) is None


def test_all_keeps_every_motion_and_health_never_enters_history():
    p = Policy("all")
    assert [p.keep(motion(a)) for a in (1.0, 2.0)] == ["", ""]
    assert p.keep({"type": "health"}) is None
    assert p.keep({"type": "ready"}) == ""


def test_the_nearest_frame_within_reach_or_none():
    frames = [(100, "a"), (200, "b"), (300, "c")]
    assert nearest(frames, 200) == ("b", 0)
    assert nearest(frames, 260, within_ns=50) == ("c", 40)
    assert nearest(frames, 1_000, within_ns=50) is None
    assert nearest(frames, None) is None


def test_the_box_is_drawn_where_the_event_says():
    image = np.zeros((40, 80, 3), np.uint8)
    out = np.asarray(draw(image, [motion(0.0)], labels=False))
    # box [0.25, 0.25, 0.5, 0.5] of 80×40 → x 20–40, y 10–20: its edge is
    # coloured, its middle and the rest of the frame are not.
    assert out[10, 30].any() and out[15, 20].any()
    assert not out[15, 30].any() and not out[35, 70].any()


def test_a_health_listing_drops_tracks_whose_disappeared_was_lost():
    w = webwatch.Watch(history=10, motion="off")
    for node, track in (("objects", 1), ("objects", 2), ("faces", 1)):
        w.on_event(
            {
                "type": "appeared",
                "node": node,
                "track": track,
                "label": "x",
                "box": [0, 0, 0.1, 0.1],
                "azimuth": 0.0,
            }
        )
    w.on_event({"type": "health", "node": "objects", "tracks": [2]})
    assert set(w.tracks) == {("objects", 2), ("faces", 1)}
