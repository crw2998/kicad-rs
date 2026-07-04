#!/usr/bin/env python3
"""Downgrade a kicad-rs-written board file (master format, version 20260603) so that
pcbnew 9.0.2 (max format version 20241229) can load it.

Transforms:
  - (version 20260603) -> (version 20241229)
  - drop master-only setup/footprint blocks: tenting/covering/plugging/capping/filling
    (block form), duplicate_pad_numbers_are_jumpers, jumper_pad_groups
  - kicad-rs writes name-only net references everywhere ((net "GND")); 9.0 wants a
    numbered net table + contextual forms:
      * top level: (net N "NAME") declarations inserted after (setup ...)
      * pad:       (net N "NAME")
      * zone:      (net N) (net_name "NAME")
      * segment/arc/via: (net N)

Usage: downgrade-board.py <in.kicad_pcb> <out.kicad_pcb>
"""
import re
import sys

DROP = ("tenting", "covering", "plugging", "capping", "filling",
        "duplicate_pad_numbers_are_jumpers", "jumper_pad_groups")


def drop_block(text, name):
    out, i = [], 0
    pat = re.compile(r"\(\s*" + name + r"[\s)]")
    while True:
        m = pat.search(text, i)
        if not m:
            out.append(text[i:])
            break
        start = m.start()
        depth, j = 0, start
        while True:
            if text[j] == "(":
                depth += 1
            elif text[j] == ")":
                depth -= 1
                if depth == 0:
                    break
            j += 1
        out.append(text[i:start].rstrip("\t "))
        i = j + 1
        if i < len(text) and text[i] == "\n":
            i += 1
    return "".join(out)


def block_end(text, start):
    depth, j = 0, start
    while True:
        if text[j] == "(":
            depth += 1
        elif text[j] == ")":
            depth -= 1
            if depth == 0:
                return j
        j += 1


NET_RE = re.compile(r'\(net "((?:[^"\\]|\\.)*)"\)')
OPEN_RE = re.compile(r'\(\s*([a-z_0-9]+)')


def main():
    src, dst = sys.argv[1], sys.argv[2]
    t = open(src).read()
    t = t.replace("(version 20260603)", "(version 20241229)")
    for name in DROP:
        t = drop_block(t, name)

    # net table in first-appearance order; net 0 is the mandatory unconnected net
    nets = {"": 0}
    for m in NET_RE.finditer(t):
        nets.setdefault(m.group(1), len(nets))

    # rewrite each name-only net ref according to its innermost interesting container
    out = []
    stack = []  # (token_name, depth_at_open)
    depth = 0
    i = 0
    while i < len(t):
        c = t[i]
        if c == "(":
            m = NET_RE.match(t, i)
            if m:
                name = m.group(1)
                n = nets[name]
                container = next((tok for tok, _ in reversed(stack)
                                  if tok in ("pad", "zone", "segment", "arc", "via")), None)
                if container == "pad":
                    out.append(f'(net {n} "{name}")')
                elif container == "zone":
                    out.append(f'(net {n}) (net_name "{name}")')
                else:  # segment / arc / via / unknown
                    out.append(f"(net {n})")
                i = m.end()
                continue
            om = OPEN_RE.match(t, i)
            stack.append((om.group(1) if om else "?", depth))
            depth += 1
            out.append(c)
            i += 1
        elif c == ")":
            depth -= 1
            while stack and stack[-1][1] >= depth:
                stack.pop()
            out.append(c)
            i += 1
        else:
            out.append(c)
            i += 1
    t = "".join(out)

    # Zones: a file with version < 20250210 and no (filled_areas_thickness no) is
    # treated as legacy v5 stroked fill -> warning dialog + polygon inflation. The
    # kicad-rs writer's fills are not stroked, so declare that.
    t = re.sub(r"(\(min_thickness [^)]*\))(\s*)",
               r"\1\2(filled_areas_thickness no)\2", t)

    # insert net declarations right after the (setup ...) block
    ms = re.search(r"\(\s*setup[\s(]", t)
    if not ms:
        sys.exit("no (setup) block found")
    end = block_end(t, ms.start())
    decls = "".join(f'\n\t(net {n} "{name}")'
                    for name, n in sorted(nets.items(), key=lambda kv: kv[1]))
    t = t[:end + 1] + decls + t[end + 1:]

    open(dst, "w").write(t)
    print(f"downgraded {src} -> {dst} ({len(nets)} nets)")


if __name__ == "__main__":
    main()
