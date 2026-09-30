#!/usr/bin/env bash
# Create an isolated virtualenv for the kicad-rs pcbnew package.
#
# The venv does NOT see system site-packages, so KiCad's own pcbnew.py and
# _pcbnew.so (e.g. /usr/lib/python3/dist-packages) cannot be imported by
# accident. Real wxPython (required by the Fabrication Toolkit even in CLI
# mode) is exposed through a directory that contains only a `wx` symlink.
#
# usage: scripts/make-venv.sh VENV_DIR [WX_PACKAGE_DIR]
set -euo pipefail
venv=${1:?usage: make-venv.sh VENV_DIR [WX_PACKAGE_DIR]}
wx_dir=${2:-$(python3 -c 'import wx, os; print(os.path.dirname(wx.__file__))')}

python3 -m venv "$venv"
mkdir -p "$venv/wx-only"
ln -sfn "$wx_dir" "$venv/wx-only/wx"
site=$("$venv/bin/python" -c 'import sysconfig; print(sysconfig.get_paths()["purelib"])')
echo "$venv/wx-only" > "$site/system-wxpython.pth"
"$venv/bin/pip" install -q "maturin>=1.7,<2" pytest

"$venv/bin/python" - <<'PY'
import importlib.util, wx
assert importlib.util.find_spec("pcbnew") is None, "KiCad's pcbnew is visible inside the venv"
print("venv ready; wxPython", wx.version())
PY
