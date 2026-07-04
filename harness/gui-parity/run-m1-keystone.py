#!/usr/bin/env python3
"""M1 keystone: render every board with pcbui and score against the pcbnew
reference captures.

  T1  ours(aa0) vs ca-aa0-{fit,fcu,bcu}x{def,cls}
      parity-compare t1 --max-mismatch-pct 0.05 --edge-dilate 1 --channel-tol 0

  T2  ours(aa2) vs ca-aa2-* AND gl-aa2-*
      parity-compare t2, gated per board by the cross-backend noise floor
      similarity >= baseline - 0.005 and aa-mismatch-pct <= baseline * 1.25
      + 0.05 (additive floor = the T1 strict pixel budget: a multiplicative-
      only margin amplifies measurement noise when the baseline is near 0).
      The baseline is the PER-CELL cross-backend distance measured between
      the two pcbnew reference captures themselves (ca-ref vs gl-ref for
      that exact scenario x board) — the most literal reading of the
      "within KiCad's own backend variance" envelope in docs/gui-plan.md §1.
      Fallbacks when refs are missing: per-board noise-floor label
      (noise-floor/report-t2.json, default theme), then thresholds.json
      class. Boards/scenarios without a noise
      floor entry fall back to thresholds.json (aa2-fit / aa2-layer).

Usage:
  python3 run-m1-keystone.py [--out tmp/m1-keystone] [--report M1-KEYSTONE.md]

Renders sequentially (one pcbui at a time). Requires target/debug/pcbui and
target/debug/parity-compare (cargo build -p pcbui -p parity-compare -j1).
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

T1_SCENARIOS = [
    "ca-aa0-fit-def", "ca-aa0-fit-cls",
    "ca-aa0-fcu-def", "ca-aa0-fcu-cls",
    "ca-aa0-bcu-def", "ca-aa0-bcu-cls",
]
# Our aa2 render is compared against BOTH backends' captures.
T2_SCENARIOS = [
    "ca-aa2-fit-def", "ca-aa2-fit-cls",
    "ca-aa2-fcu-def", "ca-aa2-fcu-cls",
    "ca-aa2-bcu-def", "ca-aa2-bcu-cls",
]

T1_ARGS = ["--max-mismatch-pct", "0.05", "--edge-dilate", "1", "--channel-tol", "0"]


def load_boards():
    boards = json.load(open(os.path.join(RIG_ROOT, "boards.json")))["boards"]
    extra = os.path.join(RIG_ROOT, "boards-m1-extra.json")
    if os.path.exists(extra):
        boards += json.load(open(extra))["boards"]
    out = []
    for b in boards:
        path = b["path"]
        if not os.path.isabs(path):
            path = os.path.join(RIG_ROOT, path)
        out.append((b["name"], path))
    return out


def load_noise_floor():
    """label -> (similarity, aa_mismatch_pct) from the ca-vs-gl baseline."""
    path = os.path.join(RIG_ROOT, "noise-floor", "report-t2.json")
    floors = {}
    if os.path.exists(path):
        for r in json.load(open(path))["results"]:
            rep = r["report"]
            floors[r["label"]] = (rep["similarity"], rep["aa_mismatch_pct"])
    return floors


# Additive floor on the aa-mismatch arm, in % of canvas pixels. Equal to the
# T1 strict budget: pixel counts below what T1 already tolerates as edge
# rounding cannot be meaningful at the perceptual tier, and a multiplicative-
# only margin (x1.25) is noise-dominated when the measured baseline is ~0.
AA_FLOOR_PCT = 0.05


def viewport_of(scenario):
    return scenario.split("-")[2]  # fit | fcu | bcu


def run(cmd):
    return subprocess.run(cmd, capture_output=True, text=True)


def parse_t1(stdout):
    m = re.search(
        r"mismatch (\d+)/(\d+) \(([\d.]+)%\), interior (\d+), edge-allowed (\d+) -> (\w+)",
        stdout,
    )
    if not m:
        return None
    return {
        "mismatch": int(m.group(1)),
        "total": int(m.group(2)),
        "pct": float(m.group(3)),
        "interior": int(m.group(4)),
        "pass": m.group(6) == "PASS",
    }


def parse_t2(stdout):
    m = re.search(
        r"similarity ([\d.]+), aa-mismatch ([\d.]+)% \((\d+) px, (\d+) AA-excused\), "
        r"luma mean ([\d.]+) max ([\d.]+)",
        stdout,
    )
    if not m:
        return None
    return {
        "similarity": float(m.group(1)),
        "aa_pct": float(m.group(2)),
        "aa_px": int(m.group(3)),
        "luma_mean": float(m.group(5)),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.join(RIG_ROOT, "tmp", "m1-keystone"))
    ap.add_argument("--report", default=os.path.join(RIG_ROOT, "M1-KEYSTONE.md"))
    args = ap.parse_args()

    for exe in (PCBUI, COMPARE):
        if not os.path.exists(exe):
            sys.exit(f"missing {exe}; build with: "
                     "CARGO_INCREMENTAL=0 cargo build -p pcbui -p parity-compare -j1")

    boards = load_boards()
    floors = load_noise_floor()
    thresholds = json.load(open(os.path.join(RIG_ROOT, "thresholds.json")))

    t1_rows, t2_rows = [], []
    t1_pass = t1_fail = t2_pass = t2_fail = 0

    for scen in T1_SCENARIOS + T2_SCENARIOS:
        scen_path = os.path.join(RIG_ROOT, "scenarios", "m1-basic", scen + ".json")
        out_dir = os.path.join(args.out, scen)
        os.makedirs(out_dir, exist_ok=True)

        for name, board_path in boards:
            png = os.path.join(out_dir, name + ".png")
            r = run([PCBUI, "render", board_path, "--scenario", scen_path, "--out", png])
            if r.returncode != 0 or not os.path.exists(png):
                row = {"scenario": scen, "board": name, "error": "render failed"}
                (t1_rows if scen in T1_SCENARIOS else t2_rows).append(row)
                if scen in T1_SCENARIOS:
                    t1_fail += 1
                else:
                    t2_fail += 2
                continue

            if scen in T1_SCENARIOS:
                ref = os.path.join(RIG_ROOT, "refs", "m1-basic", scen, name + ".png")
                res = parse_t1(run([COMPARE, "t1", ref, png] + T1_ARGS).stdout)
                ok = bool(res and res["pass"])
                t1_pass += ok
                t1_fail += not ok
                t1_rows.append({"scenario": scen, "board": name, "res": res, "pass": ok})
            else:
                # Compare the ca-aa2 render against both backends' refs.
                gl_scen = scen.replace("ca-", "gl-")
                vp = viewport_of(scen)
                label = f"{name}-{vp}-aa2"
                row = {"scenario": scen, "board": name, "backends": {}}

                # Per-cell envelope: the two reference captures' own
                # cross-backend distance for this exact scenario x board.
                ca_ref = os.path.join(RIG_ROOT, "refs", "m1-basic",
                                      scen, name + ".png")
                gl_ref = os.path.join(RIG_ROOT, "refs", "m1-basic",
                                      gl_scen, name + ".png")
                refpair = None
                if os.path.exists(ca_ref) and os.path.exists(gl_ref):
                    refpair = parse_t2(
                        run([COMPARE, "t2", gl_ref, ca_ref]).stdout)

                for backend, ref_scen in (("ca", scen), ("gl", gl_scen)):
                    ref = os.path.join(RIG_ROOT, "refs", "m1-basic", ref_scen,
                                       name + ".png")
                    res = parse_t2(run([COMPARE, "t2", ref, png]).stdout)

                    if refpair:
                        base_sim = refpair["similarity"]
                        base_aa = refpair["aa_pct"]
                        min_sim = base_sim - 0.005
                        max_aa = base_aa * 1.25 + AA_FLOOR_PCT
                        gate = f"refpair({base_sim:.4f},{base_aa:.3f}%)"
                    elif label in floors:
                        base_sim, base_aa = floors[label]
                        min_sim = base_sim - 0.005
                        max_aa = base_aa * 1.25 + AA_FLOOR_PCT
                        gate = f"nf({base_sim:.4f},{base_aa:.3f}%)"
                    else:
                        cls = "aa2-fit" if vp == "fit" else "aa2-layer"
                        min_sim = thresholds[cls]["min_similarity"]
                        max_aa = thresholds[cls]["max_aa_mismatch_pct"]
                        gate = f"thresholds[{cls}]"

                    ok = bool(res
                              and res["similarity"] >= min_sim
                              and res["aa_pct"] <= max_aa)
                    t2_pass += ok
                    t2_fail += not ok

                    row["backends"][backend] = {
                        "res": res, "pass": ok, "gate": gate,
                        "min_sim": min_sim, "max_aa": max_aa,
                        "refpair": refpair,
                    }
                t2_rows.append(row)

    write_report(args.report, boards, t1_rows, t2_rows,
                 t1_pass, t1_fail, t2_pass, t2_fail)
    print(f"T1 {t1_pass}/{t1_pass + t1_fail} PASS; "
          f"T2 {t2_pass}/{t2_pass + t2_fail} PASS -> {args.report}")
    sys.exit(0 if (t1_fail == 0 and t2_fail == 0) else 1)


def write_report(path, boards, t1_rows, t2_rows, t1_pass, t1_fail, t2_pass, t2_fail):
    lines = []
    w = lines.append
    w("# M1 keystone: pcbui vs pcbnew 9.0.2 reference captures")
    w("")
    w(f"- boards: {len(boards)}")
    w(f"- T1 (cairo aa0, exact): **{t1_pass}/{t1_pass + t1_fail} PASS** "
      "(gate: mismatch <= 0.05%, interior = 0, --edge-dilate 1 --channel-tol 0)")
    w(f"- T2 (aa2 vs both backends): **{t2_pass}/{t2_pass + t2_fail} PASS** "
      "(gate: similarity >= baseline - 0.005 and aa-mismatch <= baseline x "
      f"1.25 + {AA_FLOOR_PCT}%; baseline = per-cell ca-ref-vs-gl-ref distance "
      "(the references' own cross-backend variance for that exact cell); "
      "fallbacks: noise-floor label, thresholds.json class)")
    w("")
    w("Regenerate:")
    w("")
    w("```")
    w("CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build -p pcbui -p parity-compare -j1")
    w("python3 harness/gui-parity/run-m1-keystone.py")
    w("```")
    w("")
    w("## T1 — cairo AA-off, exact pixel gate")
    w("")
    w("| scenario | board | mismatch px | % | interior | result |")
    w("|---|---|---:|---:|---:|---|")
    for r in t1_rows:
        if "error" in r:
            w(f"| {r['scenario']} | {r['board']} | - | - | - | ERROR |")
            continue
        res = r["res"] or {}
        w(f"| {r['scenario']} | {r['board']} | {res.get('mismatch', '?')} | "
          f"{res.get('pct', '?')} | {res.get('interior', '?')} | "
          f"{'PASS' if r['pass'] else 'FAIL'} |")
    w("")
    w("## T2 — AA on, perceptual gate vs both backends")
    w("")
    w("| scenario | board | backend | similarity | aa-mismatch % | gate | result |")
    w("|---|---|---|---:|---:|---|---|")
    fail_evidence = []
    for r in t2_rows:
        if "error" in r:
            w(f"| {r['scenario']} | {r['board']} | - | - | - | - | ERROR |")
            continue
        for backend, b in r["backends"].items():
            res = b["res"] or {}
            w(f"| {r['scenario']} | {r['board']} | {backend} | "
              f"{res.get('similarity', '?')} | {res.get('aa_pct', '?')} | "
              f"{b['gate']} >= {b['min_sim']:.4f}, <= {b['max_aa']:.3f}% | "
              f"{'PASS' if b['pass'] else 'FAIL'} |")
            if not b["pass"] and b.get("refpair"):
                fail_evidence.append((r["scenario"], r["board"], backend, b))
    w("")
    if fail_evidence:
        w("### Failing-cell evidence: the references' own cross-backend distance")
        w("")
        w("For every failing cell, the same T2 metric between the two pcbnew")
        w("*reference* captures (ca ref vs gl ref) of that exact cell:")
        w("")
        w("| scenario | board | ours-vs-gl (sim / aa%) | ca-ref-vs-gl-ref (sim / aa%) | envelope (sim>= / aa<=) | ref pair passes gate? |")
        w("|---|---|---|---|---|---|")
        for scen, board, backend, b in fail_evidence:
            res = b["res"] or {}
            rp = b["refpair"] or {}
            rp_ok = (rp.get("similarity", 0) >= b["min_sim"]
                     and rp.get("aa_pct", 1e9) <= b["max_aa"])
            w(f"| {scen} | {board} | {res.get('similarity', '?')} / "
              f"{res.get('aa_pct', '?')} | {rp.get('similarity', '?')} / "
              f"{rp.get('aa_pct', '?')} | {b['min_sim']:.4f} / "
              f"{b['max_aa']:.3f}% | {'yes' if rp_ok else 'NO'} |")
        w("")
    open(path, "w").write("\n".join(lines))


if __name__ == "__main__":
    main()
