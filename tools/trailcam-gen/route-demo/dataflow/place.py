#!/usr/bin/env python3
"""DATAFLOW (signal-flow linear) placement generator for the 37-part ESP32
trail-camera PCB.

The board reads left -> right the way the signal travels:

    [J1 12V] -> [buck U1 + L1 + D1 + caps] -> [LDO U2]  ||  ESP32 U3 (center)
                                                            -> CAMERA U4 (RIGHT edge)
                                                            -> microSD J2 (BOTTOM edge)

LEGALITY MODEL (important):
  pcbr place-check judges OVERLAP on each footprint's body box and OFFBOARD on
  the body too. The body that matters is the UNION of the courtyard (F.CrtYd) AND
  the fabrication outline (F.Fab) AND the pads -- e.g. the microSD J2's metal
  cage shows only on F.Fab and reaches +13.72mm in Y (well past its 8.88mm
  courtyard), and the ESP32 U3 carries a 48x41mm antenna-keepout courtyard that
  is OFFSET from the origin (extends ~30.7mm in -Y, the antenna end; only
  ~10.5mm in +Y where the pads live). So this generator floorplans in the REAL
  union body boxes (body.json, extracted from the board) and rotates them
  properly, keeping every body inside a 3mm margin and every pair's bodies
  disjoint (+0.6mm).

  Separately, pcbr place-check has a known fp_poly bbox bug (it reads silk/fab
  pin-1 triangle polys as ABSOLUTE coords anchored at 0,0, phantom-stretching
  U1/U2/U3 to the corner). The driver strips those 3 cosmetic fp_poly elements
  from the board as a deterministic post-process (strip_poly.py) -- it touches no
  pad/net/courtyard, so netcheck + routing are unaffected.

ORIENTATION (drive the buses straight):
  * U3 rot=0  -> right pad bank (pads 25..38: CAM_D7..D0 / PCLK / HREF / XCLK
    half) faces +X straight at U4 on the right edge; antenna keepout points -Y
    (off the top edge); SD pads (13,14 lower-left) face down toward J2.
  * U4 rot=0  -> already a vertical strip running +Y; on the RIGHT edge so CAM_*
    leave U3's right bank and run straight right into it.
  * J2 rot=0  -> its 9-pad signal row (SD_CLK/CMD/D0..D3 etc.) is the -Y row, so
    on the BOTTOM edge those pads face UP toward U3 and the SD bus drops straight
    down; the cage (Fab +Y) tucks toward the bottom edge.

Output: placement.json = [{ref,x,y,rot}], x,y = footprint ORIGIN in mm.
"""
import json, math
from collections import defaultdict

W = H = 100.0
EDGE = 3.0          # keep every body this far from the outline
GAP  = 0.6          # min body-to-body gap (place-check wants > 0.5)

parts = json.load(open("parts.json"))
rats  = json.load(open("ratsnest.json"))
BODY  = json.load(open("body.json"))      # real union body boxes (local, rot0)

P    = {p["ref"]: p for p in parts}
REFS = [p["ref"] for p in parts]

# ---------------------------------------------------------------------------
# rotate a local body box about the origin into the board frame; return the
# axis-aligned extents (handedness is irrelevant for an AABB).
# ---------------------------------------------------------------------------
def rot_box(ref, rot):
    b = BODY[ref]
    corners = [(b["minx"], b["miny"]), (b["maxx"], b["miny"]),
               (b["maxx"], b["maxy"]), (b["minx"], b["maxy"])]
    a = math.radians(rot)
    ca, sa = math.cos(a), math.sin(a)
    xs = [x * ca - y * sa for x, y in corners]
    ys = [x * sa + y * ca for x, y in corners]
    return (min(xs), max(xs), min(ys), max(ys))

# ---------------------------------------------------------------------------
# fixed rotations
# ---------------------------------------------------------------------------
ROT = {r: 0 for r in REFS}     # everything native; see docstring

BOX = {r: rot_box(r, ROT[r]) for r in REFS}

def ext(ref):           return BOX[ref]
def xr(ref, x):  mnx, mxx, _, _ = ext(ref); return x + mnx, x + mxx
def yr(ref, y):  _, _, mny, mxy = ext(ref); return y + mny, y + mxy

def overlaps(r1, p1, r2, p2, gap=GAP):
    a = ext(r1); b = ext(r2)
    al, ar = p1[0]+a[0]-gap/2, p1[0]+a[1]+gap/2
    ab, at = p1[1]+a[2]-gap/2, p1[1]+a[3]+gap/2
    bl, br = p2[0]+b[0]-gap/2, p2[0]+b[1]+gap/2
    bb, bt = p2[1]+b[2]-gap/2, p2[1]+b[3]+gap/2
    return (min(ar, br)-max(al, bl) > 0) and (min(at, bt)-max(ab, bb) > 0)

pos = {}

def fits(ref, x, y, against):
    lx, rx = xr(ref, x); ly, uy = yr(ref, y)
    if lx < EDGE or rx > W-EDGE or ly < EDGE or uy > H-EDGE:
        return False
    for o in against:
        if overlaps(ref, (x, y), o, pos[o]):
            return False
    return True

# ---------------------------------------------------------------------------
# pack small refs into [x0,x1]x[y0,y1] on a fine grid, column-major, biggest
# first, skipping cells that collide with already-placed parts.
# ---------------------------------------------------------------------------
def pack(refs, x0, y0, x1, y1, step=1.6, against=None, strict=True):
    """Place as many of `refs` as fit; return the list actually placed (in the
    same order they were requested filtered to placed). If strict and any are
    left over, raise."""
    against = list(against) if against else []
    placed = []
    order = sorted(refs, key=lambda r: -(BOX[r][1]-BOX[r][0])*(BOX[r][3]-BOX[r][2]))
    gx = x0
    guard = 0
    while order and gx <= x1 + 1e-6:
        guard += 1
        if guard > 1000000:
            raise RuntimeError("pack stuck")
        gy = y0
        while order and gy <= y1 + 1e-6:
            r = order[0]
            mnx, mxx, mny, mxy = ext(r)
            x = gx - (mnx + mxx)/2
            y = gy - (mny + mxy)/2
            if fits(r, x, y, against + placed):
                pos[r] = [x, y]; placed.append(r); order.pop(0)
                gy += (mxy - mny) + step
            else:
                gy += step
        gx += step
    if order and strict:
        raise RuntimeError(f"pack overflow [{x0},{y0},{x1},{y1}] leftover={order}")
    return [r for r in refs if r in placed]

# ===========================================================================
# FLOORPLAN  (origins in mm)
# ===========================================================================
# --- big anchors --------------------------------------------------------
# U3 ESP32 (center). Its 48x41mm antenna-keepout box (x[-24,24], y[-30.74,10.51]
# about the origin) is the dominant obstacle: NOTHING legal may sit within
# x[origin-24,origin+24] AND y[origin-30.74,origin+10.51]. The keepout reaches up
# (-Y). Place the origin fairly HIGH so the keepout box ends (origin+10.51) well
# above the bottom edge, opening a clean horizontal band beneath U3 for the 3V3
# decoupling + straps and, lower still, the SD parts + J2.
pos["U3"] = [54.0, 47.0]                  # box spans x[30,78] y[16.3,57.5]

# U4 camera header: vertical strip on the RIGHT edge. body x[-1.77,1.77]; push
# its right body edge to W-EDGE. body y[-1.78,44.95]; center the 46.7mm strip so
# it brackets U3's right bank (U3 right pads sit ~y39..56 with origin y47).
u4x = (W - EDGE) - BOX["U4"][1]
pos["U4"] = [round(u4x, 3), 24.0]         # strip spans y ~22.2..69.0

# J2 microSD on the BOTTOM edge. body y[-8.82,13.72] -> drop the cage bottom to
# the margin (body fully on-board); the 9-pad SD signal row (local y -7.72) then
# faces UP toward U3, so SD_CLK/CMD/D0..D3 drop straight down.
j2y = (H - EDGE) - BOX["J2"][3]
pos["J2"] = [50.0, round(j2y, 3)]         # origin ~y83.3; pad row ~y75.6

BIG = ["U3", "U4", "J2"]
placed = list(BIG)

# geometry landmarks --------------------------------------------------------
u3l, u3r = xr("U3", pos["U3"][0])         # U3 box x-extent (incl. keepout): [30,78]
u3_box_bot = yr("U3", pos["U3"][1])[1]    # U3 box bottom = origin + 10.51
j2_top = yr("J2", pos["J2"][1])[0]        # top of J2 body
j2_l, j2_r = xr("J2", pos["J2"][0])       # J2 body x-extent
u4x_left = xr("U4", pos["U4"][0])[0]      # left edge of U4 body

# --- POWER COLUMN (far left: J1 -> buck -> LDO), x band ~[3..30] ---------
pos["J1"] = [6.0, 10.0]      # 12V input, top-left
pos["U1"] = [13.5, 26.0]     # MP1584 buck
pos["L1"] = [23.0, 18.0]     # inductor (5V switch node), right of buck
pos["D1"] = [22.5, 30.0]     # Schottky catch diode
pos["U2"] = [11.0, 84.0]     # AMS1117 LDO (5V->3V3), lower-left corner
for r in ["J1", "U1", "L1", "D1", "U2"]:
    placed.append(r)

# power passives: pack the left band (x ~4..28), kept left of U3's box (x>=30).
power_caps = ["C1", "C2", "C3", "C4", "C5", "C6", "C7", "R1", "R2"]
pack(power_caps, 4.5, 5.0, 27.5, 95.0, step=2.0, against=placed)
placed += power_caps

# --- CAMERA SCCB pull-ups R10/R11: at U4's SCL/SDA pins (pads 3,4 ~ y29..32),
#     between the cam bus and the 3V3 rail. Sit them just left of U4's top pads.
cam_pull = ["R10", "R11"]
pack(cam_pull, u4x_left - 6.0, 27.0, u4x_left - 3.0, 36.0, step=3.0,
     against=placed)
placed += cam_pull

# --- ESP support band: 3V3 decoupling + EN/IO0 strap parts + buttons + LED,
#     in the clean horizontal band directly BELOW U3's keepout box. Keep the
#     RIGHT camera corridor (x > u3r, the U3-right-bank -> U4 fan) clear by
#     capping the band at x = u3r - 2. Band spans y[u3_box_bot+0.8 .. j2_top-5].
esp_support = ["C9", "C10", "C20", "C21", "C22", "C23", "C8",
               "R3", "R4", "R5", "LED1", "SW1", "SW2"]
band_top = u3_box_bot + 0.8
band_bot = j2_top - 6.0
pack(esp_support, 30.0, band_top, u3r - 2.0, band_bot, step=1.7,
     against=placed, strict=True)
placed += esp_support

# --- SD pull-ups R20..R24: a row just ABOVE J2's signal pads (between the SD
#     bus and the rail) so SD_* stay short; span a bit wider than J2 if needed.
sd_pull = ["R20", "R21", "R22", "R23", "R24"]
pack(sd_pull, j2_l - 4.0, j2_top - 4.0, j2_r + 4.0, j2_top - 0.5, step=2.0,
     against=placed, strict=True)
placed += sd_pull

# ---------------------------------------------------------------------------
# sanity + emit
# ---------------------------------------------------------------------------
assert set(placed) == set(REFS), f"missing {set(REFS)-set(placed)} extra {set(placed)-set(REFS)}"

out = [{"ref": r, "x": round(pos[r][0], 3), "y": round(pos[r][1], 3),
        "rot": ROT[r]} for r in REFS]
json.dump(out, open("placement.json", "w"), indent=1)

# self-report (should mirror place-check after fp_poly strip)
pair_w = defaultdict(float)
for e in rats:
    a, b = e["a"]["ref"], e["b"]["ref"]
    if a != b:
        pair_w[tuple(sorted((a, b)))] += 1.0
tot = sum(w * math.hypot(pos[b][0]-pos[a][0], pos[b][1]-pos[a][1])
          for (a, b), w in pair_w.items())
ovl = sum(1 for i in range(len(REFS)) for j in range(i+1, len(REFS))
          if overlaps(REFS[i], pos[REFS[i]], REFS[j], pos[REFS[j]], gap=0.0))
off = 0
for r in REFS:
    lx, rx = xr(r, pos[r][0]); ly, uy = yr(r, pos[r][1])
    if lx < EDGE-1e-6 or rx > W-EDGE+1e-6 or ly < EDGE-1e-6 or uy > H-EDGE+1e-6:
        off += 1
print(f"wrote placement.json: {len(out)} parts | weighted-rats={tot:.1f} mm | "
      f"self_overlaps(gap0)={ovl} | self_offboard={off}")
