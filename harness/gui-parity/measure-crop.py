#!/usr/bin/env python3
"""Measure the pcbnew canvas crop rect + sentinel probe pixels; writes rig-config.json.

Method:
  1. Capture the empty board with the `sentinel` scenario: a custom color theme paints
     background/grid/cursor/sheet pure #FF00FF and everything hideable is hidden, so the
     canvas is the (unique) large solid-magenta rectangle in the full-window screenshot.
  2. Capture a few contrasting chrome samples (GL/Cairo, default/classic themes, an
     m1-basic scenario with different toolbar toggle states, two different boards).
  3. Pick 4 probe pixels (one per side, just outside the crop) whose color is identical
     across ALL samples -- window chrome that does not depend on scenario or board.
     Every subsequent capture asserts these before trusting the crop (layout-shift guard).

Run this once per container/environment; re-run if any capture aborts with LAYOUT SHIFT.
"""

import json
import os
import subprocess
import sys

RIG_ROOT = os.path.dirname(os.path.abspath(__file__))
W, H = 1600, 1200

SAMPLES = [
    ("boards/empty.kicad_pcb", "scenarios/internal/sentinel.json", "sentinel"),
    ("/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb", "scenarios/smoke/gl-aa0-fit.json", "s1"),
    ("/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb", "scenarios/smoke/ca-aa2-cls.json", "s2"),
    ("/usr/share/kicad/demos/custom_pads_test/custom_pads_test.kicad_pcb",
     "scenarios/m1-basic/ca-aa0-bcu-cls.json", "s3"),
]


def sh(cmd, **kw):
    r = subprocess.run(cmd, **kw)
    if r.returncode != 0:
        sys.exit(f"command failed: {' '.join(cmd)}")
    return r


def raw_rgb(png):
    r = subprocess.run(["convert", png, "-depth", "8", "rgb:-"], capture_output=True)
    if len(r.stdout) != W * H * 3:
        sys.exit(f"unexpected raw size for {png}: {len(r.stdout)}")
    return r.stdout


def pix(raw, x, y):
    i = (y * W + x) * 3
    return raw[i], raw[i + 1], raw[i + 2]


def main():
    os.chdir(RIG_ROOT)
    fulls = {}
    for board, scenario, tag in SAMPLES:
        full = f"tmp/measure-{tag}.png"
        print(f"== capturing {tag}: {os.path.basename(board)} x {os.path.basename(scenario)}")
        sh([sys.executable, "capture.py", "--board", board, "--scenario", scenario,
            "--out", "tmp/measure", "--full-to", full, "--no-probe-check", "--steal"])
        fulls[tag] = raw_rgb(full)

    # 1. crop rect from the sentinel image: rows whose longest #FF00FF run is the mode
    sent = fulls["sentinel"]
    magenta = (255, 0, 255)
    from collections import Counter
    runs = Counter()
    rowbest = {}
    for y in range(H):
        best = (0, 0)
        start, cur = -1, 0
        for x in range(W):
            if pix(sent, x, y) == magenta:
                if start < 0:
                    start = x
                cur += 1
                if cur > best[1]:
                    best = (start, cur)
            else:
                start, cur = -1, 0
        rowbest[y] = best
        if best[1] > 400:
            runs[best] += 1
    if not runs:
        sys.exit("no magenta canvas found -- sentinel scenario broken?")
    (cx, cw), _ = runs.most_common(1)[0]
    ys = [y for y, b in rowbest.items() if b == (cx, cw)]
    cy, ch = min(ys), max(ys) - min(ys) + 1
    if ys != list(range(cy, cy + ch)):
        sys.exit(f"magenta rows not contiguous: {ys[:5]}...")
    print(f"canvas crop: x={cx} y={cy} w={cw} h={ch}")

    # 2. probe pixels: one per side, identical across all samples
    samples = list(fulls.values())

    def agree(x, y):
        c0 = pix(samples[0], x, y)
        return c0 if all(pix(s, x, y) == c0 for s in samples[1:]) else None

    probes = []
    sides = {
        "left":   [(cx - off, cy + dy) for dy in range(ch // 2, ch - 8, 97) for off in range(3, 15)],
        "top":    [(cx + dx, cy - off) for dx in range(cw // 2, cw - 8, 97) for off in range(3, 15)],
        "right":  [(cx + cw - 1 + off, cy + dy) for dy in range(8, ch // 2, 61) for off in range(3, 15)],
        "bottom": [(cx + dx, cy + ch - 1 + off) for dx in range(8, cw // 2, 61) for off in range(3, 15)],
    }
    for side, cands in sides.items():
        found = None
        for x, y in cands:
            if not (0 <= x < W and 0 <= y < H):
                continue
            if cx <= x < cx + cw and cy <= y < cy + ch:
                continue
            c = agree(x, y)
            if c is not None:
                found = [x, y, "#%02X%02X%02X" % c]
                break
        if not found:
            sys.exit(f"no stable probe pixel found on side {side}")
        print(f"probe {side}: {found}")
        probes.append(found)

    rig = json.load(open("rig-config.json"))
    rig["crop"] = [cx, cy, cw, ch]
    rig["probes"] = probes
    rig["canvas_key_point"] = [cx + cw // 2, cy + ch // 2]
    rig.pop("_note", None)
    mx, my = rig["mouse_park"]
    if cx <= mx < cx + cw and cy <= my < cy + ch:
        sys.exit("mouse_park is inside the canvas crop -- fix rig-config.json")
    with open("rig-config.json", "w") as f:
        json.dump(rig, f, indent=2)
        f.write("\n")
    print("rig-config.json updated")


if __name__ == "__main__":
    main()
