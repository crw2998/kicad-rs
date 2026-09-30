"""Hardware regression (opt-in): the phasedarray controller and microphone
boards, as configured temporary copies, through the full differential.

Set ``KICAD_RS_HARDWARE_ROOT`` to a phasedarray checkout to run. The
originals' hashes are checked before and after; supplier/exclusion
configuration is described in ``harness/hardware.py``."""

import os

import pytest

import fabdiff
import hardware
import run_differential

ROOT = os.environ.get("KICAD_RS_HARDWARE_ROOT")
pytestmark = pytest.mark.skipif(not ROOT, reason="set KICAD_RS_HARDWARE_ROOT to a phasedarray checkout")


def test_hardware_boards(official_python, rs_python, plugin_root, tmp_path):
    cases, inputs = hardware.prepare_cases(ROOT, str(tmp_path / "inputs"))
    for case in cases:
        res, runs = fabdiff.run_case(case, official_python, rs_python, plugin_root, str(tmp_path / "w"))
        ok, _ = run_differential.evaluate(res, False)
        assert ok or run_differential.known_deviation(res), (case["name"], res["summary"])
        pos = [v for k, v in runs["kicad_rs"]["files"].items() if k.endswith("positions.csv")]
        review = hardware.compare_with_audited_cpl(pos[0], case["audited_cpl"])
        assert not [d for d in review["differences"] if "issue" in d], review
    assert hardware.verify_originals_unchanged(inputs) == []
