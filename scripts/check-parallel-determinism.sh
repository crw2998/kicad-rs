#!/usr/bin/env bash
# Determinism gate for the kicad-zone-filler `parallel` feature (Phase 5 agent 6).
#
# Proves that enabling `--features parallel` does not change ANY fill result:
# refills a set of corpus boards twice — once with the feature OFF, once ON —
# and byte-compares the serialized refilled boards. Identical == the parallel
# loops are byte-deterministic vs the sequential path.
#
# It runs the `emit_fill_digests` test in each feature state (each writes
# per-board serializations under target/parallel-determinism/<off|on>/), then
# diffs the two directories.
#
# Resource discipline for the build VM (STATUS.md): no incremental, no
# debuginfo, 2 jobs, opt-level 1 for the zone-fill tests (O0 is ~30x slower),
# and --test-threads=1 (two big boards in RAM OOM at threads=2).
#
# Usage: scripts/check-parallel-determinism.sh
set -euo pipefail

cd "$(dirname "$0")/.."

export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_PROFILE_DEV_OPT_LEVEL=1
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"

ART=target/parallel-determinism
rm -rf "$ART/off" "$ART/on"

run_state() {
    local tag="$1"; shift
    echo "== refilling with feature parallel=$tag =="
    cargo test -p kicad-zone-filler "$@" \
        --test parallel_determinism emit_fill_digests \
        -- --nocapture --test-threads=1
}

run_state off
run_state on --features parallel

echo
echo "== byte-comparing off vs on =="
if diff -rq "$ART/off" "$ART/on"; then
    n=$(find "$ART/on" -type f | wc -l | tr -d ' ')
    echo "PASS: $n refilled boards are byte-identical between parallel off and on."
else
    echo "FAIL: parallel fill diverged from sequential fill (see diff above)." >&2
    exit 1
fi
