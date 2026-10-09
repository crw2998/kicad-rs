# M3 browser harness — raster-in-browser parity

Drives the `web/app` viewer in headless Chromium (SwiftShader) and captures
byte-exact RGBA frames for the T3 tier. Runner: `../run-m3-keystone.mjs`.

## Layout

| file | role |
|---|---|
| `server.mjs` | zero-dep static file server (node http) for `web/dist`; correct `application/wasm` + ES-module MIME; localhost = secure context (module workers + OPFS work). |
| `capture.mjs` | `Harness`: launches Chromium with the deterministic flag set, loads the app, drives `window.kicadHarness` (open board → create viewer → apply scenario → render), reads RGBA back **from the wasm frame** (base64, no screenshot, no PNG re-encode). Also pan/zoom interaction + pan-loop fps. |
| `nodewasm.mjs` | canonical wasm reference: renders the SAME `.wasm` (`web/pkg-node`) in node, so the browser can be byte-compared against the exact wasm pipeline. |
| `probe-webgl.mjs` | WebGL2 / SwiftShader flag probe (for the GL swap-in seam). |

## Setup (this container)

```
npm install                       # playwright + pngjs (small; ~no disk)
npx playwright install chromium   # ~646 MB into ~/.cache/ms-playwright
```

**System dep note:** Chromium needs `libasound.so.2`, which was **not** present.
Installed exactly one package — `apt-get install libasound2t64` (the trixie t64
name; ~small) — *not* `playwright install-deps` (the box already has the X libs).
That was the only missing lib for both the full `chromium` and
`chrome-headless-shell` builds.

## Chromium flags (verified)

Launch (both raster capture and the GL seam use the same, so the config is
identical):

```
--no-sandbox --disable-dev-shm-usage
--use-gl=angle --use-angle=swiftshader --enable-unsafe-swiftshader
--hide-scrollbars --mute-audio --force-color-profile=srgb
```

- `probe-webgl.mjs` result: **WebGL2 works in every flag set** via
  `ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader
  driver)`, and the probe pixel `[51,102,153,255]` is **stable** across fresh
  contexts — deterministic software rendering, ready for the GL backend.
- Newer Chromium (149) requires `--enable-unsafe-swiftshader` to allow
  SwiftShader for WebGL when there is no GPU; `--use-gl=angle
  --use-angle=swiftshader` pins the software ANGLE/Vulkan path explicitly.
- The **raster** T3 path does not use WebGL at all (2D canvas + `putImageData`);
  these flags are carried so the WebGL2 environment is identical when the GL
  backend lands.

## Capture protocol (byte-exact, codec-free)

1. serve `web/dist`; `page.goto(app)`, `await window.kicadHarness.ready`.
2. inject board bytes (base64) + `ScenarioInputs` (the rig files as text — the
   node side reads them off disk; the browser resolves them with the *same Rust
   code* as `pcbui render`, see `crates/kicad-wasm/src/view/scenario.rs`).
3. `openBoard → createViewer(1286×1045) → applyScenario → render`.
4. `render` returns the frame RGBA straight from wasm as base64 → node
   `Buffer` → byte compare. No canvas screenshot, no PNG round-trip.

## Two comparison tiers (see M3-KEYSTONE.md) — both **0/N**

- **byte-exact**: browser vs canonical wasm (`nodewasm.mjs`) — the identical
  `.wasm`; proves the browser host layer (worker RPC + transferable +
  `putImageData` readback) is lossless.
- **parity**: browser vs native `pcbui render` — **also byte-identical**. Same
  code, same inputs. The `ScenarioInputs` must include the board's `.kicad_pro`
  (`projectJson`, net/netclass colors) exactly as `pcbui render` reads it off
  disk — omitting it is the one way to get a diff (~3–4% of pixels flip on
  net-colored copper), and that is a harness-input mistake, not a render
  divergence. The native pipeline itself is byte-identical to `pcbui render`
  (`target/debug/view-shot`, the kicad-wasm view module built native, matches
  pcbui 25/25), so browser == wasm == native.

## Renderer seam: `renderer=webgl|raster`

`web/app` takes a `renderer=webgl|raster` flag (query param + toolbar). The
WebGL2 path (`kicad-gal-glow`, `crates/kicad-gal-glow/API.md`) is the app's
default; the raster (CPU) path is the M3 byte-identity deliverable and the
fallback when WebGL2 is not available — the worker probes for it at boot and
reports `webgl2` in its `ready` message, and `renderFrame()` in
`web/app/app.ts` still drops to raster if the GL backend fails to come up. The
harness is unaffected by the app default: `kicadHarness.createViewer` viewers
start on raster (the engine default) until `setRenderer(vh, "webgl")`.
Integration design + status: see
`../TREE-NOTES.md` ("M3 GL seam"). `View` already holds `Rc<RefCell<dyn Gal>>`,
so the backend swaps at the View level; the browser-side plumbing (worker-owned
`OffscreenCanvas` WebGL2 → `GlowGal` → `read_pixels` → RGBA, reusing this exact
present path) is documented there.

## Resource rules

One Chromium instance at a time; kill after each batch (`Harness.stop`). **Never
run Chromium while `rustc` is running** (`pgrep rustc` first) — a concurrent
crate build (e.g. `kicad-gal-glow`) will OOM the box otherwise.
