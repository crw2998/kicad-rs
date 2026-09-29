#!/usr/bin/env bash
# Phase-close workspace verification, batched (disk: test binaries don't all
# fit in one target dir; zone-fill-heavy crates need O1).
set -u
cd /root/workspace/kicad-rs
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=4

LOG=/tmp/phase5-verify.log
: > "$LOG"

clean_target() {
  while pgrep -x rustc >/dev/null; do sleep 5; done
  rm -rf target/debug
}

run_batch() {
  local name="$1"; shift
  local threads="$1"; shift
  echo "=== BATCH $name (test-threads=$threads) ===" >> "$LOG"
  cargo test "$@" -- --test-threads="$threads" 2>&1 \
    | grep -E "^test result|error|warning: unused" \
    | sort | uniq -c >> "$LOG"
  echo "--- batch $name exit: done; disk: $(df -h / | tail -1 | awk '{print $5}')" >> "$LOG"
  clean_target
}

run_batch B1-foundation-formats 1 \
  -p kicad-core -p kicad-math -p kicad-sexpr -p kicad-eval -p kicad-settings \
  -p kicad-font -p kicad-eda -p kicad-pcb -p kicad-sch -p kicad-wks -p kicad-vfs

run_batch B2-engines 2 \
  -p kicad-connectivity -p kicad-sch-conn -p kicad-drc -p kicad-netlist \
  -p kicad-erc -p kicad-teardrop

CARGO_PROFILE_DEV_OPT_LEVEL=1 \
run_batch B3-heavy-O1 1 \
  -p kicad-zone-filler -p kicad-pns -p kicad-wasm

run_batch B4-plot-fab-cli 2 \
  -p kicad-plot -p kicad-pcb-plot -p kicad-fab -p kicad-sch-plot \
  -p kicad-pads -p kicad-cli-rs

echo "=== CLIPPY ===" >> "$LOG"
cargo clippy --workspace --all-targets -- -D warnings 2>&1 | tail -2 >> "$LOG"
echo "=== CHECK-WASM ===" >> "$LOG"
bash scripts/check-wasm.sh 2>&1 | tail -1 >> "$LOG"
echo "=== ALL DONE ===" >> "$LOG"
