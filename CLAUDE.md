# CLAUDE.md

Guidance for Claude Code working in this repository.

## What this is

**Basar: frames in, facts out.** A camera core for a robot. A per-platform
shell owns the camera and streams frames over AF_UNIX; the Rust core
(`crates/basar-core`, not written yet) turns them into events — tracks,
motion, bearings — on stdout and ZeroMQ. Its sibling is Raneen
(`~/repos/respeaker-openai-assistant`), the robot's hearing; most of the
boundaries here are Raneen's, applied to light.

**Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), and the relevant `AD-n`
in [docs/DECISIONS.md](docs/DECISIONS.md), before moving any boundary.**

## Rules that are not negotiable

1. **No device code in the core** (AD-1). The core takes frames from a
   socket. No OpenCV capture, no GStreamer, no libcamera in `crates/`.
2. **The newest frame wins** (AD-4). Nothing queues frames behind a slow
   analyser; drops are counted, not prevented.
3. **Time is `captured_ns` from the shell** (AD-5), never arrival time and
   never a frame count.
4. **In `serve`, stdout is protocol, not prose.** Logs go to stderr.
5. **One key, `type`, on stdout and ZeroMQ** (AD-8).
6. **The protocol lives in `protocol/README.md`**, not in an implementation.
   Change the spec and the conformance harness together.
7. **No async runtime in the Rust core**, as in Raneen.
8. **`docs/DECISIONS.md` is amend-in-place.** Never delete rationale.
9. **Hardware facts are measured and say how** (`cameras/*.json` notes).

## Working here

- Commit directly on `main`; do not create feature branches. Push only when
  asked.
- Comments explain *why*, including the alternative that was rejected.
- Rust: `cargo fmt`, clippy clean with `-D warnings`. Python (shells, tools,
  harness): ruff, line length 100, target 3.11, stdlib-only where it runs on
  the Pi's system Python.
- Where scripts go: has a pass/fail → `protocol/`; a person reads its output
  → `tools/`; part of one platform's shell → `shells/<platform>/`.
