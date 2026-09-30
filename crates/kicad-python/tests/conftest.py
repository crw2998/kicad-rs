"""Shared configuration for the kicad-rs pcbnew tests.

Run from the virtualenv that has the kicad-rs wheel installed (and *not*
KiCad's own pcbnew):

    $VENV/bin/python -m pytest crates/kicad-python/tests

Environment:

* ``KICAD_OFFICIAL_PYTHON`` — interpreter with official KiCad 9.0.2 pcbnew
  (default ``/usr/bin/python3``), used only in subprocesses as the oracle.
* ``KICAD_RS_FT_ROOT`` — directory containing the pinned ``plugins``
  package (default: the vendored ``third_party/fabrication-toolkit``).
* ``KICAD_RS_ALLOW_NO_ORACLE=1`` — turn a missing oracle into skips. Without
  it, oracle-dependent tests *fail*, so a run without the oracle can never
  look complete.
"""

import json
import os
import subprocess
import sys

import pytest

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
HARNESS = os.path.join(HERE, "harness")
FIXTURES = os.path.join(HERE, "fixtures")
PLUGIN_ROOT = os.environ.get("KICAD_RS_FT_ROOT", os.path.join(REPO, "third_party", "fabrication-toolkit"))
OFFICIAL_PYTHON = os.environ.get("KICAD_OFFICIAL_PYTHON", "/usr/bin/python3")

sys.path.insert(0, HARNESS)


def fixture_board(name):
    return os.path.join(FIXTURES, name, name + ".kicad_pcb")


@pytest.fixture(scope="session")
def official_python():
    probe = ("import json, pcbnew; print(json.dumps({'b': getattr(pcbnew, '__backend__', 'kicad'), "
             "'v': pcbnew.GetBuildVersion()}))")
    try:
        out = subprocess.run([OFFICIAL_PYTHON, "-c", probe], capture_output=True, text=True, timeout=300)
        info = json.loads([l for l in out.stdout.splitlines() if l.startswith("{")][-1])
    except Exception as e:  # noqa: BLE001
        info = {"error": repr(e)}
    ok = info.get("b") == "kicad" and str(info.get("v", "")).startswith("9.0.")
    if not ok:
        msg = f"official KiCad 9.0 pcbnew oracle unavailable via {OFFICIAL_PYTHON}: {info}"
        if os.environ.get("KICAD_RS_ALLOW_NO_ORACLE") == "1":
            pytest.skip(msg)
        pytest.fail(msg)
    return OFFICIAL_PYTHON


@pytest.fixture(scope="session")
def rs_python():
    import pcbnew

    assert pcbnew.__backend__ == "kicad-rs", "tests must run in the kicad-rs virtualenv"
    return sys.executable


@pytest.fixture(scope="session")
def plugin_root():
    assert os.path.isfile(os.path.join(PLUGIN_ROOT, "plugins", "cli.py")), PLUGIN_ROOT
    return PLUGIN_ROOT


def run_json(python, script, *args, env=None, timeout=900):
    e = dict(os.environ)
    e.update(env or {})
    out = subprocess.run([python, script, *args], capture_output=True, text=True, timeout=timeout, env=e)
    lines = [l for l in out.stdout.splitlines() if l.startswith("{") or l.startswith("[")]
    if out.returncode != 0 or not lines:
        raise AssertionError(f"{python} {script} failed ({out.returncode}):\n{out.stderr[-3000:]}")
    return json.loads(lines[-1])


def run_code(python, code, env=None, timeout=900, cwd=None):
    e = dict(os.environ)
    e["PYTHONDONTWRITEBYTECODE"] = "1"
    e.update(env or {})
    return subprocess.run([python, "-c", code], capture_output=True, text=True, timeout=timeout, env=e, cwd=cwd)
