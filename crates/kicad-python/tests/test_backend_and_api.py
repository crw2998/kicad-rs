"""Backend identity, constants and the object-model differential against
official KiCad 9.0.2."""

import importlib.util
import json
import os
import sys

import pytest

import pcbnew
from conftest import HARNESS, fixture_board, run_code, run_json


def test_backend_is_kicad_rs_not_kicad():
    assert pcbnew.__backend__ == "kicad-rs"
    assert pcbnew.__file__.startswith(sys.prefix), pcbnew.__file__
    assert pcbnew._rs.__file__.startswith(sys.prefix)
    assert "_pcbnew" not in sys.modules
    assert importlib.util.find_spec("_pcbnew") is None
    assert "/usr/lib/python3/dist-packages" not in sys.path
    assert pcbnew.__kicad_rs_revision__ and pcbnew.__kicad_rs_revision__ != "unknown"
    info = pcbnew.kicad_rs_host.backend_info()
    assert info["backend"] == "kicad-rs"


def test_build_version_selects_kicad9_branches():
    v = pcbnew.GetBuildVersion()
    assert v.startswith("9.0.") and "kicad-rs" in v
    # utils.get_version() of the pinned plugin
    assert float(".".join(v.split(".")[0:2])) == 9.0
    assert pcbnew.__kicad_compat_version__ == "9.0.2"


def test_constants_match_official(official_python):
    names = sorted(n for n in dir(pcbnew._constants) if not n.startswith("_"))
    code = ("import json, pcbnew; names = json.loads(%r); "
            "print(json.dumps({n: getattr(pcbnew, n, None) for n in names}))" % json.dumps(names))
    out = run_code(official_python, code)
    official = json.loads([l for l in out.stdout.splitlines() if l.startswith("{")][-1])
    ours = {n: getattr(pcbnew, n) for n in names}
    assert ours == official


@pytest.mark.parametrize("board", ["fab_basic", "fab_bad_override", "fab_stale_zones"])
def test_api_probe_matches_official(board, official_python, rs_python):
    path = fixture_board(board)
    script = os.path.join(HARNESS, "api_probe.py")
    ref = run_json(official_python, script, path)
    ours = run_json(rs_python, script, path)
    assert ours == ref


def test_nanometre_positions_are_not_rounded():
    b = pcbnew.LoadBoard(fixture_board("fab_basic"))
    r17 = b.FindFootprintByReference("R17")
    x, y = r17.GetPosition()
    # (at 112.3456785 ...): sub-micrometre digits survive (the exact values
    # are compared with the oracle by test_api_probe_matches_official).
    assert x == 112345679 and x % 1000 != 0


def test_absent_capabilities_stay_absent():
    params = pcbnew.PCB_PLOT_PARAMS()
    assert not hasattr(params, "SetExcludeEdgeLayer")
    assert not hasattr(params, "SetPlotMode")
    assert not hasattr(pcbnew, "Refresh")
    assert not hasattr(pcbnew.BOARD, "GetModules")
    assert not hasattr(pcbnew.LIB_ID(), "GetFootprintName")
    with pytest.raises(TypeError):
        pcbnew.FOOTPRINT(pcbnew.BOARD())


def test_unsupported_operations_raise_useful_errors(tmp_path):
    b = pcbnew.LoadBoard(fixture_board("fab_basic"))
    w = pcbnew.EXCELLON_WRITER(b)
    w.SetMapFileFormat(pcbnew.PLOT_FORMAT_PDF)
    with pytest.raises(NotImplementedError, match="drill map format"):
        w.CreateDrillandMapFilesSet(str(tmp_path), True, True)
    pc = pcbnew.PLOT_CONTROLLER(b)
    pc.GetPlotOptions().SetOutputDirectory(str(tmp_path))
    pc.SetLayer(pcbnew.F_Cu)
    with pytest.raises(NotImplementedError, match="HPGL"):
        pc.OpenPlotfile("x", pcbnew.PLOT_FORMAT_HPGL)
    with pytest.raises(ValueError):
        pcbnew.BOARD.GetStandardLayerName(500)


def test_load_board_failures_return_none(tmp_path):
    assert pcbnew.LoadBoard(str(tmp_path / "missing.kicad_pcb")) is None
    assert "missing.kicad_pcb" in pcbnew.kicad_rs_host.last_load_error()
    bad = tmp_path / "bad.kicad_pcb"
    bad.write_text("(kicad_pcb garbage")
    assert pcbnew.LoadBoard(str(bad)) is None
    assert pcbnew.kicad_rs_host.last_load_error()
