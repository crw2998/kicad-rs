//! wasm32-only worker seam: the free functions `web/src/worker.ts` calls to
//! mount storage and drain the write-behind log, plus a process-global
//! [`Session`] the worker dispatches against.
//!
//! Topology (architecture §2): one worker = one module instance = one mounted
//! VFS = one `Session`. The worker boots, mounts storage (OPFS primary /
//! IndexedDB-over-MemFs fallback), then drives the kiapi surface through the
//! exported `Session` class. This module owns the global VFS+Session and the
//! mount/dirty seam; the `Session` methods themselves are in `session.rs`.
//!
//! Seam function names are centralized in `web/src/worker.ts` (`Seam`); they are
//! kept in sync here.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use web_sys::FileSystemDirectoryHandle;

use kicad_vfs::{DirtyKind, MemFs, OpfsFs, OpfsMountOptions, Vfs, VfsHandle, VfsPath};

use crate::session::Session;
use crate::types::{DirtyChange, NodeKind, SnapshotEntry};
use crate::vfs::SessionVfs;

/// The mounted backend, kept so the seam can run backend-specific ops
/// (`MemFs` dirty-log / import; `OpfsFs` spare pool).
enum Backend {
    Mem(Rc<MemFs>),
    Opfs(Rc<OpfsFs>),
}

struct SeamState {
    backend: Backend,
    handle: VfsHandle,
}

thread_local! {
    static STATE: RefCell<Option<SeamState>> = const { RefCell::new(None) };
}

fn set_state(backend: Backend, handle: VfsHandle) {
    STATE.with(|s| *s.borrow_mut() = Some(SeamState { backend, handle }));
}

/// The mounted VFS handle, or `None` if no `vfs_mount_*` has run.
fn mounted_handle() -> Option<VfsHandle> {
    STATE.with(|s| s.borrow().as_ref().map(|st| st.handle.clone()))
}

/// True once storage is mounted (the worker checks this before dispatching).
#[wasm_bindgen(js_name = vfsIsMounted)]
pub fn vfs_is_mounted() -> bool {
    STATE.with(|s| s.borrow().is_some())
}

// ---- IndexedDB / Node tier: MemFs mount + write-behind --------------------

/// `vfs_mount_memory(entries)`: seed an in-memory VFS from a snapshot (does NOT
/// dirty), then install it as the session VFS. The worker calls this on the
/// IndexedDB tier (entries loaded from IndexedDB) and the volatile fallback
/// (empty entries).
#[wasm_bindgen]
pub fn vfs_mount_memory(entries: Vec<SnapshotEntry>) -> Result<(), JsValue> {
    let mem = Rc::new(MemFs::new());
    for e in entries {
        let path = VfsPath::root()
            .join(&e.path)
            .map_err(|err| JsValue::from_str(&err.to_string()))?;
        match e.kind {
            NodeKind::Dir => {
                mem.create_dir_all(&path).map_err(|err| JsValue::from_str(&err.to_string()))?;
            }
            NodeKind::File => {
                let data = e.data.unwrap_or_default();
                mem.import(&path, data, e.mtime_ms)
                    .map_err(|err| JsValue::from_str(&err.to_string()))?;
            }
        }
    }
    let handle: VfsHandle = mem.clone();
    set_state(Backend::Mem(mem), handle);
    Ok(())
}

/// `vfs_take_dirty()`: drain the MemFs coalesced dirty log, attaching current
/// file bytes for `put-file` records (write-behind to IndexedDB). No-op (empty)
/// on the OPFS tier, which flushes synchronously.
#[wasm_bindgen]
pub fn vfs_take_dirty() -> Result<Vec<DirtyChange>, JsValue> {
    STATE.with(|s| {
        let g = s.borrow();
        let mem = match g.as_ref().map(|st| &st.backend) {
            Some(Backend::Mem(m)) => m,
            _ => return Ok(Vec::new()),
        };
        let mut out = Vec::new();
        for d in mem.take_dirty() {
            let (kind, data, mtime) = match d.kind {
                DirtyKind::PutFile => {
                    // The coalesced log refers to current state; the read succeeds.
                    let bytes = mem.read(&d.path).map_err(|e| JsValue::from_str(&e.to_string()))?;
                    let mtime = mem.metadata(&d.path).ok().and_then(|m| m.mtime_ms);
                    ("put-file".to_string(), Some(bytes), mtime)
                }
                DirtyKind::PutDir => ("put-dir".to_string(), None, None),
                DirtyKind::Delete => ("delete".to_string(), None, None),
            };
            out.push(DirtyChange { path: d.path.as_str().to_string(), kind, data, mtime_ms: mtime });
        }
        Ok(out)
    })
}

// ---- OPFS primary tier: handle-pool mount --------------------------------

/// `vfs_mount_opfs(dir, spares)`: open the OPFS handle pool under `dir` and
/// install it as the session VFS (async: handle acquisition).
#[wasm_bindgen]
pub async fn vfs_mount_opfs(dir: FileSystemDirectoryHandle, spares: usize) -> Result<(), JsValue> {
    let opfs = OpfsFs::mount(dir, OpfsMountOptions { spare_handles: spares })
        .await
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    let opfs = Rc::new(opfs);
    let handle: VfsHandle = opfs.clone();
    set_state(Backend::Opfs(opfs), handle);
    Ok(())
}

/// `vfs_opfs_spare_count()`: spare handles available for sync file creation.
#[wasm_bindgen]
pub fn vfs_opfs_spare_count() -> usize {
    STATE.with(|s| match s.borrow().as_ref().map(|st| &st.backend) {
        Some(Backend::Opfs(o)) => o.spare_count(),
        _ => 0,
    })
}

/// `vfs_opfs_top_up(target)`: refill the spare-handle pool toward `target`
/// (async: handle acquisition). Returns the new spare count.
#[wasm_bindgen]
pub async fn vfs_opfs_top_up(target: usize) -> Result<usize, JsValue> {
    // Clone the Rc out of the thread-local so the borrow does not span the await.
    let opfs = STATE.with(|s| match s.borrow().as_ref().map(|st| &st.backend) {
        Some(Backend::Opfs(o)) => Some(o.clone()),
        _ => None,
    });
    match opfs {
        Some(o) => o.top_up_spares(target).await.map_err(|e| JsValue::from_str(&e.to_string())),
        None => Ok(0),
    }
}

/// `vfs_opfs_take_warnings()`: drain any mount/heal warnings.
#[wasm_bindgen]
pub fn vfs_opfs_take_warnings() -> Vec<String> {
    STATE.with(|s| match s.borrow().as_ref().map(|st| &st.backend) {
        Some(Backend::Opfs(o)) => o.take_warnings(),
        _ => Vec::new(),
    })
}

// ---- session construction over the mounted VFS ---------------------------

#[wasm_bindgen]
impl Session {
    /// Construct a `Session` over the VFS the worker just mounted
    /// (`vfs_mount_opfs` / `vfs_mount_memory`). The worker calls this once after
    /// mount, then dispatches RPC methods against the returned object
    /// (`dispatch = (m, p) => session[m](...p)`). Errors if nothing is mounted.
    #[wasm_bindgen(js_name = mounted)]
    pub fn mounted() -> Result<Session, JsValue> {
        match mounted_handle() {
            Some(handle) => Ok(Session::from_vfs(SessionVfs::new(handle))),
            None => Err(JsValue::from_str(
                "kicad-wasm: no storage mounted (call vfs_mount_* first)",
            )),
        }
    }
}
