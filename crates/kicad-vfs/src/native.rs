//! Native `std::fs` backend (rooted).
//!
//! `NativeFs` maps the VFS namespace onto a host directory, chroot-style:
//! VFS `"/a/b"` is host `<root>/a/b`. Identical path semantics across
//! backends fall out for free (every backend sees one absolute, `/`-rooted,
//! lexically-normalized namespace), the contract tests can pin VFS behavior
//! against real `std::fs`, and native parity runs are sandboxed to their
//! corpus directory by construction.
//!
//! Escape safety is *lexical*: `..` clamps at the VFS root during `VfsPath`
//! normalization, so no VfsPath can name a host path outside `root`.
//! Symlinks under `root` are followed (std::fs behavior) and are not treated
//! as a security boundary — this backend is for tests and parity runs, not
//! untrusted input.
//!
//! Unix-only in practice (host paths are joined with the UTF-8 segment
//! list; Windows reserved names/separators are not special-cased).

use crate::error::{VfsError, VfsErrorKind, VfsResult};
use crate::path::VfsPath;
use crate::traits::{DirEntry, FileKind, Metadata, Vfs};
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

#[derive(Debug)]
pub struct NativeFs {
    root: PathBuf,
}

impl NativeFs {
    /// Create a backend rooted at an existing host directory.
    pub fn new(root: impl Into<PathBuf>) -> VfsResult<NativeFs> {
        let root = root.into();
        let md = std::fs::metadata(&root)
            .map_err(|e| map_io("open_root", &root.to_string_lossy(), e))?;
        if !md.is_dir() {
            return Err(VfsError::new(
                VfsErrorKind::NotADirectory,
                "open_root",
                root.to_string_lossy(),
            ));
        }
        Ok(NativeFs { root })
    }

    /// Host directory this VFS is rooted at.
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    /// VFS path → host path. Purely syntactic; normalization already
    /// happened in `VfsPath`, so a simple join cannot escape `root`.
    pub fn host_path(&self, path: &VfsPath) -> PathBuf {
        let mut p = self.root.clone();
        for seg in path.components() {
            p.push(seg);
        }
        p
    }
}

fn map_io(op: &'static str, path: &str, e: std::io::Error) -> VfsError {
    VfsError::with_msg(e.kind().into(), op, path, e.to_string())
}

fn mtime_ms(md: &std::fs::Metadata) -> Option<u64> {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

impl Vfs for NativeFs {
    fn metadata(&self, path: &VfsPath) -> VfsResult<Metadata> {
        let host = self.host_path(path);
        let md = std::fs::metadata(&host).map_err(|e| map_io("metadata", path.as_str(), e))?;
        Ok(Metadata {
            kind: if md.is_dir() { FileKind::Dir } else { FileKind::File },
            len: if md.is_dir() { 0 } else { md.len() },
            mtime_ms: if md.is_dir() { None } else { mtime_ms(&md) },
        })
    }

    fn read(&self, path: &VfsPath) -> VfsResult<Vec<u8>> {
        std::fs::read(self.host_path(path)).map_err(|e| map_io("read", path.as_str(), e))
    }

    fn write(&self, path: &VfsPath, data: &[u8]) -> VfsResult<()> {
        std::fs::write(self.host_path(path), data).map_err(|e| {
            // Linux reports open("dir", O_WRONLY) as EISDIR already; map_io
            // handles it. ENOENT/ENOTDIR parent cases likewise.
            map_io("write", path.as_str(), e)
        })
    }

    fn read_dir(&self, path: &VfsPath) -> VfsResult<Vec<DirEntry>> {
        let host = self.host_path(path);
        let rd = std::fs::read_dir(&host).map_err(|e| map_io("read_dir", path.as_str(), e))?;
        let mut out = Vec::new();
        for entry in rd {
            let entry = entry.map_err(|e| map_io("read_dir", path.as_str(), e))?;
            let name = match entry.file_name().into_string() {
                Ok(n) => n,
                // Non-UTF-8 host names cannot be represented in the VFS
                // namespace; skip them (documented backend limitation).
                Err(_) => continue,
            };
            let ft = entry.file_type().map_err(|e| map_io("read_dir", path.as_str(), e))?;
            let kind = if ft.is_dir() { FileKind::Dir } else { FileKind::File };
            let child = path.join(&name).map_err(|mut e| {
                e.op = "read_dir";
                e
            })?;
            out.push(DirEntry { name, path: child, kind });
        }
        // Contract: deterministic, sorted by name (std::fs is unordered).
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn create_dir_all(&self, path: &VfsPath) -> VfsResult<()> {
        std::fs::create_dir_all(self.host_path(path))
            .map_err(|e| map_io("create_dir_all", path.as_str(), e))
    }

    fn remove_file(&self, path: &VfsPath) -> VfsResult<()> {
        std::fs::remove_file(self.host_path(path))
            .map_err(|e| map_io("remove_file", path.as_str(), e))
    }

    fn remove_dir(&self, path: &VfsPath) -> VfsResult<()> {
        if path.is_root() {
            // Match FsTree: rmdir("/") is Busy; never remove the host root.
            return Err(VfsError::new(VfsErrorKind::Busy, "remove_dir", path.as_str()));
        }
        std::fs::remove_dir(self.host_path(path))
            .map_err(|e| map_io("remove_dir", path.as_str(), e))
    }

    fn remove_dir_all(&self, path: &VfsPath) -> VfsResult<()> {
        if path.is_root() {
            // Empty the root but keep it (FsTree semantics).
            for entry in self.read_dir(path)? {
                match entry.kind {
                    FileKind::Dir => self.remove_dir_all(&entry.path)?,
                    FileKind::File => self.remove_file(&entry.path)?,
                }
            }
            return Ok(());
        }
        let host = self.host_path(path);
        let md = std::fs::symlink_metadata(&host)
            .map_err(|e| map_io("remove_dir_all", path.as_str(), e))?;
        if !md.is_dir() {
            // std::fs::remove_dir_all on a file succeeds on some platforms;
            // the VFS contract is strict (NotADirectory), matching FsTree.
            return Err(VfsError::new(
                VfsErrorKind::NotADirectory,
                "remove_dir_all",
                path.as_str(),
            ));
        }
        std::fs::remove_dir_all(&host).map_err(|e| map_io("remove_dir_all", path.as_str(), e))
    }

    fn rename(&self, from: &VfsPath, to: &VfsPath) -> VfsResult<()> {
        if from.is_root() || to.is_root() {
            return Err(VfsError::new(VfsErrorKind::Busy, "rename", from.as_str()));
        }
        std::fs::rename(self.host_path(from), self.host_path(to))
            .map_err(|e| map_io("rename", from.as_str(), e))
    }
}
