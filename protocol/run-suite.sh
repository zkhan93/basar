#!/usr/bin/env bash
# Basar conformance suite (protocol/README.md §6).
#
#   ./protocol/run-suite.sh                  # against the Python stand-in core
#   ./protocol/run-suite.sh "<helper cmd>"   # against any core: {socket} and {camera} are filled in
#
# Every case is a scene with known truth, or a deliberately broken stream.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
DEFAULT_HELPER="python3 $HERE/doubles/fake-core.py --frame-socket {socket} --camera {camera}"
HELPER="${1:-$DEFAULT_HELPER}"  # not inline: the braces in {socket} would close ${1:-…}
SCENES="$HERE/fixtures/scenes"
CAM="$HERE/fixtures/cameras/test-640x480.json"
MOUNTED="$HERE/fixtures/cameras/test-640x480-mounted.json"

passed=0; failed=0; names=()
run() {
  local name="$1"; shift
  echo
  if python3 "$HERE/conform.py" --helper "$HELPER" "$@"; then
    passed=$((passed + 1))
  else
    failed=$((failed + 1)); names+=("$name")
  fi
}

# Lifecycle and honesty: nothing moves, so nothing may be reported.
run "still"            --scene "$SCENES/still.json"       --camera "$CAM" --expect-no-motion
# Bearings: the truth is the drawn square's centre, frame by frame.
run "crossing"         --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion
run "rising-left"      --scene "$SCENES/rising-left.json" --camera "$CAM" --expect-motion
# The mount is applied: same pixels, bearings turned 30° left and 10° down.
run "crossing-mounted" --scene "$SCENES/crossing.json"    --camera "$MOUNTED" --expect-motion
# Time is captured_ns, and shell drops are counted: every 4th frame never sent.
run "shell-drops"      --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion --skip-frames 4
# Fast playback: a core that cannot keep up must skip, never queue (AD-4).
run "double-speed"     --scene "$SCENES/crossing.json"    --camera "$CAM" --expect-motion --speed 2 \
                       --azimuth-tolerance 8
# A broken stream ends the session loudly (§2).
run "bad-magic"        --scene "$SCENES/crossing.json"    --camera "$CAM" --corrupt magic
run "bad-resolution"   --scene "$SCENES/crossing.json"    --camera "$CAM" --corrupt resolution
run "bad-flags"        --scene "$SCENES/crossing.json"    --camera "$CAM" --corrupt flags

echo
echo "══ $passed passed, $failed failed${names:+: ${names[*]}}"
[ "$failed" -eq 0 ]
