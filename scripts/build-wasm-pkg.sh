#!/usr/bin/env bash
# Build the kicad-wasm cdylib for wasm32-unknown-unknown and run wasm-bindgen.
#
# Default: `--target nodejs` pkg into harness/wasm-diff/pkg-node — what the
# Node differential harness (scripts/run-wasm-diff.sh) loads.
# `--web`:  `--target web` pkg into web/pkg — what web/src/worker.ts imports
#           (WASM_PKG_URL = ../pkg/kicad_wasm.js).
#
# Profile: `wasm-diff` (root Cargo.toml) by default — opt-level 2, no LTO —
# so zone fills run at production-ish speed while the build stays affordable.
# Override with --profile <name> (e.g. release for a shippable web pkg).
#
# wasm-bindgen-cli must match the locked wasm-bindgen (0.2.123).
#
# Usage: scripts/build-wasm-pkg.sh [--web] [--profile <name>]
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"

PROFILE=wasm-diff
KIND=nodejs
OUT=harness/wasm-diff/pkg-node

while [ $# -gt 0 ]; do
    case "$1" in
        --web) KIND=web; OUT=web/pkg; shift ;;
        --profile) PROFILE="$2"; shift 2 ;;
        *) echo "usage: $0 [--web] [--profile <name>]" >&2; exit 2 ;;
    esac
done

case "$PROFILE" in
    dev) PROFILE_DIR=debug ;;
    *) PROFILE_DIR="$PROFILE" ;;
esac

echo "building kicad-wasm cdylib (profile=$PROFILE, target=wasm32-unknown-unknown) ..."
cargo build --quiet -p kicad-wasm --lib --target wasm32-unknown-unknown --profile "$PROFILE"

WASM="target/wasm32-unknown-unknown/$PROFILE_DIR/kicad_wasm.wasm"
[ -f "$WASM" ] || { echo "error: $WASM not found" >&2; exit 1; }

echo "wasm-bindgen --target $KIND -> $OUT ..."
mkdir -p "$OUT"
wasm-bindgen --target "$KIND" --typescript --out-dir "$OUT" "$WASM"

ls -la "$OUT"
echo "ok: $OUT/kicad_wasm.js"
