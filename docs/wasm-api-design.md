# WASM API surface design (kiapi-shaped)

_Phase 5, agent 3 (kiapi API surface design). Status: design + compiling
skeleton. Bodies are filled by the bindings-implementation agent (agent 4)._

This document specifies the JS-facing API of `crates/kicad-wasm`. The goal is an
API **shaped like** KiCad's IPC API ("kiapi") — same concepts (documents, items,
commits, queries, jobs) — but idiomatic for `wasm-bindgen`/`tsify` and built
directly on our crate set, **not** a protobuf transport. There is no
`google.protobuf.Any`, no envelope framing, no socket; calls are ordinary
exported functions/methods invoked inside a Web Worker, doing IO through
`kicad-vfs`.

## 0. Assumptions about the VFS / worker seam

The VFS crate (`kicad-vfs`) and the worker architecture doc
(`docs/wasm-architecture.md`) are being written by a parallel agent and were
**stubs** when this was authored. The orchestrator reconciles; the assumptions
this design depends on are stated explicitly here so they can be checked.

- **A1 — VFS is a synchronous path-keyed byte store.** `kicad-vfs` exposes a
  `Vfs` trait (or concrete handle) with at least
  `read(path) -> Result<Vec<u8>>`, `write(path, &[u8]) -> Result<()>`,
  `exists(path) -> bool`, and directory listing. Synchronous because we run in a
  worker over OPFS sync-access handles / an in-memory map. Our API takes a VFS
  handle (or the bindings layer holds a process-global `Vfs`) and **all file IO
  for hierarchical schematics goes through it**. See A4 for why this matters.
- **A2 — Paths are VFS-relative UTF-8 strings.** The JS side stages a project's
  files into the VFS under some root, then calls `open_board("board.kicad_pcb")`
  etc. We do not touch `std::fs` from the wasm build.
- **A3 — One worker = one `Session`.** The worker owns a single long-lived
  `Session` (the handle registry, §2). Concurrency is the worker pool, not
  intra-session threads. The API is therefore `&mut self`-free at the JS
  boundary (registry uses interior mutability) but **not** assumed `Send`/`Sync`
  across workers; each worker has its own module instance and its own `Session`.
- **A4 — The schematic loader needs VFS injection.** `kicad-sch-conn`'s
  `Schematic::load(root: &Path)` reads sub-sheets with `std::fs::read`
  (`schematic.rs:247`). On wasm this path does not exist. **This is the single
  biggest seam.** Two ways out, in preference order:
  1. *(preferred)* add an injectable reader to `kicad-sch-conn`
     (`Schematic::load_with(root, &mut dyn FnMut(&Path)->io::Result<Vec<u8>>)`),
     so the wasm layer routes reads through the VFS. **Workspace change request
     — see §9.** The native `load` becomes a thin wrapper over `load_with` with
     an `std::fs::read` closure, preserving all existing tests byte-for-byte.
  2. *(fallback, no upstream change)* the wasm layer pre-stages every sub-sheet
     into a real temp dir — impossible on wasm32 (no `std::fs`). So fallback is
     actually: drive the single-file parser (`SchIoKicadSexprParser`) ourselves
     and re-implement sheet-graph walking in `kicad-wasm`. Rejected for v1: it
     forks load logic. **If (1) is not landed by agent 4, hierarchical sch
     operations (ERC, netlist, sch-plot) return `Unimplemented` with a
     `needs: "kicad-sch-conn VFS reader"` detail; single-file board operations
     are unaffected** (board IO is already pure — `parse_board_bytes(&[u8])`).
- **A5 — Worker RPC is request/response JSON-ish.** The architecture doc defines
  a `postMessage` envelope `{id, method, params}` → `{id, ok|err}`. Our exported
  functions map 1:1 onto `method`; `params`/return values are `tsify` types that
  cross the boundary as structured-cloneable JS objects (serde-wasm-bindgen), not
  strings. The worker's dispatch table is generated from the exported symbol
  names. We do **not** define the transport here; we define the callee surface.

## 1. Handle model: opaque u32 ids (chosen) vs wasm-bindgen classes

**Decision: opaque integer handles minted by a per-session registry, _not_
`#[wasm_bindgen]` classes that own Rust objects.**

kiapi itself is handle-shaped: a `DocumentSpecifier` is an opaque selector and a
`KIID` is an opaque item id; the client never holds the C++ object. We mirror
that.

Why opaque `u32` document handles (wrapped in a `tsify` newtype `DocHandle`)
instead of exposing e.g. `#[wasm_bindgen] pub struct Board`:

- **The models are not `wasm_bindgen`-friendly.** `Board`, `Schematic`,
  `ConnectionGraph<'a>` carry borrowed lifetimes, `BTreeMap`, nested enums,
  i64-nanometer geometry, `Rc`/non-`Send` internals. Wrapping them as JS classes
  would force `'static`, `Send` and a flat field surface they don't have.
  `ConnectionGraph<'a>` borrows the `Schematic` — it cannot be a `'static` JS
  object at all; it must live beside its owner inside one registry slot.
- **Lifetime co-location.** A board's derived artifacts (connectivity,
  prepared DRC snapshot) borrow the board. A registry slot owns the board **and**
  its lazily-built derivatives in one `Rc<RefCell<...>>`, so the borrows never
  cross the FFI boundary. A JS class-per-object model would scatter these.
- **kiapi parity & stable RPC.** An integer handle serializes trivially across
  `postMessage`, survives the JSON envelope, and matches kiapi's "the document
  lives in KiCad, you hold a token" model. JS-class proxies don't structured-
  clone across a worker boundary cleanly.
- **Lifecycle control.** Explicit `close(handle)` frees the slot
  deterministically (kiapi `CloseDocument`); no reliance on JS GC / `FinalizationRegistry`
  to drop multi-megabyte boards.
- **Item identity is the KIID, not a pointer.** Items are addressed by
  `Kiid` strings within a document (kiapi `KIID`), never by a separate handle —
  exactly kiapi's `GetItemsById`. So we need exactly one handle namespace
  (documents), keeping the registry tiny.

A thin `#[wasm_bindgen]` `Session` class is still exported as the **entry
object** (holds the registry + the VFS), but it owns no EDA model directly; it
mints/looks-up `DocHandle`s. This is the one place a JS class earns its keep:
it gives JS a single `new Session(vfs)` ergonomic root and ties all handle
lifetimes to one droppable object.

### Handle registry

```
struct Registry {
    next: Cell<u32>,                       // monotonic; 0 reserved as "null"
    slots: RefCell<HashMap<u32, DocSlot>>, // generationless; close() removes
}
enum DocSlot {
    Board(BoardDoc),     // owns Board + lazy connectivity/drc-prep
    Schematic(SchDoc),   // owns sch-conn Schematic + lazy ConnectionGraph
}
```

- `insert(slot) -> u32` mints the next id (skipping 0), inserts, returns it.
- `with_board(h, f)` / `with_sch(h, f)` borrow-check the slot type and run a
  closure, returning `ApiError::BadHandle` / `WrongDocType` on mismatch — every
  method funnels through these so a stale/typo handle is a structured error,
  never a panic.
- `remove(h)` is `close`. Unit-tested natively (§ verification).
- Ids are **not** reused within a session (monotonic counter) so a stale handle
  from JS can never alias a fresh document — it just misses. (We accept u32
  exhaustion as a non-issue: 4 billion opens per worker lifetime.)

## 2. Document lifecycle (open / parse / save via VFS)

kiapi parallel: `OpenDocument` / `SaveDocument` / `CloseDocument` /
`SaveCopyOfDocument` / `SaveDocumentToString`.

| Our method | kiapi analogue | Backing call |
|---|---|---|
| `Session.open_board(path)` → `DocHandle` | `OpenDocument(DOCTYPE_PCB)` | VFS.read → `kicad_pcb::parse_board_bytes(&bytes, path)` |
| `Session.open_schematic(rootPath)` → `DocHandle` | `OpenDocument(DOCTYPE_SCHEMATIC)` | `kicad_sch_conn::Schematic::load_with(root, vfs_reader)` (needs A4) |
| `Session.save_board(h, path?)` | `SaveDocument` / `SaveCopyOfDocument` | `format_board_to_string` → VFS.write |
| `Session.board_to_string(h)` → `string` | `SaveDocumentToString` | `format_board_to_string` (no IO) |
| `Session.parse_board_string(text, name)` → `DocHandle` | (open-from-buffer) | `parse_board_bytes(text.as_bytes())` |
| `Session.close(h)` | `CloseDocument` | `Registry.remove` |
| `Session.open_documents()` → `DocInfo[]` | `GetOpenDocuments` | enumerate registry |

`save_board` byte-faithfulness: `format_board_to_string` is the byte-fixpoint
writer keystoned in Phase 2, so wasm save == native save == disk file. The
schematic write path is single-file (`save_schematic_to_string(&SchematicFile)`);
saving a whole hierarchy is **deferred** (v1 saves the root file only, documented
in COVERAGE) because the multi-file save plumbing isn't a pure function yet.

## 3. Item access / query patterns

kiapi parallels: `GetItems(types[])`, `GetItemsById(KIID[])`, `GetNets`,
`GetItemsByNet`, `GetBoundingBox`, `HitTest`. We expose **read queries** in v1;
item **mutation** (`CreateItems`/`UpdateItems`/`DeleteItems`) is deferred (§5).

Where we diverge from kiapi and why:

- **No `google.protobuf.Any` item payloads.** kiapi returns every item as a
  type-erased `Any` the client must downcast. We instead return narrow, typed
  `tsify` DTOs per query (`NetInfo`, `FootprintInfo`, `ItemRef`, `BoundingBox`).
  v1 query results are **summaries/identity + geometry**, not the full editable
  item model — full item round-tripping across the boundary is the mutation
  story (deferred). This keeps the generated `.d.ts` small and honest about
  what's implemented.
- **`KiCadObjectType` → a `tsify` `ItemType` enum.** Same role as kiapi's
  `KiCadObjectType`: a filter discriminant for `get_items`. Backed by the board's
  Vec partition (`footprints`/`tracks`/`zones`/`drawings`/...).
- **Items addressed by `Kiid` (string).** Mirrors kiapi `KIID`; every model item
  already carries a `Kiid`. `get_item_bbox(h, kiid[])` and `hit_test` take these.
- **`field_mask` is dropped.** kiapi's partial-field machinery has no analogue;
  our DTOs are fixed-shape. Recorded divergence.

Query methods (board), v1:

| Method | kiapi | Backing |
|---|---|---|
| `board_get_nets(h)` → `NetInfo[]` | `GetNets` | `board.net_info` |
| `board_get_items(h, types[])` → `ItemRef[]` | `GetItems` | Vec partition + kiid |
| `board_items_by_net(h, net)` → `ItemRef[]` | `GetItemsByNet` | filter by net code |
| `board_get_bbox(h, kiid[], mode)` → `BoundingBox[]` | `GetBoundingBox` | item bbox |
| `board_hit_test(h, kiid, pt, tol)` → `bool` | `HitTest` | item hit-test |
| `board_connected_items(h, kiid)` → `ItemRef[]` | `GetConnectedItems` | connectivity (lazy) |

Schematic queries v1: `sch_hierarchy(h)` (`GetSchematicHierarchy`),
`sch_netlist(h, format)` (see §4, doubles as `GetSchematicNetlist`).

## 4. Operations matrix (engine capabilities exposed in v1)

"Engine" operations are the headline value of the port. v1 exposes the
batch/headless capabilities; interactive editing is deferred.

| Capability | v1 status | Backing entry point | kiapi analogue |
|---|---|---|---|
| Load board (file/string) | **skeleton→impl** | `parse_board_bytes` | OpenDocument |
| Save board (file/string) | **skeleton→impl** | `format_board_to_string` | SaveDocument(ToString) |
| Load schematic (hierarchy) | **skeleton (blocked on A4)** | `Schematic::load_with` | OpenDocument |
| Save schematic (root file) | **skeleton→impl** | `save_schematic_to_string` | SaveDocumentToString |
| Board queries (nets/items/bbox/hit) | **skeleton→impl** | board model / connectivity | GetItems/Nets/BBox/HitTest |
| **DRC** (run all) | **skeleton→impl** | `kicad_drc::run_all_drc` | (kiapi: external) RunRuleChecker-shaped |
| **ERC** | **skeleton (blocked on A4)** | `kicad_erc::run_erc(graph,…)` | RunRuleChecker-shaped |
| **Netlist export** | **skeleton (blocked on A4)** | `kicad_netlist::export_*` | GetSchematicNetlist |
| **Zone fill** | **skeleton→impl** | `kicad_zone_filler::ZoneFiller` | RefillZones |
| **PCB plot/export → bytes** (gerber/svg/pdf/dxf/ps) | **skeleton→impl** | `PcbPlotter::plot` → `PlotOutput.bytes` | RunBoardJobExport* |
| **Schematic plot → bytes** (svg/pdf) | **skeleton (blocked on A4)** | `SchPlotter::plot` → `PlotOutput.bytes` | RunSchJobExport* |
| **Fab outputs → bytes** (drill/pos/IPC-D-356/gencad) | **skeleton→impl** | `kicad_fab::*Writer` | RunBoardJobExportDrill/Position/… |

### Deferred for v1 (return structured `Unimplemented`)

| Capability | Why deferred |
|---|---|
| Item **mutation** (Create/Update/Delete) + **commits** (Begin/EndCommit) | Needs full item↔DTO round-trip for every `KiCadObjectType`; huge surface. Commit/undo model designed (§6) but bodies deferred. |
| **PNS interactive routing** (`kicad-pns` ROUTER) | Inherently stateful/interactive (placer, dragger, shove); a batch JS API for it is a project of its own. Headless "route this" is not a v1 use case. |
| **Selection** (Get/Add/Remove/ClearSelection) | Editor-UI concept; no headless meaning. |
| **TitleBlock / PageSettings / TextVariables get-set** | Trivially addable later; not on the v1 critical path. |
| **Stackup / design-rules / layer visibility** editing | Board-editor appearance; headless export reads them but doesn't mutate. |
| **Teardrops**, **net classes set**, **import netlist into board** | Niche for v1; entry points exist, wire later. |
| Multi-file **schematic save** (whole hierarchy) | Writer isn't a pure whole-project function yet. |
| **STEP / 3D / render** | No OpenCascade path (permanently out of scope, per Phase 4). |
| **SPICE netlist** | Sim-model lib not ported (Phase 3 deferred). |

## 5. Error model across the JS boundary

**Decision: every fallible method returns `Result<T, JsValue>` where the error
is a structured `tsify` `ApiError` serialized to a JS object — never a thrown
string, never a Rust panic.**

```
#[derive(Tsify, Serialize)] #[tsify(into_wasm_abi)]
pub struct ApiError {
    pub kind: ApiErrorKind,   // tagged enum, stable string discriminants
    pub message: String,      // human-readable
    pub detail: Option<String>// e.g. parser line, missing-capability note
}
enum ApiErrorKind {
    BadHandle, WrongDocType, NotFound, Io, Parse, Validation,
    EngineFailure, Unimplemented, Internal,
}
```

- Maps onto wasm-bindgen's `Result<T, JsValue>` (a JS `throw`), but the thrown
  value is a typed object the worker RPC re-wraps as `{err: ApiError}` — so the
  JS caller gets `e.kind === "Unimplemented"`, not string-sniffing. Mirrors
  kiapi's per-call status enums (`ItemRequestStatus`, `CommandStatus`,
  `ItemStatusCode`) but unified into one shape.
- **No `panic!`/`todo!`/`unwrap` reaches JS.** The skeleton's unimplemented
  bodies return `Err(ApiError::unimplemented("<method>"))`. `console_error_panic_hook`
  is installed in an exported `init()` so any *unexpected* internal panic
  surfaces in `console.error` with a Rust backtrace instead of an opaque
  `unreachable` trap — but it is never the API's contract.
- Engine "results that contain violations" (DRC/ERC) are **not** errors: they
  return `Ok(DrcReport)` / `Ok(ErcReport)` with the violation list. Errors are
  reserved for "the operation could not run."

## 6. Commit / staging model (designed, bodies deferred)

kiapi: `BeginCommit` → mutations → `EndCommit(COMMIT|DROP)`. Even though
mutation is deferred, the surface is reserved so it lands without an API break:

- `Session.begin_commit(h)` → `CommitId` (opaque u32, second handle namespace
  inside the slot).
- mutation calls take an optional `commit: CommitId`; with no commit they apply
  immediately (kiapi: changes outside Begin/End apply live).
- `Session.end_commit(commit, action, message?)`.

v1 these return `Unimplemented`. Implementation strategy when built: a commit
holds a clone-on-begin snapshot of the affected Vecs (boards are value types);
DROP restores the snapshot, COMMIT keeps the mutated state. This matches KiCad's
`BOARD_COMMIT` revert semantics without needing per-item undo records for v1.

## 7. TypeScript type-generation strategy

**Decision: `tsify` (0.5.x) for all DTOs + `wasm-bindgen` for the function
signatures and the `Session` class. No hand-rolled `.d.ts`.**

- `tsify` derives `IntoWasmAbi`/`FromWasmAbi` *and* emits the `.d.ts` type for
  each `#[derive(Tsify)]` struct/enum, using `serde-wasm-bindgen` for the
  conversion. We get `NetInfo`, `DrcReport`, `ApiError`, etc. as real TS
  interfaces, in sync with the Rust source by construction.
- `wasm-bindgen` generates the `Session` class shape and each free function's
  signature into the same emitted `.d.ts`; `wasm-pack`/`wasm-bindgen --typescript`
  stitches them.
- **Why not hand-rolled `.d.ts`:** 30+ DTOs × geometry-heavy fields drift
  instantly; tsify keeps types and runtime conversion from one source of truth.
- **Why `serde-wasm-bindgen` (not `JsValue::from_serde`):** it's the supported
  path, avoids JSON string round-trips, and is what tsify uses under the hood.
- **i64 nanometers:** kiapi uses `int64` nm. JS numbers lose precision above
  2^53. tsify maps Rust `i64` → TS `bigint` by default (or `number` with the
  `js_value` attr). **Decision: DTO coordinate fields use `i32` where the model
  is i32-native (it is — KiCad is i32 nm internally), and `bigint` only where a
  value genuinely exceeds i32.** Recorded so the bindings agent doesn't silently
  truncate. The geometry that crosses the boundary in v1 (bboxes, points) is
  i32-nm, so `number` is safe and ergonomic.
- Build command (for the harness agent): `wasm-pack build --target web` or
  `cargo build --target wasm32-unknown-unknown` + `wasm-bindgen --typescript`.

## 8. Mapping onto the worker RPC

Per A5, each exported symbol is one RPC `method`. The mapping is mechanical:

```
// worker.js (illustrative; owned by the architecture/worker agent)
import init, { Session } from "./kicad_wasm.js";
await init();
const session = new Session(vfsHandle);
onmessage = async ({data:{id, method, params}}) => {
  try   { postMessage({ id, ok: session[method](...params) }); }
  catch (apiError) { postMessage({ id, err: apiError }); }  // ApiError object
};
```

- Methods are **synchronous** Rust → synchronous JS; the worker boundary
  provides the async. No `wasm-bindgen-futures` in v1 (VFS is sync per A1). If
  OPFS forces async IO, that's absorbed in the worker's message loop, not in our
  signatures — another reason VFS-is-sync (A1) is load-bearing.
- Long ops (DRC, zone fill, plot a 22-layer board) **block the worker**; that's
  correct — the worker exists to keep the main thread free. Cancellation/progress
  is a v2 concern (would need cooperative yield points in the engines).
- Handle ids (`DocHandle`, `CommitId`) are plain numbers in the envelope; they
  structured-clone for free.

## 9. Workspace-level changes needed (for the orchestrator / other agents)

1. **`kicad-sch-conn`: add VFS-injectable load (A4).** New
   `Schematic::load_with(root: &Path, read: impl FnMut(&Path) -> io::Result<Vec<u8>>)`;
   existing `load` delegates with an `std::fs::read` closure. Required for ERC /
   netlist / sch-plot on wasm. Owned by the wasm-enablement agent or sch-conn
   owner — **not** this agent (we don't own that crate). Until then those
   operations are skeleton/`Unimplemented`.
2. **Root `Cargo.toml` workspace deps** (owned by the build-enablement agent):
   add `wasm-bindgen`, `serde-wasm-bindgen`, `tsify`, `console_error_panic_hook`
   as `[workspace.dependencies]` if a shared pin is desired. We declared them
   **directly** in `crates/kicad-wasm/Cargo.toml` (allowed by our brief) so we
   don't block on the root; if the orchestrator prefers workspace pins, hoist
   them. Versions used: `wasm-bindgen 0.2` (lockfile already at 0.2.123),
   `serde-wasm-bindgen 0.6`, `tsify 0.5` (features `js`), `console_error_panic_hook 0.1`.
3. **`getrandom`/`uuid` on wasm:** `uuid` v4 needs a randomness source on
   wasm32. The build-enablement agent must enable `getrandom`'s `js`/`wasm_js`
   backend (lockfile shows getrandom 0.2/0.3 present). `kicad-wasm` does **not**
   itself depend on `uuid` directly in the skeleton, but transitively the EDA
   crates do; flagged so the wasm build links.

## 10. File inventory (this crate)

```
crates/kicad-wasm/
  Cargo.toml          deps declared directly (wasm-bindgen, tsify, serde, …)
  COVERAGE.md         operations matrix w/ implemented/skeleton/deferred
  src/lib.rs          init(), re-exports, module wiring, panic hook
  src/error.rs        ApiError + ApiErrorKind (tsify)
  src/registry.rs     Registry, DocSlot, DocHandle; native unit tests
  src/session.rs      #[wasm_bindgen] Session: lifecycle + dispatch
  src/types.rs        tsify DTOs (DocInfo, NetInfo, ItemRef, BoundingBox, …)
  src/board_api.rs    board open/save/query method bodies (skeleton)
  src/sch_api.rs      schematic open/save/query/netlist (skeleton)
  src/engines.rs      DRC/ERC/zone-fill/plot/fab method bodies (skeleton)
```
