#!/usr/bin/env python3
"""Generate the scenario JSON families (scenarios/smoke, scenarios/m1-basic).

Run after editing to regenerate; the generated JSONs are committed so captures do not
depend on running this. Naming: <backend>-aa<mode>-<view>[-<theme>].json

Backends: gl (canvas_type=1, OpenGL via llvmpipe), ca (canvas_type=2, Cairo).
AA: aa0 = off for both backends. aa2 = "AA on": for GL mode 2 (High Quality
supersampling, the KiCad 9 shipped default), for Cairo mode 2 (Good). Note the KiCad 9
shipped default for Cairo is 0 (None); we use mode 2 so the Cairo AA axis is not a no-op.
"""

import json
import os

ROOT = os.path.dirname(os.path.abspath(__file__))

# LSET::FmtHex strings (MSB-first, 128 bits): F.Cu = bit0, B.Cu = bit2
ALL_LAYERS = "ffffffff_ffffffff_ffffffff_ffffffff"
FCU_ONLY = "00000000_00000000_00000000_00000001"
BCU_ONLY = "00000000_00000000_00000000_00000004"

BACKENDS = {"gl": 1, "ca": 2}


def base(backend, aa):
    s = {
        "pcbnew": {"graphics": {"canvas_type": BACKENDS[backend]}},
        "kicad_common": {"graphics": {
            "opengl_antialiasing_mode": 0 if aa == 0 else 2,
            "cairo_antialiasing_mode": 0 if aa == 0 else 2,
        }},
        "hotkeys": ["Home"],
    }
    return s


def write(dirname, name, s):
    s["name"] = name
    path = os.path.join(ROOT, "scenarios", dirname, name + ".json")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    # stable key order for stable scenario hashes
    ordered = {k: s[k] for k in sorted(s)}
    with open(path, "w") as f:
        json.dump(ordered, f, indent=2)
        f.write("\n")


def merge(a, b):
    for k, v in b.items():
        if isinstance(v, dict) and isinstance(a.get(k), dict):
            merge(a[k], v)
        else:
            a[k] = v
    return a


# ---------------------------------------------------------------- smoke (20)
# {gl,ca} x {aa0,aa2} x {fit, fcu, bcu, cls, grid}
SMOKE_VIEWS = {
    "fit": {"description": "all layers, zoom-to-fit, default theme, grid dots"},
    "fcu": {
        "description": "F.Cu only visible, active layer F.Cu, zoom-to-fit",
        "prl": {"board": {"visible_layers": FCU_ONLY, "active_layer": 0}},
    },
    "bcu": {
        "description": "B.Cu only visible, active layer B.Cu, zoom-to-fit",
        "prl": {"board": {"visible_layers": BCU_ONLY, "active_layer": 2}},
    },
    "cls": {
        "description": "all layers, zoom-to-fit, classic theme",
        "theme": {"file": "_builtin_classic"},
    },
    "grid": {
        "description": "all layers, zoom-to-fit, default theme, grid lines",
        "pcbnew": {"window": {"grid": {"style": 1}}},
    },
}

for backend in BACKENDS:
    for aa in (0, 2):
        for view, delta in SMOKE_VIEWS.items():
            s = merge(base(backend, aa), json.loads(json.dumps(delta)))
            s["description"] = f"[smoke {backend} aa{aa}] " + s["description"]
            write("smoke", f"{backend}-aa{aa}-{view}", s)

# ------------------------------------------------------------- m1-basic (24)
# {gl,ca} x {aa0,aa2} x {fit,fcu,bcu} x {def,cls}
# All m1 scenarios hide not-yet-ported features: drawing sheet, ratsnest,
# net names, pad numbers; grid ON (dots); cursor parked outside canvas (rig default).
M1_BASE = {
    "pcbnew": {"pcb_display": {
        "net_names_mode": 0,
        "pad_numbers": False,
        "ratsnest_global": False,
        "show_page_borders": False,
    }},
    "visible_items_remove": ["drawing_sheet", "ratsnest"],
}
M1_VIEWS = {
    "fit": {"description": "all layers, zoom-to-fit"},
    "fcu": {
        "description": "F.Cu only, active F.Cu, zoom-to-fit",
        "prl": {"board": {"visible_layers": FCU_ONLY, "active_layer": 0}},
    },
    "bcu": {
        "description": "B.Cu only, active B.Cu, zoom-to-fit",
        "prl": {"board": {"visible_layers": BCU_ONLY, "active_layer": 2}},
    },
}
M1_THEMES = {"def": None, "cls": {"file": "_builtin_classic"}}

for backend in BACKENDS:
    for aa in (0, 2):
        for view, vdelta in M1_VIEWS.items():
            for tname, theme in M1_THEMES.items():
                s = merge(base(backend, aa), json.loads(json.dumps(M1_BASE)))
                s = merge(s, json.loads(json.dumps(vdelta)))
                if theme:
                    s["theme"] = theme
                s["description"] = (f"[m1-basic {backend} aa{aa} {tname}] unported features "
                                    f"hidden; {s['description']}")
                write("m1-basic", f"{backend}-aa{aa}-{view}-{tname}", s)

# ------------------------------------------------- noise-floor (4) + layers (8)
# M0 noise-floor study (gui-plan.md §1 T2): identical display config to the
# m1-basic "def" scenarios (net names / pad numbers / ratsnest / sheet hidden,
# grid on dots, default theme). fit runs across boards-nf.json; the fcu/bcu
# views (scenarios/noise-floor-layers) run across boards-nf-layers.json only.
# Compared GL-vs-Cairo per (board, view, aa) to derive thresholds.json.
for backend in BACKENDS:
    for aa in (0, 2):
        for view, vdelta in M1_VIEWS.items():
            s = merge(base(backend, aa), json.loads(json.dumps(M1_BASE)))
            s = merge(s, json.loads(json.dumps(vdelta)))
            s["description"] = (f"[noise-floor {backend} aa{aa}] unported features "
                                f"hidden; {s['description']}")
            dirname = "noise-floor" if view == "fit" else "noise-floor-layers"
            write(dirname, f"{backend}-aa{aa}-{view}", s)

print("smoke:", len(os.listdir(os.path.join(ROOT, "scenarios", "smoke"))))
print("m1-basic:", len(os.listdir(os.path.join(ROOT, "scenarios", "m1-basic"))))
print("noise-floor:", len(os.listdir(os.path.join(ROOT, "scenarios", "noise-floor"))))
print("noise-floor-layers:", len(os.listdir(os.path.join(ROOT, "scenarios", "noise-floor-layers"))))

# ============================================================== M2 (display parity)
# Full M2 scenario matrix (gui-plan.md §6 M2). Each family = a set of display
# variants x a per-family board subset (boards-m2/<family>.json, generated here
# from boards-m2.json). Capture policy per cell (see README "M2 families"):
#   T1: ca-aa0-<variant> for EVERY (variant, board) cell.
#   T2: ca-aa2-<variant> AND gl-aa2-<variant> for the family's t2 board subset
#       (>= 40% of the family boards; m2-core: 100%).
# This block also emits m2-matrix.json (the machine-readable cell index the M2
# keystone runner consumes) and the ordered run-set.py invocation plan.

# extra LSET::FmtHex masks (bit = PCB_LAYER_ID: In1.Cu=4, In2.Cu=6, B.Cu=2)
IN1_ONLY = "00000000_00000000_00000000_00000010"
IN2_ONLY = "00000000_00000000_00000000_00000040"
CU_NOT_FCU = "00000000_00000000_00000000_00005554"  # B.Cu + In1..In6.Cu, F.Cu + non-copper hidden

# Deliberate strong colors for net/netclass color scenarios. net_colors keys are
# exact net names; entries for nets a board does not have are ignored (verified
# net_settings.cpp: colors keyed by name, resolved to netcodes at load).
NET_COLORS = {
    "GND": "rgb(255, 38, 38)",
    "VCC": "rgb(38, 115, 255)",
    "+3V3": "rgb(38, 115, 255)",
    "+5V": "rgb(38, 115, 255)",
    "+12V": "rgb(255, 153, 0)",
    "-12V": "rgb(255, 0, 255)",
    "CAM_PCLK": "rgb(0, 255, 234)",
    "/NET1": "rgb(0, 255, 106)",
    "Net-(R1-Pad2)": "rgb(0, 255, 106)",
    "Net-(D18-1)": "rgb(0, 255, 106)",
    "Net-(P3-P1)": "rgb(0, 255, 106)",
}
# Netclass colors: the Default class pcb_color is IGNORED by the painter
# (NETCLASS::HasPcbColor() returns false for the default class -- netclass.h:185),
# so color assignment must go through named classes + netclass_patterns.
# NOTE every class entry MUST carry "priority": 9.0.2's readNetClass does an
# UNGUARDED entry["priority"] (git show 9.0.2:common/project/net_settings.cpp,
# "int priority = entry[\"priority\"];") -- one class without it throws and
# silently aborts loading of ALL netclasses (observed: no colors applied).
NETCLASS_PRO = {"net_settings": {
    "classes": [
        {"name": "Default", "priority": -1},
        {"name": "PWR", "priority": 0, "pcb_color": "rgb(0, 224, 80)"},
        {"name": "SIG", "priority": 1, "pcb_color": "rgb(255, 0, 255)"},
    ],
    "netclass_patterns": [
        {"pattern": "GND", "netclass": "PWR"},
        {"pattern": "VCC", "netclass": "PWR"},
        {"pattern": "+*", "netclass": "PWR"},
        {"pattern": "Net-*", "netclass": "SIG"},
        {"pattern": "/*", "netclass": "SIG"},
        {"pattern": "CAM_*", "netclass": "SIG"},
    ],
}}

CURSOR_POINT = [678, 620]  # canvas center, screen px (rig canvas_key_point)

# family -> {variants: {vname: scenario-delta}, base: shared delta,
#            boards: [names], t2: [names], desc}
# M2_FOCUS = M1_BASE: netnames/pad numbers/ratsnest/sheet off, grid dots on --
# each family then re-enables exactly the feature under test.
M2_FAMILIES = {
    "core": {
        "desc": "everything-on default view over the FULL corpus (template defaults: "
                "netnames+pad numbers+ratsnest+sheet visible, LOD applies)",
        "base": {},
        "variants": {
            "fit": {"description": "all layers, zoom-to-fit, default display"},
            "fcu": {"description": "F.Cu only, active F.Cu, default display",
                    "prl": {"board": {"visible_layers": FCU_ONLY, "active_layer": 0}}},
        },
        "boards": "ALL", "t2": "ALL", "t2_variants": ["fit"],
    },
    "netnames": {
        "desc": "net name + pad number rendering (LOD-gated; small boards whose fit "
                "zoom is inside the LOD threshold -- visually verified)",
        "base": {"pcbnew": {"pcb_display": {"ratsnest_global": False,
                                            "show_page_borders": False}},
                 "visible_items_remove": ["drawing_sheet", "ratsnest"]},
        "variants": {
            "nn-all": {"description": "netnames on pads+tracks+vias (mode 3) + pad numbers",
                       "pcbnew": {"pcb_display": {"net_names_mode": 3, "pad_numbers": True}}},
            "nn-pads": {"description": "netnames on pads only (mode 1) + pad numbers",
                        "pcbnew": {"pcb_display": {"net_names_mode": 1, "pad_numbers": True}}},
            "nn-tracks": {"description": "netnames on tracks/vias only (mode 2), pad numbers off",
                          "pcbnew": {"pcb_display": {"net_names_mode": 2, "pad_numbers": False}}},
            "nn-fcu": {"description": "netnames+pad numbers, F.Cu-only view (track+pad+via labels on one layer)",
                       "pcbnew": {"pcb_display": {"net_names_mode": 3, "pad_numbers": True}},
                       "prl": {"board": {"visible_layers": FCU_ONLY, "active_layer": 0}}},
        },
        "boards": ["test_pads_inside_pads", "unconnected-netnames", "multinetclasses_drc",
                   "ecc83-pp", "custom_pads_test", "trailcam_jlc"],
        "t2": ["test_pads_inside_pads", "multinetclasses_drc", "trailcam_jlc"],
    },
    "netcolors": {
        "desc": "per-net and per-netclass color overrides ('pro' scenario delta -> "
                ".kicad_pro net_settings; prl board.net_color_mode 0 off/1 ratsnest/2 all)",
        "base": {"pcbnew": {"pcb_display": {"net_names_mode": 0, "pad_numbers": False,
                                            "ratsnest_global": False,
                                            "show_page_borders": False}},
                 "visible_items_remove": ["drawing_sheet", "ratsnest"]},
        "variants": {
            "nc-all-net": {"description": "per-net colors (net_settings.net_colors), mode ALL",
                           "prl": {"board": {"net_color_mode": 2}},
                           "pro": {"net_settings": {"net_colors": NET_COLORS}}},
            "nc-all-class": {"description": "netclass pcb_colors via netclass_patterns, mode ALL",
                             "prl": {"board": {"net_color_mode": 2}},
                             "pro": NETCLASS_PRO},
            "nc-rats": {"description": "per-net colors, mode RATSNEST (colors only on ratsnest lines)",
                        "prl": {"board": {"net_color_mode": 1}},
                        "pro": {"net_settings": {"net_colors": NET_COLORS}},
                        "pcbnew": {"pcb_display": {"ratsnest_global": True}},
                        "visible_items_remove": ["drawing_sheet"]},
        },
        "boards": ["trailcam_jlc", "StickHub", "interf_u", "multichannel_mixer-unrouted",
                   "multinetclasses_drc", "ecc83-pp"],
        "t2": ["trailcam_jlc", "StickHub", "multichannel_mixer-unrouted"],
    },
    "hicontrast": {
        "desc": "high-contrast DIMMED(1)/HIDDEN(2) modes (prl board.high_contrast_mode) "
                "with F.Cu/B.Cu active, all layers visible",
        "base": M1_BASE,
        "variants": {
            "hc-dim-fcu": {"description": "dimmed, active F.Cu",
                           "prl": {"board": {"high_contrast_mode": 1, "active_layer": 0}}},
            "hc-dim-bcu": {"description": "dimmed, active B.Cu",
                           "prl": {"board": {"high_contrast_mode": 1, "active_layer": 2}}},
            "hc-hide-fcu": {"description": "hidden, active F.Cu",
                            "prl": {"board": {"high_contrast_mode": 2, "active_layer": 0}}},
            "hc-hide-bcu": {"description": "hidden, active B.Cu",
                            "prl": {"board": {"high_contrast_mode": 2, "active_layer": 2}}},
        },
        "boards": ["StickHub", "trailcam_jlc", "interf_u",
                   "kit-dev-coldfire-xilinx_5213", "One-Air-Max"],
        "t2": ["StickHub", "kit-dev-coldfire-xilinx_5213"],
    },
    "zonemodes": {
        "desc": "zone display modes (prl board.zone_display_mode: 1 outline, "
                "2 fracture borders, 3 triangulation) on zone-heavy boards",
        "base": M1_BASE,
        "variants": {
            "zd-outline": {"description": "zones as outline+hatch only",
                           "prl": {"board": {"zone_display_mode": 1}}},
            "zd-fracture": {"description": "zone fills with fracture borders",
                            "prl": {"board": {"zone_display_mode": 2}}},
            "zd-tri": {"description": "zone fills as triangulation",
                       "prl": {"board": {"zone_display_mode": 3}}},
        },
        "boards": ["flat_hierarchy", "complex_hierarchy", "bad_triangulation_case",
                   "issue23515", "RoyalBlue54L-Feather-dejavu"],
        "t2": ["flat_hierarchy", "bad_triangulation_case"],
    },
    "sheet": {
        "desc": "drawing sheet visible (builtin default sheet; sheet-wks additionally "
                "copies the project's custom .kicad_wks -- interf_u only)",
        "base": {"pcbnew": {"pcb_display": {"net_names_mode": 0, "pad_numbers": False,
                                            "ratsnest_global": False,
                                            "show_page_borders": True}},
                 "visible_items_remove": ["ratsnest"]},
        "variants": {
            # pcbnew "Zoom to Fit" (Home) deliberately EXCLUDES the page/sheet
            # (PCB_BASE_FRAME::GetDocumentExtents, pcb_base_frame.cpp:624), so the
            # sheet frame/title block sit outside the fit view. Zoom out 3 steps
            # (x1.3 each, cursor-centered = canvas center = view center ->
            # deterministic; common_tools.cpp:258) to bring the sheet in frame.
            "sheet-def": {"description": "builtin default drawing sheet visible, fit + 3x zoom-out",
                          "hotkeys": ["Home", "F2", "F2", "F2"]},
        },
        "boards": ["interf_u", "pic_programmer", "tinytapeout-demo", "stonehenge", "ecc83-pp"],
        "t2": ["interf_u", "tinytapeout-demo"],
    },
    "sheetwks": {
        "desc": "custom project drawing sheet (interf_u pagelayout_logo.kicad_wks, "
                "copied via scenario copy_wks)",
        "base": {"pcbnew": {"pcb_display": {"net_names_mode": 0, "pad_numbers": False,
                                            "ratsnest_global": False,
                                            "show_page_borders": True}},
                 "visible_items_remove": ["ratsnest"]},
        "variants": {
            "sheet-wks": {"description": "custom .kicad_wks drawing sheet, fit + 3x zoom-out",
                          "copy_wks": True,
                          "hotkeys": ["Home", "F2", "F2", "F2"]},
        },
        "boards": ["interf_u"],
        "t2": ["interf_u"],
    },
    "ratsnest": {
        "desc": "ratsnest on unrouted/partially-routed boards; straight vs curved "
                "(pcbnew pcb_display.ratsnest_curved)",
        "base": {"pcbnew": {"pcb_display": {"net_names_mode": 0, "pad_numbers": False,
                                            "ratsnest_global": True,
                                            "show_page_borders": False}},
                 "visible_items_remove": ["drawing_sheet"]},
        "variants": {
            "rn-line": {"description": "straight-line ratsnest",
                        "pcbnew": {"pcb_display": {"ratsnest_curved": False}}},
            "rn-curved": {"description": "curved ratsnest",
                          "pcbnew": {"pcb_display": {"ratsnest_curved": True}}},
        },
        "boards": ["multichannel_mixer-unrouted", "trailcam_partial", "trailcam_base",
                   "unconnected-netnames", "multinetclasses_drc"],
        "t2": ["multichannel_mixer-unrouted", "trailcam_partial"],
    },
    "flip": {
        "desc": "flip-board view (pcbnew.Control.flipBoard has no default hotkey; "
                "bound to F9 via scenario user_hotkeys, then zoom-to-fit)",
        "base": M1_BASE,
        "variants": {
            "fb-fit": {"description": "flipped board view, zoom-to-fit",
                       "user_hotkeys": {"pcbnew.Control.flipBoard": "F9"},
                       "hotkeys": ["F9", "Home"]},
        },
        "boards": ["trailcam_jlc", "StickHub", "tinytapeout-demo", "interf_u"],
        "t2": ["trailcam_jlc", "tinytapeout-demo"],
    },
    "gridcursor": {
        "desc": "grid styles (window.grid.style 0 dots/1 lines/2 small cross), grid "
                "off, axes; crosshair cursor parked INSIDE the canvas at a fixed "
                "point (scenario mouse_end) in small-cross and full-window styles",
        "base": M1_BASE,
        "variants": {
            "gr-lines": {"description": "grid style lines",
                         "pcbnew": {"window": {"grid": {"style": 1}}}},
            "gr-cross": {"description": "grid style small crosses",
                         "pcbnew": {"window": {"grid": {"style": 2}}}},
            "gr-off": {"description": "grid hidden",
                       "pcbnew": {"window": {"grid": {"show": False}}}},
            "gr-axes": {"description": "grid dots + origin axes",
                        "pcbnew": {"window": {"grid": {"axes_enabled": True}}}},
            "cur-small": {"description": "small-cross crosshair at fixed canvas point",
                          "pcbnew": {"window": {"cursor": {"always_show_cursor": True,
                                                           "fullscreen_cursor": False}}},
                          "mouse_end": CURSOR_POINT},
            "cur-full": {"description": "full-window crosshair at fixed canvas point",
                         "pcbnew": {"window": {"cursor": {"always_show_cursor": True,
                                                          "fullscreen_cursor": True}}},
                         "mouse_end": CURSOR_POINT},
        },
        "boards": ["interf_u", "trailcam_jlc", "custom_pads_test"],
        "t2": ["interf_u", "trailcam_jlc"],
    },
    "layers": {
        "desc": "inner-layer views on 4+ layer boards (In1.Cu=4, In2.Cu=6), copper "
                "subset visibility, active-inner promotion, inner high-contrast",
        "base": M1_BASE,
        "variants": {
            "ly-in1": {"description": "In1.Cu only visible + active",
                       "prl": {"board": {"visible_layers": IN1_ONLY, "active_layer": 4}}},
            "ly-in2": {"description": "In2.Cu only visible + active",
                       "prl": {"board": {"visible_layers": IN2_ONLY, "active_layer": 6}}},
            "ly-cusub": {"description": "copper subset: all copper except F.Cu, active B.Cu",
                         "prl": {"board": {"visible_layers": CU_NOT_FCU, "active_layer": 2}}},
            "ly-act-in1": {"description": "all layers visible, active In1.Cu (top-layer promotion)",
                           "prl": {"board": {"active_layer": 4}}},
            "ly-hc-dim-in1": {"description": "all visible, active In1.Cu, high-contrast dimmed",
                              "prl": {"board": {"active_layer": 4, "high_contrast_mode": 1}}},
            "ly-hc-hide-in1": {"description": "all visible, active In1.Cu, high-contrast hidden",
                               "prl": {"board": {"active_layer": 4, "high_contrast_mode": 2}}},
        },
        "boards": ["kit-dev-coldfire-xilinx_5213", "tinytapeout-demo",
                   "padstacks_complex", "RoyalBlue54L-Feather-dejavu"],
        "t2": ["kit-dev-coldfire-xilinx_5213", "padstacks_complex"],
    },
}

M2_COMBOS = {"t1": [("ca", 0)], "t2": [("ca", 2), ("gl", 2)]}

corpus = json.load(open(os.path.join(ROOT, "boards-m2.json")))["boards"]
by_name = {b["name"]: b for b in corpus}

matrix = {"_doc": "M2 display-parity cell index (generated by gen-scenarios.py; do not "
                  "hand-edit). One entry per (family, variant, board) cell. t1_ref = "
                  "ca-aa0 capture (strict-geometry gate); t2_refs = ca-aa2/gl-aa2 pair "
                  "(perceptual gate) present only for the family's t2 board subset. "
                  "Ref paths are relative to harness/gui-parity/.",
          "corpus": "boards-m2.json", "families": {}, "cells": [], "runs": []}

os.makedirs(os.path.join(ROOT, "boards-m2"), exist_ok=True)
for fam, spec in M2_FAMILIES.items():
    fam_dir = f"m2-{fam}"
    board_names = [b["name"] for b in corpus] if spec["boards"] == "ALL" else spec["boards"]
    t2_names = board_names if spec["t2"] == "ALL" else spec["t2"]
    for n in board_names:
        assert n in by_name, f"{fam}: unknown board {n}"
    # per-family board files (t1 = all family boards, t2 = the aa2 subset)
    for suffix, names in (("", board_names), ("-t2", t2_names)):
        with open(os.path.join(ROOT, "boards-m2", f"{fam}{suffix}.json"), "w") as f:
            json.dump({"_doc": f"m2-{fam}{suffix or ' (t1)'} boards (generated)",
                       "boards": [by_name[n] for n in names]}, f, indent=2)
            f.write("\n")

    t2_variants = spec.get("t2_variants", list(spec["variants"]))
    for vname, vdelta in spec["variants"].items():
        for tier, combos in M2_COMBOS.items():
            for backend, aa in combos:
                if tier == "t2" and vname not in t2_variants:
                    continue
                s = merge(base(backend, aa), json.loads(json.dumps(spec["base"])))
                s = merge(s, json.loads(json.dumps(vdelta)))
                s["description"] = (f"[m2-{fam} {backend} aa{aa}] " +
                                    vdelta.get("description", vname))
                write(fam_dir, f"{backend}-aa{aa}-{vname}", s)

    matrix["families"][fam] = {
        "dir": f"scenarios/{fam_dir}", "desc": spec["desc"],
        "boards": board_names, "t2_boards": t2_names, "t2_variants": t2_variants,
        "policy": f"T1 ca-aa0 x all {len(board_names)} boards; T2 ca-aa2+gl-aa2 x "
                  f"{len(t2_names)} boards ({round(100 * len(t2_names) / len(board_names))}%)"
                  + (f" for variants {t2_variants}" if t2_variants != list(spec["variants"]) else ""),
    }
    for vname in spec["variants"]:
        for bname in board_names:
            cell = {"family": fam, "variant": vname, "board": bname,
                    "board_path": by_name[bname]["path"],
                    "t1_ref": f"refs/{fam_dir}/ca-aa0-{vname}/{bname}.png",
                    "t2_refs": None}
            if bname in t2_names and vname in t2_variants:
                cell["t2_refs"] = {"ca": f"refs/{fam_dir}/ca-aa2-{vname}/{bname}.png",
                                   "gl": f"refs/{fam_dir}/gl-aa2-{vname}/{bname}.png"}
            matrix["cells"].append(cell)
    matrix["runs"] += [
        {"cmd": f"python3 run-set.py --scenarios scenarios/{fam_dir} --filter 'ca-aa0-*' "
                f"--boards boards-m2/{fam}.json --out refs/{fam_dir}"},
        {"cmd": f"python3 run-set.py --scenarios scenarios/{fam_dir} --filter '*-aa2-*' "
                f"--boards boards-m2/{fam}-t2.json --out refs/{fam_dir}"},
    ]

n_t1 = len(matrix["cells"])
n_t2 = sum(1 for c in matrix["cells"] if c["t2_refs"])
matrix["counts"] = {"cells": n_t1, "t2_cells": n_t2, "captures": n_t1 + 2 * n_t2}
with open(os.path.join(ROOT, "m2-matrix.json"), "w") as f:
    json.dump(matrix, f, indent=2)
    f.write("\n")
print(f"m2: {len(M2_FAMILIES)} families, {n_t1} cells ({n_t2} with T2 pairs), "
      f"{n_t1 + 2 * n_t2} captures -> m2-matrix.json")
