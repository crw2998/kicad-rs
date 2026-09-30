#!/usr/bin/env bash
# Build the kicad-rs pcbnew wheel (maturin, abi3 >= 3.10) and install it into
# a venv made by make-venv.sh.
#
# usage: scripts/build-install.sh VENV_DIR [WHEEL_DIR]
# env:   CARGO_TARGET_DIR (defaults to target/ in the workspace)
set -euo pipefail
venv=${1:?usage: build-install.sh VENV_DIR [WHEEL_DIR]}
wheels=${2:-$(mktemp -d)}
here=$(cd "$(dirname "$0")/.." && pwd)

"$venv/bin/maturin" build --release -m "$here/Cargo.toml" -o "$wheels"
wheel=$(ls -t "$wheels"/kicad_rs_pcbnew-*.whl | head -1)
"$venv/bin/pip" install -q --force-reinstall --no-deps "$wheel"
"$venv/bin/python" -c 'import pcbnew; assert pcbnew.__backend__ == "kicad-rs"; print(pcbnew.__file__, pcbnew.GetBuildVersion(), pcbnew.__kicad_rs_revision__)'
echo "installed $wheel"
