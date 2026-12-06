#!/usr/bin/env python3
"""The smallest downstream listener: react to Basar's gestures, with sound.

    .venv/bin/python tools/gesture-listener.py [--endpoint tcp://192.168.1.71:5571] [--quiet]

Basar only says *which* gesture it saw; what it means is up to whoever
listens (AD-2). This is the whole recipe a downstream system needs: subscribe
to the ZeroMQ bridge, act on three event types. Copy it.

Every message is two frames, the topic `basar.event` and one JSON object
(protocol/README.md). The three that matter:

    {"type": "gesture_armed", "track": 25, "wake": "open_palm", "armed_s": 4.0, ...}
        → the wake pose was held: a command may follow within armed_s seconds.
          Tell the person you are listening (here: a rising chirp).
    {"type": "gesture", "name": "swipe_right", "kind": "swipe", "track": 25,
     "person": "zeeshan", "face": 3, ...}
        → a command: act on `name` (here: a tone, then the action).
    {"type": "gesture_disarmed", "track": 25, "reason": "timeout" | "hand lost"}
        → stopped listening without a command (here: a low blip).

`person` is whose hand it was, when registered (tools/people.py). With
robot.yml's `--people registered` only registered people's hands arm it at
all, so a listener need not check — but it can, to act differently per person.

Sounds are made here (no sound files) and played with PipeWire's `pw-play`,
or ALSA's `aplay`, without waiting, so a slow player never delays an event.
"""

from __future__ import annotations

import argparse
import json
import math
import shutil
import struct
import subprocess
import tempfile
import wave
from pathlib import Path

import zmq

RATE = 22050
SOUNDS = Path(tempfile.gettempdir()) / "basar-gesture-sounds"
PLAYER = shutil.which("pw-play") or shutil.which("aplay")


def tone(name: str, notes: list[tuple[float, float]]) -> Path:
    """A WAV of (frequency Hz, seconds) notes, each faded in and out so it
    does not click; made once and kept."""
    path = SOUNDS / f"{name}.wav"
    if not path.exists():
        SOUNDS.mkdir(exist_ok=True)
        frames = bytearray()
        for freq, secs in notes:
            n = int(RATE * secs)
            for i in range(n):
                fade = min(1.0, i / (RATE * 0.01), (n - i) / (RATE * 0.01))
                frames += struct.pack(
                    "<h", int(12000 * fade * math.sin(2 * math.pi * freq * i / RATE))
                )
        with wave.open(str(path), "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(RATE)
            w.writeframes(bytes(frames))
    return path


def play(path: Path) -> None:
    if PLAYER:
        subprocess.Popen([PLAYER, str(path)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


ARMED = tone("armed", [(660, 0.07), (990, 0.09)])  # rising: "I'm listening"
DISARMED = tone("disarmed", [(330, 0.12)])  # low: "never mind"
RIGHT = tone("right", [(880, 0.06), (1320, 0.12)])
LEFT = tone("left", [(1320, 0.06), (880, 0.12)])


def on_swipe_right(e: dict) -> None:
    play(RIGHT)
    print(f"→ swipe right ({e['side']} hand): next track, say")


def on_swipe_left(e: dict) -> None:
    play(LEFT)
    print(f"← swipe left ({e['side']} hand): previous track, say")


# Gesture name (as registered with tools/gestures.py) → what to do.
ACTIONS = {
    "swipe_right": on_swipe_right,
    "swipe_left": on_swipe_left,
}


def main() -> None:
    global PLAYER
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    # The house broker on the NAS: wherever Basar runs, its events are there.
    # tcp://127.0.0.1:5560 is the bridge itself, on the machine that runs it.
    p.add_argument("--endpoint", default="tcp://192.168.1.71:5571")
    p.add_argument("--quiet", action="store_true", help="no sounds")
    args = p.parse_args()
    if args.quiet:
        PLAYER = None
    elif not PLAYER:
        print("(no pw-play or aplay found: no sounds)")

    sock = zmq.Context().socket(zmq.SUB)
    sock.connect(args.endpoint)
    sock.setsockopt(zmq.SUBSCRIBE, b"basar.")
    print(f"listening on {args.endpoint} — wake, then a gesture (Ctrl-C to stop)")
    try:
        while True:
            _topic, data = sock.recv_multipart()
            e = json.loads(data)
            if e["type"] == "gesture_armed":
                play(ARMED)
                who = e.get("person") or "someone"
                print(f"● armed by {who}'s {e['side']} hand — listening for {e['armed_s']:g} s")
            elif e["type"] == "gesture_disarmed":
                play(DISARMED)
                print(f"○ stopped listening ({e['reason']})")
            elif e["type"] == "gesture":
                action = ACTIONS.get(e["name"])
                if action:
                    action(e)
                else:
                    print(f"gesture {e['name']!r}: nothing assigned")
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
