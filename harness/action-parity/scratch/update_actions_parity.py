#!/usr/bin/env python3
"""Mark the RunAction-dialog-bound Tier-A actions N/A in docs/ACTIONS-PARITY.md.

Regeneration-safe: edits ONLY the Status (col 4) and Notes (col 5) cells of the
matching action rows, keyed by the backticked action name. scrape-actions.py
preserves any non-`pending` Status and non-empty Notes across regeneration.
"""
import os
import re

DOC = "/root/workspace/kicad-rs/docs/ACTIONS-PARITY.md"

STATUS = "N/A (dialog-bound: RunAction opens modal)"
NOTE = ("action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, "
        "blocking the IPC event loop -> no headless ground truth via the "
        "RunAction oracle (drive via staged UpdateItems/DeleteItems instead). "
        "See harness/action-parity/FEASIBILITY.md.")

# 14 actions the rig empirically proved modal-dialog-bound on BOTH fixtures.
TARGETS = [
    "pcbnew.Convert.convertToPoly",
    "pcbnew.Convert.convertToZone",
    "pcbnew.Convert.convertToKeepout",
    "pcbnew.GlobalEdit.cleanupGraphics",
    "pcbnew.GlobalEdit.cleanupTracksAndVias",
    "pcbnew.GlobalEdit.editTextAndGraphics",
    "pcbnew.GlobalEdit.editTracksAndVias",
    "pcbnew.GlobalEdit.globalDeletions",
    "pcbnew.GlobalEdit.removeUnusedPads",
    "pcbnew.GlobalEdit.swapLayers",
    "pcbnew.InteractiveEdit.filletTracks",
    "pcbnew.InteractiveEdit.filletLines",
    "pcbnew.InteractiveEdit.chamferLines",
    "pcbnew.InteractiveEdit.healShapes",
    "pcbnew.InteractiveEdit.moveExact",
    "pcbnew.InteractiveEdit.properties",
    "pcbnew.ZoneFiller.zoneFillAll",
]


def main():
    lines = open(DOC).read().split("\n")
    changed = 0
    for i, line in enumerate(lines):
        m = re.match(r"^\|\s*`([^`]+)`\s*\|", line)
        if not m or m.group(1) not in TARGETS:
            continue
        cells = line.split("|")
        # cells: ['', ' `action` ', ' friendly ', ' hotkey ', ' status ', ' notes ', '']
        if len(cells) < 6:
            print("SKIP malformed row:", line)
            continue
        if cells[4].strip() != "pending":
            print("SKIP already-set status:", m.group(1), "=", cells[4].strip())
            continue
        cells[4] = f" {STATUS} "
        cells[5] = f" {NOTE} "
        lines[i] = "|".join(cells)
        changed += 1
        print("marked N/A:", m.group(1))
    open(DOC, "w").write("\n".join(lines))
    print(f"\n{changed} rows updated")


if __name__ == "__main__":
    main()
