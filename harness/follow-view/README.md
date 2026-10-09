# harness/follow-view — the live follow-loop keystone

`e2e.mjs` is the end-to-end proof for `pcbui serve` (the read-only *follow*
viewer, `docs/gui-plan.md §4`). It drives the **whole** loop and asserts it is
**byte-exact**:

```
agent mutates board.kicad_pcb (CLI)
      → pcbui serve  (watch + validate + whole-file push over WebSocket)
      → browser web/app ?follow=1  (re-parse + re-render, viewport preserved)
```

The keystone loads the page with `&renderer=raster`: byte-identity with native
`pcbui render` is the CPU raster contract, and the viewer's default renderer is
webgl (raster is otherwise only its no-WebGL2 fallback).

## What it proves

For the initial board and after three different mutations, the browser's
rendered RGBA — read straight from the wasm frame via the M3-proven byte-exact
`applyScenario` path, on the **exact bytes the WebSocket delivered** — is
**byte-identical** (0 mismatch, maxΔ 0) to native `pcbui render` of the file on
disk, at the same (fit) viewport, within a 10 s deadline of the mutation:

| check | what it exercises |
|---|---|
| **initial** | push-on-connect; browser render ≡ native `pcbui render` |
| **act rotateCw** (`--tag`) | `pcbui act` in-place atomic save; the minted history tag shows up in the meta frame |
| **pcbr fill** (temp+rename) | a *second* CLI tool mutating the file; atomic rename is followed (falls back to a second `act` if `pcbr` isn't built) |
| **raw rewrite** | a non-pcbui external writer doing a direct whole-file overwrite (Node `writeFileSync`) |
| **viewport preserved** | pan, mutate, assert the viewport `(scale, cx, cy)` survives the push unchanged (fit only on first load) |
| **torn-write safe** | write half a file, pause past several poll intervals, then the full file — assert the server pushes **exactly one** frame (the full file), never the torn half, and the settled render ≡ native |

A machine-readable `out/results.json` and a PASS/FAIL table are written; exit
code is non-zero on any failure.

## Running it

Build the two artifacts first (this script runs **Chromium**, so it must not
trigger a `cargo` build — keep rustc and Chromium apart, per the repo resource
rules):

```sh
scripts/build-web.sh          # web/dist + web/pkg  (SKIP_WASM=1 to reuse web/pkg)
cargo build -p pcbui          # target/debug/pcbui
cargo build --release -p pcbr # optional; enables the pcbr-fill mutation

node harness/follow-view/e2e.mjs
```

`FOLLOW_DEBUG=1` echoes the server's stderr. The native ground-truth PNGs are
re-rendered fresh each run (cached under `out/native/` within a run only).

## How it plugs into the existing rig

- Browser lifecycle + SwiftShader-deterministic launch flags: reuses
  `harness/gui-parity/browser/capture.mjs` (`Harness`) — the follow page exposes
  a `window.kicadFollow` test surface (`waitForSeq`, `renderScenario`,
  `viewport`, `pan`) alongside the M3 `window.kicadHarness`.
- Native ground truth: reuses `harness/gui-parity/browser/native.mjs`
  (`nativeRgba` → `pcbui render` + pngjs decode).
- Scenario inputs (`ca-aa0-fit-def`) + templates: read from
  `harness/gui-parity/` exactly as `run-m3-keystone.mjs` does, so the byte-exact
  comparison is the same contract the M3 keystone established.

No refs, thresholds, or gates under `harness/gui-parity/` are touched.

## project-e2e.mjs — project mode (schematic + presenter)

`node harness/follow-view/project-e2e.mjs [project-dir]` (default
`scratch/hier_demo`; any hierarchical project, board optional) copies the
project to a temp dir, serves it, and drives headless Chromium plus
`pcbui show`:

| check | what it exercises |
|---|---|
| page list / inline SVG | `sch` frame on connect; `/sch/<idx>.svg` |
| agent `sheet` / `focus` / `say` | `POST /api/cmd` → `present` broadcast → browser moves, zooms + rings, captions |
| UI tree click / command box | WS `cmd` → same presenter; `pcbui show status` reports `by: ui` |
| agent `board` / `focus <REF> board` | view switch + board fit/zoom (with a board) |
| sub-sheet edit on disk | hierarchy reload → changed pages marked, view jumps, modified item flashes |
| linked toggle | unlinked viewers ignore the shared view; relink snaps back |

Screenshots + `results.json` go to `out/project/` (git-ignored). Verified
11/11 on KiCad's `demos/complex_hierarchy` (3 pages incl. a twice-instanced
sub-sheet, 68-footprint board).
