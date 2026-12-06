# Basar — Build log

**What was built, measured, decided and broken, newest first.** One entry per
working day or milestone: what changed, the numbers, what went wrong and how
it was fixed. The plan is [PLAN.md](PLAN.md); reasons for boundaries are in
[DECISIONS.md](DECISIONS.md). Entries are not rewritten later — a correction
is a new entry.

---

## 2026-12-05 — CI on GitHub Actions

- `.github/workflows/ci.yml`, on every push and pull request to main: ruff,
  pytest and the suite on the Python double; cargo fmt, clippy and tests
  (dev profile), the release build of every node, and the suite on
  `basar-motion` (jpeg cases included); the web app's build. Cargo, uv and
  npm cached. No models or hardware. `pi.yml`: the Pi's cross-build, by
  hand (`workflow_dispatch`), binaries kept as an artifact.
- Checked locally first: all green, but `jpeg-crossing` on `basar-motion`
  failed once in four runs (straight after a 14-minute build): watch it.
- The old `protocol.yml` (no caches, release tests) still runs beside it.

---

## 2026-12-05 — The web app: watch, and manage gestures and people

**Built**
- `web/`: a Vue 3 + Vite single-page app — Live (today's view), Gestures,
  People, Health — built to static files in `web/dist/` by
  `tools/build-web.sh` (run by `tools/build-nodes.sh`; not in git). ~40 KB
  gzipped; pages other than Live load on first use. Nuxt not used: no server
  rendering for one user on a LAN, and Node.js stays out of the running robot.
- `nodes/webapi.py`: a JSON API in the web node — list, remove, record
  gestures (pose, wake, ignore, swipe shown or named), enrol, list, remove
  people — and two live feeds (nearest gesture per hand, who is in view).
  Recordings run in a thread, their steps sent to every open page on
  `/events`. Changes only as JSON (no form posts from other pages).
- `tools/registry.py`: the recording and enrolment code moved out of
  `tools/gestures.py` and `tools/people.py`, as generators of progress steps
  — the tools print them as before, the node sends them to the page. One
  copy. The node feeds it from its own dataflow inputs, not ZeroMQ.
- Enrolment now takes a lock too (`people/.enrolling`), like gesture
  recording: a terminal and a browser cannot enrol at once.
- `tools/up.sh --check` says if the web app is missing or older than its
  source, and checks the API answers. `nodes/webwatch.html` is gone.

**Checked live**
- Lists on the page match `gestures.py list` and `people.py list`; a
  throwaway swipe (`zz_test`) registered from the page appeared in the CLI
  list and was removed from the page. A web recording held
  `gestures/.recording` and the CLI's `record` refused; cancelling wrote
  nothing. Who is in view: face 3, 0.73 like zeeshan. Health shows each
  node at 15 fps. Fits a phone's width.
- Not yet tried: recording a pose and enrolling from the page — they need
  the user's hand and face.

---

## 2026-12-05 — On the house broker; each person's samples with their faces

**Built**
- The bridge publishes on topic `basar.event` (was `event`) and, besides
  binding :5560, connects the same socket to the house broker on the NAS
  (khancave `zmq-broker`, `tcp://192.168.1.71:5570`): any consumer
  subscribes at `:5571` without knowing which machine runs Basar. Checked:
  156 events in 6 s arrived through the NAS, all `basar.event`. The tools,
  the listener and kvm-switch (khancave 10e567f, which also chirps on arm)
  subscribe to the prefix `basar.`.
- `--crops`: the faces node sends the 112×112 straightened face each
  fingerprint was taken from, on its own output, to the web node only
  (AD-2); the web node keeps ~300 and serves them. An enrolment saves each
  sample's face as `people/<name>/<captured_ns>.jpg`. The web People page
  shows them; a bad one is removed (`DELETE …/samples/<i>`, or
  `tools/people.py remove-sample`), and "Add more" (`enrol --add`) adds
  samples instead of replacing them.

**Went wrong, and fixed**
- The faces node never fingerprinted a face again once it had been missed
  for one frame: the record of its last fingerprint was dropped with the
  frame's detections, and a missing record read as "not due". A face that
  stayed in view stayed unnamed; seen as 0 fingerprints in 20 s with a face
  in view. Now 13 in 15 s.
- The People page's styles landed inside its template (an edit matched the
  first `</template>`, not the last); found in the browser, moved.

## 2026-12-04/05 — Phase C: gestures, swipes, and whose hand it is

**Built**
- `gesture.rs` + `basar-gestures`: held poses behind a wake pose, swipes,
  ignore poses; the gestures folder re-read every second, so recording and
  removing need no restart. `tools/gestures.py` records, removes, lists and
  tests; `tools/gesture-listener.py` is the downstream example, with sounds.
- `people.rs` + `basar-people` (AD-16): faces named from `people/`; a name
  is held through doubtful fingerprints. `tools/people.py` enrols, removes,
  lists, tests. The gestures node links each hand to the nearest face
  within ~5 face widths and, with `--people registered`, arms only for a
  registered person's right hand. The web view writes names on faces.
- `basar-hands`: a hand the landmark model loses is reclaimed by the palm
  detector within 1 s, near where it went, under the same track — a fast
  swipe used to become a new track and disarm itself ("hand lost").
- The faces node looks every frame while a face is followed and
  fingerprints once a second (`--fingerprint-every`), on the server only.
- `tools/up.sh [--check|--stop]` — the one way Basar starts now; nothing
  autostarts at login or boot (the user's choice). It counts the nodes
  from `robot.yml` and checks frames and events really flow.

**Measured**
- Side-on, the landmark model called the user's right hand "left" in 140
  of 528 frames: hence a per-track vote, and matching a pose both ways round.
- Over 30 min, 42 arms: 22 swipes, 16 "hand lost", 4 timeouts. Every
  lost one vanished as the sweep began, low in the frame (y 0.8–0.96).
- Later 17 arms, 6 of them timeouts with the hand still for the full 4 s:
  a resting hand re-armed four times in 40 s at a 0.3 s hold. Hold back to
  1 s, and `relaxed` + `fist` recorded as ignore poses (nearest
  `open_palm`↔`relaxed` distance 0.57, the limit 0.35).
- The user's face at the desk: 35–48 px, up to 63 px leaning in. Enrolled
  with 17 fingerprints (self-similarity ≥ 0.54); recognised at 0.85, a face
  on a phone screen at 0.16 (threshold 0.45).

**Went wrong, and fixed**
- The swipe recorder took the farthest point of its window, and after a
  sweep the hand drops to the desk: "went different ways", "diagonally".
  It now judges as the node does — the first moment far and straight
  enough. Its live number showed the straight-line distance while the
  verdict used the main axis ("1.9 palms" … "only 1.4").
- A natural side-on wave was 1.3–1.4 palms; the swipe threshold 1.5 → 1.0.
- Enrolment dropped faces under 40 px — most of the user's; now 32.
- `people.py test` drew all faces on one line, which wrapped and left
  copies behind; one line per face now.
- After a reboot the dataflow failed twice ("no matching daemon for machine
  id") before the daemons joined; the services only ran after login. Both
  moot now that Basar starts by hand, in order, with `tools/up.sh`.

## 2026-12-03 — Phase B: hands

**Built**
- `hands.rs`: MediaPipe's palm detector (192×192) and hand landmarks
  (224×224), from the OpenCV model zoo (Apache-2.0), on ONNX Runtime. The
  zoo's reference crops the hand in five steps and undoes them in five
  more; here the hand region is one turned square (`Roi`) and one affine
  warp, with MediaPipe's constants (palm → region: half a palm towards the
  fingers, 2.6 palms across; landmarks → region: a tenth up, twice across).
  The 2016 palm anchors are generated, not copied — identical to the zoo's
  table to 1e-7.
- `basar-hands`: the shared analyser loop. Palms are searched only with no
  hand followed, or once a second while fewer than two are; each followed
  hand is looked for where its last landmarks put it. A `hand_pose` per
  analysed frame per live hand: 21 points, side, box, bearing (protocol
  §3.2). `--look-while-tracking`: every frame while a hand is followed (a
  pose held still makes no motion to open the gate).
- `Detection::follows`: a detection may name the track it continues, and
  the tracker pairs it first, whatever the overlap. Hands use it — the
  region they were found in came from that track.
- Attention takes boxes from `hand_pose` too; the web view draws hands in
  pink with their bones; `fetch-models.sh` pins both models.
- Contract cases: hands 6/6; faces and objects still 6/6 after the shared
  loop changed.

**Measured**
- Landmarks sit on the fingers in the live view (checked on captured
  frames). ~0.8 of a laptop core with two hands; 27–33 ms capture → pose.
- Left/right: MediaPipe's docs say the model expects mirrored images; it
  does not need flipping here. With the user's right hand raised, the raw
  score said "right" in 58 of 80 poses, median 0.91. It flickers, so
  consumers should take the majority over a track.

**Tested live with the user** (after the hint and the side fix)
- Waving one hand: one track for 69 poses, side "right" in all 69, 15
  looks a second. Before the hint the same gave ids 56 → 61.
- But poses covered only ~5 s of the 30 s test: either the waving was
  brief, or a blurred hand is lost and not re-found. Unresolved.
- Range, first try: not measured — the user stayed seated (~0.6 m by face
  size); it gave no live feedback, so they could not tell what to do.
- Range, second try, with `tools/hand-range.py` in a terminal tab: a guided
  countdown per distance and a live line four times a second (HAND FOUND
  in green / no hand in red, its size, the estimated distance). Found in
  73 / 65 / 69 / 18% of frames at the 1 / 2 / 3 / 4 m asked; hand 81 /
  50 / 26 / 20 px. Both hands found at the doorway. A false hand on the
  user's face showed once — phase C must not trust a single frame.
- **Correction** (the user): the "false hand" on their face was real —
  their other hand had gone to their face. Not a false positive.
- **Correction** (the user, right after): they did not move between the
  first two steps, nor reach the distances asked. The face-size estimate
  (0.7 / 0.8 / 1.1–1.3 / 1.7 m) is the real distance, so fx = 259 looks
  right, and the hand is **reliable only to ~1.3 m, 18% at ~1.7 m** — not
  "to 3 m", as first written in PLAN and HARDWARE (corrected there).

**Went wrong, and the fix**
- `--max-fps 15` with a 15 fps camera looked at only ~10 frames a second:
  a frame arriving a few ms under 66 ms after the last look was skipped.
  The hands node is capped at 20 instead.
- Hand tracks churned (ids 56 → 61 in six seconds): a quick hand overlapped
  its last box too little for the tracker. Fixed with `follows`; to be
  re-measured with a hand moving.
- A first left/right flip, from MediaPipe's docs, was wrong (above).
- A build failed because files changed under it mid-compile; rebuilt.
- The camera was remounted the right way up by the user: `--rotation 180`
  removed from both dataflows. (A 180° rotation never mirrors, so it never
  swapped left and right hands — that was the flip above.)

---

## 2026-12-03 — Phase A: eyes on the Pi, brains on the server

**Decided** (AD-15): pi-bot keeps only the camera; every analyser moves to
a server on the LAN (the laptop for now). pi-bot was at load ~5.5 on four
cores with Raneen, motion, faces, objects and the web view, and hands and
gestures are next. The user accepted that the robot is blind when the
server is off. Gestures stay in Basar, as a wake pose followed by a command.

Planned in [PLAN.md](PLAN.md) phases A–C.

**Built** (phase A, done the same day)
- `basar-camera-libcamera --encoding jpeg`: rpicam-vid's MJPEG, each JPEG
  found by walking its marker structure (`jpeg.rs`) and sent untouched.
- `basar-decode`: JPEG → RGB24 on the server (zune-jpeg, pure Rust).
  Protocol §2.3: `jpeg` is for the hop between machines; analysers still
  take only `rgb8`, and a test checks only decoders read a JPEG camera.
- `captured_ns` is `CLOCK_REALTIME` (AD-5 amended).
- `dataflows/robot.yml`: camera on `pi-bot`, everything else on `laptop`.
- Services: `basar-daemon.service` on the Pi; `basar-coordinator`,
  `basar-daemon`, `basar-dataflow` as the laptop's user services
  (`tools/install-server.sh`). `tools/deploy-pi.sh` now installs only the
  camera by default; `--standalone` is the old layout.
- The conformance harness can put `basar-decode` in front of any analyser
  (`--decoder`); two JPEG cases added. Rust motion: 14/14.

**Measured** (HARDWARE.md has the table)
- pi-bot CPU idle 15% → 67%, load 5.8 → 1.2; Basar there ~2.45 → ~0.32 of
  a core (MJPEG encoding is most of it, 24%); memory used 795 → 477 MB.
- 22 KB a frame at q80, 4 Mbit/s up. Capture → decoded on the laptop
  22 ms; → motion 25 ms; → faces/objects 35–55 ms.
- The laptop carries it all in ~0.65 of one core, with faces at 5 and
  objects at 2 looks a second, full resolution (the Pi had 2 and 0.5, faces
  at half size).

**Went wrong, and the fix**
- dora "failed to prepare node attention" with no reason: a node deployed
  to a machine needs an **absolute** `working_dir`; without one, or with a
  relative one, it fails. robot.yml writes the laptop's path on each node
  (dora rejects YAML anchors' extra top-level keys), and
  `install-server.sh` checks it matches the checkout.
- `--zenoh-peer` at the laptop's own address made its daemon dial itself
  every 4 s (CONNECTION_TO_SELF). Dropped on both sides: each daemon binds
  zenoh on the interface it reaches the coordinator by — so the laptop's
  daemon is given the LAN address, not 127.0.0.1 — and the coordinator
  tells each daemon where the other is.
- `systemctl enable --now` does not restart a running unit, so a changed
  unit kept running the old one; `install-server.sh` restarts them.
- Builds were slow — two back-to-back release builds, ~11 and ~12 minutes
  under the 2-job, 4 GB rules, with thin LTO over seven binaries. `--pi`
  now builds only the camera (`--pi --all` for everything), and the native
  tests run in the dev profile instead of linking with LTO.
- The ufw firewall on the laptop turned out not to block 6013 or 5456 —
  nothing to open.

**Found while planning**
- dora 1.1.0 does multi-machine dataflows: per node
  `deploy: {machine, working_dir}`; `dora daemon --machine-id … -c
  <coordinator>`; daemons find each other over zenoh, `--zenoh-peer` when
  multicast is unreliable (Wi-Fi). `dora validate` accepts it.
- Both hosts are on Wi-Fi (laptop 192.168.1.103, DHCP; pi-bot
  192.168.1.104), 6 ms apart, both NTP-synced by systemd-timesyncd.
- Raw frames are 691 KB (640×360 RGB24): 83 Mbit/s at 15 fps — too much for
  Wi-Fi. JPEG, not H.264: each JPEG frame stands alone, so dropping any of
  them (AD-4) costs nothing; an H.264 stream breaks until its next keyframe.
- `captured_ns` was `CLOCK_MONOTONIC` on the camera's host; on another host
  that clock means nothing, so latency would be garbage.

---

## Before this log (from the commits)

| Date | Commit | What |
| --- | --- | --- |
| 2026-11-29 | 99bd1e9 | Baseline: architecture and decisions before code |
| 2026-11-29 | a88c12e | Step 0: the camera on pi-bot, measured |
| 2026-11-29 | 976acfe | Step 1: the wire contract, synthetic scenes, the conformance harness |
| 2026-11-29 | 6ba7ac4 | Step 2: a hand-built Rust core carrying frames end to end |
| 2026-11-30 | b4dd0cf | Motion analyser |
| 2026-11-30 | 72f3602 | Onto dora-rs (AD-11): nodes in a declared dataflow |
| 2026-11-30 | 9c6a2dd | The web watcher |
| 2026-11-30 | fb674c4 | Deployed to pi-bot with a real camera node (AD-12) |
| 2026-11-30 | 398de11 | The IMX708 wide camera |
| 2026-11-30 | 62688b2 | The web view part of pi-bot's service |
| 2026-12-01 | 1a8e30a | Faces and objects on ONNX Runtime, gated by motion (AD-13) |
| 2026-12-01 | 8e3fc13 | Motion with a name: tracks move, attention finds the rest (AD-14) |
| 2026-12-02 | 7746e2e | Stale tracks fixed (event queues of 1000, `health.tracks`); full-width view |

Measured on pi-bot before phase A, someone moving in view: faces 34%,
objects 37% of a core, Basar ~1.9 cores and ~530 MB in all; Raneen 72%;
the web view 20–30% more while watched.
