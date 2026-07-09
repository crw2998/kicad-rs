#!/usr/bin/env bash
# Check that every *library* crate in the workspace compiles for
# wasm32-unknown-unknown.
#
# kicad-cli (binary crate `kicad-cli-rs`) is intentionally EXCLUDED: it is the
# native-only headless CLI (std::process / std::env / std::fs driven) and is out
# of scope for the WASM port.
#
# Resource discipline for the build VM (see STATUS.md): no incremental, no
# debuginfo, 2 jobs. Override CARGO_BUILD_JOBS in the environment if you have
# more cores.
#
# Usage: scripts/check-wasm.sh
set -euo pipefail

cd "$(dirname "$0")/.."

export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"

TARGET=wasm32-unknown-unknown

# Library crates in rough dependency order. kicad-cli is omitted on purpose.
CRATES=(
    kicad-core
    kicad-math
    kicad-sexpr
    kicad-eval
    kicad-settings
    kicad-font
    kicad-eda
    kicad-plot
    kicad-pcb
    kicad-sch
    kicad-wks
    kicad-connectivity
    kicad-sch-conn
    kicad-drc
    kicad-netlist
    kicad-erc
    kicad-zone-filler
    kicad-teardrop
    kicad-pns
    kicad-pcb-plot
    kicad-fab
    kicad-sch-plot
    kicad-pads
    kicad-vfs
    kicad-wasm
    kicad-gal
    kicad-gal-glow
    kicad-view
    kicad-pcb-painter
    kicad-tool
    kicad-pcb-tools
)

if ! rustup target list --installed 2>/dev/null | grep -qx "$TARGET"; then
    echo "error: rust target $TARGET is not installed (rustup target add $TARGET)" >&2
    exit 1
fi

echo "Checking ${#CRATES[@]} library crates for $TARGET ..."
fail=0
for c in "${CRATES[@]}"; do
    printf '  %-22s ... ' "$c"
    if cargo check --quiet --target "$TARGET" -p "$c" >/tmp/check-wasm-"$c".log 2>&1; then
        echo "ok"
    else
        echo "FAILED"
        echo "----- $c output -----" >&2
        cat /tmp/check-wasm-"$c".log >&2
        fail=1
        # fail-fast: stop on first broken crate
        break
    fi
done

if [ "$fail" -ne 0 ]; then
    echo "wasm32 check FAILED" >&2
    exit 1
fi

echo "All library crates compile for $TARGET."
