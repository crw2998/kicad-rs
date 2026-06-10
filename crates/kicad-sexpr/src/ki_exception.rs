//! Error types mirroring KiCad's `PARSE_ERROR` / `IO_ERROR`
//! (`include/ki_exception.h`, `common/exceptions.cpp`).

use thiserror::Error;

/// Port of `PARSE_ERROR`: a problem, a source description, the offending
/// input line, a 1-based line number and a 1-based byte offset.
///
/// The `Display` text matches `PARSE_ERROR::init()`:
/// `"%s in '%s', line %d, offset %d."`.
/// (`Display`/`Error` are hand-written because the field is named `source`,
/// which `thiserror` would otherwise treat as an error cause.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The bare problem text (`PARSE_ERROR::parseProblem`).
    pub problem: String,
    /// Name of the input source (file name, "clipboard", …).
    pub source: String,
    /// The problem line of input (lossily decoded if not valid UTF-8).
    pub input_line: String,
    /// 1-based line number.
    pub line_number: u32,
    /// 1-based byte offset within the line.
    pub byte_index: isize,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} in '{}', line {}, offset {}.",
            self.problem, self.source, self.line_number, self.byte_index
        )
    }
}

impl std::error::Error for ParseError {}

/// Errors produced by this crate (`PARSE_ERROR` and `IO_ERROR` analogues).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Error {
    #[error(transparent)]
    Parse(#[from] ParseError),

    /// Port of `IO_ERROR` (e.g. "Line length exceeded").
    #[error("{0}")]
    Io(String),
}
