# kicad-vfs coverage

Phase-5 infrastructure crate: the virtual-filesystem seam for the WASM port.
Unlike Phase 1–4 crates this is not a port of a C++ module — KiCad does file
IO through wxWidgets (`wxFile`/`wxFFile`/`wxFileName`/`wxRenameFile`) and the
OS; on the web there is no OS. This crate defines the sync `Vfs` contract the
ported engine codes to, with native / in-memory / OPFS backends. The design
rationale (worker topology, OPFS handle pool, IndexedDB write-behind, seam
contract for kicad-wasm) lives in `docs/wasm-architecture.md`.

## Component map

| Component | Rust module | Status |
|---|---|---|
| `Vfs` trait (metadata/read/write/read_dir/create_dir_all/remove_file/remove_dir/remove_dir_all/rename/flush + provided read_to_string/exists/is_file/is_dir/atomic_write), `Metadata`, `DirEntry`, `FileKind`, `VfsHandle` (cfg'd `Arc`/`Rc` alias) | `src/traits.rs` | **Done** |
| `VfsPath` — absolute, `/`-separated, UTF-8, lexically normalized (`..` clamps at root), `join`/`parent`/`file_name`/`extension`/`with_extension`/`components`/`starts_with`, `TryFrom<&std::path::Path>` | `src/path.rs` | **Done** |
| `VfsError`/`VfsErrorKind` — std::io::ErrorKind-shaped kinds; `From<io::ErrorKind>`, `From<VfsError> for io::Error`; DOMException-name mapping (OPFS) | `src/error.rs`, `src/opfs.rs::js_err` | **Done** |
| `FsTree<F>` — shared path-keyed tree core (POSIX rename(2) edge cases, sorted read_dir, subtree ops) used by Mem + OPFS so their semantics agree by construction | `src/tree.rs` | **Done** |
| `NativeFs` — rooted (chroot-style) std::fs backend for tests/parity runs | `src/native.rs` (not built on wasm32) | **Done** |
| `MemFs` — Mutex-protected in-memory backend; `import`/`import_dir` (seeding, non-dirtying), `export` (snapshot-out), coalesced dirty log `take_dirty`/`is_dirty` (IndexedDB write-behind + Node-harness write-set), logical-clock mtimes | `src/mem.rs` | **Done** |
| `OpfsFs` — OPFS handle-pool backend (wasm32 only): async `mount`/`top_up_spares`/`unmount`, sync `Vfs` ops over pre-opened `FileSystemSyncAccessHandle`s, JSON manifest (`pool/m`) as namespace + lock, spare-handle file creation, crash-heal at mount | `src/opfs.rs` | **Done** (compile+clippy-verified for wasm32; in-browser runtime verification is a later-phase deliverable — see `docs/wasm-architecture.md` §10 Q5) |

## KiCad C++ behaviors deliberately mirrored

| C++ behavior | Where mirrored |
|---|---|
| Save = write temp file, rename over destination (`pcbnew/files.cpp` `SavePcbFile` temp + `wxRenameFile`; eeschema equivalent) | `Vfs::atomic_write` provided method; contract test `atomic_write_pattern` |
| mtime-based change detection (lib reload caching) needs only monotonic growth, not wall time | `Metadata::mtime_ms` contract; MemFs logical clock (documented) |

## Tests

| Suite | Coverage |
|---|---|
| `tests/contract.rs` (17 tests) | Every trait operation + error-kind edge case, **parameterized over both `NativeFs` (tempdir; real std::fs is the semantic oracle) and `MemFs`** — read/write round-trip incl. non-UTF-8 bytes, parent-must-exist writes, metadata/exists, mtime monotonicity, create_dir_all idempotence/through-file, sorted child-only read_dir, remove_{file,dir,dir_all} (incl. root special cases), POSIX rename matrix (file→file replace, file→dir, dir→file, dir→empty dir, dir→non-empty dir, dir→own subtree, rename-to-self, missing source/target-parent), atomic_write (fresh, overwrite, no temp litter, failure leaves old content), MemFs dirty-log coalescing + rename journaling + snapshot round-trip, `VfsHandle` object-safety/thread-share |
| `tests/prop_path.rs` (6 proptests) | normalization canonical-form invariants, idempotence, agreement with an independent oracle implementation, `..`-cannot-escape-root under arbitrary `join`s, parent/file_name round-trip, components rebuild |
| `src/path.rs` unit tests (5) | normalization/join/parent/extension/starts_with hand cases |
| OPFS backend | `FsTree` logic covered transitively by the contract suite (shared with MemFs); JS-boundary calls enumerated in module docs; `cargo check`/`clippy -D warnings` clean under `--target wasm32-unknown-unknown`; runtime tests need a browser (later in phase) |

## Semantic decisions / deviations from std::fs

1. **`read_dir` returns entries sorted by name** (std::fs is unordered) —
   deliberate, for corpus/differential-harness determinism; `NativeFs` sorts.
2. **Non-UTF-8 host file names are skipped** by `NativeFs::read_dir` (the VFS
   namespace is UTF-8); non-UTF-8 host paths are rejected at the
   `TryFrom<&Path>` boundary.
3. **`..` clamps at the VFS root** (lexical resolution; no symlinks in any
   shipped backend). `rmdir("/")` is `Busy` (POSIX EBUSY); `remove_dir_all("/")`
   empties but keeps the root.
4. **`remove_dir_all` on a file is `NotADirectory`** (std::fs is
   platform-dependent here; the VFS contract is strict).
5. **MemFs mtimes are a logical clock**, not wall time (strictly increasing
   across writes; imported wall-clock mtimes are respected and the clock jumps
   past them). OPFS mtimes use `Date.now()` maintained in the manifest.
6. **Whole-file IO only** (no seek/stream handles) — matches every IO site in
   `docs/wasm-io-audit.md`; OPFS positioned IO exists if v2 needs it.
7. **OPFS storage layout is a flat handle pool** (`pool/f<id>` + manifest),
   not a name-mirroring tree — the deliberate trade for fully-sync file
   creation (rationale + crash-consistency story in `src/opfs.rs` docs).

## Verification (2026-06-12)

- `cargo test -p kicad-vfs` — 28 passed, 0 failed
  (5 unit + 17 contract + 6 proptest).
- `cargo check -p kicad-vfs --target wasm32-unknown-unknown` — clean.
- `cargo clippy -p kicad-vfs --all-targets -- -D warnings` — clean (native).
- `cargo clippy -p kicad-vfs --target wasm32-unknown-unknown -- -D warnings` — clean.
- `web/` TypeScript scaffolding: `tsc --noEmit` (strict) clean, TS 5.6.3.
