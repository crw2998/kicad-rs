//! `sch export {pdf,svg,ps,dxf}` — port of `command_sch_export_plot.cpp` +
//! `EESCHEMA_JOBS_HANDLER::JobExportPlot`. Wired to `kicad-sch-plot`
//! (`SchPlotter::load` / `plot`, `SchPlotOpts` ≅ `SCH_PLOT_OPTS`).
//!
//! `--pages`, `--exclude-drawing-sheet`, `--no-background-color`,
//! `-b/--black-and-white`, `-t/--theme` are translated 1:1. PNG / HPGL are not
//! routed here (HPGL is rejected by the CLI; PNG backend not wired).

use std::path::Path;

use kicad_plot::types::PlotFormat;
use kicad_sch_plot::{SchPlotOpts, SchPlotter};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::Output;

#[derive(Clone, Copy)]
pub enum Kind {
    Pdf,
    Svg,
    Ps,
    Dxf,
}

impl Kind {
    fn format(self) -> PlotFormat {
        match self {
            Kind::Pdf => PlotFormat::Pdf,
            Kind::Svg => PlotFormat::Svg,
            Kind::Ps => PlotFormat::Post,
            Kind::Dxf => PlotFormat::Dxf,
        }
    }
}

#[allow(clippy::field_reassign_with_default)]
pub fn run(args: &ParsedArgs, kind: Kind) -> Output {
    let input = args.get_or_default("input", "");

    if !Path::new(input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Schematic file does not exist or is not accessible\n");
    }

    let mut plotter = match SchPlotter::load(Path::new(input)) {
        Ok(p) => p,
        Err(_) => return Output::code(exit_codes::ERR_INVALID_INPUT_FILE),
    };

    let mut opts = SchPlotOpts::default();
    opts.plot_drawing_sheet = !args.flag("--exclude-drawing-sheet");
    opts.black_and_white = args.flag("-b") || args.flag("--black-and-white");
    opts.use_background_color = !args.flag("--no-background-color");
    opts.theme = args.get_or_default("--theme", "").to_owned();

    // --pages A,B,C → explicit page selection (empty = all).
    let pages = args.get_or_default("--pages", "");
    if !pages.is_empty() {
        opts.plot_all = false;
        opts.plot_pages = pages.split(',').map(|s| s.trim().to_owned()).collect();
    } else {
        opts.plot_all = true;
    }

    // Output: a single explicit file (`output_file`) or a directory.
    let configured = args.get_or_default("--output", "");
    if !configured.is_empty() {
        let p = Path::new(configured);
        // A path ending in a separator (or an existing dir) is a directory.
        if configured.ends_with('/') || p.is_dir() {
            opts.output_directory = configured.to_owned();
        } else {
            opts.output_file = configured.to_owned();
        }
    }

    let outputs = match plotter.plot(kind.format(), &opts) {
        Ok(o) => o,
        Err(_) => return Output::code(exit_codes::ERR_UNKNOWN),
    };

    for out in &outputs {
        if let Some(parent) = out.path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        if std::fs::write(&out.path, &out.bytes).is_err() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT);
        }
    }

    Output::code(exit_codes::OK)
}
