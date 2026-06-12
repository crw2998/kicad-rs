/**
 * Main-thread client: owns the worker, the request-id space, and the
 * promise-per-request bookkeeping. UI code talks to this; it never touches
 * postMessage directly.
 */

import {
  FatalMessage,
  PROTOCOL_VERSION,
  ReadyMessage,
  RpcError,
  RpcRequest,
  StorageTier,
  WorkerToMain,
} from "./protocol.js";

export interface CallOptions {
  /** ArrayBuffers inside params to move (not copy) into the worker. */
  transfer?: Transferable[];
  /** Reject the call after this many ms (the worker keeps running; the
   * engine is synchronous and cannot be safely interrupted mid-call). */
  timeoutMs?: number;
}

export class RpcCallError extends Error {
  constructor(public readonly rpc: RpcError) {
    super(`${rpc.code}: ${rpc.message}`);
    this.name = "RpcCallError";
  }
}

type Pending = {
  resolve: (v: unknown) => void;
  reject: (e: Error) => void;
  timer?: ReturnType<typeof setTimeout>;
};

export class KicadClient {
  private worker: Worker;
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private listeners = new Map<string, Set<(payload: unknown) => void>>();
  private readyResolve!: (r: ReadyMessage) => void;
  private readyReject!: (e: Error) => void;

  /** Resolves once the worker has instantiated wasm and mounted storage. */
  readonly ready: Promise<ReadyMessage>;

  /** Storage tier the worker ended up on (after `ready`). */
  storage: StorageTier | null = null;

  /**
   * @param workerUrl URL of the bundled worker entry (worker.ts). Must be a
   *   module worker: `new KicadClient(new URL("./worker.js", import.meta.url))`
   */
  constructor(workerUrl: URL | string) {
    this.worker = new Worker(workerUrl, { type: "module", name: "kicad-engine" });
    this.ready = new Promise<ReadyMessage>((res, rej) => {
      this.readyResolve = res;
      this.readyReject = rej;
    });
    this.worker.onmessage = (ev: MessageEvent<WorkerToMain>) => this.onMessage(ev.data);
    this.worker.onerror = (ev: ErrorEvent) => {
      const err = new Error(`worker error: ${ev.message}`);
      this.readyReject(err);
      this.failAll(err);
    };
  }

  /** Invoke a kicad-wasm method (see kicad-wasm's TS definitions). */
  call<T = unknown>(method: string, params: unknown = null, opts: CallOptions = {}): Promise<T> {
    const id = this.nextId++;
    const req: RpcRequest = { kind: "req", id, method, params };
    return new Promise<T>((resolve, reject) => {
      const entry: Pending = {
        resolve: resolve as (v: unknown) => void,
        reject,
      };
      if (opts.timeoutMs !== undefined) {
        entry.timer = setTimeout(() => {
          this.pending.delete(id);
          reject(new Error(`rpc ${method} (#${id}) timed out after ${opts.timeoutMs}ms`));
        }, opts.timeoutMs);
      }
      this.pending.set(id, entry);
      this.worker.postMessage(req, opts.transfer ?? []);
    });
  }

  /** Subscribe to worker events ("log", "progress", ...). Returns unsubscribe. */
  on(topic: string, handler: (payload: unknown) => void): () => void {
    let set = this.listeners.get(topic);
    if (!set) {
      set = new Set();
      this.listeners.set(topic, set);
    }
    set.add(handler);
    return () => set.delete(handler);
  }

  /** Terminate the worker. In the IndexedDB tier, call
   * `await client.call("storage.flush")` first if you need durability. */
  dispose(): void {
    this.worker.terminate();
    this.failAll(new Error("client disposed"));
  }

  private onMessage(msg: WorkerToMain): void {
    switch (msg.kind) {
      case "ready": {
        if (msg.protocolVersion !== PROTOCOL_VERSION) {
          this.readyReject(
            new Error(
              `protocol mismatch: worker=${msg.protocolVersion} client=${PROTOCOL_VERSION}`,
            ),
          );
          return;
        }
        this.storage = msg.storage;
        this.readyResolve(msg);
        return;
      }
      case "fatal": {
        const err = new RpcCallError((msg as FatalMessage).error);
        this.readyReject(err);
        this.failAll(err);
        return;
      }
      case "res": {
        const entry = this.pending.get(msg.id);
        if (!entry) return; // late reply after timeout — drop
        this.pending.delete(msg.id);
        if (entry.timer !== undefined) clearTimeout(entry.timer);
        if (msg.ok) entry.resolve(msg.result);
        else entry.reject(new RpcCallError(msg.error));
        return;
      }
      case "evt": {
        const set = this.listeners.get(msg.topic);
        if (set) for (const h of set) h(msg.payload);
        return;
      }
    }
  }

  private failAll(err: Error): void {
    for (const [, entry] of this.pending) {
      if (entry.timer !== undefined) clearTimeout(entry.timer);
      entry.reject(err);
    }
    this.pending.clear();
  }
}
