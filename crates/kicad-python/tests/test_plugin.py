"""The pinned, unmodified Fabrication Toolkit on the kicad-rs backend:
vendored sources, import/registration, the background-thread export, the
headless CLI differential against official KiCad 9.0.2, and failure paths."""

import hashlib
import json
import os
import re
import shutil
import sys
import textwrap

import pytest

import fabdiff
import run_differential
from conftest import FIXTURES, fixture_board, run_code


def test_vendored_plugin_is_the_pinned_unmodified_tree(plugin_root):
    pinned = open(os.path.join(plugin_root, "PINNED.md"), encoding="utf-8").read()
    assert "7f627b6be76081b962161b9eb9fe3a326a18c915" in pinned
    entries = re.findall(r"^([0-9a-f]{64})  \./(.+)$", pinned, re.M)
    assert len(entries) >= 12
    for digest, rel in entries:
        with open(os.path.join(plugin_root, rel), "rb") as f:
            assert hashlib.sha256(f.read()).hexdigest() == digest, rel
    listed = {rel for _, rel in entries}
    on_disk = {os.path.relpath(os.path.join(d, n), plugin_root)
               for d, _, files in os.walk(plugin_root) for n in files if n != "PINNED.md"}
    assert on_disk == listed, on_disk ^ listed


REGISTRY_PROBE = textwrap.dedent("""
    import json, sys
    order = sys.argv[1]
    if order == "pcbnew-first":
        import pcbnew
        import plugins
    else:
        import plugins
        import pcbnew
    import pcbnew.kicad_rs_host as host
    regs = host.action_plugins()
    print(json.dumps({
        "has_plugin_attr": hasattr(plugins, "plugin"),
        "registered": [[type(p).__module__, type(p).__name__, p.GetName(), p.GetCategoryName(),
                        p.GetShowToolbarButton(), p.pcbnew_icon_support,
                        p.GetIconFileName(False).endswith("icon.png")] for p in regs],
    }))
""")


@pytest.mark.parametrize("order,expect_registered", [("pcbnew-first", True), ("plugin-first", False)])
def test_import_order_and_registration(order, expect_registered, rs_python, plugin_root, tmp_path):
    script = tmp_path / "probe.py"
    script.write_text(REGISTRY_PROBE)
    import subprocess
    out = subprocess.run([rs_python, str(script), order], capture_output=True, text=True,
                         env={**os.environ, "PYTHONPATH": plugin_root, "PYTHONDONTWRITEBYTECODE": "1"})
    assert out.returncode == 0, out.stderr
    res = json.loads(out.stdout.splitlines()[-1])
    assert res["has_plugin_attr"] is expect_registered
    if expect_registered:
        # Registration really happened (the plugin's __init__ swallows
        # exceptions, so the registry is checked, not the import status).
        assert res["registered"] == [["plugins.plugin", "Plugin", "Fabrication Toolkit", "Manufacturing",
                                      True, False, True]]
    else:
        assert res["registered"] == []


def test_plugin_settings_helpers_use_host_active_board(rs_python, plugin_root, tmp_path):
    board_dir = tmp_path / "b"
    shutil.copytree(os.path.join(FIXTURES, "fab_basic"), board_dir)
    code = textwrap.dedent(f"""
        import json, pcbnew
        from plugins import utils
        assert pcbnew.GetBoard() is None          # standalone, like KiCad
        b = pcbnew.LoadBoard({str(board_dir / 'fab_basic.kicad_pcb')!r})
        pcbnew.kicad_rs_host.set_active_board(b)
        path = utils.get_user_options_file_path()
        opts = utils.load_user_options({{"A": 1}})
        print(json.dumps({{"path": path, "opts": opts, "layers": utils.get_layer_names(b)[:6]}}))
    """)
    out = run_code(rs_python, code, env={"PYTHONPATH": plugin_root})
    assert out.returncode == 0, out.stderr
    res = json.loads(out.stdout.splitlines()[-1])
    assert res["path"] == str(board_dir / "fabrication-toolkit-options.json")
    assert res["opts"] == {"A": 1}
    assert res["layers"][:2] == ["F.Cu", "F.Mask"]


def test_process_thread_runs_export_in_background_thread(rs_python, plugin_root, tmp_path):
    board_dir = tmp_path / "b"
    shutil.copytree(os.path.join(FIXTURES, "fab_basic"), board_dir)
    code = textwrap.dedent(f"""
        import json, os, threading
        from plugins.thread import ProcessThread
        from plugins.options import *
        opts = {{AUTO_TRANSLATE_OPT: True, AUTO_FILL_OPT: False, EXCLUDE_DNP_OPT: False,
                EXTEND_EDGE_CUT_OPT: False, ALTERNATIVE_EDGE_CUT_OPT: False, ALL_ACTIVE_LAYERS_OPT: False,
                ARCHIVE_NAME: None, EXTRA_LAYERS: None, BACKUP_OPT: False}}
        t = ProcessThread(wx=None, cli={str(board_dir / 'fab_basic.kicad_pcb')!r}, options=opts,
                          openBrowser=False, nonInteractive=True)
        assert t.is_alive() or t.ident is not None
        assert t is not threading.main_thread()
        t.join()
        print(json.dumps(sorted(os.listdir({str(board_dir / 'production')!r}))))
    """)
    out = run_code(rs_python, code, env={"PYTHONPATH": plugin_root})
    assert out.returncode == 0, out.stderr
    assert json.loads(out.stdout.splitlines()[-1]) == [
        "Fab_Fixture_proto_B.zip", "bom.csv", "designators.csv", "netlist.ipc", "positions.csv"]


@pytest.mark.parametrize("case", [c["name"] for c in run_differential.fixture_cases()])
def test_cli_differential(case, official_python, rs_python, plugin_root, tmp_path):
    spec = [c for c in run_differential.fixture_cases() if c["name"] == case][0]
    res, runs = fabdiff.run_case(spec, official_python, rs_python, plugin_root, str(tmp_path))
    ok, verdict = run_differential.evaluate(res, spec.get("expect_failure", False))
    known = run_differential.known_deviation(res)
    assert ok or known, json.dumps(res["comparison"], indent=1, default=str)[:6000]
    if not spec.get("expect_failure"):
        # Every expected artifact exists and the archive is a valid ZIP.
        names = res["artifacts"]["kicad_rs"]
        for suffix in ("bom.csv", "positions.csv", "designators.csv", "netlist.ipc"):
            assert any(n.endswith(suffix) and not n.startswith("zip:") for n in names), (suffix, names)
        assert any(n.endswith(".drl") for n in names) and any(n.endswith("-drl_map.gbr") for n in names)
        assert not runs["kicad_rs"]["failure_logs"]


def test_rules_variant_deltas_and_qualified_names(official_python, rs_python, plugin_root, tmp_path):
    """Exercise the plugin's database position offsets, qualified-name rules
    and nickname fallback with a *test-only* rules file (the pinned rules
    have no offsets). The production rules are never replaced silently: this
    runs a separate copy of the plugin."""
    variant = tmp_path / "variant"
    shutil.copytree(plugin_root, variant)
    (variant / "plugins" / "transformations.csv").write_text(
        '"Regex To Match","Rotation","Delta X","Delta Y"\n'
        '"^Resistor_SMD:R_0402",90,0.25,-0.5\n'   # qualified: matches the full name only
        '"^R_0603_",0,0.1,0.2\n'
        '"^SOIC-",270,-0.3,0.4\n'
        '"^SOT-23",180,0.05,0.05\n'
        '"^R_0402_",45,1,1\n'
    )
    spec = {"name": "rules-variant", "board_dir": os.path.join(FIXTURES, "fab_basic"),
            "board_name": "fab_basic", "args": ["--autoTranslate", "--nonInteractive", "--noBackup"]}
    res, _ = fabdiff.run_case(spec, official_python, rs_python, str(variant), str(tmp_path / "w"))
    files = res["comparison"]["files"]
    for name in ("positions.csv", "bom.csv", "designators.csv"):
        assert files[name]["status"] == "identical", files[name]


def test_malformed_board_is_a_detected_failure(official_python, rs_python, plugin_root, tmp_path):
    bad = tmp_path / "bad"
    bad.mkdir()
    (bad / "bad.kicad_pcb").write_text("(kicad_pcb (version 20241229) (garbage")
    spec = {"name": "malformed", "board_dir": str(bad), "board_name": "bad",
            "args": ["--autoTranslate", "--nonInteractive", "--noBackup"]}
    res, _ = fabdiff.run_case(spec, official_python, rs_python, plugin_root, str(tmp_path / "w"))
    for label in ("official", "kicad_rs"):
        run = res["runs"][label]
        # LoadBoard returns None; the thread dies with a traceback and exit
        # status 0 — only the missing artifacts reveal the failure.
        assert not res["artifacts"][label]
        assert "Traceback" in run["stderr"]


def test_unwritable_output_is_a_detected_failure(official_python, rs_python, plugin_root, tmp_path):
    src = tmp_path / "src"
    shutil.copytree(os.path.join(FIXTURES, "fab_basic"), src)
    (src / "production").write_text("not a directory")
    spec = {"name": "unwritable", "board_dir": str(src), "board_name": "fab_basic",
            "args": ["--autoTranslate", "--nonInteractive", "--noBackup"]}
    res, _ = fabdiff.run_case(spec, official_python, rs_python, plugin_root, str(tmp_path / "w"))
    for label in ("official", "kicad_rs"):
        # Upstream swallows the copy error (exit 0, no log): the harness must
        # detect the absent outputs itself.
        assert res["runs"][label]["returncode"] == 0
        assert res["runs"][label]["out_dir"] is None
    ok, verdict = run_differential.evaluate(res, False)
    assert not ok and "REFERENCE FAILURE" in verdict


def test_api_level_write_failures_match_official(official_python, rs_python, tmp_path):
    code = textwrap.dedent(f"""
        import json, os, pcbnew
        b = pcbnew.LoadBoard({fixture_board('fab_basic')!r})
        missing = {str(tmp_path / 'no' / 'such' / 'dir')!r}
        w = pcbnew.EXCELLON_WRITER(b)
        w.SetOptions(False, False, b.GetDesignSettings().GetAuxOrigin(), False)
        w.SetFormat(True)
        w.SetMapFileFormat(pcbnew.PLOT_FORMAT_GERBER)
        drill = w.CreateDrillandMapFilesSet(missing, True, False)
        ipc = pcbnew.IPC356D_WRITER(b).Write(os.path.join(missing, "n.ipc"))
        print(json.dumps([bool(drill), bool(ipc)]))
    """)
    got = {}
    for label, py in (("official", official_python), ("kicad_rs", rs_python)):
        out = run_code(py, code)
        got[label] = json.loads([l for l in out.stdout.splitlines() if l.startswith("[")][-1])
    # 9.0.2 quirk: without a REPORTER, an uncreatable drill file does not
    # clear the success flag (gendrill_Excellon_writer.cpp:114).
    assert got["kicad_rs"] == got["official"] == [True, False]
