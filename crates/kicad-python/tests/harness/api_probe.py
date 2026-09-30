"""API probe: run under either pcbnew (official KiCad 9.0.2 or kicad-rs) and
print a JSON document of the observations the Fabrication Toolkit relies on.

    python api_probe.py BOARD.kicad_pcb

Only public pcbnew API is used, so the two outputs are directly comparable.
"""

import json
import os
import sys

import pcbnew


def vec(v):
    return [int(v[0]), int(v[1])]


def box(b):
    return [b.GetX(), b.GetY(), int(b.GetWidth()), int(b.GetHeight())]


def pads_info(fp):
    out = []
    for p in fp.Pads():
        out.append({
            "number": p.GetNumber(),
            "pos": vec(p.GetPosition()),
            "orient": p.GetOrientation().AsDegrees(),
            "bbox": box(p.GetBoundingBox()),
            "attr": int(p.GetAttribute()),
            "drill": vec(p.GetDrillSize()),
        })
    return out


def pad_union_center(fp):
    pads = fp.Pads()
    if len(pads) == 0:
        return None
    bbox = pads[0].GetBoundingBox()
    for pad in pads:
        bbox.Merge(pad.GetBoundingBox())
    return vec(bbox.GetCenter()) + [int(bbox.GetWidth()), int(bbox.GetHeight())]


FIELD_NAMES = ["Reference", "Value", "Footprint", "Datasheet", "Description", "LCSC", "LCSC Part #",
               "JLCPCB Part", "JLCPCB Part #", "MPN", "dnp", "DNP", "FT Origin", "FT Rotation Offset",
               "FT Position Offset", "Layer Override", "FT Layer Override", "lcsc", "Missing", ""]


def main(path):
    b = pcbnew.LoadBoard(path)
    out = {}
    out["version_major_minor"] = ".".join(pcbnew.GetBuildVersion().split(".")[0:2])
    out["file_name_matches"] = b.GetFileName() == path
    out["units"] = [pcbnew.FromMM(0.1), pcbnew.FromMM(1.23456789), pcbnew.FromMM(-0.0000005),
                    pcbnew.ToMM(1500000), pcbnew.FromMM(2)]

    ds = b.GetDesignSettings()
    out["design_settings"] = {
        "expansion": ds.m_SolderMaskExpansion, "min_width": ds.m_SolderMaskMinWidth,
        "to_copper": ds.m_SolderMaskToCopperClearance, "aux": vec(ds.GetAuxOrigin()),
    }
    # The plugin's mask assignments: m_SolderMaskMargin is not a KiCad 9
    # member (a dynamic attribute on this proxy only).
    ds.m_SolderMaskMargin = 50000
    ds.m_SolderMaskToCopperClearance = 5000
    ds.m_SolderMaskMinWidth = 0
    ds2 = b.GetDesignSettings()
    out["design_settings_after"] = {
        "margin_visible_on_new_proxy": hasattr(ds2, "m_SolderMaskMargin"),
        "expansion": ds2.m_SolderMaskExpansion, "min_width": ds2.m_SolderMaskMinWidth,
        "to_copper": ds2.m_SolderMaskToCopperClearance,
    }

    tb = b.GetTitleBlock()
    out["title_block"] = [tb.GetTitle(), tb.GetDate(), tb.GetRevision(), tb.GetCompany()] + \
                         [tb.GetComment(i) for i in range(9)]
    project = b.GetProject() if hasattr(b, "GetProject") else None
    if project is not None and hasattr(pcbnew, "ExpandTextVars"):
        out["expand"] = [pcbnew.ExpandTextVars(s, project) for s in
                         [tb.GetTitle(), "${VARIANT}", "${PROJECTNAME}", "${NOPE} x", "${VARIANT", "a${}b",
                          "${TITLE}", "${ERC_WARNING_x}"]]

    out["layers"] = {}
    for i in range(pcbnew.PCBNEW_LAYER_ID_START, pcbnew.PCBNEW_LAYER_ID_START + pcbnew.PCB_LAYER_ID_COUNT):
        if b.IsLayerEnabled(i):
            out["layers"][str(i)] = [pcbnew.BOARD.GetStandardLayerName(i), pcbnew.BOARD.GetLayerName(b, i)]
    out["standard_names_all"] = [pcbnew.BOARD.GetStandardLayerName(i) for i in range(0, 128)]
    out["has_GetModules"] = hasattr(b, "GetModules")

    fps = []
    for fp in sorted(b.GetFootprints(), key=lambda f: (f.GetReference(), f.GetPosition()[0], f.GetPosition()[1])):
        fpid = fp.GetFPID()
        rec = {
            "ref": fp.GetReference(), "value": fp.GetValue(),
            "item_name": str(fpid.GetLibItemName()), "nickname": str(fpid.GetLibNickname()),
            "has_GetFootprintName": hasattr(fpid, "GetFootprintName"),
            "attrs": int(fp.GetAttributes()), "dnp": bool(fp.IsDNP()), "layer": int(fp.GetLayer()),
            "pos": vec(fp.GetPosition()), "orient": fp.GetOrientation().AsDegrees(),
            "pads": pads_info(fp), "center": pad_union_center(fp),
            "fields": {},
        }
        for name in FIELD_NAMES:
            has = bool(fp.HasFieldByName(name))
            f = fp.GetFieldByName(name)
            rec["fields"][name] = [has, None if f is None else [f.GetName(), f.GetText()]]
        # The plugin's rotated-footprint path.
        dup = fp.Duplicate()
        dup = pcbnew.Cast_to_FOOTPRINT(dup) if hasattr(pcbnew, "Cast_to_FOOTPRINT") else dup.Cast()
        dup.SetOrientationDegrees(0)
        rec["dup"] = {"pos": vec(dup.GetPosition()), "orient": dup.GetOrientation().AsDegrees(),
                      "pads": pads_info(dup), "center": pad_union_center(dup)}
        rec["orig_after_dup"] = {"pos": vec(fp.GetPosition()), "orient": fp.GetOrientation().AsDegrees(),
                                 "pads": [p["pos"] for p in pads_info(fp)]}
        for angle in (90.0, 37.0, -45.0, 180.0, 400.0):
            d2 = fp.Duplicate()
            d2 = pcbnew.Cast_to_FOOTPRINT(d2) if hasattr(pcbnew, "Cast_to_FOOTPRINT") else d2.Cast()
            d2.SetOrientationDegrees(angle)
            rec[f"rot_{angle}"] = {"orient": d2.GetOrientation().AsDegrees(),
                                   "pads": [[p["pos"], p["orient"], p["bbox"]] for p in pads_info(d2)]}
        fps.append(rec)
    out["footprints"] = fps

    # Wrapper identity: the same items looked up twice compare equal (SWIG
    # compares the underlying C++ pointers); different items do not.
    ident = {}
    for fp in b.GetFootprints():
        ref = fp.GetReference()
        again = [f for f in b.GetFootprints() if f.GetReference() == ref and f.GetPosition() == fp.GetPosition()][0]
        pa, pb = fp.Pads(), again.Pads()
        ident[ref + "@" + str(fp.GetPosition())] = {
            "fp": fp == again,
            "pads_same": [x == y for x, y in zip(pa, pb)],
            "pads_cross": len(pa) > 1 and pa[0] == pb[1],
            "field_same": fp.GetFieldByName("Value") == again.GetFieldByName("Value"),
            "field_cross": fp.GetFieldByName("Value") == again.GetFieldByName("Reference"),
            "pad_parent": len(pa) > 0 and pa[0].GetParentFootprint() == again,
        }
    fps_all = b.GetFootprints()
    out["identity"] = ident
    out["identity_distinct_footprints"] = fps_all[0] == fps_all[1]
    out["footprint_count_after"] = len(b.GetFootprints())

    zones = []
    for z in b.Zones():
        zones.append([z.GetNetname(), z.GetNetCode(), bool(z.IsFilled()), bool(z.GetIsRuleArea())])
    out["zones"] = zones

    # Value types
    bx = pcbnew.BOX2I()
    bx.Merge(pcbnew.BOX2I(pcbnew.VECTOR2I(5, 7), pcbnew.VECTOR2L(3, 3)))
    b2 = pcbnew.BOX2I(pcbnew.VECTOR2I(0, 0), pcbnew.VECTOR2L(10, 10))
    b2.Merge(pcbnew.BOX2I())
    b3 = pcbnew.BOX2I(pcbnew.VECTOR2I(-3, -3), pcbnew.VECTOR2L(5, 7))
    b4 = pcbnew.BOX2I(pcbnew.VECTOR2I(10, 10), pcbnew.VECTOR2L(-4, -6))
    out["box"] = {"uninit_merge": box(bx), "merge_uninit": box(b2), "centre_odd": vec(b3.GetCenter()),
                  "negative_normalized": box(b4), "centre_neg": vec(b4.Centre())}
    angles = []
    for v, u in [(370.0, pcbnew.DEGREES_T), (-10.0, pcbnew.DEGREES_T), (900, pcbnew.TENTHS_OF_A_DEGREE_T),
                 (1.0, pcbnew.RADIANS_T)]:
        a = pcbnew.EDA_ANGLE(v, u)
        n = pcbnew.EDA_ANGLE(v, u)
        n.Normalize()
        n180 = pcbnew.EDA_ANGLE(v, u)
        n180.Normalize180()
        angles.append([a.AsDegrees(), a.AsTenthsOfADegree(), n.AsDegrees(), n180.AsDegrees()])
    out["angles"] = angles
    seq = pcbnew.LSEQ()
    seq.push_back(pcbnew.User_2)
    seq.push_back(pcbnew.Edge_Cuts)
    out["lseq"] = [len(seq), list(seq)]
    print(json.dumps(out, sort_keys=True))


if __name__ == "__main__":
    main(os.path.abspath(sys.argv[1]))
