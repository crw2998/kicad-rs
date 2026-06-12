//! The `Vfs` trait: the synchronous filesystem contract the engine codes to.
//!
//! Design notes (full rationale in `docs/wasm-architecture.md`):
//!
//! - **Synchronous.** The ported engine is synchronous; on the web it runs
//!   inside a dedicated Web Worker where OPFS `FileSystemSyncAccessHandle`
//!   provides true sync IO. Async-ness lives *outside* the trait, at mount /
//!   flush boundaries.
//! - **Whole-file granularity.** Every IO site in the ported crates reads or
//!   writes complete files (s-expr text, JSON settings, plot outputs). No
//!   seek/stream handles in v1; `FileSystemSyncAccessHandle` supports
//!   positioned IO if that ever changes.
//! - **`&self` + interior mutability.** Engine code shares one VFS across
//!   call sites (`VfsHandle` alias below). Backends pick their own locking:
//!   `MemFs` uses a `Mutex` (native tests are multithreaded), the OPFS
//!   backend a `RefCell` (wasm workers are single-threaded).
//! - **No `Send`/`Sync` supertrait.** The OPFS backend holds `JsValue`s and
//!   can never be `Send`. `VfsHandle` is `Arc<dyn Vfs + Send + Sync>` on
//!   native and `Rc<dyn Vfs>` on wasm32.
//! - **Deterministic `read_dir`.** Entries come back sorted by name —
//!   a deliberate deviation from `std::fs` (which is unordered) so that
//!   corpus runs and the Node differential harness are reproducible. The
//!   native backend sorts after reading.

use crate::error::{VfsError, VfsErrorKind, VfsResult};
use crate::path::VfsPath;
use std::sync::atomic::{AtomicU64, Ordering};

/// Node kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    File,
    Dir,
}

/// Subset of `std::fs::Metadata` the engine actually consumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    pub kind: FileKind,
    /// File size in bytes; 0 for directories.
    pub len: u64,
    /// Modification time, milliseconds since the Unix epoch.
    /// Backends without wall-clock mtimes (MemFs) supply a monotonically
    /// increasing logical clock instead — callers may rely on it growing
    /// across writes (KiCad's library-reload caching), never on wall time.
    /// `None` for directories and backends that cannot answer.
    pub mtime_ms: Option<u64>,
}

impl Metadata {
    pub fn is_file(&self) -> bool {
        self.kind == FileKind::File
    }
    pub fn is_dir(&self) -> bool {
        self.kind == FileKind::Dir
    }
}

/// One `read_dir` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// Final path segment.
    pub name: String,
    /// Full canonical path.
    pub path: VfsPath,
    pub kind: FileKind,
}

/// Synchronous virtual filesystem.
///
/// Error semantics follow `std::fs` (POSIX) and are pinned for every backend
/// by the shared contract test suite (`tests/contract.rs`); see
/// `crate::tree` docs for the rename/remove edge-case table.
pub trait Vfs {
    /// Stat a path.
    fn metadata(&self, path: &VfsPath) -> VfsResult<Metadata>;

    /// Read an entire file.
    fn read(&self, path: &VfsPath) -> VfsResult<Vec<u8>>;

    /// Create/overwrite a file with the given contents
    /// (`std::fs::write`: the parent directory must already exist).
    fn write(&self, path: &VfsPath, data: &[u8]) -> VfsResult<()>;

    /// List direct children, sorted by name.
    fn read_dir(&self, path: &VfsPath) -> VfsResult<Vec<DirEntry>>;

    /// Create a directory and any missing ancestors (idempotent).
    fn create_dir_all(&self, path: &VfsPath) -> VfsResult<()>;

    /// Remove a file.
    fn remove_file(&self, path: &VfsPath) -> VfsResult<()>;

    /// Remove an empty directory.
    fn remove_dir(&self, path: &VfsPath) -> VfsResult<()>;

    /// Remove a directory tree. On the root: empties it, keeps the root.
    fn remove_dir_all(&self, path: &VfsPath) -> VfsResult<()>;

    /// Atomically move/replace (POSIX `rename(2)` semantics; see
    /// `crate::tree` docs for the full edge-case table).
    fn rename(&self, from: &VfsPath, to: &VfsPath) -> VfsResult<()>;

    /// Durability barrier: backends with deferred persistence (OPFS handle
    /// flush) push everything out. No-op default for Mem/Native.
    fn flush(&self) -> VfsResult<()> {
        Ok(())
    }

    // ---- provided conveniences -------------------------------------------

    /// Read an entire file as UTF-8 text (`InvalidUtf8` on failure).
    fn read_to_string(&self, path: &VfsPath) -> VfsResult<String> {
        let bytes = self.read(path)?;
        String::from_utf8(bytes).map_err(|e| {
            VfsError::with_msg(VfsErrorKind::InvalidUtf8, "read_to_string", path.as_str(), e.to_string())
        })
    }

    fn exists(&self, path: &VfsPath) -> bool {
        self.metadata(path).is_ok()
    }

    fn is_file(&self, path: &VfsPath) -> bool {
        self.metadata(path).map(|m| m.is_file()).unwrap_or(false)
    }

    fn is_dir(&self, path: &VfsPath) -> bool {
        self.metadata(path).map(|m| m.is_dir()).unwrap_or(false)
    }

    /// KiCad's save pattern: write to a sibling temp file, then rename over
    /// the destination, so a crash mid-save never leaves a truncated board
    /// or schematic (mirrors `pcbnew/files.cpp` SavePcbFile's temp + rename
    /// flow). The temp name is `.<name>.<nonce>.tmp` in the same directory.
    /// On write/rename failure the temp file is best-effort removed.
    fn atomic_write(&self, path: &VfsPath, data: &[u8]) -> VfsResult<()> {
        let name = path.file_name().ok_or_else(|| {
            VfsError::new(VfsErrorKind::IsADirectory, "atomic_write", path.as_str())
        })?;
        let parent = path.parent().ok_or_else(|| {
            VfsError::new(VfsErrorKind::IsADirectory, "atomic_write", path.as_str())
        })?;
        let nonce = TMP_NONCE.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(&format!(".{name}.{nonce}.tmp")).map_err(|mut e| {
            e.op = "atomic_write";
            e
        })?;
        self.write(&tmp, data)?;
        match self.rename(&tmp, path) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = self.remove_file(&tmp);
                Err(e)
            }
        }
    }
}

/// Process-wide nonce for temp-file names. A plain counter is enough: a VFS
/// namespace is owned by one process (one worker on the web), and the value
/// only needs to avoid colliding with simultaneously-pending temp files.
static TMP_NONCE: AtomicU64 = AtomicU64::new(0);

/// How engine/seam code holds a backend.
///
/// On native the handle is shareable across threads (parity runs and the
/// test suites are multithreaded). On wasm32 the worker is single-threaded
/// and the OPFS backend is `!Send`, so the handle is an `Rc`.
#[cfg(not(target_arch = "wasm32"))]
pub type VfsHandle = std::sync::Arc<dyn Vfs + Send + Sync>;
#[cfg(target_arch = "wasm32")]
pub type VfsHandle = std::rc::Rc<dyn Vfs>;
