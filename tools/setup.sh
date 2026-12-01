#!/usr/bin/env bash
# One-time setup for running Basar's dataflows and tests on this machine:
# a repo-local .venv with the Python side of dora, pinned to the same
# version as the CLI and the Rust node API (AD-11). The dataflows run their
# Python nodes with .venv/bin/python.
#
#   tools/setup.sh
#
# The dora CLI itself is not installed here (a download from GitHub); see
# https://github.com/dora-rs/dora/releases/tag/v1.1.0 — put `dora` on PATH.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
DORA=1.1.0
uv venv -q --allow-existing -p 3.12 "$REPO/.venv"
uv pip install -q -p "$REPO/.venv/bin/python" "dora-rs==$DORA" pyarrow numpy pillow onnxruntime==1.32.0 pyzmq pyyaml pytest
echo "ready: $REPO/.venv ($("$REPO/.venv/bin/python" -c 'import dora, sys; print("dora-rs", sys.version.split()[0])'))"
if command -v dora >/dev/null; then
  dora --version | grep -q "$DORA" || echo "warning: the dora CLI is $(dora --version), not $DORA"
else
  echo "warning: no 'dora' CLI on PATH — get v$DORA from https://github.com/dora-rs/dora/releases"
fi
