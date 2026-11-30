# Basar

**Sight for a robot. Frames in, facts out.**

Basar (بصر, "sight") is a camera core: it looks, and reports what it sees —
*a person appeared at 40°, track 7*, *something moved on the left* — as
events on a bus, for whoever is listening. It is the vision half of a robot
whose hearing is [Raneen](https://github.com/zkhan93/respeaker-openai-assistant);
the two are separate projects that meet only on the wire.

**Status:** the contract, its test suite, and a Rust core that carries frames
end to end and reports motion with its bearing. A person detector is next.

**Start with [docs/HOW-IT-WORKS.md](docs/HOW-IT-WORKS.md)** — a guided tour with diagrams. Then:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — the shape, the wire, the
  camera-as-data file, and the build order
- [docs/DECISIONS.md](docs/DECISIONS.md) — why each boundary is where it is
- [docs/HARDWARE.md](docs/HARDWARE.md) — what it runs on today, measured
- [protocol/README.md](protocol/README.md) — the wire contract; `./protocol/run-suite.sh`
  checks a core against it

## Try it

```bash
tools/build-core.sh               # build the Rust core (Docker; or cargo build --release)
python3 tools/play-scene.py       # a stand-in camera shell, looping a test scene
python3 tools/basar-watch.py      # in another terminal: what the core reports
./protocol/run-suite.sh           # the conformance suite
```

## The idea in three lines

1. **The core never opens a camera.** A small per-platform *shell* owns the
   device and streams RGB frames, stamped with their capture time, over a
   local socket. Swap the camera, the platform or a test video — the core
   does not change.
2. **The core reports facts, not pixels**, and never decides what to do about
   them. The robot, a display, or a process that joins "a person at 40°" with
   Raneen's "a voice from 38°" decide that.
3. **What the hardware is, is data.** Resolution, lens and where the camera is
   mounted live in a `camera.json`, so bearings come out in the robot's frame.

## Layout (planned)

```
protocol/   the wire contract, fixtures with known answers, the conformance harness
crates/     basar-core — Rust, no device code, no async runtime
shells/     per-platform camera owners (the Pi first)
cameras/    camera.json files, with how each was measured
tools/      things a person runs and reads
docs/       architecture, decisions, what we learned
```
