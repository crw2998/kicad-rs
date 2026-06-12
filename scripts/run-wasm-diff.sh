#!/usr/bin/env bash
# Phase-5 keystone driver: prove the wasm build of the engine produces results
# identical to the native build, over the shared corpus/operation manifest.
#
#   1. build the native reference runner (crates/kicad-wasm/src/bin/native-ref.rs)
#   2. build the wasm pkg (scripts/build-wasm-pkg.sh, wasm-bindgen --target nodejs)
#   3. per corpus case (ONE at a time; a fresh Node process per case so wasm
#      linear memory resets): run native-ref, then harness/wasm-diff/run.mjs
#   4. byte-compare the two output trees (harness/wasm-diff/compare.mjs) and
#      write harness/wasm-diff/RESULTS.md
#
# Usage: scripts/run-wasm-diff.sh [case-id]
#   case-id    run only that manifest case (default: all)
# Env: PROFILE (default wasm-diff), OUT (default harness/wasm-diff/out),
#      SKIP_BUILD=1 to reuse existing binaries/pkg.
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"

PROFILE="${PROFILE:-wasm-diff}"
H=harness/wasm-diff
OUT="${OUT:-$H/out}"
ONLY="${1:-}"

case "$PROFILE" in
    dev) PROFILE_DIR=debug ;;
    *) PROFILE_DIR="$PROFILE" ;;
esac

if [ "${SKIP_BUILD:-0}" != "1" ]; then
    echo "== building native-ref (profile=$PROFILE)"
    cargo build --quiet -p kicad-wasm --bin native-ref --profile "$PROFILE"
    echo "== building wasm pkg"
    scripts/build-wasm-pkg.sh --profile "$PROFILE"
fi

BIN="target/$PROFILE_DIR/native-ref"
[ -x "$BIN" ] || { echo "error: $BIN missing" >&2; exit 1; }
[ -f "$H/pkg-node/kicad_wasm.js" ] || { echo "error: $H/pkg-node pkg missing" >&2; exit 1; }

mapfile -t CASES < <(node -e "
  const m = require('./$H/manifest.json');
  for (const c of m.cases) console.log(c.id);
")
if [ -n "$ONLY" ]; then
    CASES=("$ONLY")
fi

for c in "${CASES[@]}"; do
    rm -rf "$OUT/native/$c" "$OUT/wasm/$c"
    echo "== $c: native"
    "$BIN" "$H/manifest.json" "$c" "$OUT/native"
    echo "== $c: wasm (node)"
    node "$H/run.mjs" "$H/manifest.json" "$c" "$OUT/wasm"
done

echo "== compare"
if [ -n "$ONLY" ]; then
    # Single-case runs compare in place but do not overwrite the full report.
    node "$H/compare.mjs" "$H/manifest.json" "$OUT/native" "$OUT/wasm" "$OUT/RESULTS.partial.md" "$ONLY"
else
    node "$H/compare.mjs" "$H/manifest.json" "$OUT/native" "$OUT/wasm" "$H/RESULTS.md"
fi
