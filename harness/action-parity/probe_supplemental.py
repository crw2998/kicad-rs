#!/usr/bin/env python3
"""Supplemental probe: hunt for MORE distinct RunAction-workable Tier-A actions
(graphics/poly ops, track/via deletes with correct names, generators, zone-dirty)
that the first broad sweep did not cover. Same classification engine as
probe_feasibility.py; results appended to feasibility-results.json under a
board_name suffix so gen_feasibility picks them up.
"""
import os
import sys
import json
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from session import IpcSession  # noqa: E402
import probe_feasibility as pf  # noqa: E402

SUPP = [
    # correct-name deletes/edits on real tracks/vias/zones
    ("common.Interactive.delete", "utrack1", "delete an unlocked track"),
    ("common.Interactive.delete", "uvia1", "delete an unlocked via"),
    ("pcbnew.InteractiveEdit.deleteFull", "utrack1", "deleteFull on a track"),
    ("pcbnew.EditorControl.toggleLock", "utrack1", "toggle-lock a track"),
    ("common.Interactive.duplicate", "utrack1", "duplicate a track"),
    # graphics / polygon operations on shapes
    ("pcbnew.InteractiveEdit.healShapes", "shape2", "heal (join) shapes"),
    ("pcbnew.InteractiveEdit.simplifyPolygons", "shape1", "simplify polygon"),
    ("pcbnew.InteractiveEdit.mergePolygons", "shape2", "merge polygons"),
    ("pcbnew.InteractiveEdit.chamferLines", "shape2", "chamfer lines"),
    ("pcbnew.InteractiveEdit.filletLines", "shape2", "fillet lines"),
    ("pcbnew.InteractiveEdit.dogboneCorners", "shape1", "dogbone corners"),
    ("pcbnew.InteractiveEdit.extendLines", "shape2", "extend lines"),
    ("pcbnew.InteractiveEdit.subtractPolygons", "shape2", "subtract polygons"),
    ("pcbnew.InteractiveEdit.intersectPolygons", "shape2", "intersect polygons"),
    # zone / generator immediate ops
    ("pcbnew.ZoneFiller.zoneFillDirty", "none", "fill only dirty zones"),
    ("pcbnew.Generator.regenerateAll", "none", "rebuild all generators"),
    ("pcbnew.Generator.regenerateSelected", "fp1", "rebuild selected generators"),
    # position-relative / mirror on tracks (different item type)
    ("pcbnew.InteractiveEdit.mirrorHoriontally", "utrack2", "mirror tracks H"),
]


def main():
    board = sys.argv[1] if len(sys.argv) > 1 else \
        "../gui-parity/boards/trailcam_jlc.kicad_pcb"
    board = os.path.abspath(board)
    out = os.path.join(os.path.dirname(__file__), "feasibility-results.json")
    results = []
    s = IpcSession(board)
    s.start()
    board_name = s.board.name + " (supp)"
    RESTART_AFTER = {"opens-dialog", "interactive", "timeout", "busy-before", "wedged"}
    try:
        for action, kind, note in SUPP:
            selfn = pf.make_selector(kind)
            attempt = 0
            while True:
                attempt += 1
                try:
                    res = pf.classify_one(s, action, selfn, 7.0)
                except Exception as e:
                    res = {"status": "probe-exception", "note": repr(e)[:160]}
                needs_restart = res["status"] in ("crash", "wedged") or \
                    (res["status"] in ("probe-exception", "timeout", "busy-before")
                     and s.health() != "ok")
                if needs_restart and attempt <= 2:
                    try:
                        s.close()
                    except Exception:
                        pass
                    time.sleep(1.5)
                    s = IpcSession(board)
                    s.start()
                    continue
                break
            res.update({"action": action, "selector": kind, "desc": note})
            results.append(res)
            print(f"[supp] {res['status']:14s} {action}  (sel={kind}, n={res.get('n_sel','?')})",
                  flush=True)
            if res["status"] in RESTART_AFTER:
                try:
                    s.close()
                except Exception:
                    pass
                time.sleep(1.5)
                s = IpcSession(board)
                s.start()
    finally:
        try:
            s.close()
        except Exception:
            pass
    payload = {"board": board + "#supp", "board_name": board_name,
               "kipy": "0.7.1", "kicad": "9.0.2", "results": results}
    old = json.load(open(out)) if os.path.exists(out) else {"probes": []}
    old.setdefault("probes", [])
    old["probes"] = [p for p in old["probes"] if p["board"] != board + "#supp"] + [payload]
    json.dump(old, open(out, "w"), indent=2)
    counts = {}
    for r in results:
        counts[r["status"]] = counts.get(r["status"], 0) + 1
    print("[supp] counts:", counts, flush=True)


if __name__ == "__main__":
    main()
