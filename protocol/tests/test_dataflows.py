"""Every dataflow in the repo keeps the frame rules (protocol/README.md §2.2).

A frame input without `queue_size: 1` would queue frames behind a slow
analyser; one with `backpressure` would let it block the camera. Both look
fine in a demo and fail on the robot, so they are checked here, on every
file, rather than remembered.
"""

from __future__ import annotations

from pathlib import Path

import pytest
import yaml

REPO = Path(__file__).resolve().parents[2]
DATAFLOWS = sorted((REPO / "dataflows").glob("*.yml"))


def frame_inputs(flow: dict):
    """(node id, input name, spec) for every input fed by some node's `frame`."""
    for node in flow.get("nodes", []):
        for name, spec in (node.get("inputs") or {}).items():
            source = spec if isinstance(spec, str) else spec.get("source", "")
            if source.endswith("/frame"):
                yield node["id"], name, spec


def test_there_are_dataflows_to_check():
    assert DATAFLOWS, "no dataflows/*.yml found"


@pytest.mark.parametrize("path", DATAFLOWS, ids=lambda p: p.name)
def test_frame_inputs_keep_only_the_newest_frame(path):
    flow = yaml.safe_load(path.read_text())
    inputs = list(frame_inputs(flow))
    assert inputs, f"{path.name}: nothing reads frames"
    for node, name, spec in inputs:
        assert isinstance(spec, dict) and spec.get("queue_size") == 1, (
            f"{path.name}: {node}.{name} must be {{source: …/frame, queue_size: 1}}"
        )
        assert spec.get("queue_policy", "drop_oldest") == "drop_oldest", (
            f"{path.name}: {node}.{name} must not use backpressure on frames"
        )


def reads_frames(node: dict) -> bool:
    return any(name for name, _, _ in frame_inputs({"nodes": [node]}))


@pytest.mark.parametrize("path", DATAFLOWS, ids=lambda p: p.name)
def test_one_camera_node_per_dataflow(path):
    """A node with a `frame` output and no frame input is a camera; one that
    reads frames and sends them on (basar-decode) is not (AD-15)."""
    flow = yaml.safe_load(path.read_text())
    cameras = [
        n["id"]
        for n in flow["nodes"]
        if "frame" in (n.get("outputs") or []) and not reads_frames(n)
    ]
    assert len(cameras) == 1, f"{path.name}: frame producers {cameras} (AD-1: one camera node)"


@pytest.mark.parametrize("path", DATAFLOWS, ids=lambda p: p.name)
def test_only_a_decoder_reads_jpeg(path):
    """A camera sending `--encoding jpeg` feeds decoders only: analysers read
    `rgb8` (§2.3), and would exit 1 on the first JPEG."""
    flow = yaml.safe_load(path.read_text())
    nodes = {n["id"]: n for n in flow["nodes"]}
    for camera in nodes.values():
        if "--encoding jpeg" not in " ".join(str(camera.get("args", "")).split()):
            continue
        for node in nodes.values():
            for name, spec in (node.get("inputs") or {}).items():
                source = spec if isinstance(spec, str) else spec.get("source", "")
                if source == f"{camera['id']}/frame":
                    assert "frame" in (node.get("outputs") or []), (
                        f"{path.name}: {node['id']}.{name} reads JPEG from {camera['id']}; "
                        "only a decoder may"
                    )


@pytest.mark.parametrize("path", DATAFLOWS, ids=lambda p: p.name)
def test_every_input_comes_from_another_node_that_exists(path):
    flow = yaml.safe_load(path.read_text())
    outputs = {n["id"]: set(n.get("outputs") or []) for n in flow["nodes"]}
    for node in flow["nodes"]:
        for name, spec in (node.get("inputs") or {}).items():
            source = spec if isinstance(spec, str) else spec.get("source", "")
            if source.startswith("dora/"):
                continue  # a timer
            producer, _, output = source.partition("/")
            assert producer != node["id"], f"{path.name}: {node['id']}.{name} reads its own output"
            assert output in outputs.get(producer, set()), (
                f"{path.name}: {node['id']}.{name} reads {source}, which no node outputs"
            )


@pytest.mark.parametrize("path", DATAFLOWS, ids=lambda p: p.name)
def test_event_inputs_have_room_so_facts_are_not_dropped(path):
    """dora drops the oldest message when an input's queue is full (default
    10). For frames that is the point; for events it loses facts — a lost
    `disappeared` left stale tracks in the web view (2026-12-02)."""
    flow = yaml.safe_load(path.read_text())
    for node in flow["nodes"]:
        for name, spec in (node.get("inputs") or {}).items():
            source = spec if isinstance(spec, str) else spec.get("source", "")
            if source.endswith("/event"):
                size = spec.get("queue_size", 10) if isinstance(spec, dict) else 10
                assert size >= 100, f"{path.name}: {node['id']}.{name} queue_size {size} < 100"
