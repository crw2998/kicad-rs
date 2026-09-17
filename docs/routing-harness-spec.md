# `pcbr` — a PCB routing harness for an LLM agent  (v3.3)

> **v3.3 — fan-out is NOT a CLI feature.** Earlier versions over-scoped the
> fan-out as a `partition`/`merge`/`conflicts` *pipeline* built into `pcbr`.
> Correction: **orchestrating parallel agents is the coding agent's job — it
> already has the Workflow tool** (`partition → parallel(agents) → merge →
> reconcile`). The CLI must NOT re-implement that. The CLI's only fan-out
> responsibilities are (a) **scope** — let one agent route just its slice
> (`freeze` the spine/other nets as fixed obstacles; bound routing to a region)
> — and (b) **merge utilities** — combine the parallel results (`merge` the
> added track-sets by net-NAME since codes renumber; reuse `drc` to find
> inter-cluster conflicts). A `partition` *query* (suggest a clustering of the
> ratsnest) is a fine helper, but the loop that spawns cheap subagents and
> reconciles is a Workflow I author at run time, not a command. Net effect: the
> whole of Track A's *build* shrinks to a handful of small, Fable-independent
> utilities; only *running* a large fan-out (a Workflow of cheap `agent()`
> calls) needs the cheap-model tier.


> **v3.2 — routing wrappers built + verified.** `pcbr route` / `rip` / `undo`
> (+ `--dry-run`, `--waypoints`, `--layer`, snapshots) drive PNS to route real
> connections on a real board (qa `issue16182`): three same-layer routes took it
> 13→12→11→9 unconnected, each confirmed by an *independent* connectivity rebuild
> after write+reload, with working dry-run / rip / undo. Three findings:
> - **Cross-layer routes silently make DEAD COPPER — now GUARDED.** PNS reports
>   "completed" once the head reaches the target XY, but an F.Cu route to a
>   B.Cu-only pad has no via → electrically dead → connectivity (correctly) still
>   shows it unconnected. `route` now REFUSES when a pad lacks the chosen copper
>   layer (fail loud, not silent dead copper). **Implication: via insertion /
>   auto-layer-selection is the single most important next routing feature** —
>   without it the harness can only close same-layer nets, i.e. not most real
>   ≥2-layer boards.
> - **`save_board_to_string` drops the `(net …)` table** (a kicad-pcb serializer
>   limitation): net *codes* renumber on every save, so per-net-code tracking
>   across a save is unreliable; connectivity-by-NAME is unaffected (and is what
>   the metric surface uses). Worth a kicad-pcb fix.
> - **`--width` is cosmetic**: committed track width is the resolver/`sizes`
>   default (~0.155 mm), not the `--width` value (PNS captures width before
>   `sizes()` applies). Minor.
>
> **v3.1 — Phase 0 is DONE and PROVEN** (committed `4b76c2a`; `crates/kicad-pns/
> tests/test_route_commit_roundtrip.rs`). The core loop holds: route pad→pad →
> commit → reload from disk → an *independent* connectivity rebuild confirms the
> pads are connected → DRC clean, plus a shove case. Two things the prove-out
> taught, folded into the relevant sections below:
> - **`commit_routing` needed more than "apply removals."** The router merges the
>   route into the world ROOT on a successful `fix_route`, so
>   `get_updated_items(root)` is empty by design. The fix: **diff the post-route
>   root against the pre-route baseline** for additions, and remove shoved board
>   tracks by uuid for removals. Landed in `pns_board_iface::commit_routing`.
> - **Completion must be measured by CLUSTERS, not the ratsnest's
>   `unconnected_count`.** Pads have `can_change_net=false`, so a pads-only net
>   never gets marked dirty → it is invisible to the ratsnest and
>   `unconnected_count` returns 0 for two genuinely-unconnected pads.
>   `status`/`netcheck` therefore measure connectivity via cluster membership
>   (`connected_items` / `search_clusters`), which is dirty-flag-independent. The
>   parity-locked connectivity crate is left untouched.
>
> **v3 changelog.** Scope expanded back to **hundreds–thousands of nets** via
> *cheap-subagent fan-out* — answering the v2 review's turn-cost objection not by
> shrinking the board but by changing *who does the work*: automation clears the
> bulk, cheap **parallel** subagents route spatially-partitioned clusters, and the
> expensive orchestrator (me) only decomposes / merges / reconciles, so
> expensive-agent cost scales with **clusters + reconcile-rounds, not net count**.
> Adds the "Scaling to large boards" section, the
> `partition`/`freeze`/`merge`/`conflicts`/`keepout` + region-scoped-check
> primitives, and a build phase. The v2 foundations below (Phase-0 prove-out, the
> PNS fixes, `init`-last, netlist-equivalence) are **unchanged and still gate
> everything** — fan-out *multiplies* a working single-route loop; it does not
> replace proving one.
>
> **v2 changelog (after an independent Opus review that I verified against source).**
> The v1 "Reuse (already ported + verified)" list was overstated in two ways that
> change the project's size and risk class, now corrected:
> - **The core routing loop is *unproven*, not "verified."** PNS's "route reached
>   the target pad" is a *net-identity gate*, not geometric attachment
>   (`pns_line_placer.rs:1207-1211`; `split_adjacent_segments` returns `false`
>   for a pad — `:1090-1094`), `commit_routing` is *append-only* and discards
>   shoved-track removals (`pns_board_iface.rs:924`), pad lookup is UUID-only
>   (no ref/pin map), and no test does pad→pad→commit→reload→connectivity. So
>   the whole Stage-2 guarantee must be **proven first** (new Phase 0) and two
>   PNS fixes are prerequisites.
> - **`init` (netlist→board) is the largest new component, not "a focused
>   subsystem."** Footprint `fp-lib-table` resolution, `.kicad_mod`-by-nickname
>   loading, symbol-pin→pad matching, and net-code assignment **do not exist**
>   (`footprint.rs:3-5` "netlist update … not ported"; `library_parity.rs:25-29`).
>   Re-scoped, narrowed to a `.net` input, and **deferred to last** — the routing
>   thesis can be validated on a KiCad-exported board without it.
> Other accepted changes: honest scale envelope + `--suggest`/`autoroute` promoted
> to core; `--dry-run` redefined (no illusory "DRC delta"); net classes / layer
> escalation / fab-rule profiles / netlist-equivalence made first-class;
> per-step verification lightened; subagent contract specified; ratsnest must be
> extended to carry ref/pad/net. Verification table at the end records each.

**Premise.** Not an autorouter. PNS supplies the (mostly-ported) DRC-correct
*executor*; I supply judgment — placement, net order, waypoints, layers, rip-up,
"good / redo." The harness is the CLI that lets me drive PNS and **see and verify**
every step. The executor's pad-to-pad-and-commit path is the one piece that must
be *proven and patched* before any of this is real (Phase 0 below).

## Design principles (from how I actually work)

1. **Observe → decide → act → verify loops.** Every mutating command returns a
   parseable result and is cheap to visualize. No silent state.
2. **Images are my eyes** — for *judgment* (which corridor, is it congested),
   never for *coordinates*. Endpoints and waypoints come from JSON
   (`locate`/`ratsnest`), not from eyeballing a raster.
3. **Predict before commit** — `--dry-run` reports *completed? + length/vias +
   which existing items got shoved*, not a fictitious "DRC delta" (see below).
4. **Cheap undo** — every mutating command snapshots; `undo` reverts one step.
5. **Progressive control** — automate the mechanical; hand-steer only the
   residual. Three granularities: per-connection-with-waypoints, per-net,
   batch-greedy.
6. **State is the board file.** Stateless transforms over a `.kicad_pcb` — no
   daemon, subagent-safe, resumable.
7. **Subagent-parallel by file**, with a defined return contract (below).
8. **Machine + human output** — every query supports `--json`.

## Scope

Targets boards from a handful up to **hundreds–thousands of nets** — by *not*
routing them with a single agent. Three tiers of effort compose, and the
expensive tier (me) is decoupled from net count:

- **Automation** — `autoroute` (greedy) + copper pours clear the easy majority
  with no agent in the loop.
- **Cheap parallel subagents** — the judgment-residual is partitioned into
  spatially-local clusters, each routed by a *cheap-model* subagent in parallel
  (see "Scaling to large boards" below).
- **Expensive orchestrator (me)** — only sets policy (layers / net-classes /
  spine), decomposes, merges, reconciles conflicts, and verifies globally. Cost
  scales with **clusters + reconcile-rounds (tens of turns), not net count.**

The v2 review's objection ("200 connections × ~5 expensive turns each = thousands
of turns") was correct *for a single router*; fan-out removes that assumption.
The two hard dependencies that make or break it: **board locality** (most nets
short and clustered, with only a small global spine — the common case) and a
**competent per-cluster `--suggest`** (so cheap agents mostly accept hints rather
than reason from scratch). When a board lacks locality (every net long, no spine,
globally congested), partitioning degrades and the harness makes *partial
progress* rather than guaranteed closure — that residual is the genuine global
autorouter someone else builds. This harness takes a well-placed, locality-having
board most of the way and lets the orchestrator close the rest.

---

## Foundations — what must be proven or fixed first (the real gate)

### Corrected "ported vs. new" reality

| Capability | Status | Evidence / note |
|---|---|---|
| PNS lays a DRC-correct trace (shove/walkaround/optimize) | **ported** | regression replays pass |
| PNS **routes to a target pad and forms+commits the connection, persisted, connectivity-confirmed** | **PROVEN (Phase 0, `4b76c2a`)** | route→commit→reload→cluster-connected + DRC clean; shove case guards the commit fix; `test_route_commit_roundtrip` |
| World seeded from a board | **ported** | `build_from_board`, `test_board_iface` sync smoke |
| ratsnest + global `unconnected_count` | **ported, but MISSES pads-only nets** | pads `can_change_net=false` never mark the net dirty → invisible to the ratsnest; **measure completion by clusters** (`connected_items`), not `unconnected_count` |
| ratsnest **edges carrying net + ref/pad + coords** | **NEW** | `RnEdge`/`RnNode` carry only pos+cluster (`ratsnest_data.rs:10-27`); pad origin dropped at build |
| connectivity **incremental** update | **absent** (full rebuild per check) | `COVERAGE.md:71-79` — acceptable at scale, but per-step cost is real |
| raster plotter (the basis of `render`) | **ported** | `PngPlotter`, mm→px, per-layer, text |
| render **overlays** (grid, ratsnest, net/connection highlight, courtyards-as-overlay, DRC markers), PCB **crop** | **NEW** | none exist; crop is gerber-only today |
| `init`: fp-lib-table resolve + `.kicad_mod`-by-nickname + pin→pad match + net assign + place | **ALL NEW (largest piece)** | `footprint.rs:3-5`; `library_parity.rs:25-29` |
| net-class-aware clearance in PNS | **absent** | PNS snapshots never set `netclass_names` (`pns_board_iface.rs:495-564`) |
| zone-fill, DRC, gerber/drill plot | **ported + verified** | — |

### Phase 0 — prove the core loop ✅ DONE (`4b76c2a`)
The integration test that settles the whole premise, on a hand-made
2-pad-plus-obstacle board (`test_route_commit_roundtrip.rs`):

```
build_from_board → resolve both pads to ItemIds via the ref/pin→UUID→ItemId map
→ start_routing(padA_anchor) → fix_route(padB_anchor, end_item=padB, finish=true)
→ commit_routing → write board → reload from disk
→ rebuild connectivity: assert unconnected dropped by exactly 1
→ run_all_drc: assert clean
→ repeat with a shove case (route forces an existing track to move)
   and assert the *reloaded* board matches the world (catches the append-only bug)
```

**Result: passes.** The route lands on the target pad; the connection forms and
survives the disk round-trip; the shove case removes the original obstacle
(no stale copy) and stays DRC-clean. The commit fix above + the cluster-based
connectivity measurement (v3.1 note) were the two things this drove out.

### Required PNS fixes (prerequisites, surfaced by Phase 0)
1. **`commit_routing` must apply removals**, not just `added` — `get_updated_items`
   returns `(_removed, added)` and `_removed` is currently discarded, so a shoved
   track persists in its *old* position. Without this, DRC-on-disk ≠ DRC-in-world.
2. **`route` resolves `--from`/`--to` to exact pad anchors** and passes the target
   as `end_item`; never rely on an eyeballed endpoint or the net-identity gate to
   "land" a connection.
3. **PNS clearance should honor net classes** (set `netclass_names` on snapshots)
   — otherwise per-net widths/clearances are advisory and `--dry-run` clearance
   disagrees with post-commit DRC. If not fixed, the spec must loudly mark
   PNS clearance as "board-default class only."

---

## The routing workflow

- **Stage 1 — Placement** (`autoplace`, `place`, `place-check`): generate a few
  candidates; check courtyard overlaps (via the courtyard provider directly —
  *not* `run_all_drc`, which omits it) + ratsnest length + crossings; render with
  ratsnest and read it. *Verify: no overlaps; pick best by score + eye.*
- **Stage 2 — Route** (per candidate): `autoroute` greedy pass to clear easy nets;
  then for each residual connection: render it **highlighted** + obstacles +
  grid (judgment), take exact coordinates from `locate`/`ratsnest` (values),
  optionally `route --suggest` for hint waypoints, `route --dry-run`, commit,
  re-render. `rip` + retry on anything ugly.
  *Per-step verify (cheap): re-render + PNS `completed?`. Checkpoint verify
  (full): `status` (connectivity rebuild) + `drc` — at batch boundaries, not
  every connection, since each is a full-board pass.*
- **Stage 3 — Pours + fill** (`zone`, `fill`): GND/power pours; fill. *Verify:
  DRC + render.*
- **Stage 4 — Fabrication** (`gerbers`, `render-gerber`): **fab-profile** DRC,
  plot gerbers + drill, and verify (see Manufacturability below — raster-match is
  *not* sufficient).
- **Stage 0 — Genesis** (`init`, `outline`): built **last** (it's the largest,
  riskiest piece and isn't needed to validate routing). MVP consumes a KiCad-
  exported, footprint-placed, net-assigned board; the full `init` consumes a flat
  `.net` (reusing `kicad-netlist`) and adds the board-population + library layer.

**Reading a step's result — exit codes, never a pipeline's.** `pcbr` reports
failure through its exit status (e.g. `restore` exits 2 on an unknown or evicted
tag, with a clear message and the board untouched). The idiom
`pcbr … 2>&1 | head -4; echo $?` throws that away: `$?` is **`head`'s** status,
always 0. In a field test this made one agent file "`restore` fails but exits 0"
as its #1 bug — it isn't one — and, worse, its rollback loop read every failed
restore as a success and stacked bad routes onto the board. Drive `pcbr` with
`set -o pipefail`, or redirect to a file and check `$?` directly:

```bash
set -o pipefail                        # a pipeline now fails when pcbr does
pcbr status --board b.kicad_pcb --json > status.json
rc=$?; [ "$rc" -eq 0 ] || { echo "status failed ($rc)"; cat status.json; }
```

Keep stderr out of any stdout you parse as JSON: `2>&1` folds progress lines into
it, which cost a second agent two round trips in the same test.

---

## Multi-placement + subagents

```
            ┌ candidate A (by-block) ─ subagent A ─▶ {board_path, score.json, render.png}
init+nets ─▶├ candidate B (compact)  ─ subagent B ─▶ {board_path, score.json, render.png}  ─▶ I re-render all
            └ candidate C (net-flow)  ─ subagent C ─▶ {board_path, score.json, render.png}     identically, pick best
```

**Subagent contract:** each candidate gets a **cheap routability pass** (not a
full route): `autoroute` + one quick cluster fan-out → a `score`. Compare
candidates on that cheap score + a re-rendered (identical-flags) image; **fully
route only the winner**. Don't pay a full route × N candidates. (Placement fan-out
and routing fan-out *nest*: each candidate's routability pass is itself a small
cluster fan-out — keep it shallow for comparison, deep only for the winner.)

---

## Scaling to large boards — fan-out routing with cheap subagents

Routing a 1000-net board is a divide-and-conquer **pipeline**, not one agent's
grind. It parallelizes despite copper being shared because **most nets are
local** (a decoupling cap to its IC pin, a resistor to an adjacent pad) and
cluster spatially around components; the *global* nets (power, ground, clocks,
wide buses) are few and live on a shared spine (often pours). Freeze the spine,
and local clusters route in near-disjoint regions; the few merge-time collisions
get reconciled.

```
            ┌ cluster 1 ─ cheap subagent ─▶ tracks₁ ┐
decompose ─▶│ cluster 2 ─ cheap subagent ─▶ tracks₂ │─▶ merge ─▶ conflicts? ─┐
(orchestr.) │      …  (parallel, model:haiku)        │   (orch.)              │
   spine    └ cluster K ─ cheap subagent ─▶ tracksₖ ┘                         │
     ▲                                                                        │
     └──────────── reconcile loop (rip conflict-nets, reroute) ◀──────────────┘
```

1. **Decompose** (orchestrator, one pass). Extract the **spine** (power/ground →
   pours where possible; high-fanout/global nets). `partition` the rest by
   spatial locality into K clusters; classify each connection intra-cluster (both
   pads in one cluster) vs inter-cluster (deferred to reconcile/spine). Output a
   work-plan: spine net-set + {cluster → connection-list}.
2. **Spine first** (orchestrator / one agent). Route the spine or fill pours;
   `freeze` it so cluster agents treat it as fixed obstacles.
3. **Fan-out** (parallel, **cheap-model** subagents). Each cluster → one
   `agent(routeBrief, {model:'haiku'})` given a board copy with the frozen spine,
   its connection-list, and a `keepout`/`--region` hint to stay in its tile. The
   agent runs the per-connection loop leaning on `autoroute` + `--suggest` (so a
   cheap model mostly *accepts a hint and verifies*), self-checks with
   **region-scoped** `status`/`drc` (cheap — only its tile), and returns
   `{tracks.json, score, region.png}`.
4. **Merge** (orchestrator). `merge` each cluster's tracks onto the frozen-spine
   base; global `drc` + `netcheck` + `status`; `conflicts` flags overlapping/
   too-close tracks between clusters, attributed to nets.
5. **Reconcile** (orchestrator loop). Rip the (few) conflict nets + the deferred
   inter-cluster nets, reroute against the fuller board (autoroute, or a
   reconciliation subagent). Repeat 4–5 until `unconnected==0` + DRC/fab-clean +
   `netcheck` equivalent.

**Cost model** (≈1000 nets ≈ ~1800 connections, well-placed):

| Tier | Work | Cost |
|---|---|---|
| automation | `autoroute` clears ~60–80% (~1300 conns) | pure compute, no agent |
| cheap fan-out | ~500 residual → ~15–20 clusters × ~25 conns × ~3 cheap turns | ~1300 **cheap** turns, **parallel** → wall-clock ≈ one cluster |
| orchestrator (me) | decompose + spine + ~3–5 merge/reconcile rounds | **tens of expensive turns** |

The expensive cost is **O(clusters + rounds)**, independent of net count — that is
the entire scaling argument.

**This is a `Workflow`:** `partition` → `parallel(clusters.map(c => agent(brief,
{model:'haiku'})))` → `merge` → reconcile-loop. Run as a workflow it's
deterministic, resumable, and concurrency-capped; the routing agents are explicit
cheap-model `agent()` calls, so a thousand-net board's token cost is dominated by
the cheap tier.

**Honest failure modes.** Works on boards with *locality* (local clusters + small
spine). Degrades on *globally-congested* boards (every net long, no spine):
partitioning fragments, merge-conflicts multiply, reconciliation thrashes — the
harness makes progress but may not close, and that's the real autorouter's job.
`--suggest` is now the **floor**: at scale it must be a competent per-cluster grid
maze-router (still a hint, not a board-level autorouter) or cheap agents flail and
burn tokens. `merge` correctness depends on the **commit-removals fix** (a frozen
spine must not be silently moved); `conflicts` + `netcheck` are the guards.

## Automate vs. judgment

| Automated | Cheap-subagent (parallel) | Expensive orchestrator (me) |
|---|---|---|
| footprint resolve, net→pad assign, ratsnest, crossings | route a spatial cluster's residual nets (accept/modify `--suggest` hints, verify region-scoped) | placement strategy; spine/net-class/layer policy |
| `autoroute` greedy; `--suggest` hints; pours | self-check own tile (`status`/`drc --region`) | `partition`/decompose; `merge`; `conflicts`; reconcile loop |
| DRC, rendering, scoring, snapshots, `netcheck` | report `{tracks, score, region.png}` | global verify; **pick best candidate**; rip-up policy |

---

## Manufacturability & correctness (new — these are success criteria, not extras)

- **Net classes.** Carry per-class width/clearance (`NetClass` exists in the
  model and DRC honors it). The CLI assigns classes (`netclass` command /
  `init`), and **PNS must be made net-class-aware** (prerequisite fix #3) or the
  widths are cosmetic.
- **Layer count is a revisable decision.** Default 2; a dense ESP32 board often
  isn't 2-layer-routable. Support N layers (PNS layer mapping is ported) and a
  documented 2→4 escalation when `autoroute`+residual can't close.
- **Fabrication-rule profile.** A `--fab jlcpcb` input (min trace/space/annular/
  drill) feeding both `init`'s default widths and a **fab-DRC** pass. "DRC clean"
  against board defaults ≠ manufacturable.
- **Netlist equivalence (the silent-error guard).** "net *count* == schematic" is
  not enough — a pin→pad mismatch in `init` yields a DRC-clean, connectivity-
  complete, **wrong** board. Add a first-class check: extract net membership from
  the finished board and compare it pad-for-pad to the source netlist (seed:
  the `schematic_parity` DRC provider). This is the single most important
  verification the v1 plan was missing.

---

## CLI specification — `pcbr`  (a standalone binary; `pcbr render` does **not**
collide with `kicad-cli pcb render`, which is 3D)

Every command: `--board <file>` (except `init`); mutating ones snapshot to
`<board>.history/NNNN-<cmd>.kicad_pcb` (note: full-board copy per step — fine at
this scale) and accept `--out`; every query supports `--json`.

### Genesis (built last)
- `pcbr init --net design.net --fp-lib-table T [--layers 2] [--fab jlcpcb] --out B.kicad_pcb`
  → `{components, resolved, unresolved[], nets, pads, net_equiv_ok}`. Consumes a
  flat netlist (reuse `kicad-netlist`); MVP alternative: start from a KiCad board.
- `pcbr outline --board B --rect WxH [--margin m] | --poly "x,y;…"`
- `pcbr netclass --board B --class Power --nets /+12V,/+5V,/+3V3,/GND --width 0.4 --clearance 0.2`

### Placement
- `pcbr autoplace --board B --strategy grid|cluster|net-flow [--seed N] [--out p.json]`
- `pcbr place --board B (--ref R --at X,Y [--rot deg] [--side] [--lock] | --from p.json)`
- `pcbr placements fork --board B --name A --out B.A.kicad_pcb`
- `pcbr place-check --board B [--json]` → `{overlaps[], offboard[], ratsnest_len, crossings}`
  (courtyard overlaps via the dedicated provider, not `run_all_drc`).

### Sight
- `pcbr render --board B --out img.png` — `--layers …` · `--ratsnest` ·
  `--net NAME`(highlight) · `--connection R.1-C.2`(highlight one) · `--courtyards`
  · `--drc-markers` · `--area x0,y0,x1,y1`(crop, **new for PCB**) · `--grid`
  (labelled mm) · `--refs` · `--dpi`. *Judgment only; values come from JSON.*
- `pcbr status --board B [--json]` → `{connections, routed, unconnected,
  track_len, vias, drc_errors, by_net[]}` *(cluster-based connectivity — count
  unconnected by clusters-per-net, NOT the ratsnest `unconnected_count`, which
  misses pads-only nets; full rebuild per call)*.
- `pcbr ratsnest --board B [--net N] [--json]` → `[{net, a:{ref,pad,xy},
  b:{ref,pad,xy}, len, same_layer}]` *(requires the new ratsnest-labelling
  extension + the ref/pad↔UUID↔ItemId map, built once per board)*.
- `pcbr drc --board B [--fab jlcpcb] [--json] [--render markers.png]` →
  `{by_type{}, items:[{type, severity, xy, nets, refs}]}` *(net/ref are parsed
  from the violation description today — minor mapping work)*.
- `pcbr locate --board B (--ref R.1 → exact xy | --at x,y → nearest pad/feature, snapped)`
- `pcbr netcheck --board B --against design.net [--json]` → netlist-equivalence.

### Routing (drives PNS)
- `pcbr route --board B --from R.1 --to C.2` — `--layer` · `--width`(or net-class)
  · `--waypoints "x,y;x,y"`(hints, PNS may adjust) · `--via-at` · `--mode
  shove|walkaround|direct` · `--dry-run` · `--suggest`(cheap grid/visibility
  pathfinder proposes waypoints + renders them; **core**, a hint not a router) ·
  `--out`. Internally resolves `--from/--to` to exact pad anchors, passes the
  target as `end_item`. → `{completed, unconnected_delta, length, vias,
  shoved:[item…]}`. **`--dry-run` reports completed/length/vias/shoved — not a
  DRC delta** (a completing route is clearance-correct by construction; the real
  risk is collateral shove, surfaced as `shoved[]`; a true DRC number costs a
  full `run_all_drc` and is opt-in).
- `pcbr route-net --board B --net /3V3 [--order mst] [--waypoints-file f] [--auto]`
- `pcbr autoroute --board B [--max-len L] [--nets …] [--shove]` **(core)** —
  greedy easy pass → `[{connection, result}]`.
- `pcbr rip --board B (--net | --connection)` · `pcbr undo --board B`

### Scaling / fan-out (what keeps large boards in scope)
- `pcbr partition --board B [--grid NxM | --by-cluster] [--spine-nets …] --out plan.json`
  → `{spine:[nets], clusters:[{id, region, connections:[…]}], inter_cluster:[…]}`.
- `pcbr freeze --board B (--nets … | --region x0,y0,x1,y1)` — mark tracks fixed
  (obstacles, not reroutable) so cluster agents route *around* the spine.
- `pcbr merge --base B --add cluster.tracks.json [--nets …] --out B2` — apply a
  cluster's routed tracks onto the base → `{applied, skipped, new_conflicts}`.
- `pcbr conflicts --board B [--json]` → overlapping / under-clearance tracks
  *between* merged clusters, attributed to `{nets, clusters, xy}`.
- `pcbr keepout --board B --region …` (or `--region` on `route`/`autoroute`) —
  constrain routing to a tile, limiting cross-cluster collisions at the source.
- **Region-scoped checks:** `status`/`drc` accept `--region x0,y0,x1,y1` so a
  cluster subagent verifies only its tile (cheap) — the orchestrator runs the
  full-board passes at merge boundaries. (Also mitigates the no-incremental-
  connectivity cost at scale.)

### Finishing
- `pcbr zone --board B --net GND --layer B.Cu (--area … | --full-board)`
- `pcbr fill --board B` · `pcbr gerbers --board B --out gerbers/ [--drill] [--fab jlcpcb]`
- `pcbr render-gerber --dir gerbers/ --out fab.png` (visual sanity, **not** the
  primary gerber check — see verification).

### Scoring
- `pcbr score --board B [--json]` → `{completion_pct, drc_errors, fab_errors,
  track_len, vias, quality}`.

---

## Verification checkpoints → commands

| After | Commands | Pass criteria |
|---|---|---|
| **Phase 0 (lib)** | integration test | route→commit→reload→`unconnected-1`, DRC clean, shove persists correctly |
| init | `init --json`, **`netcheck`** | 0 unresolved; **net membership pad-for-pad == netlist** (not just counts) |
| placement | `place-check`, `render --ratsnest --courtyards --grid` | 0 overlaps; looks routable |
| each route (cheap) | re-render; PNS `completed?` | completes; matches intent |
| batch boundary (full) | `status`, `drc` | `unconnected` decreasing; DRC delta ≤ 0 |
| each merge (fan-out) | `conflicts`, `drc`, `netcheck`, `status` | 0 inter-cluster conflicts; netlist equivalent; `unconnected` ↓ |
| route done | `status`, `drc --fab`, `netcheck` | `unconnected==0`; DRC+fab clean; netlist still equivalent |
| fill | `drc --fab`, `render --layers …Cu` | no clearance/fab violations |
| gerbers | aperture/numeric check (or diff vs KiCad gerbers) + `render-gerber` glance | gerbers correct, not just "raster looks right" |

Metrics I parse (`status`/`drc`/`score`/`netcheck --json`) **and** images I read
(`render`/`render-gerber`) — both first-class.

---

## Reuse vs. new (corrected)

**Reuse (ported + verified):** PNS trace executor (shove/walkaround/optimizer),
`build_from_board`/world seed, connectivity ratsnest + `unconnected_count`, DRC
engine, zone-filler, gerber/drill plotter, board model+IO, `.kicad_mod` parser,
schematic-side netlist (`kicad-sch-conn`).

**New (the harness), roughly in build order:**
1. **Phase 0 prove-out + PNS fixes** — the commit-removals fix, net-class
   awareness, the route-to-anchor + ref/pin→UUID→ItemId mapping, and the
   integration test. *Gates everything; do first.*
2. **Render-with-overlays + crop** + `status`/`ratsnest`(+labelling extension)/
   `locate`/`drc --json`/`netcheck` — **my eyes + the metric surface.**
3. Placement ops + `place-check` (courtyard provider).
4. Routing wrappers (`route`/`route-net`/`autoroute`/`rip`) + `--dry-run` +
   snapshots/`undo` + **`--suggest`** — proves the *single-route* loop.
5. **Fan-out** — `partition`/`freeze`/`merge`/`conflicts`/`keepout` +
   region-scoped `status`/`drc` + the cheap-subagent `Workflow`. *This is what
   puts hundreds–thousands of nets in scope; build only once (4) works — fan-out
   multiplies a working single-route loop.*
6. `zone`/`fill`/`gerbers`(+fab profile)/`render-gerber` + `score`.
7. **`init`** (netlist→board) — the largest piece, built last.

## Open risks (honest)

- **Pad-landing reliability / layers** — RESOLVED for same-layer (Phase 0 + the
  route phase: landing is reliable, connections persist). The real gap is
  **cross-layer**: PNS reports success once the head reaches the target XY
  regardless of layer, so an F.Cu route to a B.Cu pad makes electrically-dead
  copper. `route` now guards this (refuses); **closing cross-layer nets needs via
  insertion + layer selection — the next routing addition.**
- **2-layer routability** of an ESP32-class board — may force 4 layers; the
  scope claim holds only for boards automation can largely close.
- **`--suggest` quality is load-bearing** — too weak and every connection is a
  hand-route (turn-blowout); at fan-out scale the cheap tier leans on it entirely,
  so it must be a competent per-cluster maze-router or cheap agents flail and burn
  tokens.
- **Fan-out depends on locality** — globally-congested boards (no spine, all nets
  long) fragment the partition; merge-conflicts and reconciliation can thrash and
  fail to close. The harness should *measure* locality early (spine size,
  inter-cluster fraction, crossing count) and report "needs a real autorouter"
  rather than thrash — i.e. fail loud, not slow.
- **Merge soundness** — parallel-route-on-copies + `merge` is order-sensitive and
  only as correct as the commit-removals fix (a frozen spine must not be silently
  moved); global `conflicts` + `netcheck` + `drc` after *every* merge are
  mandatory, not optional.
- **`init` correctness** (pin→pad, multi-unit symbols) is the quietest failure
  mode; `netcheck` is the guard, and the reason `init` is sequenced last behind a
  KiCad-board MVP.

## Sequencing rationale

Phase 0 is first because it's the cheapest test of the riskiest assumption (pure
library wiring, no CLer/`init`). Render+metrics next so I can *see and measure*.
Routing wrappers + `--suggest` before placement-heavy work, so the residual-cost
assumption (the whole scope claim) is validated early. `init` last — it's the
biggest unknown and unnecessary to prove the thesis. Stop after Phase 0 **and**
again after render to confirm (a) connections truly form+persist and (b) the
board renders legibly enough for me to route from, before investing further.
