#!/usr/bin/env python3
"""FORCE-DIRECTED placement generator for the 37-part ESP32 trail-camera PCB.

Overlap legality in this harness is judged on each footprint's COURTYARD bbox
(F.CrtYd), which for the ESP32-WROOM (U3) is a 48 x 41 mm antenna-keepout zone
and for the camera header (U4) is a 3.5 x 46.7 mm strip that extends +Y from the
origin (pin 1). So this generator works in the REAL courtyard boxes (fpbox.json,
extracted from the board), not the symmetric pad-extent w/h in parts.json.

Technique:
  1. Assign every part to a functional block (from netlist roles).
  2. Seed each part at its block anchor. Floorplan is built around U3's giant
     keepout: U3 keepout fills center, camera strip U4 on the LEFT edge, SD card
     J2 on the RIGHT, power (boost+LDO) in the BOTTOM band below the keepout.
  3. Iterative SPRING RELAXATION (~220 iters):
       - attractive force along EVERY ratsnest edge, weighted by #edges/pair,
       - repulsive force between any two parts whose courtyard boxes overlap,
       - clamp every body to the [EDGE, W-EDGE] interior each iteration,
       - big parts U3/U4/J2 movement-DAMPED so they don't fling.
  4. Resolve residual courtyard overlaps by nudging pairs apart (over-separate
     by a small epsilon so nothing sits on the boundary).
  5. Emit placement.json = [{ref,x,y,rot}], x,y = footprint ORIGIN (mm).

Goal: minimize weighted ratsnest length, body on-board, courtyards disjoint.
"""
import json, math, random, os
from collections import defaultdict

random.seed(int(os.environ.get("SEED", "23")))   # 23 = best of the param sweep

W = H = 100.0
EDGE = 3.0                 # body kept >= this from the outline
COURT = 0.5                # extra gap added on top of courtyard boxes

parts = json.load(open("parts.json"))
rats  = json.load(open("ratsnest.json"))
FB    = json.load(open("fpbox.json"))     # real courtyard offsets per ref

P = {p["ref"]: p for p in parts}
REFS = [p["ref"] for p in parts]

# ---- rotations -------------------------------------------------------------
# U4 (1x18 header) is ALREADY a vertical strip at rot=0 (long axis = +Y, the
# body extends downward from pin-1 at the origin). So rot=0 keeps it vertical on
# the LEFT edge. U3 keepout extends -Y (toward the top edge) while all its pads
# face +Y/sides -> rot=0 with U3 near the TOP points the antenna keepout OFF the
# top edge and faces the connection pads into the board interior.
ROT = {r: 0 for r in REFS}

def rot_box(ref, rot):
    """courtyard (minx,maxx,miny,maxy) about the ORIGIN after rotating `rot`
    degrees (CCW). Returns axis-aligned box in board frame."""
    b = FB[ref]
    corners = [(b["minx"], b["miny"]), (b["maxx"], b["miny"]),
               (b["maxx"], b["maxy"]), (b["minx"], b["maxy"])]
    a = math.radians(rot)
    ca, sa = math.cos(a), math.sin(a)
    xs = [x * ca - y * sa for x, y in corners]
    ys = [x * sa + y * ca for x, y in corners]
    return min(xs), max(xs), min(ys), max(ys)

# precompute rotated boxes (rotations are fixed per part)
BOX = {r: rot_box(r, ROT[r]) for r in REFS}

def extents(ref):
    minx, maxx, miny, maxy = BOX[ref]
    return minx, maxx, miny, maxy

# ---- functional blocks + anchors ------------------------------------------
BLOCK = {
    # power input / boost (12V->5V)
    "J1": "boost", "C1": "boost", "C2": "boost", "U1": "boost",
    "D1": "boost", "L1": "boost", "C3": "boost", "C4": "boost",
    "C5": "boost", "R1": "boost", "R2": "boost",
    # LDO (5V->3V3) + 3V3 bypass
    "U2": "ldo", "C6": "ldo", "C7": "ldo", "C9": "ldo", "C10": "ldo",
    "C20": "ldo", "C21": "ldo", "C22": "ldo", "C23": "ldo",
    # ESP32 core + control
    "U3": "esp", "R3": "esp", "R4": "esp", "R5": "esp", "C8": "esp",
    "SW1": "esp", "SW2": "esp", "LED1": "esp", "R10": "esp", "R11": "esp",
    # camera header strip (left edge)
    "U4": "cam",
    # microSD (right)
    "J2": "sd", "R20": "sd", "R21": "sd", "R22": "sd", "R23": "sd", "R24": "sd",
}
# U3 keepout (48 wide x 41 tall) sits in the UPPER-center with rot=0 origin near
# y~35: keepout y[~4,~45] points off the top edge, pads face down/sides into the
# interior. Camera strip U4 on the LEFT edge (its pads meet U3's left CAM bank).
# SD card J2 just BELOW U3 (meets U3's bottom SD pads). Power (boost) lower-left,
# LDO + 3V3 bypass lower-right.
def envf(k, d):
    try: return float(os.environ.get(k, d))
    except: return d

# U3 origin is pulled LEFT (toward the camera strip U4) so the heavy CAM bus
# (U3<->U4, ~16 nets) is short. U3 keepout still points up off the top edge.
# J2 sits just RIGHT-below U3 by its bottom SD pads. Power lower band.
U3X = envf("U3X", 34.0)          # 34 = best of the param sweep
ANCHOR = {
    "cam":   (6.5,  U3X - 12),   # left edge strip, vertically near U3
    "esp":   (U3X,  34.0),       # U3 origin, pulled left toward U4
    "sd":    (U3X + 18, 72.0),   # SD just below-right of U3
    "ldo":   (84.0, 74.0),       # LDO + 3V3 bypass lower-right
    "boost": (22.0, 84.0),       # boost/power lower-left
}

BIG = {"U3", "U4", "J2"}
DAMP = {r: (envf("DAMP_BIG", 0.16) if r in BIG else 1.0) for r in REFS}

# parts we hold fixed in X (or fully) so springs can't drag them off their edge
def is_pinned(r):
    return r == "U4"          # U4 stays on the left edge as a vertical strip

# ---- seed ------------------------------------------------------------------
pos = {}
for r in REFS:
    ax, ay = ANCHOR[BLOCK[r]]
    pos[r] = [ax + random.uniform(-4, 4), ay + random.uniform(-4, 4)]
# deliberate big-part seeds
pos["U4"] = [6.5, U3X - 16]   # left edge; strip runs downward from here
pos["U3"] = [U3X, 34.0]       # upper-left-center, keepout up
pos["J2"] = [U3X + 18, 72.0]  # below-right of U3 (SD pads)

# ---- edge weights ----------------------------------------------------------
pair_w = defaultdict(float)
for e in rats:
    a, b = e["a"]["ref"], e["b"]["ref"]
    if a != b:
        pair_w[tuple(sorted((a, b)))] += 1.0
PAIRS = list(pair_w.items())

def clamp(r):
    x, y = pos[r]
    mnx, mxx, mny, mxy = extents(r)
    # body corner = origin + extent; keep within [EDGE, W-EDGE]
    xlo = EDGE - mnx
    xhi = (W - EDGE) - mxx
    ylo = EDGE - mny
    yhi = (H - EDGE) - mxy
    if xlo > xhi: xlo = xhi = (xlo + xhi) / 2
    if ylo > yhi: ylo = yhi = (ylo + yhi) / 2
    pos[r] = [min(max(x, xlo), xhi), min(max(y, ylo), yhi)]

def overlap_mtv(a, b, eps=0.0):
    """min translation to separate a from b if courtyards (+COURT+eps) overlap;
    pushes a away from b. None if disjoint."""
    ax, ay = pos[a]; bx, by = pos[b]
    aminx, amaxx, aminy, amaxy = extents(a)
    bminx, bmaxx, bminy, bmaxy = extents(b)
    g = COURT + eps
    # world boxes
    al, ar = ax + aminx - g/2, ax + amaxx + g/2
    ab, at = ay + aminy - g/2, ay + amaxy + g/2
    bl, br = bx + bminx - g/2, bx + bmaxx + g/2
    bb, bt = by + bminy - g/2, by + bmaxy + g/2
    ox = min(ar, br) - max(al, bl)     # x overlap
    oy = min(at, bt) - max(ab, bb)     # y overlap
    if ox <= 0 or oy <= 0:
        return None
    # centers (for push direction)
    acx, acy = (al + ar) / 2, (ab + at) / 2
    bcx, bcy = (bl + br) / 2, (bb + bt) / 2
    if ox < oy:
        return (math.copysign(ox, (acx - bcx) or 1.0), 0.0)
    else:
        return (0.0, math.copysign(oy, (acy - bcy) or 1.0))

# ---- spring relaxation -----------------------------------------------------
ITERS = int(envf("ITERS", 260))
K_ATTRACT = envf("K_ATTRACT", 0.012)   # 0.012 = best of the param sweep
K_REPEL   = envf("K_REPEL", 0.55)
ANCHOR_K  = envf("ANCHOR_K", 0.0022)

for it in range(ITERS):
    cool = 1.0 - 0.55 * (it / ITERS)
    force = {r: [0.0, 0.0] for r in REFS}

    for (a, b), w in PAIRS:
        ax, ay = pos[a]; bx, by = pos[b]
        dx = bx - ax; dy = by - ay
        f = K_ATTRACT * w
        force[a][0] += f * dx; force[a][1] += f * dy
        force[b][0] -= f * dx; force[b][1] -= f * dy

    for i in range(len(REFS)):
        for j in range(i + 1, len(REFS)):
            a, b = REFS[i], REFS[j]
            mtv = overlap_mtv(a, b)
            if mtv is None:
                continue
            fx, fy = mtv
            force[a][0] += K_REPEL * fx; force[a][1] += K_REPEL * fy
            force[b][0] -= K_REPEL * fx; force[b][1] -= K_REPEL * fy

    for r in REFS:
        ax, ay = ANCHOR[BLOCK[r]]
        force[r][0] += ANCHOR_K * (ax - pos[r][0])
        force[r][1] += ANCHOR_K * (ay - pos[r][1])

    for r in REFS:
        d = DAMP[r] * cool
        pos[r][0] += force[r][0] * d
        pos[r][1] += force[r][1] * d
        clamp(r)
    # re-pin U4's X to the left edge every iteration (let springs set its Y only)
    u4minx = extents("U4")[0]
    pos["U4"][0] = EDGE - u4minx + 0.5
    clamp("U4")

# ---- resolve residual courtyard overlaps -----------------------------------
SEP_EPS = 0.06
order = sorted(REFS, key=lambda r: -(BOX[r][1]-BOX[r][0])*(BOX[r][3]-BOX[r][2]))

def push_share(a, b):
    sa = (BOX[a][1]-BOX[a][0])*(BOX[a][3]-BOX[a][2])
    sb = (BOX[b][1]-BOX[b][0])*(BOX[b][3]-BOX[b][2])
    pa, pb = is_pinned(a), is_pinned(b)
    if pa and not pb: return 0.0, 1.0
    if pb and not pa: return 1.0, 0.0
    return sb / (sa + sb), sa / (sa + sb)

def resolve(eps, sweeps, gain=1.0):
    for _ in range(sweeps):
        moved = False
        for i in range(len(order)):
            for j in range(i + 1, len(order)):
                a, b = order[i], order[j]
                mtv = overlap_mtv(a, b, eps)
                if mtv is None:
                    continue
                fx, fy = mtv
                wa, wb = push_share(a, b)
                pos[a][0] += fx * wa * gain; pos[a][1] += fy * wa * gain
                pos[b][0] -= fx * wb * gain; pos[b][1] -= fy * wb * gain
                clamp(a); clamp(b)
                moved = True
        if not moved:
            return True
    return False

resolve(SEP_EPS, 800)
tries = 0
def any_overlap():
    for i in range(len(REFS)):
        for j in range(i + 1, len(REFS)):
            if overlap_mtv(REFS[i], REFS[j]) is not None:
                return True
    return False
while any_overlap() and tries < 60:
    tries += 1
    for i in range(len(REFS)):
        for j in range(i + 1, len(REFS)):
            a, b = REFS[i], REFS[j]
            if overlap_mtv(a, b) is None:
                continue
            sa = (BOX[a][1]-BOX[a][0])*(BOX[a][3]-BOX[a][2])
            sb = (BOX[b][1]-BOX[b][0])*(BOX[b][3]-BOX[b][2])
            mv = a if (not is_pinned(a) and (is_pinned(b) or sa <= sb)) else b
            if not is_pinned(mv):
                pos[mv][0] += random.uniform(-1.2, 1.2)
            pos[mv][1] += random.uniform(-1.2, 1.2)   # U4 may slide in Y only
            clamp(mv)
    resolve(SEP_EPS + 0.03 * tries, 500, gain=1.1)
    # keep U4 on the left edge after every jitter/resolve pass
    pos["U4"][0] = EDGE - extents("U4")[0] + 0.5
    clamp("U4")

# ---- emit ------------------------------------------------------------------
out = [{"ref": r, "x": round(pos[r][0], 3), "y": round(pos[r][1], 3),
        "rot": ROT[r]} for r in REFS]
json.dump(out, open("placement.json", "w"), indent=1)

tot = sum(w * math.hypot(pos[b][0]-pos[a][0], pos[b][1]-pos[a][1])
          for (a, b), w in PAIRS)
ovl = sum(1 for i in range(len(REFS)) for j in range(i + 1, len(REFS))
          if overlap_mtv(REFS[i], REFS[j]) is not None)
print(f"wrote placement.json: {len(out)} parts, weighted-rats={tot:.1f} mm, "
      f"residual_overlaps={ovl}, resolve_tries={tries}")
