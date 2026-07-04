# GUI plan — canvas parity + UI-action parity (Phase 6, expanded)

Goal, restated from the request: (1) a rendering layer, compiled to wasm and displayed in a
webpage, that displays a board with **pixel-perfect or near-pixel-perfect parity against the
real KiCad GUI**, proven by image-diff tests against actual KiCad; (2) a **new sister binary
to `pcbr`** exposing the tools/actions for mutating the PCB and seeing the results in the UI,
with the express goal of **parity with the KiCad UI action set**.

This document supersedes the one-paragraph Phase 6 sketch in `PLAN.md`. It follows the
repo's standing rules: oracle-first verification, port real KiCad subsystems into crates
(app-specific glue only in binaries), COVERAGE.md per crate, commit per milestone.

Status of inputs: Phases 0–5 are DONE (see `STATUS.md`) — full board model, engines
(DRC/fill/PNS/connectivity), plot stack, fonts (newstroke), wasm build + `kicad-wasm`
session API + `web/` worker scaffolding. **There is no GAL/VIEW/PAINTER port yet**; the
existing plot pipeline (`kicad-plot`/`kicad-pcb-plot`) is a port of KiCad's PLOTTER path,
which in real KiCad is a *different pipeline* from the canvas and does not pixel-match it.

---

## 0. Scope decision: what "parity with the KiCad UI" means

**Display parity target = the board canvas viewport**, rendered by GAL+VIEW+PCB_PAINTER in
real KiCad: board items on all layers, zone fills, text, drawing sheet, grid, cursor,
ratsnest, DRC markers, selection/highlight/high-contrast presentation, LOD behavior.
Parity tests crop the canvas rectangle out of real-pcbnew screenshots and compare against
our renderer's output at identical viewport/canvas-pixel dimensions.

The surrounding chrome (toolbars, appearance panel, dialogs) is **not** pixel-matched — it
is wx/GTK native and cloning its pixels in a web page is neither feasible nor useful.
Chrome/dialog functionality is instead tracked as **action parity** (§5): every
`TOOL_ACTION` in pcbnew either works in our stack, or is explicitly marked N/A with a
rationale.

**Action parity target = the `TOOL_ACTION` inventory**: 360 actions in
`pcbnew/tools/pcb_actions.cpp` + 189 shared in `common/tool/actions.cpp` + 13 router-local
in `pcbnew/router/router_tool.cpp` (counted on the checkout at `/root/workspace/kicad`,
master `02d3e8e6`; installed oracle is 9.0.2 — same caveat regime as Phase 2–4).

## 1. Ground truth: the reference-capture rig (validated 2026-07-04)

There is **no headless KiCad path that renders the true canvas** — `kicad-cli` exports use
the PLOTTER pipeline, `kicad-cli pcb render` is the 3D raytracer, and
`OPENGL_GAL::GetScreenshot` needs a live GL context. The print path
(`CAIRO_PRINT_GAL` + real `PCB_PAINTER`, `common/gal/cairo/cairo_print.cpp`) is close but
runs in print mode (`m_isPrinting` branches change colors/netnames/overlays). So the oracle
is **the actual GUI under Xvfb**, which was empirically validated in this container today:

- `Xvfb :99 -screen 0 1600x1200x24` + `pcbnew <board>` + `import -window root` works.
  Board-load completion is detectable by window title (`"<name> — PCB Editor"`, xdotool).
- Backend selection: `~/.config/kicad/9.0/pcbnew.json` → `graphics.canvas_type`
  (1 = OpenGL GAL via Mesa llvmpipe, 2 = Cairo GAL). Both render fully under Xvfb.
- AA control: `kicad_common.json` → `graphics.opengl_antialiasing_mode` (0 none / 1 fast
  SMAA / 2 supersampling), `graphics.cairo_antialiasing_mode` (0 none / …).
- **Determinism proven**: two cold runs (fresh Xvfb + fresh pcbnew, interf_u demo) produced
  byte-identical 1600×1200 PNGs for *both* canvas_type=1 and canvas_type=2.
  Probe scripts + goldens: session scratchpad `shot.sh` / `determinism.sh` — to be ported
  into the rig in M0.

Rig design (`harness/gui-parity/`):

- `capture/` — driver script (bash or python): installs a **pristine, versioned KiCad
  config dir** before every run (pcbnew rewrites settings on exit; never reuse a dirty
  config), boots Xvfb at pinned geometry, launches pcbnew on the scenario board, waits for
  title, then waits for *paint settle* by capturing until two consecutive screenshots hash
  equal (better than a fixed sleep), applies scenario inputs (see below), captures, crops
  the canvas rect, writes `refs/<scenario>/<board>/<backend>-<aa>.png` + a manifest
  (mesa/kicad/GTK versions, config hash).
- Scenario inputs, in order of preference:
  1. **Config files** — color theme JSON in `colors/`, `pcbnew.json` display options,
     per-project `.kicad_prl` (visible layers/items, active layer, zone display mode,
     net-color mode, high-contrast mode). Most of the matrix is reachable this way, fully
     deterministic, no UI automation at all.
  2. **Hotkeys via xdotool** — zoom-to-fit (`Home`), layer switch (PgUp/PgDn), flip board.
  3. **IPC API** (`api.enable_server=true` in `kicad_common.json`, client = `kipy` in a uv
     venv — no pip3 in this container) — `RunAction(<action name>)` for anything without a
     hotkey, selection setup, `GetBoundingBox` cross-checks.
  4. **xdotool synthetic mouse** — only for gesture scenarios (park cursor at a fixed
     canvas coordinate so the crosshair is deterministic).
- Canvas crop rect: measured once per layout config and stored in the rig config (the
  container is pinned, wx layout is stable — observed stable across today's runs); each
  capture asserts sentinel pixels (toolbar corners, panel edge) before trusting the crop.
- Viewport: the canonical scenario viewport is **zoom-to-fit** (`Home`), because both sides
  can compute it independently from the board bbox + canvas size; our port copies KiCad's
  fit math exactly. Additional fixed-zoom scenarios use hotkey zoom steps (also exact math).
- Goldens are **not committed** (deterministic + regenerable; hundreds of MB otherwise).
  Committed: scenario configs, manifests, hashes, and a handful of tiny spot-check crops.

### Parity metric tiers

- **T1 strict (geometry)**: AA off on both sides, our CPU raster backend vs the Cairo-GAL
  reference. Pass = mismatched pixels ≤ 0.05% AND every mismatch within a 1-px dilation of
  an edge mask (rasterizer boundary rounding), zero mismatches in fill interiors.
- **T2 perceptual (the headline "near-pixel-perfect" number)**: AA on. First, M0 measures
  the **noise floor**: the pixel/SSIM disagreement between real KiCad's own two backends
  (OpenGL-SMAA vs Cairo-good) across the corpus. Pass = our output is within that envelope
  vs *either* backend — i.e. **indistinguishable from KiCad's own internal backend
  variance**. Tooling: `image-compare` + `dify` (AA-aware), per `PLAN.md` library map
  (dssim rejected, AGPL).
- **T3 browser**: WebGL2 output (headless Chromium, SwiftShader for determinism) vs our
  native CPU backend at T1-like strictness, and vs the OpenGL-GAL GUI reference at T2.
- Per-scenario thresholds live in the scenario config; every failure artifact (diff heatmap
  triptych) is written for agent inspection.

## 2. New crates: the rendering stack (ports, 1:1 with KiCad subsystems)

### `kicad-gal` ← `common/gal/`, `include/gal/`
- The `Gal` trait mirroring `KIGFX::GAL`: world-coordinate primitives
  (`draw_line/segment/segment_chain/polyline(s)/circle/hole_wall/arc/arc_segment/ellipse/
  rectangle/polygon(SHAPE_POLY_SET w/ triangulation)/curve/glyph(s)/bitmap_text/bitmap`),
  fill/stroke/color/line-width/min-width state, layer depth (`set_layer_depth`,
  `advance_depth` −0.1 steps), transform stack, **groups** (display lists:
  `begin_group/end_group/draw_group/change_group_color/…`), **render targets**
  (`CACHED/NONCACHED/OVERLAY/TEMP`), world↔screen matrices, flip, depth range.
- Shared base logic ported into the crate core (not per-backend): grid drawing
  (dots/lines/small-cross styles), cursor/crosshair, `MATRIX3x3D` math, screen/world
  transforms, `GAL_DISPLAY_OPTIONS`.
- **Backend A: `raster` (in-crate module or `kicad-gal-raster`)** — CPU rasterizer on
  `tiny-skia` (validated in PLAN.md library map), native + wasm32. This is the golden
  backend for T1 and the reference the WebGL2 backend is tested against. AA on/off
  switchable to mirror the cairo modes.
- **Backend B: `kicad-gal-glow` (WebGL2)** — port of `OPENGL_GAL`: vertex-manager /
  cached-container architecture, compositor with main/overlay/temp FBOs, the
  `kicad_vert/kicad_frag` shader pair (GLSL 1.20 → ES 3.00 translation; shader modes:
  filled/stroked circle distance-field, line segment `pixelSegDistance`, MSDF font,
  hole-wall), SMAA passes (port `smaa_pass_*.glsl` + area/search textures) and 2×
  supersampling for the AA modes, MSDF bitmap-font atlas converted from
  `common/gal/opengl/bitmap_font_{desc,img}.c` at build time. `glow` not wgpu (Naga bloat;
  decision recorded in PLAN.md); keep the trait WebGPU-ready.
- Open investigation (M1): what Cairo GAL does for `BitmapText` (netname labels) — match
  whatever real KiCad does per backend, it is visible in captures.

### `kicad-view` ← `common/view/`
`VIEW` (integer view-layer table, `VIEW_MAX_LAYERS=2048`, `TOP_LAYER_MODIFIER=-2048`,
per-layer `renderingOrder`/target/required-layers, ordered redraw), `VIEW_ITEM` trait
(`view_get_layers/view_bbox/view_draw/view_get_lod` — LOD gates netnames/pad numbers by
zoom and must be ported exactly), `VIEW_GROUP`, `VIEW_OVERLAY`, R-tree spatial index
(`rstar`), dirty tracking per target, deferred item updates, `set_top_layer` promotion of
the active layer + its satellite virtual layers (`ZONE_LAYER_FOR`, `PAD_COPPER_LAYER_FOR`,
`VIA_COPPER_LAYER_FOR`, `CLEARANCE_LAYER_FOR`, netname layer).

### `kicad-pcb-painter` ← `pcbnew/pcb_painter.{h,cpp}`, `pcbnew/pcb_draw_panel_gal.cpp`, color themes
- `PCB_PAINTER::Draw` dispatch and every per-type `draw()` (tracks, arcs, vias incl.
  blind/buried/micro + backdrill/post-machining indicators, all pad shapes + holes +
  numbers/netnames, shapes, texts/fields/textboxes/tables, footprints, groups, zones (4
  `ZONE_DISPLAY_MODE`s over stored fills; triangulation-cached like KiCad), dimensions,
  barcodes, targets, markers, board outline), plus `RATSNEST_VIEW_ITEM`
  (`pcbnew/ratsnest/ratsnest_view_item.cpp`) on the overlay target and the drawing-sheet
  painter (`DS_PROXY_VIEW_ITEM` equivalent over `kicad-wks` — this closes the known
  `SyncDrawItems` renderer no-op recorded in STATUS.md).
- `PCB_RENDER_SETTINGS` with the canonical color resolver `GetColor()` (pcb_painter.cpp:208):
  virtual-layer remapping, net/netclass color modes, single-net highlight bright/dark maps,
  high-contrast dim/hide (incl. the Edge_Cuts 0.3 clamp), selection `Brightened(selectFactor)`,
  per-class opacity multipliers, alpha floor 0.2, netname label color derivation.
- `COLOR_SETTINGS` port into `kicad-settings`: theme JSON IO (user `colors/*.json`),
  builtin `_builtin_default`/`_builtin_classic` from
  `common/settings/builtin_color_themes.h` (+ `s_copperColors`/`s_userColors` fallbacks).
- The **canonical z-order table** `GAL_LAYER_ORDER[]`
  (`pcbnew/pcb_draw_panel_gal.cpp:66-225`) and the default layer→target assignment
  (overlays → OVERLAY, drawingsheet/anchors/bitmaps → NONCACHED, rest → CACHED on GL /
  NONCACHED on Cairo), ported as data with a diff-test against the C++ table text.

Verification per crate, in repo style: port the applicable qa tests
(`qa/tests/pcbnew/test_pcb_render_settings.cpp` exercises `GetColor` logic directly), plus
the rig itself as the keystone.

## 3. WASM + browser app

- The three render crates are `wasm32-unknown-unknown`-clean by construction (no fs, no
  threads, no C deps; `tiny-skia` and `glow` both build for wasm). Gate check joins
  `scripts/check-wasm.sh`.
- `kicad-wasm` grows a `view` module: create a viewer for an open board handle
  (`Session`/`Registry` pattern unchanged), bind it to an
  `OffscreenCanvas`/`HTMLCanvasElement` WebGL2 context via `kicad-gal-glow`, expose
  pan/zoom/fit, layer visibility/order, display options, theme selection, and a
  `renderToPng(scenario)` path through the raster backend for testing.
- `web/` gains an actual app (`web/app/`): TS shell (no framework lock-in needed; keep the
  existing worker RPC), board open via OPFS/file-picker, canvas host, appearance/layers
  panel, net inspector stub. Read-only **viewer milestone first** (M3), editing later (M5).
  Rendering runs on the main thread against the mirrored item store; the engine stays in
  the worker (existing architecture doc applies).
- Browser test path: Playwright + headless Chromium (SwiftShader) drives the app, captures
  the canvas, feeds the T3 comparisons. To validate in M3 in this container
  (`npx playwright install chromium` or apt chromium — network worked for apt today).

## 4. The sister binary: `pcbui` (`tools/pcbui/`)

`pcbr` stays the routing/manufacturing harness. `pcbui` is the **UI-parity binary**: its
one goal is "any action you can take in the pcbnew UI, you can take here, and you can see
the result rendered exactly as KiCad would show it."

Architecture (glue only; all logic in crates):

- `pcbui render <board> [--scenario s.json] [--out png]` — canvas-faithful headless render
  (raster GAL): the same code path the parity tests exercise. Distinct from `pcbr render`
  (which stays the judgment-oriented schematic-style SVG).
- `pcbui act <board> <action-name> [--items KIID,…] [--at x,y] [--param …]` — one-shot
  action execution using **KiCad's own action names** (`pcbnew.InteractiveEdit.rotateCw`,
  `pcbnew.InteractiveDrawing.zone`, …). Selection-consuming actions take `--items`/`--net`;
  point-consuming interactive tools take coordinate scripts (§5 event synthesis). Writes
  the board, mints a `pcbr`-compatible state tag (shared `.history/` via `state_tag.rs`,
  extracted to a small shared crate so both binaries interop — mixed pcbr/pcbui agent
  sessions must Just Work).
- `pcbui actions [--json]` — the live action inventory with implementation status.
- `pcbui serve <board-or-project> [--port]` — session server: owns the board, serves the
  web app + wasm bundle over localhost HTTP, and exposes a WebSocket protocol that mirrors
  the **kiapi/IPC shapes** (BeginCommit/CreateItems/UpdateItems/DeleteItems/EndCommit,
  GetSelection/AddToSelection, RunAction, GetItems, Save…) in JSON. The browser app in
  "attached" mode is a live mirror: after each commit, changed items stream out KIID-keyed
  and the client view updates. The same protocol is the LLM agent surface
  (`pcbui call '{"method":"RunAction",…}'`), giving agents and humans one session.
- `pcbui undo/redo` — real KiCad undo semantics (commit-based `PICKED_ITEMS_LIST`), which
  pcbr's tag-snapshot model deliberately doesn't have; tags record checkpoints, undo walks
  the in-session commit stack.
- Standalone browser mode (no server): the same tools compiled to wasm run fully
  client-side against the worker engine — `pcbui serve` is for file ownership, agent
  attachment, and native-speed engines.

## 5. New crates: the tool/action stack

### `kicad-tool` ← `common/tool/`
`TOOL_ACTION` (+ registry semantics of `ACTION_MANAGER`: dotted names, ids, hotkeys,
`ACTION_CONDITIONS`), `TOOL_EVENT`/`TOOL_EVENT_LIST` (categories, mouse/key/command,
modifiers, `Matches`, `Parameter<T>`), `TOOL_MANAGER` (tool registration/activation stack,
transitions, event queue, wait/dispatch, `RunAction`/`PostAction`/synchronous-with-commit),
`COMMIT` base. **Coroutines → async/await**: each interactive tool handler is an
`async fn`; `Wait(list)` awaits a filtered event stream from a single-threaded executor
stepped by the dispatcher (wasm-compatible, no unsafe, mirrors the libcontext semantics:
handler state lives across awaits). Event synthesis is first-class: a `ScriptedEvents`
source turns `[{move x y}, {click left}, {key 'v'}, …]` into TOOL_EVENTs — this is how
`pcbui act` drives interactive tools headlessly and how gesture-parity tests replay flows.

### `kicad-pcb-tools` ← `pcbnew/tools/`, `pcbnew/board_commit.cpp`
- `BOARD_COMMIT`: staging (`Add/Remove/Modify` with pre-images), `Push` side-effect train
  (view add/update/remove, connectivity rebuild, dirty-zone refill trigger, undo-list
  entry, teardrop/component-class maintenance as applicable to ported scope), `Revert`,
  flags (`SKIP_UNDO/APPEND_UNDO/ZONE_FILL_OP/…`), undo/redo stacks.
- `PCB_SELECTION_TOOL` (collectors, `GuessSelectionCandidates` heuristics, disambiguation
  as a *query result* rather than a context menu, selection filter =
  `PCB_SELECTION_FILTER_OPTIONS` already modeled in kicad-settings, net/connection
  expansion, `RequestSelection` seam for other tools) and `PCB_GRID_HELPER`
  (`BestSnapAnchor` magnetic anchors from pads/track-ends/corners/intersections,
  `MAGNETIC_SETTINGS`, per-item-type grids, Ctrl = snap-disable) — snapping parity is what
  makes gesture replay deterministic, treat it as a first-class port.
- Tool ports in priority order: EDIT_TOOL (move/drag/rotate/flip/mirror/duplicate/delete/
  properties/fillet-chamfer), DRAWING_TOOL (all shapes/zones/vias/text/dimensions with the
  two-point/polygon geometry managers), ROUTER_TOOL shell over the existing `kicad-pns`
  (StartRouting/Move/FixRoute loop, via placement, inline drag), ZONE_FILLER_TOOL,
  PCB_POINT_EDITOR, PAD_TOOL, ALIGN_DISTRIBUTE, POSITION_RELATIVE, ARRAY_TOOL, GROUP_TOOL,
  CONVERT_TOOL, GLOBAL_EDIT_TOOL, PCB_CONTROL/BOARD_EDITOR_CONTROL (view/appearance/file
  actions mapped to renderer + existing engines), BOARD_INSPECTION_TOOL.

### Action-inventory bookkeeping
A script scrapes `.Name("…")` declarations from `pcb_actions.cpp`, `actions.cpp`,
`router_tool.cpp` into `docs/ACTIONS-PARITY.md`: one row per action —
`implemented | verified-against-oracle | N/A (reason)`. Tiers: **A** board-mutating editing
actions (InteractiveEdit 29, InteractiveDrawing 40, Router 20+13, ZoneFiller 5, PadTool,
Convert, Align, Array, Groups, GlobalEdit, PointEditor, PositionRelative, Generator);
**B** selection/view/appearance/inspection (Control 70, Selection 14, common zoom/grid/
undo…); **C** app-level (file dialogs, library management, wizards, scripting console,
design blocks) → mapped to existing kicad-cli-rs/pcbr equivalents or N/A'd (print,
external-plugin, wx-specific). The keystone metric for the whole project is this table.

### The action-parity oracle
KiCad 9's IPC API is the bridge into the *real* UI:
`common/commands/editor_commands.proto` exposes **`RunAction{string}`** (verbatim
`TOOL_MANAGER::RunAction`), selection commands, staged commits
(BeginCommit/CreateItems/UpdateItems/DeleteItems/EndCommit) and `SaveDocumentToString`.
Per implemented action: fixture board + declarative case → execute in `pcbui` (headless)
and in real pcbnew (Xvfb + kipy: set selection by KIID, RunAction, save) → **semantic
board diff** (existing Phase-2 differ infra) + **canvas render diff** of the results, and
an **undo step compared against the pre-state in both**. Interactive gestures that
RunAction can't drive (drawing clicks, drag-route) fall back to xdotool scripts in pcbnew
vs `ScriptedEvents` in pcbui vs Playwright pointer events in the browser — same flow, three
implementations, one expected board. Harness: `harness/action-parity/`.

## 6. Milestones

Each has a keystone gate in the STATUS.md style; commit + push per milestone.

- **M0 — parity rig.** Port today's validated probes into `harness/gui-parity/`; pristine
  config management; scenario schema + crop + settle detection; comparison tool (Rust bin:
  image-compare + dify, edge-mask logic); **noise-floor report** (OpenGL vs Cairo refs
  across ≥15 corpus boards, AA on and off). Keystone: 20-scenario smoke set × 5 boards
  captured twice deterministically; noise floor committed; thresholds derived from it.
- **M1 — native renderer core.** `kicad-gal` (trait + raster backend + grid/cursor),
  `kicad-view`, `kicad-pcb-painter` core items (tracks/arcs/vias/pads/shapes/stored-fill
  zones/stroke text/footprints), color themes, `GAL_LAYER_ORDER`, zoom-to-fit math;
  `pcbui render` lands. Keystone: T1 strict + T2-within-noise-floor on 10 boards × basic
  scenarios (all-layers fit view, per-layer views, theme × 2).
- **M2 — full display parity.** Netnames/pad numbers (MSDF path + LODs), high contrast,
  net/netclass colors, highlight, all zone display modes, dimensions/tables/barcodes,
  markers, ratsnest, drawing sheet, flip board, single-layer + layer-order edge cases,
  cursor/grid scenarios. Keystone: full matrix (~150 scenarios) within noise floor on ≥25
  corpus boards (boards using outline fonts excluded + listed; see risks).
- **M3 — browser viewer.** `kicad-gal-glow` WebGL2 backend + SMAA/MSDF ports; `kicad-wasm`
  view API; `web/app/` read-only viewer (open/pan/zoom/layers/appearance); Playwright +
  SwiftShader capture path. Keystone: T3 green on the smoke set; jetson-class board loads
  and pans acceptably (budget: fit-render < 2s native, interactive pan ≥ 30fps on
  stonehenge in headless Chromium).
- **M4 — tool framework + headless action surface.** `kicad-tool`, `kicad-pcb-tools`
  (commit/undo, selection+snapping, EDIT_TOOL/DRAWING_TOOL/ZONE_FILLER_TOOL/ROUTER_TOOL
  first wave), `pcbui act/actions/undo/serve` (serve = static+WS mirror, read-side).
  Keystone: action-parity oracle green (board-diff + render-diff + undo-diff) for ≥60
  Tier-A actions; ACTIONS-PARITY.md generated and wired into CI script.
- **M5 — interactive editing in browser.** Tools compiled to wasm driving the same
  framework client-side; attached-mode commit sync into `pcbui serve`; live route/drag via
  wasm PNS; point editor; selection UX. Keystone: gesture-parity suite — ≥10 scripted flows
  (draw zone, route net with shove, drag-move footprint with rotation hotkeys, via
  placement, …) produce the same saved board in pcbnew-under-xdotool, pcbui-scripted, and
  browser-Playwright, plus final-state canvas parity.
- **M6 — long tail to declared parity.** Remaining Tier A/B actions; Tier C triage to
  done/N-A; outline fonts (`skrifa`+`harfrust` per library map) promoted from risk to
  feature if corpus/theme demand; perf hardening; docs. Keystone: ACTIONS-PARITY.md ≥90%
  of Tier A+B `verified` (rest explicitly N/A with reasons); full parity matrix green in
  one run; demo recording of an agent + human co-editing a session.

Suggested agent decomposition per repo conventions (one owner per crate; oracle-first;
"final message is data"): M0 rig agent; M1 gal/view/painter as three sequenced agents
(painter owns the keystone); M2 fan-out by item family; M3 webgl + app agents; M4 tool-core
and tools agents; M5 gesture harness agent. Same resource preamble as Phase 5 prompts.

## 7. Risks / open questions

- **AA never matches exactly** across rasterizers — mitigated by design: T1 compares AA-off
  geometry strictly; T2's bar is KiCad's own backend-to-backend variance, which is the
  strongest defensible reading of "near-pixel-perfect".
- **Environment drift** (mesa/llvmpipe, GTK fonts, wx layout) changes references —
  goldens are regenerable on demand (determinism proven); manifests pin versions; crop
  sentinels catch layout shifts. Keep this container image stable across M0–M2.
- **MSDF bitmap font**: netname/label rendering on the GL canvas uses the texture atlas,
  not stroke glyphs — atlas + shader must be ported bit-faithfully, and Cairo-GAL behavior
  confirmed (M1 investigation item).
- **Outline fonts not ported** (`OUTLINE_FONT` FreeType/HarfBuzz): boards/themes using
  custom fonts render differently → excluded from the matrix v1, listed explicitly; M6
  candidate via `skrifa`/`harfrust`.
- **Zone fills**: display parity uses **stored fills** from the file so we test the
  renderer, not the filler (whose i_overlay divergences are bounded but real, see Phase 3
  notes). Refill-then-render scenarios are a separate, noise-floor-adjusted set.
- **Coroutine→async drift** in event ordering/reentrancy — no C++ unit tests exist for
  tools; the action/gesture oracles are the safety net, plus `REENTRANCY_GUARD` semantics
  ported deliberately.
- **IPC API limits**: `checkForBusy`, headless-context refusals, and RunAction being
  officially "not an API" — fall back to hotkey/xdotool scripting; pin kipy version.
- **Browser GPU variance** (real GPUs vs SwiftShader): strict browser comparisons run on
  SwiftShader only; real-GPU runs get the perceptual tier.
- **Perf on huge boards** (85 MB jetson): mirror KiCad's mitigations exactly — CACHED
  target groups, cached triangulation, R-tree queries, LOD culling; budget tracked from M3.
- **This container**: 3.8 GiB RAM / limited disk — keep `CARGO_INCREMENTAL=0`,
  `CARGO_PROFILE_DEV_DEBUG=0`, low `-j` for full-workspace builds, batch heavy test runs
  (see STATUS.md ops notes). New system deps installed today: xvfb, xdotool, imagemagick,
  x11-apps. Still needed later: kipy (uv venv), headless Chromium/Playwright (M3).

## 8. Immediate next steps (M0 kickoff order)

1. `harness/gui-parity/` skeleton: config-dir templating, capture driver (port
   `shot.sh`/`determinism.sh` probes), settle-by-hash, crop + sentinel assertions.
2. Scenario schema + the 20-scenario smoke set over interf_u + custom_pads_test +
   2 trailcam variants + one qa board with dimensions/text variety.
3. Comparison binary (`harness/gui-parity/compare`): image-compare + dify + edge-mask T1
   logic + report emitter.
4. Noise-floor study → thresholds file → keystone check-in.
5. In parallel: scrape-actions script → first `docs/ACTIONS-PARITY.md` (all rows
   `pending`), so the parity denominator is fixed from day one.
