#!/usr/bin/env python3
"""create-oracle — the item-creation counterpart to the RunAction M4 oracle.

`pcbui create <kind>` is dialog-bound in the GUI (DRAWING_TOOL pops a modal), so
the IPC RunAction oracle can't drive it. Instead we verify each new capability
three ways, the sanctioned Phase-2/-3 pattern:

  (a) ACCEPT+PRESERVE: run `pcbui create` and `pcbnew.LoadBoard` OUR WRITTEN
      OUTPUT DIRECTLY — no downgrade step: the version-preserving save
      (`save_board_to_string_preserving_version`) writes the file at the
      input's parsed format version (>= 20241229), which the installed KiCad
      9.0.2 opens natively. The runner FAILS a case when LoadBoard returns
      None. The created item must be present with the expected geometry;
      then SaveBoard + reload (KiCad round-trip stable).
  (b) TWIN-DIFF vs the KiCad model: compare our default-derived fields (text
      size/thickness, shape line width, dimension text/style) against the SAME
      board's BOARD_DESIGN_SETTINGS getters (GetTextSize/GetTextThickness/
      GetLineThickness per layer) — i.e. exactly what DRAWING_TOOL would apply.
  (c) the caller also spot-checks a render (`pcbui render`) separately.

Small fixtures only; one pcbnew process at a time (RAM-bound host).

Usage: create-oracle.py [--json OUT] [--bin PATH] [--board FIXTURE]
"""
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
DEFAULT_BIN = os.path.join(ROOT, "target", "debug", "pcbui")
DEFAULT_BOARD = os.path.join(ROOT, "harness", "gui-parity", "boards", "unconnected-netnames.kicad_pcb")
JLC_FP = os.path.join("/root/workspace/jlcpcb", "JLCPCB.pretty", "C0603.kicad_mod")

import pcbnew  # noqa: E402


def run(bin_, board, kind, args, out):
    cmd = [bin_, "create", board, kind] + args + ["--out", out]
    p = subprocess.run(cmd, capture_output=True, text=True)
    if p.returncode != 0:
        raise RuntimeError(f"pcbui create {kind} failed: {p.stderr.strip()}")
    j = json.loads(p.stdout.strip())
    return j["kiids"]


def load(path):
    """`pcbnew.LoadBoard` — a None return means KiCad 9.0.2 REFUSED the file,
    which fails the case loudly (this is the whole point of the oracle)."""
    b = pcbnew.LoadBoard(path)
    if b is None:
        raise RuntimeError(f"pcbnew 9.0.2 rejected {path} (LoadBoard returned None)")
    return b


def find_by_uuid(items, kiid):
    for it in items:
        if it.m_Uuid.AsString() == kiid:
            return it
    return None


def approx(a, b, tol=2):
    return abs(a - b) <= tol


class Case:
    def __init__(self, name):
        self.name = name
        self.accept = False
        self.twin = None  # True / False / None(n-a)
        self.notes = []


def check_text(b, kiid, layer_id, at_iu):
    c = Case("text")
    t = find_by_uuid(b.GetDrawings(), kiid)
    if t is None or t.GetClass() != "PCB_TEXT":
        c.notes.append("text item not found after resave")
        return c
    c.accept = (t.GetText() == "HELLO"
                and approx(t.GetPosition()[0], at_iu[0]) and approx(t.GetPosition()[1], at_iu[1]))
    bds = b.GetDesignSettings()
    want_size = tuple(bds.GetTextSize(layer_id))
    want_thick = bds.GetTextThickness(layer_id)
    c.twin = (tuple(t.GetTextSize()) == want_size and t.GetTextThickness() == want_thick)
    c.notes.append(f"size {tuple(t.GetTextSize())}=={want_size}, thick {t.GetTextThickness()}=={want_thick}")
    return c


def check_shape(b, kiid, kind, layer_id, want_fill):
    c = Case(kind)
    s = find_by_uuid(b.GetDrawings(), kiid)
    if s is None or s.GetClass() != "PCB_SHAPE":
        c.notes.append("shape not found")
        return c
    stype = s.GetShapeStr()
    c.accept = stype.lower().startswith(kind[:4]) or (kind == "poly" and "poly" in stype.lower())
    bds = b.GetDesignSettings()
    want_w = bds.GetLineThickness(layer_id)
    c.twin = (s.GetWidth() == want_w)
    c.notes.append(f"shape={stype} width {s.GetWidth()}=={want_w}")
    if want_fill:
        c.notes.append(f"filled={s.IsFilled()}")
        c.accept = c.accept and s.IsFilled()
    return c


def check_dim(b, kiid, layer_id):
    c = Case("dimension")
    d = find_by_uuid(b.GetDrawings(), kiid)
    if d is None or "DIM" not in d.GetClass().upper():
        c.notes.append("dimension not found")
        return c
    # pcbnew re-runs Update() on load: if its recomputed text matches what we
    # serialized, our updateText port is faithful.
    txt = d.GetText()
    c.accept = (txt == "25.0000 mm")
    bds = b.GetDesignSettings()
    c.twin = (d.GetLineThickness() == bds.GetLineThickness(layer_id)
              and tuple(d.GetTextSize()) == tuple(bds.GetTextSize(layer_id)))
    c.notes.append(f"recomputed text={txt!r}, lineThk {d.GetLineThickness()}=={bds.GetLineThickness(layer_id)}")
    return c


def check_footprint(b, kiid, ref, at_iu):
    c = Case("footprint")
    fp = None
    for f in b.GetFootprints():
        if f.m_Uuid.AsString() == kiid:
            fp = f
            break
    if fp is None:
        c.notes.append("footprint not found")
        return c
    c.accept = (fp.GetReference() == ref
                and approx(fp.GetPosition()[0], at_iu[0]) and approx(fp.GetPosition()[1], at_iu[1])
                and fp.GetPadCount() >= 1)
    c.twin = None
    c.notes.append(f"ref={fp.GetReference()} pads={fp.GetPadCount()} pos={tuple(fp.GetPosition())}")
    return c


def resave_reload(b):
    """SaveBoard then reload — proves KiCad round-trips our creation."""
    tmp = tempfile.NamedTemporaryFile(suffix=".kicad_pcb", delete=False).name
    pcbnew.SaveBoard(tmp, b)
    return load(tmp)


def main():
    args = sys.argv[1:]
    bin_ = DEFAULT_BIN
    board = DEFAULT_BOARD
    out_json = None
    if "--bin" in args:
        bin_ = args[args.index("--bin") + 1]
    if "--board" in args:
        board = args[args.index("--board") + 1]
    if "--json" in args:
        out_json = args[args.index("--json") + 1]

    tmp = tempfile.mkdtemp(prefix="create-oracle-")
    results = []

    def do(kind, cargs, checker):
        our = os.path.join(tmp, f"{kind}.kicad_pcb")
        try:
            kiids = run(bin_, board, kind, cargs, our)
            # LoadBoard OUR OUTPUT directly (no downgrade) — raises when
            # pcbnew 9.0.2 refuses the file.
            b = load(our)
            b = resave_reload(b)  # KiCad round-trip
            c = checker(b, kiids[0])
        except Exception as e:  # LoadBoard None / create failure → case FAIL
            c = Case(kind)
            c.notes.append(str(e))
        results.append(c)

    F_SILK = pcbnew.F_SilkS
    F_CU = pcbnew.F_Cu
    EDGE = pcbnew.Edge_Cuts
    DWGS = pcbnew.Dwgs_User

    do("text", ["--at", "10,10", "--content", "HELLO", "--layer", "F.SilkS"],
       lambda b, k: check_text(b, k, F_SILK, (10_000_000, 10_000_000)))
    do("line", ["--start", "0,0", "--end", "20,5", "--layer", "F.SilkS"],
       lambda b, k: check_shape(b, k, "line", F_SILK, False))
    do("rect", ["--start", "0,0", "--end", "10,8", "--layer", "F.Cu", "--fill"],
       lambda b, k: check_shape(b, k, "rect", F_CU, True))
    do("circle", ["--center", "5,5", "--radius", "3", "--layer", "Edge.Cuts"],
       lambda b, k: check_shape(b, k, "circle", EDGE, False))
    do("arc", ["--start", "0,0", "--mid", "5,5", "--end", "10,0", "--layer", "F.SilkS"],
       lambda b, k: check_shape(b, k, "arc", F_SILK, False))
    do("poly", ["--pts", "0,0;10,0;10,10;0,10", "--layer", "F.Cu", "--fill"],
       lambda b, k: check_shape(b, k, "poly", F_CU, True))
    do("dimension", ["--start", "0,0", "--end", "25,0", "--units", "mm"],
       lambda b, k: check_dim(b, k, DWGS))
    if os.path.exists(JLC_FP):
        do("footprint", ["--lib", JLC_FP, "--at", "40,40", "--ref", "C99"],
           lambda b, k: check_footprint(b, k, "C99", (40_000_000, 40_000_000)))

    # Report
    hdr = f"{'kind':12} {'accept':7} {'twin':6}  notes"
    print(hdr)
    print("-" * len(hdr))
    n_accept = n_twin_ok = n_twin_total = 0
    for c in results:
        twin = "n/a" if c.twin is None else ("PASS" if c.twin else "FAIL")
        if c.twin is not None:
            n_twin_total += 1
            n_twin_ok += 1 if c.twin else 0
        n_accept += 1 if c.accept else 0
        print(f"{c.name:12} {'PASS' if c.accept else 'FAIL':7} {twin:6}  {' | '.join(c.notes)}")
    print("-" * len(hdr))
    print(f"accept: {n_accept}/{len(results)}   twin-diff: {n_twin_ok}/{n_twin_total}")

    if out_json:
        with open(out_json, "w") as f:
            json.dump({
                "accept": {"pass": n_accept, "total": len(results)},
                "twin": {"pass": n_twin_ok, "total": n_twin_total},
                "cases": [{"kind": c.name, "accept": c.accept, "twin": c.twin, "notes": c.notes}
                          for c in results],
            }, f, indent=2)
        print(f"wrote {out_json}")

    ok = (n_accept == len(results)) and (n_twin_ok == n_twin_total)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
