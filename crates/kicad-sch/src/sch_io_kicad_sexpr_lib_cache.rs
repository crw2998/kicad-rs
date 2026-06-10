//! Load side of `SCH_IO_KICAD_SEXPR_LIB_CACHE`
//! (`eeschema/sch_io/kicad_sexpr/sch_io_kicad_sexpr_lib_cache.cpp:56`):
//! parse a `.kicad_sym` file and validate the derived-symbol parent links.
//!
//! Filesystem plumbing (directory libraries, modification-time tracking,
//! the modify hash) and the save side are out of scope; the caller hands in
//! the file bytes.

use kicad_sexpr::ki_exception::Error;

use crate::sch_io_kicad_sexpr_parser::SchIoKicadSexprParser;
use crate::sch_screen::SymbolLibFile;
use crate::LibSymbol;

/// The result of [`load_symbol_lib`]: the parsed library plus the load
/// metadata the C++ cache tracks.
#[derive(Debug)]
pub struct LoadedSymbolLib {
    /// The parsed library.
    pub file: SymbolLibFile,
    /// `SetFileFormatVersionAtLoad( parser.GetParsedRequiredVersion() )`.
    pub file_format_version_at_load: i32,
    /// `parser.GetParseWarnings()` — symbols that failed to parse were
    /// skipped; a non-empty list sets the C++ cache's parse-error flag
    /// (which blocks saving) and is reported to the user.
    pub warnings: Vec<String>,
}

impl LoadedSymbolLib {
    /// `SCH_IO_KICAD_SEXPR_LIB_CACHE::HasParseError()` analogue.
    pub fn has_parse_error(&self) -> bool {
        !self.warnings.is_empty()
    }
}

/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::Load()` (single-file branch,
/// `sch_io_kicad_sexpr_lib_cache.cpp:74`): `ParseLib` +
/// `updateParentSymbolLinks`.
pub fn load_symbol_lib(input: &[u8], source: impl Into<String>) -> Result<LoadedSymbolLib, Error> {
    let source = source.into();
    let mut parser = SchIoKicadSexprParser::new(input, source.clone());

    let file = parser.parse_lib()?;

    update_parent_symbol_links(&file, &source)?;

    Ok(LoadedSymbolLib {
        file_format_version_at_load: parser.parsed_required_version(),
        warnings: parser.parse_warnings().to_vec(),
        file,
    })
}

/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::LoadSymbol` /
/// `SCH_IO_KICAD_SEXPR::ParseSymbol` — parse a single `(symbol …)`
/// expression (`sch_io_kicad_sexpr.cpp:2134`).
pub fn load_symbol(
    input: &[u8],
    source: impl Into<String>,
    file_version: i32,
) -> Result<Option<LibSymbol>, Error> {
    let mut parser = SchIoKicadSexprParser::new(input, source);
    parser.parse_symbol(file_version)
}

/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::updateParentSymbolLinks()`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:873`).  The Rust model stores the
/// parent by name, so "linking" is a validation pass.
pub fn update_parent_symbol_links(file: &SymbolLibFile, lib_name: &str) -> Result<(), Error> {
    for symbol in &file.symbols {
        if symbol.parent_name.is_empty() {
            continue;
        }

        if file.symbol(&symbol.parent_name).is_none() {
            return Err(Error::Io(format!(
                "No parent for extended symbol {} found in library '{}'",
                symbol.name, lib_name
            )));
        }
    }

    Ok(())
}
