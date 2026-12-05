#!/usr/bin/env bash
# Install or update Basar on pi-bot, from this checkout.
#
#   tools/build-nodes.sh --pi && tools/deploy-pi.sh [--server ADDR] [host]
#   tools/build-nodes.sh --pi && tools/deploy-pi.sh --standalone [host]
#
# Default — the Pi as the robot's senses (AD-15): only the camera node and a
# dora daemon that runs it for the server's dataflow (dataflows/robot.yml,
# started on the server by tools/install-server.sh). Installs
# basar-daemon.service, pointed at the server (ADDR, default this machine's
# LAN address), and disables basar.service.
#
# --standalone — everything on the Pi, as before 2026-12-03: camera, motion,
# faces, objects, attention, bridge and web view (dataflows/pi-bot.yml,
# basar.service). The fallback while the split settles; the Pi is near full
# with it.
#
# Lays out /home/pi/basar:
#   bin/        the Rust nodes (cross-built) and the dora CLI
#   dataflows/  pi-bot.yml (standalone only)
#   cameras/    camera.json files
#   server.env  BASAR_SERVER=<the server's address>, for basar-daemon.service
#   standalone also: nodes/ (web view), models/, .venv/ (web view, ONNX Runtime)
# Re-running updates in place.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
DORA=1.1.0
BIN="$REPO/crates/basar/target/pi"
STANDALONE=0
SERVER=""
while [ $# -gt 0 ]; do
  case "$1" in
    --standalone) STANDALONE=1; shift ;;
    --server) SERVER="$2"; shift 2 ;;
    -*) echo "unknown flag $1"; exit 2 ;;
    *) break ;;
  esac
done
HOST="${1:-pi-bot}"
SERVER="${SERVER:-$(ip -4 route get 1.1.1.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p')}"

if [ "$STANDALONE" = 1 ]; then
  BINS="basar-attention basar-camera-libcamera basar-motion basar-faces basar-objects basar-zmq-bridge"
  for m in yunet-2023mar-dynamic.onnx sface-2021dec.onnx nanodet-plus-m-320.onnx; do
    [ -f "$REPO/models/$m" ] || { echo "no models/$m — run tools/fetch-models.sh first"; exit 2; }
  done
else
  BINS="basar-camera-libcamera"
  [ -n "$SERVER" ] || { echo "cannot tell the server's address; give --server"; exit 2; }
fi
for b in $BINS; do
  [ -x "$BIN/$b" ] || { echo "no $BIN/$b — run tools/build-nodes.sh --pi first"; exit 2; }
done

# A running binary cannot be overwritten ("text file busy"): stop first.
ssh "$HOST" 'sudo systemctl stop basar basar-daemon 2>/dev/null || true
             mkdir -p ~/basar/bin ~/basar/dataflows ~/basar/cameras'
for b in $BINS; do scp -q "$BIN/$b" "$HOST":basar/bin/; done
scp -q "$REPO"/cameras/*.json "$HOST":basar/cameras/
if [ "$STANDALONE" = 1 ]; then
  ssh "$HOST" 'mkdir -p ~/basar/nodes ~/basar/models'
  scp -q "$REPO"/dataflows/pi-bot.yml "$HOST":basar/dataflows/
  rsync -a --checksum "$REPO"/models/{yunet-2023mar-dynamic,sface-2021dec,nanodet-plus-m-320}.onnx "$HOST":basar/models/
  # The web app: its node, the API and the registry it shares with the
  # tools, and the built page (tools/build-web.sh; not in git).
  [ -f "$REPO/web/dist/index.html" ] || "$REPO/tools/build-web.sh"
  ssh "$HOST" 'mkdir -p ~/basar/tools ~/basar/web'
  scp -q "$REPO"/nodes/webwatch.py "$REPO"/nodes/webapi.py "$HOST":basar/nodes/
  scp -q "$REPO"/tools/registry.py "$HOST":basar/tools/
  rsync -a --delete "$REPO"/web/dist "$HOST":basar/web/
  scp -q "$REPO"/systemd/basar.service "$HOST":/tmp/basar.service
else
  scp -q "$REPO"/systemd/basar-daemon.service "$HOST":/tmp/basar-daemon.service
fi

ssh "$HOST" DORA="$DORA" STANDALONE="$STANDALONE" SERVER="$SERVER" 'bash -s' <<'REMOTE'
set -euo pipefail
cd ~/basar
if ! bin/dora --version 2>/dev/null | grep -q "$DORA"; then
  echo "installing the dora CLI $DORA"
  curl -sSLf "https://github.com/dora-rs/dora/releases/download/v$DORA/dora-cli-aarch64-unknown-linux-gnu.tar.gz" | tar xz
  mv dora-cli-aarch64-unknown-linux-gnu/dora bin/ && rm -r dora-cli-aarch64-unknown-linux-gnu
fi
if [ "$STANDALONE" = 1 ]; then
  if ! .venv/bin/python -c "import dora, PIL, onnxruntime" 2>/dev/null; then
    echo "setting up .venv (web watcher, ONNX Runtime)"
    ~/.local/bin/uv venv -q --allow-existing -p /usr/bin/python3 .venv
    ~/.local/bin/uv pip install -q -p .venv/bin/python "dora-rs==$DORA" pyarrow numpy pillow onnxruntime==1.32.0
  fi
  sudo install -m 644 /tmp/basar.service /etc/systemd/system/basar.service
  sudo systemctl daemon-reload
  sudo systemctl disable -q --now basar-daemon 2>/dev/null || true
  sudo systemctl enable -q basar
  sudo systemctl restart basar
  sleep 3
  systemctl --no-pager --lines=0 status basar | head -3
else
  echo "BASAR_SERVER=$SERVER" > server.env
  sudo install -m 644 /tmp/basar-daemon.service /etc/systemd/system/basar-daemon.service
  sudo systemctl daemon-reload
  sudo systemctl disable -q --now basar 2>/dev/null || true
  # Not enabled: Basar starts by hand, with tools/up.sh on the laptop
  # (the user's choice, 2026-12-03).
  sudo systemctl disable -q basar-daemon 2>/dev/null || true
  sudo systemctl restart basar-daemon
  sleep 3
  systemctl --no-pager --lines=0 status basar-daemon | head -3
fi
REMOTE
# ZeroMQ needs a real address; an ssh alias like "pi-bot" is not one.
ADDR="$(ssh -G "$HOST" | awk '/^hostname /{print $2}')"
if [ "$STANDALONE" = 1 ]; then
  echo "deployed to $HOST: http://$ADDR:8095   ·   journalctl -u basar -f   ·   tools/basar-watch.py --endpoint tcp://$ADDR:5560"
else
  echo "deployed to $HOST: the camera, for the server at $SERVER   ·   journalctl -u basar-daemon -f"
  echo "on the server: tools/install-server.sh   ·   http://$SERVER:8095"
fi
