/**
 * Worker bootstrap: instantiates the kicad-wasm module, mounts storage
 * (OPFS preferred, IndexedDB fallback), probes for WebGL2 (the viewer's
 * default renderer), and runs the RPC dispatch loop.
 *
 * Thread topology and the storage decisions are documented in
 * docs/wasm-architecture.md. In short: the engine is synchronous, so it
 * lives here, off the main thread; OPFS sync access handles make its IO
 * truly synchronous; the IndexedDB tier instead snapshots into the
 * wasm-side MemFs at mount and write-behind-flushes after every call.
 *
 * SEAM (what this scaffolding expects crates/kicad-wasm to export — the
 * authoritative list lives in docs/wasm-architecture.md "Seam contract";
 * names are negotiable, the worker centralizes them in `Seam` below):
 *
 *   init(module_or_path?)                       wasm-bindgen init (default export)
 *   Session                                     kiapi entry class (one method per RPC verb)
 *   Session.mounted(): Session                  build a Session over the mounted VFS
 *   vfs_mount_opfs(dir: FileSystemDirectoryHandle, spares: number): Promise<void>
 *   vfs_opfs_spare_count(): number
 *   vfs_opfs_top_up(target: number): Promise<number>
 *   vfs_opfs_take_warnings(): string[]
 *   vfs_mount_memory(entries: SnapshotEntry[]): void
 *   vfs_take_dirty(): DirtyChange[]             (MemFs log + file bytes)
 *
 * The bindings ship a `Session` class (not a free `dispatch`), so the worker
 * builds one with `Session.mounted()` after mounting storage and routes each
 * RPC method to it (`session[method](...params)`). This adapter is the single
 * place the seam shape is pinned (docs/wasm-architecture.md §7).
 */

import {
  DirtyChange,
  FatalMessage,
  PROTOCOL_VERSION,
  ReadyMessage,
  RpcErrorCode,
  RpcEvent,
  RpcRequest,
  RpcResponse,
  SnapshotEntry,
  StorageTier,
} from "./protocol.js";
import * as idb from "./storage/idb.js";

// ---------------------------------------------------------------- seam ----

/** A constructed kiapi entry object: one method per RPC verb. */
interface Session {
  [method: string]: (...args: unknown[]) => unknown;
}

/** Expected kicad-wasm module surface (see header comment). */
interface Seam {
  Session: { mounted(): Session };
  vfs_mount_opfs(dir: FileSystemDirectoryHandle, spares: number): Promise<void>;
  vfs_opfs_spare_count(): number;
  vfs_opfs_top_up(target: number): Promise<number>;
  vfs_opfs_take_warnings(): string[];
  vfs_mount_memory(entries: SnapshotEntry[]): void;
  vfs_take_dirty(): DirtyChange[];
}

/**
 * Where the wasm-bindgen pkg lands (bindings agent / bundler decides; kept
 * in one place so it is trivial to update).
 */
const WASM_PKG_URL = "../pkg/kicad_wasm.js";

/** OPFS subdirectory all KiCad storage lives under. */
const OPFS_ROOT_DIR = "kicad";
/** Spare-handle pool target / refill threshold (see kicad-vfs opfs.rs). */
const SPARE_TARGET = 64;
const SPARE_LOW_WATER = 16;

// ------------------------------------------------------------- bootstrap --

type Storage =
  | { tier: "opfs"; afterCall(): Promise<void> }
  | { tier: "idb"; db: IDBDatabase; afterCall(): Promise<void> }
  | { tier: "memory"; afterCall(): Promise<void> };

let seam: Seam | null = null;
let session: Session | null = null;
let storage: Storage | null = null;
const queue: RpcRequest[] = [];
let processing = false;

function post(msg: RpcResponse | RpcEvent | ReadyMessage | FatalMessage, transfer?: Transferable[]): void {
  postMessage(msg, transfer ?? []);
}

function event(topic: string, payload: unknown): void {
  post({ kind: "evt", topic, payload });
}

/** OPFS-with-sync-handles capability check (must run inside a worker). */
async function detectOpfs(): Promise<FileSystemDirectoryHandle | null> {
  try {
    if (!("storage" in navigator) || !navigator.storage?.getDirectory) return null;
    const root = await navigator.storage.getDirectory();
    // Sync access handles are the actual requirement (Safari shipped
    // getDirectory before createSyncAccessHandle).
    const probe = await root.getFileHandle(".kicad-probe", { create: true });
    if (typeof probe.createSyncAccessHandle !== "function") return null;
    const h = await probe.createSyncAccessHandle();
    h.close();
    await root.removeEntry(".kicad-probe");
    return root;
  } catch {
    return null;
  }
}

/**
 * WebGL2-on-`OffscreenCanvas` capability check (must run inside a worker: this
 * is where kicad-wasm creates the viewer's GL context). Asks for the same
 * context as `build_glow` (crates/kicad-wasm/src/view/mod.rs).
 */
function detectWebgl2(): boolean {
  try {
    if (typeof OffscreenCanvas === "undefined") return false;
    const gl = new OffscreenCanvas(1, 1).getContext("webgl2", {
      alpha: false,
      antialias: false,
      depth: true,
      stencil: true,
      preserveDrawingBuffer: true,
    });
    if (!gl || gl.isContextLost()) return false;
    // Hand the probe context straight back: browsers cap live GL contexts.
    gl.getExtension("WEBGL_lose_context")?.loseContext();
    return true;
  } catch {
    return false;
  }
}

async function mountStorage(s: Seam): Promise<{ storage: Storage; tier: StorageTier; warnings: string[] }> {
  const warnings: string[] = [];

  const opfsRoot = await detectOpfs();
  if (opfsRoot && typeof s.vfs_mount_opfs === "function") {
    const dir = await opfsRoot.getDirectoryHandle(OPFS_ROOT_DIR, { create: true });
    await s.vfs_mount_opfs(dir, SPARE_TARGET);
    warnings.push(...(s.vfs_opfs_take_warnings?.() ?? []));
    return {
      tier: "opfs",
      warnings,
      storage: {
        tier: "opfs",
        // Refill the spare-handle pool between calls so synchronous
        // file creation never starves mid-call.
        async afterCall() {
          if (s.vfs_opfs_spare_count() < SPARE_LOW_WATER) {
            await s.vfs_opfs_top_up(SPARE_TARGET);
          }
        },
      },
    };
  }

  if (typeof indexedDB !== "undefined" && typeof s.vfs_mount_memory === "function") {
    if (opfsRoot) warnings.push("OPFS present but unusable; using IndexedDB tier");
    const db = await idb.openDb();
    const entries = await idb.loadAll(db);
    s.vfs_mount_memory(entries);
    return {
      tier: "idb",
      warnings,
      storage: {
        tier: "idb",
        db,
        // Write-behind: drain the MemFs dirty log, one IDB transaction.
        async afterCall() {
          const dirty = s.vfs_take_dirty();
          if (dirty.length > 0) {
            await idb.applyDirty(db, dirty);
            event("storage.flushed", { changes: dirty.length });
          }
        },
      },
    };
  }

  // Last resort (e.g. severely sandboxed context): volatile memory.
  warnings.push("no persistent storage available; running in-memory only");
  if (typeof s.vfs_mount_memory === "function") s.vfs_mount_memory([]);
  return {
    tier: "memory",
    warnings,
    storage: { tier: "memory", async afterCall() {} },
  };
}

async function boot(): Promise<void> {
  try {
    // Dynamic import keeps the worker file valid before the pkg exists and
    // lets bundlers rewrite the specifier.
    const mod = await import(/* @vite-ignore */ WASM_PKG_URL);
    if (typeof mod.default === "function") {
      await mod.default(); // wasm-bindgen init
    }
    seam = mod as unknown as Seam;
    if (!seam.Session || typeof seam.Session.mounted !== "function") {
      throw new Error("kicad-wasm pkg loaded but exports no Session.mounted() (bindings not built yet?)");
    }
    const mounted = await mountStorage(seam);
    storage = mounted.storage;
    // Build the kiapi session over the VFS we just mounted.
    session = seam.Session.mounted();
    const ready: ReadyMessage = {
      kind: "ready",
      protocolVersion: PROTOCOL_VERSION,
      storage: mounted.tier,
      webgl2: detectWebgl2(),
      warnings: mounted.warnings,
    };
    post(ready);
    void pump();
  } catch (e) {
    post({
      kind: "fatal",
      error: { code: "internal", message: e instanceof Error ? e.message : String(e) },
    });
  }
}

// -------------------------------------------------------------- dispatch --

const VFS_CODES: ReadonlySet<string> = new Set([
  "not_found", "already_exists", "not_a_directory", "is_a_directory",
  "directory_not_empty", "invalid_path", "invalid_utf8", "busy", "no_space",
  "unsupported", "io", "parse_error", "bad_method", "bad_params",
]);

function toRpcError(e: unknown): { code: RpcErrorCode; message: string; data?: unknown } {
  // kicad-wasm throws structured errors: VFS errors carry a `{ code, message }`
  // whose code is in VFS_CODES; the ApiError type carries `{ kind, message,
  // detail }`. Preserve the message in both cases (previously an ApiError's
  // `kind` did not match `code`, so its message was lost as "[object Object]").
  if (typeof e === "object" && e !== null && "message" in e) {
    const o = e as { code?: string; kind?: string; message?: unknown; data?: unknown; detail?: unknown };
    if (typeof o.code === "string" && VFS_CODES.has(o.code)) {
      return { code: o.code as RpcErrorCode, message: String(o.message), data: o.data };
    }
    if (typeof o.message === "string") {
      const msg = o.kind ? `${o.kind}: ${o.message}` : o.message;
      return { code: "internal", message: msg, data: o.data ?? o.detail };
    }
  }
  return { code: "internal", message: e instanceof Error ? e.message : String(e) };
}

/** Collect ArrayBuffers in a result so replies move, not copy. */
function collectTransferables(value: unknown, out: Transferable[] = []): Transferable[] {
  if (value instanceof ArrayBuffer) out.push(value);
  else if (ArrayBuffer.isView(value)) out.push(value.buffer);
  else if (Array.isArray(value)) for (const v of value) collectTransferables(v, out);
  else if (typeof value === "object" && value !== null) {
    for (const v of Object.values(value)) collectTransferables(v, out);
  }
  return out;
}

/**
 * Requests are processed strictly in order. The engine call itself is
 * synchronous (that is the whole point of this architecture); only the
 * after-call storage flush awaits.
 */
async function pump(): Promise<void> {
  if (processing) return;
  processing = true;
  try {
    while (queue.length > 0) {
      const req = queue.shift()!;
      let res: RpcResponse;
      let transfer: Transferable[] = [];
      try {
        // One method per RPC verb on the Session (sync engine call). params is
        // the positional argument array for that method.
        const fn = session![req.method];
        if (typeof fn !== "function") {
          throw { code: "bad_method", message: `unknown method: ${req.method}` };
        }
        const args = Array.isArray(req.params) ? req.params : [req.params];
        const result = fn.apply(session, args);
        transfer = collectTransferables(result);
        res = { kind: "res", id: req.id, ok: true, result };
      } catch (e) {
        res = { kind: "res", id: req.id, ok: false, error: toRpcError(e) };
      }
      // Persist before replying: a resolved save promise means "durable in
      // this tier" (OPFS: already flushed synchronously; IDB: tx committed).
      try {
        await storage!.afterCall();
      } catch (e) {
        event("storage.warning", `write-behind flush failed: ${e instanceof Error ? e.message : e}`);
      }
      post(res, transfer);
    }
  } finally {
    processing = false;
  }
}

onmessage = (ev: MessageEvent<RpcRequest>) => {
  const msg = ev.data;
  if (!msg || msg.kind !== "req") return;
  if (!seam || !session || !storage) {
    post({
      kind: "res", id: msg.id, ok: false,
      error: { code: "not_ready", message: "worker still booting (await client.ready)" },
    });
    return;
  }
  queue.push(msg);
  void pump();
};

void boot();
