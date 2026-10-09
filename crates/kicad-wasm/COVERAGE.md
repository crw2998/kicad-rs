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
| `view` **(M3)** | Canvas viewer bound to a board handle: builds the M1/M2 pipeline (board→`View`→`PCB_PAINTER`→`RasterGal`) in the worker; pan/zoom/fit viewport math (JS forwards gestures), layer visibility/order, active layer, theme, display options, `render() → RGBA8`. `view::scenario` resolves rig scenario files (same JSON schema/logic as `pcbui render`) for the byte-identity path. **Native unit-tested** + byte-identical to `pcbui render` (`bin/view-shot`, 25/25). |

## M3 view API (canvas viewer)

`Session` methods (one worker-RPC verb each): `createViewer(handle,w,h)`,
`viewerSetCanvasSize`, `viewerSetTheme`, `viewerSetActiveLayer`,
`viewerSetLayerVisible`, `viewerSetVisibleLayersHex`, `viewerLayers`,
`viewerFit`, `viewerSetViewport`, `viewerPan`, `viewerZoomAt`, `viewerViewport`,
`viewerApplyScenario`, `viewerRender → RenderFrame{width,height,rgba}`,
`closeViewer`. Viewport math lives in Rust (`kicad-view` `zoom_fit` +
`set_scale_anchored`/`set_center`); the frame is straight-alpha RGBA8 handed back
as a transferable `Uint8Array` for `putImageData`. A new viewer's backend is
`RasterGal` (CPU); `viewerSetRenderer(vh, "webgl")` swaps in `kicad-gal-glow`
(`View` already holds `Rc<RefCell<dyn Gal>>`) — see
`harness/gui-parity/TREE-NOTES.md`. The `web/app` viewer selects webgl by
default and keeps raster for browsers without WebGL2.

### Additive overlay API (supervision wave 2)

Four **purely additive** `Session` methods drive the `pcbui serve` follow
viewer's DRC + changed-item overlays. Each takes a JSON string of world-IU
positions and mutates a shared `Rc<RefCell<Vec<…>>>` on the `Viewer`; the
overlay `ViewItem`s (`DrcMarkerOverlay` / `HighlightOverlay`, drawn on
`LAYER_GP_OVERLAY`) read that list each frame and **draw nothing while it is
empty**, so the M3 scenario byte-identity path is untouched (the keystone still
renders these viewers with empty overlays → identical pixels).

| method | argument | effect |
|---|---|---|
| `viewerSetDrcMarkers(vh, json)` | `[{x,y,severity}]` (severity 0=err/1=warn/2=excl) | theme-colored downward-arrow markers at each violation locus |
| `viewerClearDrcMarkers(vh)` | — | clear the marker overlay |
| `viewerSetHighlight(vh, json)` | `[{x,y,kind}]` (kind 0=added/1=modified/2=removed) | bright/ghost boxes at changed items (client clears on a 3 s timer) |
| `viewerClearHighlight(vh)` | — | clear the highlight overlay |

No existing method or the scenario render path is modified; the overlays live on
new `ViewItem`s + new shared fields on `Viewer` (`view/mod.rs`).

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

## KEYSTONE — Node wasm-vs-native differential harness (Phase 5, agent 5)

The phase keystone: the REAL wasm32 build (cdylib + wasm-bindgen
`--target nodejs`, run under Node 22) is byte-compared against a native
reference runner across a corpus, over the full v1 operation surface.
Harness: `harness/wasm-diff/` (README there); driver `scripts/run-wasm-diff.sh`;
wasm pkg builder `scripts/build-wasm-pkg.sh`; native side
`crates/kicad-wasm/src/bin/native-ref.rs`. Both sides consume ONE shared
operation manifest (`harness/wasm-diff/manifest.json`) and are built at the
same opt level (root `[profile.wasm-diff]`, opt-level 2, no LTO). The wasm side
goes through the real worker seam: `vfs_mount_memory(SnapshotEntry[])` →
`Session.mounted()` → ops → `vfs_take_dirty()` for saves (the IndexedDB-tier
write-behind path).

**Result (2026-06-12, full run): 392 (case, operation) comparisons —
0 unexplained DIFFs.** Full table: `harness/wasm-diff/RESULTS.md`.

| status | count | meaning |
|---|---|---|
| EQUAL | 244 | byte-identical |
| NORMALIZED(ts) | 120 | identical after tokenizing wall-clock timestamps (wasm `unix_now()` is epoch-stubbed → 1970 headers; native emits the real date) |
| NORMALIZED(uuid) | 25 | identical after positional-uuid tokens — ONLY on inputs whose native double-load probe proves unstable serialization (legacy files mint fresh v4 uuids per load) |
| NORMALIZED(uuid-order) | 3 | as above + sorted-line multiset (legacy item order is uuid-derived); the 3 are legacy `sch_save` outputs |
| DIFF | **0** | |

Corpus: **26 boards** (agent-4's 14 + 12 more from the oracle_resave list,
incl. stonehenge 1.9 MB, demos/video 5.8 MB full-ops, and vme-wren 69 MB with
save+nets only; the 85 MB jetson is skipped — its model + serialized copies
exceed this VM's 3.8 GiB under a Node-hosted wasm MemFs) + **7 hierarchical
schematics** (agent-4's list). Ops per board: save (via dirty log), nets,
items, drc (with `.kicad_pro`/`.kicad_dru` companions where present),
plot_svg, plot_gerber, plot_dxf (timestamp-free, double-heavy text — all 25
byte-EQUAL, a sharp float-formatting/codegen probe),
fab_excellon/drillgbr/pos/ipc356/gencad,
zonefill_save (refill + full board serialization). Ops per schematic:
hierarchy, all 6 netlist formats, erc, sch_save, sch_plot_svg (modern-format
demos only, matching the agent-4 restriction).

Highlights: `zonefill_save` is byte-EQUAL on every load-stable board —
including stonehenge and video — i.e. the whole zone-fill/DRC/geometry stack
(incl. the vendored i_overlay booleans and f64 math) produces identical bytes
on x86-64 native and wasm32. The 69 MB vme-wren round-trips byte-EQUAL through
the wasm MemFs + dirty-log save path under Node.

Envelope discipline: uuid normalization is gated per case by a native
double-load probe (`_meta.json: load_stable`) written by native-ref — it is
admitted only where two loads in the SAME native process already serialize
differently, proving parser nondeterminism rather than a wasm/native
divergence. Every uuid-normalized row in RESULTS.md is on a probe-unstable
input; every load-stable input compares EQUAL (or ts-only).

Bugs found by the harness and fixed (all in wave-2 code, called out per the
agent-5 brief):

1. `engines::plot_board` passed `"."` as the single-mode output path, so every
   returned `OutputFile.file_name` for SVG/PDF/PS was the literal `"."`. Now
   builds `<base>.<ext>` exactly like kicad-cli's single-mode default.
2. `board_api::open_board`/`parse_board_string` left `Board.file_name` empty
   (`parse_board_bytes` only uses its `source` for errors), so plot/fab
   default names degenerated (`.pos`, `.d356`, `.svg`). The loader now sets it,
   mirroring kicad-cli's `load_board`.
3. `kicad-sch-conn::Schematic::load_with` was unusable on the real wasm32
   target: (a) `std::path::absolute` is `Err(Unsupported)` on
   wasm32-unknown-unknown (the doc comment claimed it is pure everywhere), and
   (b) `Path::is_absolute("/x")` is FALSE there (std requires a Windows-style
   prefix outside its unix/wasi cfg set). Rooted paths are now normalized
   purely lexically and the predicate is `has_root()` (identical on unix).
   This never showed up natively or at link level — only running the real
   wasm module exposed it.

Known limits / observations:
- `PlotFormat::Pdf`/`Postscript` are wired in the API but not in the harness
  ops (PDF embeds compressed streams + `D:` dates; PS a `ctime()` header —
  both need their own normalizers; SVG/Gerber/DXF already cover the
  single-doc, multi-file and double-formatting plot paths).
- One transient Node **segfault** was observed once on issue3812's DXF pass
  (75 MB of output buffers) under memory pressure; 4/4 immediate re-runs
  passed and the bytes are EQUAL — a V8/wasm memory-growth flake, not a
  determinism issue. Worth re-checking if it ever recurs.
- `fab_drillgbr` legitimately produces ZERO files on 7 hole-less boards
  (the gerber drill writer skips empty hole sets, matching C++); identical
  zero-output on both sides counts as (vacuous) EQUAL.

Runtime artifacts (gitignored): `harness/wasm-diff/pkg-node/` (nodejs pkg),
`harness/wasm-diff/out/` (output trees), `web/pkg/` (browser pkg via
`scripts/build-wasm-pkg.sh --web`).

Still needing a real browser (documented since wave 1, unchanged): OPFS
runtime verification (`OpfsFs` mount/pool/top-up/Busy/crash-heal — Q5 in
docs/wasm-architecture.md) and the `vfs_mount_opfs` seam; this harness covers
the MemFs/IndexedDB tier end to end.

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
