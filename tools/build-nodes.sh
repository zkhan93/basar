#!/usr/bin/env bash
# Build Basar's Rust nodes without Rust installed on this machine: in Docker,
# with the same toolchain image as Raneen's core (rust:1-bookworm + cmake,
# which the zmq crate needs to build libzmq). With Rust installed, plain
#   cargo build --release --manifest-path crates/basar/Cargo.toml
# does the same for this machine.
#
#   tools/build-nodes.sh            # fmt check, clippy, tests, release build — for this machine
#   tools/build-nodes.sh --pi       # release build for the Pi (64-bit Raspberry Pi OS)
#   IMAGE=my-rust tools/build-nodes.sh
#
# This machine's binaries land where `cargo build` would put them, which is
# where the test dataflows look:   crates/basar/target/release/
# The Pi's land in                 crates/basar/target/pi/   (tools/deploy-pi.sh copies them)
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE="${IMAGE:-raneen-dev}"
BINS="basar-camera-libcamera basar-motion basar-faces basar-objects basar-zmq-bridge"

if [ "${1:-}" = "--pi" ]; then
  # Cross-compiled on this machine: the Pi has no Rust toolchain, and a
  # 2 GB Pi 4 building dora's dependencies would take an hour and run out
  # of memory. Both sides are Debian bookworm (glibc 2.36), so this runs.
  docker build -q -t basar-cross -f "$REPO/tools/cross.Dockerfile" "$REPO/tools" >/dev/null
  T=aarch64-unknown-linux-gnu
  docker run --rm \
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

docker run --rm \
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
