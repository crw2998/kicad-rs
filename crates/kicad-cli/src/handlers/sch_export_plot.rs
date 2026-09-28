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

    // `EESCHEMA_JOBS_HANDLER::InitRenderSettings`
    // (`eeschema/eeschema_jobs_handler.cpp:244-275`): the `--drawing-sheet`
    // override first, then the project's own
    // `schematic.page_layout_descr_file`; an empty result means the built-in
    // default sheet.
    opts.drawing_sheet_file = {
        let override_path = args.get_or_default("--drawing-sheet", "");

        if override_path.is_empty() {
            project_drawing_sheet(Path::new(input)).unwrap_or_default()
        } else {
            override_path.to_owned()
        }
    };

    // `${KICAD_VERSION}` in the drawing sheet's title block: the C++ resolves
    // it from `GetBaseVersion()` whenever `PgmOrNull()` is non-null, which it
    // is for `kicad-cli` (`kicad/kicad_cli.cpp:681` calls `SetPgm`).
    opts.kicad_version = Some(crate::handlers::version::MAJOR_MINOR_PATCH.to_owned());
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

    // Output: a directory or a single file, decided by FORMAT ALONE.
    //
    // NOTE(kicad parity): `kicad-cli` fixes this per subcommand at
    // registration time and never looks at the path
    // (`kicad/kicad_cli.cpp:188-199` @ `87de73b`; 9.0.2 spells the same thing
    // with the older `bool aOutputIsDir`):
    //
    // ```cpp
    // exportSchDxfCmd { "dxf", …, SCH_PLOT_FORMAT::DXF,  IO_TYPE::DIRECTORY };
    // exportSchHpglCmd{ "hpgl",…, SCH_PLOT_FORMAT::HPGL, IO_TYPE::DIRECTORY };
    // exportSchPdfCmd { "pdf", …, SCH_PLOT_FORMAT::PDF,  IO_TYPE::FILE      };
    // exportSchPostscriptCmd{ "ps", …, SCH_PLOT_FORMAT::POST, IO_TYPE::DIRECTORY };
    // exportSchSvgCmd { "svg", …, SCH_PLOT_FORMAT::SVG,  IO_TYPE::DIRECTORY };
    // exportSchPngCmd { "png", …, SCH_PLOT_FORMAT::PNG,  IO_TYPE::DIRECTORY };
    // ```
    //
    // and `EESCHEMA_JOBS_HANDLER::JobExportPlot`
    // (`eeschema/eeschema_jobs_handler.cpp:345-368`) then switches on
    // `GetOutputPathIsDirectory()` alone to fill `m_outputDirectory` or
    // `m_outputFile`.
    //
    // This USED to be a `configured.ends_with('/') || p.is_dir()` guess, which
    // has no counterpart in the real tool and lost pages silently: SVG/PS/DXF
    // write one file per sheet, so `-o out.svg` on a 3-page hierarchy wrote all
    // three sheets to the same path — exit 0, three "Plotted to 'out.svg'."
    // lines, and only the last page on disk. Measured against real
    // `kicad-cli 9.0.2`: `-o out_b.svg` (nonexistent, `.svg` extension) creates
    // a DIRECTORY named `out_b.svg/` and writes 3 files into it; neither
    // existence nor a trailing slash nor the extension changes that. In the
    // other direction, `sch export pdf -o pdir/` FAILS in the real tool
    // ("Failed to create file 'pdir/'."), because for PDF the argument is
    // unconditionally a file.
    let output_is_dir = !matches!(kind, Kind::Pdf);

    let configured = args.get_or_default("--output", "");
    if !configured.is_empty() {
        // `PATHS::EnsurePathExists( outPath, !GetOutputPathIsDirectory() )`
        // (`common/paths.cpp:467`), reported as ERR_INVALID_OUTPUT_CONFLICT by
        // `JobExportPlot`.
        let to_create =
            if output_is_dir { Some(Path::new(configured)) } else { Path::new(configured).parent() };

        if let Some(dir) = to_create {
            if !dir.as_os_str().is_empty() && std::fs::create_dir_all(dir).is_err() {
                return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                    .err("Failed to create output directory\n");
            }
        }

        if output_is_dir {
            opts.output_directory = configured.to_owned();
        } else {
            opts.output_file = configured.to_owned();
        }
    }

    let outputs = match plotter.plot(kind.format(), &opts) {
        Ok(o) => o,
        Err(_) => return Output::code(exit_codes::ERR_UNKNOWN),
    };

    // `REPORTER::Report( …, RPT_SEVERITY_WARNING )`: drawing-sheet content that
    // was requested but could not be drawn.  Silence here is what sent two
    // schematic-generator agents hunting for a missing option, so it goes to
    // stderr rather than nowhere.
    let mut stderr = String::new();
    for warning in plotter.warnings() {
        stderr.push_str(&format!("Warning: {warning}\n"));
    }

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
            return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT).out(stdout).err(stderr);
        }
        stdout.push_str(&format!("Plotted to '{}'.\n", out.path.display()));
    }

    stdout.push_str("Done.\n");

    Output::code(exit_codes::OK).out(stdout).err(stderr)
}

/// `SCHEMATIC_SETTINGS::m_SchDrawingSheetFileName`
/// (`eeschema/schematic_settings.cpp:214`, the project file's
/// `schematic.page_layout_descr_file`), resolved the way
/// `FILENAME_RESOLVER::ResolvePath` does for the two forms that occur in
/// practice: `${KIPRJMOD}/...` and a path relative to the project directory.
///
/// Returns `None` when there is no project file or the key is absent/empty.
fn project_drawing_sheet(sch: &Path) -> Option<String> {
    let dir = sch.parent()?;
    let pro = dir.join(sch.file_stem()?).with_extension("kicad_pro");
    let text = std::fs::read_to_string(&pro).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;

    let raw = json
        .get("schematic")?
        .get("page_layout_descr_file")?
        .as_str()?
        .trim();

    if raw.is_empty() {
        return None;
    }

    let expanded = raw.replace("${KIPRJMOD}", &dir.to_string_lossy());
    let path = Path::new(&expanded);

    Some(if path.is_absolute() {
        expanded
    } else {
        dir.join(path).to_string_lossy().into_owned()
    })
}
