//! Shared directory-tree core for the in-memory and OPFS backends.
//!
//! Both backends are "flat map of canonical paths → nodes" filesystems:
//! MemFs stores file bytes inline, the OPFS backend stores pool-file
//! references. Keeping the tree logic (parent checks, read_dir, POSIX-style
//! rename rules…) in one generic module guarantees the two backends agree on
//! semantics by construction — the contract test suite then pins those
//! semantics against the real `std::fs` behavior of the native backend.
//!
//! Semantics mirrored from POSIX/std::fs (the contract tests assert each):
//! - `write` requires the parent directory to exist (`NotFound`) and to be a
//!   directory (`NotADirectory`);
//! - `rename(file → existing file)` silently replaces the target;
//! - `rename(dir → existing empty dir)` replaces it; non-empty target is
//!   `DirectoryNotEmpty`; dir onto file is `NotADirectory`; file onto dir is
//!   `IsADirectory`;
//! - `rename(dir → its own subdir)` is `InvalidPath` (POSIX `EINVAL`);
//! - `remove_dir` requires empty; `remove_dir_all` on the root empties it
//!   but keeps the root.

use crate::error::{VfsError, VfsErrorKind, VfsResult};
use crate::path::VfsPath;
use crate::traits::{DirEntry, FileKind, Metadata};
use std::collections::BTreeMap;
use std::ops::Bound;

#[derive(Debug, Clone)]
pub enum Node<F> {
    Dir,
    File(F),
}

impl<F> Node<F> {
    pub fn kind(&self) -> FileKind {
        match self {
            Node::Dir => FileKind::Dir,
            Node::File(_) => FileKind::File,
        }
    }
}

/// Payload contract: the tree needs size/mtime to answer `metadata`.
#[allow(clippy::len_without_is_empty)] // byte length, not a collection
pub trait FilePayload {
    fn len(&self) -> u64;
    fn mtime_ms(&self) -> Option<u64>;
}

/// Path-keyed tree. The root `"/"` always exists and is always a directory
/// (it is implicit: never stored in the map).
#[derive(Debug)]
pub struct FsTree<F> {
    /// Canonical path string → node. BTreeMap gives `read_dir` its sorted
    /// order and makes subtree scans cheap (range over `"<dir>/"`).
    nodes: BTreeMap<String, Node<F>>,
}

// Manual impl: derive(Default) would wrongly require `F: Default`.
impl<F> Default for FsTree<F> {
    fn default() -> Self {
        FsTree { nodes: BTreeMap::new() }
    }
}

impl<F: FilePayload> FsTree<F> {
    pub fn new() -> Self {
        FsTree { nodes: BTreeMap::new() }
    }

    fn node(&self, path: &VfsPath) -> Option<&Node<F>> {
        self.nodes.get(path.as_str())
    }

    pub fn is_dir(&self, path: &VfsPath) -> bool {
        path.is_root() || matches!(self.node(path), Some(Node::Dir))
    }

    pub fn contains(&self, path: &VfsPath) -> bool {
        path.is_root() || self.nodes.contains_key(path.as_str())
    }

    pub fn file(&self, op: &'static str, path: &VfsPath) -> VfsResult<&F> {
        match self.node(path) {
            Some(Node::File(f)) => Ok(f),
            Some(Node::Dir) => Err(VfsError::new(VfsErrorKind::IsADirectory, op, path.as_str())),
            None if path.is_root() => {
                Err(VfsError::new(VfsErrorKind::IsADirectory, op, path.as_str()))
            }
            None => Err(VfsError::new(VfsErrorKind::NotFound, op, path.as_str())),
        }
    }

    pub fn file_mut(&mut self, op: &'static str, path: &VfsPath) -> VfsResult<&mut F> {
        match self.nodes.get_mut(path.as_str()) {
            Some(Node::File(f)) => Ok(f),
            Some(Node::Dir) => Err(VfsError::new(VfsErrorKind::IsADirectory, op, path.as_str())),
            None if path.is_root() => {
                Err(VfsError::new(VfsErrorKind::IsADirectory, op, path.as_str()))
            }
            None => Err(VfsError::new(VfsErrorKind::NotFound, op, path.as_str())),
        }
    }

    pub fn metadata(&self, path: &VfsPath) -> VfsResult<Metadata> {
        if path.is_root() {
            return Ok(Metadata { kind: FileKind::Dir, len: 0, mtime_ms: None });
        }
        match self.node(path) {
            Some(Node::Dir) => Ok(Metadata { kind: FileKind::Dir, len: 0, mtime_ms: None }),
            Some(Node::File(f)) => {
                Ok(Metadata { kind: FileKind::File, len: f.len(), mtime_ms: f.mtime_ms() })
            }
            None => Err(VfsError::new(VfsErrorKind::NotFound, "metadata", path.as_str())),
        }
    }

    /// Validate that `path`'s parent exists and is a directory.
    fn check_parent(&self, op: &'static str, path: &VfsPath) -> VfsResult<()> {
        let parent = match path.parent() {
            Some(p) => p,
            None => {
                // Operating on the root itself; callers handle that case.
                return Ok(());
            }
        };
        if parent.is_root() {
            return Ok(());
        }
        match self.node(&parent) {
            Some(Node::Dir) => Ok(()),
            Some(Node::File(_)) => {
                Err(VfsError::new(VfsErrorKind::NotADirectory, op, path.as_str()))
            }
            None => Err(VfsError::new(VfsErrorKind::NotFound, op, path.as_str())),
        }
    }

    /// Insert/overwrite a file node (std::fs::write semantics).
    /// Returns the previous payload if the file already existed.
    pub fn put_file(&mut self, op: &'static str, path: &VfsPath, payload: F) -> VfsResult<Option<F>> {
        if path.is_root() {
            return Err(VfsError::new(VfsErrorKind::IsADirectory, op, path.as_str()));
        }
        self.check_parent(op, path)?;
        if matches!(self.node(path), Some(Node::Dir)) {
            return Err(VfsError::new(VfsErrorKind::IsADirectory, op, path.as_str()));
        }
        let prev = self.nodes.insert(path.as_str().to_string(), Node::File(payload));
        Ok(prev.and_then(|n| match n {
            Node::File(f) => Some(f),
            Node::Dir => None,
        }))
    }

    /// `create_dir_all`: creates missing ancestors, ok if it already exists,
    /// `NotADirectory` if any component is a file.
    pub fn create_dir_all(&mut self, path: &VfsPath) -> VfsResult<Vec<VfsPath>> {
        let mut created = Vec::new();
        let mut cur = VfsPath::root();
        for seg in path.components() {
            cur = cur.join(seg).map_err(|mut e| {
                e.op = "create_dir_all";
                e
            })?;
            match self.node(&cur) {
                Some(Node::Dir) => {}
                Some(Node::File(_)) => {
                    return Err(VfsError::new(
                        VfsErrorKind::NotADirectory,
                        "create_dir_all",
                        cur.as_str(),
                    ));
                }
                None => {
                    self.nodes.insert(cur.as_str().to_string(), Node::Dir);
                    created.push(cur.clone());
                }
            }
        }
        Ok(created)
    }

    /// Sorted-by-name listing (deliberate determinism; see trait docs).
    pub fn read_dir(&self, path: &VfsPath) -> VfsResult<Vec<DirEntry>> {
        if !path.is_root() {
            match self.node(path) {
                Some(Node::Dir) => {}
                Some(Node::File(_)) => {
                    return Err(VfsError::new(VfsErrorKind::NotADirectory, "read_dir", path.as_str()));
                }
                None => {
                    return Err(VfsError::new(VfsErrorKind::NotFound, "read_dir", path.as_str()));
                }
            }
        }
        let prefix = if path.is_root() { "/".to_string() } else { format!("{}/", path.as_str()) };
        let mut out = Vec::new();
        for (k, node) in self
            .nodes
            .range::<str, _>((Bound::Excluded(prefix.as_str()), Bound::Unbounded))
            .take_while(|(k, _)| k.starts_with(prefix.as_str()))
        {
            let rest = &k[prefix.len()..];
            if rest.contains('/') {
                continue; // grandchild; direct children only
            }
            out.push(DirEntry {
                name: rest.to_string(),
                // Canonical-by-construction: prefix + child name.
                path: VfsPath::new(k).expect("tree keys are canonical"),
                kind: node.kind(),
            });
        }
        Ok(out)
    }

    pub fn remove_file(&mut self, path: &VfsPath) -> VfsResult<F> {
        match self.node(path) {
            Some(Node::File(_)) => match self.nodes.remove(path.as_str()) {
                Some(Node::File(f)) => Ok(f),
                _ => unreachable!("checked above"),
            },
            Some(Node::Dir) => {
                Err(VfsError::new(VfsErrorKind::IsADirectory, "remove_file", path.as_str()))
            }
            None if path.is_root() => {
                Err(VfsError::new(VfsErrorKind::IsADirectory, "remove_file", path.as_str()))
            }
            None => Err(VfsError::new(VfsErrorKind::NotFound, "remove_file", path.as_str())),
        }
    }

    fn dir_is_empty(&self, path: &VfsPath) -> bool {
        let prefix = if path.is_root() { "/".to_string() } else { format!("{}/", path.as_str()) };
        !self
            .nodes
            .range::<str, _>((Bound::Excluded(prefix.as_str()), Bound::Unbounded))
            .take_while(|(k, _)| k.starts_with(prefix.as_str()))
            .any(|_| true)
    }

    /// `remove_dir` (must be empty). Removing the root is `Busy` (POSIX
    /// returns EBUSY for rmdir("/")).
    pub fn remove_dir(&mut self, path: &VfsPath) -> VfsResult<()> {
        if path.is_root() {
            return Err(VfsError::new(VfsErrorKind::Busy, "remove_dir", path.as_str()));
        }
        match self.node(path) {
            Some(Node::Dir) => {
                if !self.dir_is_empty(path) {
                    return Err(VfsError::new(
                        VfsErrorKind::DirectoryNotEmpty,
                        "remove_dir",
                        path.as_str(),
                    ));
                }
                self.nodes.remove(path.as_str());
                Ok(())
            }
            Some(Node::File(_)) => {
                Err(VfsError::new(VfsErrorKind::NotADirectory, "remove_dir", path.as_str()))
            }
            None => Err(VfsError::new(VfsErrorKind::NotFound, "remove_dir", path.as_str())),
        }
    }

    /// `remove_dir_all`. Returns every removed node (path, payload-if-file)
    /// so callers can recycle resources / journal deletions. The root is
    /// emptied but kept.
    pub fn remove_dir_all(&mut self, path: &VfsPath) -> VfsResult<Vec<(VfsPath, Option<F>)>> {
        if !path.is_root() {
            match self.node(path) {
                Some(Node::Dir) => {}
                Some(Node::File(_)) => {
                    return Err(VfsError::new(
                        VfsErrorKind::NotADirectory,
                        "remove_dir_all",
                        path.as_str(),
                    ));
                }
                None => {
                    return Err(VfsError::new(VfsErrorKind::NotFound, "remove_dir_all", path.as_str()));
                }
            }
        }
        let prefix = if path.is_root() { "/".to_string() } else { format!("{}/", path.as_str()) };
        let keys: Vec<String> = self
            .nodes
            .range::<str, _>((Bound::Excluded(prefix.as_str()), Bound::Unbounded))
            .take_while(|(k, _)| k.starts_with(prefix.as_str()))
            .map(|(k, _)| k.clone())
            .collect();
        let mut removed = Vec::with_capacity(keys.len() + 1);
        for k in keys {
            if let Some(node) = self.nodes.remove(&k) {
                let payload = match node {
                    Node::File(f) => Some(f),
                    Node::Dir => None,
                };
                removed.push((VfsPath::new(&k).expect("tree keys are canonical"), payload));
            }
        }
        if !path.is_root() {
            self.nodes.remove(path.as_str());
            removed.push((path.clone(), None));
        }
        Ok(removed)
    }

    /// POSIX `rename(2)` semantics (see module docs). Returns the list of
    /// `(old, new)` re-keyed paths (for dirty tracking) plus the payload of a
    /// replaced target file, if any.
    #[allow(clippy::type_complexity)]
    pub fn rename(
        &mut self,
        from: &VfsPath,
        to: &VfsPath,
    ) -> VfsResult<(Vec<(VfsPath, VfsPath)>, Option<F>)> {
        if from.is_root() || to.is_root() {
            return Err(VfsError::new(VfsErrorKind::Busy, "rename", from.as_str()));
        }
        if from == to {
            // POSIX: rename to self is a no-op (still requires existence).
            if !self.contains(from) {
                return Err(VfsError::new(VfsErrorKind::NotFound, "rename", from.as_str()));
            }
            return Ok((Vec::new(), None));
        }
        let src_kind = match self.node(from) {
            Some(n) => n.kind(),
            None => return Err(VfsError::new(VfsErrorKind::NotFound, "rename", from.as_str())),
        };
        self.check_parent("rename", to)?;
        if src_kind == FileKind::Dir && to.starts_with(from) {
            return Err(VfsError::with_msg(
                VfsErrorKind::InvalidPath,
                "rename",
                from.as_str(),
                "cannot move a directory into itself",
            ));
        }
        let mut replaced: Option<F> = None;
        match (src_kind, self.node(to)) {
            (_, None) => {}
            (FileKind::File, Some(Node::File(_))) => {
                if let Some(Node::File(f)) = self.nodes.remove(to.as_str()) {
                    replaced = Some(f);
                }
            }
            (FileKind::File, Some(Node::Dir)) => {
                return Err(VfsError::new(VfsErrorKind::IsADirectory, "rename", to.as_str()));
            }
            (FileKind::Dir, Some(Node::File(_))) => {
                return Err(VfsError::new(VfsErrorKind::NotADirectory, "rename", to.as_str()));
            }
            (FileKind::Dir, Some(Node::Dir)) => {
                if !self.dir_is_empty(to) {
                    return Err(VfsError::new(
                        VfsErrorKind::DirectoryNotEmpty,
                        "rename",
                        to.as_str(),
                    ));
                }
                self.nodes.remove(to.as_str());
            }
        }
        // Re-key the node and (for dirs) its whole subtree.
        let mut moves = Vec::new();
        let node = self.nodes.remove(from.as_str()).expect("checked above");
        self.nodes.insert(to.as_str().to_string(), node);
        moves.push((from.clone(), to.clone()));
        if src_kind == FileKind::Dir {
            let prefix = format!("{}/", from.as_str());
            let keys: Vec<String> = self
                .nodes
                .range::<str, _>((Bound::Excluded(prefix.as_str()), Bound::Unbounded))
                .take_while(|(k, _)| k.starts_with(prefix.as_str()))
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                let new_key = format!("{}/{}", to.as_str(), &k[prefix.len()..]);
                if let Some(n) = self.nodes.remove(&k) {
                    self.nodes.insert(new_key.clone(), n);
                    moves.push((
                        VfsPath::new(&k).expect("tree keys are canonical"),
                        VfsPath::new(&new_key).expect("tree keys are canonical"),
                    ));
                }
            }
        }
        Ok((moves, replaced))
    }

    /// All nodes, sorted by path (snapshot export).
    pub fn iter(&self) -> impl Iterator<Item = (VfsPath, &Node<F>)> {
        self.nodes
            .iter()
            .map(|(k, n)| (VfsPath::new(k).expect("tree keys are canonical"), n))
    }
}
