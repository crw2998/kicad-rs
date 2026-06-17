#!/usr/bin/env python3
"""Parse a .kicad_pcb into parts.json = [{ref, fp, w_mm, h_mm}].
w/h are the pad-extent bounding box (a spacing proxy for placement)."""
import re, json, sys

src = open(sys.argv[1]).read()
toks = re.findall(r'\(|\)|"(?:[^"\\]|\\.)*"|[^\s()]+', src)

def parse(i):
    lst = []
    while i < len(toks):
        t = toks[i]
        if t == '(':
            sub, i = parse(i + 1); lst.append(sub)
        elif t == ')':
            return lst, i + 1
        else:
            lst.append(t.strip('"') if t.startswith('"') else t); i += 1
    return lst, i

tree, _ = parse(1)

def find_all(node, tag):
    return [c for c in node if isinstance(c, list) and c and c[0] == tag]

def first(node, tag):
    for c in node:
        if isinstance(c, list) and c and c[0] == tag:
            return c
    return None

parts = []
for fp in find_all(tree, 'footprint'):
    libname = fp[1] if len(fp) > 1 and isinstance(fp[1], str) else '?'
    ref = None
    for p in find_all(fp, 'property'):
        if len(p) >= 3 and p[1] == 'Reference':
            ref = p[2]
    if ref is None:
        for t in find_all(fp, 'fp_text'):
            if len(t) >= 3 and t[1] == 'reference':
                ref = t[2]
    if ref is None:
        continue
    # pad-extent bbox (pads are relative to the footprint origin)
    xs, ys = [], []
    for pad in find_all(fp, 'pad'):
        at = first(pad, 'at'); sz = first(pad, 'size')
        if not at or not sz:
            continue
        px, py = float(at[1]), float(at[2])
        sx, sy = float(sz[1]), float(sz[2])
        xs += [px - sx / 2, px + sx / 2]
        ys += [py - sy / 2, py + sy / 2]
    if xs:
        w, h = round(max(xs) - min(xs), 3), round(max(ys) - min(ys), 3)
    else:
        w = h = 1.0
    parts.append({"ref": ref, "fp": libname, "w_mm": w, "h_mm": h})

parts.sort(key=lambda p: p["ref"])
json.dump(parts, open('parts.json', 'w'), indent=1)
print(f"{len(parts)} parts ->", ", ".join(f"{p['ref']}({p['w_mm']}x{p['h_mm']})" for p in parts[:8]), "...")
big = sorted(parts, key=lambda p: -p['w_mm'] * p['h_mm'])[:5]
print("largest:", ", ".join(f"{p['ref']} {p['fp'].split(':')[-1]} {p['w_mm']}x{p['h_mm']}" for p in big))
