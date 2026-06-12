//! VFS path type and normalization rules.
//!
//! # Path semantics (the contract all backends share)
//!
//! A [`VfsPath`] is an **absolute**, **`/`-separated**, **UTF-8**,
//! **lexically normalized** path. The canonical textual form is:
//!
//! - starts with `/`; the root is exactly `"/"`;
//! - no empty segments (`//` collapses), no `.` segments;
//! - no `..` segments: they are resolved lexically during construction and
//!   **clamp at the root** (`/../x` → `/x`) — there are no symlinks in any
//!   backend we ship, so lexical resolution is exact;
//! - no trailing slash (except the root itself);
//! - case-sensitive everywhere (OPFS and Linux hosts are case-sensitive;
//!   running the native backend on a case-folding host filesystem is
//!   unsupported);
//! - segments may contain any Unicode scalar except `/` and NUL. Backslash
//!   is an ordinary character (POSIX semantics), so Windows-style paths are
//!   *not* interpreted — the seam layer (kicad-wasm / kicad-cli adapters)
//!   converts host paths before they reach the VFS.
//!
//! Relative path *input* is accepted only via [`VfsPath::join`], against an
//! explicit base. [`VfsPath::new`] rejects relative input so that no ambient
//! "current directory" notion can creep into engine code.

use crate::error::{VfsError, VfsErrorKind, VfsResult};
use std::fmt;

/// Normalized absolute path. The `String` inside is always in canonical form
/// (see module docs), which makes `Eq`/`Ord`/`Hash` byte-wise correct and
/// lets backends key BTreeMaps directly on it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VfsPath(String);

impl VfsPath {
    /// The root directory `/`.
    pub fn root() -> VfsPath {
        VfsPath("/".to_string())
    }

    /// Parse an absolute path. Errors with [`VfsErrorKind::InvalidPath`] if
    /// the input is relative, empty, or contains NUL.
    pub fn new(s: &str) -> VfsResult<VfsPath> {
        if !s.starts_with('/') {
            return Err(VfsError::with_msg(
                VfsErrorKind::InvalidPath,
                "parse",
                s,
                "VfsPath must be absolute (start with '/')",
            ));
        }
        Self::normalize(s, &[])
    }

    /// Join a (possibly relative) path onto `self`. An absolute `rel`
    /// replaces `self` entirely (like `std::path::Path::join`).
    /// `..` segments resolve lexically and clamp at the root.
    pub fn join(&self, rel: &str) -> VfsResult<VfsPath> {
        if rel.starts_with('/') {
            return Self::new(rel);
        }
        Self::normalize(rel, &self.components().collect::<Vec<_>>())
    }

    fn normalize(s: &str, base: &[&str]) -> VfsResult<VfsPath> {
        if s.contains('\0') {
            return Err(VfsError::with_msg(
                VfsErrorKind::InvalidPath,
                "parse",
                s.replace('\0', "\\0"),
                "NUL byte in path",
            ));
        }
        let mut stack: Vec<&str> = base.to_vec();
        for seg in s.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    // Lexical parent; clamps at root (cannot escape "/").
                    stack.pop();
                }
                seg => stack.push(seg),
            }
        }
        let mut out = String::with_capacity(s.len() + 1);
        for seg in &stack {
            out.push('/');
            out.push_str(seg);
        }
        if out.is_empty() {
            out.push('/');
        }
        Ok(VfsPath(out))
    }

    /// Canonical textual form.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0 == "/"
    }

    /// Parent directory; `None` for the root.
    pub fn parent(&self) -> Option<VfsPath> {
        if self.is_root() {
            return None;
        }
        match self.0.rfind('/') {
            Some(0) => Some(VfsPath::root()),
            Some(i) => Some(VfsPath(self.0[..i].to_string())),
            None => None, // unreachable: canonical form always has '/'
        }
    }

    /// Final segment; `None` for the root.
    pub fn file_name(&self) -> Option<&str> {
        if self.is_root() {
            None
        } else {
            self.0.rfind('/').map(|i| &self.0[i + 1..])
        }
    }

    /// Extension after the last `.` of the file name, `std::path` rules:
    /// `None` if there is no `.`, or if the only `.` is the leading one
    /// (dotfiles have no extension); `Some("")` for a trailing dot.
    pub fn extension(&self) -> Option<&str> {
        let name = self.file_name()?;
        let stripped = name.strip_prefix('.').unwrap_or(name);
        stripped.rfind('.').map(|i| &stripped[i + 1..])
    }

    /// Replace/attach the extension (always with content; pass `""` to drop).
    pub fn with_extension(&self, ext: &str) -> VfsResult<VfsPath> {
        let name = self.file_name().ok_or_else(|| {
            VfsError::new(VfsErrorKind::InvalidPath, "with_extension", self.as_str())
        })?;
        let stem = match self.extension() {
            Some(e) => &name[..name.len() - e.len() - 1],
            None => name,
        };
        let new_name = if ext.is_empty() { stem.to_string() } else { format!("{stem}.{ext}") };
        match self.parent() {
            Some(p) => p.join(&new_name),
            None => Err(VfsError::new(VfsErrorKind::InvalidPath, "with_extension", self.as_str())),
        }
    }

    /// Path segments, root-first (empty iterator for the root).
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|s| !s.is_empty())
    }

    /// True if `self` equals `dir` or lies underneath it.
    pub fn starts_with(&self, dir: &VfsPath) -> bool {
        if dir.is_root() {
            return true;
        }
        self.0 == dir.0
            || (self.0.len() > dir.0.len()
                && self.0.starts_with(&dir.0)
                && self.0.as_bytes()[dir.0.len()] == b'/')
    }
}

impl fmt::Display for VfsPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for VfsPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VfsPath({:?})", self.0)
    }
}

impl std::str::FromStr for VfsPath {
    type Err = VfsError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        VfsPath::new(s)
    }
}

/// Host-path bridge for adapting existing engine code that holds
/// `std::path::Path`. Non-UTF-8 host paths are rejected (`InvalidPath`);
/// the path must be absolute in VFS terms (start with `/`).
impl TryFrom<&std::path::Path> for VfsPath {
    type Error = VfsError;
    fn try_from(p: &std::path::Path) -> Result<Self, Self::Error> {
        let s = p.to_str().ok_or_else(|| {
            VfsError::with_msg(
                VfsErrorKind::InvalidPath,
                "parse",
                p.to_string_lossy(),
                "non-UTF-8 host path",
            )
        })?;
        VfsPath::new(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_basics() {
        assert_eq!(VfsPath::new("/").unwrap().as_str(), "/");
        assert_eq!(VfsPath::new("//a//b/").unwrap().as_str(), "/a/b");
        assert_eq!(VfsPath::new("/a/./b").unwrap().as_str(), "/a/b");
        assert_eq!(VfsPath::new("/a/../b").unwrap().as_str(), "/b");
        assert_eq!(VfsPath::new("/../../x").unwrap().as_str(), "/x");
        assert_eq!(VfsPath::new("/a/b/../..").unwrap().as_str(), "/");
        assert!(VfsPath::new("relative").is_err());
        assert!(VfsPath::new("").is_err());
        assert!(VfsPath::new("/a\0b").is_err());
    }

    #[test]
    fn join_rules() {
        let base = VfsPath::new("/proj/boards").unwrap();
        assert_eq!(base.join("x.kicad_pcb").unwrap().as_str(), "/proj/boards/x.kicad_pcb");
        assert_eq!(base.join("../libs/a.kicad_sym").unwrap().as_str(), "/proj/libs/a.kicad_sym");
        assert_eq!(base.join("/abs").unwrap().as_str(), "/abs");
        assert_eq!(base.join("../../../..").unwrap().as_str(), "/");
        assert_eq!(base.join("").unwrap().as_str(), "/proj/boards");
    }

    #[test]
    fn parent_file_name_extension() {
        let p = VfsPath::new("/a/b/c.kicad_pcb").unwrap();
        assert_eq!(p.parent().unwrap().as_str(), "/a/b");
        assert_eq!(p.file_name(), Some("c.kicad_pcb"));
        assert_eq!(p.extension(), Some("kicad_pcb"));
        assert_eq!(VfsPath::new("/a").unwrap().parent().unwrap().as_str(), "/");
        assert_eq!(VfsPath::root().parent(), None);
        assert_eq!(VfsPath::root().file_name(), None);
        assert_eq!(VfsPath::new("/a/.hidden").unwrap().extension(), None);
        assert_eq!(VfsPath::new("/a/x.").unwrap().extension(), Some(""));
        assert_eq!(VfsPath::new("/a/x").unwrap().extension(), None);
    }

    #[test]
    fn with_extension() {
        let p = VfsPath::new("/a/b.kicad_pcb").unwrap();
        assert_eq!(p.with_extension("bak").unwrap().as_str(), "/a/b.bak");
        assert_eq!(p.with_extension("").unwrap().as_str(), "/a/b");
        let q = VfsPath::new("/a/noext").unwrap();
        assert_eq!(q.with_extension("tmp").unwrap().as_str(), "/a/noext.tmp");
        assert!(VfsPath::root().with_extension("x").is_err());
    }

    #[test]
    fn starts_with() {
        let d = VfsPath::new("/a/b").unwrap();
        assert!(VfsPath::new("/a/b/c").unwrap().starts_with(&d));
        assert!(VfsPath::new("/a/b").unwrap().starts_with(&d));
        assert!(!VfsPath::new("/a/bc").unwrap().starts_with(&d));
        assert!(VfsPath::new("/anything").unwrap().starts_with(&VfsPath::root()));
    }
}
