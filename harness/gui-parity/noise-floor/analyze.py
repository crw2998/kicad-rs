#!/usr/bin/env python3
"""Derive thresholds.json + REPORT.md tables from the noise-floor batch reports.

Inputs (produced by parity-compare batch, see gen-pairs.py):
  noise-floor/report-t2.json      -- t2 info metrics for every GL-vs-Cairo pair
  noise-floor/report-t1-aa0.json  -- strict t1 (channel_tol 0) for the aa0 pairs

Classes:
  aa0-fit / aa2-fit    -- all-layers zoom-to-fit pairs at that AA setting
  aa0-layer / aa2-layer -- F.Cu-only + B.Cu-only pairs

Derivation rule (documented in REPORT.md): per class take the WORST observed
GL-vs-Cairo pair and add a safety margin:
  min_similarity      = worst_similarity - 0.005
  max_aa_mismatch_pct = worst_aa_mismatch_pct * 1.25
Outliers (|value - median| > OUTLIER_K * IQR-ish spread) are printed for manual
review; exclusion from derivation is done via EXCLUDE below, with the reason
documented in REPORT.md.

Writes ../thresholds.json (harness/gui-parity/thresholds.json) and prints the
per-class stat tables as markdown to stdout (pasted into REPORT.md).
"""

import json
import os
import statistics

HERE = os.path.dirname(os.path.abspath(__file__))
RIG = os.path.dirname(HERE)

# label -> reason; excluded from threshold derivation, kept in the tables.
EXCLUDE = {}

MARGIN_SIM = 0.005
MISMATCH_FACTOR = 1.25


def load(name):
    return json.load(open(os.path.join(HERE, name)))["results"]


def cls_of(label):
    # label = <board>-<view>-aa<n>
    parts = label.rsplit("-", 2)
    view, aa = parts[1], parts[2]
    return f"{aa}-fit" if view == "fit" else f"{aa}-layer"


def main():
    t2 = load("report-t2.json")
    t1 = {e["label"].replace("-t1", ""): e["report"] for e in load("report-t1-aa0.json")}

    rows = []
    for e in t2:
        r = e["report"]
        label = e["label"]
        rows.append({
            "label": label,
            "class": cls_of(label),
            "similarity": r["similarity"],
            "aa_mismatch_pct": r["aa_mismatch_pct"],
            "luma_mean": r["luma_diff_mean"],
            "t1_mismatch_pct": t1.get(label, {}).get("mismatch_pct"),
        })

    classes = sorted({r["class"] for r in rows})
    thresholds = {}
    print("## Per-class distribution\n")
    print("| class | n | similarity min/med/max | aa-mismatch%% min/med/max | worst pair |")
    print("|---|---|---|---|---|")
    for c in classes:
        grp = [r for r in rows if r["class"] == c and r["label"] not in EXCLUDE]
        sims = sorted(r["similarity"] for r in grp)
        mism = sorted(r["aa_mismatch_pct"] for r in grp)
        worst_sim = min(grp, key=lambda r: r["similarity"])
        worst_mis = max(grp, key=lambda r: r["aa_mismatch_pct"])
        thresholds[c] = {
            "min_similarity": round(sims[0] - MARGIN_SIM, 4),
            "max_aa_mismatch_pct": round(mism[-1] * MISMATCH_FACTOR, 3),
        }
        print(f"| {c} | {len(grp)} | {sims[0]:.4f} / {statistics.median(sims):.4f} / "
              f"{sims[-1]:.4f} | {mism[0]:.3f} / {statistics.median(mism):.3f} / "
              f"{mism[-1]:.3f} | sim: {worst_sim['label']}, mism: {worst_mis['label']} |")

        # outlier flag: > 3x the median absolute deviation from the median
        med_s = statistics.median(sims)
        mad_s = statistics.median([abs(s - med_s) for s in sims]) or 1e-9
        med_m = statistics.median(mism)
        mad_m = statistics.median([abs(m - med_m) for m in mism]) or 1e-9
        for r in grp:
            flags = []
            if (med_s - r["similarity"]) / mad_s > 6:
                flags.append(f"similarity {r['similarity']:.4f} (median {med_s:.4f})")
            if (r["aa_mismatch_pct"] - med_m) / mad_m > 6:
                flags.append(f"aa-mismatch {r['aa_mismatch_pct']:.3f}% (median {med_m:.3f}%)")
            if flags:
                print(f"  OUTLIER {r['label']}: " + "; ".join(flags))

    print("\n## Per-pair metrics\n")
    print("| pair | class | similarity | aa-mismatch % | luma mean | t1 mismatch % (aa0) |")
    print("|---|---|---|---|---|---|")
    for r in sorted(rows, key=lambda r: (r["class"], r["label"])):
        t1s = f"{r['t1_mismatch_pct']:.3f}" if r["t1_mismatch_pct"] is not None else "-"
        ex = " (EXCLUDED)" if r["label"] in EXCLUDE else ""
        print(f"| {r['label']}{ex} | {r['class']} | {r['similarity']:.5f} | "
              f"{r['aa_mismatch_pct']:.4f} | {r['luma_mean']:.3f} | {t1s} |")

    out = os.path.join(RIG, "thresholds.json")
    with open(out, "w") as f:
        json.dump(thresholds, f, indent=2)
        f.write("\n")
    print(f"\nwrote {out}: {json.dumps(thresholds)}")


if __name__ == "__main__":
    main()
