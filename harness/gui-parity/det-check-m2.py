#!/usr/bin/env python3
"""M2 determinism spot-check: re-capture N randomly-chosen m2 cells cold and require
byte-identical PNGs vs the existing refs.

Cells are drawn from m2-matrix.json (seeded RNG so the sample is reproducible), with
coverage forced for the capture paths added in M2 (cursor park, flip via user
hotkey, sheet zoom-out steps, .kicad_pro net-color deltas). For each sampled cell
one concrete scenario is picked (t1 ca-aa0 or one side of the t2 pair), re-captured
into tmp/det-m2/, and sha256-compared against refs/.

  python3 det-check-m2.py [--n 16] [--seed 42] [--report tmp/det-m2-table.md]

The markdown table is appended (by hand) to DETERMINISM.md.
"""

import argparse
import hashlib
import json
import os
import random
import subprocess
import sys

RIG_ROOT = os.path.dirname(os.path.abspath(__file__))

# (family, variant-prefix) paths that MUST appear in the sample: these exercise
# mouse_end / user_hotkeys / zoom-out hotkeys / pro-delta code paths.
FORCED = [("gridcursor", "cur-"), ("flip", "fb-"), ("sheet", "sheet-"),
          ("netcolors", "nc-"), ("sheetwks", "sheet-wks")]


def sha256_file(path):
    return hashlib.sha256(open(path, "rb").read()).hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--n", type=int, default=16)
    ap.add_argument("--seed", type=int, default=42)
    ap.add_argument("--report", default=os.path.join(RIG_ROOT, "tmp", "det-m2-table.md"))
    args = ap.parse_args()

    matrix = json.load(open(os.path.join(RIG_ROOT, "m2-matrix.json")))
    cells = matrix["cells"]
    rng = random.Random(args.seed)

    def pick_ref(cell):
        """One concrete (scenario_json, board_path, ref_png) for a cell."""
        opts = [cell["t1_ref"]]
        if cell["t2_refs"]:
            opts += [cell["t2_refs"]["ca"], cell["t2_refs"]["gl"]]
        ref = rng.choice(opts)
        scen_name = ref.split("/")[2]  # refs/<fam-dir>/<scenario>/<board>.png
        fam_dir = ref.split("/")[1]
        scen_json = os.path.join(RIG_ROOT, "scenarios", fam_dir, scen_name + ".json")
        return scen_json, ref

    sample = []
    for fam, prefix in FORCED:
        pool = [c for c in cells if c["family"] == fam and c["variant"].startswith(prefix)]
        sample.append(rng.choice(pool))
    rest = [c for c in cells if c not in sample]
    sample += rng.sample(rest, max(0, args.n - len(sample)))

    rows, fails = [], 0
    for cell in sample:
        scen_json, ref = pick_ref(cell)
        ref_abs = os.path.join(RIG_ROOT, ref)
        if not os.path.exists(ref_abs):
            print(f"SKIP (no ref yet): {ref}")
            continue
        board = cell["board_path"]
        if not os.path.isabs(board):
            board = os.path.join(RIG_ROOT, board)
        out_dir = os.path.join(RIG_ROOT, "tmp", "det-m2", cell["family"])
        scen_name = os.path.splitext(os.path.basename(scen_json))[0]
        out_png = os.path.join(out_dir, scen_name, cell["board"] + ".png")
        if os.path.exists(out_png):
            os.unlink(out_png)
        r = subprocess.run([sys.executable, os.path.join(RIG_ROOT, "capture.py"),
                            "--board", board, "--scenario", scen_json,
                            "--out", out_dir, "--steal"])
        h_ref = sha256_file(ref_abs)
        h_new = sha256_file(out_png) if r.returncode == 0 and os.path.exists(out_png) else "CAPTURE-FAIL"
        same = h_ref == h_new
        fails += 0 if same else 1
        rows.append((cell["family"], scen_name, cell["board"], h_ref[:16], h_new[:16], same))
        print(f"{'OK ' if same else 'DIFF'} m2-{cell['family']}/{scen_name} x {cell['board']}", flush=True)

    os.makedirs(os.path.dirname(args.report), exist_ok=True)
    with open(args.report, "w") as f:
        f.write("| family | scenario | board | run-1 sha256 (refs) | run-2 sha256 (cold rerun) | identical |\n")
        f.write("|---|---|---|---|---|---|\n")
        for fam, scen, board, h1, h2, same in rows:
            f.write(f"| m2-{fam} | {scen} | {board} | `{h1}` | `{h2}` | {same} |\n")
    print(f"\n{len(rows) - fails}/{len(rows)} byte-identical -> {args.report}")
    sys.exit(1 if fails else 0)


if __name__ == "__main__":
    main()
