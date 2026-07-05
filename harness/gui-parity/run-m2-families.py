#!/usr/bin/env python3
"""M2 display-family runner: render every m2-matrix cell with pcbui and score
T1 (cairo aa0, strict geometry) against the ca-aa0 reference captures, plus an
optional T2 pass (aa2 vs both backends, per-cell ref-pair envelope like
run-m1-keystone.py) for the family's t2 subset.

  T1  ours(aa0) vs refs/m2-<fam>/ca-aa0-<variant>/<board>.png
      parity-compare t1 --max-mismatch-pct 0.05 --edge-dilate 1 --channel-tol 0

  T2  ours(aa2) vs ca-aa2 AND gl-aa2 refs, gated per cell by the two refs'
      own cross-backend distance (baseline - 0.005 sim; baseline*1.25+0.05% aa).

Scenario path is derived from each cell's t1_ref:
  refs/m2-<fam>/ca-aa0-<variant>/<board>.png -> scenarios/m2-<fam>/ca-aa0-<variant>.json
The aa2 scenario is the same file with ca-aa0 -> ca-aa2 (present for t2 cells).

Usage:
  python3 run-m2-families.py [--family core[,hicontrast,...]] [--t2] \
      [--out tmp/m2-families] [--heatmaps]

Requires target/debug/pcbui and target/debug/parity-compare.
"""

import argparse
import json
import os
import re
import subprocess
import sys
from collections import defaultdict

RIG_ROOT = os.path.dirname(os.path.abspath(__file__))
REPO_ROOT = os.path.dirname(os.path.dirname(RIG_ROOT))
PCBUI = os.path.join(REPO_ROOT, "target", "debug", "pcbui")
COMPARE = os.path.join(REPO_ROOT, "target", "debug", "parity-compare")

T1_ARGS = ["--max-mismatch-pct", "0.05", "--edge-dilate", "1", "--channel-tol", "0"]
AA_FLOOR_PCT = 0.05


def rig(p):
    return p if os.path.isabs(p) else os.path.join(RIG_ROOT, p)


def scen_for_ref(ref_rel):
    # refs/m2-<fam>/ca-aa0-<variant>/<board>.png -> scenarios/m2-<fam>/ca-aa0-<variant>.json
    parts = ref_rel.split("/")
    fam_dir, scen_name = parts[1], parts[2]
    return os.path.join(RIG_ROOT, "scenarios", fam_dir, scen_name + ".json")


def run(cmd):
    return subprocess.run(cmd, capture_output=True, text=True)


def parse_t1(s):
    m = re.search(r"mismatch (\d+)/\d+ \(([\d.]+)%\), interior (\d+), edge-allowed (\d+) -> (\w+)", s)
    if not m:
        return None
    return {"mismatch": int(m.group(1)), "pct": float(m.group(2)),
            "interior": int(m.group(3)), "pass": m.group(5) == "PASS"}


def parse_t2(s):
    m = re.search(r"similarity ([\d.]+), aa-mismatch ([\d.]+)%", s)
    if not m:
        return None
    return {"similarity": float(m.group(1)), "aa_pct": float(m.group(2))}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--family", default="", help="comma list; default all")
    ap.add_argument("--t2", action="store_true")
    ap.add_argument("--out", default=os.path.join(RIG_ROOT, "tmp", "m2-families"))
    ap.add_argument("--heatmaps", action="store_true")
    args = ap.parse_args()

    for exe in (PCBUI, COMPARE):
        if not os.path.exists(exe):
            sys.exit(f"missing {exe}; build pcbui + parity-compare first")

    cells = json.load(open(os.path.join(RIG_ROOT, "m2-matrix.json")))["cells"]
    fams = set(f for f in args.family.split(",") if f) if args.family else None

    per_fam_t1 = defaultdict(lambda: [0, 0])
    per_fam_t2 = defaultdict(lambda: [0, 0])
    fails = []

    for c in cells:
        fam = c["family"]
        if fams and fam not in fams:
            continue
        scen = scen_for_ref(c["t1_ref"])
        variant = "-".join(c["t1_ref"].split("/")[2].split("-")[2:])
        out_dir = os.path.join(args.out, fam, variant)
        os.makedirs(out_dir, exist_ok=True)
        png = os.path.join(out_dir, c["board"] + ".png")
        board_path = rig(c["board_path"])

        r = run([PCBUI, "render", board_path, "--scenario", scen, "--out", png])
        if r.returncode != 0 or not os.path.exists(png):
            per_fam_t1[fam][1] += 1
            fails.append((fam, variant, c["board"], "RENDER-ERR", r.stderr.strip()[:120]))
            continue

        ref = rig(c["t1_ref"])
        cmd = [COMPARE, "t1", ref, png] + T1_ARGS
        if args.heatmaps:
            cmd += ["--heatmap", os.path.join(out_dir, c["board"] + "-heat.png")]
        res = parse_t1(run(cmd).stdout)
        ok = bool(res and res["pass"])
        per_fam_t1[fam][0] += ok
        per_fam_t1[fam][1] += 1
        if not ok:
            fails.append((fam, variant, c["board"], "T1",
                          f"{res['mismatch']}px {res['pct']}% int={res['interior']}" if res else "parse-err"))

        if args.t2 and c.get("t2_refs"):
            scen_aa2 = scen.replace("ca-aa0-", "ca-aa2-")
            png2 = os.path.join(out_dir, c["board"] + ".aa2.png")
            r2 = run([PCBUI, "render", board_path, "--scenario", scen_aa2, "--out", png2])
            ca_ref = rig(c["t2_refs"]["ca"]); gl_ref = rig(c["t2_refs"]["gl"])
            refpair = parse_t2(run([COMPARE, "t2", gl_ref, ca_ref]).stdout) \
                if os.path.exists(ca_ref) and os.path.exists(gl_ref) else None
            for backend, rp in (("ca", ca_ref), ("gl", gl_ref)):
                if not os.path.exists(png2) or not os.path.exists(rp):
                    per_fam_t2[fam][1] += 1
                    continue
                res2 = parse_t2(run([COMPARE, "t2", rp, png2]).stdout)
                if refpair:
                    min_sim = refpair["similarity"] - 0.005
                    max_aa = refpair["aa_pct"] * 1.25 + AA_FLOOR_PCT
                else:
                    min_sim, max_aa = 0.80, 8.0
                ok2 = bool(res2 and res2["similarity"] >= min_sim and res2["aa_pct"] <= max_aa)
                per_fam_t2[fam][0] += ok2
                per_fam_t2[fam][1] += 1
                if not ok2:
                    fails.append((fam, variant, c["board"], f"T2-{backend}",
                                  f"sim={res2['similarity'] if res2 else '?'} aa={res2['aa_pct'] if res2 else '?'} "
                                  f"vs >= {min_sim:.4f} <= {max_aa:.3f}"))

    print(f"{'family':<12} {'T1 pass/total':>16}" + ("   T2 pass/total" if args.t2 else ""))
    tp = tt = 0
    for fam in sorted(per_fam_t1):
        p, t = per_fam_t1[fam]
        tp += p; tt += t
        line = f"{fam:<12} {p:>7}/{t:<8}"
        if args.t2:
            p2, t2 = per_fam_t2[fam]
            line += f"   {p2:>3}/{t2}"
        print(line)
    print(f"{'TOTAL':<12} {tp:>7}/{tt:<8}")
    if fails:
        print("\n-- non-passing cells --")
        for f in fails:
            print("  " + " | ".join(str(x) for x in f))
    sys.exit(0 if tp == tt else 1)


if __name__ == "__main__":
    main()
