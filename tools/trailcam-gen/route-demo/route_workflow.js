export const meta = {
  name: 'trailcam-route',
  description: 'Place (3 program-authored strategies) + route the ESP32 trail-camera PCB, in parallel tracks',
  phases: [
    { title: 'Place', detail: 'Opus authors a placement program per strategy' },
    { title: 'Route', detail: 'Sonnet bulk pass + Opus hard pass, with placement-revision loop' },
  ],
}

// ---- shared context passed in via args -------------------------------------
const PCBR = args.pcbr           // absolute path to the pcbr binary
const BASE = args.base           // dir holding base.kicad_pcb/.kicad_pro/parts.json/ratsnest.json/trailcam.net
const ROOT = args.root           // scratch root; each track gets ROOT/<strategy>/
const MAX_REV = 2

const STRATEGIES = [
  {
    name: 'blocks',
    philosophy: `FUNCTIONAL-BLOCK CLUSTERING. Partition the 37 parts into subsystem blocks by net names + refdes, and pack each block into its own region of the 100x100 board:
  - POWER block (top-left ~0..45 x 0..45): J1 (12V in), U1 (MP1584 buck, SOT-23-6), L1 (inductor), D1 (Schottky D_SMA), U2 (AMS1117 LDO, SOT-223), the bulk/decoupling caps C1/C2/C3 on +12V/SW_5V/+5V, FB divider Rs, LED_PWR + its resistor.
  - ESP32 block (center ~30..70 x 30..75): U3 (ESP32-WROOM-32, 19x18.7) with its decoupling caps + EN/IO0 strap R/C + the two buttons (SW1/SW2) close to U3.
  - CAMERA block (right edge ~78..96 x 10..90): U4 (the 1.7x44.9 long header — place VERTICAL on the right edge) + the SCCB pull-ups (CAM_SCL/SDA Rs) near it.
  - SD block (bottom ~30..70 x 78..96): J2 (microSD 14.7x16.7) + the SD pull-up Rs + its caps.
  Within a block, pack parts on a fine grid by their w/h. Big parts anchor first.`,
  },
  {
    name: 'force',
    philosophy: `FORCE-DIRECTED. Seed each part at its block centroid (same blocks as above), then run an iterative spring relaxation: attractive force along every ratsnest edge (pull connected parts together, weight by #edges between the pair), repulsive force between any two parts whose bounding boxes (w/h + 0.5mm) overlap. Clamp to the 4..96mm interior each iteration; run ~200 iterations; then resolve residual overlaps by nudging apart. Goal: minimize total ratsnest length. Keep the big parts (U3/U4/J2) movement-damped so they don't fling.`,
  },
  {
    name: 'dataflow',
    philosophy: `SIGNAL-FLOW LINEAR. Lay the board out as the signal travels, left to right: 12V input (J1) far left -> buck U1 + inductor + caps -> LDO U2 (the power column, left ~0..30). ESP32 U3 in the center. Then the two high-pin buses leave U3 in straight shots: put the CAMERA header U4 vertical on the RIGHT edge so CAM_D0..D7/PCLK/VSYNC/HREF run straight right; put microSD J2 on the BOTTOM edge so SD_CLK/CMD/D0..D3 run straight down. Orient/rotate U3, U4, J2 so their bus pins face the bus direction. Pull-ups sit between their bus and the rail.`,
  },
]

// ---- structured return contracts -------------------------------------------
const PLACE_RESULT = {
  type: 'object',
  required: ['strategy', 'dir', 'board', 'ok', 'overlaps', 'offboard'],
  properties: {
    strategy: { type: 'string' },
    dir: { type: 'string' },
    board: { type: 'string', description: 'absolute path to the placed board' },
    ok: { type: 'boolean' },
    overlaps: { type: 'integer' },
    offboard: { type: 'integer' },
    ratsnest_len_mm: { type: 'number' },
    notes: { type: 'string' },
  },
}
const ROUTE_RESULT = {
  type: 'object',
  required: ['status', 'routed', 'total', 'drc_errors'],
  properties: {
    status: { type: 'string', enum: ['routed', 'partial', 'placement_blocked'] },
    routed: { type: 'integer' },
    total: { type: 'integer' },
    completion_pct: { type: 'number' },
    drc_errors: { type: 'integer' },
    conflicts: { type: 'integer' },
    vias: { type: 'integer' },
    track_len_mm: { type: 'number' },
    netcheck_ok: { type: 'boolean' },
    render: { type: 'string' },
    blocker: { type: 'string', description: 'when placement_blocked: the specific nets/parts and what placement change would help' },
    notes: { type: 'string' },
  },
}

// ---- brief builders --------------------------------------------------------
const SETUP = (dir) => `Working dir: ${dir} (mkdir -p it, cd there). pcbr binary: ${PCBR}.
Board outline is 0,0..100,100 mm (4 copper layers: F.Cu, In1.Cu, In2.Cu, B.Cu). Inputs live in ${BASE}:
  base.kicad_pcb / base.kicad_pro  (the init'd board + Power net class)
  parts.json   = [{ref, fp, w_mm, h_mm}]  (37 parts, bounding boxes)
  ratsnest.json= [{net,name,a:{ref,pad,x,y},b:{ref,pad,x,y},len_mm}]  (98 connections, ref->ref)
  trailcam.net (netlist, for netcheck)
DISK IS TIGHT: after each mutating pcbr run, the board snapshots to <board>.history — periodically \`rm -rf *.history\`. Reuse one render filename. Do NOT touch git.`

const placeBrief = (s, dir) => `${SETUP(dir)}

You are INITIALIZING THE PLACEMENT of a 37-part ESP32 trail-camera PCB using the "${s.name}" strategy, by AUTHORING A PROGRAM that outputs the placement (the same technique the schematic itself was authored with — a generator program, not hand-tweaked coordinates).

STRATEGY "${s.name}": ${s.philosophy}

Steps:
1. cp ${BASE}/base.kicad_pcb board.kicad_pcb ; cp ${BASE}/base.kicad_pro board.kicad_pro ; cp ${BASE}/parts.json ${BASE}/ratsnest.json ${BASE}/trailcam.net .
2. Author place.py (Python; read parts.json + ratsnest.json) that computes {ref,x,y,rot} for ALL 37 parts and writes placement.json = [{"ref":..,"x":..,"y":..,"rot":..}] (x,y = mm of the footprint ORIGIN, rot in degrees). Keep every part BODY inside the outline (use w_mm/h_mm; ~3mm edge margin). Avoid overlaps (bbox + 0.5mm courtyard). The camera header U4 is a 45mm-long strip — place it vertical on an edge. Big parts first: U3, U4, J2.
3. Apply: ${PCBR} place --board board.kicad_pcb --from placement.json
4. Self-check: ${PCBR} place-check --board board.kicad_pcb --json  -> overlaps and offboard MUST be 0. Then ${PCBR} render --board board.kicad_pcb --ratsnest --refs --out place.png and READ the image: is the ratsnest sane for this strategy (short, few crossings, buses tidy)?
5. If overlaps>0 / offboard>0 / the ratsnest is a mess, FIX place.py (not the coordinates by hand) and repeat 3-4.
6. Return PLACE_RESULT with board = the ABSOLUTE path ${dir}/board.kicad_pcb.

Placement ONLY — do not route.`

const easyBrief = (dir) => `${SETUP(dir)}

You are the EASY/BULK routing pass on the placed board ${dir}/board.kicad_pcb (Power net class in board.kicad_pro). Clear the easy majority and hand a CLEAN partial board to the hard agent. cd ${dir}.

Playbook:
1. GND plane (absorbs the highest-fanout net): ${PCBR} zone --board board.kicad_pcb --net GND --layer B.Cu --full-board ; ${PCBR} fill --board board.kicad_pcb . Then ${PCBR} status --board board.kicad_pcb --json and confirm GND's unconnected dropped (GND pads now tie through the plane).
2. Greedy: ${PCBR} autoroute --board board.kicad_pcb --json .
3. TRUTH CHECK (autoroute's "completed" is NOT connectivity): ${PCBR} status --json (cluster routed/unconnected) and ${PCBR} drc --json. If drc_errors>0, those are shorts/clearance from greedy overlap — ${PCBR} rip --net NAME the offenders and LEAVE them unrouted for the hard agent. Never hand over DRC shorts.
4. Route any remaining trivially-short nets individually: ${PCBR} route-net --board board.kicad_pcb --net NAME .
5. ${PCBR} render --board board.kicad_pcb --ratsnest --out easy.png and READ it.
Return {routed,total,unconnected,drc_errors,conflicts,notes} from status/drc (a plain text JSON line is fine). Leave the board partially routed and DRC-clean.`

const hardBrief = (dir) => `${SETUP(dir)}

You are the HARD routing agent on ${dir}/board.kicad_pcb (4-layer; B.Cu is a GND plane; easy pass already ran autoroute + cleaned shorts). cd ${dir}. Route the residual hard nets to MAXIMUM completion, DRC-clean, netlist-equivalent.

The hard residual: the camera 8-bit DVP bus (CAM_D0..D7, CAM_PCLK, CAM_VSYNC, CAM_HREF), the microSD bus (SD_CLK, SD_CMD, SD_D0..D3), the SCCB lines (CAM_SCL/SDA), and any ESP32 fanout the greedy pass missed.

Tools & technique:
- Truth = ${PCBR} status --json (cluster connectivity), ${PCBR} drc --json, ${PCBR} conflicts --json, ${PCBR} netcheck --board board.kicad_pcb --net trailcam.net.
- Exact pad endpoints: ${PCBR} ratsnest --board board.kicad_pcb --net NAME --json (or read ratsnest.json).
- Route a connection: ${PCBR} route --board board.kicad_pcb --from REF.pad --to REF.pad --suggest [--layer In1.Cu|F.Cu] [--via-at x,y]. --suggest proposes corridor waypoints. Route each bus on a dedicated signal layer (e.g. In1.Cu) to keep its lines parallel/short; vias drop to pads.
- ${PCBR} rip --net NAME then retry on anything ugly. ${PCBR} freeze --board board.kicad_pcb --nets "A,B" to lock good copper while routing around it.
- Re-fill after laying copper: ${PCBR} fill. Verify continuously with status + drc.
- Finish: ${PCBR} fill ; ${PCBR} drc --json ; ${PCBR} netcheck ; ${PCBR} status --json.

JUDGEMENT: if (and only if) the placement makes routing genuinely infeasible after honest effort — a bus has no corridor, parts block a required channel, congestion is unresolvable — STOP and return status:"placement_blocked" with a SPECIFIC blocker (which nets/parts, what is physically wrong, and what placement change would unblock it). Otherwise route as far as you can and return "routed" (unconnected==0) or "partial".

Render final.png (${PCBR} render --board board.kicad_pcb --ratsnest --out final.png) and READ it before returning. Return ROUTE_RESULT with render=${dir}/final.png.`

const reviseBrief = (s, dir, blocker) => `${SETUP(dir)}

The hard-routing agent reported the "${s.name}" placement is UNROUTABLE:
"""${blocker}"""
Revise ONLY this track's placement to fix THAT specific problem, keeping the "${s.name}" strategy's spirit. cd ${dir}.

1. Edit place.py to address the blocker (open a corridor for the blocked bus, move the colliding parts, reorient U4/J2/U3, spread congestion).
2. Reset to a fresh board (drops all prior copper) and re-apply:
   cp ${BASE}/base.kicad_pcb board.kicad_pcb ; cp ${BASE}/base.kicad_pro board.kicad_pro
   python3 place.py ; ${PCBR} place --board board.kicad_pcb --from placement.json
3. ${PCBR} place-check --json (overlaps/offboard == 0) ; ${PCBR} render --ratsnest --refs --out place.png and READ it.
Return PLACE_RESULT (board = ${dir}/board.kicad_pcb, notes = what you changed).`

// ---- the pipeline: each strategy places, then routes (with revision loop) ---
log(`Trail-camera routing: ${STRATEGIES.length} strategies, parallel tracks. base=${BASE}`)

const results = await pipeline(
  STRATEGIES,
  // STAGE 1 — author + apply placement (Opus)
  (s) => {
    const dir = `${ROOT}/${s.name}`
    return agent(placeBrief(s, dir), {
      model: 'opus', phase: 'Place', label: `place:${s.name}`, schema: PLACE_RESULT,
    })
  },
  // STAGE 2 — route with sonnet-easy + opus-hard, revise placement on block
  async (place, s) => {
    if (!place || !place.ok) {
      return { strategy: s.name, status: 'partial', routed: 0, total: 98, drc_errors: -1, notes: `placement failed: ${place ? place.notes : 'agent died'}` }
    }
    const dir = `${ROOT}/${s.name}`
    let board = place.board
    for (let rev = 0; rev <= MAX_REV; rev++) {
      const tag = rev === 0 ? '' : `:r${rev}`
      // cheap bulk pass (Sonnet)
      await agent(easyBrief(dir), { model: 'sonnet', phase: 'Route', label: `easy:${s.name}${tag}` })
      // hard residual + routability judgement (Opus)
      const hard = await agent(hardBrief(dir), { model: 'opus', phase: 'Route', label: `hard:${s.name}${tag}`, schema: ROUTE_RESULT })
      if (!hard) return { strategy: s.name, status: 'partial', routed: 0, total: 98, drc_errors: -1, notes: 'hard agent died' }
      if (hard.status !== 'placement_blocked') return { strategy: s.name, revisions: rev, ...hard }
      if (rev === MAX_REV) return { strategy: s.name, status: 'wall', revisions: rev, ...hard }
      // revise just this track's placement, then re-route from a fresh board
      log(`[${s.name}] placement_blocked (rev ${rev}): ${hard.blocker || hard.notes}`)
      const revised = await agent(reviseBrief(s, dir, hard.blocker || hard.notes || 'unspecified'), {
        model: 'opus', phase: 'Place', label: `revise:${s.name}:r${rev + 1}`, schema: PLACE_RESULT,
      })
      if (!revised || !revised.ok) return { strategy: s.name, status: 'wall', revisions: rev, notes: 'placement revision failed' }
      board = revised.board
    }
    return { strategy: s.name, status: 'wall', notes: 'exhausted revisions' }
  },
)

log('All tracks finished.')
return { base: BASE, tracks: results }
