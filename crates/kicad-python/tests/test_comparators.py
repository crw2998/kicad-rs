"""Adversarial tests for the differential comparators (harness/fabdiff.py).

A comparator that calls two semantically different fabrication files
"geometry-equal" would hide real regressions, so every mutation here that
changes what a fab house would manufacture must be reported as
``different`` (or ``unparseable``), while pure renumbering / volatile
stamps stay equal. Inputs are real KiCad-format files written by the
kicad-rs backend from the fab_basic fixture.
"""

import re
from fractions import Fraction

import pytest

import fabdiff
import pcbnew
from conftest import fixture_board

EQUAL = {"identical", "geometry-equal"}


@pytest.fixture(scope="module")
def samples(tmp_path_factory):
    out = tmp_path_factory.mktemp("samples")
    b = pcbnew.LoadBoard(fixture_board("fab_basic"))
    w = pcbnew.EXCELLON_WRITER(b)
    w.SetOptions(False, False, b.GetDesignSettings().GetAuxOrigin(), False)
    w.SetFormat(True)
    w.SetMapFileFormat(pcbnew.PLOT_FORMAT_GERBER)
    assert w.CreateDrillandMapFilesSet(str(out), True, True)
    pc = pcbnew.PLOT_CONTROLLER(b)
    po = pc.GetPlotOptions()
    po.SetOutputDirectory(str(out))
    po.SetUseGerberProtelExtensions(True)
    po.SetUseGerberX2format(False)
    for layer in (pcbnew.F_Cu, pcbnew.B_Cu):
        pc.SetLayer(layer)
        assert pc.OpenPlotfile(b.GetLayerName(layer), pcbnew.PLOT_FORMAT_GERBER)
        assert pc.PlotLayer()
    pc.ClosePlot()
    files = {p.name: p.read_text() for p in out.iterdir()}
    return {
        "copper": files["fab_basic-F_Cu.gtl"],      # flashes, tracks, apertures, macros
        "fill": files["fab_basic-B_Cu.gbl"],        # G36/G37 regions
        "map": files["fab_basic-PTH-drl_map.gbr"],  # arcs (G02/G03, G75)
        "pth": files["fab_basic-PTH.drl"],          # hits + routed slots
        "npth": files["fab_basic-NPTH.drl"],
    }


def gerber(a, b):
    return fabdiff.compare_gerber(a.encode(), b.encode())["status"]


def excellon(a, b):
    return fabdiff.compare_excellon(a.encode(), b.encode())["status"]


def replace_once(text, old, new):
    assert old in text, old
    return text.replace(old, new, 1)


# --- positive controls ------------------------------------------------------

def test_real_outputs_parse_and_self_compare(samples):
    for name, text in samples.items():
        if name in ("pth", "npth"):
            parsed = fabdiff.parse_excellon(text)
            assert parsed["ops"] and excellon(text, text) == "identical"
        else:
            parsed = fabdiff.parse_gerber(text)
            assert parsed["ops"] and gerber(text, text) == "identical"


def test_volatile_stamps_are_ignored(samples):
    t = re.sub(r"TF\.CreationDate,[^*]*", "TF.CreationDate,1999-01-01T00:00:00+00:00", samples["copper"])
    assert gerber(samples["copper"], t) == "identical"
    d = re.sub(r"date \S+", "date 1999-01-01T00:00:00", samples["pth"])
    assert excellon(samples["pth"], d) == "identical"


def test_stamps_only_differences_in_parsed_path_are_ignored(samples):
    # Force the parsed path (a real geometry-neutral change: aperture
    # renumbering) while the stamps also differ: still geometry-equal.
    t = samples["copper"]
    codes = sorted(set(re.findall(r"%ADD(\d+)", t)), key=int)
    remap = {c: str(int(c) + 500) for c in codes}
    changed = re.sub(r"%ADD(\d+)", lambda m: "%ADD" + remap[m.group(1)], t)
    changed = re.sub(r"^D(\d+)\*$", lambda m: "D" + remap[m.group(1)] + "*", changed, flags=re.M)
    changed = re.sub(r"Pcbnew,[^*]*\*", "Pcbnew,0.0.0-other*", changed)
    changed = re.sub(r"TF\.CreationDate,[^*]*", "TF.CreationDate,1999-01-01T00:00:00+00:00", changed)
    assert gerber(t, changed) == "geometry-equal"


def test_consistent_aperture_renumbering_is_geometry_equal(samples):
    t = samples["copper"]
    codes = sorted(set(re.findall(r"%ADD(\d+)", t)), key=int)
    remap = {c: str(int(c) + 500) for c in codes}
    renumbered = re.sub(r"%ADD(\d+)", lambda m: "%ADD" + remap[m.group(1)], t)
    renumbered = re.sub(r"^D(\d+)\*$", lambda m: "D" + remap[m.group(1)] + "*", renumbered, flags=re.M)
    assert renumbered != t
    assert gerber(t, renumbered) == "geometry-equal"


def test_consistent_tool_renumbering_is_geometry_equal(samples):
    t = samples["pth"]
    renumbered = re.sub(r"^T(\d+)", lambda m: "T" + str(int(m.group(1)) + 40), t, flags=re.M)
    assert renumbered != t
    assert excellon(t, renumbered) == "geometry-equal"


# --- Gerber: units, coordinate interpretation, order, polarity --------------

def test_gerber_units_change_is_different(samples):
    t = samples["copper"]
    assert gerber(t, replace_once(t, "%MOMM*%", "%MOIN*%")) == "different"


def test_gerber_legacy_units_command_is_honoured(samples):
    t = replace_once(samples["copper"], "%MOMM*%", "G70*")
    assert gerber(samples["copper"], t) == "different"
    assert fabdiff.parse_gerber(t)["fs"][-1] == ("MO", "IN")


@pytest.mark.parametrize("fs", ["%FSLAX45Y45*%", "%FSLAX36Y36*%", "%FSTAX46Y46*%", "%FSLAX46Y45*%"])
def test_gerber_format_change_is_different(samples, fs):
    t = samples["copper"]
    changed = replace_once(t, "%FSLAX46Y46*%", fs)
    assert gerber(t, changed) == "different"


def test_gerber_coordinate_interpretation():
    head = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.100000*%\nD10*\n"
    ops = fabdiff.parse_gerber(head + "X1500000Y-2000000D03*\nM02*\n")["ops"]
    assert ops[0][4:6] == (Fraction(1_500_000), Fraction(-2_000_000))       # 1.5 mm, -2 mm in nm
    inch = fabdiff.parse_gerber(head.replace("MOMM", "MOIN") + "X1500000Y0D03*\nM02*\n")["ops"]
    assert inch[0][4] == Fraction(38_100_000)                              # 1.5 in
    trailing = fabdiff.parse_gerber(head.replace("FSLAX46Y46", "FSTAX46Y46") + "X15Y0D03*\nM02*\n")["ops"]
    assert trailing[0][4] == Fraction(1_500_000_000)                       # "15" = 1500 mm


def test_gerber_operation_order_is_preserved(samples):
    t = samples["copper"]
    flashes = re.findall(r"^X-?\d+Y-?\d+D03\*$", t, flags=re.M)
    a, b = flashes[0], flashes[1]
    swapped = t.replace(a, "@@A@@", 1).replace(b, a, 1).replace("@@A@@", b, 1)
    assert swapped != t
    assert gerber(t, swapped) == "different"


def test_gerber_polarity_and_arc_direction_matter(samples):
    assert gerber(samples["fill"], replace_once(samples["fill"], "%LPD*%", "%LPC*%")) == "different"
    m = samples["map"]
    g = "G02" if "G02" in m else "G03"
    flipped = replace_once(m, g, "G03" if g == "G02" else "G02")
    assert gerber(m, flipped) == "different"


def test_gerber_aperture_definition_matters(samples):
    t = samples["copper"]
    m = re.search(r"%ADD(\d+)C,([\d.]+)\*%", t)
    bigger = replace_once(t, m.group(0), f"%ADD{m.group(1)}C,{float(m.group(2)) + 0.01:.6f}*%")
    assert gerber(t, bigger) == "different"


def test_gerber_attribute_change_is_not_equal(samples):
    t = samples["copper"]
    m = re.search(r"G04 #@! TO\.N,([^*]+)\*", t)
    changed = replace_once(t, m.group(0), "G04 #@! TO.N,SOME_OTHER_NET*")
    assert gerber(t, changed) not in EQUAL


@pytest.mark.parametrize("junk", ["G91*\n", "%SRX2Y2I10.0J10.0*%\n", "%IPNEG*%\n", "G55*\n", "%LMX*%\n",
                                  "D999*\n", "X100Y100D04*\n", "garbage-without-terminator"])
def test_gerber_unsupported_commands_are_rejected(samples, junk):
    t = samples["copper"]
    anchor = "G04 Aperture macros list end*\n" if "G04 Aperture macros list end*\n" in t else "%LPD*%\n"
    changed = t.replace(anchor, anchor + junk, 1) if not junk.startswith("garbage") else t + junk
    assert changed != t
    assert gerber(t, changed) == "unparseable"
    with pytest.raises(fabdiff.ParseError):
        fabdiff.parse_gerber(changed)


# --- Excellon: units, interpretation, order, tools, attributes ---------------

def test_excellon_units_change_is_different(samples):
    t = samples["pth"]
    assert excellon(t, replace_once(t, "\nMETRIC\n", "\nINCH\n")) == "different"


def test_excellon_hit_order_is_preserved(samples):
    t = samples["pth"]
    hits = re.findall(r"^X[\d.]+Y[\d.]+$", t, flags=re.M)
    a, b = hits[0], hits[1]
    swapped = t.replace(a, "@@A@@", 1).replace(b, a, 1).replace("@@A@@", b, 1)
    assert swapped != t
    assert excellon(t, swapped) == "different"


def test_excellon_tool_diameter_and_attribute_matter(samples):
    t = samples["pth"]
    m = re.search(r"^T1C([\d.]+)$", t, flags=re.M)
    assert excellon(t, replace_once(t, m.group(0), f"T1C{float(m.group(1)) + 0.05:.3f}")) == "different"
    assert excellon(t, replace_once(t, "Plated,PTH,ViaDrill", "NonPlated,NPTH,ViaDrill")) == "different"
    assert excellon(t, replace_once(t, "TF.FileFunction,Plated", "TF.FileFunction,NonPlated")) == "different"


def test_excellon_slot_route_matters(samples):
    t = samples["pth"]
    m = re.search(r"^G01X([\d.]+)Y([\d.]+)$", t, flags=re.M)
    moved = replace_once(t, m.group(0), f"G01X{m.group(1)}Y{float(m.group(2)) + 0.1:.2f}")
    assert excellon(t, moved) == "different"
    no_plunge = replace_once(t, "\nM15\n", "\n")
    assert excellon(t, no_plunge) == "different"


def test_excellon_coordinate_interpretation():
    template = "M48\n; FORMAT={3:3/ absolute / metric / keep zeros}\nFMAT,2\n@U\nT1C0.300\n%\nG90\nG05\nT1\n@H\nM30\n"

    class _Base:
        @staticmethod
        def format(units, hit):
            return template.replace("@U", units).replace("@H", hit)

    base = _Base
    def hit(units, h):
        return [op for op in fabdiff.parse_excellon(base.format(units=units, hit=h))["ops"] if op[0] == "hit"][0]

    assert hit("METRIC", "X12.5Y-3.0") == ("hit", Fraction(300_000), Fraction(12_500_000), Fraction(-3_000_000))
    # LZ keeps leading zeros (trailing suppressed); TZ keeps trailing zeros.
    assert hit("METRIC,LZ", "X0125Y-003")[2:] == (Fraction(12_500_000), Fraction(-3_000_000))
    assert hit("METRIC,TZ", "X12500Y-3000")[2:] == (Fraction(12_500_000), Fraction(-3_000_000))
    assert hit("INCH", "X1.0Y0.5") == ("hit", Fraction(3, 10) * 25_400_000, Fraction(25_400_000), Fraction(12_700_000))


@pytest.mark.parametrize("junk", ["M99", "G91", "ICI,ON", "X1.0Y1.0Z3.0", "R5X1.0", "T9", "M71X1"])
def test_excellon_unsupported_lines_are_rejected(samples, junk):
    t = samples["pth"]
    changed = replace_once(t, "\nG05\n", f"\nG05\n{junk}\n")
    assert excellon(t, changed) == "unparseable"
    with pytest.raises(fabdiff.ParseError):
        fabdiff.parse_excellon(changed)


def test_implicit_decimal_without_format_is_rejected():
    text = "M48\nMETRIC,LZ\nT1C0.300\n%\nT1\nX0125Y0030\nM30\n"
    with pytest.raises(fabdiff.ParseError, match="without a known format"):
        fabdiff.parse_excellon(text)


def test_unparseable_is_never_a_pass():
    report = {"membership": {"official_only": [], "kicad_rs_only": [], "zip_name": ("a", "a")},
              "files": {"x.gbr": {"status": "unparseable"}}}
    assert not fabdiff.is_pass(report)
