# Basar — Architecture

**Status:** proposed 2026-11-29; steps 0–3 of the build order (§6) are built.
This is the baseline the code is held to; argue with it here before arguing
with it in code.

**Basar (بصر) is sight. Frames in, facts out.** A camera core that looks,
and reports what it sees, as events, to whoever is listening. It is the
vision half of a robot whose hearing is [Raneen](https://github.com/zkhan93/respeaker-openai-assistant);
the two are separate repos and meet only on the wire.

- **A guided tour with diagrams — read this first** → [HOW-IT-WORKS.md](HOW-IT-WORKS.md)
- **Why each boundary is where it is** → [DECISIONS.md](DECISIONS.md) (`AD-1`…)
- Raneen's own reasoning, which most of this is borrowed from →
  its `docs/ARCHITECTURE.md` and `docs/DECISIONS.md` (AD-16 above all)

---

## 1. The shape in one picture

```
SHELL — owns the camera and the platform
  Pi        libcamera / V4L2, exposure, rotation, YUV→RGB, systemd
  macOS     AVFoundation
  test      a video file or a synthetic scene, played at its own timestamps

        │ RGB frames + capture time      │ commands, newline JSON
        │ over AF_UNIX (AD-3, AD-5)      │ over stdin
        ▼                                ▼
CORE — owns turning pixels into facts                      crates/basar-core
  FrameBus ─┬─▶ motion      ─┐
            ├─▶ detector    ─┼─▶ tracker ─▶ EventBus ─▶ stdout / ZeroMQ
            └─▶ (face, …)   ─┘
  camera.json: what the pixels mean in the world (AD-6)
  no device code · no UI · no robot policy

        │ facts: newline JSON on stdout, the same JSON on ZeroMQ (AD-8)
        ▼
CONSUMERS — own what the facts are for
  the robot's brain · fusion with Raneen · a display · a recorder · LEDs
```

Three rules explain everything below. They are Raneen's, applied to light:

1. **The core never opens a camera** (AD-1). It takes frames from a socket.
2. **The core reports facts, never pixels by default, and never decides
   what to do about them** (AD-2). "Person at 40°, track 7, appeared" is a
   fact; turning towards them is the robot's business.
3. **What the hardware is, is data** (AD-6). Where the camera points and how
   wide it sees lives in a file the shell hands the core, not in code.

---

## 2. Three layers

### Shell — owns the camera

Device enumeration, hot-plug, format negotiation, exposure and white balance,
rotation and flip, conversion to the contract's pixel format, and the
**capture timestamp**. One per platform, in whatever that platform speaks
natively — on the Pi, Python next to Raneen's feeder.

The shell is also where the *privacy* indicator lives: a camera that is on
should look on (AD-10).

### Core — owns turning pixels into facts

Rust, like Raneen's core, for the same reasons: memory, startup, one static
binary on the Pi and the Mac, no runtime. Inside:

| | |
| --- | --- |
| **FrameBus** | holds the latest few frames; every analyser has its own cursor and **skips to the newest frame when it falls behind** (AD-4) |
| **Analysers** | consumers of the FrameBus, each at its own rate: motion (cheap, every frame), an object detector (expensive, a few per second), later faces. Adding one adds a consumer, never a mode |
| **Tracker** | turns per-frame detections into tracks with stable ids, and decides when a track is real (AD-7) |
| **Geometry** | pixel → bearing (azimuth, elevation) in the robot's frame, from `camera.json` (AD-6, AD-9) |
| **EventBus** | fan-out to stdout and ZeroMQ, one thread per sink, FIFO |

**Inference is a backend, selected per run** — on the CPU, on an accelerator,
or on the laptop's GPU over the LAN, exactly as Raneen's STT can be local or
`--stt remote`. Which backend comes first is decided by measuring on the Pi,
not now (§6, open questions).

### Consumers — own what the facts are for

Everything downstream of an event. The robot's planner, a fusion process that
joins Basar's `person at 40°` with Raneen's `alexa from 38°`, a screen that
draws boxes, a recorder. Basar never knows which are listening.

---

## 3. The wire (summary — the contract is [`protocol/README.md`](../protocol/README.md))

### 3.1 Frames: shell → core

An AF_UNIX stream the shell **listens** on and the core **connects** to
(Raneen's direction, so a core restart does not need the camera reopened).

Each frame is a fixed 32-byte little-endian header, then the pixels
(exact offsets in `protocol/README.md` §2):

| Field | Type | Meaning |
| --- | --- | --- |
| `magic` | 4 bytes | `BSR1` — a desynchronised stream fails loudly |
| `seq` | `u32` | frame number from the shell; a gap is a drop the shell made |
| `captured_ns` | `u64` | **when the sensor captured it**, `CLOCK_MONOTONIC` ns (AD-5) |
| `width`, `height` | `u16` × 2 | must equal what `ready` declared, or the core exits |
| `stride` | `u32` | bytes per row (≥ width × 3) |
| `bytes` | `u32` | pixel payload length, = stride × height |
| `flags` | `u32` | zero; room for a shared-memory mode later |

Pixels are **RGB24, top row first** (AD-3). Resolution is fixed for a session
and declared up front. Frame *rate* is not part of the contract at all: time
comes from `captured_ns`, never from counting frames or watching them arrive.

**Size, so nobody has to guess:** 640×480 RGB is 0.92 MB a frame — 13.8 MB/s
at 15 fps, nothing for a Unix socket on a Pi 4. 1280×720 at 30 fps is 83 MB/s,
where the copy starts to cost CPU; that is the point to move to shared memory
(a `memfd` passed over the same socket), which the `flags` word leaves
room for. Not before it is measured.

**The shell never blocks on the core** (AD-4). If the core has not taken the
last frame, the shell drops the new one and counts it. A camera that stalls
because a detector is slow is how a robot ends up reacting to the past.

### 3.2 Commands: stdin → core

Newline JSON, like Raneen: `ping`, `quit`, `snapshot` (publish the current
frame as a JPEG once), `enable` / `disable` an analyser. **EOF on stdin means
the shell died**, and the core exits.

### 3.3 Facts: core → everyone

Newline JSON on stdout, the **same objects** on ZeroMQ — one key, `type`, on
both (AD-8; Raneen uses `event` on one and `type` on the other, and it has
cost a bug).

Every event carries the envelope:

```json
{"type": "…", "core": "basar", "camera": "pi-bot-front",
 "captured_ns": 123456789000, "ts": 1795850000.123}
```

`captured_ns` is the capture time of the frame the fact is about — not when
it was computed (AD-5). `ts` is wall-clock seconds, for humans and logs.

| Event | When | Carries |
| --- | --- | --- |
| `ready` | once, after the core has read `camera.json` and connected | resolution, analysers, backend, model ids |
| `appeared` | a track becomes real (AD-7) | `track`, `label`, `confidence`, `box` (0–1 of the image), `azimuth`, `elevation` |
| `moved` | while a track lives, **rate-limited** (e.g. ≤ 2/s, or when it moves ≥ 5°) | same as `appeared` |
| `disappeared` | a track not seen for its timeout | `track`, `label`, last bearing, how long it lived |
| `motion` | something changed, nothing recognised yet | `box`, `azimuth`, `elevation`, `amount` |
| `snapshot` | on command, or attached to an event that asked for one | a JPEG, on the ZeroMQ `frame` topic only — never on stdout |
| `health` | every few seconds | fps in, fps analysed per analyser, drops by the shell and the core, latency capture→event |
| `error`, `bye` | as in Raneen | |

Bearings are degrees in the robot's frame (AD-9), so a consumer can compare a
Basar bearing with a Raneen bearing without knowing where either sensor sits.

---

## 4. The camera, as data (AD-6)

The shell hands the core a file, just as Raneen's shell hands it the mic-array
geometry:

```json
{
  "id": "pi-bot-front",
  "resolution": [640, 480],
  "intrinsics": {"fx": 507.0, "fy": 507.0, "cx": 320.0, "cy": 240.0},
  "distortion": [0.0, 0.0, 0.0, 0.0, 0.0],
  "mount": {"xyz_m": [0.10, 0.0, 0.25], "yaw_deg": 0.0, "pitch_deg": 10.0, "roll_deg": 0.0},
  "notes": "how and when these were measured"
}
```

- **Intrinsics** turn a pixel into a ray: `azimuth = −atan((u − cx) / fx)`
  before mounting. A data sheet's field of view is a fine first guess
  (`fx = (width / 2) / tan(hfov / 2)`); a checkerboard calibration replaces it.
- **Mount** places that ray in the robot's frame (REP-103 signs: positive
  yaw turns left, positive pitch tilts **down** — the example is tilted 10°
  down; `protocol/README.md` §5.2 has the maths). Until the camera is on the
  robot, it is zero and bearings are relative to the camera's own axis.
- The values are **measured, and the file says how** — Raneen's mic geometry
  was inferred once from speech near a wall and came out mirrored. A tool that
  checks the file against the real camera (step 6) is part of the plan.

---

## 5. What "hardware independent" buys, concretely

| Swap | What changes | What does not |
| --- | --- | --- |
| Pi camera → USB webcam | the shell's capture, `camera.json` | the core, every consumer |
| Pi → Mac | the shell | the core binary's source, the wire |
| CPU → accelerator → laptop GPU | `--backend` | events, consumers |
| Real camera → test video | the shell (a file player) | everything else — which is how CI tests it |
| One camera → two | a second core process, a second `camera.json` | consumers, which already key on `camera` |

---

## 6. Build order

Each step ends with something that runs, the way Raneen's direction work did.

0. **Pick and measure the hardware.** *Done 2026-11-29* — a Camera Module v1
   (OV5647) on pi-bot for now, a Camera Module 3 later; capture costs ~12% of
   one core next to Raneen, leaving about three cores. See
   [HARDWARE.md](HARDWARE.md) and `cameras/pi-bot-ov5647.json`.
1. **Protocol, fixtures, harness.** *Done 2026-11-29* — `protocol/README.md`;
   synthetic scenes with exact truth (`scene.py`) and the reference bearing
   maths (`bearing.py`); `conform.py`, which plays the shell and checks any
   core; a Python stand-in core (`doubles/fake-core.py`) that passes all 9
   cases, so the harness is proven against something other than itself.
   Recorded clips come with the Pi shell (step 5).
2. **Core skeleton.** *Done 2026-11-29* — `crates/basar-core`: ingest,
   frame bus, event bus (stdout + ZeroMQ), `ready` / `health` / `bye`, every
   broken-stream error. Passes the suite's contract cases; 15 unit tests.
   `tools/play-scene.py` and `tools/basar-watch.py` to run and watch it.
   [HOW-IT-WORKS.md](HOW-IT-WORKS.md) walks through it with diagrams.
3. **Motion analyser.** *Done 2026-11-30* — `motion.rs`: frame differencing
   on an 8-pixel grid, per colour channel → `motion` with a bearing;
   `frames_analysed` and `latency_ms` in `health`. The Rust core passes all
   10 suite cases (worst bearing 1.2° off, ~2 ms capture → event).
4. **Detector + tracker.** A person detector behind the backend trait;
   `appeared` / `moved` / `disappeared`. The backend is chosen by measuring
   two on the Pi here.
5. **Pi shell.** libcamera/V4L2 → RGB → socket, systemd unit, beside Raneen
   on pi-bot.
6. **Measure on hardware.** Stand at marked bearings and distances; error per
   position; check `camera.json` against it.

---

## 7. Open questions

- **Which camera, and which Pi?** Decided for now (step 0): pi-bot, beside
  Raneen, with a Camera Module v1 until a Camera Module 3 arrives. Revisit
  if step 4's detector does not fit in the CPU that is left.
- **Raneen's azimuth runs the other way.** Raneen's ring frame has azimuth
  increasing *clockwise* seen from above (tap test, 2026-11-29). AD-9 picks
  the robotics convention, *counter-clockwise* (x forward, y left, z up).
  When both are mounted, Raneen's `forward_deg` plus a handedness flip maps
  one to the other — that mapping belongs in Raneen's geometry file, not in a
  consumer.
- **One clock across cores.** `CLOCK_MONOTONIC` lines up Basar and Raneen on
  the same host. Raneen today times events in seconds of audio since start,
  so fusion needs Raneen to carry a capture time too. Across hosts, a shared
  clock (chrony/PTP) is a later problem.
- **Where shared conventions live** — the event envelope, the robot frame,
  timestamps — once there are two cores and a robot repo. For now: here, and
  Raneen adopts them.
- **Faces and identity** follow Raneen's speaker-ID lessons when they come:
  their own analyser and cursor, `unknown` rather than a new person, and only
  a settled answer may teach a profile.
