# Basar protocol — version 2

**This file is the contract.** Where it and an implementation disagree, the
implementation is wrong. Change this file and the harness (`conform.py`)
together; a protocol change with no conformance case is how drift starts.

Basar runs on [dora-rs](https://github.com/dora-rs/dora) (AD-11): every part
is a **node** in a declared dataflow, and dora moves the messages. This file
says what Basar's messages are; dora says how they travel.

```
camera node ── frame: RGB24 + metadata  (queue_size 1) ──▶ analyser nodes   §2
analyser    ── event: one JSON object per message      ──▶ bridge, others   §3
bridge      ── the same JSON, byte for byte (ZeroMQ)   ──▶ anyone           §4
```

The *why* behind each rule is in `docs/DECISIONS.md`; the AD numbers below
point there. Version 1 (a frame socket and a single core process) is in git
history, and AD-11 says what replaced what.

---

## 1. A dataflow

A dataflow is a YAML file (`dataflows/*.yml`) that lists the nodes and wires
their outputs to inputs. Three roles:

| Role | Nodes | Owns |
| --- | --- | --- |
| **camera** | exactly one per camera: `nodes/scene.py` (synthetic, for tests and demos); a Pi camera node from build step 5 | the device (AD-1) — no other node opens a camera |
| **analyser** | `basar-motion`; faces and objects from step 4 | turning frames, or other analysers' facts, into facts |
| **bridge** | `basar-zmq-bridge` | getting facts off the dataflow, to Raneen and to anyone else |
| **viewer** | `nodes/webwatch.py` | the web app for people (page from `web/`): the live frame with detections drawn on it, recent events with their frames, node health, and registering gestures and people (`nodes/webapi.py`; not part of the wire contract). Localhost by default; part of pi-bot's service on the home network, by choice — the one node that sends pixels off the dataflow (AD-2, AD-10) |

Every node that needs to know the camera takes `--camera <camera.json>`
(§5) and checks every frame against it.

```yaml
nodes:
  - id: camera
    path: ../.venv/bin/python
    args: ../nodes/scene.py --camera ../cameras/test.json --scene … --loop
    inputs: {tick: dora/timer/millis/66}
    outputs: [frame]
  - id: motion
    path: ../crates/basar/target/release/basar-motion
    args: --camera ../cameras/test.json
    inputs:
      frame: {source: camera/frame, queue_size: 1}
    outputs: [event]
  - id: bridge
    path: ../crates/basar/target/release/basar-zmq-bridge
    inputs: {motion: motion/event}
```

---

## 2. Frames — the camera node's `frame` output

**Data:** an Arrow `UInt8` array of exactly `width × height × 3` bytes:
packed **RGB24**, R, G, B per pixel, rows top to bottom, pixels left to
right, no row padding (AD-3).

**Metadata parameters** (dora's per-message key/values), all required:

| Key | Type | Meaning |
| --- | --- | --- |
| `encoding` | string | `"rgb8"`. Anything else is an error for an analyser (but see §2.3) |
| `width`, `height` | integer | must equal `camera.json`'s `resolution` |
| `seq` | integer | frame number, +1 per frame the camera delivered. A gap is a frame dropped — by the camera, or by dora because the reader was busy (§2.2) |
| `captured_ns` | integer | when the sensor captured the frame, `CLOCK_REALTIME` nanoseconds since the Unix epoch, stamped by the camera node (AD-5, amended for AD-15: the camera and its readers may be on different hosts, NTP-synced) |

A reader that gets a frame breaking any of these rules — wrong encoding,
wrong size, a length that is not `width × height × 3`, a missing key —
publishes an `error` event and **exits 1**. Never a resize, never a guess:
vision that *almost* works is the failure this prevents.

### 2.1 Time

`captured_ns` is the only clock. A node must not infer time from frame
counts or arrival, and must not assume a frame rate. Every event about a
frame carries that frame's `captured_ns` (§3.1). dora's own message
timestamps are for dora; they are not capture times.

### 2.2 The newest frame wins (AD-4)

**Every input fed by a `frame` output is declared `queue_size: 1`.** dora
then keeps only the newest frame for a busy reader and drops the rest
(`drop_oldest`, its default) — the camera is never held up by a slow
analyser, and a slow analyser never works on an old frame. The reader sees
the drop as a `seq` gap and counts it (`frames_skipped`, §3.2).

`queue_policy: backpressure` is forbidden on frame inputs: it would let a
slow reader block the camera. `protocol/tests/test_dataflows.py` checks every
dataflow in the repo for both rules.

### 2.3 Between machines: `jpeg` (AD-15)

When the camera and the analysers are on different machines, raw RGB24 is
too big for the network (83 Mbit/s at 640×360, 15 fps). The camera node may
then send `encoding: "jpeg"`: the data is one complete JPEG (baseline, SOI
to EOI) of `width × height`, with the same metadata as above. **Only a
decoder reads it**: `basar-decode` turns each frame into `rgb8` with the
same `seq` and `captured_ns`, and analysers read the decoder's output, so
the rule above — an analyser accepts only `rgb8` — stands. The decoder's
input is a frame input like any other: `queue_size: 1`. A JPEG that does not
decode, or decodes to the wrong size, is an `error` and exit 1, like any
broken frame.

---

## 3. Events — every analyser's `event` output

**Data:** a one-element Arrow `Utf8` array holding one JSON object: one
event per message. **Every input fed by an `event` output is declared with
`queue_size` of at least 100** (the dataflows use 1000): unlike a frame, a
fact dropped is a fact lost. `protocol/tests/test_dataflows.py` checks this. Keys not listed here may be added; consumers must ignore
keys they do not know.

### 3.1 Envelope

Every event has:

| Key | Meaning |
| --- | --- |
| `type` | the event's name (AD-8) |
| `core` | `"basar"` |
| `node` | the dora node id that published it (`"motion"`) |
| `camera` | `camera.json`'s `id` |
| `ts` | wall-clock seconds (float), when it was published — for humans and logs |

Events **about a frame** (`motion`, `appeared`, `moved`, `fingerprint`,
`hand_pose`) also
have `captured_ns`: the capture time of the frame the fact was computed from.

### 3.2 Events in version 2

| `type` | When | Keys |
| --- | --- | --- |
| `ready` | once, when the node has read its configuration | `protocol: 2`, `resolution: [w, h]` |
| `motion` | an analysed frame differs from the previous analysed one | `captured_ns`, `box`, `azimuth`, `elevation`, `amount` (of the union), `regions` |
| `appeared` | a track has been seen often enough to be real (AD-7) | `captured_ns`, `track`, `label`, `confidence`, `box`, `azimuth`, `elevation` |
| `moved` | a live track really moved: its bearing changed by 2° or more since it was last reported. Never a heartbeat — something still says nothing between `appeared` and `disappeared` | the keys of `appeared`, and `velocity_dps` |
| `unexplained_motion` | motion over nothing the faces or objects nodes are following (§3.4); once a second at most per place | `captured_ns`, `box`, `azimuth`, `elevation`, `amount`, `edge` |
| `disappeared` | a track has not been seen for its timeout | `track`, `label`, `box`, `azimuth`, `elevation` (where it was last), `seen_s` |
| `fingerprint` | the faces node embedded a face: when its track appears, then every 5 s (`--fingerprint-every`; 1 s in robot.yml) | `captured_ns`, `track`, `model`, `vector` (unit length), `face_px` |
| `hand_pose` | the hands node analysed a frame with a live hand in it: every such frame, for each hand that has `appeared` | `captured_ns`, `track`, `label: "hand"`, `side`, `side_score`, `confidence`, `box`, `azimuth`, `elevation`, `landmarks` |
| `people` | the people node read its folder (AD-16): at start, and whenever someone is enrolled or removed | `names` |
| `identified` | the people node matched a face track's fingerprint: its first answer, and whenever it changes to a name | `captured_ns`, `track` (the faces node's), `label: "face"`, `person` (a name, or `null`: no one registered), `similarity` |
| `gestures` | the gestures node read its folder: at start, and whenever a gesture is registered or removed | `wake` (a name, or `null`), `commands` (names) |
| `gesture_armed` | the wake gesture was held `--wake-hold` (0.75 s in robot.yml) by a hand of the node's `--hand` side (its track's majority vote; `side` is that vote): commands from this hand count for `armed_s`. With `--people registered`, only a hand linked to a registered person's face arms it (anyone's while no one is registered) | `captured_ns`, `track`, `side`, `wake`, `azimuth`, `elevation`, `armed_s`, `face`, `person` |
| `gesture` | a command, by the hand that armed it: a pose held ~0.4 s, or a swipe | `captured_ns`, `track`, `side`, `name`, `kind` (`"pose"` / `"swipe"`), `distance` (pose), `travel` (swipe), `held_s`, `azimuth`, `elevation`, `face`, `person` |
| `gesture_disarmed` | the armed window closed with no command | `track`, `reason`: `"timeout"` or `"hand lost"` |
| `health` | every 2 s, and once just before `bye` | `frames_received`, `frames_skipped`, `latency_ms: {p50, max}` (capture → event, over the period; `null` if no event); analysers that look only sometimes add `frames_analysed`; nodes that follow tracks add `tracks`, the ids alive now |
| `error` | anything wrong | `message` |
| `bye` | last event before a clean exit | — |

- `box`: `[x0, y0, x1, y1]`, each 0–1 of the image width/height, in the
  continuous pixel convention of §5.1.
- `azimuth`, `elevation`: degrees, of the **centre of `box`**, in the robot's
  frame (§5.2). Rounded to 0.1.
- `amount`: the fraction of the image that changed, 0–1.
- `regions`: the separate moving areas, largest first, at most 8 — two people
  moving apart are two regions, not one box between them. Each has `box`,
  `azimuth`, `elevation` and `amount`; the top-level ones are their union.
- `velocity_dps`: `[azimuth, elevation]` in degrees a second, smoothed —
  positive azimuth is moving left, positive elevation rising (AD-9).
- `edge`: `"left"`, `"right"`, `"top"` or `"bottom"` when the region touches
  that side of the view (the thing may be mostly outside it), else `null`.
- `tracks` (in `health`): a consumer that keeps tracks drops any track of
  that node not listed. Since `moved` is not a heartbeat, a lost
  `disappeared` — or a node restart — would otherwise leave a track alive
  forever; this heals it within one health period.
- `track`: an integer, unique per node for the node's lifetime — `(node,
  track)` names one thing. `label`: `"face"` from the faces node; one of the
  80 COCO names (`"person"`, `"cup"`, `"tv"` …) from the objects node;
  `"hand"` from the hands node.
  `confidence`: the detector's score, 0–1.
- `vector`: the face's fingerprint — numbers whose cosine similarity with
  another face's says whether it is the same person (above ~0.36 for SFace,
  the model named in `model`). `face_px`: the face's width in pixels —
  below ~40, a fingerprint is a guess. Naming is the people node's, from
  the people registered in `people/` (AD-16), never the faces node's: a
  consumer that keeps its own list of people uses the fingerprints as before.
- `person` (in `identified`, `gesture_armed`, `gesture`): a registered
  person's name, or `null`. `identified.similarity`: the cosine similarity
  of the fingerprint to that person's nearest enrolled one (≥ 0.45 names
  them). A name, once given to a face track, is held through doubtful
  fingerprints and changes only to another name. `face` (in gesture
  events): the faces node's track the hand was linked to — the nearest
  face within ~5 of its widths — or `null`.
- `landmarks` (in `hand_pose`): 21 points `[x, y, z]` in MediaPipe's order
  — 0 the wrist; then thumb 1–4, index 5–8, middle 9–12, ring 13–16, little
  17–20, each from its base to its tip. `x`, `y` are 0–1 of the image like
  `box`; `z` is depth relative to the wrist in units of the image width,
  smaller nearer the camera (rough: the model guesses it from one image).
  `side`: `"left"` or `"right"`, the person's own hand; `side_score`, how
  sure (0.5–1). It flickers frame to frame — take the majority over a
  track. `confidence`: the landmark model's score that this is a hand.
  A pose is a measurement, not a fact like `appeared`: it comes as often as
  the node looks (up to the camera's rate while a hand is followed), and
  gestures are recognised from it downstream (PLAN.md phase C).
- Gestures (PLAN.md phase C): `name` is a registered gesture's —
  registered and removed by the user (`tools/gestures.py`), so consumers
  map names to actions, and learn the current names from `gestures`.
  `track` is the hands node's track (`(hands, track)` names the hand).
  `distance`: how far the pose was from the nearest recorded example, in
  palm sizes (0 identical; ~0.35 is the limit); `null` for a swipe.
  A swipe is defined by a direction, not recorded: the armed hand's palm
  travels ≥ 1 palm size within 1 s, mostly one way — `left` / `right` /
  `up` / `down` in the person's own frame if they face the camera (their
  right is the image's left); recorded by showing (`record-swipe`), the
  name is whichever of these that movement is in the image. `travel`: how far, in palm sizes; `held_s`: how
  long the move took. A command only ever follows
  `gesture_armed` from the same hand, so one `gesture` is one deliberate
  act: no consumer needs to debounce it. Basar says which gesture; what it
  means is the robot's to decide (AD-2).
- `frames_received`: frames this node got, from its start. `frames_skipped`:
  the sum of `seq` gaps it saw — frames the camera dropped plus frames dora
  dropped while this node was busy.

A node ends cleanly when dora stops it or all its inputs close: final
`health`, then `bye`, then exit 0. A configuration error (a bad
`camera.json`, a bad flag) is an `error` and **exit 2**; a bad frame is an
`error` and **exit 1**.

### 3.3 Looking only when something moves

The faces, objects and hands nodes may take the motion node's `event` output as a
`motion` input. With it, they analyse a frame only while motion was seen in
the last 2 s, once a second while they have live tracks, and every 5 s
regardless — so a still, empty room costs almost nothing, and a person
sitting still is still followed. Without it, they analyse whenever they are
free. Track timeouts count only time spent looking: a track is not lost
because nobody looked. The hands node also takes `--look-while-tracking`:
while it follows a hand it looks at every frame (up to its `--max-fps`),
since a gesture lasts a few hundred milliseconds and a hand held still in a
pose makes no motion.

### 3.4 Motion with a name, and motion without one

Raw `motion` says pixels changed; on its own it cannot say *what* moved. The
`attention` node joins it with the tracks the faces and objects nodes are
following (and the hands node: a moving hand is named too). A motion region that overlaps a live track (by 20% of the smaller
box) is that track moving, and is already on the track as `moved` with its
velocity. A region that overlaps nothing known is published as
`unexplained_motion`: something moved that Basar cannot name yet — often at
the edge of the view, or too small or too quick to recognise. That is what a
robot body would turn towards; once it is in view, faces or objects name it.

So the robot listens to **tracks and unexplained motion**; raw `motion`
stays on the dataflow as the cheap signal that tells the model nodes when to
look, and for the web view.

When the robot itself moves, every pixel changes and all of it looks like
motion. A "the body is moving" input will be needed to quiet the motion
node then (and later, to subtract the body's own turn) — planned with the
body, not before.

### 3.5 Face crops

With `--crops`, the faces node sends, on an output of its own (`crop`), the
112×112 straightened face each fingerprint was taken from: `rgb8`, metadata
`width`, `height`, `track`, `captured_ns` — the same `(track, captured_ns)`
as the `fingerprint` event it belongs to. About one a second per face,
never a stream, and only to the web node: pixels stay off ZeroMQ (AD-2).
The web node keeps the last ~300 and serves them at
`/api/crops/<track>/<captured_ns>.jpg`; an enrolment saves each sample's
face beside its fingerprint (`people/<name>/`), so samples can be looked at
and a bad one removed.

### 3.6 Planned

Detection-accuracy conformance cases, which
need photographs with known faces and objects and a licence to keep them in
the repo; until then the faces and objects nodes are held to the contract
cases, and checked live.

---

## 4. Off the dataflow — the ZeroMQ bridge

`basar-zmq-bridge` subscribes to any number of `event` outputs and
publishes each event on a ZeroMQ PUB socket:

| Topic | Frames | Content |
| --- | --- | --- |
| `basar.event` | 2: topic, JSON | every event, byte-for-byte the JSON the node published |

The topic was `event` until 2026-12-05; on the house broker other publishers
use plain words too, so Basar's is namespaced (`--topic`). Subscribe to the
prefix `basar.`.

The endpoint the bridge binds is `--endpoint` or `BASAR_ZMQ_PUB`, default
`tcp://127.0.0.1:5560` (Raneen uses 5555). `--upstream` (repeatable) also
connects the same socket to a broker's publisher side: robot.yml sends
everything to the house broker on the NAS, `tcp://192.168.1.71:5570`, so a
consumer anywhere subscribes at `tcp://192.168.1.71:5571` without knowing
which machine runs Basar. Pub/sub never waits: a slow or absent subscriber,
or a broker that is down, costs Basar nothing. `--stdout` also prints every
event, one per line. The bridge adds nothing and changes nothing: what a
ZeroMQ subscriber reads is what the dataflow carried.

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
version 2**; bearings assume a pinhole. `xyz_m` is carried for consumers that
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
tools/setup.sh                                  # once: .venv with dora-rs, pyarrow, numpy
./protocol/run-suite.sh                         # every case, against the Python double
./protocol/run-suite.sh crates/basar/target/release/basar-motion
```

For each case `conform.py` writes a dataflow — `nodes/scene.py` as the
camera, the analyser under test, and `recorder.py`, which writes every event
to a file — runs it with `dora run`, and checks what came back. Scenes are
synthetic, so the truth is exact: the scene node records where every object
was drawn in every frame it sent, keyed by `captured_ns`, and each `motion`
is checked against the truth for the frame it names.
`protocol/doubles/motion.py` is a second, independent analyser in Python, so
the harness is never only tested against itself.
