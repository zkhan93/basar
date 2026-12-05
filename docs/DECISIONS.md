# Decisions

Why Basar has the shape it has. **Amend in place; never delete rationale**,
including for code that no longer exists — that history is why the current
shape is the shape. Each entry: the decision, why, what was rejected.

All entries are **proposed** (2026-11-29) until the step that tests them lands.
AD-11 (2026-11-30) moved Basar onto dora-rs; AD-12 to AD-14 are the Pi
camera node, the faces and objects nodes, and motion joined with tracks; AD-1, AD-4 and AD-8 carry dated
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

**Amended 2026-12-05, by the user's choice (AD-16).** Basar now names
people: the people it has registered, by a node of its own
(`basar-people`), and the gestures node listens only to their hands when
told to (`--people registered`). Behaviour — what to *do* about a person or
a gesture — stays the consumer's; the faces node still only fingerprints.

**Amended 2026-12-05 again: the web view manages, too.** The web watcher
became the web app (`web/`, served by the same node): besides watching, it
registers, lists and removes gestures and people, as `tools/gestures.py` and
`tools/people.py` do. Still no login on the home network, so anyone there
can now change what is registered, not only look — judged acceptable for the
same reason as the view, and the same remedy applies if the robot leaves
home. Two guards cost nothing: the API takes changes only as JSON (a page
elsewhere cannot post a form to it without a CORS preflight, which it never
answers), and names are checked before any file is touched. Still true:
pixels only to that page; fingerprints never leave `people/` (the page sees
names and counts); the CLI does everything the page does.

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

**Amended 2026-12-03 (AD-15).** `captured_ns` is now `CLOCK_REALTIME` —
nanoseconds since the Unix epoch — not `CLOCK_MONOTONIC`. The camera is on
the Pi and the analysers on a server, and a monotonic stamp means nothing on
another host: latency in `health` would be the difference between two
machines' boot times. The wall clock on both hosts is kept by NTP
(systemd-timesyncd today; chrony if milliseconds start to matter), which is
also what fusing sight with hearing across hosts needs (ARCHITECTURE §7).
The cost: the wall clock can be stepped (at boot, before NTP syncs), so a
consumer must not assume `captured_ns` never goes backwards. Nothing in
Basar does: trackers, gates and attention time themselves on their own
host's monotonic clock, and only the latency in `health` is computed from
`captured_ns` (a step skews one report, no more). Still stamped once, by
the camera node, and still the only clock events carry.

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

### AD-15 — Eyes on the Pi, brains on a server: one dataflow, two machines

pi-bot runs only the camera node. Every analyser, the bridge and the web
view run on a server on the LAN — the laptop for now — in the same dora
dataflow, each node pinned to a machine with `deploy: {machine: …}`. The
camera sends JPEG across the network; `basar-decode`, on the server, turns
it back into the contract's RGB24, so analysers do not change.

**Why.** With Raneen, motion, faces, objects and the web view, pi-bot sat at
a load of ~5.5 on four cores (2026-12-03), and every model planned next —
hands, gestures, descriptions — is heavier. A Pi 5 would buy months; models
will keep growing. Raneen already sends its heaviest model (Whisper) to the
laptop; this is the same split made a rule: **the Pi is the robot's senses,
the server is its brain.** dora was chosen partly for this (AD-11:
"heavier models go to the laptop's GPU as dora nodes on another machine"),
so it is one dataflow, not two joined by a bridge: the YAML still says what
feeds what, and dora moves frames between daemons over zenoh.

**JPEG, not raw, not H.264.** Raw 640×360 RGB24 at 15 fps is 83 Mbit/s,
too much for Wi-Fi. rpicam-vid encodes MJPEG itself; the camera node passes
each JPEG through without touching a pixel, ~30–50 KB a frame. H.264 would
be smaller still, but its frames depend on each other: dropping one — which
AD-4 does on purpose — breaks the picture until the next keyframe. A JPEG
stands alone. The contract's analysers still see only `rgb8` (AD-3): `jpeg`
is a frame encoding for the hop between machines, decoded once.

**Accepted cost, by the user's choice (2026-12-03): when the server is off,
the robot is blind** (and deaf, once Raneen follows). Keeping a fallback
analyser on the Pi was offered and declined: the models that matter cannot
run there anyway.

**Rejected.**
- **Two dataflows joined by ZeroMQ** (camera on the Pi publishing frames,
  analysers subscribing): it puts pixels on the facts wire (AD-2) and
  rebuilds what dora's daemons already do, with queueing and drops by hand.
- **A Pi 5** — more of the same ceiling.
- **Keeping cheap analysers (motion) on the Pi** — it saves a few percent
  and splits every dataflow decision across two places.
- **H.264** — see above.

### AD-16 — Basar registers people, and names faces; gestures listen to the registered

*2026-12-05, the user's choice.* People are registered in Basar —
`people/<name>.json`, a few face fingerprints each, written by
`tools/people.py enrol` and removed by `remove`, not in git — and a node of
its own, `basar-people`, names the faces node's tracks from them
(`identified`: a name, or `null` for someone not registered). The gestures
node links each hand to the nearest face within arm's reach and, with
`--people registered`, arms only for a registered person's hand; its events
say who (`person`).

**Why.** "I don't want my kid to just swipe and it's gone": whose hand it
was has to decide whether a gesture counts at all, and deciding that in
each consumer would leave the armed chirp, the 4 s window and every new
consumer open to anyone. The user also wants people managed in one place,
so more can be built on names later; consumers that want their own idea
of people still get the fingerprints, unchanged.

**Rejected.** Fingerprints out, naming downstream (AD-2 as it stood):
Raneen's rule, and still the right one for *behaviour* — but a name is a
fact about a face, as a label is about an object, and the user wanted
Basar to own it. Naming inside the faces node: it would make the faces
node's output depend on a folder of policy, and a consumer that names
people itself would have no faces node without it. Telling a child's hand
by its size: hand size in pixels depends on distance more than on age.

**Costs.** A turned head is fingerprinted worse — enrol from where the
camera will see you. A child's hand nearer your face than theirs is
linked to you. No face in view means no gesture counts: the safe way to
fail. Faces are fingerprinted once a second on the server
(`--fingerprint-every 1`), not every 5 s, so a face is named quickly.

### AD-14 — Motion belongs to what moved; only unexplained motion is news

Three changes, made together (2026-12-01):

1. **Tracks carry their own motion.** `moved` is sent only when a face or an
   object really moved (2° or more since it was last reported), with
   `velocity_dps`. The 2-second heartbeat is gone: it made `moved` mean
   "still here" too.
2. **The motion node reports separate regions.** Changed samples are grouped
   by touching (after growing each by one cell), so two things moving are
   two regions, not one box between them; the old union stays as the
   top-level box.
3. **A new `attention` node** joins motion regions with the live tracks of
   the faces and objects nodes. A region overlapping a track (20% of the
   smaller box) is that track moving. A region overlapping nothing known is
   published as `unexplained_motion`, at most once a second per place, with
   the edge of the view it touches.

**Why.** Raw motion says pixels changed, not what moved — the user's
observation, and right: "person 1 is moving left at 12°/s" is a fact a robot
can use; "pixels changed at 20° left" mostly is not, once tracks exist. The
one exception is motion nobody can name — at the edge of the view, too small
or too quick to recognise — which is exactly what a robot body should turn
towards. So the robot listens to tracks and unexplained motion; raw motion
stays as the cheap trigger that tells the model nodes when to look, and in
the web view.

**Why a separate node.** Motion already feeds faces and objects (it gates
them). Joining inside the motion node would need faces and objects to feed
motion back — a loop in the dataflow. A third node keeps the graph one way,
and the join is pure logic, tested without a dataflow.

**Known gap.** A new arrival is unexplained until the objects node has
looked at it (up to ~2 s at one look every 2 s), so it is reported first as
unexplained motion and then as `appeared`. That is true, and useful: the
robot hears of it sooner.

**Planned with the body.** When the robot turns or drives, every pixel
changes. The motion node will need a "the body is moving" input to stay
quiet then, and later to subtract the body's own motion.

**Rejected.** Dropping raw motion (the gate needs it, and it is cheap).
Publishing every motion region with a guessed label (most are explained;
the robot would drown). Joining motion to tracks in the robot core (every
consumer would redo it, differently — AD-2's reasoning).

### AD-13 — Faces and objects: two Rust nodes on ONNX Runtime, gated by motion

`basar-faces` runs YuNet (detection + 5 landmarks), a tracker, and SFace
(fingerprints, when a face appears and every 5 s). `basar-objects` runs
NanoDet-Plus-m (80 COCO labels) and the same tracker. Both are Rust, load
ONNX Runtime at startup, look only around motion, and are capped — on
pi-bot faces at 2 looks a second on a half-size copy (`--detect-scale 0.5`,
fingerprints still from the full frame), objects at one look every 2 s — at
`nice 10`.

**Why two nodes.** No common detector finds faces — COCO has *person*, not
*face* — so faces and objects need different models. Fingerprinting stays
with face detection because it needs the frame and the landmarks the
detector just produced; a third process would add memory and a hand-off for
nothing (dora makes splitting it out a YAML change if it ever moves to the
laptop's GPU). A person and a face are not duplicates — someone seen from
behind has no face — and joining them is the robot core's job.

**Why these models** — measured on pi-bot beside Raneen and Basar
(2026-11-30), median per run, 1 / 2 threads:

| model | job | 1 thread | 2 threads |
| --- | --- | --- | --- |
| YuNet 640×384 | faces | 251 ms | 185 ms |
| YuNet 320×192 | faces, half size | 66 ms | 47 ms |
| SFace 112×112 | one fingerprint | 595 ms | 340 ms |
| NanoDet-Plus-m 320 | objects | 509 ms | 314 ms |
| YOLOX-nano 416 | objects | 716 ms | 467 ms |

NanoDet-Plus beats YOLOX-nano on speed; Ultralytics YOLO was not considered
(AGPL would bind Basar's code). YuNet, SFace and NanoDet are MIT/Apache-2.0.
Pre- and post-processing were checked in Python against a real pi-bot frame
before being written in Rust (two faces with landmarks, two people, two
monitors as "tv").

**Why load ONNX Runtime from the Python package.** `ort`'s prebuilt static
library needs GCC 13's C++ runtime (`_M_replace_cold`); the Pi has Debian
bookworm's GCC 12, so it does not link. The official `onnxruntime` wheel's
`libonnxruntime.so` is built for old systems and runs on the Pi; `ort`'s
`load-dynamic` loads it at startup (`--onnxruntime`), with the same speed as
Python (YuNet 208 ms vs 185 ms, noise). `tools/deploy-pi.sh` installs the
wheel into `~/basar/.venv`.

**Why gated and capped.** Uncapped, with someone moving, both models took
about a core each and Raneen rose from 66% to 78% of a core — contention on
the one thing that must not stutter. Motion gating makes a still room cheap;
`--max-fps`, `--detect-scale` and `nice` make a busy room safe. Measured on
pi-bot with someone moving at the desk (2026-12-01), % of one core:

| | uncapped | capped 3/s and 1/s | final: 2/s at half size, 0.5/s |
| --- | --- | --- | --- |
| faces | 62% | 58% | 34% |
| objects | 59% | 52% | 37% |
| all of Basar | ~2.6 cores | ~2.5 cores | ~1.9 cores |
| Raneen | 78% | 76% | 72% |

Half-size detection still finds a face at a desk (followed at 74–92%,
fingerprinted at 65 px); faces under ~20 px at full size are missed.

**Not yet.** Accuracy cases in the conformance suite need photographs with
known faces and objects and a licence to keep them; until then these nodes
pass the contract cases and are checked live. Faces at 640×360 through a
wide lens are small (40–50 px at a desk); if fingerprints prove unreliable,
a sharper second output from the camera node is the fix.

**Rejected.** One node for everything (two models at two rates; one crash
would blind both). Three nodes (see above). Python nodes (80–130 MB each,
always). YOLOX-nano (slower). Running detection on every frame (a Pi 4 core
is ~2–4 detections a second; it would never keep up, and Raneen would pay).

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

