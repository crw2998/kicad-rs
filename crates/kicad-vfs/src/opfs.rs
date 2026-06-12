//! OPFS backend (wasm32 only): synchronous filesystem on top of
//! `FileSystemSyncAccessHandle`, using a **pre-opened handle pool**.
//!
//! # Why a pool
//!
//! Inside a Web Worker, OPFS sync access handles give true synchronous
//! read/write/truncate/flush — but *acquiring* a handle
//! (`createSyncAccessHandle`), creating files, and walking directories are
//! all async-only. The ported engine performs IO it discovers mid-call
//! (hierarchical schematics load sub-sheets found during parsing; saves
//! create temp files), so the backend must be able to create and open
//! "files" without awaiting anything.
//!
//! The solution (proven by wa-sqlite's AccessHandlePoolVFS) is to make every
//! async acquisition happen at *mount time*: the backend owns a flat pool of
//! OPFS files (`pool/f<id>`), keeps a sync access handle open for each, and
//! stores the logical namespace (canonical VfsPath → pool id) in a manifest
//! file (`pool/m`) that is rewritten after every metadata mutation. Logical
//! directories, renames and the tmp+rename atomic-save pattern are pure
//! manifest edits — no async, and rename is atomic at the manifest level.
//!
//! Creating a *new* logical file consumes a pre-opened **spare** handle.
//! When spares run low the worker calls [`OpfsFs::top_up_spares`] between
//! RPC calls (see `web/src/worker.ts`); if a burst exhausts the pool
//! mid-call, the operation fails with `NoSpace` ("handle pool exhausted")
//! and the client can retry after a top-up. Mount default is 64 spares,
//! topped back up after every RPC — far beyond what one engine call creates.
//!
//! # Crash consistency
//!
//! Data writes go: pool-file write → `flush()` → manifest rewrite →
//! manifest `flush()`. A crash between the two leaves the *old* manifest
//! pointing at the old (or partially new) pool file — which is why the
//! engine-level save path uses `atomic_write` (write temp, rename): the
//! destination's manifest entry only flips in the rename step, after the
//! temp file's data is fully flushed. Orphaned pool files (created but never
//! recorded) are reused automatically: ids are allocated from the manifest's
//! free-list/`next_id`, and `getFileHandle(create: true)` is idempotent.
//! Stale manifest `len` fields (crash after data flush, before manifest
//! flush, on an *existing* file) are healed at mount by trusting
//! `getSize()` on the real handle.
//!
//! # Locking
//!
//! OPFS allows one open sync access handle per file. The pool therefore has
//! a single owner; a second tab/worker mounting the same directory gets
//! `NoModificationAllowedError` → [`VfsErrorKind::Busy`]. Multi-tab
//! coordination (e.g. Web Locks) is the embedder's job, above the VFS.
//!
//! # JS boundary
//!
//! Kept deliberately thin and enumerable — everything the backend ever
//! calls across the boundary:
//!
//! | call | when |
//! |---|---|
//! | `FileSystemDirectoryHandle.getDirectoryHandle(name, {create})` | mount |
//! | `FileSystemDirectoryHandle.getFileHandle(name, {create})` | mount / top-up |
//! | `FileSystemFileHandle.createSyncAccessHandle()` | mount / top-up |
//! | `SyncAccessHandle.{read,write}(buf, {at})` | every IO op (sync) |
//! | `SyncAccessHandle.{getSize,truncate,flush,close}` | IO ops / unmount (sync) |
//! | `Date.now()` | mtimes |
//!
//! Runtime verification needs a real browser worker (later in the phase);
//! until then this module is kept compiling under
//! `--target wasm32-unknown-unknown` and the logic shared with `MemFs`
//! (`FsTree`) is covered by the native contract suite.

use crate::error::{VfsError, VfsErrorKind, VfsResult};
use crate::path::VfsPath;
use crate::traits::{DirEntry, Metadata, Vfs};
use crate::tree::{FilePayload, FsTree, Node};
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetDirectoryOptions,
    FileSystemGetFileOptions, FileSystemReadWriteOptions, FileSystemSyncAccessHandle,
};

const POOL_DIR: &str = "pool";
const MANIFEST_FILE: &str = "m";

fn pool_file_name(id: u32) -> String {
    format!("f{id}")
}

/// Map a JS exception to a `VfsError`. DOMException names are the only
/// structured error channel OPFS has.
fn js_err(op: &'static str, path: &str, e: JsValue) -> VfsError {
    let (kind, msg) = match e.dyn_ref::<web_sys::DomException>() {
        Some(dom) => {
            let kind = match dom.name().as_str() {
                "NotFoundError" => VfsErrorKind::NotFound,
                "TypeMismatchError" => VfsErrorKind::NotADirectory,
                "NoModificationAllowedError" | "InvalidStateError" | "NotAllowedError"
                | "SecurityError" => VfsErrorKind::Busy,
                "QuotaExceededError" => VfsErrorKind::NoSpace,
                _ => VfsErrorKind::Other,
            };
            (kind, format!("{}: {}", dom.name(), dom.message()))
        }
        None => (VfsErrorKind::Other, format!("{e:?}")),
    };
    VfsError::with_msg(kind, op, path, msg)
}

fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

/// Manifest schema (`pool/m`, JSON). Version 1.
mod manifest {
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeMap;

    #[derive(Debug, Serialize, Deserialize)]
    pub struct FileEntry {
        pub id: u32,
        pub len: u64,
        pub mtime: u64,
    }

    #[derive(Debug, Default, Serialize, Deserialize)]
    pub struct Manifest {
        pub version: u32,
        /// Next never-used pool id.
        pub next_id: u32,
        /// Pool ids whose files exist but are unmapped and have no open
        /// handle (recycled). Reused before `next_id` grows.
        pub free: Vec<u32>,
        /// All logical directories (sorted; parents before children).
        pub dirs: Vec<String>,
        /// Logical path → pool entry.
        pub files: BTreeMap<String, FileEntry>,
    }
}

/// File payload stored in the shared `FsTree`.
#[derive(Debug, Clone)]
struct PoolRef {
    id: u32,
    len: u64,
    mtime: u64,
}

impl FilePayload for PoolRef {
    fn len(&self) -> u64 {
        self.len
    }
    fn mtime_ms(&self) -> Option<u64> {
        Some(self.mtime)
    }
}

pub struct OpfsMountOptions {
    /// Spare handles to keep pre-opened for new-file creation. Each spare is
    /// an empty OPFS file with an open sync access handle.
    pub spare_handles: usize,
}

impl Default for OpfsMountOptions {
    fn default() -> Self {
        OpfsMountOptions { spare_handles: 64 }
    }
}

struct Inner {
    tree: FsTree<PoolRef>,
    /// Open handle per pool id — every mapped file and every spare.
    handles: HashMap<u32, FileSystemSyncAccessHandle>,
    /// Pool ids with open handles, truncated to 0, ready to become files.
    spares: Vec<u32>,
    /// Pool ids whose files exist but have no open handle (recycled after
    /// the handle was consumed elsewhere; reopened by `top_up_spares`).
    free: Vec<u32>,
    next_id: u32,
    manifest_handle: FileSystemSyncAccessHandle,
    /// Kept for `top_up_spares`.
    pool_dir: FileSystemDirectoryHandle,
    /// Non-fatal repairs performed at mount (self-healed manifest drift).
    warnings: Vec<String>,
}

/// The OPFS-backed [`Vfs`]. Single-threaded by nature (`!Send`): it lives
/// on the worker thread that mounted it. Hold it via
/// [`crate::VfsHandle`] (`Rc<dyn Vfs>` on wasm32).
pub struct OpfsFs {
    inner: RefCell<Inner>,
}

// ---------------------------------------------------------------------------
// async boundary: mount / top-up / unmount
// ---------------------------------------------------------------------------

async fn get_dir(
    parent: &FileSystemDirectoryHandle,
    name: &str,
    create: bool,
) -> VfsResult<FileSystemDirectoryHandle> {
    let opts = FileSystemGetDirectoryOptions::new();
    opts.set_create(create);
    let p = parent.get_directory_handle_with_options(name, &opts);
    let v = JsFuture::from(p).await.map_err(|e| js_err("mount", name, e))?;
    v.dyn_into().map_err(|e| js_err("mount", name, e))
}

async fn get_file(
    parent: &FileSystemDirectoryHandle,
    name: &str,
    create: bool,
) -> VfsResult<FileSystemFileHandle> {
    let opts = FileSystemGetFileOptions::new();
    opts.set_create(create);
    let p = parent.get_file_handle_with_options(name, &opts);
    let v = JsFuture::from(p).await.map_err(|e| js_err("mount", name, e))?;
    v.dyn_into().map_err(|e| js_err("mount", name, e))
}

async fn open_sync_handle(
    file: &FileSystemFileHandle,
    name: &str,
) -> VfsResult<FileSystemSyncAccessHandle> {
    let v = JsFuture::from(file.create_sync_access_handle())
        .await
        .map_err(|e| js_err("mount", name, e))?;
    v.dyn_into().map_err(|e| js_err("mount", name, e))
}

impl OpfsFs {
    /// Mount the pool that lives under `root` (typically a project-specific
    /// subdirectory of `navigator.storage.getDirectory()`, obtained by the
    /// worker bootstrap and passed across the wasm boundary by kicad-wasm).
    ///
    /// Async (handle acquisition); everything after mount is sync except
    /// [`OpfsFs::top_up_spares`] and [`OpfsFs::unmount`].
    pub async fn mount(
        root: FileSystemDirectoryHandle,
        opts: OpfsMountOptions,
    ) -> VfsResult<OpfsFs> {
        let pool_dir = get_dir(&root, POOL_DIR, true).await?;

        // Manifest handle also serves as the pool's exclusive lock: if
        // another mount holds it, this fails with Busy.
        let manifest_file = get_file(&pool_dir, MANIFEST_FILE, true).await?;
        let manifest_handle = open_sync_handle(&manifest_file, MANIFEST_FILE).await?;

        // Read + parse the manifest (sync from here).
        let m = read_manifest(&manifest_handle)?;
        let mut warnings = Vec::new();

        // Rebuild the logical tree.
        let mut tree: FsTree<PoolRef> = FsTree::new();
        for d in &m.dirs {
            let p = VfsPath::new(d)
                .map_err(|e| VfsError::with_msg(VfsErrorKind::Other, "mount", d, e.to_string()))?;
            tree.create_dir_all(&p)?;
        }

        // Open a handle per mapped file, self-healing manifest drift.
        let mut handles: HashMap<u32, FileSystemSyncAccessHandle> = HashMap::new();
        for (path_str, entry) in &m.files {
            let path = match VfsPath::new(path_str) {
                Ok(p) => p,
                Err(_) => {
                    warnings.push(format!("dropped malformed manifest path {path_str:?}"));
                    continue;
                }
            };
            let fname = pool_file_name(entry.id);
            let fh = match get_file(&pool_dir, &fname, false).await {
                Ok(fh) => fh,
                Err(e) if e.kind == VfsErrorKind::NotFound => {
                    warnings.push(format!(
                        "pool file {fname} missing for {path_str}; entry dropped"
                    ));
                    continue;
                }
                Err(e) => return Err(e),
            };
            let h = open_sync_handle(&fh, &fname).await?;
            // Trust the real size over the manifest (heals a crash between
            // data flush and manifest flush).
            let real_len = h.get_size().map_err(|e| js_err("mount", path_str, e))? as u64;
            if real_len != entry.len {
                warnings.push(format!(
                    "size drift on {path_str}: manifest {} vs pool {real_len}; healed",
                    entry.len
                ));
            }
            if let Some(parent) = path.parent() {
                // Manifest dirs should already cover this; be lenient.
                tree.create_dir_all(&parent)?;
            }
            tree.put_file(
                "mount",
                &path,
                PoolRef { id: entry.id, len: real_len, mtime: entry.mtime },
            )?;
            handles.insert(entry.id, h);
        }

        let mut inner = Inner {
            tree,
            handles,
            spares: Vec::new(),
            free: m.free.clone(),
            next_id: m.next_id,
            manifest_handle,
            pool_dir,
            warnings,
        };

        // Pre-open spare handles for sync file creation.
        top_up(&mut inner, opts.spare_handles).await?;

        // Persist the healed, consistent view.
        write_manifest(&inner)?;
        Ok(OpfsFs { inner: RefCell::new(inner) })
    }

    /// Refill the spare-handle pool to `target`. Call between RPCs (the
    /// worker scaffolding does this automatically after each engine call).
    /// Returns the number of spares now available.
    pub async fn top_up_spares(&self, target: usize) -> VfsResult<usize> {
        // RefCell discipline: compute what to open without holding a borrow
        // across awaits.
        loop {
            let (id, pool_dir) = {
                let mut inner = self.inner.borrow_mut();
                if inner.spares.len() >= target {
                    write_manifest(&inner)?;
                    return Ok(inner.spares.len());
                }
                let id = inner.free.pop().unwrap_or_else(|| {
                    let id = inner.next_id;
                    inner.next_id += 1;
                    id
                });
                (id, inner.pool_dir.clone())
            };
            let fname = pool_file_name(id);
            let fh = get_file(&pool_dir, &fname, true).await?;
            let h = open_sync_handle(&fh, &fname).await?;
            h.truncate_with_f64(0.0).map_err(|e| js_err("top_up", &fname, e))?;
            let mut inner = self.inner.borrow_mut();
            inner.handles.insert(id, h);
            inner.spares.push(id);
        }
    }

    /// Spares currently available (the worker uses this to decide whether a
    /// top-up is worth scheduling).
    pub fn spare_count(&self) -> usize {
        self.inner.borrow().spares.len()
    }

    /// Drain mount-time self-heal warnings (for surfacing in the worker log).
    pub fn take_warnings(&self) -> Vec<String> {
        std::mem::take(&mut self.inner.borrow_mut().warnings)
    }

    /// Flush + close every handle, releasing the OPFS locks. The `OpfsFs`
    /// is consumed; a new `mount` is required afterwards.
    pub fn unmount(self) -> VfsResult<()> {
        let inner = self.inner.into_inner();
        write_manifest(&inner)?;
        for (_, h) in inner.handles {
            let _ = h.flush();
            h.close();
        }
        inner.manifest_handle.close();
        Ok(())
    }
}

/// Shared by mount (no RefCell yet) — open spares directly into `inner`.
async fn top_up(inner: &mut Inner, target: usize) -> VfsResult<()> {
    while inner.spares.len() < target {
        let id = inner.free.pop().unwrap_or_else(|| {
            let id = inner.next_id;
            inner.next_id += 1;
            id
        });
        let fname = pool_file_name(id);
        let fh = get_file(&inner.pool_dir, &fname, true).await?;
        let h = open_sync_handle(&fh, &fname).await?;
        h.truncate_with_f64(0.0).map_err(|e| js_err("top_up", &fname, e))?;
        inner.handles.insert(id, h);
        inner.spares.push(id);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// sync plumbing
// ---------------------------------------------------------------------------

fn read_manifest(h: &FileSystemSyncAccessHandle) -> VfsResult<manifest::Manifest> {
    let len = h.get_size().map_err(|e| js_err("mount", MANIFEST_FILE, e))? as usize;
    if len == 0 {
        return Ok(manifest::Manifest { version: 1, ..Default::default() });
    }
    let bytes = read_all(h, len, MANIFEST_FILE)?;
    serde_json::from_slice(&bytes).map_err(|e| {
        VfsError::with_msg(
            VfsErrorKind::Other,
            "mount",
            MANIFEST_FILE,
            format!("corrupt pool manifest: {e}"),
        )
    })
}

fn write_manifest(inner: &Inner) -> VfsResult<()> {
    let mut m = manifest::Manifest {
        version: 1,
        next_id: inner.next_id,
        free: inner.free.clone(),
        dirs: Vec::new(),
        files: Default::default(),
    };
    for (path, node) in inner.tree.iter() {
        match node {
            Node::Dir => m.dirs.push(path.as_str().to_string()),
            Node::File(f) => {
                m.files.insert(
                    path.as_str().to_string(),
                    manifest::FileEntry { id: f.id, len: f.len, mtime: f.mtime },
                );
            }
        }
    }
    let json = serde_json::to_vec(&m).map_err(|e| {
        VfsError::with_msg(VfsErrorKind::Other, "manifest", MANIFEST_FILE, e.to_string())
    })?;
    write_all(&inner.manifest_handle, &json, MANIFEST_FILE)?;
    Ok(())
}

fn read_all(h: &FileSystemSyncAccessHandle, len: usize, what: &str) -> VfsResult<Vec<u8>> {
    let mut buf = vec![0u8; len];
    let mut off = 0usize;
    let opts = FileSystemReadWriteOptions::new();
    while off < len {
        opts.set_at(off as f64);
        let n = h
            .read_with_u8_array_and_options(&mut buf[off..], &opts)
            .map_err(|e| js_err("read", what, e))? as usize;
        if n == 0 {
            break; // file shorter than expected (shrunk between stat & read)
        }
        off += n;
    }
    buf.truncate(off);
    Ok(buf)
}

/// Overwrite the whole file: positioned writes, truncate to final length,
/// flush (the durability point the crash-consistency story relies on).
fn write_all(h: &FileSystemSyncAccessHandle, data: &[u8], what: &str) -> VfsResult<()> {
    let mut off = 0usize;
    let opts = FileSystemReadWriteOptions::new();
    while off < data.len() {
        opts.set_at(off as f64);
        let n = h
            .write_with_u8_array_and_options(&data[off..], &opts)
            .map_err(|e| js_err("write", what, e))? as usize;
        if n == 0 {
            return Err(VfsError::with_msg(
                VfsErrorKind::NoSpace,
                "write",
                what,
                "OPFS write made no progress",
            ));
        }
        off += n;
    }
    h.truncate_with_f64(data.len() as f64).map_err(|e| js_err("write", what, e))?;
    h.flush().map_err(|e| js_err("write", what, e))?;
    Ok(())
}

impl Inner {
    /// Recycle a no-longer-mapped pool file: keep its open handle as a
    /// spare (truncated), so deletes give capacity straight back.
    fn recycle(&mut self, payload: PoolRef) -> VfsResult<()> {
        if let Some(h) = self.handles.get(&payload.id) {
            let fname = pool_file_name(payload.id);
            h.truncate_with_f64(0.0).map_err(|e| js_err("recycle", &fname, e))?;
            h.flush().map_err(|e| js_err("recycle", &fname, e))?;
            self.spares.push(payload.id);
        } else {
            // No open handle (shouldn't happen for mapped files) — park the
            // id for the async top-up to reopen.
            self.free.push(payload.id);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Vfs impl
// ---------------------------------------------------------------------------

impl Vfs for OpfsFs {
    fn metadata(&self, path: &VfsPath) -> VfsResult<Metadata> {
        self.inner.borrow().tree.metadata(path)
    }

    fn read(&self, path: &VfsPath) -> VfsResult<Vec<u8>> {
        let inner = self.inner.borrow();
        let f = inner.tree.file("read", path)?;
        let h = inner.handles.get(&f.id).ok_or_else(|| {
            VfsError::with_msg(VfsErrorKind::Other, "read", path.as_str(), "handle lost")
        })?;
        let len = h.get_size().map_err(|e| js_err("read", path.as_str(), e))? as usize;
        read_all(h, len, path.as_str())
    }

    fn write(&self, path: &VfsPath, data: &[u8]) -> VfsResult<()> {
        let mut guard = self.inner.borrow_mut();
        // Single deref so field borrows split (handles vs tree vs spares).
        let inner: &mut Inner = &mut guard;
        // Existing file: overwrite in place.
        if let Ok(f) = inner.tree.file("write", path) {
            let id = f.id;
            let h = inner.handles.get(&id).ok_or_else(|| {
                VfsError::with_msg(VfsErrorKind::Other, "write", path.as_str(), "handle lost")
            })?;
            write_all(h, data, path.as_str())?;
            let f = inner.tree.file_mut("write", path)?;
            f.len = data.len() as u64;
            f.mtime = now_ms();
            return write_manifest(inner);
        }
        // New file: validate the tree op *first* (cheap dry-run via
        // metadata/parent checks happen inside put_file), then bind a spare.
        let id = match inner.spares.last() {
            Some(&id) => id,
            None => {
                return Err(VfsError::with_msg(
                    VfsErrorKind::NoSpace,
                    "write",
                    path.as_str(),
                    "OPFS handle pool exhausted; top_up_spares required",
                ));
            }
        };
        let payload = PoolRef { id, len: data.len() as u64, mtime: now_ms() };
        inner.tree.put_file("write", path, payload)?; // errors leave the spare untouched
        inner.spares.pop();
        let h = inner.handles.get(&id).expect("spare handles are always open");
        if let Err(e) = write_all(h, data, path.as_str()) {
            // Roll back so the manifest never records a file whose data
            // write failed (e.g. quota exceeded mid-write).
            let _ = h.truncate_with_f64(0.0);
            let _ = inner.tree.remove_file(path);
            inner.spares.push(id);
            return Err(e);
        }
        write_manifest(inner)
    }

    fn read_dir(&self, path: &VfsPath) -> VfsResult<Vec<DirEntry>> {
        self.inner.borrow().tree.read_dir(path)
    }

    fn create_dir_all(&self, path: &VfsPath) -> VfsResult<()> {
        let mut inner = self.inner.borrow_mut();
        let created = inner.tree.create_dir_all(path)?;
        if created.is_empty() {
            return Ok(());
        }
        write_manifest(&inner)
    }

    fn remove_file(&self, path: &VfsPath) -> VfsResult<()> {
        let mut inner = self.inner.borrow_mut();
        let payload = inner.tree.remove_file(path)?;
        inner.recycle(payload)?;
        write_manifest(&inner)
    }

    fn remove_dir(&self, path: &VfsPath) -> VfsResult<()> {
        let mut inner = self.inner.borrow_mut();
        inner.tree.remove_dir(path)?;
        write_manifest(&inner)
    }

    fn remove_dir_all(&self, path: &VfsPath) -> VfsResult<()> {
        let mut inner = self.inner.borrow_mut();
        let removed = inner.tree.remove_dir_all(path)?;
        for (_, payload) in removed {
            if let Some(p) = payload {
                inner.recycle(p)?;
            }
        }
        write_manifest(&inner)
    }

    fn rename(&self, from: &VfsPath, to: &VfsPath) -> VfsResult<()> {
        let mut inner = self.inner.borrow_mut();
        let (moves, replaced) = inner.tree.rename(from, to)?;
        if moves.is_empty() && replaced.is_none() {
            return Ok(()); // rename-to-self no-op
        }
        if let Some(p) = replaced {
            inner.recycle(p)?;
        }
        write_manifest(&inner)
    }

    fn flush(&self) -> VfsResult<()> {
        let inner = self.inner.borrow();
        for (id, h) in &inner.handles {
            h.flush()
                .map_err(|e| js_err("flush", &pool_file_name(*id), e))?;
        }
        write_manifest(&inner)
    }
}
