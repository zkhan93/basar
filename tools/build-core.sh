#!/usr/bin/env bash
# Build basar-core without Rust installed on this machine: in Docker, with the
# same toolchain image as Raneen's core (rust:1-bookworm + cmake, which the
# zmq crate needs to build libzmq). With Rust installed, plain
#   cargo build --release --manifest-path crates/basar-core/Cargo.toml
# does the same.
#
#   tools/build-core.sh            # fmt check, clippy, tests, release build
#   IMAGE=my-rust tools/build-core.sh
#
# The binary lands where `cargo build` would put it:
#   crates/basar-core/target/release/basar-core
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE="${IMAGE:-raneen-dev}"
docker run --rm \
  -v "$REPO":/src \
  -v basar-target:/target \
  -v basar-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/target \
  -w /src/crates/basar-core \
  "$IMAGE" sh -c "
    cargo fmt --check &&
    cargo clippy --release --all-targets -- -D warnings &&
    cargo test --release &&
    cargo build --release &&
    mkdir -p target/release && cp /target/release/basar-core target/release/ &&
    chown -R $(id -u):$(id -g) target"
echo "built: $REPO/crates/basar-core/target/release/basar-core"
