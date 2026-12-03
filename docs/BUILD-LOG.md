# Basar — Build log

**What was built, measured, decided and broken, newest first.** One entry per
working day or milestone: what changed, the numbers, what went wrong and how
it was fixed. The plan is [PLAN.md](PLAN.md); reasons for boundaries are in
[DECISIONS.md](DECISIONS.md). Entries are not rewritten later — a correction
is a new entry.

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
