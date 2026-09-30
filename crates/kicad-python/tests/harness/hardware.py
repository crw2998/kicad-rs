"""Hardware regression inputs: the phasedarray controller and microphone
boards, run as *temporary copies* with explicit supplier/exclusion
configuration.

Configuration applied to each copy (never to the originals, whose hashes are
recorded before and verified after):

* every footprint listed in the audited ``jlc-smt-bom.csv`` stays in the
  assembly scope and, when that BOM has a supplier code for it, gets an
  ``LCSC Part #`` property (the boards carry no supplier fields of their
  own; a manufacturer part number is *not* an LCSC code, so a blank code
  stays blank);
* every other footprint is marked ``exclude_from_pos_files`` and
  ``exclude_from_bom`` (the audited SMT set is the assembly scope).

The audited ``jlc-smt-cpl.csv`` is compared with the plugin's positions.csv
for review. A match is not required: the audited CPL came from a different
exporter, and a passing plugin comparison does not certify supplier models.
"""

from __future__ import annotations

import csv
import hashlib
import os
import re
import shutil
import subprocess

BOARDS = [
    # (case name, KiCad 9 board path, audited JLC directory, native source board)
    ("hw-controller", "cad/kicad9-pcb/controller/mic-controller", "jlcpcb/E3-D1/controller",
     "cad/native/controller/mic-controller"),
    ("hw-module", "cad/kicad9-pcb/module/mic-module", "jlcpcb/E3-D1/module",
     "cad/native/module/mic-module"),
]


def prepare_native_copies(root, out_dir):
    """Configured copies of the *native* (kicad-rs / KiCad master format)
    source boards. KiCad 9.0.2 cannot read them, so they run on kicad-rs
    only; their BOM/CPL must equal the KiCad 9 conversions'."""
    copies = []
    for name, _rel, jlc, native in BOARDS:
        board = os.path.join(root, native + ".kicad_pcb")
        if not os.path.isfile(board):
            continue
        dst = os.path.join(out_dir, name + "-native")
        shutil.rmtree(dst, ignore_errors=True)
        shutil.copytree(os.path.dirname(board), dst)
        with open(os.path.join(root, jlc, "jlc-smt-bom.csv"), encoding="utf-8-sig") as f:
            bom = list(csv.DictReader(f))
        configured = configure_copy(os.path.join(dst, os.path.basename(native) + ".kicad_pcb"), bom)
        copies.append({"case": name, "board_dir": dst, "board_name": os.path.basename(native),
                       "original": board, "original_sha256": _sha(board), "configured": configured})
    return copies


def _sha(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def _git_rev(root):
    try:
        return subprocess.run(["git", "-C", root, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    except OSError:
        return None


def _footprint_spans(text):
    """(start, end) character spans of top-level ``(footprint ...)`` blocks."""
    spans = []
    depth = 0
    i, n = 0, len(text)
    start = None
    in_str = False
    while i < n:
        c = text[i]
        if in_str:
            if c == "\\":
                i += 2
                continue
            if c == '"':
                in_str = False
        elif c == '"':
            in_str = True
        elif c == "(":
            depth += 1
            if depth == 2 and text.startswith("(footprint ", i):
                start = i
        elif c == ")":
            if depth == 2 and start is not None:
                spans.append((start, i + 1))
                start = None
            depth -= 1
        i += 1
    return spans


def _q(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def configure_copy(board_path, bom_rows):
    with open(board_path, encoding="utf-8") as f:
        text = f.read()
    supplier = {}
    for row in bom_rows:
        for ref in [r.strip() for r in row["Designator"].split(",") if r.strip()]:
            supplier[ref] = row["LCSC Part #"].strip()
    out, last = [], 0
    configured = {"supplier": 0, "excluded": 0}
    for s, e in _footprint_spans(text):
        block = text[s:e]
        m = re.search(r'\(property "Reference" "((?:[^"\\]|\\.)*)"', block)
        ref = m.group(1) if m else ""
        if ref in supplier and not supplier[ref]:
            configured["in_scope_without_code"] = configured.get("in_scope_without_code", 0) + 1
        elif ref in supplier:
            # Insert the supplier property right after the Reference property.
            ref_start = m.start()
            depth, j = 0, ref_start
            while True:
                if block[j] == "(":
                    depth += 1
                elif block[j] == ")":
                    depth -= 1
                    if depth == 0:
                        break
                j += 1
            prop = (f'\n\t\t(property "LCSC Part #" {_q(supplier[ref])} (at 0 0 0) (layer "F.Fab") (hide yes)'
                    f' (effects (font (size 1 1) (thickness 0.15))))')
            block = block[: j + 1] + prop + block[j + 1:]
            configured["supplier"] += 1
        else:
            if re.search(r"\(attr[^)]*\)", block):
                block = re.sub(r"\(attr([^)]*)\)",
                               lambda mm: "(attr" + mm.group(1) + " exclude_from_pos_files exclude_from_bom)", block, count=1)
            else:
                block = block.replace('\n\t\t(property "Reference"', '\n\t\t(attr exclude_from_pos_files exclude_from_bom)\n\t\t(property "Reference"', 1)
            configured["excluded"] += 1
        out.append(text[last:s])
        out.append(block)
        last = e
    out.append(text[last:])
    with open(board_path, "w", encoding="utf-8") as f:
        f.write("".join(out))
    return configured


def prepare_cases(root, out_dir):
    cases, inputs = [], []
    os.makedirs(out_dir, exist_ok=True)
    for name, rel, jlc, _native in BOARDS:
        board = os.path.join(root, rel + ".kicad_pcb")
        if not os.path.isfile(board):
            raise FileNotFoundError(f"hardware board not found: {board}")
        src_dir = os.path.dirname(board)
        base = os.path.basename(rel)
        originals = {n: _sha(os.path.join(src_dir, n)) for n in sorted(os.listdir(src_dir))
                     if os.path.isfile(os.path.join(src_dir, n))}
        dst = os.path.join(out_dir, name)
        shutil.rmtree(dst, ignore_errors=True)
        shutil.copytree(src_dir, dst)
        with open(os.path.join(root, jlc, "jlc-smt-bom.csv"), encoding="utf-8-sig") as f:
            bom = list(csv.DictReader(f))
        configured = configure_copy(os.path.join(dst, base + ".kicad_pcb"), bom)
        inputs.append({
            "case": name, "board": board, "git_revision": _git_rev(root),
            "original_sha256": originals, "configured": configured,
            "audited_cpl": os.path.join(root, jlc, "jlc-smt-cpl.csv"),
        })
        cases.append({"name": name, "board_dir": dst, "board_name": base,
                      "args": ["--autoTranslate", "--nonInteractive", "--noBackup"],
                      "audited_cpl": os.path.join(root, jlc, "jlc-smt-cpl.csv")})
    return cases, inputs


def verify_originals_unchanged(inputs):
    changed = []
    for rec in inputs:
        src_dir = os.path.dirname(rec["board"])
        for n, h in rec["original_sha256"].items():
            if _sha(os.path.join(src_dir, n)) != h:
                changed.append(os.path.join(src_dir, n))
    return changed


def compare_with_audited_cpl(positions_csv_bytes, audited_cpl_path, tol_mm=0.001, tol_deg=0.01):
    gen = list(csv.DictReader(positions_csv_bytes.decode("utf-8-sig").splitlines()))
    with open(audited_cpl_path, encoding="utf-8-sig") as f:
        aud = list(csv.DictReader(f))
    gmap = {r["Designator"]: r for r in gen}
    amap = {r["Designator"]: r for r in aud}
    rows = []
    for ref in sorted(set(gmap) | set(amap)):
        g, a = gmap.get(ref), amap.get(ref)
        if g is None or a is None:
            rows.append({"ref": ref, "issue": "missing in generated" if g is None else "missing in audited"})
            continue
        dx = float(g["Mid X"]) - float(a["Mid X"])
        dy = float(g["Mid Y"]) - float(a["Mid Y"])
        dr = (float(g["Rotation"]) - float(a["Rotation"])) % 360.0
        dr = min(dr, 360.0 - dr)
        layer_ok = g["Layer"].lower() == a["Layer"].lower()
        if abs(dx) > tol_mm or abs(dy) > tol_mm or dr > tol_deg or not layer_ok:
            rows.append({"ref": ref, "generated": [g["Mid X"], g["Mid Y"], g["Rotation"], g["Layer"]],
                         "audited": [a["Mid X"], a["Mid Y"], a["Rotation"], a["Layer"]]})
    return {"generated": len(gen), "audited": len(aud), "differences": rows}
