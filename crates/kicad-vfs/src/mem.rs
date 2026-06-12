//! In-memory backend.
//!
//! Three jobs:
//! 1. fast deterministic backend for the contract tests;
//! 2. the backend the **Node differential harness** uses (Node has no OPFS;
//!    the harness seeds a `MemFs` from host fixtures, runs the wasm engine,
//!    and exports results for byte-comparison against native runs);
//! 3. the storage layer of the **IndexedDB tier** in the browser: the worker
//!    snapshots the IDB store into a `MemFs` at mount, the engine runs fully
//!    sync against it, and the dirty log (below) is drained back to IDB
//!    after each RPC (write-behind). See `docs/wasm-architecture.md`.
//!
//! # Dirty log
//! Every mutation is journaled as path-level `Put`/`Delete` records,
//! coalesced by path (one record per path, latest state wins — exactly what
//! an IDB `put`/`delete` flush needs). `take_dirty()` drains the log.
//! Bulk seeding via [`MemFs::import`] does *not* mark dirty (loading a
//! snapshot must not immediately rewrite the snapshot).
//!
//! # mtime
//! A logical clock (monotonic counter starting at 1) rather than wall time:
//! deterministic for the differential harness, and satisfies the engine's
//! only requirement (change detection: mtime strictly grows across writes).
//! Imported entries may carry their original wall-clock mtimes.

use crate::error::VfsResult;
use crate::path::VfsPath;
use crate::traits::{DirEntry, Metadata, Vfs};
use crate::tree::{FilePayload, FsTree, Node};
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Debug, Clone)]
struct MemFile {
    data: Vec<u8>,
    mtime: u64,
}

impl FilePayload for MemFile {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }
    fn mtime_ms(&self) -> Option<u64> {
        Some(self.mtime)
    }
}

/// A change record for the write-behind flusher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirtyKind {
    /// File created/overwritten (flush: read current content, `put`).
    PutFile,
    /// Directory created (flush: `put` a dir marker).
    PutDir,
    /// Entry removed (flush: `delete`).
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyEntry {
    pub path: VfsPath,
    pub kind: DirtyKind,
}

/// A full-fidelity exported node (snapshot-out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotEntry {
    pub path: VfsPath,
    /// `None` for directories.
    pub data: Option<Vec<u8>>,
    pub mtime_ms: Option<u64>,
}

#[derive(Debug, Default)]
struct MemInner {
    tree: FsTree<MemFile>,
    /// Coalesced dirty log: canonical path → latest state.
    dirty: BTreeMap<String, DirtyKind>,
    /// Logical clock; bumped on every file write.
    clock: u64,
}

impl MemInner {
    fn mark(&mut self, path: &VfsPath, kind: DirtyKind) {
        self.dirty.insert(path.as_str().to_string(), kind);
    }
}

/// Thread-safe in-memory filesystem.
#[derive(Debug, Default)]
pub struct MemFs {
    inner: Mutex<MemInner>,
}

impl MemFs {
    pub fn new() -> MemFs {
        MemFs::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemInner> {
        // Mutex poisoning can only arise from a panic inside another VFS op;
        // the data is still structurally sound, so recover the guard.
        match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    /// Seed a file (creating parent dirs) without touching the dirty log.
    /// `mtime_ms: None` assigns the next logical-clock tick.
    pub fn import(&self, path: &VfsPath, data: Vec<u8>, mtime_ms: Option<u64>) -> VfsResult<()> {
        let mut g = self.lock();
        if let Some(parent) = path.parent() {
            g.tree.create_dir_all(&parent)?;
        }
        // Keep the logical clock ahead of imported wall-clock mtimes so a
        // later write() to the same file still strictly increases its mtime.
        g.clock = g.clock.max(mtime_ms.unwrap_or(0)) + 1;
        let mtime = mtime_ms.unwrap_or(g.clock);
        g.tree.put_file("import", path, MemFile { data, mtime })?;
        Ok(())
    }

    /// Seed a directory without touching the dirty log.
    pub fn import_dir(&self, path: &VfsPath) -> VfsResult<()> {
        self.lock().tree.create_dir_all(path)?;
        Ok(())
    }

    /// Drain the coalesced dirty log (oldest-path-first order; the records
    /// are per-path final states, so apply order does not matter).
    pub fn take_dirty(&self) -> Vec<DirtyEntry> {
        let mut g = self.lock();
        std::mem::take(&mut g.dirty)
            .into_iter()
            .map(|(p, kind)| DirtyEntry { path: VfsPath::new(&p).expect("dirty keys canonical"), kind })
            .collect()
    }

    /// True if any unflushed mutation exists.
    pub fn is_dirty(&self) -> bool {
        !self.lock().dirty.is_empty()
    }

    /// Snapshot-out: every node, sorted by path.
    pub fn export(&self) -> Vec<SnapshotEntry> {
        let g = self.lock();
        g.tree
            .iter()
            .map(|(path, node)| match node {
                Node::Dir => SnapshotEntry { path, data: None, mtime_ms: None },
                Node::File(f) => SnapshotEntry {
                    path,
                    data: Some(f.data.clone()),
                    mtime_ms: Some(f.mtime),
                },
            })
            .collect()
    }
}

impl Vfs for MemFs {
    fn metadata(&self, path: &VfsPath) -> VfsResult<Metadata> {
        self.lock().tree.metadata(path)
    }

    fn read(&self, path: &VfsPath) -> VfsResult<Vec<u8>> {
        Ok(self.lock().tree.file("read", path)?.data.clone())
    }

    fn write(&self, path: &VfsPath, data: &[u8]) -> VfsResult<()> {
        let mut g = self.lock();
        g.clock += 1;
        let mtime = g.clock;
        g.tree.put_file("write", path, MemFile { data: data.to_vec(), mtime })?;
        g.mark(path, DirtyKind::PutFile);
        Ok(())
    }

    fn read_dir(&self, path: &VfsPath) -> VfsResult<Vec<DirEntry>> {
        self.lock().tree.read_dir(path)
    }

    fn create_dir_all(&self, path: &VfsPath) -> VfsResult<()> {
        let mut g = self.lock();
        let created = g.tree.create_dir_all(path)?;
        for d in created {
            g.mark(&d, DirtyKind::PutDir);
        }
        Ok(())
    }

    fn remove_file(&self, path: &VfsPath) -> VfsResult<()> {
        let mut g = self.lock();
        g.tree.remove_file(path)?;
        g.mark(path, DirtyKind::Delete);
        Ok(())
    }

    fn remove_dir(&self, path: &VfsPath) -> VfsResult<()> {
        let mut g = self.lock();
        g.tree.remove_dir(path)?;
        g.mark(path, DirtyKind::Delete);
        Ok(())
    }

    fn remove_dir_all(&self, path: &VfsPath) -> VfsResult<()> {
        let mut g = self.lock();
        let removed = g.tree.remove_dir_all(path)?;
        for (p, _) in removed {
            g.mark(&p, DirtyKind::Delete);
        }
        Ok(())
    }

    fn rename(&self, from: &VfsPath, to: &VfsPath) -> VfsResult<()> {
        let mut g = self.lock();
        let (moves, _replaced) = g.tree.rename(from, to)?;
        for (old, new) in moves {
            g.mark(&old, DirtyKind::Delete);
            let kind = if g.tree.is_dir(&new) { DirtyKind::PutDir } else { DirtyKind::PutFile };
            g.mark(&new, kind);
        }
        Ok(())
    }
}
