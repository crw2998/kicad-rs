"""Ownership, identity, value semantics and thread-safety of the kicad-rs
wrappers."""

import threading

import pytest

import pcbnew
from conftest import fixture_board


@pytest.fixture()
def board():
    return pcbnew.LoadBoard(fixture_board("fab_basic"))


def test_removed_footprint_invalidates_its_wrappers(board):
    fps = board.GetFootprints()
    victim = board.FindFootprintByReference("U2")
    keep = board.FindFootprintByReference("U3")
    pads = victim.Pads()
    field = victim.GetFieldByName("LCSC")
    keep_ref, keep_pos = keep.GetReference(), keep.GetPosition()

    board.Remove(victim)

    for call in (victim.GetReference, lambda: pads[0].GetPosition(), field.GetText):
        with pytest.raises(ReferenceError):
            call()
    # Neighbours keep resolving to the same items after the vector shifted.
    assert keep.GetReference() == keep_ref and keep.GetPosition() == keep_pos
    assert len(board.GetFootprints()) == len(fps) - 1
    with pytest.raises(ValueError):
        board.Remove(keep.Duplicate())


def test_wrapper_identity_follows_the_item(board):
    a = board.FindFootprintByReference("U1")
    b = board.FindFootprintByReference("U1")
    assert a == b and hash(a) == hash(b)
    assert a.Pads()[0] == b.Pads()[0] and hash(a.Pads()[0]) == hash(b.Pads()[0])
    assert a.Pads()[0] != b.Pads()[1]
    assert a.GetFieldByName("Value") == b.GetFieldByName("Value")
    assert a.GetFieldByName("Value") != b.GetFieldByName("Reference")
    assert a.Pads()[0].GetParentFootprint() == b
    assert len({p for p in a.Pads() + b.Pads()}) == len(a.Pads())
    dup = a.Duplicate()
    assert dup != a and dup.Pads()[0] != a.Pads()[0]


def test_duplicate_is_independent(board):
    fp = board.FindFootprintByReference("R5")
    before = (fp.GetPosition(), fp.GetOrientationDegrees(), [p.GetPosition() for p in fp.Pads()])
    dup = pcbnew.Cast_to_FOOTPRINT(fp.Duplicate())
    dup.SetOrientationDegrees(0)
    dup.SetPosition(pcbnew.VECTOR2I(0, 0))
    assert (fp.GetPosition(), fp.GetOrientationDegrees(), [p.GetPosition() for p in fp.Pads()]) == before
    assert dup.GetBoard() == board          # BOARD_ITEM::Duplicate keeps the parent
    assert dup not in board.GetFootprints()  # ... but is not in its list
    n = len(board.GetFootprints())
    board.Add(dup)
    assert len(board.GetFootprints()) == n + 1
    assert dup in board.GetFootprints()     # the same wrapper now refers to the board item
    dup.SetReference("R99")
    assert board.FindFootprintByReference("R99") is not None


def test_design_settings_are_a_live_view_with_swig_attribute_semantics(board):
    a = board.GetDesignSettings()
    b = board.GetDesignSettings()
    a.m_SolderMaskMinWidth = 12345
    assert b.m_SolderMaskMinWidth == 12345
    a.m_SolderMaskMargin = 50000  # not a KiCad 9 member: proxy-local only
    assert not hasattr(board.GetDesignSettings(), "m_SolderMaskMargin")
    original = board.GetDesignSettings()
    settings = board.GetDesignSettings()
    settings.m_SolderMaskToCopperClearance = 5000
    settings = original  # rebinding a local restores nothing (plugin behaviour)
    assert board.GetDesignSettings().m_SolderMaskToCopperClearance == 5000


def test_value_types_are_detached(board):
    fp = board.FindFootprintByReference("U1")
    pos = fp.GetPosition()
    pos.x += 1000
    assert fp.GetPosition() != pos
    pad = fp.Pads()[0]
    bb = pad.GetBoundingBox()
    bb.Merge(pcbnew.BOX2I(pcbnew.VECTOR2I(0, 0), pcbnew.VECTOR2L(1, 1)))
    assert pad.GetBoundingBox() != bb
    angle = fp.GetOrientation()
    angle.Normalize180()
    assert fp.GetOrientation().AsDegrees() == fp.GetOrientationDegrees()


def test_title_block_is_live(board):
    tb = board.GetTitleBlock()
    tb.SetRevision("Z")
    assert board.GetTitleBlock().GetRevision() == "Z"
    assert tb.GetComment(42) == ""


def test_concurrent_reads_and_plots_from_threads(board, tmp_path):
    refs = [fp.GetReference() for fp in board.GetFootprints()]
    serial = {r: [p.GetBoundingBox().GetCenter().Get() for p in board.FindFootprintByReference(r).Pads()]
              for r in refs}
    errors, results = [], {}

    def reader(k):
        try:
            for _ in range(5):
                for r in refs:
                    fp = board.FindFootprintByReference(r)
                    got = [p.GetBoundingBox().GetCenter().Get() for p in fp.Pads()]
                    assert got == serial[r]
            results[k] = True
        except Exception as e:  # noqa: BLE001
            errors.append(e)

    def plotter(k):
        try:
            pc = pcbnew.PLOT_CONTROLLER(board)
            po = pc.GetPlotOptions()
            po.SetOutputDirectory(str(tmp_path / f"t{k}"))
            po.SetUseGerberProtelExtensions(True)
            for layer in (pcbnew.F_Cu, pcbnew.B_Cu, pcbnew.F_Mask):
                pc.SetLayer(layer)
                assert pc.OpenPlotfile(board.GetLayerName(layer), pcbnew.PLOT_FORMAT_GERBER, "")
                assert pc.PlotLayer()
            pc.ClosePlot()
            results[f"p{k}"] = True
        except Exception as e:  # noqa: BLE001
            errors.append(e)

    threads = [threading.Thread(target=reader, args=(i,)) for i in range(3)]
    threads += [threading.Thread(target=plotter, args=(i,)) for i in range(2)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert not errors, errors
    assert len(results) == 5
    outs = [sorted(p.name for p in (tmp_path / f"t{k}").iterdir()) for k in range(2)]
    assert outs[0] == outs[1] and len(outs[0]) == 3
    first = [(tmp_path / "t0" / n).read_text().splitlines() for n in outs[0]]
    second = [(tmp_path / "t1" / n).read_text().splitlines() for n in outs[0]]
    strip = lambda ls: [l for l in ls if "CreationDate" not in l]  # noqa: E731
    assert [strip(x) for x in first] == [strip(x) for x in second]


def test_plot_write_failure_raises(board, tmp_path):
    blocker = tmp_path / "file"
    blocker.write_text("x")
    pc = pcbnew.PLOT_CONTROLLER(board)
    pc.GetPlotOptions().SetOutputDirectory(str(blocker / "sub"))
    pc.SetLayer(pcbnew.F_Cu)
    assert pc.OpenPlotfile("F_Cu", pcbnew.PLOT_FORMAT_GERBER, "") is False
    assert pc.PlotLayer() is False
