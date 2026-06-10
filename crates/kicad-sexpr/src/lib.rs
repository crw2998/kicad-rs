//! `kicad-sexpr`: the S-expression lexer / writer layer of the KiCad C++ → Rust port.
//!
//! Module map (Rust module ← C++ source of truth):
//! - [`string_utils`] ← `common/string_utils.cpp` (`FormatDouble2Str`, `UIDouble2Str`,
//!   `EscapedUTF8`) — byte-fidelity-critical float formatting.
//! - [`dsnlexer`]     ← `common/dsnlexer.cpp` + `include/dsnlexer.h` (DSN tokenizer).
//! - [`richio`]       ← `common/richio.cpp` + `include/richio.h` (`OUTPUTFORMATTER`
//!   quoting / printing conventions, `STRING_FORMATTER`).
//! - [`ki_exception`] ← `include/ki_exception.h` + `common/exceptions.cpp`
//!   (`PARSE_ERROR`-style error messages).
//! - [`sexpr`]        ← modelled after `libs/sexpr/` (generic tree), kept simple:
//!   `List` / `Symbol` / `QuotedString`, numbers are kept as symbols (raw text).

#![forbid(unsafe_code)]

pub mod dsnlexer;
pub mod ki_exception;
pub mod richio;
pub mod sexpr;
pub mod string_utils;

pub use dsnlexer::{DsnLexer, Keyword, NoKeyword, Token};
pub use ki_exception::{Error, ParseError};
pub use richio::{get_quote_char, quotes, OutputFormatter, StringFormatter};
pub use sexpr::Sexpr;
pub use string_utils::{escaped_utf8, format_double_2_str, ui_double_2_str};
