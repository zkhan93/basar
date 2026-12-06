# Basar — Architecture

**Status:** proposed 2026-11-29; steps 0–3 of the build order (§6) are built,
since 2026-11-30 Basar is a dora-rs dataflow (AD-11), and since 2026-12-03
it runs over two machines — the camera on pi-bot, everything else on a
server (AD-15). What comes next is [PLAN.md](PLAN.md); what happened is
[BUILD-LOG.md](BUILD-LOG.md). This is the
baseline the code is held to; argue with it here before arguing with it in
code.

**Basar (بصر) is sight. Frames in, facts out.** A robot's vision: it looks,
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
dataflows/*.yml — which nodes run, and what feeds what          (dora-rs, AD-11)

CAMERA NODE — owns the device and the platform              ── on pi-bot
  Pi        basar-camera-libcamera: libcamera-vid MJPEG, passed through (AD-12, AD-15)
            (or I420 → RGB24 when everything runs on one machine)
  test      nodes/scene.py: a synthetic scene with exact truth

        │ frame: JPEG + {encoding, width, height, seq, captured_ns}, over the LAN
        ▼                                                     ── on the server
DECODER NODE — basar-decode: JPEG → RGB24, once, for every analyser (AD-15)

        │ frame: RGB24 + {encoding, width, height, seq, captured_ns}
        │ every reader declares queue_size: 1 — the newest frame wins (AD-4)
        ▼
ANALYSER NODES — own turning pixels into facts, one node each
  basar-motion (Rust)            what changed, and in which direction
  basar-faces (Rust + ONNX)      faces followed over time, fingerprinted (AD-13)
  basar-objects (Rust + ONNX)    80 COCO objects followed over time (AD-13)
  basar-attention (Rust)         motion joined with tracks: what moved, unnamed (AD-14)
  basar-hands (Rust + ONNX)      hands followed, 21 points each frame (PLAN.md phase B)
  basar-people (Rust)            who a face is, from people/ registered (AD-16)
  basar-gestures (Rust)          registered hand gestures, behind a wake pose, from
                                 registered people's right hands (PLAN.md phase C)
  descriptions                    (later)
  camera.json: what the pixels mean in the world (AD-6)

        │ event: one JSON object per message, one envelope (AD-8)
        ▼
BRIDGE NODE — basar-zmq-bridge
        │ the same JSON, byte for byte, topic basar.event: bound on :5560, and
        │ connected to the house broker on the NAS (:5570 in, :5571 out)
        ▼
CONSUMERS — own what the facts are for
  the robot's brain · fusion with Raneen · a display · basar-watch

VIEWER NODE — nodes/webwatch.py (+ webapi.py), the web app
  frame + events → a page on :8095 (web/, Vue): the live frame with boxes,
  recent events with the frame each was about, node health; and gestures
  and people registered, listed, removed (AD-2, amended)
```

Three rules explain everything below. They are Raneen's, applied to light:

1. **Only the camera node opens a camera** (AD-1). Everything else takes
   frames from its `frame` output.
2. **Basar reports facts, never pixels by default, and never decides what to
   do about them** (AD-2). "Person at 40°, track 7, appeared" is a fact;
   turning towards them is the robot's business.
3. **What the hardware is, is data** (AD-6). Where the camera points and how
   wide it sees lives in a file each node is handed, not in code.

---

## 2. The parts

### dora — moves the messages

[dora-rs](https://github.com/dora-rs/dora) starts each node as its own
process from a YAML dataflow, and carries outputs to inputs: large ones (a
frame) through shared memory without copying, everything as Arrow. Basar
uses four of its features on purpose (AD-11):

| dora feature | What Basar uses it for |
| --- | --- |
| `queue_size: 1` on an input | the newest frame wins; a slow analyser skips, never queues (AD-4) |
| a declared graph | dependencies between analysers (faces → fingerprints) are edges in YAML, not calls in code |
| a process per node, `restart_policy` | a crashing model takes only its own node down, and comes back |
| nodes on other machines | heavy models on the laptop's GPU, the camera on the Pi |

### Camera node — owns the camera

Device enumeration, format negotiation, exposure and white balance, rotation
and flip, conversion to the contract's pixel format, and the **capture
timestamp**. One per platform: `basar-camera-libcamera` on the Pi (AD-12),
and `nodes/scene.py`, which films synthetic scenes for tests and demos.

The camera node is also where the *privacy* indicator lives: a camera that is
on should look on (AD-10).

### Analyser nodes — own turning pixels into facts

One node per idea, each at its own rate: motion on every frame, a face
detector a few times a second, a description model now and then. Adding an
analyser adds a node and an edge, never a mode in an existing node.

| | |
| --- | --- |
| **`crates/basar`** | the Rust library — `camera` (pixel → bearing), `frame` (the contract's checks), `motion`, `event`, `health` — and one binary per Rust node. Only `node.rs` knows dora |
| **Python nodes** (`nodes/`) | where a model is only available in Python. They cost 80–130 MB each on the Pi, so they are few, and heavy ones run on the laptop |
| **Geometry** | pixel → bearing (azimuth, elevation) in the robot's frame, from `camera.json` (AD-6, AD-9) |
| **Tracker** | (step 4) turns per-frame detections into tracks with stable ids, and decides when a track is real (AD-7) |

### Bridge node — off the dataflow

`basar-zmq-bridge` republishes every event it is wired to on ZeroMQ, byte for
byte. Raneen, a future robot core and `tools/basar-watch.py` hear Basar there
without being dora nodes.

### Viewer node — the web app, for people

`nodes/webwatch.py` takes the camera's frames (newest only, like any
reader) and the analysers' events, and serves a page on localhost: the live
frame with every fresh detection boxed and labelled with its bearing, and a
history of recent events, each with a thumbnail of the frame it was about.
It is the one node that sends pixels anywhere. It binds to localhost by
default; on pi-bot it is part of the service and listens on the home network
with no login, by the user's choice (AD-2, amended). Live JPEGs are encoded
only while a browser watches.

Since 2026-12-05 it is also where people manage what Basar has registered.
The page is a Vue 3 single-page app in `web/`, built by Vite into
`web/dist/` (`tools/build-web.sh`, run by `tools/build-nodes.sh`; not in
git) — static files, so the node stays one plain Python process serving the
page, the MJPEG `/stream`, the `/events` feed and a JSON API
(`nodes/webapi.py`) from one port. Its pages: **Live**, **Gestures**
(registered, record, remove, try them live), **People** (registered, enrol,
remove, who is in view) and **Health**. Recording and enrolment are
`tools/registry.py`, the same code the CLI tools run: each is a generator of
progress steps, which a terminal prints and the node sends to the page. The
node feeds it events from its own dataflow inputs (a tap), not ZeroMQ; both
take the same lock files, so a terminal and a browser never record at once.
Nuxt was not used: no server rendering is needed for one user on a LAN, and
a static build keeps Node.js out of the running robot.

### Consumers — own what the facts are for

Everything downstream of an event. The robot's planner, a fusion process that
joins Basar's `person at 40°` with Raneen's `alexa from 38°`, a screen that
draws boxes, a recorder. Basar never knows which are listening.

---

## 3. The messages (summary — the contract is [`protocol/README.md`](../protocol/README.md))

### 3.1 Frames: camera node → analysers

The camera node's `frame` output: an Arrow `UInt8` array of `width × height
× 3` bytes of **RGB24, top row first** (AD-3), with metadata:

| Key | Meaning |
| --- | --- |
| `encoding` | `"rgb8"` — anything else is refused by an analyser (`"jpeg"` only between machines, read by the decoder) |
| `width`, `height` | must equal `camera.json`, or the analyser exits 1 |
| `seq` | frame number; a gap is a frame dropped — by the camera, or by dora for a busy reader |
| `captured_ns` | **when the sensor captured it**, wall-clock ns, NTP-synced across hosts (AD-5) |

Frame *rate* is not part of the contract at all: time comes from
`captured_ns`, never from counting frames or watching them arrive.

**Size, so nobody has to guess:** 640×480 RGB is 0.92 MB a frame — 13.8 MB/s
at 15 fps. dora hands it to every reader through shared memory without a
copy; on pi-bot the camera node's send took a median of 2 ms (AD-11).

**The camera never waits for an analyser** (AD-4): every frame input is
`queue_size: 1`, so dora keeps only the newest frame for a busy reader. A
camera that stalls because a detector is slow is how a robot ends up
reacting to the past.

### 3.2 Facts: analysers → everyone

Each analyser's `event` output: one JSON object per message. The bridge puts
the **same objects** on ZeroMQ — one key, `type`, on both (AD-8; Raneen uses
`event` on one wire and `type` on the other, and it has cost a bug).

Every event carries the envelope:

```json
{"type": "…", "core": "basar", "node": "motion", "camera": "pi-bot-front",
 "captured_ns": 123456789000, "ts": 1795850000.123}
```

`captured_ns` (on events about a frame) is the capture time of the frame the
fact is about — not when it was computed (AD-5). `ts` is wall-clock seconds,
for humans and logs.

| Event | When | Carries |
| --- | --- | --- |
| `ready` | once, when a node has read its configuration | `protocol: 2`, resolution |
| `motion` | something changed, nothing recognised yet | `box`, `azimuth`, `elevation`, `amount` |
| `health` | every 2 s, per node | frames received, frames skipped, latency capture → event |
| `error`, `bye` | as in Raneen | |
| `face`, `object` | (step 4) something recognised | `box`, `azimuth`, `elevation`, `confidence`, `track` once settled (AD-7) |

Bearings are degrees in the robot's frame (AD-9), so a consumer can compare a
Basar bearing with a Raneen bearing without knowing where either sensor sits.

---

## 4. The camera, as data (AD-6)

Every node that needs to know the camera is handed a file (`--camera`), just
as Raneen's shell hands its core the mic-array geometry:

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
| Pi camera → USB webcam | the camera node, `camera.json` | every analyser, every consumer |
| Pi → Mac | the camera node | the analysers' source, the messages |
| CPU → accelerator → laptop GPU | which node runs, and where (`deploy` in the dataflow) | events, consumers |
| Real camera → test scene | the camera node (`nodes/scene.py`) | everything else — which is how CI tests it |
| One camera → two | a second camera node and its analysers, a second `camera.json` | consumers, which already key on `camera` |

---

## 6. Build order

Each step ends with something that runs, the way Raneen's direction work did.

0. **Pick and measure the hardware.** *Done 2026-11-29* — a Camera Module v1
   (OV5647) on pi-bot for now, a Camera Module 3 later; capture costs ~12% of
   one core next to Raneen, leaving about three cores. See
   [HARDWARE.md](HARDWARE.md) and `cameras/pi-bot-ov5647.json`.
1. **Protocol, fixtures, harness.** *Done 2026-11-29* — the contract;
   synthetic scenes with exact truth (`scene.py`) and the reference bearing
   maths (`bearing.py`); a harness that checks any core; a Python stand-in so
   the harness is proven against something other than itself.
2. **Core skeleton.** *Done 2026-11-29* — a hand-built Rust core: frame
   socket, frame bus, event bus, `ready` / `health` / `bye`. **Replaced on
   2026-11-30 by dora** (AD-11); it is why we knew what to test dora for.
3. **Motion analyser.** *Done 2026-11-30* — frame differencing on an 8-pixel
   grid, per colour channel → `motion` with a bearing.
3½. **Onto dora.** *Done 2026-11-30* — protocol version 2; `basar-motion`
   and `basar-zmq-bridge` as Rust nodes, `nodes/scene.py` as the camera, the
   Python double as a node; the harness runs each case as a dataflow. Both
   analysers pass all 12 cases (worst bearing 1.2° off, ~7 ms capture →
   event), including `newest-wins`, which proves dora keeps only the newest
   frame for a slow analyser.
4. **Faces and objects.** *Done 2026-12-01* (AD-13) — `basar-faces` (YuNet
   → tracker → SFace fingerprints) and `basar-objects` (NanoDet-Plus, 80
   COCO labels → tracker), Rust on ONNX Runtime, gated by motion and capped
   at 3 and 1 looks a second; `appeared` / `moved` / `disappeared` /
   `fingerprint` events; the web view draws every live track. Both pass the
   contract cases; accuracy is checked live until there are fixture photos.
   Then (AD-14): tracks report `moved` only on real movement, with velocity;
   motion comes in separate regions; `basar-attention` publishes
   `unexplained_motion` — what moved that nothing known explains, with the
   edge of the view it touches. Still to come: crops of new faces, and
   Mirage-style descriptions on demand (on the laptop if the Pi is too
   slow).
5. **Pi camera node.** *Done 2026-11-30* — `basar-camera-libcamera` (AD-12):
   `libcamera-vid` I420 → RGB24 → `frame`, cross-built for the Pi
   (`tools/build-nodes.sh --pi`), installed by `tools/deploy-pi.sh` as
   `basar.service` beside Raneen (`dataflows/pi-bot.yml`). 16 fps, motion on
   every frame, ~70% of one core and 132 MB; Raneen unaffected.
   The web watcher is part of the service: http://192.168.1.104:8095.
5½. **Eyes on the Pi, brain on the server.** *Done 2026-12-03* (AD-15) —
   one dataflow over two machines (`dataflows/robot.yml`): the camera on
   pi-bot sends JPEG; `basar-decode` and every analyser run on the laptop.
   pi-bot went from 15% to 67% idle. What follows is in [PLAN.md](PLAN.md):
   hands, then gestures (a wake pose, then a command).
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
- **One clock across cores.** Since AD-15, `captured_ns` is the wall clock
  (NTP on both hosts), which lines up machines as well as processes — to
  the milliseconds timesyncd keeps; chrony if that stops being enough. Raneen today times events in seconds of audio since start,
  so fusion needs Raneen to carry a capture time too. Across hosts, a shared
  clock (chrony/PTP) is a later problem.
- **Where shared conventions live** — the event envelope, the robot frame,
  timestamps — once there are two cores and a robot repo. For now: here, and
  Raneen adopts them.
- **Faces and identity** follow Raneen's speaker-ID lessons when they come:
  their own node, `unknown` rather than a new person, and only a settled
  answer may teach a profile. Remembering who someone *is* belongs to the
  robot core; Basar publishes the face, its bearing, a fingerprint and a
  crop.
- **Motion while the robot moves.** Once Basar is on a body that turns and
  drives, every pixel changes when it does. The motion node needs a "the
  body is moving" input to stay quiet then, and later to subtract the
  body's own motion (AD-14).
- **One watcher for hearing and sight** (decided 2026-11-30: wait). A solid
  watcher showing Raneen and Basar together — what was heard, from where,
  beside what was seen — is wanted, and will be built once Raneen is a dora
  dataflow too, so it can subscribe to both directly instead of through two
  bridges. Until then: Basar's web watcher, and Raneen's `zmq-watch`.
- **Raneen on dora.** Raneen is not a dora dataflow; the bridge meets it on
  ZeroMQ. Moving Raneen onto dora would put hearing and sight in one graph,
  which fusion would like. Not needed yet, and not Basar's decision.
