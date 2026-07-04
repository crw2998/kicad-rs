#!/usr/bin/env python3
"""Scrape KiCad TOOL_ACTION declarations into docs/ACTIONS-PARITY.md.

M0 action-inventory scraper for the GUI-parity project (docs/gui-plan.md §5,
"Action-inventory bookkeeping").

Parses the fluent TOOL_ACTION_ARGS builder declarations in:
  - pcbnew/tools/pcb_actions.cpp   (~360 actions)
  - common/tool/actions.cpp        (~189 actions)
  - pcbnew/router/router_tool.cpp  (~13 router-local actions)

extracting .Name("…"), .FriendlyName(_("…")) and .DefaultHotkey(…), assigns
each action a parity tier by name prefix, and emits docs/ACTIONS-PARITY.md.

Re-runnable: on regeneration the existing ACTIONS-PARITY.md is parsed first and
any Status cell that is not `pending` (and any non-empty Notes cell) is
preserved for the matching action name.

Usage:
    python3 scripts/scrape-actions.py            # regenerate docs/ACTIONS-PARITY.md
    KICAD_SRC=/path/to/kicad python3 scripts/scrape-actions.py

Stdlib only. No cargo, no GUI, no network.
"""

import os
import re
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
KICAD_SRC = Path(os.environ.get("KICAD_SRC", "/root/workspace/kicad"))
OUTPUT = REPO_ROOT / "docs" / "ACTIONS-PARITY.md"

# (relative path in KiCad checkout, expected ballpark count)
SOURCES = [
    ("pcbnew/tools/pcb_actions.cpp", 360),
    ("common/tool/actions.cpp", 189),
    ("pcbnew/router/router_tool.cpp", 13),
]

# ---------------------------------------------------------------------------
# Tier map (from docs/gui-plan.md §5). Prefixes match on dotted-segment
# boundaries: an action `name` belongs to prefix P iff name == P or
# name.startswith(P + "."). First match wins, checked A then B then C.
# Unknown prefixes fall through to Tier C and are listed in a WARN block.
# ---------------------------------------------------------------------------

TIER_A_PREFIXES = [
    # board-mutating editing actions
    "pcbnew.InteractiveEdit",
    "pcbnew.InteractiveMove",
    "pcbnew.InteractiveDrawing",
    "pcbnew.InteractiveRouter",   # includes the 13 router_tool.cpp-local actions
    "pcbnew.ZoneFiller",
    "pcbnew.PadTool",
    "pcbnew.Convert",
    "pcbnew.AlignAndDistribute",
    "pcbnew.Placement",           # plan-doc alias for align/placement (none in 9.0 tree)
    "pcbnew.Array",
    "pcbnew.Groups",              # plan doc says "Groups"; in the 9.0 tree the
    "common.Groups",              # group/ungroup actions live under common.Groups
    "pcbnew.GlobalEdit",
    "pcbnew.PointEditor",
    "pcbnew.PositionRelative",
    "pcbnew.Generator",
    "pcbnew.lengthTuner",
    "pcbnew.LengthTuner",
    "pcbnew.MicrowaveTool",
    "pcbnew.Autoplacer",
]

# Exact-name Tier A overrides: the plan doc puts "Groups" in Tier A, but in the
# 9.0 tree the group/ungroup mutations are named under common.Interactive
# (which is otherwise Tier B). groupEnter/groupLeave stay B (navigation).
TIER_A_EXACT = {
    "common.Interactive.group",
    "common.Interactive.ungroup",
    "common.Interactive.addToGroup",
    "common.Interactive.removeFromGroup",
}

TIER_B_PREFIXES = [
    # selection / view / appearance / inspection
    "pcbnew.Control",
    "common.Control",
    "common.InteractiveSelection",
    "pcbnew.InteractiveSelection",
    "pcbnew.InspectionTool",
    "pcbnew.Picker",
    "common.Interactive",         # common zoom/grid/undo/refresh etc.
]

TIER_C_PREFIXES = [
    # app-level: file dialogs, library management, wizards, scripting, design blocks
    "pcbnew.EditorControl",
    "pcbnew.ModuleEditor",
    "pcbnew.PcbDesignBlockControl",
    "pcbnew.DRCTool",
    "pcbnew.DRETool",
    "pcbnew.ReannotateTool",
    "pcbnew.ScriptingTool",
    "pcbnew.FpWizard",
]

TIER_DESCRIPTIONS = {
    "A": "board-mutating editing",
    "B": "selection / view / appearance / inspection",
    "C": "app-level (file, library, wizards, scripting, design blocks, misc)",
}

# ---------------------------------------------------------------------------
# Hotkey rendering
# ---------------------------------------------------------------------------

WXK_MAP = {
    "BACK": "Backspace",
    "DELETE": "Del",
    "RETURN": "Enter",
    "NUMPAD_ENTER": "Enter",
    "TAB": "Tab",
    "ESCAPE": "Esc",
    "SPACE": "Space",
    "END": "End",
    "HOME": "Home",
    "INSERT": "Ins",
    "LEFT": "Left",
    "RIGHT": "Right",
    "UP": "Up",
    "DOWN": "Down",
    "PAGEUP": "PgUp",
    "PAGEDOWN": "PgDn",
}


def format_hotkey(expr):
    """Render a DefaultHotkey() C++ expression as a human-readable chord."""
    expr = expr.strip()
    if not expr or expr == "0":
        return ""
    mods = []
    if "MD_CTRL" in expr:
        mods.append("Ctrl")
    if "MD_SHIFT" in expr:
        mods.append("Shift")
    if "MD_ALT" in expr:
        mods.append("Alt")

    key = None
    m = re.search(r"'(\\.|[^'\\])'", expr)  # char literal, incl. '\'' and '\\'
    if m:
        c = m.group(1)
        c = {"\\\\": "\\", "\\'": "'", "\\\"": '"', "\\t": "Tab", "\\n": "Enter"}.get(c, c)
        key = "Space" if c == " " else c
    else:
        m = re.search(r"WXK_([A-Z0-9_]+)", expr)
        if m:
            wxk = m.group(1)
            if re.fullmatch(r"F\d+", wxk):
                key = wxk
            else:
                key = WXK_MAP.get(wxk, wxk.capitalize())
    if key is None:
        return expr  # unrecognised expression: emit verbatim so it is visible
    return "+".join(mods + [key])


# ---------------------------------------------------------------------------
# C++ parsing
# ---------------------------------------------------------------------------

def balanced_paren_span(text, open_idx):
    """Given index of '(', return index just past the matching ')'."""
    depth = 0
    i = open_idx
    while i < len(text):
        c = text[i]
        if c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    raise ValueError("unbalanced parentheses at %d" % open_idx)


def builder_arg(chunk, method):
    """Return the raw text inside the first .method( … ) call in chunk, or None."""
    m = re.search(r"\.%s\s*\(" % re.escape(method), chunk)
    if not m:
        return None
    open_idx = m.end() - 1
    end = balanced_paren_span(chunk, open_idx)
    return chunk[open_idx + 1 : end - 1]


def string_literals(text):
    """Concatenate all C string literals in text (handles "a" "b" splits)."""
    parts = re.findall(r'"((?:[^"\\]|\\.)*)"', text)
    joined = "".join(parts)
    return joined.replace('\\"', '"').replace("\\\\", "\\")


def resolve_wxmac_conditionals(text):
    """Resolve #if(def) __WXMAC__ / #else / #endif blocks, keeping the non-Mac
    branch (the parity rig targets Linux). Several actions declare two
    platform-conditional .DefaultHotkey() calls (zoomIn F1 vs Ctrl++, etc.)."""
    text = re.sub(
        r"#\s*if(?:def\s+__WXMAC__|\s+defined\s*\(\s*__WXMAC__\s*\))"
        r"(.*?)(?:#\s*else(.*?))?#\s*endif",
        lambda m: m.group(2) or "",
        text, flags=re.S)
    text = re.sub(
        r"#\s*if(?:ndef\s+__WXMAC__|\s+!\s*defined\s*\(\s*__WXMAC__\s*\))"
        r"(.*?)(?:#\s*else.*?)?#\s*endif",
        lambda m: m.group(1),
        text, flags=re.S)
    return text


def parse_source(path):
    """Yield dicts {name, friendly, hotkey} for each TOOL_ACTION_ARGS block.

    Returns (actions, raw_name_count) where raw_name_count is the grep-style
    count of `.Name(` occurrences for reconciliation.
    """
    text = path.read_text(encoding="utf-8")
    raw_name_count = len(re.findall(r"\.Name\s*\(", text))
    text = resolve_wxmac_conditionals(text)

    starts = [m.end() for m in re.finditer(r"TOOL_ACTION_ARGS\s*\(\s*\)", text)]
    actions = []
    for i, start in enumerate(starts):
        end = starts[i + 1] if i + 1 < len(starts) else len(text)
        chunk = text[start:end]

        name_raw = builder_arg(chunk, "Name")
        if name_raw is None:
            print("WARN: %s: TOOL_ACTION_ARGS block without .Name() near offset %d"
                  % (path, start), file=sys.stderr)
            continue
        name = string_literals(name_raw)

        friendly_raw = builder_arg(chunk, "FriendlyName")
        friendly = string_literals(friendly_raw) if friendly_raw is not None else ""

        hotkey_raw = builder_arg(chunk, "DefaultHotkey")
        hotkey = format_hotkey(hotkey_raw) if hotkey_raw is not None else ""

        actions.append({"name": name, "friendly": friendly, "hotkey": hotkey})
    return actions, raw_name_count


# ---------------------------------------------------------------------------
# Tier assignment
# ---------------------------------------------------------------------------

def prefix_match(name, prefix):
    return name == prefix or name.startswith(prefix + ".")


def assign_tier(name):
    """Return (tier, known). known=False means unmapped prefix -> WARN."""
    if name in TIER_A_EXACT:
        return "A", True
    for p in TIER_A_PREFIXES:
        if prefix_match(name, p):
            return "A", True
    for p in TIER_B_PREFIXES:
        if prefix_match(name, p):
            return "B", True
    for p in TIER_C_PREFIXES:
        if prefix_match(name, p):
            return "C", True
    return "C", False


# ---------------------------------------------------------------------------
# Existing-file status/notes preservation
# ---------------------------------------------------------------------------

def split_md_row(line):
    """Split a markdown table row on unescaped pipes; unescape cell content."""
    body = line.strip()
    if body.startswith("|"):
        body = body[1:]
    if body.endswith("|"):
        body = body[:-1]
    cells = re.split(r"(?<!\\)\|", body)
    return [c.strip().replace("\\|", "|") for c in cells]


def load_existing_statuses(path):
    """Parse previous ACTIONS-PARITY.md -> {action_name: (status, notes)}."""
    if not path.exists():
        return {}
    preserved = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.lstrip().startswith("|"):
            continue
        cells = split_md_row(line)
        if len(cells) != 5:
            continue
        first = cells[0]
        if first in ("Action", "") or set(first) <= set("-: "):
            continue  # header / separator rows
        name = first.strip("`")
        if not re.fullmatch(r"[A-Za-z0-9_.]+", name):
            continue
        preserved[name] = (cells[3], cells[4])
    return preserved


# ---------------------------------------------------------------------------
# Markdown emission
# ---------------------------------------------------------------------------

def md_cell(text):
    return text.replace("|", "\\|")


def emit(actions_by_file, preserved, out_path):
    all_actions = []
    for src, actions in actions_by_file.items():
        for a in actions:
            tier, known = assign_tier(a["name"])
            a = dict(a, source=src, tier=tier, known=known)
            all_actions.append(a)

    # WARN list: unmapped prefixes (action name minus last dotted segment;
    # bare two-segment names shown in full).
    warn_groups = {}
    for a in all_actions:
        if not a["known"]:
            prefix = a["name"].rsplit(".", 1)[0]
            if prefix in ("pcbnew", "common", "eeschema"):
                prefix = a["name"]  # two-segment name: show it whole
            warn_groups.setdefault(prefix, []).append(a["name"])

    tiers = {"A": [], "B": [], "C": []}
    for a in all_actions:
        tiers[a["tier"]].append(a)
    for t in tiers:
        tiers[t].sort(key=lambda a: a["name"])

    preserved_count = 0
    lines = []
    w = lines.append

    w("<!-- GENERATED FILE - do not edit table structure by hand.")
    w("     Regenerate with:  python3 scripts/scrape-actions.py")
    w("     (KICAD_SRC env var overrides the KiCad checkout path, default")
    w("     /root/workspace/kicad.)  Status and Notes cells ARE safe to edit:")
    w("     any Status other than `pending`, and any non-empty Notes, are")
    w("     preserved across regeneration, keyed by action name. -->")
    w("")
    w("# ACTIONS-PARITY — KiCad GUI action inventory")
    w("")
    w("Scraped from the KiCad C++ sources (see `scripts/scrape-actions.py` and")
    w("`docs/gui-plan.md` §5, \"Action-inventory bookkeeping\"). One row per")
    w("`TOOL_ACTION`. Status vocabulary: `pending` | `implemented` |")
    w("`verified-against-oracle` | `N/A (reason)`.")
    w("")
    w("## Summary")
    w("")
    w("| Source file | Actions |")
    w("|---|---|")
    for src, _expected in SOURCES:
        w("| `%s` | %d |" % (src, len(actions_by_file[src])))
    w("| **Total** | **%d** |" % len(all_actions))
    w("")
    w("| Tier | Description | Actions | pending | implemented | verified | N/A |")
    w("|---|---|---|---|---|---|---|")

    # Pre-compute effective status per action (with preservation applied).
    def effective(a):
        nonlocal preserved_count
        status, notes = "pending", ""
        prev = preserved.get(a["name"])
        if prev:
            prev_status, prev_notes = prev
            kept = False
            if prev_status and prev_status != "pending":
                status = prev_status
                kept = True
            if prev_notes:
                notes = prev_notes
                kept = True
            if kept:
                preserved_count += 1
        return status, notes

    rows = {}  # name -> (status, notes)
    for a in all_actions:
        rows[a["name"]] = effective(a)

    for t in ("A", "B", "C"):
        acts = tiers[t]
        statuses = [rows[a["name"]][0] for a in acts]
        n_pending = sum(1 for s in statuses if s == "pending")
        n_impl = sum(1 for s in statuses if s == "implemented")
        n_verif = sum(1 for s in statuses if s.startswith("verified"))
        n_na = sum(1 for s in statuses if s.startswith("N/A"))
        w("| %s | %s | %d | %d | %d | %d | %d |"
          % (t, TIER_DESCRIPTIONS[t], len(acts), n_pending, n_impl, n_verif, n_na))
    w("")

    if warn_groups:
        w("### WARN — prefixes not in the tier map (auto-assigned Tier C)")
        w("")
        w("Review these and either extend the map in `scripts/scrape-actions.py`")
        w("or confirm Tier C is right:")
        w("")
        for prefix in sorted(warn_groups):
            names = warn_groups[prefix]
            w("- `%s` — %d action%s" % (prefix, len(names), "s" if len(names) != 1 else ""))
        w("")

    for t in ("A", "B", "C"):
        acts = tiers[t]
        w("## Tier %s — %s (%d actions)" % (t, TIER_DESCRIPTIONS[t], len(acts)))
        w("")
        w("| Action | Friendly name | Hotkey | Status | Notes |")
        w("|---|---|---|---|---|")
        for a in acts:
            status, notes = rows[a["name"]]
            hotkey = "`%s`" % a["hotkey"] if a["hotkey"] else ""
            w("| `%s` | %s | %s | %s | %s |"
              % (a["name"], md_cell(a["friendly"]), md_cell(hotkey),
                 md_cell(status), md_cell(notes)))
        w("")

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text("\n".join(lines).rstrip() + "\n", encoding="utf-8")

    return tiers, warn_groups, preserved_count


# ---------------------------------------------------------------------------

def main():
    if not KICAD_SRC.is_dir():
        print("ERROR: KiCad checkout not found at %s (set KICAD_SRC)" % KICAD_SRC,
              file=sys.stderr)
        return 1

    preserved = load_existing_statuses(OUTPUT)

    actions_by_file = {}
    ok = True
    for src, expected in SOURCES:
        path = KICAD_SRC / src
        if not path.is_file():
            print("ERROR: missing source file %s" % path, file=sys.stderr)
            return 1
        actions, raw_count = parse_source(path)
        actions_by_file[src] = actions
        recon = "OK" if len(actions) == raw_count else "MISMATCH"
        print("%-35s parsed %3d  (.Name( occurrences: %3d, expected ~%d)  [%s]"
              % (src, len(actions), raw_count, expected, recon))
        if len(actions) != raw_count:
            ok = False
        if not (0.8 * expected <= len(actions) <= 1.2 * expected):
            print("WARN: %s count %d is far from expected ballpark %d"
                  % (src, len(actions), expected), file=sys.stderr)

    names = [a["name"] for acts in actions_by_file.values() for a in acts]
    dupes = sorted({n for n in names if names.count(n) > 1})
    if dupes:
        print("WARN: duplicate action names: %s" % ", ".join(dupes), file=sys.stderr)

    tiers, warn_groups, preserved_count = emit(actions_by_file, preserved, OUTPUT)

    print("Tier counts: A=%d  B=%d  C=%d  (total %d)"
          % (len(tiers["A"]), len(tiers["B"]), len(tiers["C"]), len(names)))
    if warn_groups:
        print("WARN prefixes -> Tier C: %s"
              % ", ".join("%s(%d)" % (p, len(v)) for p, v in sorted(warn_groups.items())))
    if preserved:
        print("Preserved %d edited status/notes row(s) from existing %s"
              % (preserved_count, OUTPUT.name))
    print("Wrote %s" % OUTPUT)
    return 0 if ok else 2


if __name__ == "__main__":
    sys.exit(main())
