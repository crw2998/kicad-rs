# web/ — browser worker scaffolding (Phase 5)

Scaffolding + protocol definition for running the kicad-rs engine in a
browser. **Not a polished app** — the architecture document is
[`docs/wasm-architecture.md`](../docs/wasm-architecture.md); read that first.

## Layout

| file | role |
|---|---|
| `src/protocol.ts` | main↔worker RPC envelope (ids, errors, events, transferables) + storage data shapes shared with kicad-vfs |
| `src/client.ts` | main-thread `KicadClient`: spawns the worker, promise-per-request, event subscription |
| `src/worker.ts` | worker bootstrap: wasm init, storage detection/mount (OPFS → IndexedDB → memory), WebGL2 probe (`webgl2` in the `ready` message), in-order dispatch loop, write-behind flush + OPFS pool top-up after each call |
| `src/storage/idb.ts` | IndexedDB store: snapshot-in at mount, atomic write-behind flush |
| `src/types.d.ts` | ambient OPFS sync-handle declarations (documents the platform surface used) |

The wasm pkg import path is a single constant in `worker.ts`
(`WASM_PKG_URL`, default `../pkg/kicad_wasm.js`) — point it at the
wasm-bindgen output of `crates/kicad-wasm` once the bindings agent builds it.

## Usage sketch

```ts
import { KicadClient } from "./src/client.js";

const client = new KicadClient(new URL("./src/worker.js", import.meta.url));
const { storage, warnings } = await client.ready;   // "opfs" | "idb" | "memory"
const board = await client.call("board.open", { path: "/proj/x.kicad_pcb" });
```

Method names/shapes are owned by `crates/kicad-wasm` (kiapi-shaped surface);
this layer is method-agnostic.

## Deployment requirements

- **Secure context** (HTTPS or localhost) and a **module-worker-capable
  browser**: OPFS + `FileSystemSyncAccessHandle` need both. Chromium ≥ 102,
  Firefox ≥ 111, Safari ≥ 15.2 (16.4 for sync-handle completeness).
- **COOP/COEP: NOT required** by this storage design. The OPFS tier is
  fully in-worker sync IO; the IndexedDB tier is snapshot-in/write-behind
  (no SharedArrayBuffer, no `Atomics.wait`). This is deliberate — see the
  adapter decision in `docs/wasm-architecture.md`.
- If/when **wasm threads** land (Phase 5 agent 6, wasm-bindgen-rayon), the
  *threading* feature will require cross-origin isolation:

  ```
  Cross-Origin-Opener-Policy: same-origin
  Cross-Origin-Embedder-Policy: require-corp
  ```

  The storage layer keeps working unchanged under those headers (it just
  doesn't need them).

## Storage model in one paragraph

The worker probes for OPFS sync access handles (`detectOpfs()` actually
opens one — Safari shipped `getDirectory` before sync handles). If usable,
kicad-wasm mounts the kicad-vfs **OPFS pool backend** under
`opfs:/kicad/pool/` and all engine IO is synchronous; the worker tops the
spare-handle pool back up between calls. Otherwise the worker loads every
record of IndexedDB `kicad-vfs/files` into the wasm-side **MemFs** and, after
every RPC, drains MemFs's coalesced dirty log into one IndexedDB
transaction (write-behind; the RPC reply is only posted after the flush
commits). A "memory" tier (volatile) is the last resort and is also what the
Node differential harness uses.

## Follow mode (`pcbui serve` — live read-only viewer)

`web/app` (the M3 canvas viewer) doubles as the **follow viewer** for
`pcbui serve <board.kicad_pcb>`. An agent mutates the board on disk via the CLI
(`pcbui act …`, `pcbr …`, or any external whole-file writer); a human watches a
browser view that follows every change. The view is **read-only** — no editing,
no kiapi/IPC; the whole board file is pushed and re-rendered.

- **Activate:** `?follow=1` (the default `pcbui serve` redirects `/` to). The app
  opens a WebSocket to `ws(s)://<host>/ws` on the same origin. The manual
  file-open control is hidden; pan/zoom/fit/layers stay (view navigation, not
  editing).
- **On each push** (a binary board frame followed by a JSON meta frame — name,
  sha, state tag, timestamp, seq), the app re-parses the bytes through the
  existing worker viewer API (`parseBoardString` → `createViewer` →
  `viewerRender`) and re-renders, **preserving the current viewport** (it reads
  the outgoing `viewerViewport`, builds the new board's viewer, and re-imposes
  `viewerSetViewport`; only the very first board fits). No new wasm methods were
  added — the follow path is pure host glue over the M3 viewer seam.
- **Renderer:** WebGL2 (`kicad-gal-glow`) by default. The CPU raster path is
  the fallback only when WebGL2 is not available (the toolbar's `webgl` option
  is then marked unavailable), or on request: `&renderer=raster` or the
  toolbar select.
- **Status bar** (green bar) shows connection state (live / reconnecting /
  paused), board name, state tag, and last-update time, with a **Pause/Resume**
  toggle. Paused buffers the latest push and applies it on resume. The WS
  reconnects with 0.5 s→8 s exponential backoff.
- **Byte-exact proof:** the follow loop is verified end-to-end by
  `harness/follow-view/e2e.mjs` — see that dir's README. The browser render of
  the WS-delivered bytes is byte-identical to native `pcbui render` of the file
  on disk (same M3 `applyScenario` path, on the raster renderer), for the
  initial board and after `act`, `pcbr`, and raw-rewrite mutations, plus a
  viewport-preservation and a torn-write proof.

The server side (`pcbui serve`) is **std-only** (no tiny_http / tungstenite /
notify / tokio): a hand-rolled `TcpListener` HTTP + RFC-6455 WebSocket (a
concrete `TcpStream` splits cleanly with `try_clone()` for concurrent
broadcast-write vs ping/close-read, which tiny_http's boxed `upgrade()` stream
does not) and a polling file watcher (whole-file agents + temp+rename ⇒ polling
by name is inherently atomic-write-safe; torn/incomplete writes are gated by a
parse check, not timing). Rationale: pcbui must stay lean under a hard
RAM/disk/build-time budget — the follow server adds **zero** external crates.
See `tools/pcbui/src/serve.rs`.

## Type-checking

`npx tsc --noEmit` (tsconfig included; no bundler assumed). Not run in this
container — no tsc installed; the files are plain ES modules with no
build-time magic beyond the `WASM_PKG_URL` dynamic import.

## Multi-tab caveat

The OPFS pool takes exclusive sync-handle locks: a second tab mounting the
same directory gets `busy` errors. Tab coordination (Web Locks, takeover UX)
is host-app responsibility, above this layer.
