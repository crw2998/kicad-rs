#!/usr/bin/env python3
"""One-shot generator for the newstroke stroke-font data blob.

Parses KiCad's generated `common/newstroke_font.cpp` (an array of C string
literals using the Hershey-style 'R'-offset encoding) and emits a compact
blob: all glyph definition strings concatenated, separated by '\n' (which can
never occur in the data -- every data byte is printable ASCII).

Usage:
    python3 gen_newstroke.py /path/to/kicad/common/newstroke_font.cpp \
            ../data/newstroke_data.txt

Verification: prints the glyph count and an FNV-1a hash over the decoded
strings (with NUL separators) so the result can be compared against a C
oracle compiled from the same .cpp (see COVERAGE.md).
"""

import sys


def parse_c_strings(src: str):
    """Extract and decode the C string literals of the newstroke_font array."""
    start = src.index("const char* const newstroke_font[] =")
    body = src[start:]
    body = body[body.index("{") + 1:]
    end = body.index("};")
    body = body[:end]

    glyphs = []
    i = 0
    n = len(body)
    while i < n:
        c = body[i]
        if c == '"':
            # decode one string literal
            i += 1
            out = []
            while True:
                c = body[i]
                if c == '\\':
                    nxt = body[i + 1]
                    if nxt == '\\':
                        out.append('\\')
                    elif nxt == '"':
                        out.append('"')
                    else:
                        raise ValueError(f"unsupported escape \\{nxt} at {i}")
                    i += 2
                elif c == '"':
                    i += 1
                    break
                else:
                    out.append(c)
                    i += 1
            glyphs.append("".join(out))
        elif c == '/' and body[i + 1] == '*':
            i = body.index("*/", i) + 2
        elif c == '/' and body[i + 1] == '/':
            i = body.index("\n", i) + 1
        elif c in ' \t\n\r,':
            i += 1
        else:
            raise ValueError(f"unexpected char {c!r} at {i}")
    return glyphs


def fnv1a(data: bytes) -> int:
    h = 0xcbf29ce484222325
    for b in data:
        h ^= b
        h = (h * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
    return h


def main():
    cpp_path, out_path = sys.argv[1], sys.argv[2]
    with open(cpp_path, "r", encoding="utf-8") as f:
        src = f.read()

    glyphs = parse_c_strings(src)

    for g in glyphs:
        # Separator safety + ASCII-only check + even length (coordinate pairs)
        assert "\n" not in g
        assert all(0x20 <= ord(ch) < 0x7F for ch in g), g
        assert len(g) % 2 == 0, g

    blob = "\n".join(glyphs)
    with open(out_path, "w", encoding="ascii", newline="") as f:
        f.write(blob)

    # Hash with NUL separators (matches the C oracle, which hashes each
    # NUL-terminated string including the terminator).
    h = fnv1a(b"\0".join(g.encode("ascii") for g in glyphs) + b"\0")
    print(f"glyph count: {len(glyphs)}")
    print(f"fnv1a (NUL-separated, trailing NUL): {h:#018x}")
    print(f"blob bytes: {len(blob)}")


if __name__ == "__main__":
    main()
