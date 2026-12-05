#!/usr/bin/env bash
# Bring the whole robot's vision back up and say whether it is: pi-bot's
# camera daemon, the laptop's coordinator, daemon and dataflow (every node,
# the web view included), then check frames and events really flow.
#
#   tools/up.sh            # restart everything, then check
#   tools/up.sh --check    # only check
#   tools/up.sh --stop     # stop it all: the camera is released, the robot is blind
#
# Nothing starts by itself at login or boot (the user's choice, 2026-12-03):
# this is how Basar starts.
# For after a reboot that came up wrong, or a node that died; `install-server.sh`
# is for installing changed unit files, this only (re)starts what is installed.
# Order matters: the dataflow fails to start until both daemons have joined the
# coordinator ("no matching daemon for machine id", seen at boot 2026-12-03).
set -uo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
PY="$REPO/.venv/bin/python"
WEB=http://127.0.0.1:8095
ok() { printf '  \033[32m✓\033[0m %s\n' "$*"; }
bad() { printf '  \033[31m✗\033[0m %s\n' "$*"; FAILED=1; }
FAILED=0
# Every node in the dataflow, counted from it, so adding one needs no edit here.
N=$(grep -c "^  - id:" "$REPO/dataflows/robot.yml")

if [ "${1:-}" = "--stop" ]; then
  systemctl --user stop basar-dataflow basar-daemon basar-coordinator
  ssh -o ConnectTimeout=5 pi-bot 'sudo -n systemctl stop basar-daemon' \
    || echo "  (could not stop pi-bot's daemon over ssh)"
  echo "stopped"
  exit 0
fi

if [ "${1:-}" != "--check" ]; then
  echo "restarting…"
  systemctl --user restart basar-coordinator basar-daemon
  ssh -o ConnectTimeout=5 pi-bot 'sudo -n systemctl restart basar-daemon' \
    || echo "  (could not restart pi-bot's daemon over ssh; carrying on)"
  sleep 3
  systemctl --user restart basar-dataflow
fi

echo "waiting for the dataflow…"
for _ in $(seq 45); do
  dora list 2>/dev/null | grep -qE "basar +Running +$N " && break
  sleep 2
done

echo "checking:"
for u in basar-coordinator basar-daemon basar-dataflow; do
  [ "$(systemctl --user is-active $u)" = active ] && ok "$u" || bad "$u is $(systemctl --user is-active $u)"
done
[ "$(ssh -o ConnectTimeout=5 pi-bot systemctl is-active basar-daemon 2>/dev/null)" = active ] \
  && ok "pi-bot basar-daemon" || bad "pi-bot basar-daemon is not active (is the Pi on?)"
if dora list 2>/dev/null | grep -qE "basar +Running +$N "; then ok "dataflow: $N nodes running"
else bad "dataflow not running with 10 nodes: journalctl --user -u basar-dataflow -n 40"; fi
# The web app is built, not committed (tools/build-web.sh): say so if it
# is missing or older than its source, rather than serve a stale page.
if [ ! -f "$REPO/web/dist/index.html" ]; then bad "web app not built: tools/build-web.sh"
elif [ -n "$(find "$REPO/web/src" "$REPO/web/index.html" -newer "$REPO/web/dist/index.html" -print -quit)" ]; then
  bad "web app older than web/src: tools/build-web.sh"
elif curl -sf "$WEB/api/gestures" >/dev/null && curl -sf "$WEB/" | grep -q 'id="app"'; then
  ok "web app and its API"
else bad "web app or its API not answering ($WEB)"; fi
frames=$(timeout 3 curl -s "$WEB/stream" | "$PY" -c "import sys; print(sys.stdin.buffer.read().count(b'\xff\xd8\xff'))")
[ "${frames:-0}" -gt 5 ] && ok "web view: $frames frames in 3 s" || bad "web view: no frames ($WEB)"
events=$(timeout 5 "$PY" - <<'PY'
import time, zmq
s = zmq.Context().socket(zmq.SUB)
s.connect("tcp://127.0.0.1:5560")
s.setsockopt(zmq.SUBSCRIBE, b"")
n, end = 0, time.time() + 3
while time.time() < end:
    if s.poll(100):
        s.recv_multipart()
        n += 1
print(n)
PY
)
[ "${events:-0}" -gt 0 ] && ok "events: $events in 3 s on tcp://*:5560" || bad "events: none on :5560"

[ $FAILED = 0 ] && echo "up — http://192.168.1.103:8095" || echo "something is down (above)"
exit $FAILED
