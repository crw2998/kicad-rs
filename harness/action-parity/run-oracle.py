#!/usr/bin/env python3
"""Action-parity oracle case runner.

A *case* (cases/<name>.json) is a declarative action-parity fixture:

    {
      "name": "rotate-ccw-C1",
      "board": "interf_u",                    // key in fixtures.json
      "select": {"footprint_ref": ["C1"]},    // see resolve_selection()
      "actions": ["pcbnew.InteractiveEdit.rotateCcw"],
      "expect": "mutate",                      // mutate | no-op | invalid
      "family": "InteractiveEdit",
      "note": "..."
    }

Running a case boots ONE real pcbnew 9.0.2 (session.py), records the board text
(SaveDocumentToString) BEFORE, AFTER the action(s), and AFTER an undo, and writes:

    oracle-refs/<name>/before.kicad_pcb.txt.gz
    oracle-refs/<name>/after.kicad_pcb.txt.gz
    oracle-refs/<name>/after_undo.kicad_pcb.txt.gz
    oracle-refs/<name>/meta.json

meta.json records the resolved selection KIIDs, the RunAction status, whether the
action mutated the board, and whether the undo round-trip restored the pre-state
(raw and UUID-normalized -- see normalize.py; undo regenerates the affected
footprint's child-text UUIDs, so the normalized check is the meaningful one).

Determinism mode (--determinism) runs the case twice in two cold sessions and
asserts the AFTER texts match (raw first, then UUID-normalized).

Ground-truth serialization = SaveDocumentToString (get_as_string): a single IPC
call, byte-deterministic across cold runs (verified). The on-disk save() uses
KiCad's canonical multi-line file format but needs a file round-trip; both are
deterministic -- get_as_string is primary, on-disk offered via --also-disk.
"""

import os
import sys
import json
import gzip
import time
import argparse
import difflib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from session import IpcSession  # noqa: E402
from normalize import normalize, canonicalize_uuids  # noqa: E402

FIXTURES = json.load(open(os.path.join(HERE, "fixtures.json")))["boards"]
GUI_BOARDS = os.path.join(HERE, "..", "gui-parity")


def board_path(key):
    b = FIXTURES[key]
    p = b["path"]
    if b.get("path_relative_to") == "gui-parity-boards":
        return os.path.abspath(os.path.join(GUI_BOARDS, p))
    return p


def resolve_selection(s, sel):
    """Apply a case's selection spec; return the list of selected KIID strings."""
    if not sel or sel.get("none"):
        s.clear_selection()
        return []
    if "footprint_ref" in sel:
        items = s.select_footprints_by_ref(sel["footprint_ref"])
        return [it.id.value for it in items]
    if "kiid" in sel:
        items = s.select_by_kiids(sel["kiid"])
        return [it.id.value for it in items]
    if "type" in sel:
        s.clear_selection()
        getter = {"track": "get_tracks", "via": "get_vias", "zone": "get_zones",
                  "shape": "get_shapes", "footprint": "get_footprints",
                  "text": "get_text", "dimension": "get_dimensions"}[sel["type"]]
        allitems = list(getattr(s.board, getter)())
        if sel.get("unlocked"):
            # avoid the "Locked Items" modal on boards with frozen items
            allitems = [it for it in allitems
                        if not getattr(it, "locked", False)]
        if "index" in sel:
            items = [allitems[i] for i in sel["index"]]
        else:
            items = allitems[:sel.get("n", 1)]
        if items:
            s.board.add_to_selection(items)
        return [it.id.value for it in items]
    raise ValueError(f"unknown selection spec: {sel}")


def diff_summary(a, b, maxlines=8):
    d = [ln for ln in difflib.unified_diff(a.splitlines(), b.splitlines(),
                                           lineterm="", n=0)
         if ln.startswith(("+", "-")) and not ln.startswith(("+++", "---"))]
    return {"changed_lines": len(d), "sample": d[:maxlines]}


def write_gz(path, text):
    with gzip.open(path, "wt", encoding="utf-8") as f:
        f.write(text)


def apply_actions(s, case, timeout):
    """Select + run the case's action(s). Returns (statuses, after_text)."""
    resolve_selection(s, case.get("select"))
    statuses = []
    for act in case["actions"]:
        r = s.run_action_guarded(act, timeout=timeout)
        statuses.append(r)
        if r["status"] not in ("ok",):
            break
        s.recover()
    after = s.board_text() if not s.session_dead() else None
    return statuses, after


def run_case(case, args):
    name = case["name"]
    bpath = board_path(case["board"])
    outdir = os.path.join(HERE, "oracle-refs", name)
    os.makedirs(outdir, exist_ok=True)

    s = IpcSession(bpath)
    s.start()
    t0 = time.time()
    try:
        before = s.board_text()
        sel_kiids = None
        # capture resolved selection for the meta (re-resolve deterministically)
        sel_kiids = resolve_selection(s, case.get("select"))
        statuses = []
        for act in case["actions"]:
            r = s.run_action_guarded(act, timeout=args.timeout)
            statuses.append(r)
            if r["status"] != "ok":
                break
            s.recover()
        after = s.board_text()
        mutated = after != before
        # undo (one per successful mutating action). recover first: some actions
        # return RAS_OK but leave the frame briefly AS_BUSY (a follow-on interactive
        # sub-state), which would make the undo RunAction fail.
        n_ok = sum(1 for r in statuses if r["status"] == "ok")
        for _ in range(max(1, n_ok)):
            s.recover()
            s.undo()
            time.sleep(0.25)
            s.recover()
        after_undo = s.board_text()

        undo_raw = after_undo == before
        undo_norm = normalize(after_undo) == normalize(before)

        write_gz(os.path.join(outdir, "before.kicad_pcb.txt.gz"), before)
        write_gz(os.path.join(outdir, "after.kicad_pcb.txt.gz"), after)
        write_gz(os.path.join(outdir, "after_undo.kicad_pcb.txt.gz"), after_undo)

        meta = {
            "name": name,
            "board": case["board"],
            "board_path": bpath,
            "actions": case["actions"],
            "family": case.get("family"),
            "selection_spec": case.get("select"),
            "selection_kiids": sel_kiids,
            "run_statuses": statuses,
            "mutated": mutated,
            "expect": case.get("expect"),
            "expect_met": (
                (case.get("expect") == "mutate" and mutated) or
                (case.get("expect") == "no-op" and not mutated) or
                (case.get("expect") == "invalid"
                 and any(st["status"] == "invalid" for st in statuses)) or
                case.get("expect") is None),
            "diff_before_after": diff_summary(before, after),
            "undo_restores_raw": undo_raw,
            "undo_restores_normalized": undo_norm,
            "sizes": {"before": len(before), "after": len(after),
                      "after_undo": len(after_undo)},
            "elapsed_s": round(time.time() - t0, 1),
            "kicad": s.kicad.get_version().full_version,
            "kipy": "0.7.1",
            "serialization": "SaveDocumentToString",
        }
        if args.also_disk:
            disk = s.save_board_file()
            write_gz(os.path.join(outdir, "after_undo.disk.kicad_pcb.txt.gz"), disk)
            meta["disk_format_recorded"] = True
        json.dump(meta, open(os.path.join(outdir, "meta.json"), "w"), indent=2)
        print(f"[oracle] {name}: statuses={[st['status'] for st in statuses]} "
              f"mutated={mutated} expect_met={meta['expect_met']} "
              f"undo_norm={undo_norm} ({meta['elapsed_s']}s)", flush=True)
        return meta
    finally:
        s.close()


def run_determinism(case, args):
    """Run the case's actions twice in cold sessions; compare AFTER texts."""
    bpath = board_path(case["board"])
    afters = []
    for i in range(2):
        s = IpcSession(bpath)
        s.start()
        try:
            _, after = apply_actions(s, case, args.timeout)
            afters.append(after)
        finally:
            s.close()
        time.sleep(1)
    raw_eq = afters[0] == afters[1]
    norm_eq = normalize(afters[0]) == normalize(afters[1])
    print(f"[determinism] {case['name']}: raw_equal={raw_eq} "
          f"normalized_equal={norm_eq}", flush=True)
    if not raw_eq:
        d = diff_summary(afters[0], afters[1])
        print(f"  raw diff lines={d['changed_lines']} sample={d['sample'][:4]}",
              flush=True)
    return {"name": case["name"], "raw_equal": raw_eq, "normalized_equal": norm_eq}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("cases", nargs="+", help="case json files (or dir)")
    ap.add_argument("--timeout", type=float, default=8.0)
    ap.add_argument("--determinism", action="store_true",
                    help="run twice cold and compare AFTER texts")
    ap.add_argument("--also-disk", action="store_true",
                    help="also record the on-disk canonical save() form")
    ap.add_argument("--min-mem", type=int, default=1000)
    args = ap.parse_args()

    paths = []
    for c in args.cases:
        if os.path.isdir(c):
            paths += sorted(os.path.join(c, f) for f in os.listdir(c)
                            if f.endswith(".json"))
        else:
            paths.append(c)

    summary = []
    for p in paths:
        case = json.load(open(p))
        # memory gate
        while True:
            with open("/proc/meminfo") as f:
                avail = next(int(l.split()[1]) // 1024 for l in f
                             if l.startswith("MemAvailable:"))
            if avail >= args.min_mem:
                break
            print(f"[oracle] waiting for RAM ({avail}MB < {args.min_mem}MB)", flush=True)
            time.sleep(30)
        try:
            if args.determinism:
                summary.append(run_determinism(case, args))
            else:
                m = run_case(case, args)
                summary.append({"name": m["name"], "expect_met": m["expect_met"],
                                "undo_norm": m["undo_restores_normalized"]})
        except Exception as e:
            import traceback
            traceback.print_exc()
            summary.append({"name": case["name"], "error": repr(e)[:200]})
    print("\n[oracle] SUMMARY:", json.dumps(summary, indent=2), flush=True)


if __name__ == "__main__":
    main()
