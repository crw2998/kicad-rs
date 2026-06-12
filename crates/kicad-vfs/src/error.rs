//! VFS error type.
//!
//! Every backend maps its native failures onto [`VfsErrorKind`] so that
//! engine code (and the contract test suite) can match on *semantics*
//! rather than backend-specific payloads. The mapping tables live with the
//! backends:
//!
//! - native: [`VfsErrorKind::from`] `std::io::ErrorKind` (this module)
//! - in-memory: constructed directly
//! - OPFS: DOMException-name mapping in `opfs.rs` (`map_dom_exception`)

use std::fmt;

/// Semantic error class, deliberately close to `std::io::ErrorKind` so the
/// existing engine code (which stores `std::io::Error`) ports mechanically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum VfsErrorKind {
    /// Path (or one of its parents) does not exist.
    NotFound,
    /// Target exists and the operation requires that it does not
    /// (e.g. `create_dir` on an existing entry).
    AlreadyExists,
    /// A non-final path component (or the target of a dir op) is a file.
    NotADirectory,
    /// The target of a file operation is a directory.
    IsADirectory,
    /// `remove_dir` / `rename` onto a non-empty directory.
    DirectoryNotEmpty,
    /// Malformed [`crate::VfsPath`] input (relative, embedded NUL, non-UTF-8…)
    /// or a structurally invalid operation (rename a dir into itself).
    InvalidPath,
    /// File contents requested as text are not valid UTF-8.
    InvalidUtf8,
    /// Backend denied access (host permissions, OPFS handle lock held by
    /// another tab/worker).
    Busy,
    /// Out of space: host disk, browser quota, or OPFS spare-handle pool
    /// exhausted (see `opfs.rs` pool docs).
    NoSpace,
    /// Operation not supported by this backend.
    Unsupported,
    /// Anything else (carries the backend message).
    Other,
}

impl fmt::Display for VfsErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            VfsErrorKind::NotFound => "not found",
            VfsErrorKind::AlreadyExists => "already exists",
            VfsErrorKind::NotADirectory => "not a directory",
            VfsErrorKind::IsADirectory => "is a directory",
            VfsErrorKind::DirectoryNotEmpty => "directory not empty",
            VfsErrorKind::InvalidPath => "invalid path",
            VfsErrorKind::InvalidUtf8 => "invalid utf-8",
            VfsErrorKind::Busy => "resource busy or locked",
            VfsErrorKind::NoSpace => "no space / quota exceeded",
            VfsErrorKind::Unsupported => "unsupported operation",
            VfsErrorKind::Other => "i/o error",
        };
        f.write_str(s)
    }
}

/// VFS error: a semantic kind plus the path and operation for diagnostics.
/// (A struct rather than the conventional thiserror enum: the kind enum
/// carries the semantics; every variant shares the op/path/msg payload.)
#[derive(Debug, Clone)]
pub struct VfsError {
    pub kind: VfsErrorKind,
    /// Operation name (`"read"`, `"rename"`, …).
    pub op: &'static str,
    /// Primary path the operation targeted (already-normalized form).
    pub path: String,
    /// Backend-specific detail (io::Error text, DOMException message…).
    pub msg: String,
}

impl fmt::Display for VfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: {}", self.op, self.path, self.kind)?;
        if !self.msg.is_empty() {
            write!(f, " ({})", self.msg)?;
        }
        Ok(())
    }
}

impl std::error::Error for VfsError {}

impl VfsError {
    pub fn new(kind: VfsErrorKind, op: &'static str, path: impl Into<String>) -> Self {
        VfsError { kind, op, path: path.into(), msg: String::new() }
    }

    pub fn with_msg(
        kind: VfsErrorKind,
        op: &'static str,
        path: impl Into<String>,
        msg: impl Into<String>,
    ) -> Self {
        VfsError { kind, op, path: path.into(), msg: msg.into() }
    }

    pub fn kind(&self) -> VfsErrorKind {
        self.kind
    }
}

pub type VfsResult<T> = Result<T, VfsError>;

/// Native-backend mapping. `std::io::ErrorKind::NotADirectory` /
/// `IsADirectory` / `DirectoryNotEmpty` are stable since Rust 1.83.
impl From<std::io::ErrorKind> for VfsErrorKind {
    fn from(k: std::io::ErrorKind) -> Self {
        use std::io::ErrorKind as K;
        match k {
            K::NotFound => VfsErrorKind::NotFound,
            K::AlreadyExists => VfsErrorKind::AlreadyExists,
            K::NotADirectory => VfsErrorKind::NotADirectory,
            K::IsADirectory => VfsErrorKind::IsADirectory,
            K::DirectoryNotEmpty => VfsErrorKind::DirectoryNotEmpty,
            K::InvalidInput | K::InvalidFilename => VfsErrorKind::InvalidPath,
            K::InvalidData => VfsErrorKind::InvalidUtf8,
            K::PermissionDenied | K::ResourceBusy => VfsErrorKind::Busy,
            K::StorageFull | K::QuotaExceeded => VfsErrorKind::NoSpace,
            K::Unsupported => VfsErrorKind::Unsupported,
            _ => VfsErrorKind::Other,
        }
    }
}

/// Lets adapted engine code that still stores `std::io::Error` accept VFS
/// failures without bespoke plumbing (`?` just works after `map_err(into)`).
impl From<VfsError> for std::io::Error {
    fn from(e: VfsError) -> Self {
        use std::io::ErrorKind as K;
        let kind = match e.kind {
            VfsErrorKind::NotFound => K::NotFound,
            VfsErrorKind::AlreadyExists => K::AlreadyExists,
            VfsErrorKind::NotADirectory => K::NotADirectory,
            VfsErrorKind::IsADirectory => K::IsADirectory,
            VfsErrorKind::DirectoryNotEmpty => K::DirectoryNotEmpty,
            VfsErrorKind::InvalidPath => K::InvalidInput,
            VfsErrorKind::InvalidUtf8 => K::InvalidData,
            VfsErrorKind::Busy => K::PermissionDenied,
            VfsErrorKind::NoSpace => K::StorageFull,
            VfsErrorKind::Unsupported => K::Unsupported,
            VfsErrorKind::Other => K::Other,
        };
        std::io::Error::new(kind, e.to_string())
    }
}
