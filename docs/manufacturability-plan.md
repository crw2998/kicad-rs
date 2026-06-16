# Track B — Manufacturability plan

> Companion to `routing-harness-spec.md`. Covers the three manufacturability
> items the spec names as **success criteria, not extras** but that no built
> track delivered: **(B1) fabrication-rule profiles**, **(B2) net classes**,
> **(B3) N-layer support + 2→4 escalation**. These are the gap between "routes a
> board, DRC-clean against board defaults" and "emits a *fab-ready* board."
>
> The plan is grounded in a source recon pass (2026-06-15). The recurring finding:
> the board model, the DRC engine, and the PNS layer/clearance machinery are
> **already largely built and N-aware** — the residual is a handful of *binding*
> and *wiring* points (and one genuine engine bug). Effort is much smaller than
> the spec's "open risks" framing implied.

---

## B1 — Fabrication-rule profiles (`--fab`)  ·  effort: S  ·  risk: low

**Goal.** A `--fab jlcpcb` profile that enforces a fab's min trace width, min
clearance/spacing, min annular ring, and min drill — both as a DRC gate and as
the defaults a board is built with. "DRC clean against board defaults ≠
manufacturable" (spec).

**KiCad reality (verified against `/root/workspace/kicad`).** KiCad has **no
fab-profile / manufacturer-preset / DRC-preset type** — no such class exists, and
core ships no JLCPCB/PCBWay/OSHPark presets. KiCad's design-rule story is exactly
two things: **(1)** the constraint values on `BOARD_DESIGN_SETTINGS` — the four fab
minimums are plain `int` members (`board_design_settings.h:708-719`:
`m_MinClearance`, `m_TrackMinWidth`, `m_ViasMinAnnularWidth`, `m_ViasMinSize`,
`m_MinThroughDrill`, `m_HoleToHoleMin`), which the port already mirrors
field-for-field; and **(2)** optional custom rules in a `.kicad_dru` file
(`DRC_RULES_PARSER`). So a "fab profile" is **not** a thing to add to the port — it
is an *application-level preset* of KiCad's real settings (the role Board Setup
plays in the GUI). It therefore lives in **pcbr**, but it must only **set the
ported `BoardDesignSettings` values** — never introduce a parallel constraint
system.

**Current state (verified).**
- All four fab DRC providers **already exist**: `track_width`, `copper_clearance`,
  `annular_width`, `hole_size` (each a registered provider in `kicad-drc`).
- `BoardDesignSettings` (`crates/kicad-pcb/src/board_design_settings.rs:250-267`)
  already carries every numeric constraint in IU: `track_min_width` (0.2 mm),
  `vias_min_annular_width` (0.1 mm, *derived*), `min_through_drill` (0.3 mm),
  `vias_min_size` (0.5 mm), `min_clearance` (0 mm).
- `DrcEngine::load_implicit_rules()` (`crates/kicad-drc/src/engine.rs:178-259`)
  synthesizes DRC rules from those settings — **except** it reads `min_clearance`
  and never turns it into a clearance rule. *(The one real engine bug.)*
- pcbr's `run_drc` (`tools/pcbr/src/metrics.rs:240`) calls
  `run_all_drc(board, None, None, opts)` — board defaults only, no override hook.
- `fab.rs` is pure plotting; `init.rs` builds on `Board::default()`. `--fab`
  appears **nowhere** (0 refs).

**Gap.** No profile definitions; no injection into the DRC run; `min_clearance`
not enforced; `init` not profile-seeded.

**Work.**
1. **`FabProfile` (pcbr-local preset, not a port type)** — new
   `tools/pcbr/src/fab_profiles.rs`: a struct
   `{track_min_width, clearance_min, annular_min, hole_min, via_min}` (IU) + named
   presets `jlcpcb()`, `standard()`. It is purely a **named bundle of values for
   the ported `BoardDesignSettings`** — pcbr playing Board Setup; the port stays
   the single source of constraint truth. Starting JLCPCB values (1 oz, confirm
   against the fab's current spec — illustrative): trace/space 0.127 mm, drill
   0.2 mm, annular 0.13 mm. ~100 LOC.
2. **Engine fix** — synthesize a `Clearance` implicit rule from
   `bds.min_clearance` in `load_implicit_rules` (`engine.rs` ~:184, mirroring the
   track-width rule). ~5 LOC + a test. **Shared win: B2's net-class clearance path
   benefits too.**
3. **Thread `--fab`** — `run_drc(board, fab: Option<&str>)` clones the board,
   overwrites the five `design_settings` fields from the profile, runs DRC on the
   clone. Wire `--fab` onto `drc` (and `status`/`score`, which roll up DRC).
   main.rs dispatch + USAGE.
4. **`init --fab jlcpcb`** — set the profile's mins on `design_settings` at
   creation and seed default track width / via size from it, so boards start
   fab-legal.
5. *(Optional)* **`gerbers --fab`** — run the fab-DRC gate before plotting; refuse
   or loudly warn on violations.
6. *(Optional, KiCad-native)* **`--rules FILE.kicad_dru`** — pcbr's `run_drc`
   currently passes `dru_text: None`, but the port already has the `.kicad_dru`
   parser. Exposing a custom-rules file is the *most* KiCad-faithful escape hatch
   for conditional/advanced fab rules a flat profile can't express, at near-zero
   cost. The flat `--fab` preset stays the common path.

**Tests.** A 0.1 mm trace passes default DRC but **fails** `--fab jlcpcb`; a
0.18 mm drill fails `--fab`; the new `min_clearance` rule actually fires. Reuse the
existing DRC/conflicts fixtures.

---

## B2 — Net classes (per-net width + clearance, binding in DRC *and* PNS)  ·  effort: M–L  ·  risk: medium

**Goal.** Per-net-class width/clearance that actually **binds**: DRC enforces the
class clearance, and the router both *honors* the class clearance (shoves to keep
it) and *lays* the class width. Kills the spec's "`--width` is cosmetic" finding
for classed nets.

**Current state (verified).**
- **DRC already honors net classes.** The engine synthesizes per-class rules
  (`engine.rs:264-388`); the board adapter resolves classes and populates
  `DrcItem.netclass_names` in the prepared snapshot
  (`board_adapter.rs:1300-1313`); the resolver matches on those names. **But** it
  reads classes from a **project JSON** (`.kicad_pro` / kicad-settings
  `NetSettings`) passed to `run_all_drc` — and pcbr passes `None`.
- Net classes are **project-scoped**. The board (`.kicad_pcb`) writer **drops**
  legacy netclasses (`pcb_io_kicad_sexpr.rs:283-379`), so the board file can't
  carry them round-trip.
- **PNS gap (the core fix).** `drc_for_track/via/pad/zone`
  (`pns_board_iface.rs:502-570`) build DrcItems with **empty** `netclass_names`;
  `build_from_board` (`:894-906`) builds the records under a stub resolver and then
  reuses them — so the router's clearance resolver never sees class info and falls
  back to default clearance.
- **Width gap.** The router's committed width comes from `SizesSettings` / the
  resolver, **not** the net's class — so even with clearance bound, per-class
  *width* won't apply unless we set it on `SizesSettings`.
- No `netclass` CLI command.

**KiCad reality (verified) — this is a port type, and the "decision" is settled by
following KiCad.** Net classes ARE a first-class KiCad concept: `NET_SETTINGS`
lives under `project/` (`common/project/net_settings.cpp`,
`include/project/net_settings.h`), is serialized into the **`.kicad_pro` project
file**, and `BOARD_DESIGN_SETTINGS` owns it by
`std::shared_ptr<NET_SETTINGS> m_NetSettings` (`board_design_settings.h:765`) —
i.e. the board's design settings *reference* the project's net settings. KiCad's
PNS is netclass-aware too (`pns_router.h`/`pns_meander.h` both use `NETCLASS`). So
per "build it into the port": the net-class **types, storage, and serialization
belong in the port** — and they already largely do (`kicad-settings::NetSettings`
is the port of `project/net_settings`; `kicad-drc` consumes it). pcbr must **drive
the ported `NetSettings`**, not hold any net-class format of its own. The PNS and
width fixes below are **restoring the port's parity with KiCad's netclass-aware
router**, not new behavior. The legacy board-file `(net_class …)` block is KiCad's
*deprecated* path — explicitly not used.

**Work.**
1. **`pcbr netclass`** — create/edit a class (name, width, clearance, via
   size/drill) and assign nets (name list or pattern) in the board's sibling
   `.kicad_pro` via kicad-settings `NetSettings`. Report classes + membership.
   *(Verify kicad-settings can **write** `NetSettings`, not just read — if not,
   serialize the JSON directly via serde. Small risk, flagged.)*
2. **Thread the project JSON into DRC** — `run_drc` / `netcheck` / `status` /
   `score` locate the sibling `.kicad_pro` and pass it to
   `run_all_drc(board, Some(project_json), …)`. This alone makes **DRC** honor
   classes (engine path already works).
3. **PNS binding (core)** — populate `netclass_names` on the PNS DrcItems. Cleanest
   approach: in `build_from_board`, after the real `PreparedDrc` exists, **backfill
   each `BoardItemRecord`'s `drc.netclass_names` from the prepared snapshot by
   UUID**. Pure attribution — adds no geometry — so it must keep the parity-locked
   replays green.
4. **Width binding** — when routing a net, resolve its class `track_width` and set
   it on `SizesSettings` (`route.rs`); `autoroute`/`route-net` default their width
   from the class.
5. **Tests.** A Power class (0.4 mm / 0.3 mm clearance): DRC enforces the wider
   clearance (a track that passes default fails Power); PNS routes Power nets at
   0.4 mm and shoves to honor 0.3 mm; a default-class control on the same board is
   unchanged. Verify via the route-commit-roundtrip harness + a pcbr-level test;
   **re-run the kicad-pns suite (136) to confirm the backfill kept replays green.**

**Why M–L.** DRC is mostly wiring; the real work is the PNS `netclass_names`
backfill (narrow but in the parity-locked crate) + the width threading.

---

## B3 — N-layer support + 2→4 escalation  ·  effort: M  ·  risk: medium

**Goal.** Build and route 4-layer boards (inner layers + blind/buried vias), and
escalate an existing 2-layer board to 4 when `autoroute` + residual can't close —
the spec's documented 2→4 valve.

**Current state (verified).**
- **The model is fully N-layer ready.** `layer_ids.rs` defines F.Cu, In1..In30,
  B.Cu; `Lset`/`copper_layer_range` iterate any N; `set_copper_layer_count(4)`
  (`board_design_settings.rs:551-556`) flips the enabled mask and **leaves existing
  copper untouched — escalation is inherently safe**.
- **PNS is N-layer ready.** `pns_layer_from_board_layer` /
  `board_layer_from_pns_layer` (`pns_board_iface.rs:108-133`) generalize to any
  count; `ViaType::Buried/Blind` + `LayerRange` model arbitrary spans.
- **The gap is entirely in `tools/pcbr/src/route.rs` (four hardcoded pinch points)
  + `init`:**
  1. `PlacerIface`'s layer map is an **identity map** (`route.rs:50-54`) — correct
     for 2 layers *by accident*. A time-bomb for N>2.
  2. `pns_layer_for()` (`route.rs:176-184`) accepts only F.Cu/B.Cu.
  3. `pad_outer_layer()` (`route.rs:589-602`) checks only F.Cu/B.Cu.
  4. `make_via()` through-via hardcodes F↔B (`pns_router.rs:304-318`) and
     `finalize_added_vias()` stamps drill.start/end = F/B (`route.rs:368-388`).
- `init` hardwires 2 layers via `Board::default()`.

**Work.**
1. **`init --layers N`** (default 2) — call `set_copper_layer_count(N)` + emit the
   stackup (`board_stackup` is ported). Small.
2. **`pcbr relayer --board B --layers N`** — escalate an existing board: set the
   count, recompute the enabled mask; tracks/zones reference layers by id, so
   existing copper is unchanged. Refuse a *decrease* if inner copper exists. Small.
3. **Fix `PlacerIface`** (`route.rs:50-54`) — replace the identity map with the
   real `pns_layer_from_board_layer(l, copper_layer_count)`.
   **Correctness-critical: must reproduce 2-layer behavior exactly** (regression
   guard) while enabling N.
4. **Generalize `pns_layer_for()` + `pad_outer_layer()`** to accept/search all
   enabled copper layers (In1.Cu, …).
5. **Generalize via span** — thread the routed from/to layer pair into via
   creation; `finalize_added_vias()` stamps the *actual* span (Through for
   outer↔outer; Buried/Blind for spans touching inner). The through-via outer pair
   in `make_via` is already correct.
6. **Escalation policy (runbook, not code)** — when autoroute + residual can't
   close on 2 layers, the orchestrator calls `relayer 4` and re-runs. Optionally an
   `autoroute --max-layers` hint that **measures and reports** "needs more layers"
   (fail loud, per the spec's locality stance) rather than thrashing.

**Tests.** Build a 4-layer board; route a net on In1.Cu; place a buried via
In1↔In2; confirm DRC-clean and the via serializes with correct drill.start/end. A
**2-layer regression** (existing route tests stay green after the `PlacerIface`
fix). Escalate a routed 2-layer board to 4 and confirm existing copper unchanged +
`netcheck` still equivalent.

**Why M.** No engine changes — all contained in `route.rs`/`init`. The
`PlacerIface` fix touches the live routing path (regression-sensitive); the
via-span generalization is the fiddly part.

---

## Sequencing & cross-cutting

**Order (by leverage + dependency):**
1. **B1 fab profiles** — cheapest, highest "manufacturable" leverage, and it lands
   the shared `min_clearance` engine fix that **B2 reuses**.
2. **B2 net classes** — builds on the rules-injection pattern; the heavy lift is
   the PNS binding + width threading.
3. **B3 N-layer** — independent; do it once 2-layer routing is exercised enough to
   want the escalation valve.

**Cross-cutting.**
- The `min_clearance` implicit-rule fix lands in B1, benefits B2.
- B2 and B3 each make a **narrow** touch near the parity-locked `kicad-pns` crate
  (B2: a records backfill; B3: none in-crate — the mapping is already general).
  Both must **re-run the 136-test replay suite and confirm it stays green.**
- Working mode unchanged: **subagents build each chunk; I verify** (build / tests /
  CLI runs / render images), then commit + push per milestone.

## Resolved: follow KiCad (no open decision)

The earlier "where do net classes live" fork is **settled by following the real
KiCad implementation**: net classes are `NET_SETTINGS`, owned by the project and
serialized to **`.kicad_pro`**, referenced from `BOARD_DESIGN_SETTINGS` by
`shared_ptr` (verified in source, above). So:
- **Net classes → the port, project-scoped.** Use/extend the existing
  `kicad-settings::NetSettings` (the port of `project/net_settings`) and surface it
  through `BoardDesignSettings` the way KiCad does. pcbr only *drives* it.
- **Fab profiles → pcbr, as a values-preset.** KiCad has no such type; pcbr sets
  the ported `BoardDesignSettings` mins (and may load a KiCad-native `.kicad_dru`).
- **Not** the legacy board-file `(net_class …)` block (KiCad-deprecated) and **not**
  any pcbr-private net-class format.
