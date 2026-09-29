#!/usr/bin/env bash
# Build the browser viewer app (web/app + web/src) into web/dist.
#
#   1. build the wasm pkg for the web target (scripts/build-wasm-pkg.sh --web)
#      unless SKIP_WASM=1 (reuse web/pkg);
#   2. type-check + emit the TS (web/tsconfig.build.json) into web/dist;
#   3. stage the wasm pkg + index.html into web/dist so the relative module
#      graph resolves (dist/app/app.js → ../src/worker.js → ../pkg/kicad_wasm.js).
#
# Serve web/dist with any static server; the app entry is dist/app/index.html.
#
# Usage: scripts/build-web.sh [--profile <name>]   (SKIP_WASM=1 to skip step 1)
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE_ARGS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --profile) PROFILE_ARGS=(--profile "$2"); shift 2 ;;
    *) echo "usage: $0 [--profile <name>]" >&2; exit 2 ;;
  esac
done

PROFILE="${PROFILE_ARGS[1]:-wasm-diff}"
case "$PROFILE" in dev) PROFILE_DIR=debug ;; *) PROFILE_DIR="$PROFILE" ;; esac

if [ "${SKIP_WASM:-0}" != "1" ]; then
  scripts/build-wasm-pkg.sh --web "${PROFILE_ARGS[@]}"
  # Also emit a nodejs pkg from the SAME wasm binary: the M3 keystone runner
  # uses it as the canonical wasm reference (browser must byte-match this — same
  # binary, same libm — while native pcbui differs only by transcendentals).
  WASM="target/wasm32-unknown-unknown/${PROFILE_DIR}/kicad_wasm.wasm"
  if [ -f "$WASM" ]; then
    echo "wasm-bindgen --target nodejs -> web/pkg-node ..."
    mkdir -p web/pkg-node
    wasm-bindgen --target nodejs --out-dir web/pkg-node "$WASM"
  fi
fi

cd web

# Local, no-network-if-present TypeScript (kept out of the repo; --no-save so we
# don't churn a package.json we don't otherwise need).
if [ ! -x node_modules/.bin/tsc ]; then
  echo "installing typescript locally in web/ ..."
  npm install --no-save --no-audit --no-fund typescript@5 >/dev/null 2>&1 || npm install --no-save typescript@5
fi

echo "type-checking (tsc --noEmit) ..."
node_modules/.bin/tsc --noEmit -p tsconfig.json

echo "emitting web/dist ..."
rm -rf dist
node_modules/.bin/tsc -p tsconfig.build.json

# Stage the wasm pkg and the HTML shell (tsc emits only .js).
mkdir -p dist/pkg
cp pkg/kicad_wasm.js pkg/kicad_wasm_bg.wasm dist/pkg/
cp pkg/*.d.ts dist/pkg/ 2>/dev/null || true
cp app/index.html dist/app/index.html

echo "ok: web/dist (entry: dist/app/index.html)"
ls -la dist dist/app dist/src dist/pkg 2>/dev/null | sed 's/^/  /'
