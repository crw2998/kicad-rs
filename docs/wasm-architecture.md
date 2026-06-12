# WASM architecture: VFS + worker topology (Phase 5, agent 2)

Owner of record: `crates/kicad-vfs`, `web/`, this document.
Companion documents: `docs/wasm-io-audit.md` (agent 1 — every OS-IO
touchpoint in the engine crates), `docs/wasm-api-design.md` (agent 3 — the
kiapi-shaped API surface in `crates/kicad-wasm`). Reconciliation with both is
in §7 and §8.

---

## 1. The problem in one paragraph

The ported engine (~25 crates) is **synchronous** Rust written against
`std::fs`-style IO: it reads whole files it discovers mid-call (hierarchical
schematics pull in sub-sheets found *during* parsing; ERC/netlist consult
sym-lib-tables; settings load `.kicad_pro`) and saves with KiCad's
temp+rename pattern. The browser's persistent stores are: **OPFS**, whose
`FileSystemSyncAccessHandle` offers true synchronous read/write — but only
inside a dedicated worker, and only after *async* handle acquisition; and
**IndexedDB**, which is async-only. The architecture must give the sync
engine a sync filesystem on both, without rewriting the engine.

## 2. Topology

```
┌────────────────────────── main thread (UI) ──────────────────────────┐
│  app code ──► KicadClient (web/src/client.ts)                        │
│               • request ids, promise map, events, transferables      │
└──────────────────────────────┬────────────────────────────────────---┘
                postMessage (RpcRequest/RpcResponse/RpcEvent,
                ArrayBuffers moved as transferables)
┌──────────────────────────────▼──────────────────────────────────────┐
│  Web Worker "kicad-engine" (web/src/worker.ts)   — ONE per session   │
│                                                                      │
│   async shell (JS):                 sync core (wasm):                │
│   • boot: wasm init, storage mount  • kicad-wasm Session/dispatch    │
│   • in-order RPC pump               • engine crates (sync, CPU)      │
│   • after each call:                • kicad-vfs Vfs trait            │
│       OPFS tier: top up handle pool      ├─ OpfsFs (pool of sync     │
│       IDB  tier: drain dirty log,        │   access handles)         │
│         one IndexedDB transaction        └─ MemFs (IDB/Node/tests)   │
└──────────────┬───────────────────────────────┬──────────────────────┘
               │ sync read/write/flush         │ async (mount, top-up,
               ▼                               ▼  write-behind flush)
        OPFS  opfs:/kicad/pool/{m,f0,f1,…}   IndexedDB  kicad-vfs/files
        (primary tier)                        (fallback tier)
```

- **One worker = one engine instance = one mounted VFS** (matches
  wasm-api-design A3: one `Session` per worker). Parallelism, if ever
  needed, is a worker *pool* with disjoint OPFS subdirectories — not
  threads inside a worker (see §9 for the rayon caveat).
- The main thread never touches storage or wasm; it only speaks the RPC
  envelope (`web/src/protocol.ts`).
- Requests are processed strictly in order; the engine call itself is
  synchronous and blocks the worker (that is the point — long DRC/fill runs
  keep the UI thread free).
- A reply is posted only **after** the post-call persistence step, so a
  resolved save promise means "durable in the current tier".

## 3. Why sync-IO-in-a-worker (and not anything else)

Rejected alternatives for the *engine* IO model:

1. **Asyncify/JSPI rewrite** (make the engine async): touches every IO call
   site in ~25 verified crates and invalidates Phase 1–4 oracle results;
   JSPI is still not universal. Rejected.
2. **Main-thread proxy for all IO + `Atomics.wait`** (engine worker blocks
   on a SharedArrayBuffer while the main thread does async IO): requires
   COOP/COEP everywhere, serializes every read through two thread hops,
   and the main thread may not block — wake latency lands on each of the
   thousands of small reads a library scan does. Rejected as the *primary*
   path (see §5 for why it's also rejected as the IDB fallback).
3. **Sync IO in a worker via OPFS sync access handles** — the platform's
   intended solution (it's why `createSyncAccessHandle` exists, and the
   approach proven by wa-sqlite/emscripten's OPFS backends). Chosen.

The remaining wrinkle is that OPFS *metadata* ops (open/create/enumerate)
are async-only; §4 shows how the pool design confines them to mount time.

## 4. Primary tier: OPFS handle-pool backend (`kicad-vfs::OpfsFs`)

Full design narrative in `crates/kicad-vfs/src/opfs.rs` (module docs).
Summary:

- At mount (async, worker boot): open a sync access handle for the
  **manifest** (`pool/m`, doubles as the exclusive lock), one per **mapped
  file** (`pool/f<id>`), and a configurable number of **spares**
  (default 64) — empty pool files with handles already open.
- The logical namespace (canonical path → pool id, dirs, mtimes) lives in
  the manifest, rewritten+flushed after every metadata mutation. The
  directory *tree* is therefore pure in-Rust data (`FsTree`, shared with
  MemFs — identical semantics by construction): `read_dir`, `rename`,
  `create_dir_all` never touch JS.
- Creating a file mid-engine-call = pop a spare (sync). Deleting = truncate
  the handle and return it as a spare (capacity comes straight back).
  The worker tops the pool back up between RPCs (`top_up_spares`); a burst
  exhausting 64 spares mid-call fails clean with `no_space`.
- Crash consistency: data flush *then* manifest flush; `atomic_write`
  (temp + rename) makes saves all-or-nothing because the destination's
  manifest entry only flips in the rename. Orphan pool files are reused by
  id; stale lengths are healed at mount from `getSize()`.
- Trade-off accepted: the OPFS directory layout is a flat pool, not a
  human-readable mirror of the project tree. Mirroring real names would
  require async `getFileHandle` at file-creation time — exactly what the
  engine cannot do. Export/import for interop is an API-level feature
  (snapshot out of the VFS), not a storage-layout constraint.

## 5. Fallback tier: IndexedDB via snapshot-in / write-behind (decision)

When sync access handles are unavailable (older Safari, odd embeddings —
the worker *probes* by actually opening one, `web/src/worker.ts
detectOpfs()`), storage falls back to IndexedDB. IDB is async-only, so some
adapter must bridge it to the sync engine. **Chosen: snapshot-in /
write-behind-out over `MemFs`.**

- Mount: read every record of object store `kicad-vfs/files` (flat
  canonical-path keys, same namespace as the VFS) into the wasm-side
  `MemFs`. Engine runs fully sync against memory.
- After every RPC: drain `MemFs`'s **coalesced dirty log** (one final-state
  record per touched path — exactly IDB `put`/`delete` shaped) and apply it
  in **one IndexedDB transaction**. The RPC reply waits for the commit, so
  "save returned" still means "persisted" even in the fallback tier.
- Cost: project working set lives in RAM twice-ish (MemFs + parsed models).
  KiCad projects are tens of MB (the 85 MB jetson board is the corpus
  outlier); acceptable for a *fallback* tier on the hardware that tier
  serves.

Rejected alternatives:

1. **Main-thread (or second-worker) IDB proxy + SharedArrayBuffer +
   `Atomics.wait`** — sync semantics per-operation, no snapshot RAM cost.
   Rejected because: (a) it drags COOP/COEP into the *fallback* path — the
   tier that exists precisely for less-capable/less-configurable
   environments; (b) per-op round-trip + structured-clone latency on the
   many-small-reads pattern (library scans); (c) two more moving parts
   (proxy worker, shared ring buffer protocol) in the least-tested tier.
   If wasm threads land later (§9), COOP/COEP is paid anyway and this
   becomes a viable *optimization*, but write-behind already covers
   correctness.
2. **Full async boundary at the API layer** (engine returns
   futures/continuations when IO is needed): engine rewrite; rejected for
   the same reason as §3-1.
3. **Snapshot-in / snapshot-out** (flush the whole FS at session end): the
   simplest correct option, but a tab kill loses the entire session and a
   "save" RPC returning wouldn't mean durable. Write-behind costs only the
   dirty-log bookkeeping (already needed for differential testing) and
   shrinks the loss window to "since last RPC".

**COOP/COEP: not required** by either tier as designed. Documented in
`web/README.md`; only the optional rayon work (§9) would introduce it.

## 6. The VFS contract (`crates/kicad-vfs`)

### 6.1 Trait surface (sync, object-safe, `&self`)

```rust
trait Vfs {
    fn metadata(&self, p: &VfsPath) -> VfsResult<Metadata>;        // kind, len, mtime_ms
    fn read(&self, p: &VfsPath) -> VfsResult<Vec<u8>>;
    fn write(&self, p: &VfsPath, data: &[u8]) -> VfsResult<()>;    // parent must exist
    fn read_dir(&self, p: &VfsPath) -> VfsResult<Vec<DirEntry>>;   // SORTED by name
    fn create_dir_all(&self, p: &VfsPath) -> VfsResult<()>;
    fn remove_file / remove_dir / remove_dir_all(&self, p) -> VfsResult<()>;
    fn rename(&self, from: &VfsPath, to: &VfsPath) -> VfsResult<()>; // POSIX rename(2)
    fn flush(&self) -> VfsResult<()>;                              // durability barrier
    // provided: read_to_string, exists, is_file, is_dir,
    //           atomic_write (KiCad's temp+rename save pattern)
}
// holding it:
type VfsHandle = Arc<dyn Vfs + Send + Sync>;  // native
type VfsHandle = Rc<dyn Vfs>;                 // wasm32 (OpfsFs is !Send)
```

Whole-file granularity only (every IO site in the audit reads/writes
complete files); no seek/stream handles in v1 — OPFS positioned IO exists
if that ever changes. `read_dir` is deliberately sorted (std::fs is
unordered) so corpus runs and the differential harness are reproducible.

### 6.2 Path semantics (`VfsPath`)

Absolute, `/`-separated, UTF-8, lexically normalized at construction:
`//`→`/`, `.` dropped, `..` resolved **and clamped at the root** (no
symlinks exist in any backend, so lexical resolution is exact; native
backend is rooted chroot-style so clamping doubles as escape-proofing).
Case-sensitive; backslash is an ordinary character; relative input only via
`join` against an explicit base (absolute `rel` replaces the base,
`Path::join` rule). Canonical form is byte-wise `Eq`/`Ord` — backends key
BTreeMaps on it directly. Pinned by proptests (idempotence, independent
oracle, root-escape impossibility, parent/file_name round-trip).

### 6.3 Error model

`VfsError { kind, op, path, msg }` with `VfsErrorKind` mirroring
`std::io::ErrorKind` semantics (`NotFound`, `IsADirectory`,
`DirectoryNotEmpty`, `Busy`, `NoSpace`, …). Mappings: io::ErrorKind ↔ kinds
(native), DOMException names → kinds (OPFS: `NotFoundError`→NotFound,
`NoModificationAllowedError`→Busy, `QuotaExceededError`→NoSpace, …),
`From<VfsError> for std::io::Error` for adapted engine code. The same kind
strings surface as RPC error codes (`web/src/protocol.ts`).

### 6.4 Backends and their verification story

| backend | verification |
|---|---|
| `NativeFs` (rooted std::fs) | is itself the semantic oracle: the contract suite (17 tests) runs identically against it and MemFs |
| `MemFs` | same suite + dirty-log/snapshot tests (IDB adapter contract) |
| `OpfsFs` | shares `FsTree` with MemFs (tree semantics pinned transitively); JS boundary is 6 call shapes, enumerated in its module docs; compiles+clippy-clean under wasm32; runtime verification needs a browser and lands later in the phase |

### 6.5 Atomic save

`atomic_write(path, data)`: write `.{name}.{nonce}.tmp` sibling → `rename`
over destination (replace-on-rename is the POSIX/`FsTree` contract),
best-effort temp cleanup on failure. Mirrors KiCad's save flow
(`pcbnew/files.cpp` temp+`wxRenameFile`). On OPFS the rename is a manifest
flip after the temp's data flush — crash-atomic per §4.

## 7. Seam contract for `crates/kicad-wasm` (bindings agents 3/4)

Reconciliation with `docs/wasm-api-design.md` §0 assumptions:

- **A1 (sync path-keyed VFS)** — holds. Trait above is a superset of the
  assumed `read/write/exists + listing`.
- **A2 (paths are VFS-relative UTF-8 strings)** — holds with one rule: the
  adapter resolves incoming strings as `VfsPath::root().join(s)`, which
  accepts both `"board.kicad_pcb"` (relative → `/board.kicad_pcb`) and
  absolute `"/proj/board.kicad_pcb"`. Recommended: stage projects under a
  project root dir and pass absolute paths.
- **A3 (one worker, one Session)** — matches §2. Note `OpfsFs` is `!Send`;
  use `kicad_vfs::VfsHandle` (cfg'd `Rc`/`Arc` alias), not a hand-rolled
  `Arc<dyn …>`, on wasm.
- **A4 (sch loader injection)** — endorsed; see open questions Q1.
- **A5 (RPC envelope)** — `web/src/protocol.ts` is that envelope, finalized
  (ids client-assigned, one response per request, events for
  progress/logs, ArrayBuffers as transferables). `worker.ts` maps
  `dispatch(method, params)`; if kicad-wasm ships a `Session` class
  instead, the worker-side adapter is one line
  (`dispatch = (m, p) => session[m](p)`) — the `Seam` interface in
  `worker.ts` is the single place to update.

What the worker scaffolding expects kicad-wasm to export (names negotiable;
`web/src/worker.ts` header has the authoritative TS signatures):

| export | backed by (kicad-vfs API) | tier |
|---|---|---|
| `vfs_mount_opfs(dir: FileSystemDirectoryHandle, spares)` (async) | `OpfsFs::mount(dir, OpfsMountOptions)` | OPFS |
| `vfs_opfs_spare_count()` / `vfs_opfs_top_up(target)` (async) / `vfs_opfs_take_warnings()` | `OpfsFs::{spare_count, top_up_spares, take_warnings}` | OPFS |
| `vfs_mount_memory(entries: SnapshotEntry[])` | `MemFs::new` + `import`/`import_dir` per entry (does NOT dirty) | IDB/Node |
| `vfs_take_dirty(): DirtyChange[]` | `MemFs::take_dirty()`, then `read()` each `PutFile` path to attach bytes (log refers to current state; coalescing guarantees the read succeeds) | IDB/Node |
| `dispatch(method, params)` or `Session` | the kiapi surface (agent 3/4's domain) | all |

The `kicad-wasm::vfs::VfsBackend` stopgap trait (read/write/exists over
`String` errors) is adapter-compatible: `impl VfsBackend for VfsHandle` is
~10 lines. **Recommendation to agent 4:** retire it in favor of
`kicad_vfs::VfsHandle` directly — save flows need `atomic_write`/`rename`,
schematic/library scans need `read_dir`/`metadata`, and `String` errors
drop the error kinds the RPC layer wants to surface (§6.3).

Routing the audited IO sites (`docs/wasm-io-audit.md` table) — preferred
order: (1) call the existing parse-from-bytes / serialize-to-string
variants and do VFS IO in kicad-wasm; (2) where discovery happens
mid-engine-call (sch hierarchy, ERC lib tables, PADS dir scans), inject a
reader closure built from `VfsHandle` (Q1).

## 8. Node differential harness (agent 5)

`MemFs` is the harness backend (Node lacks OPFS):

1. seed: walk native fixtures, `vfs_mount_memory(entries)` (or `import`
   directly in a Rust-side harness) — seeding does not dirty;
2. run the same operation native (`NativeFs` rooted at a tempdir copy) and
   wasm (`MemFs`);
3. compare: `MemFs::export()` (sorted snapshot) vs the native tree —
   byte-equal file sets; `take_dirty()` additionally gives the *write set*
   for sharper assertions (exactly which files an operation touched).

Determinism support: sorted `read_dir` everywhere; MemFs logical-clock
mtimes; `atomic_write` temp names never escape (contract test pins "no
temp litter").

## 9. Threads (agent 6, optional rayon)

If wasm-bindgen-rayon lands: COOP/COEP becomes required (documented in
`web/README.md`), and **VFS calls must stay on the worker's main thread** —
`OpfsFs` is `RefCell`-based and `!Send`/`!Sync` by construction (the type
system enforces it; `VfsHandle` is `Rc` on wasm). Pattern: engines
parallelize pure compute (zone fill, DRC providers) on the rayon pool;
all IO happens before/after, on the dispatching thread. `MemFs` is
`Send+Sync` (Mutex), so the IDB tier tolerates threads if ever needed.

### 9.1 Status: rayon `parallel` feature landed (agent 6)

The optional `parallel` cargo feature now exists on `kicad-zone-filler`
(default **OFF**). What it parallelizes, and the threading contract, native
and wasm:

**What ships parallel.** Only the engine-free, `Sync`-safe loops inside the
zone filler: the O(N²) fill-dependency DAG build
(`build_fill_dag`/`fill_item_dependency`) and the two conditional pad/via
flashing passes (`resolve_conditional_*_flashing`). These read only
`&Board` geometry + connectivity effective shapes (all `Sync`), produce
index-ordered output via `crate::par` (rayon `IndexedParallelIterator::
collect`, no float reduction), and their board mutations are applied
sequentially afterward — so the result is **byte-identical** to the
sequential build (proven by `scripts/check-parallel-determinism.sh`, which
diffs refilled-board serializations of 7 corpus boards off vs on).

**What stays sequential, and why.** The per-zone fill *wave* itself
(`run_fill_waves`/`fill_single_zone`) is NOT parallelized, even though the
C++ runs it on a thread pool. The Rust fill path threads through the shared
DRC engine + `BoardSnapshot`, which are `!Sync` by construction (`Rc`, plus
`RefCell` memoization caches populated *during* the fill). Making that graph
`Sync` means converting ~100 `Rc`/`RefCell` sites across the parity-locked
`kicad-drc` crate (incl. the pcbexpr VM context) to `Arc`/`Mutex` — not a
clean, low-risk win, so it is deferred. **kicad-drc providers are likewise
left sequential** for the same reason (the C++ parallelizes some providers
on the pool; ours share the same `!Sync` snapshot graph). If a future wave
makes `kicad-drc` `Sync`, the wave can be parallelized with no further
filler-side change: every single-fill mutation is already keyed by the
unique `(zone, layer)` pair and applied post-wave.

**wasm32 threading path — and the stable-toolchain conflict.** The
`wasm-bindgen ^0.2.99` requirement of **`wasm-bindgen-rayon` 1.3.0** is
satisfied by the workspace lock's `wasm-bindgen 0.2.123`, so adding it did
**not** disturb the lockfile (only `wasm-bindgen-rayon`, `crossbeam-channel`,
`wasm_sync` were added; no version bumps). The *version* path is clean.

The *build-environment* path is not: wasm-bindgen-rayon `compile_error!`s
unless std itself is built with `+atomics`/`+bulk-memory`, which needs a
**nightly** toolchain plus `-Z build-std` and
`-C target-feature=+atomics,+bulk-memory`. This container is stable-only with
no `rust-src`, and — more importantly — forcing those flags on *every* wasm
build would break the stable `scripts/check-wasm.sh` gate that the rest of
Phase 5 relies on. Per the agent-6 brief ("do not destabilize the lockfile
[or, here, the stable wasm gate] fighting it"), the feature is split:

| Feature | wasm32 effect | Toolchain |
|---|---|---|
| `parallel` | Compiles, but rayon is **not** linked → sequential fallback (byte-identical results, no speedup) | **stable** ✓ |
| `parallel-wasm-threads` (implies `parallel`) | Links `wasm-bindgen-rayon`; real web-worker pool | **nightly + atomics build-std** |

So `cargo check --target wasm32-unknown-unknown -p kicad-zone-filler
--features parallel` **passes on stable** (verified), and the threaded wasm
path is opt-in and compile-gated rather than documented-out: `cargo build
--target wasm32-unknown-unknown -p kicad-zone-filler
--features parallel-wasm-threads -Z build-std=std,panic_abort
--config 'build.rustflags=["-C","target-feature=+atomics,+bulk-memory"]'`
(nightly) is the command the web build adopts when it wants threads.

Runtime requirements the **web layer** must satisfy before the wasm thread
pool does anything (left to the web layer by design — the Rust side only
compiles the plumbing):

1. **Cross-origin isolation (COOP/COEP).** wasm threads use
   `SharedArrayBuffer`, which the browser only exposes to a
   cross-origin-isolated context. The serving document (and the worker that
   hosts the engine) must be sent with:
   - `Cross-Origin-Opener-Policy: same-origin`
   - `Cross-Origin-Embedder-Policy: require-corp`
   and `self.crossOriginIsolated` must read `true`. Without these,
   `SharedArrayBuffer` is undefined and the thread pool cannot start.
2. **`initThreadPool(n)`.** wasm-bindgen-rayon does not spawn workers
   automatically. After the module is instantiated, JS must `await
   initThreadPool(navigator.hardwareConcurrency)` (the export name comes from
   the `init_thread_pool` symbol that wasm-bindgen-rayon generates). Until
   that call completes, rayon runs single-threaded — which is still
   *correct* (the determinism contract above holds regardless of thread
   count), just not faster.
3. **Worker hosting.** wasm-bindgen-rayon's helper workers are themselves
   web workers; the bundler must be able to emit them (e.g. Vite/webpack with
   the worker plugin). This intersects the `web/` worker setup owned by the
   kicad-wasm/web agents — the only cross-cutting concern is that the OPFS
   tier already does **not** need COOP/COEP (§5), so enabling threads is the
   sole reason a deployment would adopt cross-origin isolation.

**VFS interaction (unchanged from §9):** `OpfsFs`/`VfsHandle` are `!Send` on
wasm; all VFS IO stays on the worker's dispatching thread. The parallelized
filler loops are pure compute over an already-loaded `&Board`, so they touch
no VFS — there is no IO inside the rayon region.

## 10. Open questions / asks

- **Q1 (to agent 4, blocking hierarchical sch on wasm):** land the
  `kicad-sch-conn` injectable reader (api-design §9.1),
  `Schematic::load_with(root, read: impl FnMut(&Path) -> io::Result<Vec<u8>>)`.
  kicad-vfs side is ready: build the closure as
  `|p| vfs.read(&VfsPath::try_from(p)?).map_err(io::Error::from)`
  (`From<VfsError> for io::Error` exists for exactly this). Same pattern
  fits the ERC lib-table and PADS dir-scan sites (the latter also needs a
  `read_dir` shape — design when reached).
- **Q2 (to agent 4):** adopt `kicad_vfs::VfsHandle` over the `VfsBackend`
  stopgap (§7) and align `ApiErrorKind` with `VfsErrorKind`/RPC codes.
- **Q3 (to agent 5):** does the harness drive the wasm side through
  `vfs_mount_memory`/`vfs_take_dirty` JS exports (tests the real seam) or
  link kicad-vfs directly in a Rust host? Recommend the JS route — it
  exercises the same code path as the browser.
- **Q4 (orchestrator, workspace Cargo.toml):** consider hoisting
  `wasm-bindgen 0.2.123` / `js-sys 0.3.100` / `web-sys 0.3.100` /
  `wasm-bindgen-futures 0.4` into `[workspace.dependencies]` (currently
  pinned directly in kicad-vfs and kicad-wasm per the no-root-edits rule).
- **Q5 (later, browser-runtime verification):** in-browser test of
  `OpfsFs` (wasm-bindgen-test or a small harness page) — mount, contract
  ops, pool exhaustion/top-up, two-tab Busy behavior, crash-recovery
  (kill worker between data and manifest flush; remount; assert heal).
- **Q6 (product-level, deferred):** project import/export between OPFS
  pool and user-visible files (File System Access picker / zip), since the
  pool layout is not user-browsable (§4 trade-off).
