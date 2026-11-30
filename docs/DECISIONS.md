# Decisions

Why Basar has the shape it has. **Amend in place; never delete rationale**,
including for code that no longer exists — that history is why the current
shape is the shape. Each entry: the decision, why, what was rejected.

All entries are **proposed** (2026-11-29) until the step that tests them lands.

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
