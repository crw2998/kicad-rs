# kicad-pcb-tools — COVERAGE

Port of pcbnew's editing tool layer over the `kicad-pcb` data model, built on
the `kicad-tool` framework core (M4 wave 2, gui-plan.md §5). C++ paths are
relative to `/root/workspace/kicad` (master `02d3e8e6`; the runtime oracle is
KiCad **9.0.2** — every op below is byte-verified, modulo UUID normalization,
against real-pcbnew recordings in `harness/action-parity/oracle-refs/`).

## C++ → Rust module map

| C++ source | Rust module | Status |
|---|---|---|
| `pcbnew/board_commit.{h,cpp}` (`BOARD_COMMIT`) | `commit.rs` | `BoardCommit` implements `kicad_tool::CommitHost`: staged Add/Remove/Modify applied at `Push` with per-item pre/post images; undo-level recording; `PushFlags` (SKIP_UNDO / APPEND_UNDO / SKIP_CONNECTIVITY / ZONE_FILL_OP); connectivity rebuild via `kicad-connectivity` where pcbnew rebuilds; teardrop maintenance (see below); `Revert`. View updates are structurally N/A headless (the render path re-reads the board). |
| `pcbnew/board_commit.cpp:254-292` + `pcbnew/teardrop/teardrop.cpp:186-227` (`TEARDROP_MANAGER::RemoveTeardrops`) | `commit.rs::remove_stale_teardrops` | Stale teardrop-area zones (attached to a staged pad/via/track) removed within the same commit. Galvanic attachment proxied by net-equality + bbox overlap against the **pre-image** geometry (C++ queries the pre-rebuild `CONNECTIVITY_DATA`). `UpdateTeardrops` re-creation not ported: on the pristine config the oracle removes without re-adding (cpt-rotate-ccw / cpt-flip recordings). |
| `common/picked_items_list` + `pcbnew/undo_redo.cpp` | `undo.rs` | `EditorState` with undo/redo stacks of `UndoStep` (= `PICKED_ITEMS_LIST`): per-item `Pick{status, before, after, index}`; Deleted picks re-insert at the original container index. |
| `pcbnew/tools/edit_tool.cpp` `Rotate`/`Flip`/`Mirror`/`Swap`/`Remove`/`ChangeTrackWidth` | `ops.rs` | See per-op notes below. |
| `pcbnew/tools/align_distribute_tool.cpp` + `libs/kimath/src/geometry/distribute.cpp` | `ops.rs::{align,distribute}` | All 10 actions. Text-excluded footprint bboxes (`getBoundingBox`), target = front of the comparator-sorted list, `GetDeltasForDistributeByPoints`/`ByGaps` ported verbatim (incl. the KiROUND accumulated-gap form). |
| `pcbnew/tools/zone_filler_tool.cpp` `ZoneUnfillAll` | `ops.rs::zone_unfill_all` | `ZONE::UnFill()` on every zone (clear stored fills / islands / fill flags), one commit, `ZONE_FILL_OP`. Fill-side ops route through `kicad-zone-filler` when implemented (zoneFillAll is dialog-bound in the GUI oracle — see ACTIONS-PARITY). |
| `pcbnew/tools/board_editor_control.cpp` `lock`/`unlock`/`toggleLock`, `ZoneMerge` + `mergeZones` | `ops.rs::{set_lock,zone_merge}` | toggleLock resolves OFF when any selected item is locked. zone_merge: same-net/same-rule-area/same-layer-set filter, outline `BooleanAdd` + `Simplify`, highest priority adopted, non-first zones removed. |
| `pcbnew/footprint.cpp` `FOOTPRINT::Rotate/Flip`, `pad.cpp` `PAD::Flip`, `pcb_text.cpp` `PCB_TEXT::Flip/KeepUpright`, `common/eda_shape.cpp` `flip` | `geom.rs` | Absolute-coordinate child transforms (the writer converts to fp-relative on save). Rotate (9.0.2 structure): `SetPosition` to the rotated anchor, then `SetOrientation` (fields/texts via `PCB_TEXT::Rotate`, pads via `PAD::Rotate`, zones, drawings via `EDA_SHAPE::rotate` incl. the non-cardinal rectangle → polygon conversion), then `KeepUpright` (with the justify-sign flip). `set_footprint_orientation` / `set_footprint_position` are the standalone `FOOTPRINT::SetOrientation` / `SetPosition` ports. Flip: mirror-Y about the pivot + layer flip + orientation negation (+180° rotate for LEFT_RIGHT); arcs swap start/end to preserve winding (`EDA_SHAPE::flip` ARC branch). |
| `pcbnew/tools/pcb_selection_tool.cpp` (`RequestSelection` seam) | `selection.rs` | KIID-based selection (what the IPC oracle uses): by-kiid, by-footprint-ref, by-type with locked filtering. Click-picking / `GENERAL_COLLECTOR` / `GuessSelectionCandidates` are **M5 gesture scope** (stub by design). |
| `pcbnew/tools/pcb_grid_helper.cpp` `BestSnapAnchor` | `ops.rs::best_snap_anchor` | Reduced to grid rounding on the pristine-config 0.5 mm default grid (no magnetic item anchors). Exercised by every multi-item rotate/mirror/flip oracle case. |
| `pcbnew/tools/drawing_tool.cpp` `PlaceText` / `drawShape` / `drawArc` / dimension defaults + `pcbnew/footprint.cpp` place | `create.rs` | Item-creation ops (the CLI form of the dialog-bound DRAWING_TOOL flows), driven by `pcbui create`, undo-capable via `BoardCommit` Add. `add_text` (layer-class text size/thickness/italic/keep-upright from BDS, `InferBold`, back-layer mirror, H-left/V-bottom); `add_shape` line/rect/circle/arc(`SetArcGeometry`)/poly (width = `GetLineThickness(layer)`, optional fill); `add_dim_aligned` (`PCB_DIM_ALIGNED::updateGeometry`/`updateText` port at m_height=0: measured value, crossbar, OUTSIDE offset, aligned angle, composed `"<value> <units>"`); `add_footprint` (rigid `geom::move/flip/rotate` of a caller-parsed library `Footprint`, fresh KIID); `set_text_content` (Modify of a board text/textbox). BDS layer-class accessors (`GetLayerClass`/`GetLineThickness`/`GetTextSize`/…) are ported here so the kicad-pcb crate stays untouched. No file I/O (wasm-clean) — the caller reads the `.kicad_mod`. Verified by `harness/action-parity/create-oracle.py` (pcbnew 9.0.2 accept+preserve + BDS-getter twin-diff): accept 8/8, twin 7/7. |
| `pcbnew/pcb_group.cpp` `PCB_GROUP` + `common.Interactive.group`/`.ungroup` | `create.rs::{group,ungroup}` | Groups live in `board.groups` (outside the per-item `Pick` ItemKind machinery), so these mutate the board directly and record an additive whole-board-snapshot undo step (`undo.rs::record_board_snapshot` + `UndoStep::board_snapshot`). Member items' `group` back-pointer is set/cleared to match. pcbnew accepts the round-tripped grouped board. |
| `pcbnew/tools/pcb_actions.cpp` declarations | `actions.rs` | Action names verbatim (including the C++ `mirrorHoriontally` misspelling); registered on a real `kicad_tool::ToolManager`. |
| `TOOL_MANAGER` registration / dispatch | `registry.rs`, `session.rs` | One `OpTool` per C++ tool (InteractiveEdit, common.Interactive, EditorControl, AlignAndDistribute, ZoneFiller), transitions per action event; `EditorSession::run_action` = `TOOL_MANAGER::RunAction(name, now=true)`. |

## Oracle-verified behavioral findings (recorded evidence)

1. **RunAction drops the rotate multiplier**: via IPC, `rotateCcw` and
   `rotateCw` both apply **−90°** (`GetEventRotationAngle` with the parameter
   lost; recordings ie-rotate-ccw-C1 and ie-rotate-cw-C1 are byte-identical).
   Reproduced for the RunAction path; the hotkey/interactive path (M5) will
   carry ±1.
2. **Flip direction**: the 9.0.2 pristine config flips **LEFT_RIGHT**
   (`FOOTPRINT::Flip` = mirror-Y + rotate 180°; oracle: C1 0°→180°, orient
   `-orient+180` normalized to (−180,180]).
3. **Multi-item pivot is grid-snapped**: `updateModificationPoint` →
   `BestSnapAnchor(selection.GetCenter())` on the 0.5 mm grid; single-item
   pivot = `GetPosition()` unsnapped.
4. **Undo KIID semantics**: real pcbnew's undo swaps in a cloned footprint
   whose child items get fresh KIIDs; we restore the exact pre-image. Both
   compare equal under the oracle's positional UUID canonicalization
   (`normalize.py`), and our form is byte-faithful.
5. **`SELECTION` iteration order is heap-pointer-sorted**
   (`selection.cpp Add` `std::lower_bound` on `EDA_ITEM*`) — formally
   unspecified. For `zoneMerge` the recording shows the last-in-file zone as
   `firstZone`; we use reverse container order as the deterministic stand-in
   (evidence: tc-zone-merge; N=1, revisit with more recordings).
6. **Clipper2 ring starts**: 9.0.2 `Simplify()` emits rings starting at the
   max-y (tie: max-x) vertex; our i_overlay-backed simplify yields the same
   cycle from a different start → `canonicalize_ring_starts` rotates to match.
7. **changeTrackWidth** uses `GetCurrentTrackWidth()` = the project Default
   netclass width when no width-list entry is selected — requires the
   `.kicad_pro` (pcbui `--project`).

## Deliberate deviations / reductions (documented)

- **Zone auto-refill on commit**: not run for edit ops — real pcbnew does not
  refill on rotate/flip/move/delete under the pristine config (oracle
  evidence: all recordings keep stored fills byte-identical); the
  `ZONE_FILL_OP` flag + `kicad-zone-filler` seam is where it plugs in.
- **`deleteFull` connection expansion** (expand track selection to the full
  galvanic connection) not ported — differs from `delete` only for connected
  track runs; the recorded deleteFull cases (single items) verify equal.
- (**`KeepUpright` justify-sign flip**: now ported; formerly omitted — no-op for centre-justified
  text, which is every oracle case and the KiCad default).
- **`PAD::Flip` chamfer-corner bit swaps + per-layer offset/trapezoid
  mirroring** reduced to the position/orientation/layer-set flip — exotic
  padstacks with per-corner chamfers are not exercised by the recordings
  (custom_pads_test passes byte-identically).
- **Click-pick selection / collectors**: M5 (see seq-rotate-flip-C2 in
  M4-KEYSTONE.md — the one recording that depends on an implicit cursor pick).
- **View-update hooks**: no live view headless; `pcbui render` re-reads the
  saved board (the display stack is oracle-verified separately, M1–M3).

## Verification

- **Primary: the action-parity oracle.** `harness/action-parity/verify-rust.py`
  replays every recorded case through `pcbui act` (real ToolManager dispatch)
  and byte-compares (UUID-normalized, both sides through our serializer)
  against the real-pcbnew ground truth: after-state AND undo round-trip.
  Results: `harness/action-parity/M4-KEYSTONE.md`.
- **Unit tests** (`tests/tools.rs`, 12): commit staging + undo/redo stack
  semantics, item snapshot/replace/remove-reinsert order, selection helpers,
  per-op no-op/mutation contracts.
- `cargo test -p kicad-pcb-tools -j1`, `cargo clippy --all-targets -D
  warnings`, `cargo check --target wasm32-unknown-unknown` (in
  `scripts/check-wasm.sh`) — all green.
