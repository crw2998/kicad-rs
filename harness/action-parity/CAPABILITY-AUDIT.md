# Agent capability-gap audit — board editing via CLI

Scope: can an LLM agent accomplish **any** board-editing task through the CLIs
(`pcbr` = routing/fab, `pcbui act` = UI-parity mutations, `pcbui create` =
item creation, `kicad-cli-rs` = exports)? The measure is *capability* parity
("can the agent do X"), not action-name parity. Interactive/gesture drawing and
modal dialogs are out of scope — every capability is a parameterized command.

Legend: **exists-via** `cmd` · **added** (this wave) · **missing** · **awkward**.

## Summary

| | count |
|---|---|
| Capabilities that already existed | 23 |
| Capabilities **added** this wave | 9 |
| Still missing (ranked below) | 6 |
| Awkward (works, rough edges) | 3 |

Item creation was the dominant gap before this wave: `pcbr` could build a board
from a netlist (`init`) and drop vias/zones, and `pcbui act` could transform or
delete existing items, but **nothing could add a text, a graphic shape, a
dimension, or a single footprint to an existing board** — all dialog-bound in the
GUI and therefore unreachable by the RunAction oracle. That set is now covered by
`pcbui create`.

---

## By workflow

### 1. Item creation

| capability | status | command |
|---|---|---|
| text (board) | **added** | `pcbui create B text --at x,y --content STR [--layer L] [--size mm] [--thickness mm] [--angle deg] [--knockout]` |
| line | **added** | `pcbui create B line --start x,y --end x,y [--layer L] [--width mm]` |
| rectangle | **added** | `pcbui create B rect --start x,y --end x,y [--layer L] [--width mm] [--fill]` |
| circle | **added** | `pcbui create B circle --center x,y (--end x,y | --radius mm) [--layer L] [--width mm] [--fill]` |
| arc | **added** | `pcbui create B arc --start x,y --mid x,y --end x,y [--layer L] [--width mm]` |
| polygon | **added** | `pcbui create B poly --pts "x,y;x,y;…" [--layer L] [--width mm] [--fill]` |
| aligned dimension | **added** | `pcbui create B dimension --start x,y --end x,y [--layer L] [--units mm\|in\|mils]` |
| via (stitch/standalone) | exists-via | `pcbr via --at X,Y --net N [--via-size][--via-drill]` |
| copper zone / pour | exists-via | `pcbr zone --net N --layer L (--full-board\|--area …)` then `pcbr fill` |
| Edge.Cuts outline | exists-via | drawn by `pcbr init`; individual edge segments now also via `create line --layer Edge.Cuts` |
| textbox | missing | (rank M — see gaps) |
| keepout / rule area (zone) | missing | (rank M) |
| orthogonal/radial/leader/center dimension | missing | (rank L; aligned covers the common case) |
| table / barcode / reference image | missing | (rank L; niche) |

### 2. Footprint lifecycle

| capability | status | command |
|---|---|---|
| add NEW footprint from a `.pretty` lib to an existing board | **added** | `pcbui create B footprint --lib .../LIB.pretty/NAME.kicad_mod --at x,y [--ref R] [--value V] [--rot deg] [--side top\|bottom]` |
| add footprints while building a board from a netlist | exists-via | `pcbr init --net … --fp-dir …` |
| move / place footprint | exists-via | `pcbr place --ref R --at X,Y [--rot][--side][--lock]` |
| rotate / flip / mirror footprint | exists-via | `pcbui act B pcbnew.InteractiveEdit.rotateCcw\|flip\|mirror… --items KIID` |
| refdes / value edit | exists-via | `pcbui create B footprint --ref/--value` on add; for an existing fp the field is a PCB text edit (see set-text; a dedicated field-edit is rank M) |
| remove footprint | exists-via | `pcbui act B common.Interactive.delete --items KIID` |
| lock / unlock | exists-via | `pcbui act B pcbnew.EditorControl.lock\|unlock\|toggleLock` |
| swap / update footprint from library | missing | (rank M) |

### 3. Item property edits

| capability | status | command |
|---|---|---|
| track width / via size (batch) | exists-via | `pcbr edit-vias …`; `pcbui act … changeTrackWidth` |
| set text content (board text / textbox) | **added** | `pcbui create B set-text --item KIID --content STR` |
| pad zone-connection override | exists-via | `pcbr set-zone-connect --ref FP.pad --mode …` |
| locked flag | exists-via | `pcbui act … lock/unlock/toggleLock` |
| track layer change | awkward | via `pcbr rip` + re-`route --layer` (no direct "move this track to layer" verb; rank M) |
| text size / thickness / italic / angle (existing item) | awkward | settable on creation; for an existing text only content is editable today (rank M — generalize set-text to full text props) |
| shape geometry / width edit (existing item) | missing | (rank L; delete + re-create) |

### 4. Group / array / board-level

| capability | status | command |
|---|---|---|
| group items | **added** | `pcbui create B group --items K,K,… [--name N]` |
| ungroup | **added** | `pcbui create B ungroup --item GROUP_KIID` |
| array (grid/circular duplicate) | missing | (rank L; `createArray` is dialog-bound, no-op-verified) |
| edge cuts / outline | exists-via | `create line --layer Edge.Cuts`, or `pcbr init` |
| copper layer count / stackup | exists-via | `pcbr relayer --layers N` |
| net classes (width/clearance/via, assignment) | exists-via | `pcbr netclass --class N …` |
| title block / page settings | missing | (rank L) |

### 5. Net assignment for new copper

| capability | status | command |
|---|---|---|
| net on a new via / track | exists-via | `pcbr via --net`, `pcbr route` assign nets on lay |
| net on a graphic that joins copper | missing | (rank L; `create` shapes default to no-net — copper-graphic net assignment is niche) |

### 6. Exports / fab (kicad-cli-rs + pcbr)

Gerbers/drill (`pcbr gerbers`), STEP/PDF/SVG/DXF and netlist/BOM via
`kicad-cli-rs` — already comprehensive; not re-audited here.

---

## Ranked remaining gaps (by agent-workflow impact)

1. **M — textbox creation.** Common for callouts/notes; the model
   (`PcbTextbox`) and writer already exist, so this is a near-clone of
   `create text` (bounded rectangle + margins). *Not filled this wave to keep
   scope on the highest-frequency primitives; low risk to add next.*
2. **M — keepout / rule-area zone.** Agents place keepouts around connectors;
   `pcbr zone` only pours copper. Needs the zone rule-area flags + `create`
   plumbing. *Deferred: zone geometry + keepout flags are a larger surface.*
3. **M — generalize `set-text` to full text properties** (size/thickness/
   italic/angle/layer) and to footprint fields, and a **track-layer move** verb.
   *Deferred: incremental over the shipped `set-text`.*
4. **M — swap / update-footprint-from-library.** Refresh a placed footprint's
   pads/silk from its library version. *Deferred: needs library-diff logic.*
5. **L — orthogonal / radial / leader / center dimensions; array ops; table /
   barcode / reference image; title block / page settings.** Niche for an
   autorouting/fab agent; aligned dimension covers the measurement case.
6. **L — copper-graphic net assignment** (a shape joining a net). Rare.

Note: **remove-item(s)-by-KIID is NOT a gap** — `pcbui act B
common.Interactive.delete --items K1,K2,…` already removes any board item by
KIID (verified, 4 oracle cases), so `create` adds no remove verb.

---

## What was implemented (this wave)

New crate module **`kicad-pcb-tools::create`** (undo-capable, built on the same
`BoardCommit` as the `act` ops) + the **`pcbui create`** subcommand
(`tools/pcbui/src/create.rs`, one-line marked hooks in `main.rs`):

- `add_text` — DRAWING_TOOL::PlaceText port: layer-class text size/thickness/
  italic/keep-upright from board design settings, `InferBold`, back-layer mirror,
  H-left/V-bottom, position at cursor.
- `add_shape` — line / rect / circle / arc (`SetArcGeometry`) / poly; stroke
  width from `GetLineThickness(layer)`; optional solid fill.
- `add_dim_aligned` — PCB_DIM_ALIGNED with a faithful `updateGeometry`/
  `updateText` port (measured value, crossbar, OUTSIDE text offset, aligned
  angle, composed `"<value> <units>"` string).
- `add_footprint` — places an already-parsed library `Footprint` (I/O in the CLI
  layer, so the crate stays wasm-clean) at a point, optional rotation + bottom
  side, via the same rigid movers `EDIT_TOOL` uses.
- `set_text_content` — Modify of a board text/textbox.
- `group` / `ungroup` — over `board.groups` (outside the per-item Pick machinery)
  with a new additive whole-board-snapshot undo step in `undo.rs`.

Out-of-crate edits (all additive): `kicad-pcb-tools/Cargo.toml` (+`kicad-font`),
`undo.rs` (+`UndoStep::board_snapshot` / `record_board_snapshot`), `commit.rs`
(one-line: `UndoStep::items(...)`), `lib.rs` (+`pub mod create`);
`tools/pcbui/Cargo.toml` (+`kicad-eda`), `main.rs` (2 marked hook lines). The
layer-class / text-size / line-thickness accessors are ported inside
`create.rs` (no kicad-pcb accessor changes needed for creation).

**kicad-pcb writer (coordinator-mandated fix):** mutating `pcbui` saves
previously wrote the master format version (20260603), which real KiCad 9.0.2
refused to load. `pcb_io_kicad_sexpr.rs` now version-gates the master-only
serialization on the existing `target_version` mechanism (numbered net table +
contextual numbered net refs below 20251028; KiCad-9 bare tenting / no
IPC-4761 covering/plugging/capping/filling below 20250228; no jumper-pad
tokens below 20250324; bare `(island)` below 20250801; no net chains below
20260512; `board_stackup.rs` gates `spec_frequency`/`dielectric_model` below
20260511), and a new `save_board_to_string_preserving_version` applies the
policy target = `max(parsed version, 20241229)`. Both `pcbui act` and `pcbui
create` save through it (and save IN PLACE by default; `--out` redirects).
Regression tests: `crates/kicad-pcb/tests/save_preserving_version.rs` +
`tools/pcbui/src/create.rs::tests`.

---

## Oracle results

Runner: `harness/action-parity/create-oracle.py` (regenerate:
`python3 create-oracle.py --json create-oracle-results.json`). Because these
flows are dialog-bound (no RunAction ground truth), each capability is verified
by the sanctioned Phase-2/-3 alternatives:

- **(a) accept + preserve + round-trip** — `pcbui create`'s WRITTEN OUTPUT is
  loaded **directly** by **pcbnew 9.0.2** (`LoadBoard`; a None return fails the
  case — no downgrade step). Mutating `pcbui` saves are version-preserving
  (`save_board_to_string_preserving_version`): the output stays at the input's
  parsed format version, raised to 20241229 when older — exactly KiCad 9.0.2's
  own upgrade-on-save model — with the writer's version gates emitting the
  KiCad-9 forms (numbered net table + `(net N)`/`(net N "NAME")`/`(net N)
  (net_name …)` references, bare tenting, bare `(island)`, no post-9 tokens).
  The created item is confirmed present with the expected geometry, then
  `SaveBoard` + reload proves KiCad round-trips it.
- **(b) twin-diff vs the KiCad model** — our default-derived fields are compared
  against the same board's `BOARD_DESIGN_SETTINGS` getters (`GetTextSize` /
  `GetTextThickness` / `GetLineThickness` per layer) — exactly what DRAWING_TOOL
  applies. For the dimension the check is stronger: pcbnew re-runs `Update()` on
  load, so a matching serialized text proves our `updateText` port is faithful.
- **(c) render spot-check** — `pcbui render` draws the created silk/copper
  geometry without error.

| kind | accept | twin-diff | evidence |
|---|---|---|---|
| text | PASS | PASS | size (1.0 mm) == `GetTextSize(F.SilkS)`, thickness (0.1 mm) == `GetTextThickness` |
| line | PASS | PASS | width 0.1 mm == `GetLineThickness(F.SilkS)` |
| rect (fill) | PASS | PASS | width 0.2 mm == `GetLineThickness(F.Cu)`, `IsFilled()` |
| circle | PASS | PASS | width 0.05 mm == `GetLineThickness(Edge.Cuts)` |
| arc | PASS | PASS | `SetArcGeometry` round-trips |
| poly (fill) | PASS | PASS | width 0.2 mm, `IsFilled()` |
| dimension | PASS | PASS | pcbnew `Update()` recompute == our serialized `"25.0000 mm"` |
| footprint | PASS | n/a | ref C99, 2 pads, placed at 40,40 mm; bottom-side flip verified separately |

**accept: 8/8 · twin-diff: 7/7.** Undo/redo round-trips verified in Rust unit
tests (`crates/kicad-pcb-tools/tests/tools.rs::create_ops`, 5 tests) and
end-to-end via `pcbui create … --undo-out` (created item removed on undo; group
snapshot-undo confirmed; pcbnew accepts a grouped board).
