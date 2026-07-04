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
