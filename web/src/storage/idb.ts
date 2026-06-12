/**
 * IndexedDB store for the fallback tier (no usable OPFS sync handles).
 *
 * Strategy (decision + alternatives in docs/wasm-architecture.md):
 *   snapshot-in at mount  -> engine runs sync against wasm-side MemFs
 *   write-behind flush    -> after each RPC the worker drains the MemFs
 *                            dirty log and applies it here in ONE readwrite
 *                            transaction (atomic per flush).
 *
 * Schema: db "kicad-vfs" v1, object store "files", keyPath "path".
 * One record per filesystem node:
 *   { path: "/proj/x.kicad_pcb", kind: "file", data: ArrayBuffer, mtimeMs }
 *   { path: "/proj",            kind: "dir" }
 *
 * The flat path-keyed layout mirrors the VFS's canonical-path namespace, so
 * a record's key is exactly the VfsPath string and dirty records map 1:1 to
 * put()/delete() calls.
 */

import { DirtyChange, SnapshotEntry } from "../protocol.js";

const DB_NAME = "kicad-vfs";
const DB_VERSION = 1;
const STORE = "files";

function req<T>(r: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    r.onsuccess = () => resolve(r.result);
    r.onerror = () => reject(r.error ?? new Error("IndexedDB request failed"));
  });
}

export async function openDb(): Promise<IDBDatabase> {
  const open = indexedDB.open(DB_NAME, DB_VERSION);
  open.onupgradeneeded = () => {
    const db = open.result;
    if (!db.objectStoreNames.contains(STORE)) {
      db.createObjectStore(STORE, { keyPath: "path" });
    }
  };
  return req(open as unknown as IDBRequest<IDBDatabase>);
}

interface FileRecord {
  path: string;
  kind: "file" | "dir";
  data?: ArrayBuffer;
  mtimeMs?: number;
}

/** Snapshot-in: read every node (mount time). */
export async function loadAll(db: IDBDatabase): Promise<SnapshotEntry[]> {
  const store = db.transaction(STORE, "readonly").objectStore(STORE);
  const records = (await req(store.getAll())) as FileRecord[];
  return records.map((r) => ({
    path: r.path,
    kind: r.kind,
    data: r.data,
    mtimeMs: r.mtimeMs,
  }));
}

/**
 * Write-behind flush: apply one drained dirty log atomically.
 * Resolves when the transaction commits (durability point of this tier).
 */
export function applyDirty(db: IDBDatabase, changes: DirtyChange[]): Promise<void> {
  if (changes.length === 0) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, "readwrite");
    const store = tx.objectStore(STORE);
    for (const c of changes) {
      switch (c.kind) {
        case "put-file":
          store.put({ path: c.path, kind: "file", data: c.data, mtimeMs: c.mtimeMs });
          break;
        case "put-dir":
          store.put({ path: c.path, kind: "dir" });
          break;
        case "delete":
          store.delete(c.path);
          break;
      }
    }
    tx.oncomplete = () => resolve();
    tx.onabort = () => reject(tx.error ?? new Error("IndexedDB flush aborted"));
    tx.onerror = () => reject(tx.error ?? new Error("IndexedDB flush failed"));
  });
}
