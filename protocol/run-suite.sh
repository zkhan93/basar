#!/usr/bin/env bash
# Basar conformance suite (protocol/README.md §6). Needs tools/setup.sh once.
#
#   ./protocol/run-suite.sh                          # every case, against the Python double
#   ./protocol/run-suite.sh <analyser>               # against any analyser node
#   ./protocol/run-suite.sh --only contract [...]    # lifecycle, accounting, broken frames
#   ./protocol/run-suite.sh --only motion   [...]    # bearings, against the truth
#   ./protocol/run-suite.sh --only dataflow          # dora keeps the newest frame (AD-4)
#   ./protocol/run-suite.sh --only jpeg              # through basar-decode, as between machines
#
#   ./protocol/run-suite.sh crates/basar/target/release/basar-motion
#
# Every case is a scene with known truth, or a deliberately broken frame.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
PY="$HERE/../.venv/bin/python"
[ -x "$PY" ] || { echo "no .venv — run tools/setup.sh first"; exit 2; }
ONLY=""
if [ "${1:-}" = "--only" ]; then ONLY="$2"; shift 2; fi
ANALYSER="${1:-$HERE/doubles/motion.py}"
SCENES="$HERE/fixtures/scenes"
CAM="$HERE/fixtures/cameras/test-640x480.json"
MOUNTED="$HERE/fixtures/cameras/test-640x480-mounted.json"

passed=0; failed=0; names=()
run() {
  local group="$1" name="$2" analyser="$3"; shift 3
  [ -n "$ONLY" ] && [ "$ONLY" != "$group" ] && return
  echo; echo "[$group] $name"
  if "$PY" "$HERE/conform.py" --analyser "$analyser" "$@"; then
    passed=$((passed + 1))
  else
    failed=$((failed + 1)); names+=("$name")
  fi
}

# ── contract: what every analyser must do ─────────────────────────────
# Lifecycle and honesty: nothing moves, so nothing may be reported.
run contract "still"          "$ANALYSER" --scene "$SCENES/still.json"    --camera "$CAM" --expect-no-motion
# Camera drops are counted from seq gaps: every 4th frame is never sent.
run contract "still-drops"    "$ANALYSER" --scene "$SCENES/still.json"    --camera "$CAM" --expect-no-motion --skip-frames 4
# A broken frame ends the analyser loudly (§2): error, exit 1, no bye.
run contract "bad-encoding"   "$ANALYSER" --scene "$SCENES/crossing.json" --camera "$CAM" --corrupt encoding
run contract "bad-resolution" "$ANALYSER" --scene "$SCENES/crossing.json" --camera "$CAM" --corrupt resolution
run contract "bad-length"     "$ANALYSER" --scene "$SCENES/crossing.json" --camera "$CAM" --corrupt length
run contract "bad-metadata"   "$ANALYSER" --scene "$SCENES/crossing.json" --camera "$CAM" --corrupt metadata

# ── motion: bearings, checked against the truth frame by frame ─────────
run motion "crossing"         "$ANALYSER" --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion
run motion "rising-left"      "$ANALYSER" --scene "$SCENES/rising-left.json" --camera "$CAM" --expect-motion
# The mount is applied: same pixels, bearings turned 30° left and 10° down.
run motion "crossing-mounted" "$ANALYSER" --scene "$SCENES/crossing.json"    --camera "$MOUNTED" --expect-motion
# Time is captured_ns even when frames are missing.
run motion "crossing-drops"   "$ANALYSER" --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion --skip-frames 4
run motion "double-speed"     "$ANALYSER" --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion --speed 2 \
                              --azimuth-tolerance 8

# ── dataflow: the newest frame wins (AD-4), whatever the analyser ──────
# A deliberately slow analyser (0.3 s a frame) behind queue_size 1: dora must
# drop frames for it, and every event must still be about a frame that was
# sent, with a bearing for that frame — never a queue of old ones. When the
# camera stops, the frame still queued for a busy analyser is dropped too,
# so up to a few frames at the end go unseen (--end-slack).
run dataflow "newest-wins"    "$HERE/doubles/motion.py --slow 0.3" \
                              --scene "$SCENES/crossing.json" --camera "$CAM" --expect-motion \
                              --azimuth-tolerance 10 --end-slack 6

# ── jpeg: frames as JPEG through basar-decode, as between machines (AD-15) ──
# The analyser must not notice: same truth, same accounting, bearings within
# the usual tolerance after JPEG's loss. Skipped if the decoder is not built.
DECODER="${DECODER:-$HERE/../crates/basar/target/release/basar-decode}"
if [ -x "$DECODER" ]; then
  run jpeg "jpeg-still-drops" "$ANALYSER" --scene "$SCENES/still.json"    --camera "$CAM" --expect-no-motion \
                              --skip-frames 4 --decoder "$DECODER"
  run jpeg "jpeg-crossing"    "$ANALYSER" --scene "$SCENES/crossing.json" --camera "$CAM" --expect-motion \
                              --decoder "$DECODER"
elif [ -z "$ONLY" ] || [ "$ONLY" = jpeg ]; then
  echo; echo "[jpeg] skipped: no decoder at $DECODER (tools/build-nodes.sh)"
fi

echo
echo "══ $passed passed, $failed failed${names:+: ${names[*]}}"
[ "$failed" -eq 0 ]
