#!/usr/bin/env bash
# Basar conformance suite (protocol/README.md §6).
#
#   ./protocol/run-suite.sh                         # every case, against the Python stand-in core
#   ./protocol/run-suite.sh "<helper cmd>"          # against any core: {socket} and {camera} are filled in
#   ./protocol/run-suite.sh --only contract [cmd]   # lifecycle, accounting, broken streams — every core
#   ./protocol/run-suite.sh --only motion [cmd]     # bearings from the motion analyser (step 3)
#
# Every case is a scene with known truth, or a deliberately broken stream.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ONLY=""
if [ "${1:-}" = "--only" ]; then ONLY="$2"; shift 2; fi
DEFAULT_HELPER="python3 $HERE/doubles/fake-core.py --frame-socket {socket} --camera {camera}"
HELPER="${1:-$DEFAULT_HELPER}"  # not inline: the braces in {socket} would close ${1:-…}
SCENES="$HERE/fixtures/scenes"
CAM="$HERE/fixtures/cameras/test-640x480.json"
MOUNTED="$HERE/fixtures/cameras/test-640x480-mounted.json"

passed=0; failed=0; names=()
run() {
  local group="$1" name="$2"; shift 2
  [ -n "$ONLY" ] && [ "$ONLY" != "$group" ] && return
  echo
  if python3 "$HERE/conform.py" --helper "$HELPER" "$@"; then
    passed=$((passed + 1))
  else
    failed=$((failed + 1)); names+=("$name")
  fi
}

# ── contract: what every core must do, analysers or not ──────────────
# Lifecycle and honesty: nothing moves, so nothing may be reported.
run contract "still"            --scene "$SCENES/still.json"       --camera "$CAM" --expect-no-motion
# Shell drops are counted from seq gaps: every 4th frame is never sent.
run contract "still-drops"      --scene "$SCENES/still.json"       --camera "$CAM" --expect-no-motion --skip-frames 4
# A broken stream ends the session loudly (§2).
run contract "bad-magic"        --scene "$SCENES/crossing.json"    --camera "$CAM" --corrupt magic
run contract "bad-resolution"   --scene "$SCENES/crossing.json"    --camera "$CAM" --corrupt resolution
run contract "bad-flags"        --scene "$SCENES/crossing.json"    --camera "$CAM" --corrupt flags

# ── motion: bearings, checked against the truth frame by frame ─────────
run motion "crossing"         --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion
run motion "rising-left"      --scene "$SCENES/rising-left.json" --camera "$CAM" --expect-motion
# The mount is applied: same pixels, bearings turned 30° left and 10° down.
run motion "crossing-mounted" --scene "$SCENES/crossing.json"    --camera "$MOUNTED" --expect-motion
# Time is captured_ns even when frames are missing.
run motion "crossing-drops"   --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion --skip-frames 4
# Fast playback: a core that cannot keep up must skip, never queue (AD-4).
run motion "double-speed"     --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion --speed 2 \
                              --azimuth-tolerance 8

echo
echo "══ $passed passed, $failed failed${names:+: ${names[*]}}"
[ "$failed" -eq 0 ]
