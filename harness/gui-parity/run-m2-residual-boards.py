#!/usr/bin/env python3
"""M2 extension check: the 4 boards that carried the M1 draw-order/width-parity
T1 residual must pass T1 on all 6 m1-basic ca-aa0 scenarios.

Same gate as run-m1-keystone.py T1:
  parity-compare t1 --max-mismatch-pct 0.05 --edge-dilate 1 --channel-tol 0

Usage:
  python3 run-m2-residual-boards.py [--out tmp/m2-residual] [--heatmaps]

Requires target/debug/pcbui and target/debug/parity-compare.
"""

import argparse
import json
import os
import re
import subprocess
import sys

RIG_ROOT = os.path.dirname(os.path.abspath(__file__))
REPO_ROOT = os.path.dirname(os.path.dirname(RIG_ROOT))
PCBUI = os.path.join(REPO_ROOT, "target", "debug", "pcbui")
COMPARE = os.path.join(REPO_ROOT, "target", "debug", "parity-compare")

BOARD_NAMES = [
    "tinytapeout-demo",
    "RoyalBlue54L-Feather-dejavu",
    "flat_hierarchy",
    "One-Air-Max",
]

SCENARIOS = [
    "ca-aa0-fit-def", "ca-aa0-fit-cls",
    "ca-aa0-fcu-def", "ca-aa0-fcu-cls",
    "ca-aa0-bcu-def", "ca-aa0-bcu-cls",
]

T1_ARGS = ["--max-mismatch-pct", "0.05", "--edge-dilate", "1", "--channel-tol", "0"]


def board_paths():
    boards = json.load(open(os.path.join(RIG_ROOT, "boards-nf.json")))["boards"]
    by_name = {}
    for b in boards:
        path = b["path"]
        if not os.path.isabs(path):
            path = os.path.join(RIG_ROOT, path)
        by_name[b["name"]] = path
    return [(n, by_name[n]) for n in BOARD_NAMES]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(RIG_ROOT, "tmp", "m2-residual"))
    ap.add_argument("--heatmaps", action="store_true",
                    help="write triptych heatmaps next to each render")
    args = ap.parse_args()

    for exe in (PCBUI, COMPARE):
        if not os.path.exists(exe):
            sys.exit(f"missing {exe}; build with: "
                     "CARGO_INCREMENTAL=0 cargo build -p pcbui -p parity-compare -j1")

    n_pass = n_fail = 0
    rows = []
    for scen in SCENARIOS:
        scen_path = os.path.join(RIG_ROOT, "scenarios", "m1-basic", scen + ".json")
        out_dir = os.path.join(args.out, scen)
        os.makedirs(out_dir, exist_ok=True)

        for name, board_path in board_paths():
            png = os.path.join(out_dir, name + ".png")
            r = subprocess.run(
                [PCBUI, "render", board_path, "--scenario", scen_path, "--out", png],
                capture_output=True, text=True)
            if r.returncode != 0 or not os.path.exists(png):
                rows.append((scen, name, "-", "-", "-", "RENDER-ERROR"))
                n_fail += 1
                continue

            ref = os.path.join(RIG_ROOT, "refs", "m1-basic", scen, name + ".png")
            cmd = [COMPARE, "t1", ref, png] + T1_ARGS
            if args.heatmaps:
                cmd += ["--heatmap", os.path.join(out_dir, name + "-heat.png")]
            out = subprocess.run(cmd, capture_output=True, text=True).stdout
            m = re.search(
                r"mismatch (\d+)/(\d+) \(([\d.]+)%\), interior (\d+), "
                r"edge-allowed (\d+) -> (\w+)", out)
            if not m:
                rows.append((scen, name, "-", "-", "-", "COMPARE-ERROR"))
                n_fail += 1
                continue
            ok = m.group(6) == "PASS"
            n_pass += ok
            n_fail += not ok
            rows.append((scen, name, m.group(1), m.group(3), m.group(4),
                         "PASS" if ok else "FAIL"))

    print(f"{'scenario':<16} {'board':<28} {'mismatch':>9} {'%':>8} "
          f"{'interior':>8}  result")
    for scen, name, px, pct, interior, result in rows:
        print(f"{scen:<16} {name:<28} {px:>9} {pct:>8} {interior:>8}  {result}")
    print(f"\nT1 residual-boards: {n_pass}/{n_pass + n_fail} PASS")
    sys.exit(0 if n_fail == 0 else 1)


if __name__ == "__main__":
    main()
