#!/usr/bin/env python3
"""Independent derivation of the metrics golden values used in
tests/metrics_golden.rs.

This re-implements, in Python (IEEE doubles, like C++), the exact arithmetic
of:
  - STROKE_FONT::GetTextAsGlyphs   (common/font/stroke_font.cpp:202-291)
  - free drawMarkup                (common/font/font.cpp:280-389)
  - FONT::StringBoundaryLimits     (common/font/font.cpp:451-478)
  - FONT::getLinePositions         (common/font/font.cpp:181-247)
  - STROKE_FONT::GetInterline      (common/font/stroke_font.cpp:194-199)

It decodes the newstroke glyphs straight from the converted blob with its own
tiny decoder, so it shares no code with the Rust implementation.

Markup parse trees for the chosen strings are hard-coded (kept trivial on
purpose) instead of going through a parser.
"""

import math
import os

HERE = os.path.dirname(os.path.abspath(__file__))
BLOB = os.path.join(HERE, "..", "data", "newstroke_data.txt")

SCALE = 1.0 / 21.0
FONT_OFFSET = -8
ITALIC_TILT = 1.0 / 8


def kiround(v: float) -> int:
    # KiROUND: llround = round half away from zero
    return int(math.floor(v + 0.5)) if v >= 0 else int(math.ceil(v - 0.5))


def trunc(v: float) -> int:
    # C++ double->int conversion truncates toward zero
    return int(v)


def load_glyphs():
    with open(BLOB, "r", encoding="ascii", newline="") as f:
        defs = f.read().split("\n")

    glyphs = []  # (width, miny, maxy) -- bbox: origin (0, miny), end (width, maxy)
    for d in defs:
        start_x = (ord(d[0]) - ord('R')) * SCALE
        end_x = (ord(d[1]) - ord('R')) * SCALE
        width = end_x - start_x
        miny = 0.0
        maxy = 0.0
        i = 2
        while i < len(d):
            c0, c1 = d[i], d[i + 1]
            if c0 == ' ' and c1 == 'R':
                pass  # pen up
            else:
                y = (ord(c1) - ord('R') + FONT_OFFSET) * SCALE
                miny = min(miny, y)
                maxy = max(maxy, y)
            i += 2
        glyphs.append((width, miny, maxy))
    return glyphs


GLYPHS = load_glyphs()
SPACE_WIDTH = GLYPHS[0][0]


def get_text_as_glyphs(text, size, position, style):
    """Returns (bbox_origin, bbox_end, cursor). bbox normalized.
    style: set of flags from {'ITALIC','SUBSCRIPT','SUPERSCRIPT','BOLD'}"""
    TAB_WIDTH = 4
    INTER_CHAR = 0.2
    SUPER_SUB_SIZE_MULTIPLIER = 0.8
    SUPER_HEIGHT_OFFSET = 0.35
    SUB_HEIGHT_OFFSET = 0.15

    cx, cy = position
    gsx, gsy = float(size[0]), float(size[1])
    char_count = 0

    if 'SUBSCRIPT' in style or 'SUPERSCRIPT' in style:
        gsx *= SUPER_SUB_SIZE_MULTIPLIER
        gsy *= SUPER_SUB_SIZE_MULTIPLIER
        if 'SUBSCRIPT' in style:
            cy = trunc(cy + gsy * SUB_HEIGHT_OFFSET)
        else:
            cy = trunc(cy - gsy * SUPER_HEIGHT_OFFSET)

    for ch in text:
        if ch == '\t':
            char_count = (char_count // TAB_WIDTH + 1) * TAB_WIDTH - 1
            new_cursor = trunc(position[0] + size[0] * char_count + size[0] * SPACE_WIDTH)
            while new_cursor <= cx:
                char_count += TAB_WIDTH
                new_cursor += size[0] * TAB_WIDTH
            cx = new_cursor
        elif ch == ' ':
            cx += kiround(gsx * SPACE_WIDTH)
        else:
            dd = ord(ch) - ord(' ')
            if dd < 0 or dd >= len(GLYPHS):
                dd = ord('?') - ord(' ')
            width, miny, maxy = GLYPHS[dd]
            # glyphExtents = bbox.GetEnd() * glyphSize; cursor.x += KiROUND(x)
            cx += kiround(width * gsx)
        char_count += 1

    # BBox: SetOrigin(aPosition); SetEnd(cursor.x - KiROUND(gsx*0.2),
    #        (int)(cursor.y - gsy)); Normalize()
    ox, oy = position
    ex = cx - kiround(gsx * INTER_CHAR)
    ey = trunc(cy - gsy)
    x0, x1 = min(ox, ex), max(ox, ex)
    y0, y1 = min(oy, ey), max(oy, ey)
    return (x0, y0), (x1, y1), (cx, position[1])


def merge(b1, b2):
    if b1 is None:
        return b2
    (ax0, ay0), (ax1, ay1) = b1
    (bx0, by0), (bx1, by1) = b2
    return (min(ax0, bx0), min(ay0, by0)), (max(ax1, bx1), max(ay1, by1))


def draw_markup(nodes, size, style=frozenset()):
    """nodes: list of (kind, text) where kind in {'str','sub','sup','over'}.
    For 'sub'/'sup'/'over' the text is the single anyStringWithinBraces child.
    Returns (bbox, cursor)."""
    bbox = None
    pos = (0, 0)
    for kind, txt in nodes:
        s = set(style)
        if kind == 'sub':
            s.add('SUBSCRIPT')
        elif kind == 'sup':
            s.add('SUPERSCRIPT')
        o, e, pos = get_text_as_glyphs(txt, size, pos, s)
        bbox = merge(bbox, (o, e))
    return bbox, pos


def string_boundary_limits(nodes, size, thickness, bold, italic):
    style = set()
    if bold:
        style.add('BOLD')
    if italic:
        style.add('ITALIC')
    (o, e), _ = draw_markup(nodes, size, frozenset(style))
    infl = kiround(thickness * 1.5)
    o = (o[0] - infl, o[1] - infl)
    e = (e[0] + infl, e[1] + infl)
    return (e[0] - o[0], e[1] - o[1])


def get_interline(glyph_height):
    return glyph_height * 1.68 * 0.9583


def get_line_positions(lines_nodes, position, size, stroke_width, italic,
                       halign, valign, line_spacing=1.0):
    """lines_nodes: list of markup node-lists, one per line."""
    interline = trunc(get_interline(size[1]) * line_spacing)
    height = 0
    extents = []
    for i, nodes in enumerate(lines_nodes):
        pos = (position[0], position[1] + i * interline)
        # boundingBoxSingleLine -> drawMarkup starting at pos
        bbox = None
        p = pos
        style = {'ITALIC'} if italic else set()
        for kind, txt in nodes:
            s = set(style)
            if kind == 'sub':
                s.add('SUBSCRIPT')
            elif kind == 'sup':
                s.add('SUPERSCRIPT')
            o, e, p = get_text_as_glyphs(txt, size, p, s)
            bbox = merge(bbox, (o, e))
        end = p
        extents.append((end[0] - pos[0], end[1] - pos[1]))
        if i == 0:
            height = trunc(height + size[1] * 1.17)
        else:
            height += interline

    ox, oy = 0, size[1]
    # stroke font fudge factors
    ox = trunc(ox + stroke_width / 1.52)
    oy = trunc(oy - stroke_width * 0.052)

    if valign == 'center':
        oy -= height // 2 if height >= 0 else -((-height) // 2)
    elif valign == 'bottom':
        oy -= height

    positions = []
    for i, (lw, lh) in enumerate(extents):
        lox, loy = ox, oy + i * interline
        if halign == 'center':
            lox = -(lw // 2) if lw >= 0 else (-lw) // 2  # C++ trunc division
        elif halign == 'right':
            lox = -(lw + ox)
        positions.append((position[0] + lox, position[1] + loy))
    return positions, extents


def show_glyph_bbox(ch):
    width, miny, maxy = GLYPHS[ord(ch) - ord(' ')]
    print(f"  glyph {ch!r}: width={width!r} miny={miny!r} maxy={maxy!r}")


if __name__ == "__main__":
    print("== glyph bboxes ==")
    for ch in " A0~?Helo":
        show_glyph_bbox(ch)

    size = (1000, 1000)
    print("\n== string_boundary_limits (size 1000x1000) ==")
    cases = [
        ("Hello", [('str', "Hello")], 0, False, False),
        ("Hello thick200", [('str', "Hello")], 200, False, False),
        ("Hello italic", [('str', "Hello")], 0, False, True),
        ("Hello bold t250", [('str', "Hello")], 250, True, False),
        ("V_{REF}", [('str', "V"), ('sub', "REF")], 0, False, False),
        ("e^{ipi}", [('str', "e"), ('sup', "ipi")], 0, False, False),
        ("~{OVER}", [('over', "OVER")], 0, False, False),
        ("x y", [('str', "x y")], 0, False, False),
        ("A\\tB", [('str', "A\tB")], 0, False, False),
    ]
    for name, nodes, th, bold, italic in cases:
        w, h = string_boundary_limits(nodes, size, th, bold, italic)
        print(f"  {name!r}: ({w}, {h})")

    print("\n== interline ==")
    print(f"  get_interline(1000) = {get_interline(1000)!r} -> int {trunc(get_interline(1000))}")

    print("\n== get_line_positions 'AB\\nCD\\nEF' pos (10000,20000) size 1000x1000 sw=120 ==")
    lines = [[('str', "AB")], [('str', "CD")], [('str', "EF")]]
    for halign in ('left', 'center', 'right'):
        for valign in ('top', 'center', 'bottom'):
            pos, ext = get_line_positions(lines, (10000, 20000), size, 120,
                                          False, halign, valign)
            print(f"  h={halign:6} v={valign:6} positions={pos} extents={ext}")
