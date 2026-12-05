#!/usr/bin/env bash
# Make this machine Basar's server (AD-15): the dora coordinator, a daemon
# for the analysers, and the dataflow over pi-bot and here, as user services.
#
#   tools/install-server.sh [<this machine's LAN address>]
#
# The address is what pi-bot dials; it defaults to the one on the default
# route. Give it a DHCP reservation, or pi-bot loses its brain when it
# changes. Re-run after moving the repo or the address. Needs the Rust
# binaries (tools/build-nodes.sh), the models (tools/fetch-models.sh) and the
# venv (tools/setup.sh).
#
# The services are installed but not enabled: Basar starts when you say so,
# with tools/up.sh, and stops with tools/up.sh --stop — never at login or boot
# (the user's choice, 2026-12-03). To have it start at login instead:
# systemctl --user enable basar-coordinator basar-daemon basar-dataflow
# (and from boot without a login: loginctl enable-linger "$USER").
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
SERVER="${1:-$(ip -4 route get 1.1.1.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p')}"
[ -n "$SERVER" ] || { echo "cannot tell this machine's address; give it"; exit 2; }
# dataflows/robot.yml names this checkout's dataflows/ as the server nodes'
# working_dir (dora needs it absolute); a checkout elsewhere must change it.
OTHER="$(grep -o 'machine: laptop, working_dir: [^}]*' "$REPO/dataflows/robot.yml" \
  | sed 's/.*working_dir: //' | sort -u | grep -vx "$REPO/dataflows" || true)"
[ -z "$OTHER" ] || {
  echo "dataflows/robot.yml runs server nodes in $OTHER, but this checkout is $REPO/dataflows"
  exit 2; }
UNITS="$HOME/.config/systemd/user"
mkdir -p "$UNITS"
for unit in "$REPO"/systemd/laptop/*.service; do
  sed -e "s|@REPO@|$REPO|g" -e "s|@SERVER@|$SERVER|g" "$unit" > "$UNITS/$(basename "$unit")"
done
systemctl --user daemon-reload
systemctl --user disable -q basar-coordinator basar-daemon basar-dataflow 2>/dev/null || true
systemctl --user restart basar-coordinator basar-daemon basar-dataflow
echo "server: $SERVER   repo: $REPO"
echo "pi-bot dials $SERVER — tools/deploy-pi.sh --server $SERVER sets it there"
echo "ports pi-bot needs open here: 6013/tcp (coordinator), 5456/tcp (zenoh)"
echo "web view: http://$SERVER:8095   events: tcp://$SERVER:5560"
echo "logs: journalctl --user -u basar-dataflow -f"
