#!/usr/bin/env python3
"""Generate the M0 noise-floor compare manifests (parity-compare `batch` format).

GL-vs-Cairo per (board, view, aa) over refs/noise-floor:
  - pairs-t2.json     : tier t2, no class -> info-only metrics (similarity,
                        AA-aware mismatch). ref = Cairo capture, test = GL.
  - pairs-t1-aa0.json : tier t1, channel_tol 0, for the aa0 pairs only.
                        EXPECTED to fail (GL bakes analytic shader AA into
                        geometry edges regardless of the AA mode setting);
                        run for the mismatch numbers, not the verdict.

Run from harness/gui-parity/:
  python3 noise-floor/gen-pairs.py
  ../../target/debug/parity-compare batch noise-floor/pairs-t2.json \
      --out noise-floor/report-t2.json --md noise-floor/report-t2.md
  ../../target/debug/parity-compare batch noise-floor/pairs-t1-aa0.json \
      --out noise-floor/report-t1-aa0.json --md noise-floor/report-t1-aa0.md
"""

import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
RIG = os.path.dirname(HERE)

fit_boards = [b["name"] for b in json.load(open(os.path.join(RIG, "boards-nf.json")))["boards"]]
layer_boards = [b["name"] for b in
                json.load(open(os.path.join(RIG, "boards-nf-layers.json")))["boards"]]

VIEWS = [("fit", fit_boards), ("fcu", layer_boards), ("bcu", layer_boards)]


def png(backend, aa, view, board):
    # relative to the pairs.json location (noise-floor/)
    return f"../refs/noise-floor/{backend}-aa{aa}-{view}/{board}.png"


t2, t1 = [], []
for view, boards in VIEWS:
    for aa in (0, 2):
        for b in boards:
            ref, test = png("ca", aa, view, b), png("gl", aa, view, b)
            t2.append({"label": f"{b}-{view}-aa{aa}", "tier": "t2",
                       "ref": ref, "test": test})
            if aa == 0:
                t1.append({"label": f"{b}-{view}-aa0-t1", "tier": "t1",
                           "ref": ref, "test": test, "channel_tol": 0})

missing = [p[k] for p in t2 + t1 for k in ("ref", "test")
           if not os.path.exists(os.path.join(HERE, p[k]))]
if missing:
    raise SystemExit("missing refs:\n" + "\n".join(sorted(set(missing))))

json.dump({"pairs": t2}, open(os.path.join(HERE, "pairs-t2.json"), "w"), indent=2)
json.dump({"pairs": t1}, open(os.path.join(HERE, "pairs-t1-aa0.json"), "w"), indent=2)
print(f"pairs-t2.json: {len(t2)} pairs; pairs-t1-aa0.json: {len(t1)} pairs")
