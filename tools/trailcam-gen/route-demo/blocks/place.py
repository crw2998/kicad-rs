#!/usr/bin/env python3
"""
blocks strategy: functional-block clustering placement generator.

KEY REALITY: pcbr place-check measures overlaps/off-board using each footprint's
COURTYARD (F.CrtYd), not the pad bounding box. The ESP32-WROOM-32 courtyard is a
huge 48 x 41.25 mm rectangle (it includes the antenna keep-out that juts 15 mm
beyond the module body). So we must:
  - parse the real courtyard rectangle per footprint (fallback: pad bbox + 0.25),
  - keep every courtyard inside the board with margin,
  - keep every pair of courtyards apart by >= GAP,
and pack each functional block into its own board region on a fine grid, anchoring
the big parts (U3, U4, J2) first.

We orient U3 so its antenna keep-out points UP toward the top edge (off into the
top margin / empty north band), which leaves U3's TIGHT courtyard edge (the +y
side, only +10.5 mm) facing the rest of the board where the decoupling caps and
the SD/camera fan-out live.
"""
import json, glob, math, re, os, collections

HERE  = os.path.dirname(os.path.abspath(__file__))
FPDIR = "/usr/share/kicad/footprints"
BOARD = 100.0
MARGIN = 3.0      # board-edge keep-out for courtyards
GAP   = 0.6       # min gap between two courtyards (>0.5 requirement)

parts = {p["ref"]: p for p in json.load(open(os.path.join(HERE, "parts.json")))}
rats  = json.load(open(os.path.join(HERE, "ratsnest.json")))

# ---------------------------------------------------------------------------
# 1. Per-footprint COURTYARD rectangle relative to the footprint ORIGIN (rot=0).
#    Fallback to pad bbox inflated by 0.25 mm if no usable courtyard.
# ---------------------------------------------------------------------------
def fp_rect(fp_name):
    """Bounding rect of the footprint (relative to origin, rot=0) that matches what
    pcbr place-check measures: the UNION of courtyard + fab + silk graphics + pads.
    (place-check's box for e.g. the microSD is driven by its F.Fab card outline,
    which juts ~5 mm past the courtyard; the radial cap's courtyard is a circle.)"""
    name = fp_name.split(":")[-1]
    g = glob.glob(f"{FPDIR}/*.pretty/{name}.kicad_mod")
    if not g:
        raise SystemExit(f"footprint not found: {fp_name}")
    t = open(g[0]).read()
    bb = [1e9, 1e9, -1e9, -1e9]
    def add(x, y):
        bb[0] = min(bb[0], x); bb[1] = min(bb[1], y)
        bb[2] = max(bb[2], x); bb[3] = max(bb[3], y)
    LAYERS = ("F.CrtYd", "F.Fab", "F.SilkS")
    for it in re.split(r"(?=\((?:fp_line|fp_poly|fp_rect|fp_circle|fp_arc)\b)", t):
        if not any(l in it for l in LAYERS):
            continue
        if "fp_circle" in it:                  # bbox = center +/- radius
            cm = re.search(r"center\s+(-?\d+\.?\d*)\s+(-?\d+\.?\d*)", it)
            em = re.search(r"end\s+(-?\d+\.?\d*)\s+(-?\d+\.?\d*)", it)
            if cm and em:
                cx0, cy0 = float(cm.group(1)), float(cm.group(2))
                r = math.hypot(float(em.group(1)) - cx0, float(em.group(2)) - cy0)
                add(cx0 - r, cy0 - r); add(cx0 + r, cy0 + r)
                continue
        for a, b in re.findall(r"(?:start|end|center|mid|xy)\s+(-?\d+\.?\d*)\s+(-?\d+\.?\d*)", it):
            add(float(a), float(b))
    # pads
    for m in re.finditer(r"\(pad\b", t):
        sub = t[m.start():m.start() + 500]
        am = re.search(r"\(at\s+(-?\d+\.?\d*)\s+(-?\d+\.?\d*)", sub)
        sm = re.search(r"\(size\s+(-?\d+\.?\d*)\s+(-?\d+\.?\d*)", sub)
        if am and sm:
            x, y = float(am.group(1)), float(am.group(2))
            w, h = float(sm.group(1)), float(sm.group(2))
            add(x - w/2, y - h/2); add(x + w/2, y + h/2)
    if bb[0] > 1e8:                            # nothing parsed (shouldn't happen)
        raise SystemExit(f"no geometry for {fp_name}")
    return tuple(bb)

# SAFE = 0.2 mm conservative inflation so our collision/edge model is always >=
# what place-check measures (covers silk/text that may poke slightly past CrtYd,
# e.g. the microSD shell), guaranteeing 0 overlaps / 0 off-board by construction.
SAFE = 0.3
def _inflate(r):
    return (r[0] - SAFE, r[1] - SAFE, r[2] + SAFE, r[3] + SAFE)

RECT = {ref: _inflate(fp_rect(p["fp"])) for ref, p in parts.items()}

def rot_pt(x, y, deg):
    r = math.radians(deg); c, s = math.cos(r), math.sin(r)
    return (x * c - y * s, x * s + y * c)

def rect_after_rot(ref, deg):
    """Courtyard rect relative to ORIGIN after rotation: (bx0,by0,bx1,by1)."""
    x0, y0, x1, y1 = RECT[ref]
    pts = [rot_pt(x0, y0, deg), rot_pt(x1, y0, deg),
           rot_pt(x1, y1, deg), rot_pt(x0, y1, deg)]
    xs = [p[0] for p in pts]; ys = [p[1] for p in pts]
    return min(xs), min(ys), max(xs), max(ys)

def origin_for_center(ref, cx, cy, deg):
    bx0, by0, bx1, by1 = rect_after_rot(ref, deg)
    return (cx - (bx0 + bx1) / 2.0, cy - (by0 + by1) / 2.0)

def half(ref, deg):
    bx0, by0, bx1, by1 = rect_after_rot(ref, deg)
    return (bx1 - bx0) / 2.0, (by1 - by0) / 2.0

# ---------------------------------------------------------------------------
# 2. Functional-block membership (refdes + nets).
# ---------------------------------------------------------------------------
POWER  = ["J1", "U1", "L1", "D1", "U2", "C1", "C2", "C3", "C4", "C5",
          "R1", "R2", "LED1", "R3"]
ESP32  = ["U3", "C6", "C7", "C8", "C9", "C10", "R4", "SW1", "SW2", "R5"]
CAMERA = ["U4", "R10", "R11"]
SD     = ["J2", "R20", "R21", "R22", "R23", "R24", "C20", "C21", "C22", "C23"]
assert sorted(POWER + ESP32 + CAMERA + SD) == sorted(parts)

placement = {}          # ref -> (ox, oy, rot)
occupied  = []          # list of (x0,y0,x1,y1) placed courtyard rects (board coords)

def hits(bb):
    x0, y0, x1, y1 = bb
    for (a0, b0, a1, b1) in occupied:
        if x0 < a1 + GAP and a0 < x1 + GAP and y0 < b1 + GAP and b0 < y1 + GAP:
            return True
    return False

def in_board(bb):
    x0, y0, x1, y1 = bb
    return (x0 >= MARGIN - 1e-6 and y0 >= MARGIN - 1e-6
            and x1 <= BOARD - MARGIN + 1e-6 and y1 <= BOARD - MARGIN + 1e-6)

def commit(ref, cx, cy, deg):
    ox, oy = origin_for_center(ref, cx, cy, deg)
    hx, hy = half(ref, deg)
    bb = (cx - hx, cy - hy, cx + hx, cy + hy)
    placement[ref] = (round(ox, 3), round(oy, 3), deg)
    occupied.append(bb)
    return bb

def place_anchor(ref, cx, cy, deg=0):
    bb = commit(ref, cx, cy, deg)
    if not in_board(bb):
        raise SystemExit(f"anchor {ref} off-board: {bb}")
    return bb

def frange(a, b, step):
    if b < a - 1e-9:
        return
    n = int(round((b - a) / step))
    for i in range(n + 1):
        yield a + i * step

def place_grid(ref, x_lo, x_hi, y_lo, y_hi, deg=0, step=0.5, order="rows",
               near=None):
    """Place body CENTER on a fine grid in the region, first free + in-board slot.
    near=(px,py): prefer slots closest to that point."""
    hx, hy = half(ref, deg)
    xs = list(frange(max(x_lo, MARGIN) + hx, min(x_hi, BOARD - MARGIN) - hx, step))
    ys = list(frange(max(y_lo, MARGIN) + hy, min(y_hi, BOARD - MARGIN) - hy, step))
    if not xs or not ys:
        return None
    if order == "rows":
        cand = [(x, y) for y in ys for x in xs]
    elif order == "cols":
        cand = [(x, y) for x in xs for y in ys]
    else:
        cand = [(x, y) for y in ys for x in xs]
    if near is not None:
        px, py = near
        cand.sort(key=lambda c: (c[0]-px)**2 + (c[1]-py)**2)
    for (cx, cy) in cand:
        bb = (cx - hx, cy - hy, cx + hx, cy + hy)
        if in_board(bb) and not hits(bb):
            return commit(ref, cx, cy, deg)
    return None

def must(bb, ref):
    if bb is None:
        raise SystemExit(f"could not place {ref}")
    return bb

# ---------------------------------------------------------------------------
# 3. ANCHORS (big parts first): U3 center, U4 right edge vertical, J2 bottom.
#    U3 rot=0 -> antenna keep-out points UP (north). We push U3 DOWN/center so the
#    keep-out occupies the otherwise-empty top band; its tight +y courtyard edge
#    faces the SD/camera fan-out below.
# ---------------------------------------------------------------------------
# U3: pick a center so the 48x41 courtyard fits with margin and leaves room for the
# camera column on the right (x ~ 90) and the SD block at the bottom.
U3_DEG = 0
hx3, hy3 = half("U3", U3_DEG)              # ~24.3 x ~21.0 (incl. antenna keep-out, +SAFE)
U3_CX = 52.0                                # centered-right: opens a real top-left POWER quadrant
U3_CY = 40.0                                # raised: opens a wide band BELOW U3 for ESP satellites
                                            # (caps must hug U3's tight +y courtyard edge; the
                                            #  antenna keep-out forbids the +-x/-y sides)
place_anchor("U3", U3_CX, U3_CY, U3_DEG)
# U3 courtyard board bbox + the module PAD bbox (for hugging caps near real pads)
u3cx0, u3cy0, u3cx1, u3cy1 = U3_CX - hx3, U3_CY - hy3, U3_CX + hx3, U3_CY + hy3

# pad rectangle of U3 in board coords (origin + padbbox); used to aim fan-out caps
def pad_bbox(fp_name):
    name = fp_name.split(":")[-1]
    t = open(glob.glob(f"{FPDIR}/*.pretty/{name}.kicad_mod")[0]).read()
    pb = [1e9, 1e9, -1e9, -1e9]
    for m in re.finditer(r"\(pad\b", t):
        sub = t[m.start():m.start() + 500]
        am = re.search(r"\(at\s+(-?\d+\.?\d*)\s+(-?\d+\.?\d*)", sub)
        sm = re.search(r"\(size\s+(-?\d+\.?\d*)\s+(-?\d+\.?\d*)", sub)
        if am and sm:
            x, y = float(am.group(1)), float(am.group(2)); w, h = float(sm.group(1)), float(sm.group(2))
            pb[0] = min(pb[0], x - w/2); pb[1] = min(pb[1], y - h/2)
            pb[2] = max(pb[2], x + w/2); pb[3] = max(pb[3], y + h/2)
    return pb
u3pb = pad_bbox(parts["U3"]["fp"])
ox3, oy3, _ = placement["U3"]
u3px0, u3py0, u3px1, u3py1 = ox3 + u3pb[0], oy3 + u3pb[1], ox3 + u3pb[2], oy3 + u3pb[3]

# U4 camera header: VERTICAL on the right edge, pad column (x=0 side) faces LEFT.
U4_DEG = 0
hxU4, hyU4 = half("U4", U4_DEG)
U4_CX = BOARD - MARGIN - hxU4
U4_CY = BOARD / 2.0
place_anchor("U4", U4_CX, U4_CY, U4_DEG)
u4cx0 = U4_CX - hxU4                          # left edge of U4 courtyard (faces U3)
u4cy0 = U4_CY - hyU4

# J2 microSD on the BOTTOM edge, pad row faces UP toward U3.
J2_DEG = 0
hxJ2, hyJ2 = half("J2", J2_DEG)
J2_CX = 42.0                                  # roughly under U3, clear of left power block
J2_CY = BOARD - MARGIN - hyJ2
place_anchor("J2", J2_CX, J2_CY, J2_DEG)
j2cx0, j2cy0 = J2_CX - hxJ2, J2_CY - hyJ2
j2cx1, j2cy1 = J2_CX + hxJ2, J2_CY + hyJ2
# J2 pad bbox (top pad row faces U3)
j2pb = pad_bbox(parts["J2"]["fp"])
oxj, oyj, _ = placement["J2"]
j2py0 = oyj + j2pb[1]

# ---------------------------------------------------------------------------
# 4. POWER block: top-LEFT quadrant, LEFT of U3's courtyard. Lay the power chain
#    top->bottom as the energy flows: J1 (12V in) -> buck (U1+L1+D1+C1/C2/C3 + FB
#    Rs) -> LDO (U2 + C4/C5) -> LED1+R3. Anchor the big parts on a column-major
#    grid (so they stack into tidy rows), then grid-fill the small parts.
# ---------------------------------------------------------------------------
PWR_X0, PWR_X1 = MARGIN, u3cx0 - GAP        # left of U3 courtyard (~x[3,27])
PWR_Y0, PWR_Y1 = MARGIN, u3cy1              # down to U3 courtyard bottom
# Anchor the bulky parts first, biggest -> smallest, top -> bottom.
must(place_grid("J1",  PWR_X0, PWR_X1, PWR_Y0,        13.0, 0, 0.5, "rows", near=(6, 6)),   "J1")
must(place_grid("L1",  PWR_X0, PWR_X1, 6.0,           20.0, 0, 0.5, "rows", near=(20, 9)),  "L1")
must(place_grid("U1",  PWR_X0, PWR_X1, 6.0,           20.0, 0, 0.5, "rows", near=(10, 9)),  "U1")
must(place_grid("D1",  PWR_X0, PWR_X1, 14.0,          24.0, 0, 0.5, "rows", near=(10, 18)), "D1")
must(place_grid("C1",  PWR_X0, PWR_X1, 14.0,          26.0, 0, 0.5, "rows", near=(22, 20)), "C1")
must(place_grid("U2",  PWR_X0, PWR_X1, 24.0,          36.0, 0, 0.5, "rows", near=(10, 30)), "U2")
# Small power parts: input/boot/FB + output caps + LED, grid-filled in the quadrant.
for ref in ["C2", "C3", "R1", "R2", "C4", "C5", "LED1", "R3"]:
    must(place_grid(ref, PWR_X0, PWR_X1, PWR_Y0, PWR_Y1, 0, 0.5, "rows"), ref)

# ---------------------------------------------------------------------------
# 5. ESP32 block: decoupling caps + EN/IO0 strap R/C + the two buttons. U3's wide
#    antenna keep-out forbids the +-x/-y sides, so every satellite hugs U3's TIGHT
#    +y (bottom) courtyard edge, packed in the wide band BELOW the module (this is
#    the side the +3V3 / strap / button pins exit toward). Reserve the very bottom
#    of this band as the SD-bus corridor down to J2.
# ---------------------------------------------------------------------------
u3cmidx = (u3px0 + u3px1) / 2.0             # U3 pad centroid x
ESP_X0, ESP_X1 = u3cx0, u3cx1              # span U3's full courtyard width (~x[28,76])
esp_y0 = u3cy1 + GAP                        # just under U3 courtyard
# Row 1: buttons SW1/SW2 at the LEFT and RIGHT ends, decoupling caps + strap Rs
# packed between them, all aimed up at the module pad row.
SW1_C = place_grid("SW1", ESP_X0, ESP_X0 + 12.0, esp_y0, esp_y0 + 9.0, 0, 0.5, "rows",
                   near=(ESP_X0 + 3, esp_y0 + 2))
must(SW1_C, "SW1")
SW2_C = place_grid("SW2", ESP_X1 - 12.0, ESP_X1, esp_y0, esp_y0 + 9.0, 0, 0.5, "rows",
                   near=(ESP_X1 - 3, esp_y0 + 2))
must(SW2_C, "SW2")
# Decoupling caps in a tidy row hugging U3's bottom edge, centered under the module.
cap_y0, cap_y1 = esp_y0, esp_y0 + 3.0
for ref in ["C7", "C6", "C9", "C10"]:
    must(place_grid(ref, u3cmidx - 14, u3cmidx + 14, cap_y0, cap_y1, 0, 0.5, "rows",
                    near=(u3cmidx, cap_y0)), ref)
# EN strap: C8 (ESP_EN cap) + R4 (+3V3->EN pull-up) together, left-of-center (EN is
# on U3's left edge). CAM_XCLK series R5 right-of-center (toward camera).
must(place_grid("C8", u3cmidx - 16, u3cmidx, cap_y0, cap_y1 + 3.0, 0, 0.5, "rows",
                near=(u3cmidx - 10, cap_y0)), "C8")
must(place_grid("R4", u3cmidx - 16, u3cmidx, cap_y0, cap_y1 + 3.0, 0, 0.5, "rows",
                near=(u3cmidx - 8, cap_y0)), "R4")
must(place_grid("R5", u3cmidx, u3cmidx + 16, cap_y0, cap_y1 + 3.0, 0, 0.5, "rows",
                near=(u3cmidx + 8, cap_y0)), "R5")

# ---------------------------------------------------------------------------
# 6. CAMERA block: SCCB pull-ups R10/R11 just LEFT of U4 (between U3 and U4),
#    up near U4's SCL/SDA pads (pads 3,4 -> upper third of the strip).
# ---------------------------------------------------------------------------
cam_x0, cam_x1 = u4cx0 - 6.0, u4cx0 - GAP
must(place_grid("R11", cam_x0, cam_x1, u4cy0 + 3.0, u4cy0 + 9.0, 0, 0.5, "rows",
                near=(u4cx0 - 2, u4cy0 + 4)), "R11")
must(place_grid("R10", cam_x0, cam_x1, u4cy0 + 6.0, u4cy0 + 12.0, 0, 0.5, "rows",
                near=(u4cx0 - 2, u4cy0 + 7)), "R10")

# ---------------------------------------------------------------------------
# 7. SD block: pull-ups R20-24 in a tidy row just ABOVE J2's pad row (between U3
#    and J2), caps to the sides of J2.
# ---------------------------------------------------------------------------
pu_y0, pu_y1 = j2py0 - 5.0, j2py0 - GAP
for ref in ["R21", "R22", "R20", "R23", "R24"]:
    must(place_grid(ref, j2cx0 - 1.0, j2cx1 + 1.0, pu_y0, pu_y1, 0, 0.5, "rows"), ref)
# SD caps flank J2 left/right
sd_caps = ["C20", "C21", "C22", "C23"]
for i, c in enumerate(sd_caps):
    if i % 2 == 0:
        must(place_grid(c, j2cx0 - 6.0, j2cx0 - GAP, j2cy0, j2cy1, 0, 0.5, "rows"), c)
    else:
        must(place_grid(c, j2cx1 + GAP, j2cx1 + 6.0, j2cy0, j2cy1, 0, 0.5, "rows"), c)

# ---------------------------------------------------------------------------
# 8. Guards + emit.
# ---------------------------------------------------------------------------
miss = [r for r in parts if r not in placement]
if miss:
    raise SystemExit(f"unplaced: {miss}")
for ref, (ox, oy, deg) in placement.items():
    bx0, by0, bx1, by1 = rect_after_rot(ref, deg)
    bb = (ox + bx0, oy + by0, ox + bx1, oy + by1)
    if not in_board(bb):
        print(f"WARN off-board {ref}: {tuple(round(v,2) for v in bb)}")

out = [{"ref": r, "x": placement[r][0], "y": placement[r][1], "rot": placement[r][2]}
       for r in sorted(placement)]
json.dump(out, open(os.path.join(HERE, "placement.json"), "w"), indent=1)
print(f"wrote placement.json ({len(out)} parts)")
