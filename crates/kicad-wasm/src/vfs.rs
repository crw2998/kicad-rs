//! VFS seam adapter.
//!
//! `kicad-vfs` (the synchronous native/in-memory/OPFS VFS) is owned by a
//! parallel Phase-5 agent and was a **stub** when this crate was authored. To
//! keep `kicad-wasm` compiling and testable independently, this module defines
//! a minimal `VfsHandle` over a trait `VfsBackend` that the real `kicad-vfs`
//! type will implement. The `Session` is constructed with a backend; until the
//! real VFS lands, an in-memory backend is provided (and used by native tests).
//!
//! Assumption A1 (`docs/wasm-api-design.md`): the VFS is **synchronous** and
//! path-keyed. If the real `kicad-vfs::Vfs` trait differs in method names, the
//! adapter here is the single place to reconcile (agent 4 / orchestrator).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::error::{ApiError, ApiResult};

/// The synchronous backend contract `kicad-wasm` needs from the VFS. The real
/// `kicad-vfs` type implements this (adapter to be added when its trait is
/// final); the in-memory backend below implements it for tests/standalone use.
pub trait VfsBackend {
    fn read(&self, path: &str) -> Result<Vec<u8>, String>;
    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), String>;
    fn exists(&self, path: &str) -> bool;
}

/// Shared, cloneable handle to a VFS backend. Cloning shares the same backing
/// store (the worker holds one VFS for the session).
#[derive(Clone)]
pub struct VfsHandle {
    backend: Arc<dyn VfsBackend>,
}

impl VfsHandle {
    pub fn new(backend: Arc<dyn VfsBackend>) -> Self {
        Self { backend }
    }

    /// Convenience constructor for an empty in-memory VFS (tests / standalone).
    pub fn in_memory() -> Self {
        Self::new(Arc::new(MemVfs::default()))
    }

    pub fn read(&self, path: &str) -> ApiResult<Vec<u8>> {
        self.backend.read(path).map_err(|e| ApiError::io(e).with_detail(path.to_string()))
    }

    pub fn write(&self, path: &str, bytes: &[u8]) -> ApiResult<()> {
        self.backend.write(path, bytes).map_err(|e| ApiError::io(e).with_detail(path.to_string()))
    }

    pub fn exists(&self, path: &str) -> bool {
        self.backend.exists(path)
    }
}

/// In-memory VFS backend (default backend until `kicad-vfs` lands; also the
/// test backend). Thread-safe via a mutex so `VfsBackend` need not be `Sync`-
/// fragile, even though the worker is single-threaded.
#[derive(Default)]
pub struct MemVfs {
    files: Mutex<HashMap<String, Vec<u8>>>,
}

impl MemVfs {
    pub fn with_files(files: impl IntoIterator<Item = (String, Vec<u8>)>) -> Self {
        Self { files: Mutex::new(files.into_iter().collect()) }
    }
}

impl VfsBackend for MemVfs {
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.files
            .lock()
            .map_err(|_| "vfs lock poisoned".to_string())?
            .get(path)
            .cloned()
            .ok_or_else(|| format!("no such file: {path}"))
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.files
            .lock()
            .map_err(|_| "vfs lock poisoned".to_string())?
            .insert(path.to_string(), bytes.to_vec());
        Ok(())
    }

    fn exists(&self, path: &str) -> bool {
        self.files.lock().map(|f| f.contains_key(path)).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_round_trips() {
        let vfs = VfsHandle::in_memory();
        assert!(!vfs.exists("a.txt"));
        vfs.write("a.txt", b"hello").unwrap();
        assert!(vfs.exists("a.txt"));
        assert_eq!(vfs.read("a.txt").unwrap(), b"hello");
    }

    #[test]
    fn missing_read_is_io_error() {
        let vfs = VfsHandle::in_memory();
        let err = vfs.read("nope").unwrap_err();
        assert_eq!(err.kind, crate::error::ApiErrorKind::Io);
    }
}
