# Decisions

Why Basar has the shape it has. **Amend in place; never delete rationale**,
including for code that no longer exists — that history is why the current
shape is the shape. Each entry: the decision, why, what was rejected.

All entries are **proposed** (2026-11-29) until the step that tests them lands.
AD-11 (2026-11-30) moved Basar onto dora-rs; AD-1, AD-4 and AD-8 carry dated
amendments saying what that changed, below their original text.

---

### AD-1 — The core never opens a camera; the shell owns the device

The core reads frames from a socket. Enumeration, hot-plug, format
negotiation, exposure, rotation and pixel conversion belong to a per-platform
shell.

**Why.** It is Raneen's AD-16, and it paid for itself there: platform APIs
(libcamera, AVFoundation) already solve the device problems, and a portable
wrapper reimplements their workarounds badly on every platform at once. It
also makes the core testable with a file and no camera.

**Rejected.** OpenCV `VideoCapture`, `nokhwa` or GStreamer inside the core:
each is a device layer, and each would pull the platform back into the one
place that is supposed to be free of it.

**Amended 2026-11-30 (AD-11).** There is no single core process any more, and
no frame socket. The rule survives in dora terms: the **camera node** is the
only node that opens a device, and every other node takes frames from its
`frame` output. "Testable without a camera" now means a scene node in place
of the camera node.

### AD-2 — The core publishes facts, not pixels, and never decides

Events say what is there (`appeared`, `moved`, `disappeared`, `motion`).
Pixels leave the core only as an explicit `snapshot`, on the ZeroMQ `frame`
topic. What to do about a fact is the consumer's call.

**Why.** Facts are small, comparable across sensors, and the same whoever
listens. A video stream on the bus would make every consumer a vision system
and every link a bandwidth problem. Policy in the core ("turn towards
people") would make the robot's behaviour un-swappable.

**Rejected.** Publishing every frame's detections: a consumer then has to
rebuild tracking itself, and each one would do it differently.

**Amended 2026-11-30.** One node may send pixels off the dataflow: the web
watcher (`nodes/webwatch.py`), a debugging view that shows the live frame
with detections drawn on it and recent events with their frames. It binds to
localhost unless told otherwise, has no login, is only in the demo dataflow,
and encodes nothing until a browser connects. The robot's own dataflow does
not include it (AD-10). Facts on ZeroMQ are unchanged: no pixels there.

**Amended again 2026-11-30, by the user's choice.** On pi-bot the web watcher
*is* part of the service (`dataflows/pi-bot.yml`), listening on every
interface at :8095 with no login: being able to see what the robot sees, any
time, was judged worth it on the home network. What stays true: pixels go
only to that page, never onto ZeroMQ; live JPEGs are encoded only while a
browser watches; and removing the `webwatch` node from the dataflow turns it
off. A login, or binding to a VPN interface, is the first thing to add if
the robot leaves the home network.

### AD-3 — One pixel format, fixed by the contract: RGB24

Frames are packed RGB24, top row first, at a resolution declared at startup
and checked on every frame. Conversion from the camera's native format (YUV,
MJPEG) is the shell's job.

**Why.** Raneen fixed PCM16 · 16 kHz · mono for the same reason: a mismatch
must be a startup error, because the alternative is vision that *almost*
works — a BGR/RGB swap degrades a detector without breaking it. Models want
RGB; converting once, in the shell, keeps the core to one code path.

**Rejected.** Negotiating formats (YUV420, NV12, MJPEG) — more code paths in
the core, each one a way to be subtly wrong. Revisit with shared memory if a
measured copy cost says so.

### AD-4 — The newest frame wins: vision drops, it never queues

The shell drops a frame rather than block on the core. Each analyser has its
own FrameBus cursor and skips to the newest frame when it falls behind. Drops
are counted and reported in `health`.

**Why.** This is where vision is the opposite of hearing. Raneen must never
drop a sample — a lost word is lost. A robot that queues frames behind a slow
detector reacts to where things *were*; lag is worse than a skipped frame.
Per-analyser cursors (Raneen's AudioBus idea) let a cheap motion analyser run
on every frame while the detector runs on a few.

**Rejected.** A queue in front of the detector: latency grows without bound.
One shared rate for all analysers: the cheapest one waits for the dearest.

**Amended 2026-11-30 (AD-11).** The mechanism is now dora's: every input fed
by a `frame` output is declared `queue_size: 1` with dora's default
`drop_oldest` policy, which keeps the newest frame for a busy reader and
never blocks the sender. That replaces the shell's one-frame mailbox and the
core's FrameBus cursors. Measured on pi-bot (2026-11-30): a reader taking
0.5 s per frame skipped 304 of 360 frames while motion took every one, and
the camera node's send stayed at a median of 2 ms. `backpressure` on a frame
input is forbidden; `protocol/tests/test_dataflows.py` enforces both.

### AD-5 — Time is when the sensor captured the frame, stamped by the shell

Every frame carries `captured_ns` (`CLOCK_MONOTONIC`), and every event carries
the capture time of the frame it is about.

**Why.** Arrival time includes queueing, copying and inference — all variable.
Fusing "a person at 40°" with "a voice from 38°" needs both to say *when*, in
the same clock, about the world rather than about the computer. Raneen pairs
its two audio streams by frame count; a camera has no fixed rate to count, so
time must be explicit.

**Rejected.** Frame counting (rates vary, drops happen); stamping in the core
(too late, by an unknown amount).

### AD-6 — The camera is described as data

A `camera.json` — resolution, intrinsics, distortion, and where it is mounted
on the robot — is handed to the core by the shell. The core turns pixels into
bearings with it.

**Why.** Raneen's mic geometry: the same core serves any array, and the
hardware's truth lives in one reviewable file. The file records how its
values were measured, because Raneen's was once inferred wrongly (mirrored)
and only a direct test found it.

**Rejected.** Constants in code per camera model; computing bearings in a
consumer (every consumer would need the calibration, and would drift).

### AD-7 — Tracks, not detections; a track is real only once settled

The core publishes a track when it has been seen in enough frames, keeps a
stable id while it lives, rate-limits `moved`, and publishes `disappeared`
after a timeout.

**Why.** Single-frame detections flicker. Raneen learned the same about
speakers: a running guess may not create anything — only a settled answer
may. Here, a one-frame false positive must not become a person the robot
turns to.

**Rejected.** Per-frame detection events (noisy, and pushes tracking onto
every consumer).

### AD-8 — One key on both wires: `type`

stdout and ZeroMQ carry identical JSON objects, keyed by `type`, with one
envelope (`core`, `camera`, `captured_ns`, `ts`).

**Why.** Raneen keys stdout by `event` and ZeroMQ by `type`, and copying the
wrong one has produced lines a host could not classify. A new repo should not
inherit that.

**Amended 2026-11-30 (AD-11).** The two wires are now the dataflow (each
analyser's `event` output, one JSON object per message) and ZeroMQ (the
bridge node republishes that JSON byte for byte). Still one key, one
envelope; the envelope gains `node`, the dora node that published it.

### AD-9 — Bearings are in the robot's frame, counter-clockwise positive

x forward, y left, z up (ROS REP-103); azimuth in degrees counter-clockwise
from forward, seen from above; elevation positive up. Until the camera is
mounted, "forward" is the camera's optical axis.

**Why.** Facts from different sensors are only comparable in one frame, and
this is the convention robotics software already uses. Raneen's ring frame
runs clockwise; that is mapped once, in Raneen's geometry file, when both are
on the robot — not in every consumer.

### AD-10 — The camera is on only while something needs it, and looks on

The shell owns a visible indicator while capturing. Frames never leave the
host unless a consumer asked (`snapshot`, or a remote backend the user
configured). Recording is a consumer that is off by default.

**Why.** Raneen's AD-23 for the microphone, and a camera is more sensitive
than a mic. Trust in a robot that watches a room depends on it being obvious
when it does.

### AD-12 — The Pi's camera node runs the Pi's capture tool, in Rust

`basar-camera-libcamera` starts `libcamera-vid` (or `rpicam-vid`) asking for
raw I420 on stdout, converts each frame to RGB24 and sends it on `frame`. It
never links libcamera, and nothing is installed on the Pi for it.

**Why.** The Pi's camera stack — sensor tuning, exposure, white balance —
belongs to the Pi, and its own tool already drives it well (AD-1's reasoning:
platform APIs solve device problems; wrappers reimplement them badly).
Rust, because the camera node runs whenever Basar runs: 29 MB and 30% of a
core on pi-bot, against 80–130 MB for any Python node (AD-11).

**Time.** `captured_ns` is stamped when a frame's last byte is read, later
than the exposure by the ISP and the pipe (about a frame). Consistent, so
bearings and ordering are right; matching the sensor's own timestamps
(`--save-pts`) is a step 6 measurement.

**Proved the same day:** swapping the Camera Module v1 for an IMX708 wide
module changed a camera file and two capture flags in the dataflow
(`--autofocus-mode continuous --rotation 180`, passed through `--extra`) —
no code.

**Measured on pi-bot (2026-11-30)**, beside Raneen, 640×480 at 15 fps: camera
node 30%, `libcamera-vid` 16%, dora 15%, motion 8.5%, bridge 1% of one core —
about 70% of one of four, and 132 MB. Raneen 65%, as before. Motion runs on
every frame, ~26 ms from read to event.

**Rejected.** picamera2 in a Python node — not installed on pi-bot, and a
Python node's memory, always. Linking libcamera from Rust — its C++ API is
the device layer AD-1 keeps out. MJPEG from the tool — a decode per frame
costs more than the YUV conversion, and loses quality.

### AD-11 — Basar is a dora-rs dataflow, not a hand-built core

Every part of Basar is a dora node — one camera node, analyser nodes, a
ZeroMQ bridge — wired by a YAML dataflow (`dataflows/*.yml`). dora moves the
messages: frames by shared memory without copying, events as Arrow strings.
Basar's own code is the nodes, the contract (`protocol/README.md`), and the
conformance suite.

**Why.** The next steps — faces, then face fingerprints, objects, a small
VLM — are a graph with dependencies, some models in Python, some too heavy
for the Pi. We were about to build a declared graph, process isolation,
restarts and multi-machine placement ourselves; dora (Apache-2.0, v1.1.0)
already has all four. Measured before deciding, on pi-bot beside Raneen
(2026-11-30):

| | |
| --- | --- |
| dora's daemon, 15 fps of 640×480 frames | 6% of one core, 41 MB |
| Raneen | 64.3% → 64.6% (unaffected) |
| camera send | median 2 ms, worst 14 ms after a 68 ms first frame |
| a Rust node | 19 MB resident, 20 MB binary |
| a Python node | 80–130 MB resident (numpy, pyarrow) |
| a node crashing | restarted by policy; the others carried on |

**What it replaced** (step 2's code, which is why we knew what to test dora
for): the BSR1 frame socket and its 32-byte header, the shell's mailbox, the
FrameBus, the ingest thread, the EventBus and its sink threads, `serve`, and
stdin commands (`ping`, `quit`, `snapshot`). What stayed: `camera.json` and
bearings, the motion analyser, synthetic scenes with exact truth, the
conformance idea, and `basar-watch`.

**Consequences.**
- **Rust for always-on nodes, Python only where a model needs it.** A Python
  node costs 80–130 MB on a 2 GB Pi; four or five is the budget there, and
  heavier models go to the laptop's GPU as dora nodes on another machine.
- **"No async runtime" now means in our code.** dora's node API uses tokio
  inside; Basar's nodes are plain loops.
- **Raneen is not on dora.** The bridge publishes Basar's events on ZeroMQ,
  the way Raneen publishes its own, so the robot core hears both the same
  way. Raneen can move onto dora later; nothing here depends on it.
- **dora is young** (1.0 in September 2026): the version is pinned
  (`dora-node-api = "=1.1.0"`, `dora-rs==1.1.0`, CLI v1.1.0).

**Rejected.**
- **ROS 2** — does the same plumbing, but is heavy for a 2 GB Pi 4 already
  running Raneen, and its face packages are not maintained for current
  releases.
- **Building the graph ourselves** (the "AD-11" first drafted on 2026-11-30:
  stages in one process, drop-oldest channels between them) — the same
  ideas, years behind dora, and in-process: one model crashing would take
  every analyser with it.
- **Frigate or Viam** — they solve faces and objects, but as a security
  product and as a platform with a cloud; neither is a part a robot is built
  from.

