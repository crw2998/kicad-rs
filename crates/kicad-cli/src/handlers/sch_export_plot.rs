//! `sch export {pdf,svg,ps,dxf}` — port of `command_sch_export_plot.cpp` +
//! `EESCHEMA_JOBS_HANDLER::JobExportPlot`. Wired to `kicad-sch-plot`
//! (`SchPlotter::load` / `plot`, `SchPlotOpts` ≅ `SCH_PLOT_OPTS`).
//!
//! `--pages`, `--exclude-drawing-sheet`, `--no-background-color`,
//! `-b/--black-and-white`, `-t/--theme`, `--dpi`/`--no-antialias` (PNG) are
//! translated 1:1. HPGL is not routed here (rejected by the CLI).
//!
//! `--plot-dnp` is a kicad-rs-only extension (no upstream equivalent) wired to
//! the `plot_dnp_master` deviation switch.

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
    Png,
}

impl Kind {
    fn format(self) -> PlotFormat {
        match self {
            Kind::Pdf => PlotFormat::Pdf,
            Kind::Svg => PlotFormat::Svg,
            Kind::Ps => PlotFormat::Post,
            Kind::Dxf => PlotFormat::Dxf,
            Kind::Png => PlotFormat::Png,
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

    // command_sch_export_plot.cpp PNG branch: --dpi range validation with the
    // exact stderr message, then --no-antialias.
    if matches!(kind, Kind::Png) {
        let dpi: i32 = args.get_or_default("--dpi", "300").parse().unwrap_or(300);

        if !(kicad_plot::png_plotter::MIN_PNG_DPI..=kicad_plot::png_plotter::MAX_PNG_DPI)
            .contains(&dpi)
        {
            return Output::code(exit_codes::ERR_ARGS).err(format!(
                "DPI must be between {} and {}\n",
                kicad_plot::png_plotter::MIN_PNG_DPI,
                kicad_plot::png_plotter::MAX_PNG_DPI
            ));
        }

        opts.png_dpi = dpi;
        opts.png_antialias = !args.flag("--no-antialias");
    }

    opts.plot_drawing_sheet = !args.flag("--exclude-drawing-sheet");
    opts.black_and_white = args.flag("-b") || args.flag("--black-and-white");
    opts.use_background_color = !args.flag("--no-background-color");
    opts.theme = args.get_or_default("--theme", "").to_owned();

    // NOTE(kicad parity / deviation switch): `--plot-dnp` is a kicad-rs
    // extension (no upstream `kicad-cli` equivalent) that selects KiCad
    // *master*'s DNP handling — symbol body + pins + the `PlotDNP` cross-out.
    // Unset (the default) reproduces `kicad-cli` 9.0.2, which omits DNP
    // symbols entirely; that is what the SVG/PDF oracles are pinned to.
    opts.plot_dnp_master = args.flag("--plot-dnp");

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

    // SCH_PLOTTER per-file reporter line + the "Done." tail
    // (sch_plotter.cpp:565 / :729).
    let mut stdout = String::new();

    for out in &outputs {
        if let Some(parent) = out.path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        if std::fs::write(&out.path, &out.bytes).is_err() {
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).out(stdout);
        }
        stdout.push_str(&format!("Plotted to '{}'.\n", out.path.display()));
    }

    stdout.push_str("Done.\n");

    Output::code(exit_codes::OK).out(stdout)
}
