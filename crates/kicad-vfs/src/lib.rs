//! kicad-vfs — virtual filesystem abstraction for the WASM port (Phase 5).
//!
//! The ported KiCad engine is synchronous and was written against
//! `std::fs`-style IO. In the browser it runs inside a Web Worker, where the
//! only synchronous persistent storage is OPFS `FileSystemSyncAccessHandle`.
//! This crate defines the **sync** [`Vfs`] trait the engine codes to, plus
//! three backends:
//!
//! | backend | target | role |
//! |---|---|---|
//! | [`NativeFs`] | native | tests, native parity runs (rooted on a host dir) |
//! | [`MemFs`] | native + wasm | tests, the Node differential harness, and the storage layer of the IndexedDB browser tier (snapshot-in / write-behind-out via its dirty log) |
//! | `OpfsFs` | wasm32 only | browser primary tier: pre-opened OPFS handle pool (async at mount/top-up only) |
//!
//! Architecture, adapter decisions and the kicad-wasm seam contract are in
//! `docs/wasm-architecture.md`. Path semantics live on [`VfsPath`]; the
//! shared directory-tree semantics (and the POSIX edge-case table) on
//! [`mod@tree`]; the OPFS pool design (why a pool, crash consistency,
//! locking, the thin JS boundary) on `opfs` (wasm32 only).
//!
//! The contract test suite (`tests/contract.rs`) runs identically against
//! `NativeFs` and `MemFs`, pinning VFS semantics to real `std::fs`
//! behavior; `OpfsFs` shares its tree logic with `MemFs` by construction
//! (`FsTree`) and keeps its JS boundary thin for later in-browser testing.

#![forbid(unsafe_code)]

mod error;
mod mem;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
pub mod opfs;
mod path;
mod traits;
pub mod tree;

pub use error::{VfsError, VfsErrorKind, VfsResult};
pub use mem::{DirtyEntry, DirtyKind, MemFs, SnapshotEntry};
#[cfg(not(target_arch = "wasm32"))]
pub use native::NativeFs;
#[cfg(target_arch = "wasm32")]
pub use opfs::{OpfsFs, OpfsMountOptions};
pub use path::VfsPath;
pub use traits::{DirEntry, FileKind, Metadata, Vfs, VfsHandle};
