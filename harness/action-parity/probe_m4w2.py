#!/usr/bin/env python3
"""M4-wave-2 expansion probe: classify EVERY Tier-A action not yet covered by
feasibility-results.json (132 of 188 after the wave-1 sweeps), completing the
full-Tier-A feasibility matrix. Same classification engine as
probe_feasibility.py; results merge under the board key suffix "#m4w2".

Selector heuristics per family (the classification classes interactive /
opens-dialog / invalid are selection-insensitive; works-vs-no-op uses the
richest sensible selection on the trailcam fixture, which carries every item
type).

Usage:
  .venv/bin/python probe_m4w2.py [board] [--only substr]
"""
import os
import re
import sys
import json
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from session import IpcSession  # noqa: E402
import probe_feasibility as pf  # noqa: E402

SELECTOR_BY_FAMILY = {
    "pcbnew.InteractiveDrawing": "none",
    "pcbnew.InteractiveRouter": "none",
    "pcbnew.LengthTuner": "track1",
    "pcbnew.lengthTuner": "track1",
    "pcbnew.InteractiveMove": "fp1",
    "pcbnew.InteractiveEdit": "fp1",
    "pcbnew.AlignAndDistribute": "fp3",
    "pcbnew.PadTool": "fp1",
    "pcbnew.PointEditor": "shape1",
    "pcbnew.Generator": "none",
    "pcbnew.Autoplacer": "fp2",
    "pcbnew.MicrowaveTool": "none",
    "pcbnew.GlobalEdit": "none",
    "pcbnew.PositionRelative": "fp1",
    "common.Groups": "fp2",
    "common.Interactive": "fp2",
}

# Overrides where the family default is clearly wrong for the action.
SELECTOR_OVERRIDE = {
    "pcbnew.AlignAndDistribute.distributeHorizontallyGaps": "fp3",
    "pcbnew.AlignAndDistribute.distributeVerticallyGaps": "fp3",
    "pcbnew.InteractiveEdit.moveIndividually": "fp2",
    "pcbnew.InteractiveEdit.moveWithReference": "fp1",
    "pcbnew.InteractiveEdit.copyWithReference": "fp1",
    "common.Interactive.addToGroup": "fp2",
    "common.Interactive.removeFromGroup": "fp2",
}


def tier_a_actions():
    acts = []
    in_a = False
    for line in open(os.path.join(HERE, "..", "..", "docs", "ACTIONS-PARITY.md")):
        if line.startswith("## Tier A"):
            in_a = True
            continue
        if in_a and line.startswith("## Tier"):
            break
        m = re.match(r"\| `([^`]+)` \|", line)
        if in_a and m:
            acts.append(m.group(1))
    return acts


def already_probed():
    """All probed action names (m4w2 included, so an interrupted sweep resumes),
    plus the prior m4w2 results to carry forward."""
    probed = set()
    prior_m4w2 = []
    p = os.path.join(HERE, "feasibility-results.json")
    if os.path.exists(p):
        d = json.load(open(p))
        for payload in d.get("probes", []):
            for r in payload.get("results", []):
                probed.add(r["action"])
            if payload["board"].endswith("#m4w2"):
                prior_m4w2.extend(payload.get("results", []))
    return probed, prior_m4w2


def main():
    argv = sys.argv[1:]
    only = None
    if "--only" in argv:
        i = argv.index("--only")
        only = argv[i + 1]
        argv = argv[:i] + argv[i + 2:]
    args = [a for a in argv if not a.startswith("--")]
    board = args[0] if args else "../gui-parity/boards/trailcam_jlc.kicad_pcb"
    board = os.path.abspath(os.path.join(HERE, board)) if not os.path.isabs(board) else board
    out = os.path.join(HERE, "feasibility-results.json")

    probed, prior = already_probed()
    todo = [a for a in tier_a_actions() if a not in probed]
    if only:
        todo = [a for a in todo if only in a]
    print(f"[m4w2] probing {len(todo)} unprobed Tier-A actions on {board} "
          f"({len(prior)} carried from a prior m4w2 run)", flush=True)

    results = list(prior)
    s = IpcSession(board)
    s.start()
    board_name = s.board.name + " (m4w2)"
    RESTART_AFTER = {"opens-dialog", "interactive", "timeout", "busy-before", "wedged"}
    try:
        for action, kind in [(a, SELECTOR_OVERRIDE.get(a, SELECTOR_BY_FAMILY.get(a.rsplit(".", 1)[0], "none"))) for a in todo]:
            selfn = pf.make_selector(kind)
            attempt = 0
            while True:
                attempt += 1
                try:
                    res = pf.classify_one(s, action, selfn, 7.0)
                except Exception as e:
                    res = {"status": "probe-exception", "note": repr(e)[:160]}
                needs_restart = res["status"] in ("crash", "wedged") or \
                    (res["status"] in ("probe-exception", "timeout") and s.health() != "ok")
                if needs_restart and attempt <= 2:
                    print(f"[m4w2] restarting session after {res['status']} on {action}", flush=True)
                    try:
                        s.close()
                    except Exception:
                        pass
                    time.sleep(2)
                    s = IpcSession(board)
                    s.start()
                    continue
                break
            res.update({"action": action, "selector": kind, "desc": "m4w2 expansion"})
            results.append(res)
            print(f"[m4w2] {res['status']:14s} {action}  (sel={kind}, n={res.get('n_sel','?')})", flush=True)
            # checkpoint after every result so an interrupted sweep is resumable
            payload = {"board": board + "#m4w2", "board_name": board_name,
                       "kipy": "0.7.1", "kicad": "9.0.2", "timeout_s": 7.0,
                       "results": results}
            old = json.load(open(out)) if os.path.exists(out) else {"probes": []}
            old.setdefault("probes", [])
            old["probes"] = [p for p in old["probes"] if p["board"] != board + "#m4w2"] + [payload]
            json.dump(old, open(out, "w"), indent=2)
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

    counts = {}
    for r in results:
        counts[r["status"]] = counts.get(r["status"], 0) + 1
    print("[m4w2] counts:", counts, flush=True)


if __name__ == "__main__":
    main()
