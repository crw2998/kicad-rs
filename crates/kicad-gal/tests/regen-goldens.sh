#!/usr/bin/env bash
# Regenerate the committed golden PNGs under tests/goldens/.
#
# Resource discipline (VM): one cargo job, no incremental, no debuginfo.
set -euo pipefail
cd "$(dirname "$0")/../../.."

export CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0

REGEN_GOLDENS=1 cargo test -p kicad-gal -j1 --test goldens -- --test-threads=1
echo "goldens regenerated under crates/kicad-gal/tests/goldens/"
