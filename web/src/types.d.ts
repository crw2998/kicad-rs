/**
 * Ambient declarations for APIs not (or not uniformly) present in TS's
 * standard libs, kept here so the rest of the scaffolding typechecks with a
 * plain ES2022+DOM tsconfig. They double as documentation of exactly which
 * platform surface the storage layer touches.
 */

// --- OPFS synchronous access (worker-only) --------------------------------

interface FileSystemReadWriteOptions {
  at?: number;
}

/** Worker-only sync handle; the heart of the OPFS tier (see kicad-vfs opfs.rs). */
interface FileSystemSyncAccessHandle {
  read(buffer: ArrayBufferView | ArrayBuffer, options?: FileSystemReadWriteOptions): number;
  write(buffer: ArrayBufferView | ArrayBuffer, options?: FileSystemReadWriteOptions): number;
  getSize(): number;
  truncate(newSize: number): void;
  flush(): void;
  close(): void;
}

interface FileSystemFileHandle {
  createSyncAccessHandle(): Promise<FileSystemSyncAccessHandle>;
}

// --- worker global surface the bootstrap uses ------------------------------

declare function postMessage(message: unknown, transfer?: Transferable[]): void;
