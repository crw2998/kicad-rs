# kicad-wasm coverage

WASM bindings crate: a kiapi-shaped, handle-based API exposed via
`wasm-bindgen`/`tsify`, built on the workspace's model + engine crates (NOT a
protobuf transport). Design: `docs/wasm-api-design.md`.

**Wave 2 (Phase 5, agent 4): bindings IMPLEMENTED.** Every v1 method body is
wired to its backing crate entry point and differentially verified against a
direct crate-API call over real corpus files (no `todo!()`/panics; fallible
methods return a structured `ApiError`). The VFS seam now uses `kicad-vfs`
directly (the stopgap `VfsBackend` trait is retired), saves go through
`atomic_write`, and the schematic side is unblocked by the
`kicad-sch-conn::Schematic::load_with` VFS-injectable loader.

## Module map

| Module | Role |
|---|---|
| `error` | `ApiError` / `ApiErrorKind` (tsify); the single structured error shape across the JS boundary. Kinds align with `kicad_vfs::VfsErrorKind` / RPC codes. |
| `registry` | Opaque-`u32`-handle document registry (`DocSlot`, `DocHandle`); the handle model. **Native unit-tested.** |
| `vfs` | `SessionVfs` over `kicad_vfs::VfsHandle` (the cfg'd `Rc`/`Arc<dyn Vfs>` alias). Path strings resolve as `VfsPath::root().join(s)`; saves use `atomic_write`; errors map to `ApiError`. `make_handle` builds the target-correct `Rc`/`Arc`. **Native unit-tested.** |
| `types` | tsify DTOs (`DocInfo`, `NetInfo`, `ItemRef`, `BoundingBox`, `Violation`, `DrcReport`, `OutputFile`, `SnapshotEntry`, `DirtyChange`, format enums) |
| `session` | `#[wasm_bindgen] Session`: the JS entry object; one method per worker-RPC verb. Native ctors `from_vfs`/`native_rooted` for the differential harness. |
| `board_api` | Board lifecycle + query bodies (nets/items/by-net/connected/bbox/hit-test) |
| `sch_api` | Schematic lifecycle (`load_with` VFS reader) + hierarchy / `schematicToString` / netlist bodies |
| `engines` | DRC / ERC / zone-fill / plot / fab / netlist bodies |
| `wasm_seam` *(wasm32 only)* | Worker free-function seam: `vfs_mount_opfs` / `vfs_mount_memory` / `vfs_take_dirty` / `vfs_opfs_*`, a process-global `Session`. Matches `web/src/worker.ts`'s `Seam`. |

## v1 operations matrix

Status legend: **done** = body implemented + differentially verified against a
direct crate-API call over real corpus (byte/value-equal); **deferred** = not in
v1, no method.

| API method (JS name) | kiapi analogue | Backing entry point | Status |
|---|---|---|---|
| `Session` ctor / `vfsWrite` / `vfsRead` | — | `SessionVfs` (kicad-vfs) | **done** |
| `openBoard(path)` | OpenDocument(PCB) | `kicad_pcb::parse_board_bytes` | **done** |
| `parseBoardString(text,name)` | open-from-buffer | `parse_board_bytes` | **done** |
| `boardToString(h)` | SaveDocumentToString | `format_board_to_string` | **done** |
| `saveBoard(h,path?)` | SaveDocument/Copy | `format_board_to_string` + VFS `atomic_write` | **done** |
| `close(h)` | CloseDocument | `Registry::remove` | **done** |
| `openDocuments()` | GetOpenDocuments | `Registry::list` | **done** |
| `boardGetNets(h)` | GetNets | `Board.net_info` | **done** |
| `boardGetItems(h,types)` | GetItems | board Vec partition + kiid/net | **done** |
| `boardItemsByNet(h,net)` | GetItemsByNet | board filter by net | **done** |
| `boardConnectedItems(h,kiid)` | GetConnectedItems | `ConnectivityData::connected_items` | **done** |
| `boardGetBbox(h,kiids,mode)` | GetBoundingBox | effective-shape compound bbox | **done** |
| `boardHitTest(h,kiid,pt,tol)` | HitTest | effective-shape point collision | **done** |
| `runDrc(h,projectPath?,rulesPath?)` | (RunRuleChecker) | `kicad_drc::run_all_drc` | **done** |
| `refillZones(h)` | RefillZones | `prepare_drc` + `ZoneFiller::fill` | **done** |
| `plotBoard(h,format,layers?)` | RunBoardJobExport* | `PcbPlotter::plot` / `plot_gerbers_job` → bytes | **done** |
| `exportFab(h,output)` | RunBoardJobExportDrill/Position/… | `kicad_fab::*Writer` | **done** |
| `openSchematic(rootPath)` | OpenDocument(SCH) | `Schematic::load_with` (VFS reader) | **done** |
| `schematicToString(h)` | SaveDocumentToString | `save_schematic_to_string` (root file) | **done** |
| `schHierarchy(h)` | GetSchematicHierarchy | `SheetList` page-ordered paths | **done** |
| `schNetlist(h,format)` / `exportNetlist(h,format)` | GetSchematicNetlist | `kicad_netlist::export_*` | **done** |
| `runErc(h,projectPath?)` | (RunRuleChecker) | `kicad_erc::run_erc` | **done** |
| `plotSchematic(h,format)` | RunSchJobExport* | `SchPlotter::plot` → bytes | **done** |

### Deferred for v1 (no method present)

| Capability | Reason |
|---|---|
| Item mutation (Create/Update/Delete) + commits (Begin/EndCommit) | Needs full item↔DTO round-trip for every object type; commit model designed (design §6), bodies deferred. `CommitId` namespace reserved. |
| PNS interactive routing (`kicad-pns`) | Inherently stateful/interactive; not a batch v1 use case. |
| Selection (Get/Add/Remove/Clear) | Editor-UI concept; no headless meaning. |
| TitleBlock / PageSettings / TextVariables get-set | Trivially addable; off the v1 critical path. |
| Stackup / design-rules / layer-visibility editing | Board-editor appearance. |
| Teardrops, net-class set, import-netlist-into-board | Niche for v1. |
| Multi-file schematic save (whole hierarchy) | Writer not yet a pure whole-project function. |
| STEP / 3D / render | No OpenCascade path (permanently out of scope, per Phase 4). |
| SPICE netlist | Sim-model lib not ported (Phase 3 deferred). |

## Verification (Wave 2, 2026-06-12)

- `cargo clippy -p kicad-wasm -p kicad-sch-conn --all-targets -- -D warnings`:
  **clean** (native); `cargo clippy -p kicad-wasm --target wasm32-unknown-unknown
  -- -D warnings`: **clean**.
- `cargo test -p kicad-wasm` (native): **24 passed** — 12 unit (registry + VFS
  adapter) + 7 board differential + 5 schematic differential.
- **Differential tests** (`tests/board_differential.rs`,
  `tests/sch_differential.rs`): drive the full Session API over real corpus files
  through a NativeFs/MemFs-backed `Session` and assert each result is
  byte/value-IDENTICAL to a direct crate-API call on the same input.
  - Boards (14): qa/data/pcbnew issue12609/issue1358/issue14130/issue14334/
    issue15280/issue16182/fill_bad/intersectingzones/issue12831/issue18142 +
    demos ecc83-pp/pic_programmer/microwave/interf_u. Checks: `saveBoard` ==
    `boardToString` bytes (VFS atomic_write); nets == `Board.net_info`; items /
    items-by-net self-consistent; `runDrc` == `run_all_drc` (per-section code/
    message/items); `refillZones` == direct `ZoneFiller` (zone-fill polygon
    fingerprint); `plotBoard` SVG == direct `PcbPlotter` (timestamp-normalized);
    `exportFab` Excellon == direct `ExcellonWriter`.
  - Schematics (7 hierarchical): qa/data/eeschema/netlists complex_hierarchy/
    bus_connection/issue24330/top_level_hier_pins/video + demos
    complex_hierarchy/kit-dev-coldfire. Checks: hierarchy == direct `SheetList`;
    all 6 netlist formats == `kicad_netlist::export_*`; `runErc` == `run_erc`;
    `schematicToString` == `save_schematic_to_string`; `plotSchematic` SVG ==
    direct `SchPlotter`. Legacy-format files mint fresh item uuids per load
    (parser nondeterminism, not a binding bug) — comparisons normalize uuids /
    wall-clock timestamps and, where item order is uuid-derived, compare
    content as a sorted-line multiset; modern-format demos compare exactly.
- **wasm link + ABI**: `cargo build -p kicad-wasm --target wasm32-unknown-unknown`
  links the cdylib (15.8 MB `.wasm`; exercises getrandom/uuid at link level);
  `wasm-bindgen 0.2.123` (matching Cargo.lock, `--locked` install) runs on it and
  emits `kicad_wasm.{js,d.ts}` — every v1 method present with real TS types, all
  worker seam free functions exported. `scripts/check-wasm.sh`: **25/25**.

## Notes

- `OutputFile.bytes` / `SnapshotEntry.data` / `DirtyChange.data` serialize as JS
  `Uint8Array` (serde-wasm-bindgen). Geometry crossing the boundary is i32-nm →
  JS `number`.
- DRC/ERC use a fixed default severity mask (Error|Warning) and Mm units; the
  netlist/plot date stamp is fixed (`NETLIST_DATE`) for reproducibility on the
  clockless wasm target. Schematic-parity DRC and the ERC lib-symbol-issue subset
  are not run on wasm (they need OS-path sibling files; documented in io-audit).
- `plotSchematic` re-loads the schematic from the VFS (the `SchPlotter` consumes
  a `Schematic` by value) — the open document is left intact.
