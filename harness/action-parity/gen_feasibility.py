#!/usr/bin/env python3
"""Generate the per-action feasibility table (the machine part of FEASIBILITY.md)
from feasibility-results.json. Emits FEASIBILITY-TABLE.md; the hand-written
preamble/interpretation lives in FEASIBILITY.md and includes this table.
"""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))

# classification -> (headless-workable?, meaning)
MEANING = {
    "works": "RunAction executes and mutates the board (undoable)",
    "no-op": "RunAction returns RAS_OK but board unchanged (needs params / wrong selection)",
    "interactive": "activates an interactive tool that waits for canvas events (AS_BUSY after)",
    "opens-dialog": "pops a modal dialog -> blocks the headless event loop (N/A)",
    "timeout": "blocked with no detected window (dialog-or-hang)",
    "busy-before": "frame was AS_BUSY at call (prior tool residue; re-probe in isolation)",
    "invalid": "RAS_INVALID -- action name not registered for the board frame",
    "sel-error": "could not build the probe selection on this board",
    "crash": "pcbnew process died",
    "probe-exception": "probe harness exception (usually AS_BUSY residue)",
}
WORKABLE = {"works"}


def main():
    data = json.load(open(os.path.join(HERE, "feasibility-results.json")))
    rows = {}   # action -> list of (board_name, status, extra)
    for probe in data["probes"]:
        bn = probe["board_name"]
        for r in probe["results"]:
            rows.setdefault(r["action"], []).append(
                (bn, r["status"], r.get("dialog") or r.get("delta_bytes")))

    # per-action best status (prefer a definitive result over residue noise)
    PREF = ["works", "opens-dialog", "interactive", "no-op", "timeout",
            "invalid", "busy-before", "sel-error", "probe-exception", "crash"]

    def best(entries):
        return sorted(entries, key=lambda e: PREF.index(e[1])
                      if e[1] in PREF else 99)[0]

    lines = []
    lines.append("| Action | Verdict | Observed (board:status) | Meaning |")
    lines.append("|---|---|---|---|")
    counts = {}
    for action in sorted(rows):
        entries = rows[action]
        b = best(entries)
        verdict = "WORKS" if b[1] in WORKABLE else \
            ("N/A-dialog" if b[1] in ("opens-dialog", "timeout") else
             ("interactive" if b[1] == "interactive" else
              ("no-op" if b[1] == "no-op" else b[1])))
        counts[verdict] = counts.get(verdict, 0) + 1
        obs = "; ".join(f"{bn}:{st}" for bn, st, _ in entries)
        lines.append(f"| `{action}` | {verdict} | {obs} | {MEANING.get(b[1], '')} |")

    summary = ["", "Verdict counts (best-of across probed boards): "
               + ", ".join(f"{k}={v}" for k, v in sorted(counts.items())), ""]
    out = "\n".join(summary + lines) + "\n"
    open(os.path.join(HERE, "FEASIBILITY-TABLE.md"), "w").write(out)
    print(out)
    print("distinct actions probed:", len(rows))


if __name__ == "__main__":
    main()
