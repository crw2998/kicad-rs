//! `CLI::FP_UPGRADE_COMMAND::doPerform` (`kicad/cli/command_fp_upgrade.cpp`)
//! plus the KiCad-sexpr branch of `PCBNEW_JOBS_HANDLER::JobFpUpgrade`
//! (`pcbnew/pcbnew_jobs_handler.cpp`).
//!
//! Scope: native `.pretty` footprint directories (a folder of `*.kicad_mod`).
//! Each footprint is loaded, and if any is below the current board file
//! version (or `--force`), the whole library is re-saved as `*.kicad_mod`.

use std::path::{Path, PathBuf};

use kicad_pcb::board::SEXPR_BOARD_FILE_VERSION;
use kicad_pcb::pcb_io_kicad_sexpr::save_footprint_to_string;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_footprint_bytes;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::Output;

fn list_kicad_mod(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "kicad_mod").unwrap_or(false))
        .collect();
    entries.sort();
    Ok(entries)
}

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get("input").unwrap_or("");
    let output = args.get_or_default("--output", "");
    let force = args.flag("--force");

    let input_path = Path::new(input);

    // JobFpUpgrade output-conflict check (file or dir exists).
    if !output.is_empty() {
        let out_path = Path::new(output.trim_end_matches(['/', '\\']));
        if out_path.exists() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                .err("Output path must not conflict with existing path\n");
        }
    }

    // The native plugin requires a directory. A missing/legacy path falls into
    // the "Unable to convert library" branch (we do not port legacy plugins).
    if !input_path.is_dir() {
        if output.is_empty() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).err(
                "Output path must be specified to convert legacy and non-KiCad libraries\n",
            );
        }
        return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to convert library\n");
    }

    let files = match list_kicad_mod(input_path) {
        Ok(f) => f,
        Err(_) => return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to load library\n"),
    };

    let mut footprints = Vec::new();
    let mut should_save = force;

    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(_) => return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to load library\n"),
        };
        let fp = match parse_footprint_bytes(&bytes, &path.to_string_lossy()) {
            Ok(fp) => fp,
            Err(_) => return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to load library\n"),
        };
        if fp.file_format_version_at_load < SEXPR_BOARD_FILE_VERSION {
            should_save = true;
        }
        footprints.push((path.clone(), fp));
    }

    if !should_save {
        return Output::code(exit_codes::OK).err("Footprint library was not updated\n");
    }

    // Determine the output directory (defaults to in-place).
    let out_dir = if output.is_empty() {
        input_path.to_path_buf()
    } else {
        PathBuf::from(output.trim_end_matches(['/', '\\']))
    };

    if let Err(_e) = std::fs::create_dir_all(&out_dir) {
        return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to save library\n");
    }

    for (path, fp) in &footprints {
        let contents = save_footprint_to_string(fp);
        let fname = path.file_name().unwrap_or_default();
        if std::fs::write(out_dir.join(fname), contents).is_err() {
            return Output::code(exit_codes::ERR_UNKNOWN).err("Unable to save library\n");
        }
    }

    Output::code(exit_codes::OK)
}
