#!/usr/bin/env python3
"""Conformance harness: plays the shell, drives any core, checks the facts.

It does what a real shell does (protocol/README.md §1–2): listens on the frame
socket, starts the core with `{socket}` and `{camera}` filled in, waits for
`ready`, streams a synthetic scene paced by its own capture timestamps through
a one-frame mailbox, then closes stdin and checks everything the core wrote.

    python3 protocol/conform.py --scene protocol/fixtures/scenes/crossing.json \\
        --camera protocol/fixtures/cameras/test-640x480.json --expect-motion \\
        --helper "basar-core serve --frame-socket {socket} --camera {camera}"

Scenes are synthetic, so for every frame the harness knows where each object
was drawn and therefore its true bearing (scene.py, bearing.py). A `motion`
event is checked against the truth *for the frame it names* — by
`captured_ns`, which is also checked to be a frame that was really sent.

Exit 0 when every check passes. Stdlib only.
"""

from __future__ import annotations

import argparse
import itertools
import json
import os
import shlex
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bearing import Camera, angle_gap, bearing
from scene import Scene

HEADER = struct.Struct("<4sIQHHIII")  # protocol/README.md §2 — 32 bytes
MAGIC = b"BSR1"
assert HEADER.size == 32

ENVELOPE = ("type", "core", "camera", "ts")
ABOUT_A_FRAME = {"motion", "appeared", "moved", "disappeared"}


class Mailbox:
    """The shell's one-frame mailbox (§2.2): a new frame replaces an unsent one.

    A sender thread writes whole frames, blocking; `put` never blocks. A frame
    replaced before the sender took it is a drop, and the next `seq` sent
    shows the gap — exactly what a real shell does when the core is slow.
    """

    def __init__(self, conn: socket.socket):
        self.conn = conn
        self.cv = threading.Condition()
        self.pending: bytes | None = None
        self.closed = False
        self.sent: list[tuple[int, int]] = []  # (seq, captured_ns) written in full
        self.dropped = 0
        self.error: str | None = None
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def put(self, seq: int, captured_ns: int, frame: bytes) -> None:
        with self.cv:
            if self.pending is not None:
                self.dropped += 1
            self.pending = (seq, captured_ns, frame)
            self.cv.notify()

    def close(self) -> None:
        with self.cv:
            self.closed = True
            self.cv.notify()
        self.thread.join(timeout=10)

    def _run(self) -> None:
        while True:
            with self.cv:
                while self.pending is None and not self.closed:
                    self.cv.wait()
                if self.pending is None:
                    return
                seq, captured_ns, frame = self.pending
                self.pending = None
            try:
                self.conn.sendall(frame)
            except OSError as e:
                self.error = f"frame socket: {e}"
                return
            self.sent.append((seq, captured_ns))


def frame_bytes(
    seq: int, captured_ns: int, width: int, height: int, pixels: bytes, corrupt: str | None
) -> bytes:
    magic, w, flags = MAGIC, width, 0
    if corrupt == "magic":
        magic = b"XXXX"
    elif corrupt == "resolution":
        w = width - 2  # a different resolution, same payload length
    elif corrupt == "flags":
        flags = 1
    stride = width * 3
    return HEADER.pack(magic, seq, captured_ns, w, height, stride, len(pixels), flags) + pixels


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument(
        "--helper", required=True, help="core command; {socket} and {camera} are filled in"
    )
    p.add_argument("--scene", required=True)
    p.add_argument("--camera", required=True)
    p.add_argument("--speed", type=float, default=1.0, help="2 = twice real time")
    p.add_argument("--settle", type=float, default=1.0, help="seconds to wait after the last frame")
    p.add_argument("--expect-motion", action="store_true", help="at least one motion event")
    p.add_argument("--expect-no-motion", action="store_true", help="no motion event at all")
    p.add_argument("--azimuth-tolerance", type=float, default=5.0)
    p.add_argument("--elevation-tolerance", type=float, default=5.0)
    p.add_argument(
        "--corrupt",
        choices=["magic", "resolution", "flags"],
        help="send a bad frame at frame 5; expect an error and a non-zero exit",
    )
    p.add_argument(
        "--skip-frames",
        type=int,
        default=0,
        help="leave out every Nth frame's send to make seq gaps (shell drops)",
    )
    p.add_argument("--verbose", "-v", action="store_true")
    args = p.parse_args()

    cam = Camera.load(args.camera)
    scene = Scene.load(args.scene, cam.width, cam.height)
    failures: list[str] = []
    events: list[dict] = []
    bad_lines: list[str] = []

    tmp = tempfile.mkdtemp(prefix="basar-conform-")
    sock_path = os.path.join(tmp, "frames.sock")
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind(sock_path)
    server.listen(1)
    server.settimeout(10)

    cmd = args.helper.replace("{socket}", sock_path).replace("{camera}", args.camera)
    print(f"── {scene.description or Path(args.scene).name}")
    print(f"  helper     : {cmd}")
    proc = subprocess.Popen(
        shlex.split(cmd),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    )

    ready = threading.Event()
    stderr_lines: list[str] = []

    def read_stdout():
        for line in proc.stdout:
            line = line.rstrip("\n")
            try:
                e = json.loads(line)
            except ValueError:
                e = None
            if not isinstance(e, dict):
                bad_lines.append(line)
                continue
            e["_t"] = time.monotonic_ns()
            events.append(e)
            if e.get("type") == "ready":
                ready.set()

    def read_stderr():
        for line in proc.stderr:
            stderr_lines.append(line.rstrip("\n"))
            if args.verbose:
                print(f"  [helper] {line.rstrip()}")

    out_t = threading.Thread(target=read_stdout, daemon=True)
    err_t = threading.Thread(target=read_stderr, daemon=True)
    out_t.start()
    err_t.start()

    mailbox = None
    truth: dict[int, list] = {}  # captured_ns → objects placed in that frame
    try:
        # Wait for the connection, but not for a core that has already exited.
        server.settimeout(0.2)
        deadline = time.monotonic() + 10
        conn = None
        while conn is None:
            try:
                conn, _ = server.accept()
            except TimeoutError:
                if proc.poll() is not None or time.monotonic() > deadline:
                    failures.append("the core never connected to the frame socket")
                    raise _Stop
        conn.settimeout(None)
        deadline = time.monotonic() + 10
        while not ready.wait(0.2):
            if proc.poll() is not None or time.monotonic() > deadline:
                break
        if not ready.is_set():
            failures.append("no `ready` within 10 s of connecting")
            raise _Stop

        mailbox = Mailbox(conn)
        period_ns = int(1e9 / scene.fps)
        start_ns = time.monotonic_ns()
        for f in range(scene.frames):
            due = start_ns + int(f * period_ns / args.speed)
            delay = (due - time.monotonic_ns()) / 1e9
            if delay > 0:
                time.sleep(delay)
            # Stamped as if captured at real pace: captured time is the
            # scene's clock, which the core must use rather than arrival.
            captured_ns = start_ns + f * period_ns
            if args.skip_frames and f % args.skip_frames == args.skip_frames - 1:
                continue
            truth[captured_ns] = scene.placed(f)
            corrupt = args.corrupt if f == 5 else None
            mailbox.put(
                f,
                captured_ns,
                frame_bytes(f, captured_ns, cam.width, cam.height, scene.render(f), corrupt),
            )
            if proc.poll() is not None:
                break
        time.sleep(args.settle)
        mailbox.close()
        if mailbox.error and not args.corrupt:
            failures.append(mailbox.error)
    except _Stop:
        pass

    # End of session: EOF on stdin (§1.4).
    try:
        proc.stdin.close()
    except OSError:
        pass
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        failures.append("the core did not exit within 10 s of stdin EOF")
        proc.kill()
        proc.wait()
    out_t.join(timeout=2)
    err_t.join(timeout=2)
    server.close()
    try:
        os.unlink(sock_path)
        os.rmdir(tmp)
    except OSError:
        pass

    types = [e.get("type") for e in events]
    print(f"  events     : {summarise(types)}")
    if mailbox:
        print(
            f"  frames     : {len(mailbox.sent)} sent, {mailbox.dropped} dropped by the mailbox"
            + (f", every {args.skip_frames}th skipped" if args.skip_frames else "")
        )

    # ── stdout is protocol ───────────────────────────────────────────────
    for line in bad_lines[:3]:
        failures.append(f"stdout line is not a JSON object: {line[:80]!r}")

    for e in events:
        missing = [k for k in ENVELOPE if k not in e]
        if missing:
            failures.append(f"`{e.get('type')}` lacks envelope key(s) {missing}")
            break
    for e in events:
        if e.get("core") not in (None, "basar") or e.get("camera") not in (None, cam.id):
            failures.append(
                f"`{e.get('type')}` has core={e.get('core')!r} camera={e.get('camera')!r}"
            )
            break

    # ── a corrupt frame must end the session loudly ──────────────────────
    if args.corrupt:
        if "error" not in types:
            failures.append(f"a bad frame ({args.corrupt}) produced no `error` event")
        if proc.returncode == 0:
            failures.append(f"a bad frame ({args.corrupt}) still exited 0")
        return report(failures)

    # ── lifecycle ────────────────────────────────────────────────────────
    if not types or types[0] != "ready":
        failures.append(f"first event is {types[:1]}, not `ready`")
    else:
        r = events[0]
        if r.get("protocol") != 1:
            failures.append(f"`ready.protocol` is {r.get('protocol')!r}, not 1")
        if r.get("resolution") != [cam.width, cam.height]:
            failures.append(
                f"`ready.resolution` is {r.get('resolution')}, not {[cam.width, cam.height]}"
            )
    if not types or types[-1] != "bye":
        failures.append(f"last event is {types[-1:]}, not `bye`")
    if len(types) >= 2 and types[-2] != "health":
        failures.append("no final `health` just before `bye`")
    if proc.returncode != 0:
        failures.append(f"exit code {proc.returncode} after a clean session")

    # ── health accounts for every frame ─────────────────────────────────
    healths = [e for e in events if e.get("type") == "health"]
    if healths and mailbox:
        final = healths[-1]
        got = final.get("frames_received")
        if got != len(mailbox.sent):
            failures.append(
                f"final health says frames_received={got}, harness sent {len(mailbox.sent)}"
            )
        sent_seqs = [s for s, _ in mailbox.sent]
        gaps = sum(b - a - 1 for a, b in itertools.pairwise(sent_seqs))
        if final.get("seq_gaps") != gaps:
            failures.append(
                f"final health says seq_gaps={final.get('seq_gaps')}, "
                f"the seq numbers sent had {gaps}"
            )
        print(
            f"  health     : {json.dumps({k: final.get(k) for k in ('frames_received', 'frames_analysed', 'seq_gaps', 'latency_ms')})}"
        )

    # ── facts about frames ───────────────────────────────────────────────
    sent_ns = {ns for _, ns in mailbox.sent} if mailbox else set()
    motions = [e for e in events if e.get("type") == "motion"]
    for e in (e for e in events if e.get("type") in ABOUT_A_FRAME):
        if e.get("captured_ns") not in sent_ns:
            failures.append(
                f"`{e['type']}` names captured_ns={e.get('captured_ns')}, "
                "which is no frame that was sent"
            )
            break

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
        # The nearest object, by azimuth, is the one this is about.
        true = min((bearing(cam, *p.centre) for p in placed), key=lambda t: angle_gap(t[0], az))
        worst_az = max(worst_az, angle_gap(true[0], az))
        worst_el = max(worst_el, abs(true[1] - el))
        if args.verbose:
            print(
                f"  motion     : az {az:6.1f} (true {true[0]:6.1f})  el {el:5.1f} "
                f"(true {true[1]:5.1f})  amount {amount:.3f}"
            )
    if motions:
        print(
            f"  motion     : {len(motions)} events, worst error azimuth {worst_az:.1f}°, "
            f"elevation {worst_el:.1f}°"
        )
        if worst_az > args.azimuth_tolerance:
            failures.append(
                f"a motion azimuth was {worst_az:.1f}° from the truth "
                f"(tolerance {args.azimuth_tolerance}°)"
            )
        if worst_el > args.elevation_tolerance:
            failures.append(
                f"a motion elevation was {worst_el:.1f}° from the truth "
                f"(tolerance {args.elevation_tolerance}°)"
            )
    if args.expect_motion and not motions:
        failures.append("expected motion, got no `motion` event")
    if args.expect_no_motion and motions:
        failures.append(f"expected no motion, got {len(motions)} `motion` events")

    if failures and stderr_lines and not args.verbose:
        print("  stderr     : " + "\n               ".join(stderr_lines[-5:]))
    return report(failures)


class _Stop(Exception):
    pass


def summarise(types: list) -> str:
    out: list[str] = []
    for t in types:
        if out and out[-1].split(" ×")[0] == t:
            n = int(out[-1].split(" ×")[1]) + 1 if " ×" in out[-1] else 2
            out[-1] = f"{t} ×{n}"
        else:
            out.append(str(t))
    return ", ".join(out)


def report(failures: list[str]) -> int:
    for f in failures:
        print(f"  ✗ {f}")
    print(f"  RESULT     : {'FAIL' if failures else 'PASS'}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
