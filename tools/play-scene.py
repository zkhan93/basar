#!/usr/bin/env python3
"""Run a core on a synthetic scene, in a loop, so there is something to watch.

A stand-in for the camera shell until the Pi shell exists (build order step
5): it listens on a frame socket, starts the core with `--zmq-pub`, and plays
a scene over and over, paced by its capture timestamps. Watch what the core
reports from another terminal:

    python3 tools/play-scene.py                       # crossing.json, the Rust core
    python3 tools/basar-watch.py                      # in another terminal

    python3 tools/play-scene.py --scene protocol/fixtures/scenes/rising-left.json
    python3 tools/play-scene.py --core python         # the Python stand-in core

Ctrl-C stops: stdin is closed, so the core says goodbye properly. The core's
own stdout (the same events) is not printed here — that is the monitor's
job; its stderr is.
"""

from __future__ import annotations

import argparse
import os
import shlex
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "protocol"))

from bearing import Camera
from scene import Scene
from wire import Mailbox, frame_bytes

RUST = REPO / "crates/basar-core/target/release/basar-core"
PYTHON = f"{sys.executable} {REPO / 'protocol/doubles/fake-core.py'}"


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--scene", default=str(REPO / "protocol/fixtures/scenes/crossing.json"))
    p.add_argument("--camera", default=str(REPO / "protocol/fixtures/cameras/test-640x480.json"))
    p.add_argument(
        "--core",
        default=os.environ.get("BASAR_CORE", str(RUST)),
        help="'python' for the stand-in, or a path to basar-core (env BASAR_CORE)",
    )
    p.add_argument("--zmq-pub", default="tcp://127.0.0.1:5560")
    p.add_argument("--loops", type=int, default=0, help="0 = until Ctrl-C")
    args = p.parse_args()

    if args.core == "python":
        core = PYTHON
        zmq = []  # the stand-in has no ZeroMQ; watch its stdout instead
    else:
        if not Path(args.core).exists():
            sys.exit(f"no core at {args.core} — build it, or pass --core python")
        core = shlex.quote(args.core) + " serve"
        zmq = ["--zmq-pub", args.zmq_pub]

    cam = Camera.load(args.camera)
    scene = Scene.load(args.scene, cam.width, cam.height)

    tmp = tempfile.mkdtemp(prefix="basar-play-")
    path = os.path.join(tmp, "frames.sock")
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind(path)
    server.listen(1)

    cmd = shlex.split(core) + ["--frame-socket", path, "--camera", args.camera] + zmq
    print(f"scene  : {scene.description}")
    print(f"core   : {' '.join(cmd)}")
    if zmq:
        print(
            f"watch  : python3 tools/basar-watch.py --endpoint {args.zmq_pub.replace('*', '127.0.0.1')}"
        )
    print("Ctrl-C to stop\n")

    out = None if not zmq else subprocess.DEVNULL  # stand-in: show its events here
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=out, text=True)
    server.settimeout(10)
    try:
        conn, _ = server.accept()
    except TimeoutError:
        proc.kill()
        sys.exit("the core never connected")
    time.sleep(0.3)  # `ready` is published right after connecting

    mailbox = Mailbox(conn)
    stop = threading.Event()
    signal.signal(signal.SIGINT, lambda *_: stop.set())
    period = int(1e9 / scene.fps)
    start = time.monotonic_ns()
    n = loop = 0
    rendered = [scene.render(f) for f in range(scene.frames)]  # render once, play forever
    while not stop.is_set() and proc.poll() is None:
        f = n % scene.frames
        if f == 0:
            loop += 1
            if args.loops and loop > args.loops:
                break
            print(f"  loop {loop}: {scene.frames} frames at {scene.fps:g} fps", flush=True)
        due = start + n * period
        delay = (due - time.monotonic_ns()) / 1e9
        if delay > 0:
            stop.wait(delay)
        mailbox.put(n, due, frame_bytes(n, due, cam.width, cam.height, rendered[f], None))
        n += 1

    mailbox.close()
    print(f"\nsent {len(mailbox.sent)} frames, {mailbox.dropped} dropped by the mailbox")
    try:
        proc.stdin.close()
        proc.wait(timeout=5)
    except (OSError, subprocess.TimeoutExpired):
        proc.kill()
    server.close()
    os.unlink(path)
    os.rmdir(tmp)
    return 0


if __name__ == "__main__":
    sys.exit(main())
