#!/usr/bin/env python3
"""Feasibility probe: empirically classify what the IPC RunAction route can drive
headlessly on pcbnew 9.0.2 under Xvfb.

For each (action, selection) probe it records one of:
  works           RAS_OK + the board text changed (undoable mutation)
  no-op           RAS_OK but board unchanged and frame still API-ready
                  (action ran but did nothing for this selection / needs params)
  needs-selection like no-op, but flagged where a selection is clearly required
  interactive     RAS_OK, board unchanged, frame now AS_BUSY -> an interactive
                  tool activated and is waiting for canvas events (needs pointer)
  opens-dialog    a modal dialog window appeared -> blocks headless; N/A
  invalid         RAS_INVALID (action not available for the board frame)
  crash           pcbnew died
  timeout         blocked with no detected dialog (hard hang)

Runs many probes in ONE session, undo-resetting between them; restarts the
session on crash/wedge and continues. Writes feasibility-results.json.
"""

import os
import sys
import json
import time
import argparse

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from session import IpcSession  # noqa: E402


# ---- selection helpers ---------------------------------------------------

def _unlocked_fps(s, n):
    fps = [fp for fp in s.board.get_footprints() if not fp.locked]
    return fps[:n]


def _pads_of_first_fp(s, n):
    for fp in s.board.get_footprints():
        pads = fp.pads if not callable(getattr(fp, "pads", None)) else fp.pads()
        pads = list(pads)
        if len(pads) >= n:
            return pads[:n]
    return []


def make_selector(kind):
    def sel(s):
        s.clear_selection()
        if kind == "none":
            return []
        if kind.startswith("utrack"):  # unlocked tracks
            n = int(kind[6:]) if kind[6:] else 1
            items = [t for t in s.board.get_tracks()
                     if not getattr(t, "locked", False)][:n]
            if items:
                s.board.add_to_selection(items)
            return items
        if kind.startswith("uvia"):  # unlocked vias
            n = int(kind[4:]) if kind[4:] else 1
            items = [t for t in s.board.get_vias()
                     if not getattr(t, "locked", False)][:n]
            if items:
                s.board.add_to_selection(items)
            return items
        if kind.startswith("fp"):
            n = int(kind[2:]) if kind[2:] else 1
            items = _unlocked_fps(s, n)
        elif kind.startswith("track"):
            n = int(kind[5:]) if kind[5:] else 1
            items = list(s.board.get_tracks())[:n]
        elif kind.startswith("via"):
            n = int(kind[3:]) if kind[3:] else 1
            items = list(s.board.get_vias())[:n]
        elif kind.startswith("zone"):
            n = int(kind[4:]) if kind[4:] else 1
            items = list(s.board.get_zones())[:n]
        elif kind.startswith("shape"):
            n = int(kind[5:]) if kind[5:] else 1
            items = list(s.board.get_shapes())[:n]
        elif kind.startswith("pad"):
            n = int(kind[3:]) if kind[3:] else 1
            items = _pads_of_first_fp(s, n)
        else:
            items = []
        if items:
            s.board.add_to_selection(items)
        return items
    return sel


# ---- probe list (broad, honest coverage across Tier-A families) ----------
# (action, selector-kind, note)
PROBES = [
    # InteractiveEdit: rotate / flip / mirror / delete / duplicate
    ("pcbnew.InteractiveEdit.rotateCcw", "fp1", "rotate footprint CCW"),
    ("pcbnew.InteractiveEdit.rotateCw", "fp1", "rotate footprint CW"),
    ("pcbnew.InteractiveEdit.flip", "fp1", "flip footprint to back"),
    ("pcbnew.InteractiveEdit.mirrorHoriontally", "fp1", "mirror H (sic: KiCad spelling)"),
    ("pcbnew.InteractiveEdit.mirrorVertically", "fp1", "mirror V"),
    ("pcbnew.InteractiveEdit.duplicate", "fp1", "duplicate selection"),
    ("pcbnew.InteractiveEdit.duplicateIncrementPads", "fp1", "duplicate + increment"),
    ("pcbnew.InteractiveEdit.doDelete", "fp1", "delete selection"),
    ("pcbnew.InteractiveEdit.deleteFull", "fp1", "delete incl. connected"),
    ("pcbnew.InteractiveEdit.move", "fp1", "interactive move (pointer)"),
    ("pcbnew.InteractiveEdit.moveExact", "fp1", "move-exact dialog"),
    ("pcbnew.InteractiveEdit.properties", "fp1", "properties dialog"),
    ("pcbnew.InteractiveEdit.packAndMoveFootprints", "fp2", "pack & move"),
    ("pcbnew.InteractiveEdit.changeTrackWidth", "track1", "change track width"),
    ("pcbnew.InteractiveEdit.filletTracks", "track2", "fillet tracks"),
    ("pcbnew.InteractiveEdit.swap", "fp2", "swap two footprints"),
    # Align / Distribute
    ("pcbnew.AlignAndDistribute.alignTop", "fp3", "align top"),
    ("pcbnew.AlignAndDistribute.alignLeft", "fp3", "align left"),
    ("pcbnew.AlignAndDistribute.alignCenterX", "fp3", "align center X"),
    ("pcbnew.AlignAndDistribute.distributeHorizontallyCenters", "fp3", "distribute H centers"),
    ("pcbnew.AlignAndDistribute.distributeVerticallyCenters", "fp3", "distribute V centers"),
    # Position Relative
    ("pcbnew.PositionRelative.positionRelative", "fp1", "position relative dialog"),
    # Array
    ("pcbnew.Array.createArray", "fp1", "create array dialog"),
    # Convert
    ("pcbnew.Convert.convertToPoly", "shape2", "graphics -> polygon"),
    ("pcbnew.Convert.convertToLines", "shape1", "poly -> lines"),
    ("pcbnew.Convert.convertToTracks", "shape1", "graphics -> tracks"),
    ("pcbnew.Convert.convertToArc", "shape1", "-> arc"),
    ("pcbnew.Convert.convertToZone", "shape2", "-> zone dialog"),
    ("pcbnew.Convert.convertToKeepout", "shape2", "-> rule area dialog"),
    ("pcbnew.Convert.outsetItems", "shape1", "outset dialog"),
    # Groups
    ("common.Interactive.group", "fp2", "group items"),
    ("common.Interactive.ungroup", "fp2", "ungroup"),
    # GlobalEdit (mostly dialogs)
    ("pcbnew.GlobalEdit.editTextAndGraphics", "none", "edit text&graphics dialog"),
    ("pcbnew.GlobalEdit.editTracksAndVias", "none", "edit tracks&vias dialog"),
    ("pcbnew.GlobalEdit.cleanupTracksAndVias", "none", "cleanup tracks&vias dialog"),
    ("pcbnew.GlobalEdit.cleanupGraphics", "none", "cleanup graphics dialog"),
    ("pcbnew.GlobalEdit.removeUnusedPads", "none", "remove unused pads"),
    ("pcbnew.GlobalEdit.swapLayers", "none", "swap layers dialog"),
    ("pcbnew.GlobalEdit.globalDeletions", "none", "global delete dialog"),
    # Zone filler
    ("pcbnew.ZoneFiller.zoneFillAll", "none", "fill all zones"),
    ("pcbnew.ZoneFiller.zoneUnfillAll", "none", "unfill all zones"),
    ("pcbnew.ZoneFiller.zoneFill", "zone1", "fill selected zone"),
    ("pcbnew.ZoneFiller.zoneUnfill", "zone1", "unfill selected zone"),
    # Pad tool
    ("pcbnew.PadTool.enumeratePads", "fp1", "enumerate pads (interactive)"),
    ("pcbnew.PadTool.placePad", "fp1", "place pad (interactive)"),
    # Lock/unlock (edit attribute)
    ("pcbnew.InteractiveEdit.lock", "fp1", "lock selection"),
    ("pcbnew.InteractiveEdit.unlock", "fp1", "unlock selection"),
]


def classify_one(s, action, selector, timeout):
    """Run one probe; return a result dict. Restores baseline on WORKS."""
    if s.session_dead():
        return {"status": "crash", "note": "session dead before probe"}
    if not s.recover():
        return {"status": "wedged", "note": "could not recover before probe"}
    try:
        n_sel = len(selector(s))
    except Exception as e:
        # if the frame is unhealthy the selector's API calls fail -> restart;
        # only a genuinely healthy frame with a real selector fault is sel-error
        if s.health() != "ok":
            return {"status": "wedged", "note": "selector on unhealthy frame: "
                    + repr(e)[:100]}
        return {"status": "sel-error", "note": repr(e)[:120]}
    pre = s.board_text()
    r = s.run_action_guarded(action, timeout=timeout)
    if s.session_dead():
        return {"status": "crash", "raw": r, "n_sel": n_sel}
    if r["status"] == "invalid":
        return {"status": "invalid", "n_sel": n_sel}
    if r["status"] == "dialog":
        return {"status": "opens-dialog", "dialog": r["dialog"], "n_sel": n_sel}
    if r["status"] == "timeout":
        return {"status": "timeout", "n_sel": n_sel, "err": r.get("err")}
    # RAS_OK
    try:
        post = s.board_text()
    except Exception:
        # frame likely busy -> interactive
        busy = s.is_busy()
        s.cancel_tool(); s.recover()
        return {"status": "interactive" if busy else "error-postread", "n_sel": n_sel}
    if post != pre:
        # a real mutation; restore
        s.undo(); time.sleep(0.3); s.recover()
        return {"status": "works", "n_sel": n_sel, "delta_bytes": len(post) - len(pre)}
    # no change: interactive tool waiting, or genuine no-op
    if s.is_busy():
        s.cancel_tool(); s.recover()
        return {"status": "interactive", "n_sel": n_sel}
    return {"status": "no-op", "n_sel": n_sel}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--board", default="/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb")
    ap.add_argument("--out", default=os.path.join(os.path.dirname(__file__),
                                                   "feasibility-results.json"))
    ap.add_argument("--timeout", type=float, default=7.0)
    ap.add_argument("--only", help="substring filter on action name")
    args = ap.parse_args()

    probes = [p for p in PROBES if not args.only or args.only in p[0]]
    results = []
    s = IpcSession(args.board)
    s.start()
    board_name = s.board.name
    # actions whose residue (active tool / lingering modal) is best isolated by a
    # fresh session before the NEXT probe, so classification never cross-contaminates
    RESTART_AFTER = {"opens-dialog", "interactive", "timeout", "busy-before", "wedged"}
    try:
        for action, kind, note in probes:
            sel = make_selector(kind)
            attempt = 0
            while True:
                attempt += 1
                try:
                    res = classify_one(s, action, sel, args.timeout)
                except Exception as e:
                    res = {"status": "probe-exception", "note": repr(e)[:160]}
                needs_restart = res["status"] in ("crash", "wedged") or \
                    (res["status"] in ("probe-exception", "timeout")
                     and s.health() != "ok")
                if needs_restart and attempt <= 2:
                    print(f"[probe] restarting session after {res['status']} on {action}",
                          flush=True)
                    try:
                        s.close()
                    except Exception:
                        pass
                    time.sleep(2)
                    s = IpcSession(args.board)
                    s.start()
                    continue
                break
            res.update({"action": action, "selector": kind, "desc": note})
            results.append(res)
            print(f"[probe] {res['status']:14s} {action}  (sel={kind}, n={res.get('n_sel','?')})",
                  flush=True)
            # isolate the next probe from any residual tool/dialog state
            if res["status"] in RESTART_AFTER:
                try:
                    s.close()
                except Exception:
                    pass
                time.sleep(1.5)
                s = IpcSession(args.board)
                s.start()
    finally:
        try:
            s.close()
        except Exception:
            pass

    payload = {"board": args.board, "board_name": board_name,
               "kipy": "0.7.1", "kicad": "9.0.2", "timeout_s": args.timeout,
               "results": results}
    # merge into existing file keyed by (board, action)
    if os.path.exists(args.out):
        old = json.load(open(args.out))
    else:
        old = {"probes": []}
    old.setdefault("probes", [])
    old["probes"] = [p for p in old["probes"]
                     if not (p["board"] == args.board)] + [payload]
    json.dump(old, open(args.out, "w"), indent=2)
    counts = {}
    for r in results:
        counts[r["status"]] = counts.get(r["status"], 0) + 1
    print("[probe] counts:", counts, flush=True)


if __name__ == "__main__":
    main()
