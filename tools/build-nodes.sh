#!/usr/bin/env bash
# Build Basar's Rust nodes.
#
#   tools/build-nodes.sh            # fmt check, clippy, tests, release build — for this machine
#   tools/build-nodes.sh --pi       # release build for the Pi (64-bit Raspberry Pi OS), in Docker
#   DOCKER=1 tools/build-nodes.sh   # this machine's build in Docker, as before Rust was installed
#
# For this machine it uses the installed Rust (pinned by
# crates/basar/rust-toolchain.toml to the Docker images' version), inside a
# `systemd-run --user` scope capped at 4 GB, with 2 jobs — the build rules
# in CLAUDE.md. Without cargo on PATH, it falls back to Docker.
#
# The Pi build stays in Docker: the cross-build image is Debian bookworm like
# the Pi, so the binaries link against the Pi's glibc (2.36). Cross-building
# on this Ubuntu would link against its newer glibc, and the Pi would refuse
# to run them.
#
# This machine's binaries land where `cargo build` would put them, which is
# where the test dataflows look:   crates/basar/target/release/
# The Pi's land in                 crates/basar/target/pi/   (tools/deploy-pi.sh copies them)
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE="${IMAGE:-raneen-dev}"
# The build rules in CLAUDE.md: at most 2 parallel jobs and 4 GB. An
# unlimited build (every core, LTO over dora's dependencies) ran this
# laptop out of memory twice. `systemd-run --user --scope` would cap only
# the docker client, not the container the daemon runs, so the cap is
# docker's own; swap is capped too, so a build that needs more fails here
# instead of the machine thrashing.
JOBS="${CARGO_BUILD_JOBS:-2}"
LIMITS=(--memory 4g --memory-swap 4g -e CARGO_BUILD_JOBS="$JOBS")
BINS="basar-attention basar-camera-libcamera basar-motion basar-faces basar-objects basar-zmq-bridge"

if [ "${1:-}" != "--pi" ] && [ -z "${DOCKER:-}" ] && command -v cargo >/dev/null; then
  cd "$REPO/crates/basar"
  capped() { systemd-run --user --scope --quiet -p MemoryMax=4G -p MemorySwapMax=0 \
               env CARGO_BUILD_JOBS="$JOBS" "$@"; }
  capped cargo fmt --check
  capped cargo clippy --release --all-targets -- -D warnings
  capped cargo test --release
  capped cargo build --release
  echo "built: $REPO/crates/basar/target/release/{${BINS// /,}}"
  exit 0
fi

if [ "${1:-}" = "--pi" ]; then
  # Cross-compiled on this machine: the Pi has no Rust toolchain, and a
  # 2 GB Pi 4 building dora's dependencies would take an hour and run out
  # of memory. Both sides are Debian bookworm (glibc 2.36), so this runs.
  docker build -q -t basar-cross -f "$REPO/tools/cross.Dockerfile" "$REPO/tools" >/dev/null
  T=aarch64-unknown-linux-gnu
  docker run --rm "${LIMITS[@]}" \
    -v "$REPO":/src \
    -v basar-target-pi:/target \
    -v basar-cargo:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/target \
    -w /src/crates/basar \
    basar-cross sh -c "
      cargo build --release --target $T &&
      mkdir -p target/pi && for b in $BINS; do cp /target/$T/release/\$b target/pi/; done &&
      chown -R $(id -u):$(id -g) target"
  echo "built for the Pi: $REPO/crates/basar/target/pi/{${BINS// /,}}"
  exit 0
fi

docker run --rm "${LIMITS[@]}" \
  -v "$REPO":/src \
  -v basar-target:/target \
  -v basar-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/target \
  -w /src/crates/basar \
  "$IMAGE" sh -c "
    cargo fmt --check &&
    cargo clippy --release --all-targets -- -D warnings &&
    cargo test --release &&
    cargo build --release &&
    mkdir -p target/release && for b in $BINS; do cp /target/release/\$b target/release/; done &&
    chown -R $(id -u):$(id -g) target"
echo "built: $REPO/crates/basar/target/release/{${BINS// /,}}"
