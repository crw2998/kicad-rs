//! `pcb export drill` — port of `command_pcb_export_drill.cpp` +
//! `PCBNEW_JOBS_HANDLER::JobExportDrill`. Wired to `kicad-fab`
//! (`ExcellonWriter` / `GerberDrillWriter`).
//!
//! Drill **map** generation (`--generate-map`) needs the board-plot drill-map
//! pipeline, which `kicad-fab` documents as deferred; the map is not produced
//! (documented gap). The drill hit data (Excellon / Gerber) is oracle-exact.

use kicad_fab::gendrill_excellon_writer::ExcellonWriter;
use kicad_fab::gendrill_gerber_writer::GerberDrillWriter;
use kicad_fab::gendrill_writer_base::ZerosFmt;
use kicad_math::vector2d::Vector2I;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::pcb_export::{ensure_output_dir, load_board};
use crate::handlers::Output;

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "");

    // command_pcb_export_drill.cpp: output dir must be a directory if set.
    let configured = args.get_or_default("--output", "");

    let format = args.get_or_default("--format", "excellon");
    if format != "excellon" && format != "gerber" {
        return Output::code(exit_codes::ERR_ARGS).err("Invalid drill format\n");
    }

    let units = args.get_or_default("--excellon-units", "mm");
    let metric = match units {
        "mm" => true,
        "in" => false,
        _ => return Output::code(exit_codes::ERR_ARGS).err("Invalid units specified\n"),
    };

    let zeros = match args.get_or_default("--excellon-zeros-format", "decimal") {
        "decimal" => ZerosFmt::Decimal,
        "suppressleading" => ZerosFmt::SuppressLeading,
        "suppresstrailing" => ZerosFmt::SuppressTrailing,
        "keep" => ZerosFmt::KeepZeros,
        _ => return Output::code(exit_codes::ERR_ARGS).err("Invalid zeros format specified\n"),
    };

    let route_oval = match args.get_or_default("--excellon-oval-format", "alternate") {
        "route" => true,
        "alternate" => false,
        _ => return Output::code(exit_codes::ERR_ARGS).err("Invalid oval drill format specified\n"),
    };

    let map_format = args.get_or_default("--map-format", "pdf");
    if !matches!(map_format, "pdf" | "ps" | "gerberx2" | "dxf" | "svg") {
        return Output::code(exit_codes::ERR_ARGS).err("Invalid map format specified\n");
    }

    let origin = args.get_or_default("--drill-origin", "absolute");
    let use_aux_origin = match origin {
        "absolute" => false,
        "plot" => true,
        _ => return Output::code(exit_codes::ERR_ARGS).err("Invalid origin mode specified\n"),
    };

    let gerber_precision: i32 = args
        .get_or_default("--gerber-precision", "6")
        .parse()
        .unwrap_or(6);
    if gerber_precision != 5 && gerber_precision != 6 {
        return Output::code(exit_codes::ERR_ARGS)
            .err("Gerber coordinate precision should be either 5 or 6\n");
    }

    let mirror_y = args.flag("--excellon-mirror-y");
    let minimal_header = args.flag("--excellon-min-header");
    let combine = !args.flag("--excellon-separate-th");
    let generate_report = args.flag("--generate-report");
    let report_path_arg = args.get_or_default("--report-path", "");

    if !std::path::Path::new(input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Board file does not exist or is not accessible\n");
    }

    let mut stderr = String::new();
    if !generate_report && !report_path_arg.is_empty() {
        stderr.push_str(
            "Warning: Report path supplied without --generate-report, no report will be generated\n",
        );
    }

    let Some(board) = load_board(input) else {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE).err(stderr);
    };

    let out_dir = match ensure_output_dir(input, configured) {
        Ok(d) => d,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                .err(stderr)
                .err("Failed to create output directory\n");
        }
    };

    let offset = if use_aux_origin {
        board.design_settings.aux_origin
    } else {
        Vector2I::new(0, 0)
    };

    let mut stdout = String::new();
    let board_ref = &board;
    let _ = map_format; // map generation deferred (documented gap)

    if format == "excellon" {
        let (l, r) = if metric { (3, 3) } else { (2, 4) };
        let mut w = ExcellonWriter::new(board_ref);
        w.set_format(metric, zeros, l, r);
        w.set_options(mirror_y, minimal_header, offset, combine);
        w.set_route_mode_for_oval_holes(route_oval);
        let files = w.create_drill_files();
        for f in &files {
            let path = out_dir.join(&f.filename);
            if std::fs::write(&path, &f.contents).is_err() {
                return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                    .out(stdout)
                    .err(stderr);
            }
            stdout.push_str(&format!("Created file '{}'\n", path.display()));
        }
        stdout.push_str("Done.\n");

        if generate_report {
            let report = w.base_mut().gen_drill_report();
            let report_path = report_output_path(report_path_arg, &out_dir, input);
            if std::fs::write(&report_path, report).is_err() {
                return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                    .out(stdout)
                    .err(stderr);
            }
        }
    } else {
        let mut w = GerberDrillWriter::new(board_ref);
        w.set_format(gerber_precision);
        w.set_options(offset);
        let files = w.create_drill_files();
        for f in &files {
            let path = out_dir.join(&f.filename);
            if std::fs::write(&path, &f.contents).is_err() {
                return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                    .out(stdout)
                    .err(stderr);
            }
            stdout.push_str(&format!("Created file '{}'\n", path.display()));
        }
        stdout.push_str("Done.\n");

        if generate_report {
            let report = w.base_mut().gen_drill_report();
            let report_path = report_output_path(report_path_arg, &out_dir, input);
            if std::fs::write(&report_path, report).is_err() {
                return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                    .out(stdout)
                    .err(stderr);
            }
        }
    }

    Output::code(exit_codes::OK).out(stdout).err(stderr)
}

/// Default drill report path: `<report-path>` if set, else `<dir>/<board>-drill.rpt`.
fn report_output_path(
    report_path_arg: &str,
    out_dir: &std::path::Path,
    input: &str,
) -> std::path::PathBuf {
    if !report_path_arg.is_empty() {
        return std::path::PathBuf::from(report_path_arg);
    }
    let stem = std::path::Path::new(input)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    out_dir.join(format!("{stem}-drill.rpt"))
}
