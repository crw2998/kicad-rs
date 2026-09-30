#!/usr/bin/env python3
"""Run the Fabrication Toolkit differential suite and write a report.

    run_differential.py --official-python /usr/bin/python3 \
        --rs-python /path/to/venv/bin/python --plugin-root /path/to/Fabrication-Toolkit \
        --out report-dir [--case NAME ...] [--hardware-root /path/to/phasedarray]

Exit status is non-zero if any case fails its expectation. A case passes when
the official run succeeded and every artifact matches (see fabdiff.py), or —
for cases expected to fail — when *both* backends log the plugin failure and
produce no archive.
"""

import argparse
import json
import os
import shutil
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fabdiff  # noqa: E402
import hardware  # noqa: E402

FIXTURES = os.path.join(os.path.dirname(HERE), "fixtures")


def fixture_cases():
    basic = os.path.join(FIXTURES, "fab_basic")
    stale = os.path.join(FIXTURES, "fab_stale_zones")
    bad = os.path.join(FIXTURES, "fab_bad_override")
    return [
        {"name": "basic-autotranslate", "board_dir": basic, "board_name": "fab_basic",
         "args": ["--autoTranslate", "--nonInteractive", "--noBackup"]},
        {"name": "basic-no-translate", "board_dir": basic, "board_name": "fab_basic",
         "args": ["--nonInteractive", "--noBackup"]},
        {"name": "basic-dnp-all-layers-vcut", "board_dir": basic, "board_name": "fab_basic",
         "args": ["--autoTranslate", "--excludeDNP", "--allActiveLayers", "--user1VCut",
                  "--nonInteractive", "--noBackup"]},
        {"name": "basic-alt-edge-extra-layers-archive-name", "board_dir": basic, "board_name": "fab_basic",
         "args": ["--autoTranslate", "--user2AltVCut", "--user1VCut", "--additionalLayers", "F.Fab, User.2",
                  "--archiveName", "${TITLE}_${REVISION}_${COMMENT1}_${COMMENT9}", "--nonInteractive", "--noBackup"]},
        {"name": "stale-zones-autofill", "board_dir": stale, "board_name": "fab_stale_zones",
         "args": ["--autoTranslate", "--autoFill", "--nonInteractive", "--noBackup"]},
        {"name": "stale-zones-no-fill", "board_dir": stale, "board_name": "fab_stale_zones",
         "args": ["--autoTranslate", "--nonInteractive", "--noBackup"]},
        {"name": "bad-override-fails", "board_dir": bad, "board_name": "fab_bad_override",
         "args": ["--autoTranslate", "--nonInteractive", "--noBackup"], "expect_failure": True},
    ]


def _files_for(res, work, case):
    out_dir = res["runs"]["kicad_rs"]["out_dir"]
    return fabdiff.collect_outputs(out_dir)


FILL_AREA_REL_TOL = 1e-4


def known_deviation(res):
    """Classify the *documented* kicad-rs deviations (see COMPATIBILITY.md):

    * ``geometry-equal-loop-start`` — a closed outline traced from another
      start vertex (Clipper2 vs i_overlay output order after Fracture);
    * refilled zone copper (``--autoFill``) whose non-region operations are
      identical and whose region area agrees within FILL_AREA_REL_TOL.

    Returns a description, or None if any other difference exists."""
    notes = []
    m = res["comparison"]["membership"]
    if m["official_only"] or m["kicad_rs_only"] or m["zip_name"][0] != m["zip_name"][1]:
        return None
    for name, f in res["comparison"]["files"].items():
        st = f["status"]
        if st in ("identical", "identical-ignoring-trailing-blanks", "geometry-equal"):
            continue
        if st == "geometry-equal-loop-start":
            notes.append(f"{name}: closed-outline start vertex")
            continue
        if (st == "different" and f.get("non_region_ops_equal") and f.get("header_equal")
                and f.get("attrs_equal") and "--autoFill" in res["args"]):
            (ra, rb) = f["region_metrics"]
            if ra["regions"] == rb["regions"] and abs(ra["region_area_mm2"] - rb["region_area_mm2"]) \
                    <= FILL_AREA_REL_TOL * max(abs(ra["region_area_mm2"]), 1e-9):
                notes.append(f"{name}: refilled zone vertices (area {rb['region_area_mm2']} vs "
                             f"{ra['region_area_mm2']} mm^2)")
                continue
        return None
    return "; ".join(notes) if notes else None


def evaluate(res, expect_failure):
    off, rs = res["runs"]["official"], res["runs"]["kicad_rs"]
    if expect_failure:
        ok = bool(off["failure_logs"]) and bool(rs["failure_logs"]) \
            and not res["artifacts"]["official"] and not res["artifacts"]["kicad_rs"]
        return ok, "both backends logged the plugin failure and wrote no archive" if ok else "failure expectation not met"
    if off["failure_logs"] or not res["artifacts"]["official"]:
        return False, "REFERENCE FAILURE: the official run did not produce outputs (not a parity result)"
    if rs["failure_logs"]:
        return False, "kicad-rs run logged a plugin failure: " + "; ".join(rs["failure_logs"])
    ok = fabdiff.is_pass(res["comparison"])
    return ok, "all artifacts match" if ok else "artifact differences"


def write_markdown(results, path, meta):
    lines = ["# Fabrication Toolkit differential report", ""]
    for k, v in meta.items():
        lines.append(f"- **{k}**: `{v}`")
    lines.append("")
    lines.append("| case | verdict | artifact statuses | note |")
    lines.append("| --- | --- | --- | --- |")
    for r in results:
        v = "PASS" if r["pass"] else ("KNOWN DEVIATION" if r.get("known_deviation") else "FAIL")
        lines.append(f"| {r['case']} | {v} | "
                     f"{', '.join(f'{k}: {v}' for k, v in sorted(r['summary'].items()))} | {r['verdict']} |")
    lines.append("")
    for r in results:
        if not r.get("runs"):
            continue
        lines.append(f"## {r['case']}")
        lines.append("")
        lines.append("Args: `" + " ".join(r["args"]) + "`")
        lines.append("")
        m = r["comparison"]["membership"]
        lines.append(f"- archive name: official `{m['zip_name'][0]}`, kicad-rs `{m['zip_name'][1]}`")
        if m["official_only"] or m["kicad_rs_only"]:
            lines.append(f"- membership differs: official-only {m['official_only']}, kicad-rs-only {m['kicad_rs_only']}")
        for name, fr in sorted(r["comparison"]["files"].items()):
            if fr["status"] in ("identical", "identical-ignoring-trailing-blanks"):
                continue
            lines.append(f"- `{name}`: **{fr['status']}**")
            head = fr.get("text_diff_head") or []
            if head:
                lines.append("")
                lines.append("```diff")
                lines.extend(head[:40])
                lines.append("```")
            if fr.get("first_op_diffs"):
                lines.append("")
                lines.append("```")
                lines.append(json.dumps(fr["first_op_diffs"], indent=1)[:4000])
                lines.append("```")
        review = r.get("audited_cpl_review")
        if review:
            diffs = review.get("differences", [])
            lines.append(f"- audited CPL review: {review.get('generated')} generated vs {review.get('audited')} audited rows, "
                         f"{len(diffs)} rows differ (for human review; not a pass criterion)")
            for d in diffs[:30]:
                lines.append(f"  - `{json.dumps(d)}`")
        for label in ("official", "kicad_rs"):
            run = r["runs"][label]
            if run["failure_logs"]:
                lines.append(f"- {label} failure log: `{run['failure_logs'][0][:300]}`")
        lines.append("")
    with open(path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--official-python", default="/usr/bin/python3")
    ap.add_argument("--rs-python", required=True)
    ap.add_argument("--plugin-root", required=True, help="directory containing the pinned 'plugins' package")
    ap.add_argument("--out", required=True)
    ap.add_argument("--case", action="append", default=[])
    ap.add_argument("--hardware-root", default=None, help="phasedarray checkout (adds hardware cases)")
    ap.add_argument("--keep-work", action="store_true")
    args = ap.parse_args()

    os.makedirs(args.out, exist_ok=True)
    official = fabdiff.probe_backend(args.official_python)
    rs = fabdiff.probe_backend(args.rs_python)
    if rs["backend"] != "kicad-rs":
        raise SystemExit(f"--rs-python does not load the kicad-rs backend: {rs}")
    if official["backend"] == "kicad-rs":
        raise SystemExit("--official-python loads the kicad-rs backend, not KiCad")

    cases = fixture_cases()
    hw_inputs = []
    if args.hardware_root:
        hw_cases, hw_inputs = hardware.prepare_cases(args.hardware_root, os.path.join(args.out, "hardware-inputs"))
        cases += hw_cases
    if args.case:
        cases = [c for c in cases if c["name"] in args.case]

    work = tempfile.mkdtemp(prefix="fabdiff-")
    results = []
    for case in cases:
        res, _ = fabdiff.run_case(case, args.official_python, args.rs_python, args.plugin_root, work)
        ok, verdict = evaluate(res, case.get("expect_failure", False))
        if not ok and not case.get("expect_failure"):
            known = known_deviation(res)
            if known:
                verdict = "KNOWN DEVIATION ONLY: " + known
                res["known_deviation"] = known
        res["pass"], res["verdict"] = ok, verdict
        res["inputs"] = {n: fabdiff.sha256(os.path.join(case["board_dir"], n))
                         for n in sorted(os.listdir(case["board_dir"]))}
        if case.get("audited_cpl"):
            pos = [v for k, v in _files_for(res, work, case).items() if k.endswith("positions.csv")]
            res["audited_cpl_review"] = (hardware.compare_with_audited_cpl(pos[0], case["audited_cpl"])
                                         if pos else {"error": "kicad-rs produced no positions.csv"})
        results.append(res)
        label = "PASS" if ok else ("DEVIATION" if res.get("known_deviation") else "FAIL")
        print(f"{label} {case['name']}: {verdict} {res['summary']}", flush=True)

    native_results = []
    if args.hardware_root:
        for nc in hardware.prepare_native_copies(args.hardware_root, os.path.join(args.out, "hardware-native-inputs")):
            wd = os.path.join(work, nc["case"] + "-native")
            os.makedirs(wd, exist_ok=True)
            run = fabdiff.run_plugin(args.rs_python, args.plugin_root, nc["board_dir"], nc["board_name"],
                                     ["--autoTranslate", "--nonInteractive", "--noBackup"], wd)
            native_files = fabdiff.collect_outputs(run["out_dir"])
            k9 = [r for r in results if r["case"] == nc["case"]][0]
            k9_files = fabdiff.collect_outputs(k9["runs"]["kicad_rs"]["out_dir"])
            same = {n: native_files.get(n) == k9_files.get(n) for n in ("bom.csv", "positions.csv", "designators.csv")}
            ok = all(same.values()) and not run["failure_logs"]
            nc_res = {"case": nc["case"] + "-native-source", "original": nc["original"],
                      "original_sha256": nc["original_sha256"],
                      "unchanged": fabdiff.sha256(nc["original"]) == nc["original_sha256"],
                      "tables_equal_to_kicad9_conversion": same, "failure_logs": run["failure_logs"],
                      "artifacts": sorted(native_files)}
            native_results.append(nc_res)
            print(f"{'PASS' if ok and nc_res['unchanged'] else 'FAIL'} {nc_res['case']}: kicad-rs only; "
                  f"BOM/CPL/designators equal to the KiCad 9 conversion: {same}", flush=True)
            if not (ok and nc_res["unchanged"]):
                results.append({"case": nc_res["case"], "pass": False, "verdict": json.dumps(same), "summary": {},
                                "args": [], "runs": {}, "comparison": {"membership": {"zip_name": (None, None),
                                "official_only": [], "kicad_rs_only": []}, "files": {}}})

    if hw_inputs:
        changed = hardware.verify_originals_unchanged(hw_inputs)
        if changed:
            print("FAIL hardware originals changed:", changed)
            results.append({"case": "hardware-originals-unchanged", "pass": False, "verdict": f"changed: {changed}",
                            "summary": {}, "args": [], "runs": {}, "comparison": {"membership": {"zip_name": (None, None), "official_only": [], "kicad_rs_only": []}, "files": {}}})
        else:
            print("PASS hardware originals unchanged")

    rules = os.path.join(args.plugin_root, "plugins", "transformations.csv")
    meta = {
        "official pcbnew": f"{official['file']} ({official['build']})",
        "kicad-rs pcbnew": f"{rs['file']} ({rs['build']}, revision {rs['revision']})",
        "plugin root": args.plugin_root,
        "transformations.csv sha256": fabdiff.sha256(rules),
    }
    with open(os.path.join(args.out, "report.json"), "w", encoding="utf-8") as f:
        json.dump({"meta": meta, "hardware_inputs": hw_inputs, "native_source_runs": native_results,
                   "results": results}, f, indent=1, default=str)
    write_markdown(results, os.path.join(args.out, "report.md"), meta)
    if not args.keep_work:
        shutil.rmtree(work, ignore_errors=True)
    else:
        print("work dir:", work)
    return 0 if all(r["pass"] or r.get("known_deviation") for r in results) else 1


if __name__ == "__main__":
    sys.exit(main())
