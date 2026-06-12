//! VFS seam: the bindings layer over `kicad-vfs`.
//!
//! Wave-2 reconciliation (design A1/§9, architecture §7/Q2): the stopgap
//! `VfsBackend`/`MemVfs` trait this module used to carry has been **retired** in
//! favor of [`kicad_vfs::VfsHandle`] — the cfg'd `Rc<dyn Vfs>` (wasm) /
//! `Arc<dyn Vfs + Send + Sync>` (native) alias. Using the real VFS buys:
//!
//! - **`atomic_write`** for saves (KiCad's temp+rename pattern), so a crash
//!   mid-save never truncates a board/schematic;
//! - **`read_dir`/`metadata`** for hierarchy and library scans;
//! - **structured error kinds** ([`VfsErrorKind`]) that map cleanly onto
//!   [`ApiErrorKind`] and the worker RPC error codes, instead of `String`.
//!
//! ## Path resolution rule (architecture §7, A2)
//!
//! Incoming API path strings resolve as `VfsPath::root().join(s)`, which accepts
//! both relative (`"board.kicad_pcb"` → `/board.kicad_pcb`) and absolute
//! (`"/proj/board.kicad_pcb"`) inputs. Callers are encouraged to stage a project
//! under a root dir and pass absolute paths.

use kicad_vfs::{MemFs, Vfs, VfsError, VfsErrorKind, VfsHandle as KicadVfsHandle, VfsPath};

use crate::error::{ApiError, ApiErrorKind, ApiResult};

/// Map a `kicad-vfs` error kind onto the API error kind. The kinds line up with
/// the RPC error codes the worker surfaces (`web/src/protocol.ts`).
fn map_kind(kind: VfsErrorKind) -> ApiErrorKind {
    match kind {
        VfsErrorKind::NotFound => ApiErrorKind::NotFound,
        VfsErrorKind::InvalidUtf8 | VfsErrorKind::InvalidPath => ApiErrorKind::Validation,
        _ => ApiErrorKind::Io,
    }
}

fn vfs_err(e: VfsError) -> ApiError {
    let detail = format!("{}: {}", e.op, e.path);
    ApiError::new(map_kind(e.kind), e.to_string()).with_detail(detail)
}

/// Resolve an incoming API path string to a canonical [`VfsPath`]
/// (`VfsPath::root().join(s)`; architecture §7 A2).
pub fn resolve(path: &str) -> ApiResult<VfsPath> {
    VfsPath::root().join(path).map_err(vfs_err)
}

/// The session's handle to a `kicad-vfs` backend.
///
/// Cloning shares the same backing store (the worker holds one VFS per
/// session). This is a thin, path-string-friendly adapter over
/// [`kicad_vfs::VfsHandle`]; engine code that needs the raw handle (e.g. the
/// schematic loader's reader closure) gets it via [`SessionVfs::handle`].
#[derive(Clone)]
pub struct SessionVfs {
    handle: KicadVfsHandle,
}

impl SessionVfs {
    /// Wrap an existing `kicad-vfs` handle.
    pub fn new(handle: KicadVfsHandle) -> Self {
        Self { handle }
    }

    /// An empty in-memory VFS (the default session backend; also the native
    /// test / Node-harness backend).
    pub fn in_memory() -> Self {
        Self::new(make_handle(MemFs::new()))
    }

    /// Borrow the underlying `kicad-vfs` handle (for `read_dir`, the schematic
    /// loader's reader closure, etc.).
    pub fn handle(&self) -> &KicadVfsHandle {
        &self.handle
    }

    /// Read an entire file (resolving the path per A2).
    pub fn read(&self, path: &str) -> ApiResult<Vec<u8>> {
        let p = resolve(path)?;
        self.handle.read(&p).map_err(vfs_err)
    }

    /// Write a file (plain `write`; the parent dir must exist). Use
    /// [`SessionVfs::save`] for the durable, crash-safe save path.
    pub fn write(&self, path: &str, bytes: &[u8]) -> ApiResult<()> {
        let p = resolve(path)?;
        self.ensure_parent(&p)?;
        self.handle.write(&p, bytes).map_err(vfs_err)
    }

    /// Durable save: KiCad's temp+rename pattern via `atomic_write`. This is the
    /// path board/schematic saves take so a crash mid-save never truncates the
    /// destination.
    pub fn save(&self, path: &str, bytes: &[u8]) -> ApiResult<()> {
        let p = resolve(path)?;
        self.ensure_parent(&p)?;
        self.handle.atomic_write(&p, bytes).map_err(vfs_err)
    }

    /// Whether a path exists.
    pub fn exists(&self, path: &str) -> bool {
        match resolve(path) {
            Ok(p) => self.handle.exists(&p),
            Err(_) => false,
        }
    }

    /// Create the parent directory chain for `p` if missing (so a `write`/`save`
    /// to a fresh nested path succeeds, matching `std::fs::create_dir_all` +
    /// write that the engine save sites assume).
    fn ensure_parent(&self, p: &VfsPath) -> ApiResult<()> {
        if let Some(parent) = p.parent() {
            self.handle.create_dir_all(&parent).map_err(vfs_err)?;
        }
        Ok(())
    }
}

/// Build a [`kicad_vfs::VfsHandle`] from a concrete backend, picking the
/// `Rc`/`Arc` wrapper for the target (the alias differs by `cfg`).
#[cfg(not(target_arch = "wasm32"))]
pub fn make_handle<B: Vfs + Send + Sync + 'static>(backend: B) -> KicadVfsHandle {
    std::sync::Arc::new(backend)
}

/// Build a [`kicad_vfs::VfsHandle`] from a concrete backend (wasm: `Rc`, since
/// `OpfsFs` is `!Send`).
#[cfg(target_arch = "wasm32")]
pub fn make_handle<B: Vfs + 'static>(backend: B) -> KicadVfsHandle {
    std::rc::Rc::new(backend)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ApiErrorKind;

    #[test]
    fn in_memory_round_trips() {
        let vfs = SessionVfs::in_memory();
        assert!(!vfs.exists("a.txt"));
        vfs.write("a.txt", b"hello").unwrap();
        assert!(vfs.exists("a.txt"));
        assert_eq!(vfs.read("a.txt").unwrap(), b"hello");
    }

    #[test]
    fn relative_and_absolute_resolve_to_same_root() {
        let vfs = SessionVfs::in_memory();
        vfs.write("board.kicad_pcb", b"x").unwrap();
        // "board.kicad_pcb" → /board.kicad_pcb; the absolute form hits the same.
        assert_eq!(vfs.read("/board.kicad_pcb").unwrap(), b"x");
    }

    #[test]
    fn missing_read_is_not_found_error() {
        let vfs = SessionVfs::in_memory();
        let err = vfs.read("nope").unwrap_err();
        assert_eq!(err.kind, ApiErrorKind::NotFound);
    }

    #[test]
    fn save_creates_parent_dirs_and_is_durable() {
        let vfs = SessionVfs::in_memory();
        vfs.save("proj/sub/board.kicad_pcb", b"data").unwrap();
        assert_eq!(vfs.read("proj/sub/board.kicad_pcb").unwrap(), b"data");
        // No temp litter left behind by atomic_write.
        let root = vfs.handle().read_dir(&VfsPath::root().join("proj/sub").unwrap()).unwrap();
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].name, "board.kicad_pcb");
    }
}
