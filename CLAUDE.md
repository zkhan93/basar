# CLAUDE.md

Guidance for Claude Code working in this repository.

## What this is

**Basar: frames in, facts out.** A camera core for a robot. A per-platform
shell owns the camera and streams frames over AF_UNIX; the Rust core
(`crates/basar-core`) turns them into events — tracks,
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

## Commands

```bash
tools/build-core.sh                       # fmt, clippy, tests, release build (Docker toolchain)
cargo test --release --manifest-path crates/basar-core/Cargo.toml   # if Rust is installed
./protocol/run-suite.sh                   # every case, Python stand-in core
./protocol/run-suite.sh "crates/basar-core/target/release/basar-core serve --frame-socket {socket} --camera {camera}"   # every case, the Rust core
uv run --no-project --with pytest python -m pytest -q protocol/tests
uvx ruff check protocol tools && uvx ruff format --check protocol tools
python3 tools/play-scene.py  +  python3 tools/basar-watch.py      # run it and watch it
```

The core's modules map one-to-one onto the architecture (see the table at
the top of `src/main.rs`); `serve.rs` is the only file that wires them
together. Keep it that way: a new analyser is a new module with a frame-bus
cursor, not a branch in an existing one.

## Working here

- Commit directly on `main`; do not create feature branches. Push only when
  asked.
- Comments explain *why*, including the alternative that was rejected.
- Rust: `cargo fmt`, clippy clean with `-D warnings`. Python (shells, tools,
  harness): ruff, line length 100, target 3.11, stdlib-only where it runs on
  the Pi's system Python.
- Where scripts go: has a pass/fail → `protocol/`; a person reads its output
  → `tools/`; part of one platform's shell → `shells/<platform>/`.
