# kicad-wasm coverage

WASM bindings crate: a kiapi-shaped, handle-based API exposed via
`wasm-bindgen`/`tsify`, built on the workspace's model + engine crates (NOT a
protobuf transport). Design: `docs/wasm-api-design.md`.

**This crate is a COMPILING SKELETON** (Phase 5, agent 3). Every v1 method has a
real signature and a structured return; method *bodies* that touch engines are
filled by the bindings-implementation agent (agent 4). No `todo!()`/panics — a
pending body returns `ApiError { kind: Unimplemented, .. }`.

## Module map

| Module | Role |
|---|---|
| `error` | `ApiError` / `ApiErrorKind` (tsify); the single structured error shape across the JS boundary |
| `registry` | Opaque-`u32`-handle document registry (`DocSlot`, `DocHandle`); the handle model. **Native unit-tested.** |
| `vfs` | `VfsHandle` over a minimal `VfsBackend` trait + in-memory backend. Adapter to `kicad-vfs::Vfs` is agent 4's (decoupled on purpose). **Native unit-tested.** |
| `types` | tsify DTOs (`DocInfo`, `NetInfo`, `ItemRef`, `BoundingBox`, `Violation`, `DrcReport`, `OutputFile`, format enums) |
| `session` | `#[wasm_bindgen] Session`: the JS entry object; one method per worker-RPC verb |
| `board_api` | Board lifecycle + query bodies |
| `sch_api` | Schematic lifecycle + query/netlist bodies |
| `engines` | DRC / ERC / zone-fill / plot / fab / netlist bodies |

## v1 operations matrix

Status legend: **skeleton** = signature wired, body returns `Unimplemented`
(agent 4 fills); **impl-ready** = backing entry point verified, body is a thin
wire-up (agent 4 fills); **blocked(A4)** = additionally needs the
VFS-injectable schematic loader in `kicad-sch-conn` (design A4/§9); **deferred**
= not in v1, no method.

| API method (JS name) | kiapi analogue | Backing entry point | Status |
|---|---|---|---|
| `Session` ctor / `vfsWrite` / `vfsRead` | — | `vfs::VfsHandle` | **done** |
| `openBoard(path)` | OpenDocument(PCB) | `kicad_pcb::parse_board_bytes` | **impl-ready** (wired) |
| `parseBoardString(text,name)` | open-from-buffer | `parse_board_bytes` | **impl-ready** (wired) |
| `boardToString(h)` | SaveDocumentToString | `format_board_to_string` | **impl-ready** (wired) |
| `saveBoard(h,path?)` | SaveDocument/Copy | `format_board_to_string` + VFS write | **impl-ready** (wired) |
| `close(h)` | CloseDocument | `Registry::remove` | **done** |
| `openDocuments()` | GetOpenDocuments | `Registry::list` | **done** |
| `boardGetNets(h)` | GetNets | `Board.net_info` | **skeleton** |
| `boardGetItems(h,types)` | GetItems | board Vec partition | **skeleton** |
| `boardItemsByNet(h,net)` | GetItemsByNet | board filter | **skeleton** |
| `boardConnectedItems(h,kiid)` | GetConnectedItems | `kicad-connectivity` (lazy) | **skeleton** |
| `boardGetBbox(h,kiids,mode)` | GetBoundingBox | item bbox | **skeleton** |
| `boardHitTest(h,kiid,pt,tol)` | HitTest | item hit-test | **skeleton** |
| `runDrc(h,projectPath?,rulesPath?)` | (RunRuleChecker) | `kicad_drc::run_all_drc` | **skeleton** |
| `refillZones(h)` | RefillZones | `kicad_zone_filler::ZoneFiller` | **skeleton** |
| `plotBoard(h,format,layers?)` | RunBoardJobExport* | `PcbPlotter::plot` → `PlotOutput.bytes` | **skeleton** |
| `exportFab(h,output)` | RunBoardJobExportDrill/Position/… | `kicad_fab::*Writer` | **skeleton** |
| `openSchematic(rootPath)` | OpenDocument(SCH) | `Schematic::load_with` | **blocked(A4)** |
| `schematicToString(h)` | SaveDocumentToString | `save_schematic_to_string` | **blocked(A4)** |
| `schHierarchy(h)` | GetSchematicHierarchy | sch sheet list | **blocked(A4)** |
| `schNetlist(h,format)` / `exportNetlist(h,format)` | GetSchematicNetlist | `kicad_netlist::export_*` | **blocked(A4)** |
| `runErc(h)` | (RunRuleChecker) | `kicad_erc::run_erc` | **blocked(A4)** |
| `plotSchematic(h,format)` | RunSchJobExport* | `SchPlotter::plot` → bytes | **blocked(A4)** |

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

## Verification

- `cargo check -p kicad-wasm` (native): **green**.
- `cargo clippy -p kicad-wasm --all-targets -- -D warnings`: **clean**.
- `cargo test -p kicad-wasm` (native): **10 passed** (handle registry + VFS adapter).
- `cargo check -p kicad-wasm --target wasm32-unknown-unknown`: **green** — the
  full dependency chain (kicad-pcb/sch/drc/erc/netlist/zone-filler/connectivity/
  pcb-plot/sch-plot/fab/sch-conn + wasm-bindgen/tsify/serde-wasm-bindgen) builds
  for `wasm32-unknown-unknown`.

## Notes for agent 4 (bindings implementation)

- Fill `**skeleton**`/`**impl-ready**` bodies against the per-module backing
  entry points (all verified present). Replace `ApiError::unimplemented(...)`
  returns with real logic; keep the structured-error contract (no panics).
- The `**blocked(A4)**` rows unblock once `kicad-sch-conn` gains a
  VFS-injectable loader (`Schematic::load_with`) — see design §9 workspace
  change request. Until then they correctly return `Unimplemented` with a
  `needs:` detail.
- Add `impl VfsBackend for kicad_vfs::Vfs` (or wrap it) in `vfs.rs` and a
  `Session` constructor taking a real VFS handle once `kicad-vfs` stabilizes.
- `OutputFile.bytes` serializes as a JS `Uint8Array` (serde-wasm-bindgen). The
  geometry crossing the boundary in v1 is i32-nm, mapped to JS `number`.
