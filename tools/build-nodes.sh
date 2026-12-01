#!/usr/bin/env bash
# Build Basar's Rust nodes without Rust installed on this machine: in Docker,
# with the same toolchain image as Raneen's core (rust:1-bookworm + cmake,
# which the zmq crate needs to build libzmq). With Rust installed, plain
#   cargo build --release --manifest-path crates/basar/Cargo.toml
# does the same.
#
#   tools/build-nodes.sh            # fmt check, clippy, tests, release build
#   IMAGE=my-rust tools/build-nodes.sh
#
# The binaries land where `cargo build` would put them, which is where the
# dataflows look for them:
#   crates/basar/target/release/basar-motion
#   crates/basar/target/release/basar-zmq-bridge
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE="${IMAGE:-raneen-dev}"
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
    mkdir -p target/release && cp /target/release/basar-motion /target/release/basar-zmq-bridge target/release/ &&
    chown -R $(id -u):$(id -g) target"
echo "built: $REPO/crates/basar/target/release/{basar-motion,basar-zmq-bridge}"
