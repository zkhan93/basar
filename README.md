# Basar

[![ci](https://github.com/zkhan93/basar/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/zkhan93/basar/actions/workflows/ci.yml)

**Sight for a robot. Frames in, facts out.**

Basar (بصر, "sight") is a robot's vision: it looks, and reports what it sees
— *a person appeared at 40°, track 7*, *something moved on the left* — as
events, for whoever is listening. It is built as nodes in a
[dora-rs](https://github.com/dora-rs/dora) dataflow (AD-11). It is the vision half of a robot
whose hearing is [Raneen](https://github.com/zkhan93/respeaker-openai-assistant);
the two are separate projects that meet only on the wire.

**Status:** running on pi-bot as a dora dataflow — the Pi camera, motion,
faces (followed and fingerprinted) and the 80 COCO objects (followed), a
ZeroMQ bridge and a web view, each with a bearing in the robot's frame.
Crops of new faces and descriptions on demand are next.

**Start with [docs/HOW-IT-WORKS.md](docs/HOW-IT-WORKS.md)** — a guided tour with diagrams. Then:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — the shape, the wire, the
  camera-as-data file, and the build order
- [docs/DECISIONS.md](docs/DECISIONS.md) — why each boundary is where it is
- [docs/HARDWARE.md](docs/HARDWARE.md) — what it runs on today, measured
- [protocol/README.md](protocol/README.md) — the contract: what a frame and an
  event are; `./protocol/run-suite.sh` checks an analyser against it

## Try it

```bash
tools/setup.sh                            # once: .venv with dora's Python side (needs the dora CLI on PATH)
tools/build-nodes.sh                      # build the Rust nodes (Docker; or cargo build --release)
dora run dataflows/play.yml               # a test scene, the motion analyser, the bridge, the web watcher
open http://127.0.0.1:8095                # the live frame with detections, and recent events with their frames
.venv/bin/python tools/basar-watch.py     # or, in another terminal: the events as text
./protocol/run-suite.sh                   # the conformance suite
```

On pi-bot (the laptop is for development; Basar runs on the Pi):

```bash
tools/build-nodes.sh --pi && tools/deploy-pi.sh     # cross-build, install ~/basar and basar.service
.venv/bin/python tools/basar-watch.py --endpoint tcp://192.168.1.104:5560
```

## The idea in three lines

1. **One node owns the camera.** A per-platform *camera node* sends RGB
   frames stamped with their capture time; every analyser takes them from
   it, and only ever the newest. Swap the camera, the platform or a test
   scene — the analysers do not change.
2. **Basar reports facts, not pixels**, and never decides what to do about
   them. The robot, a display, or a process that joins "a person at 40°" with
   Raneen's "a voice from 38°" decide that.
3. **What the hardware is, is data.** Resolution, lens and where the camera is
   mounted live in a `camera.json`, so bearings come out in the robot's frame.

## Layout

```
dataflows/  dora dataflows: which nodes run, and how they are wired
crates/     basar — the Rust nodes (basar-motion, basar-zmq-bridge) and their library
nodes/      Python nodes: scene.py (a synthetic camera); camera and model nodes to come
protocol/   the contract, fixtures with known answers, the conformance harness
cameras/    camera.json files, with how each was measured
tools/      things a person runs and reads
docs/       architecture, decisions, what we learned
```
