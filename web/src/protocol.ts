/**
 * Main-thread <-> worker RPC protocol (envelope layer).
 *
 * This layer is deliberately METHOD-AGNOSTIC: it moves opaque
 * `method`/`params`/`result` values and owns ids, errors, events and
 * transferables. The concrete method set (the kiapi-shaped API) is defined
 * by crates/kicad-wasm and its TypeScript definitions; see
 * docs/wasm-architecture.md ("Seam contract").
 *
 * Conventions:
 * - ids are positive, monotonically increasing, assigned by the client;
 * - exactly one RpcResponse per RpcRequest, matched by id;
 * - events (progress, logs) are unsolicited worker->main messages;
 * - binary payloads (board bytes, plot outputs) travel as ArrayBuffers in
 *   params/result and SHOULD be listed as transferables by the sender
 *   (zero-copy move; see KicadClient.call and the worker's respond()).
 */

export const PROTOCOL_VERSION = 1;

// ---------------------------------------------------------------- requests

export interface RpcRequest {
  kind: "req";
  id: number;
  /** Method name, namespaced by the kicad-wasm API (e.g. "board.open"). */
  method: string;
  /** Structured-cloneable parameters (kicad-wasm defines the shapes). */
  params: unknown;
}

// --------------------------------------------------------------- responses

/** Error codes: VFS kinds surface verbatim (see kicad-vfs VfsErrorKind). */
export type RpcErrorCode =
  | "not_found"
  | "already_exists"
  | "not_a_directory"
  | "is_a_directory"
  | "directory_not_empty"
  | "invalid_path"
  | "invalid_utf8"
  | "busy"
  | "no_space"
  | "unsupported"
  | "io"
  // engine/protocol level:
  | "parse_error"
  | "bad_method"
  | "bad_params"
  | "internal"
  | "not_ready";

export interface RpcError {
  code: RpcErrorCode;
  message: string;
  /** Optional structured detail (e.g. VFS op + path). */
  data?: unknown;
}

export interface RpcOk {
  kind: "res";
  id: number;
  ok: true;
  result: unknown;
}

export interface RpcErr {
  kind: "res";
  id: number;
  ok: false;
  error: RpcError;
}

export type RpcResponse = RpcOk | RpcErr;

// ------------------------------------------------------------------ events

export interface RpcEvent {
  kind: "evt";
  /** e.g. "log", "progress", "storage.flushed", "storage.warning" */
  topic: string;
  payload: unknown;
}

// -------------------------------------------------------------- handshake

export type StorageTier = "opfs" | "idb" | "memory";

/** First message the worker posts once the wasm module + storage are up. */
export interface ReadyMessage {
  kind: "ready";
  protocolVersion: number;
  /** Which storage tier was mounted (after capability detection). */
  storage: StorageTier;
  /** Whether this worker can get a WebGL2 context on an `OffscreenCanvas` —
   * what the viewer's `webgl` renderer needs; without it hosts use `raster`. */
  webgl2: boolean;
  /** Mount-time self-heal/compat warnings, for the host app's console. */
  warnings: string[];
}

/** Posted instead of `ready` if bootstrap failed. */
export interface FatalMessage {
  kind: "fatal";
  error: RpcError;
}

export type MainToWorker = RpcRequest;
export type WorkerToMain = RpcResponse | RpcEvent | ReadyMessage | FatalMessage;

// ----------------------------------------------------- storage data shapes

/**
 * Snapshot entry (IndexedDB tier, mount time): one filesystem node.
 * Mirrors kicad-vfs MemFs::SnapshotEntry.
 */
export interface SnapshotEntry {
  /** Canonical VFS path ("/proj/x.kicad_pcb"). */
  path: string;
  kind: "file" | "dir";
  /** File bytes; absent for dirs. */
  data?: ArrayBuffer;
  /** Milliseconds since epoch (or MemFs logical clock). */
  mtimeMs?: number;
}

/**
 * Dirty record drained from the wasm side after each call (IndexedDB tier,
 * write-behind flush). Mirrors kicad-vfs MemFs::DirtyEntry, with file bytes
 * attached by the bindings layer so the flusher needs no second round-trip.
 */
export interface DirtyChange {
  path: string;
  kind: "put-file" | "put-dir" | "delete";
  /** Present iff kind === "put-file". */
  data?: ArrayBuffer;
  mtimeMs?: number;
}
