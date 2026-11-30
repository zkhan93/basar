# Basar wire protocol — version 1

**This file is the contract.** Where it and an implementation disagree, the
implementation is wrong. Change this file and the harness (`conform.py`)
together; a protocol change with no conformance case is how drift starts.

```
shell ── frames: header + RGB24 (AF_UNIX stream) ──▶ core     §2
shell ── commands: newline JSON (core's stdin)   ──▶ core     §3
core  ── events: newline JSON (stdout)           ──▶ shell    §4
core  ── the same events (ZeroMQ PUB, optional)  ──▶ anyone   §4.4
```

The *why* behind each rule is in `docs/DECISIONS.md`; the AD numbers below
point there.

---

## 1. Starting a core

```
basar-core serve --frame-socket <path> --camera <camera.json> [--zmq-pub <endpoint>]
```

1. The **shell listens** on `<path>` (AF_UNIX, `SOCK_STREAM`), then starts the
   core. The core **connects**. A core restart therefore never reopens the
   camera, and a shell can start capture before the core is ready.
2. The core reads `<camera.json>` (§5). If it is missing or invalid, the core
   writes an `error` event and exits non-zero **before** connecting.
3. Once connected, the core writes `ready` (§4.2). **The shell sends no frame
   before `ready`.** Frame 0 is then never lost to a core still starting.
4. The session ends when the core's stdin reaches EOF (the shell died or is
   done) or on `quit`: the core writes a final `health`, then `bye`, then exits
   0. Losing the frame socket is an `error` and a non-zero exit.

---

## 2. Frames — shell → core

Each frame is a **32-byte header** followed by the pixels. All integers are
little-endian.

| Offset | Field | Type | Meaning |
| --- | --- | --- | --- |
| 0 | `magic` | 4 bytes | the ASCII bytes `BSR1`. Anything else: the stream is out of step — `error`, exit non-zero |
| 4 | `seq` | `u32` | frame number, +1 per frame the camera delivered. A gap means the shell dropped frames (§2.2) |
| 8 | `captured_ns` | `u64` | when the sensor captured the frame, `CLOCK_MONOTONIC` nanoseconds on the shell's host (AD-5) |
| 16 | `width` | `u16` | must equal `camera.json`'s `resolution[0]` |
| 18 | `height` | `u16` | must equal `resolution[1]` |
| 20 | `stride` | `u32` | bytes per row, ≥ `width × 3` (padding allowed, ignored) |
| 24 | `bytes` | `u32` | payload length; must equal `stride × height` |
| 28 | `flags` | `u32` | 0. Reserved (e.g. a later shared-memory mode). Non-zero: `error`, exit |

Then `bytes` bytes of **RGB24**: 3 bytes per pixel in R, G, B order, rows
top to bottom, pixels left to right (AD-3).

A frame whose `width`/`height` differ from the camera's is an `error` and a
non-zero exit, never a resize. Vision that *almost* works — a BGR/RGB swap,
a wrong resolution read as the right one — is the failure this prevents.

### 2.1 Time

`captured_ns` is the only clock. A core must not infer time from frame
counts or arrival, and must not assume a frame rate: the rate may vary, and
frames may be missing. Every event about a frame carries that frame's
`captured_ns` (§4.1).

### 2.2 The newest frame wins (AD-4)

**The shell never blocks on the core.** A shell keeps a one-frame mailbox in
front of the socket: a new frame replaces any frame still waiting to be sent,
and the replaced frame is a drop. (A frame already being written is finished
first; frames are never split or interleaved.) The `seq` gap tells the core.

Inside the core, each analyser takes the newest frame available when it is
ready for one. Falling behind skips frames; it never queues them.

---

## 3. Commands — stdin → core

One JSON object per line.

| Command | Effect |
| --- | --- |
| `{"cmd": "ping"}` | the core answers `{"type": "pong"}` |
| `{"cmd": "quit"}` | final `health`, `bye`, exit 0 |
| `{"cmd": "snapshot"}` | publish the newest frame once as JPEG on ZeroMQ `frame` (§4.4). Not part of conformance in v1 |

EOF on stdin means `quit`. An unknown command is an `error` event, and the
core carries on.

---

## 4. Events — core → stdout (and ZeroMQ)

One JSON object per line on **stdout**, nothing else on stdout ever — logs go
to stderr. Keys not listed here may be added; consumers must ignore keys they
do not know.

### 4.1 Envelope

Every event has:

| Key | Meaning |
| --- | --- |
| `type` | the event's name (AD-8: the same key on stdout and ZeroMQ) |
| `core` | `"basar"` |
| `camera` | `camera.json`'s `id` |
| `ts` | wall-clock seconds (float), when the event was written — for humans and logs |

Events **about a frame** (`motion`, `appeared`, `moved`, `disappeared`) also
have `captured_ns`: the capture time of the frame the fact was computed from.

### 4.2 Events in version 1

| `type` | When | Keys |
| --- | --- | --- |
| `ready` | once, after connecting | `protocol: 1`, `resolution: [w, h]`, `analysers: ["motion", …]`, `backend` (string) |
| `motion` | an analysed frame differs from the previous analysed one | `captured_ns`, `box`, `azimuth`, `elevation`, `amount` |
| `health` | every 2 s, and once just before `bye` | `frames_received`, `frames_analysed: {analyser: n}`, `seq_gaps`, `latency_ms: {p50, max}` (capture → event, over the period; `null` if no event) |
| `pong` | after `ping` | — |
| `error` | anything wrong | `message` |
| `bye` | last line before a clean exit | — |

- `box`: `[x0, y0, x1, y1]`, each 0–1 of the image width/height, in the
  continuous pixel convention of §5.1.
- `azimuth`, `elevation`: degrees, of the **centre of `box`**, in the robot's
  frame (§5.2). Rounded to 0.1.
- `amount`: the fraction of the image that changed, 0–1.
- `frames_received` counts frames the core has read in full, from the start
  of the session. `seq_gaps` counts frames the shell reported as dropped
  (the sum of gaps in `seq`).

### 4.3 Planned (step 4, not in conformance yet)

`appeared`, `moved`, `disappeared` with `track`, `label`, `confidence`,
`box`, `azimuth`, `elevation` (AD-7). A track is published only once it is
settled, `moved` is rate-limited, `disappeared` follows a timeout.

### 4.4 ZeroMQ

With `--zmq-pub <endpoint>` the core also publishes on a PUB socket:

| Topic | Frames | Content |
| --- | --- | --- |
| `event` | 2: topic, JSON | every stdout event, byte-for-byte the same JSON |
| `frame` | 3: topic, JSON header, JPEG | snapshots only, never a stream (AD-2) |

---

## 5. The camera file

```json
{
  "id": "test-640x480",
  "resolution": [640, 480],
  "intrinsics": {"fx": 600.0, "fy": 600.0, "cx": 320.0, "cy": 240.0},
  "distortion": [0.0, 0.0, 0.0, 0.0, 0.0],
  "mount": {"xyz_m": [0.0, 0.0, 0.0], "yaw_deg": 0.0, "pitch_deg": 0.0, "roll_deg": 0.0},
  "notes": "how and when these values were measured"
}
```

`distortion` (OpenCV's k1, k2, p1, p2, k3) is carried but **ignored in
version 1**; bearings assume a pinhole. `xyz_m` is carried for consumers that
need it; bearings are directions and do not use it.

### 5.1 Pixels

Pixel coordinates are **continuous**: the origin is the top-left corner of
the top-left pixel, so pixel `(i, j)` covers `[i, i+1) × [j, j+1)` and its
centre is `(i + 0.5, j + 0.5)`. `cx`, `cy` and `box` use the same convention.

### 5.2 From a pixel to a bearing

The robot's frame follows ROS REP-103: **x forward, y left, z up** (AD-9).

1. The ray through pixel `(u, v)`, in the camera's frame:
   `d = (1, −(u − cx) / fx, −(v − cy) / fy)` — right of centre is −y, below
   centre is −z.
2. Rotate it by the mount: `d' = Rz(yaw) · Ry(pitch) · Rx(roll) · d`, with the
   right-hand rule about each axis. In words: **positive yaw turns the camera
   left, positive pitch tilts it down, positive roll drops its right side.**

   ```
   Rx(r) = [[1, 0, 0], [0, cos r, −sin r], [0, sin r, cos r]]
   Ry(p) = [[cos p, 0, sin p], [0, 1, 0], [−sin p, 0, cos p]]
   Rz(y) = [[cos y, −sin y, 0], [sin y, cos y, 0], [0, 0, 1]]
   ```
3. `azimuth = atan2(d'y, d'x)` — positive to the left, counter-clockwise seen
   from above; `elevation = atan2(d'z, hypot(d'x, d'y))` — positive up. Both
   in degrees, azimuth in (−180, 180].

`protocol/bearing.py` is the reference; `tests/test_bearing.py` pins it.

---

## 6. Conformance

```bash
./protocol/run-suite.sh                         # against the stand-in core
./protocol/run-suite.sh "basar-core serve --frame-socket {socket} --camera {camera}"
```

`conform.py` plays the shell: it listens, starts the core, waits for `ready`,
streams a scene (`fixtures/scenes/*.json`) paced by its own timestamps through
a one-frame mailbox, closes stdin, and checks what came back. Scenes are
synthetic so the truth is exact: every object's pixel position, and so its
bearing, is known for every frame. `protocol/doubles/fake-core.py` is a
second, independent implementation in Python, so the harness is never only
tested against itself.
