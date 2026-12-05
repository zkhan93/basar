# Basar — Plan

**What is being built next, in what order, and what "done" means for each.**
Kept current as work moves: a phase's status changes here the day it changes,
and what happened along the way goes in [BUILD-LOG.md](BUILD-LOG.md).
Boundaries and their reasons are in [DECISIONS.md](DECISIONS.md); the shape
of the whole is in [ARCHITECTURE.md](ARCHITECTURE.md) (its §6 is the history
of steps 0–5, this file is what comes after).

Status words: **next** · **in progress** · **done** (with the date) ·
**parked** (with why).

---

## Phase A — Eyes on the Pi, brains on the server (AD-15)

**Status: done** (2026-12-03) — running; see the log for the numbers.

pi-bot runs at about full load with Raneen beside motion, faces and
objects, and every model still to come (hands, gestures, descriptions) is
heavier than those. A Pi 5 would buy months, not a direction. So the Pi
keeps only what touches hardware — the camera now, the microphones once
Raneen follows — and every analyser runs on a server on the LAN: this
laptop for now. When the server is off, the robot is blind (accepted by the
user, 2026-12-03).

| # | Step | Done when |
| --- | --- | --- |
| ✓ A1 | The camera node sends JPEG (`--encoding jpeg`): rpicam-vid's MJPEG, passed through, not re-encoded | frames of ~30–50 KB instead of 691 KB; the camera's CPU on the Pi measured |
| ✓ A2 | `basar-decode`: JPEG → the contract's RGB24, on the server, so no analyser changes | the conformance suite passes through a JPEG hop |
| ✓ A3 | `captured_ns` on the wall clock (`CLOCK_REALTIME`, both hosts NTP-synced), so latency means something across two machines (AD-5 amended) | latency in `health` is plausible (tens of ms), not hours |
| ✓ A4 | One dataflow over two machines, `dataflows/robot.yml`: `camera` deployed on `pi-bot`, everything else on `laptop` | `dora start` on the laptop runs the camera on the Pi |
| ✓ A5 | Services: on the Pi a dora daemon (`basar-daemon.service`), on the laptop the coordinator, a daemon and the dataflow (user services) | both boot into it; a Pi reboot or a server restart heals itself |
| ✓ A6 | Measure: Pi load before/after, LAN bandwidth, capture → event latency | numbers in HARDWARE.md and the log |

**Left open**
- ~~The laptop's address~~ — both the laptop and pi-bot have static DHCP
  leases on the router (the user, 2026-12-03). Still the user's call:
  `loginctl enable-linger` if the server should run without a login.
- Not yet tested: a Pi reboot, the laptop sleeping and waking, Wi-Fi
  dropping. The services restart themselves; whether the dataflow comes
  back cleanly each time is to be seen.
- `basar.service` (everything on the Pi) stays installed but disabled —
  `tools/deploy-pi.sh --standalone` — as the fallback while this settles.

## Phase B — Hands

**Status: done** (2026-12-03) — running. Range is short: reliable to
~1.3 m (below); a closer crop for farther hands is a follow-up.

`basar-hands`: a Rust node on ONNX Runtime, like `basar-faces`. MediaPipe's
two hand models from the OpenCV model zoo — a palm detector, then a 21-point
landmark model inside its box. Once a hand is found, each frame's landmarks
give the next frame's box, so the palm detector runs only when a hand is
lost. Gated by motion; fast only while a hand is in view.

| # | Step | Done when |
| --- | --- | --- |
| ✓ B1 | Fetch and check the models (`tools/fetch-models.sh`) | sha256 pinned |
| ✓ B2 | The node: `appeared` / `disappeared` with `label: "hand"`, and a `hand_pose` event per analysed frame (left/right, 21 points, `captured_ns`) | conformance contract cases pass |
| ✓ B3 | The web view draws the 21 points | seen live |
| ✓ B4 | Measure: rate while a hand is up, CPU on the server, range — at what distance a hand is still found in 640×360 | numbers here; decides whether B needs a closer crop or more resolution |

**Measured so far:** ~0.8 of a laptop core with two hands followed; 27–33 ms
capture → `hand_pose`; 15 looks a second while tracking (the camera's
rate). With the tracking hint, a waved hand stayed one track (69 poses, all
labelled "right") where before it churned through five or six.
**Range** (`tools/hand-range.py`, guided): an open palm is found in ~70% of
frames to ~1.3 m (hand 26–81 px wide) and in 18% at ~1.7 m (~20 px).
Distances are from the face's size (fx = 259): the user confirmed they did
not move between the first two steps and did not reach the distances
asked, so the face estimate, not the steps, is the one to trust. **At
640×360, gestures work to about 1.3 m** — enough at a desk, short for
across a room.

**Open, carried into phase C:**
- A hand at the face (3 m frame) was real — the user's other hand had gone
  to their face. Detection looks accurate; still, a pose must be held to
  count, since hands pass through poses on their way elsewhere.
- A quickly waved hand was followed for only ~5 s of a 30 s test; whether
  a blurred hand is lost and not re-found is unresolved.
- **Beyond ~1.5 m**: a hand is too few pixels at 640×360. The fix is
  resolution where the hand is: a higher-resolution crop around a person
  (the sensor gives 1536×864 and more), or a second, narrower stream —
  worth deciding before gestures are used across a room.

## Phase C — Gestures: a wake pose, then a command

**Status: in progress** — wake pose and swipes working live (2026-12-05);
the web app for managing them is being built (phase D).

`basar-gestures`: Rust, no model — it reads `hand_pose` and matches against
gestures the user records. Basar says *that* a gesture happened, by whose
hand and from where; what the robot *does* about it is downstream (AD-2).

What was built, against what was planned:
- **Held poses**: normalised (wrist at the origin, palm-sized, left hands
  mirrored, *not* rotated: which way a hand points is part of it), matched
  to the nearest recorded example *and* nearest overall, compared both ways
  round because a side-on hand's left/right is guessed wrong a quarter of
  the time. **Ignore poses** (fist, relaxed) are recorded so a resting hand
  is nearer them than the wake pose.
- **Wake, then command**: the wake pose held `--wake-hold` (1 s; it was
  0.3 s for a day, and a resting hand armed it), then 4 s for a command
  from the same hand. Right hands only (`--hand right`, a majority vote per
  track), and only registered people's (`--people registered`, AD-16).
- **Swipes instead of DTW**: a direction, not a recording — once armed,
  the palm travels ≥ 1 palm size within 1 s, mostly one way. Shown, not
  named (`record-swipe`), since side-on to the camera "my right" is no
  fixed way across the image.
- **Recording**: `tools/gestures.py record | record-swipe | remove | list |
  test`; the node re-reads `gestures/` each second.
- **Feedback**: `tools/gesture-listener.py`, the downstream example, plays
  a chirp on `gesture_armed` and a tone per swipe.

| # | Step | Status |
| --- | --- | --- |
| C1 | Protocol: `gestures`, `gesture_armed`, `gesture`, `gesture_disarmed` | done 2026-12-03 (spec; conformance cases from recorded `hand_pose` still to do) |
| C2 | Held poses + the wake/command state machine | done 2026-12-03, unit-tested |
| C3 | The recording tool | done 2026-12-03 |
| C4 | Movement gestures | swipes done 2026-12-04; other movements (wave, circle) not needed yet |
| C5 | Whose hand: people registered, faces named, gestures from them only | done 2026-12-05 (AD-16) |

**Open:** about half of fast swipes lose the hand (blur, low in the frame);
a 1 s reclaim helps only when the hand is found again near where it went.
A child's hand nearer the user's face than the child's is linked to the
user. Faces at the desk are ~40–60 px, the edge of a reliable fingerprint.

## Phase D — A web app to manage Basar

**Status: in progress** (its own session, 2026-12-05). The watcher becomes
an app: the live view as now, plus registering, listing and removing people
and gestures, with live recording and enrolment. Vue + Vite, served by the
web node; the CLI keeps working, on the same shared code.

## The web app — managing what Basar knows

**Status: done 2026-12-05** (recording and enrolment from the page still to
be tried by the user, with their hand and face)

The watcher became a web app (`web/`, Vue 3 + Vite, served by the web node):
Live, Gestures (list, record pose/wake/ignore/swipe, remove, try live),
People (list, enrol, remove, who is in view), Health. Everything stays
doable from the CLI; both run `tools/registry.py` and share its locks.

## Later (not scheduled)

- Crops of new faces; descriptions on demand (a small VLM, on the server).
- A "the body is moving" input to quiet motion (ARCHITECTURE §7).
- Accuracy fixtures for faces and objects; step 6's bearing measurements.
- Raneen onto dora, its microphones as a Pi node beside the camera — then
  one watcher for hearing and sight.

## Parked

- **pi-bot to Debian trixie** — the user backs up first, on a second SD
  card; the mic driver must be rebuilt for the new kernel. Less urgent now
  that the Pi does less.
