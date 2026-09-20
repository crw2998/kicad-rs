#!/usr/bin/env python3
"""Oracle verification for the Rust tool layer (kicad-pcb-tools + `pcbui act`).

For each recorded case (oracle-refs/<name>/):
  1. load before.kicad_pcb.txt (the recorded pre-state),
  2. apply the case's action(s) via `pcbui act` against the recorded selection
     KIIDs, capturing the after board and an undo round-trip,
  3. compare, UUID-normalized, against the recorded ground truth.

Both sides are routed through OUR parser+serializer (`pcbui act <b> <noop>` re-
serializes a board unchanged), so KiCad-vs-ours header/format differences cancel
and only the semantic board content is compared. `normalize.py` canonicalizes
UUIDs positionally (the KiCad undo path regenerates child KIIDs; ours restores
the originals — both normalize equal).

Usage:
  python3 verify-rust.py [oracle-refs/<name> ...]     # default: all cases
  python3 verify-rust.py --json results.json
"""

import os
import sys
import gzip
import json
import argparse
import subprocess
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from normalize import normalize  # noqa: E402

REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
PCBUI = os.path.join(REPO, "target", "debug", "pcbui")
FIXTURES = json.load(open(os.path.join(HERE, "fixtures.json")))["boards"]
GUI_BOARDS = os.path.join(HERE, "..", "gui-parity")
NOOP_ACTION = "common.Interactive.duplicate"  # registered no-op: re-serialize only


# The three stock fixtures were recorded against an *installed* KiCad's
# /usr/share/kicad/demos. Those same demo projects live in the upstream tree
# CONVENTIONS.md pins as the corpus, so on a box with no KiCad installed we fall
# back to the corpus copy. This matters for project_for(): without the sibling
# .kicad_pro, netclass-dependent actions (changeTrackWidth) silently lose the
# netclass width and mismatch the oracle. Install path first; corpus only as a
# fallback. NOTE: custom_pads_test has NO corpus equivalent (it is not in the
# upstream demos/), so it keeps the install-only path.
CORPUS_DEMOS = os.environ.get("KICAD_SRC", "/root/workspace/kicad") + "/demos"
CORPUS_FALLBACK = {
    "interf_u": CORPUS_DEMOS + "/interf_u/interf_u.kicad_pcb",
    "pic_programmer": CORPUS_DEMOS + "/pic_programmer/pic_programmer.kicad_pcb",
}


def board_path(key):
    b = FIXTURES[key]
    p = b["path"]
    if b.get("path_relative_to") == "gui-parity-boards":
        return os.path.abspath(os.path.join(GUI_BOARDS, p))
    if not os.path.exists(p) and key in CORPUS_FALLBACK:
        alt = CORPUS_FALLBACK[key]
        if os.path.exists(alt):
            return alt
    return p


def project_for(key):
    """The sibling .kicad_pro of a fixture board (for netclass-dependent ops)."""
    p = board_path(key)
    pro = os.path.splitext(p)[0] + ".kicad_pro"
    return pro if os.path.exists(pro) else None


def read_gz(path):
    with gzip.open(path, "rt", encoding="utf-8") as f:
        return f.read()


def run_pcbui(args):
    r = subprocess.run([PCBUI] + args, capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"pcbui {args}: {r.stderr.strip()}")
    return r.stdout


_RT = [0]


def our_roundtrip(text, tmp):
    """Route a board text through OUR parser+serializer (load + no-op + save)."""
    _RT[0] += 1
    src = os.path.join(tmp, f"rt_in_{_RT[0]}.kicad_pcb")
    dst = os.path.join(tmp, f"rt_out_{_RT[0]}.kicad_pcb")
    open(src, "w").write(text)
    run_pcbui(["act", src, NOOP_ACTION, "--out", dst, "--quiet"])
    return open(dst).read()


def verify_case(case_dir, tmp):
    name = os.path.basename(case_dir.rstrip("/"))
    meta = json.load(open(os.path.join(case_dir, "meta.json")))
    actions = meta["actions"]
    kiids = meta.get("selection_kiids") or []
    family = meta.get("family", "?")
    board = meta["board"]

    before = read_gz(os.path.join(case_dir, "before.kicad_pcb.txt.gz"))
    after = read_gz(os.path.join(case_dir, "after.kicad_pcb.txt.gz"))

    before_path = os.path.join(tmp, "before.kicad_pcb")
    after_out = os.path.join(tmp, "after_ours.kicad_pcb")
    undo_out = os.path.join(tmp, "undo_ours.kicad_pcb")
    open(before_path, "w").write(before)

    args = ["act", before_path, ",".join(actions), "--items", ",".join(kiids),
            "--out", after_out, "--undo-out", undo_out,
            "--undo-count", str(len(actions)), "--quiet"]
    pro = project_for(board)
    if pro:
        args += ["--project", pro]
    out = run_pcbui(args)

    # Expected sides, routed through our serializer.
    expected_after = normalize(our_roundtrip(after, tmp))
    expected_undo = normalize(our_roundtrip(before, tmp))
    actual_after = normalize(open(after_out).read())
    actual_undo = normalize(open(undo_out).read())

    after_match = expected_after == actual_after
    undo_match = expected_undo == actual_undo

    return {
        "name": name, "family": family, "actions": actions,
        "after_match": after_match, "undo_match": undo_match,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("cases", nargs="*", help="oracle-refs/<name> dirs (default: all)")
    ap.add_argument("--json", help="write results json")
    ap.add_argument("-v", "--verbose", action="store_true")
    args = ap.parse_args()

    refs = os.path.join(HERE, "oracle-refs")
    if args.cases:
        dirs = args.cases
    else:
        dirs = sorted(os.path.join(refs, d) for d in os.listdir(refs)
                      if os.path.isdir(os.path.join(refs, d))
                      and os.path.exists(os.path.join(refs, d, "meta.json")))

    results = []
    with tempfile.TemporaryDirectory() as tmp:
        for d in dirs:
            try:
                r = verify_case(d, tmp)
            except Exception as e:
                r = {"name": os.path.basename(d.rstrip("/")), "family": "?",
                     "after_match": False, "undo_match": False, "error": repr(e)[:200]}
            results.append(r)
            flag = "OK " if (r["after_match"] and r["undo_match"]) else "FAIL"
            extra = ""
            if not r["after_match"]:
                extra += " after!=oracle"
            if not r["undo_match"]:
                extra += " undo!=before"
            if r.get("error"):
                extra += " ERR:" + r["error"]
            print(f"[{flag}] {r['name']:24} after={r['after_match']!s:5} "
                  f"undo={r['undo_match']!s:5}{extra}", flush=True)

    n = len(results)
    after_ok = sum(1 for r in results if r["after_match"])
    undo_ok = sum(1 for r in results if r["undo_match"])
    both = sum(1 for r in results if r["after_match"] and r["undo_match"])
    print(f"\n[verify] {both}/{n} full pass  |  after {after_ok}/{n}  undo {undo_ok}/{n}")

    if args.json:
        json.dump({"results": results,
                   "totals": {"n": n, "after_ok": after_ok, "undo_ok": undo_ok, "both": both}},
                  open(args.json, "w"), indent=2)
    return 0 if both == n else 1


if __name__ == "__main__":
    sys.exit(main())
