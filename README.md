# Basar

**Sight for a robot. Frames in, facts out.**

Basar (بصر, "sight") is a camera core: it looks, and reports what it sees —
*a person appeared at 40°, track 7*, *something moved on the left* — as
events on a bus, for whoever is listening. It is the vision half of a robot
whose hearing is [Raneen](https://github.com/zkhan93/respeaker-openai-assistant);
the two are separate projects that meet only on the wire.

**Status: the contract and its test suite exist; the core does not yet.**
The baseline:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — the shape, the wire, the
  camera-as-data file, and the build order
- [docs/DECISIONS.md](docs/DECISIONS.md) — why each boundary is where it is
- [docs/HARDWARE.md](docs/HARDWARE.md) — what it runs on today, measured
- [protocol/README.md](protocol/README.md) — the wire contract; `./protocol/run-suite.sh`
  checks a core against it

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
