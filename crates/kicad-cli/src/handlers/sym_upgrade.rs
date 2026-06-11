//! `CLI::SYM_UPGRADE_COMMAND::doPerform` (`kicad/cli/command_sym_upgrade.cpp`)
//! plus the KiCad-sexpr branch of `EESCHEMA_JOBS_HANDLER::JobSymUpgrade`
//! (`eeschema/eeschema_jobs_handler.cpp`).
//!
//! Scope: only the native `.kicad_sym` plugin (packed single file or unpacked
//! directory of `*.kicad_sym`). Legacy/non-KiCad conversion is out of scope
//! (returns the C++ "Output path must be specified to convert legacy and
//! non-KiCad libraries" diagnostic).

use std::path::{Path, PathBuf};

use kicad_sch::sch_io_kicad_sexpr_lib_cache::{
    load_symbol_lib, save_symbol_lib_to_string, GENERATOR_VERSION,
};
use kicad_sch::sch_screen::SymbolLibFile;
use kicad_sch::sch_file_versions::SEXPR_SYMBOL_LIB_FILE_VERSION;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::Output;
use crate::string_utils::escape_filename;

/// True if the path string is marked as a directory (ends with a separator)
/// or actually exists as a directory on disk — `wxFileName::IsDir()` plus the
/// `DirExists` normalisation in `Load()`/`Save()`.
fn is_dir_path(raw: &str) -> bool {
    raw.ends_with('/') || raw.ends_with('\\') || Path::new(raw).is_dir()
}

/// Load a native symbol library from `path`, which may be a packed file or a
/// directory of `*.kicad_sym`. Returns the merged file plus the minimum
/// `file_format_version_at_load` seen (the C++ keeps the last one; for the
/// shouldSave decision any old version triggers a save, so min is correct).
fn load_native(path: &Path) -> Result<(SymbolLibFile, i32), String> {
    if path.is_dir() {
        let mut merged: Option<SymbolLibFile> = None;
        let mut min_ver = i32::MAX;

        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
            .map_err(|_| "Unable to load library\n".to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().map(|e| e == "kicad_sym").unwrap_or(false))
            .collect();
        entries.sort();

        for file in entries {
            let bytes = std::fs::read(&file).map_err(|_| "Unable to load library\n".to_string())?;
            let loaded = load_symbol_lib(&bytes, file.to_string_lossy().to_string())
                .map_err(|_| "Unable to load library\n".to_string())?;
            if loaded.has_parse_error() {
                return Err("Unable to load library\n".to_string());
            }
            min_ver = min_ver.min(loaded.file_format_version_at_load);
            match &mut merged {
                None => merged = Some(loaded.file),
                Some(acc) => {
                    for s in loaded.file.symbols {
                        acc.symbols.push(s);
                    }
                }
            }
        }

        let file = merged.unwrap_or_default();
        if min_ver == i32::MAX {
            min_ver = SEXPR_SYMBOL_LIB_FILE_VERSION;
        }
        Ok((file, min_ver))
    } else {
        let bytes = std::fs::read(path).map_err(|_| "Unable to load library\n".to_string())?;
        let loaded = load_symbol_lib(&bytes, path.to_string_lossy().to_string())
            .map_err(|_| "Unable to load library\n".to_string())?;
        if loaded.has_parse_error() {
            return Err("Unable to load library\n".to_string());
        }
        Ok((loaded.file, loaded.file_format_version_at_load))
    }
}

/// Save the library either as a single packed file or unpack it into a
/// directory (one `<EscapeString(name)>.kicad_sym` per symbol), mirroring the
/// directory branch of `SCH_IO_KICAD_SEXPR_LIB_CACHE::Save`.
fn save_native(file: &SymbolLibFile, out: &str) -> Result<(), String> {
    if is_dir_path(out) {
        let dir = Path::new(out.trim_end_matches(['/', '\\']));
        std::fs::create_dir_all(dir).map_err(|_| "Unable to save library\n".to_string())?;
        for symbol in &file.symbols {
            // One file per top-level symbol; alias/child symbols keep their own
            // file too (the C++ groups by source file, but a fresh unpack has
            // no source-file tracking, so each symbol gets its own file).
            let mut single = SymbolLibFile::default();
            single.symbols.push(symbol.clone());
            let contents = save_symbol_lib_to_string(&single);
            let fname = format!("{}.kicad_sym", escape_filename(&symbol.name));
            std::fs::write(dir.join(fname), contents)
                .map_err(|_| "Unable to save library\n".to_string())?;
        }
        Ok(())
    } else {
        let contents = save_symbol_lib_to_string(file);
        std::fs::write(out, contents).map_err(|_| "Unable to save library\n".to_string())?;
        Ok(())
    }
}

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get("input").unwrap_or("");
    let output = args.get_or_default("--output", "");
    let force = args.flag("--force");

    // command_sym_upgrade.cpp:57 — input existence check (file or dir).
    let input_path = Path::new(input);
    if !input_path.exists() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Symbol library does not exist or is not accessible\n");
    }

    // JobSymUpgrade: output conflict check.
    if !output.is_empty() {
        // C++ checks wxFile::Exists (regular file). A trailing-slash dir target
        // that does not yet exist is fine.
        let out_path = Path::new(output.trim_end_matches(['/', '\\']));
        let conflict = if is_dir_path(output) {
            // directory target: only a conflict if a *file* exists there
            out_path.is_file()
        } else {
            out_path.is_file()
        };
        if conflict {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                .err("Output path must not conflict with existing path\n");
        }
    }

    let (file, version_at_load) = match load_native(input_path) {
        Ok(v) => v,
        Err(msg) => return Output::code(exit_codes::ERR_UNKNOWN).err(msg),
    };

    let should_save = force || version_at_load < SEXPR_SYMBOL_LIB_FILE_VERSION;

    if !should_save {
        // RPT_SEVERITY_ERROR → stderr, but exit code OK (the C++ returns OK).
        return Output::code(exit_codes::OK).err("Symbol library was not updated\n");
    }

    // The output target: if empty, overwrite the input in place.
    let target = if output.is_empty() { input } else { output };

    // ACTION report → stdout.
    let mut out = Output::code(exit_codes::OK).out("Saving symbol library in updated format\n");

    if let Err(msg) = save_native(&file, target) {
        return Output::code(exit_codes::ERR_UNKNOWN).err(msg);
    }

    // Reference the generator stamp so the dependency is meaningful and the
    // emitted format version is documented at the call site.
    debug_assert!(!GENERATOR_VERSION.is_empty());

    out.code = exit_codes::OK;
    out
}
