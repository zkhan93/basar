# CLAUDE.md

Guidance for Claude Code working in this repository.

## What this is

**Basar: frames in, facts out.** A robot's vision, built as nodes in a
dora-rs dataflow (AD-11). A per-platform camera node sends frames; analyser
nodes (`crates/basar`, Rust; Python where a model needs it) turn them into
events — motion, faces, objects, bearings; a bridge node puts the events on
ZeroMQ. Its sibling is Raneen
(`~/repos/respeaker-openai-assistant`), the robot's hearing; most of the
boundaries here are Raneen's, applied to light.

**Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), and the relevant `AD-n`
in [docs/DECISIONS.md](docs/DECISIONS.md), before moving any boundary.**

## Rules that are not negotiable

1. **Only the camera node opens a device** (AD-1). Analysers take frames from
   its `frame` output. No OpenCV capture, no GStreamer, no libcamera in an
   analyser.
2. **The newest frame wins** (AD-4). Every frame input is
   `queue_size: 1`, never `backpressure`; drops are counted, not prevented.
   `protocol/tests/test_dataflows.py` checks every dataflow.
3. **Time is `captured_ns` from the camera node** (AD-5), never arrival time,
   never dora's timestamp, never a frame count.
4. **An event is one JSON object per message**, with the envelope; logs go to
   stderr, never to an output.
5. **One key, `type`, on the dataflow and ZeroMQ** (AD-8).
6. **The protocol lives in `protocol/README.md`**, not in an implementation.
   Change the spec and the conformance harness together.
7. **No async runtime in our code**: nodes are plain loops (dora's API uses
   tokio inside; that is dora's business). **Rust for always-on nodes;
   Python only where a model needs it** — a Python node costs 80–130 MB on
   the Pi (AD-11).
8. **`docs/DECISIONS.md` is amend-in-place.** Never delete rationale.
9. **Hardware facts are measured and say how** (`cameras/*.json` notes).

## Commands

```bash
tools/setup.sh                            # once: .venv (dora-rs, pyarrow, numpy, pyzmq, pytest); dora CLI on PATH
tools/build-nodes.sh                      # fmt, clippy, tests, release build — native Rust, 2 jobs, 4 GB scope
tools/build-nodes.sh --pi                 # the Pi's build, in Docker (bookworm, the Pi's glibc)
cd crates/basar && CARGO_BUILD_JOBS=2 cargo check   # just verify it compiles
./protocol/run-suite.sh                   # every case, the Python double
./protocol/run-suite.sh crates/basar/target/release/basar-motion   # every case, the Rust analyser
.venv/bin/python -m pytest -q protocol/tests                     # bearings, scenes, dataflow rules
uvx ruff check protocol tools nodes && uvx ruff format --check protocol tools nodes
dora run dataflows/play.yml  +  http://127.0.0.1:8095 (web app)       # run it and watch it
tools/build-web.sh                        # the web app (web/, Vue + Vite) → web/dist/, served by nodes/webwatch.py
cd web && npm run dev                     # work on the page: hot reload, against the running node on :8095
.venv/bin/python tools/gestures.py list   # gestures and people: from the CLI or the web app's pages, same files
.venv/bin/python tools/basar-watch.py                                 # the same events, as text
tools/build-nodes.sh && tools/install-server.sh                       # the laptop as the server: coordinator, daemon, dataflow (user services)
tools/build-nodes.sh --pi && tools/deploy-pi.sh                       # pi-bot: the camera node + its dora daemon (basar-daemon.service)
tools/up.sh [--check|--stop]                                          # THE way Basar starts (nothing auto-starts): restart both machines' services and every node, then check frames and events flow
```

**Eyes on pi-bot, brain on the laptop** (AD-15, since 2026-12-03). One
dataflow, `dataflows/robot.yml`, over two machines: pi-bot runs only the
camera node (`~/basar`, `basar-daemon.service`, sending JPEG); the laptop
runs the coordinator, a daemon and the dataflow as user services
(`systemd/laptop/`, installed by `tools/install-server.sh`) and every other
node, from this repo — so a rebuild here is what runs next. Web view at
http://192.168.1.103:8095, events on topic `basar.event` at
`tcp://192.168.1.103:5560` (the laptop; `pi-bot` is an ssh alias, not a name
ZeroMQ can resolve) and, for every other consumer, on the house broker on the
NAS: subscribe at `tcp://192.168.1.71:5571` (khancave `zmq-broker`). When the
laptop is off the robot is blind, by the user's choice. The old
everything-on-the-Pi layout (`pi-bot.yml`, `basar.service`) is
`tools/deploy-pi.sh --standalone`. What is being built next is
[docs/PLAN.md](docs/PLAN.md); keep it and
[docs/BUILD-LOG.md](docs/BUILD-LOG.md) current as work lands (the user asked
for both).

The library's modules map one-to-one onto the architecture (see the table at
the top of `crates/basar/src/lib.rs`), and only `node.rs` knows dora's types.
A new analyser is a new node — a binary in `src/bin/` (or a Python node in
`nodes/` when a model needs Python) with its own input in a dataflow — never
a branch in an existing node. Dependencies between analysers are edges in
the dataflow YAML, not calls in code.

## Working here

- Commit directly on `main`; do not create feature branches. Push only when
  asked.
- Comments explain *why*, including the alternative that was rejected.
- Rust: `cargo fmt`, clippy clean with `-D warnings`. Python (nodes, tools,
  harness): ruff, line length 100, target 3.11.
- dora is pinned at 1.1.0 in three places that move together: the CLI,
  `dora-rs` in `tools/setup.sh`, and `dora-node-api` in `crates/basar`.
- Where things go: a node that runs in a dataflow → `crates/basar/src/bin/`
  (Rust) or `nodes/` (Python); a dataflow → `dataflows/`; has a pass/fail →
  `protocol/`; a person reads its output → `tools/`; the web app's page →
  `web/` (built, not committed: `web/dist/`). Recording gestures and
  enrolling people is `tools/registry.py`, used by both the CLI tools and
  the web node (`nodes/webapi.py`) — never a second copy.

## Build & Test Rules
- Never run unrestricted `cargo build` or `cargo test`.
- Always limit build parallelism using `CARGO_BUILD_JOBS=2` (e.g., `CARGO_BUILD_JOBS=2 cargo check`).
- Prefer `cargo check` over `cargo build` when verifying code changes unless a compiled binary is strictly required.
- Wrap heavy builds in a memory-capped scope: `systemd-run --user --scope -p MemoryMax=4G cargo build`.
- `tools/build-nodes.sh` follows these: natively it runs cargo in a `systemd-run --user`
  scope capped at 4 GB with 2 jobs; the Pi build runs in Docker, where a scope would cap only
  the docker client, so it uses `--memory 4g` and `CARGO_BUILD_JOBS=2` instead. Release
  builds use thin LTO: fat LTO over dora needed more than 4 GB to link one node.
- Rust is pinned to the Docker images' version by `crates/basar/rust-toolchain.toml`.
