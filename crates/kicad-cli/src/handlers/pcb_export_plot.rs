//! `pcb export {svg,pdf,dxf,ps}` — port of the
//! `command_pcb_export_{svg,pdf,dxf,ps}.cpp` option translation + the matching
//! `PCBNEW_JOBS_HANDLER::JobExport{Svg,Pdf,Dxf,Ps}` plot calls. Wired to
//! `kicad-pcb-plot` (`PcbPlotter::plot`).
//!
//! Per the `kicad-pcb-plot` COVERAGE: SVG is structural-parity, PDF is
//! path-geometry parity, DXF diverges at the file level (master skeleton), PS
//! has no 9.0.2 oracle. The CLI layer here is the *arg translation + naming +
//! stdout/exit* shell over that pipeline.

use kicad_pcb::pcb_plot_params::{DrillMarks, DxfUnits, PcbPlotParams, PlotFormat};
use kicad_pcb_plot::pcb_plotter::{build_plot_file_name, PcbPlotter};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::pcb_export::{
    board_base_name, convert_layer_arg, load_board, GENERATOR_VERSION,
};
use crate::handlers::Output;

/// Which plot format this command produces.
#[derive(Clone, Copy)]
pub enum Kind {
    Svg,
    Pdf,
    Dxf,
    Ps,
}

impl Kind {
    fn format(self) -> PlotFormat {
        match self {
            Kind::Svg => PlotFormat::Svg,
            Kind::Pdf => PlotFormat::Pdf,
            Kind::Dxf => PlotFormat::Dxf,
            Kind::Ps => PlotFormat::Post,
        }
    }

    fn ext(self) -> &'static str {
        match self {
            Kind::Svg => "svg",
            Kind::Pdf => "pdf",
            Kind::Dxf => "dxf",
            Kind::Ps => "ps",
        }
    }
}

#[allow(clippy::field_reassign_with_default)]
pub fn run(args: &ParsedArgs, kind: Kind) -> Output {
    let input = args.get_or_default("input", "");

    if !std::path::Path::new(input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Board file does not exist or is not accessible\n");
    }

    let scale: f64 = args.get_or_default("--scale", "1").parse().unwrap_or(1.0);

    let mut opts = PcbPlotParams::default();
    opts.format = kind.format();
    opts.scale = scale;
    opts.auto_scale = false;
    opts.plot_drawing_sheet = args.flag("--include-border-title");
    opts.black_and_white = args.flag("--black-and-white");
    opts.negative = args.flag("--negative");
    opts.mirror = args.flag("-m") || args.flag("--mirror");
    opts.plot_reference = !args.flag("--exclude-refdes");
    opts.plot_value = !args.flag("--exclude-value");
    opts.subtract_mask_from_silk = args.flag("--subtract-soldermask");
    opts.use_aux_origin = args.flag("--use-drill-origin");
    opts.svg_fit_page_to_board = args.flag("--fit-page-to-board");

    // --drill-shape-option: 0=none, 1=small, 2=full (default 2).
    let drill_shape: i32 = args.get_or_default("--drill-shape-opt", "2").parse().unwrap_or(2);
    opts.drill_marks = DrillMarks::from_i32(drill_shape).unwrap_or(DrillMarks::FullDrillShape);

    if matches!(kind, Kind::Dxf) {
        opts.dxf_units = match args.get_or_default("--output-units", "in") {
            "mm" => DxfUnits::Mm,
            _ => DxfUnits::Inch,
        };
    }

    // SVG precision default (kicad-cli uses 4).
    opts.svg_precision = 4;

    let Some(board) = load_board(input) else {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE);
    };

    // Layer sequence.
    let layers_arg = args.get_or_default("--layers", "");
    let mut diagnostics = String::new();
    let layers: Vec<_> = if layers_arg.is_empty() {
        board.enabled_layers().seq_stackup_for_plotting()
    } else {
        let (seq, diag) = convert_layer_arg(layers_arg, &board);
        diagnostics.push_str(&diag);
        seq
    };
    let common_arg = args.get_or_default("--common-layers", "");
    let common: Vec<_> = if common_arg.is_empty() {
        Vec::new()
    } else {
        let (seq, diag) = convert_layer_arg(common_arg, &board);
        diagnostics.push_str(&diag);
        seq
    };

    // Output mode: single file vs multi (per-layer files).
    let single = args.flag("--mode-single")
        || (!args.flag("--mode-multi") && !args.flag("--mode-separate") && !args.flag("--mode-multipage"));

    let configured = args.get_or_default("--output", "");
    let output_path = if !configured.is_empty() {
        configured.to_owned()
    } else if single {
        // <board>.<ext>
        build_plot_file_name(&board_base_name(&board), "", "", kind.ext()).0
    } else {
        // multi: output is the board directory.
        std::path::Path::new(input)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    };

    let mut plotter = PcbPlotter::new(&board, &opts);
    plotter.generator_version = GENERATOR_VERSION.to_owned();

    let outputs = match plotter.plot(&output_path, &layers, &common, false, single, None, None, None) {
        Ok(o) => o,
        Err(_) => {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).out(diagnostics);
        }
    };

    let mut stdout = diagnostics;
    for out in &outputs {
        if let Some(parent) = std::path::Path::new(&out.path).parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        if std::fs::write(&out.path, &out.bytes).is_err() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).out(stdout);
        }
        stdout.push_str(&format!("Plotted to '{}'.\n", out.path));
    }

    Output::code(exit_codes::OK).out(stdout)
}
