"""Differential harness: run the pinned, unmodified Fabrication Toolkit CLI
under two isolated interpreters (official KiCad 9.0.2 pcbnew and the kicad-rs
backend) and compare every produced artifact.

Comparison policy (per artifact):

* CSV / designators — byte-exact.
* Gerber (layers and drill maps) — byte-exact after dropping only the
  creation-date and generating-software stamps. Otherwise both files are
  parsed; ``geometry-equal`` requires identical units/format declarations
  (``%MO``/``G70``/``G71``, ``%FS``), identical attributes (same stamp
  normalization), identical macros and the same *ordered* operations with
  coordinates converted to exact physical nanometres (zero omission, digits
  and units applied), polarity, region state, interpolation/quadrant mode
  and the resolved aperture *definition* — only D-code numbering may differ.
* Excellon — byte-exact after the same stamp normalization; otherwise
  ``geometry-equal`` requires identical header state (units, zero format,
  FMAT, file-function and other comments), identical tool tables (physical
  diameter + aperture attribute, in definition order) and the same ordered
  hits/routes/slots with tools resolved to diameters and coordinates in
  exact nanometres — only tool numbering may differ.
* IPC-D-356 — record-exact (trailing blanks ignored).

Anything either parser does not understand (unknown or unsupported
commands such as incremental mode, step-and-repeat, image transforms,
undefined apertures/tools, implicit decimals without a declared format,
unterminated commands) raises ``ParseError`` and the file is reported
``unparseable`` — never equal. ``tests/test_comparators.py`` holds the
adversarial cases.

The official interpreter is only ever used as an oracle in a subprocess.
"""

from __future__ import annotations

import difflib
from fractions import Fraction
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

VOLATILE = re.compile(
    r"(TF\.CreationDate|TF\.GenerationSoftware|^; DRILL file \{KiCad|^G04 Created by KiCad|"
    r"^; #@! TF\.CreationDate|^; #@! TF\.GenerationSoftware)"
)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


# ---------------------------------------------------------------------------
# Running the plugin
# ---------------------------------------------------------------------------

PROBE = r"""
import json, sys
import pcbnew
info = {"file": pcbnew.__file__, "build": pcbnew.GetBuildVersion(),
        "backend": getattr(pcbnew, "__backend__", "kicad"),
        "revision": getattr(pcbnew, "__kicad_rs_revision__", None)}
print(json.dumps(info))
"""


def probe_backend(python):
    out = subprocess.run([python, "-c", PROBE], capture_output=True, text=True, timeout=300)
    lines = [l for l in out.stdout.splitlines() if l.startswith("{")]
    if out.returncode != 0 or not lines:
        raise RuntimeError(f"cannot import pcbnew with {python}: {out.stderr[-2000:]}")
    return json.loads(lines[-1])


def run_plugin(python, plugin_root, board_src_dir, board_name, cli_args, workdir, env_extra=None):
    """Copy the board directory into ``workdir`` and run
    ``python -m plugins.cli`` there. Returns a result dict."""
    case_dir = os.path.join(workdir, "board")
    shutil.copytree(board_src_dir, case_dir)
    board = os.path.join(case_dir, board_name + ".kicad_pcb")
    env = dict(os.environ)
    env["PYTHONPATH"] = plugin_root
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    env.pop("DISPLAY", None)
    env.update(env_extra or {})
    cmd = [python, "-m", "plugins.cli", "--path", board] + list(cli_args)
    proc = subprocess.run(cmd, capture_output=True, text=True, cwd=plugin_root, env=env, timeout=3600)
    out_dir = os.path.join(case_dir, "production")
    stderr = "\n".join(l for l in proc.stderr.splitlines() if "Debug: Adding duplicate image handler" not in l)
    failure_logs = [l for l in (proc.stderr + proc.stdout).splitlines() if "Fabrication Toolkit - Error" in l]
    return {
        "cmd": cmd,
        "returncode": proc.returncode,
        "stdout": proc.stdout[-4000:],
        "stderr": stderr[-4000:],
        "failure_logs": failure_logs,
        "out_dir": out_dir if os.path.isdir(out_dir) else None,
        "case_dir": case_dir,
    }


def collect_outputs(out_dir):
    """Map artifact name → bytes: top-level files plus ``zip:<member>``."""
    files = {}
    if not out_dir:
        return files
    for name in sorted(os.listdir(out_dir)):
        path = os.path.join(out_dir, name)
        if os.path.isdir(path):
            continue
        with open(path, "rb") as f:
            data = f.read()
        if name.endswith(".zip"):
            files["zip"] = name
            with zipfile.ZipFile(path) as z:
                bad = z.testzip()
                if bad is not None:
                    raise RuntimeError(f"corrupt zip member {bad} in {path}")
                for member in sorted(z.namelist()):
                    files["zip:" + member] = z.read(member)
        else:
            files[name] = data
    return files


# ---------------------------------------------------------------------------
# Gerber parsing
# ---------------------------------------------------------------------------

def _strip_volatile(text):
    return [l.rstrip() for l in text.splitlines() if not VOLATILE.search(l)]


class ParseError(ValueError):
    """A fabrication file uses syntax the comparator does not understand.
    Such files are never reported as equal: an unknown command could change
    the image."""


_NM_PER_UNIT = {"MM": Fraction(1_000_000), "IN": Fraction(25_400_000)}


def _scan_gerber(text):
    """Split into extended (``%...%``) and word (``...*``) commands; any
    other content is an error (nothing is skipped silently)."""
    i, n, out = 0, len(text), []
    while i < n:
        c = text[i]
        if c in " \t\r\n":
            i += 1
            continue
        if c == "%":
            j = text.find("%", i + 1)
            if j < 0:
                raise ParseError(f"unterminated extended command at offset {i}")
            out.append(("ext", text[i + 1:j]))
            i = j + 1
            continue
        j = text.find("*", i)
        if j < 0:
            raise ParseError(f"word command without '*' at offset {i}: {text[i:i + 40]!r}")
        word = text[i:j]
        if "%" in word:
            raise ParseError(f"malformed word command {word!r}")
        out.append(("word", word.strip()))
        i = j + 1
    return out


def _gerber_coord(digits, fs, axis):
    """Physical nanometres of a Gerber coordinate under the FS/MO state."""
    if fs is None or fs.get("units") is None:
        raise ParseError("coordinate before %FS / units were declared")
    ints, decs = fs[axis]
    sign = -1 if digits.startswith("-") else 1
    d = digits.lstrip("+-")
    if not d.isdigit():
        raise ParseError(f"bad coordinate {digits!r}")
    if fs["zeros"] == "T":           # trailing zeros omitted
        d = d.ljust(ints + decs, "0")
    value = Fraction(int(d), 10 ** decs)
    return sign * value * _NM_PER_UNIT[fs["units"]]


def parse_gerber(text):
    """Ordered drawing operations with resolved aperture definitions and
    coordinates in physical nanometres (exact). Raises ParseError on
    anything outside the supported command set."""
    ops, attrs = [], []
    apertures, macros = {}, {}
    cur_ap, interp, polarity, region, quadrant = None, None, "D", False, None
    x = y = Fraction(0)
    fs = {"units": None}
    header = []
    for kind, body in _scan_gerber(text.replace("\r", "")):
        if kind == "ext":
            cmds = [c.strip() for c in body.split("*") if c.strip()]
            if not cmds:
                raise ParseError("empty extended command")
            head = cmds[0]
            if head.startswith("AM"):
                macros[head[2:]] = "*".join(cmds)
                continue
            for cmd in cmds:
                m = re.fullmatch(r"FS([LT])([AI])X(\d)(\d)Y(\d)(\d)", cmd)
                if m:
                    if m.group(2) != "A":
                        raise ParseError("incremental coordinates (FS..I) are not supported")
                    fs.update(zeros=m.group(1), X=(int(m.group(3)), int(m.group(4))),
                              Y=(int(m.group(5)), int(m.group(6))))
                    header.append(("FS", cmd))
                elif cmd in ("MOMM", "MOIN"):
                    fs["units"] = cmd[2:]
                    header.append(("MO", fs["units"]))
                elif cmd.startswith("AD"):
                    m = re.fullmatch(r"ADD(\d+)([A-Za-z_.$][^,]*)(?:,(.*))?", cmd)
                    if not m:
                        raise ParseError(f"bad aperture definition {cmd!r}")
                    apertures[m.group(1)] = (fs["units"], m.group(2), m.group(3) or "")
                elif cmd in ("LPD", "LPC"):
                    polarity = cmd[2]
                elif cmd.startswith(("TO", "TA", "TD", "TF")):
                    attrs.append(cmd)
                else:
                    raise ParseError(f"unsupported extended command %{cmd}*%")
            continue
        w = body
        if w.startswith("G04"):
            if w.startswith("G04 #@! "):
                attrs.append(w[8:])
            continue
        if w == "G36":
            region = True
            ops.append(("region_start", polarity))
            continue
        if w == "G37":
            region = False
            ops.append(("region_end", polarity))
            continue
        if w in ("G74", "G75"):
            quadrant = w
            continue
        if w in ("G70", "G71"):
            fs["units"] = "IN" if w == "G70" else "MM"
            header.append(("MO", fs["units"]))
            continue
        if w == "G90":
            continue
        if w == "M02":
            ops.append(("end",))
            continue
        if w in ("G01", "G02", "G03"):
            interp = w
            continue
        m = re.fullmatch(r"(?:G54)?D(\d+)", w)
        if m and int(m.group(1)) >= 10:
            if m.group(1) not in apertures:
                raise ParseError(f"select of undefined aperture D{m.group(1)}")
            cur_ap = m.group(1)
            continue
        m = re.fullmatch(r"(G0[123])?(?:X([+-]?\d+))?(?:Y([+-]?\d+))?(?:I([+-]?\d+))?(?:J([+-]?\d+))?(D0?[123])?", w)
        if m and any(m.group(k) for k in range(1, 7)):
            if m.group(1):
                interp = m.group(1)
            if m.group(2) is not None:
                x = _gerber_coord(m.group(2), fs, "X")
            if m.group(3) is not None:
                y = _gerber_coord(m.group(3), fs, "Y")
            i = _gerber_coord(m.group(4), fs, "X") if m.group(4) else Fraction(0)
            j = _gerber_coord(m.group(5), fs, "Y") if m.group(5) else Fraction(0)
            d = m.group(6)
            if d:
                d = "D0" + d[-1]
                if d == "D01" and interp is None:
                    raise ParseError("D01 before an interpolation mode was set")
                if not region and cur_ap is None and d != "D02":
                    raise ParseError(f"{d} without a selected aperture")
                arc = d == "D01" and interp in ("G02", "G03")
                if arc and quadrant is None:
                    raise ParseError("circular interpolation without G74/G75")
                ops.append((d, polarity, region, interp if d == "D01" else None, x, y,
                            i if arc else 0, j if arc else 0,
                            None if region else apertures.get(cur_ap),
                            quadrant if arc else None))
            continue
        raise ParseError(f"unsupported word command {w!r}")
    if fs["units"] is None or "X" not in fs:
        raise ParseError("missing %FS or units declaration")
    # Same (and only) normalization as the byte comparison: drop the
    # creation-date and generating-software stamps.
    attrs = [a for a in attrs if not a.startswith(("TF.CreationDate", "TF.GenerationSoftware"))]
    return {"fs": tuple(header), "ops": ops, "attrs": attrs, "macros": sorted(macros.values())}


def _canonical_closed_loops(ops):
    """Rotate every closed pen loop (D02 p0, D01 p1..pn with pn == p0 under
    the same aperture/polarity) to start at its smallest vertex, so loops
    that trace the same closed outline from a different start vertex compare
    equal. Open paths and flashes are left untouched."""
    out, i, n = [], 0, len(ops)
    while i < n:
        op = ops[i]
        if op[0] == "D02" and not op[2]:
            j = i + 1
            while j < n and ops[j][0] == "D01" and ops[j][3] == "G01" and ops[j][1:3] == op[1:3] and ops[j][8] == ops[i + 1][8] if j < n else False:
                j += 1
            loop = ops[i:j]
            pts = [(o[4], o[5]) for o in loop]
            if len(pts) >= 4 and pts[0] == pts[-1]:
                cyc = pts[:-1]
                k = min(range(len(cyc)), key=lambda t: cyc[t])
                cyc = cyc[k:] + cyc[:k]
                tmpl = loop[1]
                canon = [("LOOP", op[1], op[2], tmpl[8], tuple(cyc))]
                out.extend(canon)
                i = j
                continue
        out.append(op)
        i += 1
    return out


def _canonical_macros(macros):
    """Rotate every outline primitive (``4,1,n,x0,y0,...``) of the aperture
    macros to start at its smallest vertex (duplicates dropped), so macros
    describing the same polygon from another start vertex compare equal."""
    out = []
    for body in macros:
        canon = []
        for prim in [p for p in "".join(body.split()).split("*") if p]:
            parts = prim.split(",")
            numeric = all(re.fullmatch(r"-?\d+(\.\d+)?", x) for x in parts[2:-1])
            if parts[:2] == ["4", "1"] and len(parts) > 6 and numeric:
                n = int(parts[2])
                nums = parts[3:3 + 2 * (n + 1)]
                rest = parts[3 + 2 * (n + 1):]
                pts = [(nums[i], nums[i + 1]) for i in range(0, len(nums) - 1, 2)]
                dedup = []
                for p in pts:
                    if not dedup or dedup[-1] != p:
                        dedup.append(p)
                if len(dedup) > 1 and dedup[0] == dedup[-1]:
                    dedup.pop()
                key = [(float(x), float(y)) for x, y in dedup]
                k = min(range(len(key)), key=lambda t: key[t])
                dedup = dedup[k:] + dedup[:k]
                canon.append("4,1,CYCLE," + ";".join(f"{x},{y}" for x, y in dedup) + "," + ",".join(rest))
            else:
                canon.append(prim)
        out.append("*".join(canon))
    return sorted(out)


def region_metrics(ops):
    """Signed area (mm^2 at 6-decimal Gerber units) of dark minus clear
    regions, and the region count, for polygon-fill comparisons."""
    area, count, cur, pol = 0.0, 0, [], "D"
    for o in ops:
        if o[0] == "region_start":
            cur, pol = [], o[1]
        elif o[0] == "region_end":
            if len(cur) >= 3:
                a = 0.0
                for (x1, y1), (x2, y2) in zip(cur, cur[1:] + cur[:1]):
                    a += x1 * y2 - x2 * y1
                area += float(abs(a) / 2) * (1 if pol == "D" else -1) / 1e12
                count += 1
            cur = []
        elif o[0] in ("D01", "D02") and o[2]:
            cur.append((o[4], o[5]))
    return {"region_area_mm2": round(area, 6), "regions": count}


def compare_gerber(ref_bytes, rs_bytes):
    ref_t = ref_bytes.decode("utf-8", "replace")
    rs_t = rs_bytes.decode("utf-8", "replace")
    a, b = _strip_volatile(ref_t), _strip_volatile(rs_t)
    if a == b:
        return {"status": "identical", "lines": len(a)}
    try:
        pa, pb = parse_gerber(ref_t), parse_gerber(rs_t)
    except ParseError as e:
        diff = list(difflib.unified_diff(a, b, "official", "kicad-rs", n=1, lineterm=""))
        return {"status": "unparseable", "error": str(e), "text_diff_head": diff[:60]}
    # Units/format header, operations (physical coordinates, polarity,
    # region state, interpolation, aperture definition), macros and
    # attributes must all agree; only D-code numbering may differ.
    geometry_equal = (pa["ops"] == pb["ops"] and pa["fs"] == pb["fs"] and pa["macros"] == pb["macros"]
                      and pa["attrs"] == pb["attrs"])
    loops_equal = (not geometry_equal and pa["fs"] == pb["fs"] and pa["attrs"] == pb["attrs"]
                   and _canonical_macros(pa["macros"]) == _canonical_macros(pb["macros"])
                   and _canonical_closed_loops(pa["ops"]) == _canonical_closed_loops(pb["ops"]))
    diff = list(difflib.unified_diff(a, b, "official", "kicad-rs", n=1, lineterm=""))
    status = "geometry-equal" if geometry_equal else ("geometry-equal-loop-start" if loops_equal else "different")
    res = {
        "status": status,
        "region_metrics": (region_metrics(pa["ops"]), region_metrics(pb["ops"])),
        "text_diff_lines": len(diff),
        "text_diff_head": diff[:60],
        "ops": (len(pa["ops"]), len(pb["ops"])),
        "attrs_equal": pa["attrs"] == pb["attrs"],
        "header_equal": pa["fs"] == pb["fs"],
    }
    if status == "different":
        # Everything outside G36/G37 regions identical? (zone-fill-only diff)
        strip = lambda ops: [o for o in ops if not (len(o) > 2 and o[2] is True)]  # noqa: E731
        res["non_region_ops_equal"] = strip(pa["ops"]) == strip(pb["ops"])
        sm = difflib.SequenceMatcher(a=[repr(o) for o in pa["ops"]], b=[repr(o) for o in pb["ops"]], autojunk=False)
        blocks = [op for op in sm.get_opcodes() if op[0] != "equal"]
        res["op_diff_blocks"] = len(blocks)
        res["first_op_diffs"] = [
            {"tag": t, "official": [repr(o) for o in pa["ops"][i1:min(i2, i1 + 4)]],
             "kicad_rs": [repr(o) for o in pb["ops"][j1:min(j2, j1 + 4)]]}
            for t, i1, i2, j1, j2 in blocks[:5]
        ]
    return res


# ---------------------------------------------------------------------------
# Excellon / IPC-D-356
# ---------------------------------------------------------------------------

def parse_excellon(text):
    """Excellon (as written by KiCad) into header state, tool table and the
    ordered drilling/routing operations, with tools resolved to physical
    diameters and coordinates converted to exact nanometres. Raises
    ParseError on any unsupported line."""
    header, tools, ops = [], [], []
    tool_dia, cur, units, zeros, digits = {}, None, None, "DECIMAL", None
    pending_attr = None
    in_header = False
    x = y = Fraction(0)

    def coord(v):
        if units is None:
            raise ParseError("coordinate before METRIC/INCH")
        sign = -1 if v.startswith("-") else 1
        v = v.lstrip("+-")
        if "." in v:
            val = Fraction(v)
        else:
            if digits is None:
                raise ParseError(f"implicit-decimal coordinate {v!r} without a known format")
            ints, decs = digits
            if zeros == "LZ":        # leading zeros kept -> trailing suppressed
                v = v.ljust(ints + decs, "0")
            val = Fraction(int(v), 10 ** decs)
        return sign * val * _NM_PER_UNIT["MM" if units == "METRIC" else "IN"]

    def xy(rest):
        nonlocal x, y
        m = re.fullmatch(r"(?:X([+-]?[\d.]+))?(?:Y([+-]?[\d.]+))?", rest)
        if not m or not (m.group(1) or m.group(2)):
            raise ParseError(f"bad coordinate {rest!r}")
        if m.group(1):
            x = coord(m.group(1))
        if m.group(2):
            y = coord(m.group(2))
        return (x, y)

    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        if line.startswith(";"):
            if VOLATILE.search(line):
                continue
            m = re.search(r"FORMAT=\{(\d):(\d)/", line)
            if m:
                digits = (int(m.group(1)), int(m.group(2)))
            if "TA.AperFunction" in line:
                pending_attr = line
            else:
                header.append(line)
            continue
        if line == "M48":
            in_header = True
            header.append(line)
            continue
        if line == "%":
            in_header = False
            header.append(line)
            continue
        m = re.fullmatch(r"(METRIC|INCH)(?:,(LZ|TZ))?(?:,([0.]+))?", line)
        if m:
            units = m.group(1)
            if m.group(2):
                zeros = m.group(2)
            if m.group(3):
                i_part, _, d_part = m.group(3).partition(".")
                digits = (len(i_part), len(d_part))
            header.append(("units", units, zeros))
            continue
        if line in ("M71", "M72"):
            units = "METRIC" if line == "M71" else "INCH"
            header.append(("units", units, zeros))
            continue
        if line.startswith("FMAT,") or line == "G90":
            header.append(line)
            continue
        if line in ("G05", "M15", "M16"):
            ops.append((line,))
            continue
        if line == "M30":
            ops.append(("end",))
            continue
        if line in ("G91", "ICI,ON", "ICI"):
            raise ParseError(f"incremental Excellon ({line}) is not supported")
        m = re.fullmatch(r"T(\d+)C([\d.]+)", line)
        if m:
            if not in_header:
                raise ParseError(f"tool definition outside the header: {line}")
            dia = Fraction(m.group(2)) * _NM_PER_UNIT["MM" if units == "METRIC" else "IN"] if units else None
            if dia is None:
                raise ParseError("tool definition before METRIC/INCH")
            tool_dia[m.group(1)] = dia
            tools.append((dia, pending_attr))
            pending_attr = None
            continue
        m = re.fullmatch(r"T(\d+)", line)
        if m:
            if m.group(1) not in tool_dia:
                raise ParseError(f"select of undefined tool T{m.group(1)}")
            cur = m.group(1)
            ops.append(("tool", tool_dia[cur]))
            continue
        m = re.fullmatch(r"G(00|01)(.*)", line)
        if m:
            ops.append(("G" + m.group(1), cur and tool_dia[cur]) + xy(m.group(2)))
            continue
        m = re.fullmatch(r"(X[^G]*|Y[^G]*)G85(.*)", line)
        if m:
            start = xy(m.group(1))
            end = xy(m.group(2))
            ops.append(("slot", cur and tool_dia[cur]) + start + end)
            continue
        if line.startswith(("X", "Y")):
            if cur is None:
                raise ParseError(f"hit before a tool was selected: {line}")
            ops.append(("hit", tool_dia[cur]) + xy(line))
            continue
        raise ParseError(f"unsupported Excellon line {line!r}")
    if units is None:
        raise ParseError("no METRIC/INCH declaration")
    return {"header": header, "tools": tools, "ops": ops}


def compare_excellon(ref_bytes, rs_bytes):
    a = _strip_volatile(ref_bytes.decode())
    b = _strip_volatile(rs_bytes.decode())
    if a == b:
        return {"status": "identical", "lines": len(a)}
    diff = list(difflib.unified_diff(a, b, "official", "kicad-rs", n=1, lineterm=""))
    try:
        pa, pb = parse_excellon(ref_bytes.decode()), parse_excellon(rs_bytes.decode())
    except ParseError as e:
        return {"status": "unparseable", "error": str(e), "text_diff_head": diff[:60]}
    same = pa == pb
    res = {"status": "geometry-equal" if same else "different", "text_diff_head": diff[:60]}
    if not same:
        res["header_equal"] = pa["header"] == pb["header"]
        res["tools_equal"] = pa["tools"] == pb["tools"]
        res["ops_equal"] = pa["ops"] == pb["ops"]
    return res


def compare_text_exact(ref_bytes, rs_bytes, rstrip=False):
    a = ref_bytes.decode("utf-8", "replace").splitlines()
    b = rs_bytes.decode("utf-8", "replace").splitlines()
    if rstrip:
        a = [l.rstrip() for l in a]
        b = [l.rstrip() for l in b]
    if ref_bytes == rs_bytes:
        return {"status": "identical", "lines": len(a)}
    if a == b:
        return {"status": "identical-ignoring-trailing-blanks", "lines": len(a)}
    diff = list(difflib.unified_diff(a, b, "official", "kicad-rs", n=1, lineterm=""))
    return {"status": "different", "text_diff_head": diff[:60]}


def compare_outputs(ref_files, rs_files):
    report = {"membership": {}, "files": {}}
    ref_names = sorted(k for k in ref_files if k != "zip")
    rs_names = sorted(k for k in rs_files if k != "zip")
    report["membership"] = {
        "official_only": sorted(set(ref_names) - set(rs_names)),
        "kicad_rs_only": sorted(set(rs_names) - set(ref_names)),
        "zip_name": (ref_files.get("zip"), rs_files.get("zip")),
    }
    for name in sorted(set(ref_names) & set(rs_names)):
        a, b = ref_files[name], rs_files[name]
        base = name.split(":", 1)[-1]
        if base.endswith(".drl"):
            r = compare_excellon(a, b)
        elif base.endswith(".ipc"):
            r = compare_text_exact(a, b, rstrip=True)
        elif base.endswith(".csv"):
            r = compare_text_exact(a, b)
        else:
            r = compare_gerber(a, b)
        report["files"][name] = r
    return report


def summarize(report):
    counts = {}
    for r in report["files"].values():
        counts[r["status"]] = counts.get(r["status"], 0) + 1
    return counts


def is_pass(report, allow_geometry_equal=True):
    m = report["membership"]
    if m["official_only"] or m["kicad_rs_only"] or m["zip_name"][0] != m["zip_name"][1]:
        return False
    ok = {"identical", "identical-ignoring-trailing-blanks"} | ({"geometry-equal"} if allow_geometry_equal else set())
    return all(r["status"] in ok for r in report["files"].values())


def run_case(case, official_python, rs_python, plugin_root, work_root):
    """Run one case with both backends; returns a JSON-able dict."""
    res = {"case": case["name"], "args": case["args"]}
    runs = {}
    for label, python in (("official", official_python), ("kicad_rs", rs_python)):
        wd = os.path.join(work_root, case["name"], label)
        os.makedirs(wd, exist_ok=True)
        runs[label] = run_plugin(python, plugin_root, case["board_dir"], case["board_name"], case["args"], wd,
                                 case.get("env"))
        runs[label]["files"] = collect_outputs(runs[label]["out_dir"])
    res["runs"] = {k: {kk: vv for kk, vv in v.items() if kk != "files"} for k, v in runs.items()}
    res["artifacts"] = {k: sorted(n for n in v["files"] if n != "zip") for k, v in runs.items()}
    res["comparison"] = compare_outputs(runs["official"]["files"], runs["kicad_rs"]["files"])
    res["summary"] = summarize(res["comparison"])
    return res, runs
