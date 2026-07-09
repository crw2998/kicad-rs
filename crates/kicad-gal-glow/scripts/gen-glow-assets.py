#!/usr/bin/env python3
"""Generate the binary assets for kicad-gal-glow from KiCad's C sources.

Provenance: KiCad master checkout at /root/workspace/kicad (see COVERAGE.md for
the pinned commit). This script is NOT run at build time (checked-in .bin +
`include_bytes!`); keep it for regeneration + provenance.

Outputs (into ../assets):
  font_atlas.bin   RGB8 1024x1024 MSDF atlas   (from common/gal/opengl/bitmap_font_img.c)
  font_glyphs.bin  packed glyph metrics table  (from common/gal/opengl/bitmap_font_desc.c)
  smaa_area.bin    RG8  160x560                (from common/gal/opengl/SmaaAreaTex.h)
  smaa_search.bin  R8   64x16                  (from common/gal/opengl/SmaaSearchTex.h)

font_glyphs.bin layout (little-endian):
  magic   u32 = 0x54_4E_46_47  ('GFNT')
  version u32 = 1
  smooth_pixels u32
  min_y f32, max_y f32
  atlas_w u32, atlas_h u32
  n_spans u32, n_glyphs u32
  spans[n_spans]:  (start u32, end u32, cumulative u32)
  glyphs[n_glyphs]:(ax u32, ay u32, aw u32, ah u32,
                    minx f32, maxx f32, miny f32, maxy f32, advance f32)
"""
import os, re, struct, sys, warnings
import numpy as np

KICAD = os.environ.get("KICAD_SRC", "/root/workspace/kicad")
OPENGL = os.path.join(KICAD, "common/gal/opengl")
OUT = os.path.join(os.path.dirname(__file__), "..", "assets")
os.makedirs(OUT, exist_ok=True)


def parse_byte_array(path, array_name, expected_len):
    with open(path) as f:
        text = f.read()
    m = re.search(re.escape(array_name) + r"\[\]\s*=\s*\{", text)
    if not m:
        raise SystemExit(f"array {array_name} not found in {path}")
    body = text[m.end():]
    body = body[: body.index("}")]
    # SMAA arrays are hex ("0x1f"), the font atlas is decimal; int(t, 0) handles both.
    tokens = re.findall(r"0[xX][0-9a-fA-F]+|\d+", body)
    arr = bytes(int(t, 0) & 0xFF for t in tokens)
    if len(arr) != expected_len:
        raise SystemExit(f"{array_name}: got {len(arr)} bytes, expected {expected_len}")
    return arr


def parse_font_image(path):
    with open(path) as f:
        text = f.read()
    m = re.search(r"font_image\s*=\s*\{", text)
    body = text[m.end():]
    # header ints: width, height, char_border, spacing, then the pixels brace
    hm = re.match(r"\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*,\s*\{", body)
    w, h, char_border, spacing = (int(hm.group(i)) for i in range(1, 5))
    pixels = body[hm.end():]
    pixels = pixels[: pixels.index("}")]
    pixels = pixels.strip().rstrip(",").strip()  # drop the trailing comma before '}'
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        arr = np.fromstring(pixels, dtype=float, sep=",")
    exp = w * h * 3
    if len(arr) != exp:
        raise SystemExit(f"font atlas: got {len(arr)} bytes, expected {exp} ({w}x{h}x3)")
    return w, h, arr.astype(np.uint8).tobytes()


def parse_font_desc(path):
    with open(path) as f:
        text = f.read()
    fi = re.search(r"font_information\s*=\s*\{([^}]*)\}", text).group(1)
    nums = [x.strip() for x in fi.split(",")]
    smooth = int(nums[0])
    min_y = float(nums[1].rstrip("f"))
    max_y = float(nums[2].rstrip("f"))

    def rows(name):
        m = re.search(re.escape(name) + r"\[\]\s*=\s*\{", text)
        body = text[m.end():]
        # up to the closing "};" of the top-level array
        depth = 1
        out = []
        i = 0
        while depth > 0:
            c = body[i]
            if c == "{":
                depth += 1
            elif c == "}":
                depth -= 1
                if depth == 0:
                    break
            i += 1
        block = body[:i]
        for row in re.findall(r"\{([^{}]*)\}", block):
            out.append([t.strip() for t in row.split(",") if t.strip() != ""])
        return out

    spans = rows("font_codepoint_spans")
    glyphs = rows("font_codepoint_infos")
    return smooth, min_y, max_y, spans, glyphs


def main():
    # SMAA lookup textures
    area = parse_byte_array(os.path.join(OPENGL, "SmaaAreaTex.h"), "areaTexBytes", 160 * 560 * 2)
    with open(os.path.join(OUT, "smaa_area.bin"), "wb") as f:
        f.write(area)
    search = parse_byte_array(os.path.join(OPENGL, "SmaaSearchTex.h"), "searchTexBytes", 64 * 16)
    with open(os.path.join(OUT, "smaa_search.bin"), "wb") as f:
        f.write(search)

    # Font atlas
    aw, ah, atlas = parse_font_image(os.path.join(OPENGL, "bitmap_font_img.c"))
    with open(os.path.join(OUT, "font_atlas.bin"), "wb") as f:
        f.write(atlas)

    # Glyph metrics
    smooth, min_y, max_y, spans, glyphs = parse_font_desc(os.path.join(OPENGL, "bitmap_font_desc.c"))
    buf = bytearray()
    buf += struct.pack("<II", 0x544E4647, 1)
    buf += struct.pack("<Iff", smooth, min_y, max_y)
    buf += struct.pack("<II", aw, ah)
    buf += struct.pack("<II", len(spans), len(glyphs))
    for s in spans:
        buf += struct.pack("<III", int(s[0]), int(s[1]), int(s[2]))
    for g in glyphs:
        buf += struct.pack(
            "<IIIIfffff",
            int(g[0]), int(g[1]), int(g[2]), int(g[3]),
            float(g[4].rstrip("f")), float(g[5].rstrip("f")),
            float(g[6].rstrip("f")), float(g[7].rstrip("f")), float(g[8].rstrip("f")),
        )
    with open(os.path.join(OUT, "font_glyphs.bin"), "wb") as f:
        f.write(buf)

    import hashlib
    print(f"font_atlas.bin   {len(atlas):>8} bytes  {aw}x{ah}x3  sha256={hashlib.sha256(atlas).hexdigest()[:16]}")
    print(f"font_glyphs.bin  {len(buf):>8} bytes  {len(spans)} spans {len(glyphs)} glyphs  sha256={hashlib.sha256(bytes(buf)).hexdigest()[:16]}")
    print(f"smaa_area.bin    {len(area):>8} bytes  160x560 RG8  sha256={hashlib.sha256(area).hexdigest()[:16]}")
    print(f"smaa_search.bin  {len(search):>8} bytes  64x16 R8    sha256={hashlib.sha256(search).hexdigest()[:16]}")


if __name__ == "__main__":
    main()
