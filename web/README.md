# web/ — browser worker scaffolding (Phase 5)

Scaffolding + protocol definition for running the kicad-rs engine in a
browser. **Not a polished app** — the architecture document is
[`docs/wasm-architecture.md`](../docs/wasm-architecture.md); read that first.

## Layout

| file | role |
|---|---|
| `src/protocol.ts` | main↔worker RPC envelope (ids, errors, events, transferables) + storage data shapes shared with kicad-vfs |
| `src/client.ts` | main-thread `KicadClient`: spawns the worker, promise-per-request, event subscription |
| `src/worker.ts` | worker bootstrap: wasm init, storage detection/mount (OPFS → IndexedDB → memory), in-order dispatch loop, write-behind flush + OPFS pool top-up after each call |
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

## Type-checking

`npx tsc --noEmit` (tsconfig included; no bundler assumed). Not run in this
container — no tsc installed; the files are plain ES modules with no
build-time magic beyond the `WASM_PKG_URL` dynamic import.

## Multi-tab caveat

The OPFS pool takes exclusive sync-handle locks: a second tab mounting the
same directory gets `busy` errors. Tab coordination (Web Locks, takeover UX)
is host-app responsibility, above this layer.
