#!/usr/bin/env bash
# Build the web app (web/, Vue + Vite) into web/dist/, which the web node
# (nodes/webwatch.py) serves. tools/build-nodes.sh runs this too.
#
#   tools/build-web.sh          # install packages if package-lock.json changed, then build
#   cd web && npm run dev       # work on it: hot reload, talking to the running node on :8095
#
# web/dist/ is not in git: it is built, like the Rust binaries, so a page
# change is committed once (its source) and never goes stale beside it.
# The running node serves whatever is in web/dist/ on the next request, so
# a rebuild needs no restart.
set -euo pipefail
cd "$(dirname "$0")/../web"
command -v npm >/dev/null || { echo "build-web: needs node and npm (https://nodejs.org)"; exit 2; }
# `npm ci` only when the lock file is newer than the last install: it
# deletes node_modules first, a few seconds each time for nothing.
if [ ! -d node_modules ] || [ package-lock.json -nt node_modules/.package-lock.json ]; then
  npm ci --no-audit --no-fund
fi
npm run --silent build
echo "built: $(pwd)/dist"
