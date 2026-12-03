#!/usr/bin/env python3
"""Conformance harness: runs an analyser in a dataflow, checks the facts.

For one case it writes a dora dataflow (protocol/README.md §6) —

    camera   : nodes/scene.py, filming a synthetic scene, writing its truth
    analyser : the node under test, frame input queue_size 1
    recorder : protocol/recorder.py, writing every event to a file

— runs it with `dora run`, and checks what the analyser published:

    python protocol/conform.py --scene protocol/fixtures/scenes/crossing.json \\
        --camera protocol/fixtures/cameras/test-640x480.json --expect-motion \\
        --analyser crates/basar/target/release/basar-motion

Scenes are synthetic, so for every frame the scene node records where each
object was drawn, keyed by `captured_ns`. A `motion` event is checked
against the truth *for the frame it names*, and that `captured_ns` is
checked to be a frame that was really sent.

Runs with the repo's .venv (tools/setup.sh), which has dora's Python side;
the Python nodes run with the same interpreter as this script. Exit 0 when
every check passes.
"""

from __future__ import annotations

import argparse
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
sys.path.insert(0, str(HERE))

from bearing import Camera, angle_gap, bearing
from scene import Scene

ENVELOPE = ("type", "core", "node", "camera", "ts")
ABOUT_A_FRAME = {"motion", "face", "object"}
NODE = "motion"  # the analyser's node id in the generated dataflow


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument(
        "--analyser",
        default=str(HERE / "doubles/motion.py"),
        help="the node under test: an executable, or a .py run with this Python; "
        "extra args after it are passed on (default: the Python double)",
    )
    p.add_argument("--scene", required=True)
    p.add_argument("--camera", required=True)
    p.add_argument("--speed", type=float, default=1.0, help="2 = twice real time")
    p.add_argument("--expect-motion", action="store_true", help="at least one motion event")
    p.add_argument("--expect-no-motion", action="store_true", help="no motion event at all")
    p.add_argument("--azimuth-tolerance", type=float, default=5.0)
    p.add_argument("--elevation-tolerance", type=float, default=5.0)
    p.add_argument(
        "--corrupt",
        choices=["encoding", "resolution", "length", "metadata"],
        help="the camera breaks frame 5; expect an error and exit 1",
    )
    p.add_argument("--skip-frames", type=int, default=0, help="the camera drops every Nth frame")
    p.add_argument(
        "--end-slack",
        type=int,
        default=2,
        help="frames at either end of the run an analyser may never see: dora starts it "
        "after the camera, and stops it before a frame still queued for it is delivered",
    )
    p.add_argument(
        "--decoder",
        help="send JPEG frames through this decoder node (basar-decode) to the analyser, "
        "as between machines (§2.3, AD-15)",
    )
    p.add_argument("--keep", action="store_true", help="keep the case's folder and say where")
    p.add_argument("--verbose", "-v", action="store_true")
    args = p.parse_args()

    if not shutil.which("dora"):
        print("no `dora` CLI on PATH — see tools/setup.sh")
        return 2
    cam = Camera.load(args.camera)
    scene = Scene.load(args.scene, cam.width, cam.height)
    tmp = Path(tempfile.mkdtemp(prefix="basar-conform-"))
    truth_file, events_file = tmp / "truth.jsonl", tmp / "events.jsonl"

    analyser = shlex.split(args.analyser)
    if analyser[0].endswith(".py"):
        analyser = [sys.executable, *analyser]
    # Absolute, but not resolved: resolving .venv/bin/python follows its
    # symlink out of the venv, and the node would lose dora and numpy.
    analyser[0] = str(Path(analyser[0]).absolute())
    camera = str(Path(args.camera).resolve())
    scene_args = [str(REPO / "nodes/scene.py"), "--scene", str(Path(args.scene).resolve())]
    scene_args += ["--camera", camera, "--truth", str(truth_file)]
    if args.skip_frames:
        scene_args += ["--skip-frames", str(args.skip_frames)]
    if args.corrupt:
        scene_args += ["--corrupt", args.corrupt]
    if args.decoder:
        scene_args += ["--encoding", "jpeg"]
    period_ms = max(1, round(1000 / (scene.fps * args.speed)))

    source = "decode" if args.decoder else "camera"
    dataflow = {
        "nodes": [
            {
                "id": "camera",
                "path": sys.executable,
                "args": shlex.join(scene_args),
                "inputs": {"tick": f"dora/timer/millis/{period_ms}"},
                "outputs": ["frame"],
            },
            {
                "id": NODE,
                "path": analyser[0],
                "args": shlex.join([*analyser[1:], "--camera", camera]),
                "inputs": {"frame": {"source": f"{source}/frame", "queue_size": 1}},
                "outputs": ["event"],
            },
            {
                "id": "recorder",
                "path": sys.executable,
                "args": shlex.join([str(HERE / "recorder.py"), "--out", str(events_file)]),
                "inputs": {NODE: f"{NODE}/event"},
            },
        ]
    }
    if args.decoder:
        dataflow["nodes"].insert(
            1,
            {
                "id": "decode",
                "path": str(Path(args.decoder).absolute()),
                "args": shlex.join(["--camera", camera]),
                "inputs": {"frame": {"source": "camera/frame", "queue_size": 1}},
                "outputs": ["frame", "event"],
            },
        )
    # JSON is YAML, and needs no YAML library.
    (tmp / "dataflow.yml").write_text(json.dumps(dataflow, indent=2))

    print(f"── {scene.description or Path(args.scene).name}")
    print(f"  analyser   : {shlex.join(analyser)}")
    if args.decoder:
        print(f"  via        : {args.decoder} (JPEG frames)")
    seconds = scene.frames / scene.fps / args.speed
    try:
        run = subprocess.run(
            ["dora", "run", str(tmp / "dataflow.yml")],
            check=False,
            capture_output=True,
            text=True,
            timeout=seconds + 30,
            cwd=tmp,
            env={**os.environ, "RUST_LOG": "error"},
        )
        code, log = run.returncode, run.stdout + run.stderr
    except subprocess.TimeoutExpired as e:
        code, log = None, (e.stdout or b"").decode() + (e.stderr or b"").decode()

    failures = check(args, cam, code, truth_file, events_file)
    if args.verbose or (failures and log.strip()):
        tail = [line for line in log.splitlines() if line.strip()][-8:]
        print("  dora       : " + "\n               ".join(tail))
    if args.keep:
        print(f"  kept       : {tmp}")
    else:
        shutil.rmtree(tmp, ignore_errors=True)
    return report(failures)


def check(args, cam: Camera, code, truth_file: Path, events_file: Path) -> list[str]:
    failures: list[str] = []
    if code is None:
        failures.append("the dataflow did not finish (timeout)")

    sent = (
        [json.loads(line) for line in truth_file.read_text().splitlines()]
        if (truth_file.exists())
        else []
    )
    events = (
        [json.loads(line) for line in events_file.read_text().splitlines()]
        if (events_file.exists())
        else []
    )
    print(
        f"  frames     : {len(sent)} sent"
        + (f", every {args.skip_frames}th dropped" if args.skip_frames else "")
    )
    print(
        f"  events     : {summarise([e.get('type', e.get('_not_json') and 'NOT-JSON') for e in events])}"
    )

    # ── every event is well-formed ───────────────────────────────────────
    for e in events:
        if "_not_json" in e:
            failures.append(f"published something that is not JSON: {e['_not_json'][:60]!r}")
            break
        missing = [k for k in ENVELOPE if k not in e]
        if missing:
            failures.append(f"`{e.get('type')}` lacks envelope key(s) {missing}")
            break
        if e["core"] != "basar" or e["node"] != NODE:
            failures.append(f"envelope says core={e['core']!r} node={e['node']!r}")
            break

    types = [e.get("type") for e in events]
    if not types or types[0] != "ready":
        failures.append(f"the first event must be `ready`, got {types[:1]}")
    elif events[0].get("protocol") != 2 or events[0].get("resolution") != [cam.width, cam.height]:
        failures.append(
            f"`ready` says {events[0]}, expected protocol 2 at {cam.width}x{cam.height}"
        )

    # ── a broken frame ends the analyser loudly ──────────────────────────
    if args.corrupt:
        errors = [e for e in events if e.get("type") == "error"]
        if not errors:
            failures.append(f"a frame with bad {args.corrupt} produced no `error`")
        else:
            print(f"  error      : {errors[0].get('message')}")
        if "bye" in types:
            failures.append("`bye` after a broken frame: the analyser carried on")
        if code == 0:
            failures.append("dora exited 0, so the analyser did not exit 1")
        return failures

    # ── a clean end: health, then bye, then exit 0 ────────────────────────
    if types[-2:] != ["health", "bye"]:
        failures.append(f"a clean end is `health`, `bye`; the last events were {types[-2:]}")
    if "error" in types:
        failures.append(f"unexpected error: {next(e for e in events if e['type'] == 'error')}")
    if code not in (0, None):
        failures.append(f"dora exited {code} after a clean run")

    # ── health accounts for frames ───────────────────────────────────────
    healths = [e for e in events if e.get("type") == "health"]
    if healths and sent:
        final = healths[-1]
        got, skipped = final.get("frames_received", 0), final.get("frames_skipped", 0)
        seqs = [s["seq"] for s in sent]
        if not 1 <= got <= len(sent):
            failures.append(f"frames_received={got}, but {len(sent)} were sent")
        # Every seq from the first the analyser saw to the last is either
        # received or skipped, so the total can only fall short by frames at
        # either end that it never saw (--end-slack).
        span = seqs[-1] - seqs[0] + 1
        if not span - args.end_slack <= got + skipped <= span:
            failures.append(
                f"frames_received {got} + frames_skipped {skipped} = {got + skipped}, "
                f"but seq ran {seqs[0]}–{seqs[-1]} ({span})"
            )
        if args.skip_frames and args.speed == 1 and skipped < span // args.skip_frames - 1:
            failures.append(
                f"the camera dropped ~{span // args.skip_frames}, frames_skipped={skipped}"
            )
        keys = ("frames_received", "frames_skipped", "latency_ms")
        print(f"  health     : {json.dumps({k: final.get(k) for k in keys})}")

    # ── facts about frames ───────────────────────────────────────────────
    truth = {s["captured_ns"]: s["placed"] for s in sent}
    for e in (e for e in events if e.get("type") in ABOUT_A_FRAME):
        if e.get("captured_ns") not in truth:
            failures.append(
                f"`{e['type']}` names captured_ns={e.get('captured_ns')}, no frame sent"
            )
            break

    motions = [e for e in events if e.get("type") == "motion"]
    worst_az = worst_el = 0.0
    for e in motions:
        placed = truth.get(e.get("captured_ns"), [])
        if not placed:
            failures.append(
                f"motion at captured_ns={e.get('captured_ns')} in a frame with nothing in it"
            )
            continue
        try:
            az, el = float(e["azimuth"]), float(e["elevation"])
            x0, y0, x1, y1 = e["box"]
            amount = float(e["amount"])
        except (KeyError, TypeError, ValueError):
            failures.append(f"motion lacks azimuth/elevation/box/amount: {e}")
            continue
        if not (0 <= x0 <= x1 <= 1 and 0 <= y0 <= y1 <= 1 and 0 < amount <= 1):
            failures.append(f"motion box/amount out of range: box={e['box']} amount={amount}")
        regions = e.get("regions")
        if not isinstance(regions, list) or not regions:
            failures.append(f"motion lacks its regions: {e}")
        else:
            for r in regions:
                rx0, ry0, rx1, ry1 = r["box"]
                inside = x0 <= rx0 <= rx1 <= x1 and y0 <= ry0 <= ry1 <= y1
                if not inside or not 0 < r["amount"] <= amount + 1e-9:
                    failures.append(f"a motion region is not inside the union: {r} in {e['box']}")
                    break
        # The nearest object, by azimuth, is the one this is about.
        true = min((bearing(cam, u, v) for _id, u, v in placed), key=lambda t: angle_gap(t[0], az))
        worst_az = max(worst_az, angle_gap(true[0], az))
        worst_el = max(worst_el, abs(true[1] - el))
        if args.verbose:
            print(
                f"  motion     : az {az:6.1f} (true {true[0]:6.1f})  el {el:5.1f} (true {true[1]:5.1f})"
            )
    if motions:
        print(
            f"  motion     : {len(motions)} events, worst error azimuth {worst_az:.1f}°, elevation {worst_el:.1f}°"
        )
        if worst_az > args.azimuth_tolerance:
            failures.append(
                f"a motion azimuth was {worst_az:.1f}° off (tolerance {args.azimuth_tolerance}°)"
            )
        if worst_el > args.elevation_tolerance:
            failures.append(
                f"a motion elevation was {worst_el:.1f}° off (tolerance {args.elevation_tolerance}°)"
            )
    if args.expect_motion and not motions:
        failures.append("expected motion, got no `motion` event")
    if args.expect_no_motion and motions:
        failures.append(f"expected no motion, got {len(motions)} `motion` events")
    return failures


def summarise(types: list) -> str:
    out: list[str] = []
    for t in types:
        if out and out[-1].split(" ×")[0] == t:
            n = int(out[-1].split(" ×")[1]) + 1 if " ×" in out[-1] else 2
            out[-1] = f"{t} ×{n}"
        else:
            out.append(str(t))
    return ", ".join(out) or "none"


def report(failures: list[str]) -> int:
    for f in failures:
        print(f"  ✗ {f}")
    print(f"  RESULT     : {'FAIL' if failures else 'PASS'}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
