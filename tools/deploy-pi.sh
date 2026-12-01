#!/usr/bin/env bash
# Install or update Basar on pi-bot, from this checkout.
#
#   tools/build-nodes.sh --pi && tools/deploy-pi.sh [host]      # host defaults to pi-bot
#
# Lays out /home/pi/basar the way the pi-bot dataflows expect:
#   bin/        the Rust nodes (cross-built) and the dora CLI
#   dataflows/  pi-bot.yml (the service: camera, motion, bridge, web view)
#   cameras/    camera.json files
#   nodes/      webwatch.py + webwatch.html (the web view, the one Python node)
#   models/     the face and object models (tools/fetch-models.sh first)
#   .venv/      dora-rs, numpy, pyarrow, pillow for the web watcher; onnxruntime,
#               whose libonnxruntime.so the faces and objects nodes load (AD-13)
# then installs basar.service and restarts it. Re-running updates in place.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
HOST="${1:-pi-bot}"
DORA=1.1.0
BIN="$REPO/crates/basar/target/pi"
for b in basar-attention basar-camera-libcamera basar-motion basar-faces basar-objects basar-zmq-bridge; do
  [ -x "$BIN/$b" ] || { echo "no $BIN/$b — run tools/build-nodes.sh --pi first"; exit 2; }
done
for m in yunet-2023mar-dynamic.onnx sface-2021dec.onnx nanodet-plus-m-320.onnx; do
  [ -f "$REPO/models/$m" ] || { echo "no models/$m — run tools/fetch-models.sh first"; exit 2; }
done

# A running binary cannot be overwritten ("text file busy"): stop first.
ssh "$HOST" 'sudo systemctl stop basar 2>/dev/null || true
             mkdir -p ~/basar/bin ~/basar/dataflows ~/basar/cameras ~/basar/nodes ~/basar/models'
scp -q "$BIN"/basar-* "$HOST":basar/bin/
scp -q "$REPO"/dataflows/pi-bot*.yml "$HOST":basar/dataflows/
ssh "$HOST" 'rm -f ~/basar/dataflows/pi-bot-watch.yml'   # folded into pi-bot.yml, 2026-11-30
scp -q "$REPO"/cameras/*.json "$HOST":basar/cameras/
rsync -a --checksum "$REPO"/models/{yunet-2023mar-dynamic,sface-2021dec,nanodet-plus-m-320}.onnx "$HOST":basar/models/
scp -q "$REPO"/nodes/webwatch.py "$REPO"/nodes/webwatch.html "$HOST":basar/nodes/
scp -q "$REPO"/systemd/basar.service "$HOST":/tmp/basar.service

ssh "$HOST" DORA="$DORA" 'bash -s' <<'REMOTE'
set -euo pipefail
cd ~/basar
if ! bin/dora --version 2>/dev/null | grep -q "$DORA"; then
  echo "installing the dora CLI $DORA"
  curl -sSLf "https://github.com/dora-rs/dora/releases/download/v$DORA/dora-cli-aarch64-unknown-linux-gnu.tar.gz" | tar xz
  mv dora-cli-aarch64-unknown-linux-gnu/dora bin/ && rm -r dora-cli-aarch64-unknown-linux-gnu
fi
if ! .venv/bin/python -c "import dora, PIL, onnxruntime" 2>/dev/null; then
  echo "setting up .venv (web watcher, ONNX Runtime)"
  ~/.local/bin/uv venv -q --allow-existing -p /usr/bin/python3 .venv
  ~/.local/bin/uv pip install -q -p .venv/bin/python "dora-rs==$DORA" pyarrow numpy pillow onnxruntime==1.32.0
fi
sudo install -m 644 /tmp/basar.service /etc/systemd/system/basar.service
sudo systemctl daemon-reload
sudo systemctl enable -q basar
sudo systemctl restart basar
sleep 3
systemctl --no-pager --lines=0 status basar | head -3
REMOTE
# ZeroMQ needs a real address; an ssh alias like "pi-bot" is not one.
ADDR="$(ssh -G "$HOST" | awk '/^hostname /{print $2}')"
echo "deployed to $HOST: http://$ADDR:8095   ·   journalctl -u basar -f   ·   tools/basar-watch.py --endpoint tcp://$ADDR:5560"
