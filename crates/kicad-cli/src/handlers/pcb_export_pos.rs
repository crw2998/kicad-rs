//! `pcb export pos` — port of `command_pcb_export_pos.cpp` +
//! `PCBNEW_JOBS_HANDLER::JobExportPos`. Wired to `kicad-fab`'s
//! `PlaceFileExporter` (ASCII / CSV).
//!
//! The CLI sets `m_singleFile = true` and `m_nakedFilename = true`, so a single
//! file is written at the configured `--output` (or `<board>.{pos,csv,gbr}`).
//! The Gerber pos flavour (`PLACEFILE_GERBER_WRITER`) is **deferred** in
//! `kicad-fab` → documented not-implemented diagnostic + non-zero exit.

use kicad_fab::place_file_exporter::PlaceFileExporter;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::pcb_export::load_board;
use crate::handlers::Output;

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    if !std::path::Path::new(input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Board file does not exist or is not accessible\n");
    }

    let format = args.get_or_default("--format", "ascii");
    let ext = match format {
        "ascii" => "pos",
        "csv" => "csv",
        "gerber" => "gbr",
        _ => return Output::code(exit_codes::ERR_ARGS).err("Invalid format\n"),
    };

    let units = args.get_or_default("--units", "in");
    let units_mm = match units {
        "mm" => true,
        "in" => false,
        _ => return Output::code(exit_codes::ERR_ARGS).err("Invalid units specified\n"),
    };

    let side = args.get_or_default("--side", "both");
    let (front, back) = match side {
        "both" => {
            if format == "gerber" {
                return Output::code(exit_codes::ERR_ARGS)
                    .err("\"both\" not supported for Gerber format\n");
            }
            (true, true)
        }
        "front" => (true, false),
        "back" => (false, true),
        _ => return Output::code(exit_codes::ERR_ARGS).err("Invalid side specified\n"),
    };

    if format == "gerber" {
        // PLACEFILE_GERBER_WRITER is deferred in kicad-fab.
        return Output::code(exit_codes::ERR_UNKNOWN)
            .err("Gerber position file export is not implemented in kicad-cli-rs\n");
    }

    let smd_only = args.flag("--smd-only");
    let exclude_th = args.flag("--exclude-fp-th");
    let exclude_dnp = args.flag("--exclude-dnp");
    let use_aux_origin = args.flag("--use-drill-file-origin");
    let negate_bottom_x = args.flag("--bottom-negate-x");
    let format_csv = format == "csv";

    let Some(board) = load_board(input) else {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE);
    };

    // Default output: <board>.<ext> in the board's directory (naked single file).
    let configured = args.get_or_default("--output", "");
    let out_path = if !configured.is_empty() {
        std::path::PathBuf::from(configured)
    } else {
        let p = std::path::Path::new(input);
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match p.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir.join(format!("{stem}.{ext}")),
            _ => std::path::PathBuf::from(format!("{stem}.{ext}")),
        }
    };

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() && std::fs::create_dir_all(parent).is_err()
        {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                .err("Failed to create output directory\n");
        }
    }

    let exporter = PlaceFileExporter::new(
        &board,
        units_mm,
        smd_only,
        exclude_th,
        exclude_dnp,
        false, // exclude_bom (no CLI flag)
        front,
        back,
        format_csv,
        use_aux_origin,
        negate_bottom_x,
    );

    let data = exporter.gen_position_data();
    if std::fs::write(&out_path, data).is_err() {
        return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
    }

    Output::code(exit_codes::OK).out(format!(
        "Wrote position data to '{}'.\n",
        out_path.display()
    ))
}
