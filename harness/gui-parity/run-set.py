#!/usr/bin/env python3
"""Batch reference-capture runner: scenarios x boards, sequential, resumable.

  run-set.py --scenarios scenarios/smoke --out refs/smoke
  run-set.py --scenarios scenarios/m1-basic --out refs/m1-basic
  run-set.py --scenarios scenarios/smoke --out tmp/det --sample 25 \
      --verify-against refs/smoke --det-report DETERMINISM.md

Resumability: a (scenario, board) pair is skipped when both the ref PNG and its
manifest already exist under --out. RAM is checked before every capture (capture.py
sleeps until MemAvailable >= --min-mem). Only ONE Xvfb+pcbnew pair ever runs.

--sample N: run only N evenly-spaced pairs from the full matrix (for determinism
re-runs). --verify-against DIR: after each capture, compare the PNG hash against the
same scenario/board ref under DIR; with --det-report, write a markdown hash table.
"""

import argparse
import glob
import hashlib
import json
import os
import subprocess
import sys
import time

RIG_ROOT = os.path.dirname(os.path.abspath(__file__))


def sha256_file(path):
    return hashlib.sha256(open(path, "rb").read()).hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--scenarios", required=True, help="directory of scenario .json files")
    ap.add_argument("--boards", default=os.path.join(RIG_ROOT, "boards.json"))
    ap.add_argument("--out", required=True)
    ap.add_argument("--filter", help="fnmatch glob on scenario file stem (e.g. 'ca-aa0-*')")
    ap.add_argument("--sample", type=int, help="run only N evenly spaced pairs")
    ap.add_argument("--verify-against", help="refs dir to hash-compare against")
    ap.add_argument("--det-report", help="write determinism markdown table here")
    ap.add_argument("--min-mem", type=int, default=1000)
    ap.add_argument("--timeout", type=int, default=180)
    args = ap.parse_args()

    scenarios = sorted(glob.glob(os.path.join(args.scenarios, "*.json")))
    if args.filter:
        import fnmatch
        scenarios = [s for s in scenarios if fnmatch.fnmatch(
            os.path.splitext(os.path.basename(s))[0], args.filter)]
    boards = json.load(open(args.boards))["boards"]
    if not scenarios or not boards:
        sys.exit("no scenarios or boards")

    pairs = [(s, b) for s in scenarios for b in boards]
    if args.sample and args.sample < len(pairs):
        step = len(pairs) / args.sample
        pairs = [pairs[int(i * step)] for i in range(args.sample)]

    results = []
    t0 = time.time()
    for i, (scen_path, board) in enumerate(pairs):
        scen = os.path.splitext(os.path.basename(scen_path))[0]
        bname = board["name"]
        board_path = board["path"]
        if not os.path.isabs(board_path):
            board_path = os.path.join(RIG_ROOT, board_path)
        out_png = os.path.join(args.out, scen, bname + ".png")
        manifest = os.path.join(args.out, scen, bname + ".json")

        status = None
        if os.path.exists(out_png) and os.path.exists(manifest):
            status = "skip"
        else:
            r = subprocess.run(
                [sys.executable, os.path.join(RIG_ROOT, "capture.py"),
                 "--board", board_path, "--scenario", scen_path, "--out", args.out,
                 "--min-mem", str(args.min_mem), "--timeout", str(args.timeout), "--steal"])
            status = "ok" if r.returncode == 0 and os.path.exists(out_png) else "FAIL"

        row = {"scenario": scen, "board": bname, "status": status}
        if status != "FAIL":
            row["sha256"] = sha256_file(out_png)
            if args.verify_against:
                ref = os.path.join(args.verify_against, scen, bname + ".png")
                if os.path.exists(ref):
                    ref_hash = sha256_file(ref)
                    row["ref_sha256"] = ref_hash
                    row["identical"] = ref_hash == row["sha256"]
                else:
                    row["identical"] = None
        results.append(row)
        print(f"[{i+1}/{len(pairs)}] {scen} x {bname}: {status}"
              + (f" identical={row.get('identical')}" if args.verify_against else ""),
              flush=True)

    summary = {
        "scenarios_dir": args.scenarios,
        "out": args.out,
        "elapsed_s": round(time.time() - t0, 1),
        "counts": {
            "total": len(results),
            "ok": sum(r["status"] == "ok" for r in results),
            "skip": sum(r["status"] == "skip" for r in results),
            "fail": sum(r["status"] == "FAIL" for r in results),
        },
        "results": results,
    }
    os.makedirs(args.out, exist_ok=True)
    with open(os.path.join(args.out, "summary.json"), "w") as f:
        json.dump(summary, f, indent=2)

    print(f"\n== {summary['counts']} in {summary['elapsed_s']}s")
    if args.verify_against:
        ident = sum(1 for r in results if r.get("identical") is True)
        diff = [r for r in results if r.get("identical") is False]
        print(f"determinism: {ident}/{len(results)} byte-identical; {len(diff)} mismatches")
        for r in diff:
            print(f"  MISMATCH {r['scenario']} x {r['board']}")
        if args.det_report:
            with open(args.det_report, "w") as f:
                f.write("| scenario | board | run-1 sha256 (refs) | run-2 sha256 (cold rerun) | identical |\n")
                f.write("|---|---|---|---|---|\n")
                for r in results:
                    f.write(f"| {r['scenario']} | {r['board']} | `{r.get('ref_sha256','-')[:16]}` "
                            f"| `{r.get('sha256','-')[:16]}` | {r.get('identical')} |\n")
    if summary["counts"]["fail"]:
        sys.exit(1)


if __name__ == "__main__":
    main()
