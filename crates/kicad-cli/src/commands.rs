//! Builds the `kicad-cli` command tree, mirroring the registration in
//! `kicad/kicad/kicad_cli.cpp` (`commandStack`) and the per-command argument
//! definitions in `kicad/kicad/cli/command_*.cpp`.
//!
//! Each command's argument set, help strings, metavars, defaults and
//! descriptions are copied verbatim from the C++ so the help/usage/error
//! output matches byte-for-byte.

use crate::argparse::{Arg, DefaultRepr, NArgs, Parser};

// `ARG_HELP_DESC` etc. are handled inside `Parser::new`. Here we only add the
// command-specific arguments.

fn opt_output_file() -> Arg {
    // addCommonArgs OUTPUT/FILE (command.cpp:170)
    Arg {
        names: vec!["-o".into(), "--output".into()],
        metavar: Some("OUTPUT_FILE".into()),
        help: "Output file".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str(String::new()),
        repeatable: false,
    }
}

fn opt_output_dir() -> Arg {
    Arg {
        names: vec!["-o".into(), "--output".into()],
        metavar: Some("OUTPUT_DIR".into()),
        help: "Output directory".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str(String::new()),
        repeatable: false,
    }
}

fn opt_output_file_or_dir() -> Arg {
    Arg {
        names: vec!["-o".into(), "--output".into()],
        metavar: Some("OUTPUT_FILE_OR_DIR".into()),
        help: "Output file or directory".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str(String::new()),
        repeatable: false,
    }
}

fn pos_input_file() -> Arg {
    Arg {
        names: vec!["input".into()],
        metavar: Some("INPUT_FILE".into()),
        help: "Input file".into(),
        nargs: NArgs::ExactlyOne,
        default: DefaultRepr::None,
        repeatable: false,
    }
}

fn pos_input_dir() -> Arg {
    Arg {
        names: vec!["input".into()],
        metavar: Some("INPUT_DIR".into()),
        help: "Input directory".into(),
        nargs: NArgs::ExactlyOne,
        default: DefaultRepr::None,
        repeatable: false,
    }
}

fn pos_input_file_or_dir() -> Arg {
    Arg {
        names: vec!["input".into()],
        metavar: Some("INPUT_FILE_OR_DIR".into()),
        help: "Input file or directory".into(),
        nargs: NArgs::ExactlyOne,
        default: DefaultRepr::None,
        repeatable: false,
    }
}

fn flag(names: Vec<&str>, help: &str) -> Arg {
    Arg {
        names: names.into_iter().map(|s| s.to_string()).collect(),
        metavar: None,
        help: help.into(),
        nargs: NArgs::Flag,
        default: DefaultRepr::None,
        repeatable: false,
    }
}

fn opt_define_var() -> Arg {
    // addDefineArg (command.cpp:212)
    Arg {
        names: vec!["--define-var".into(), "-D".into()],
        metavar: Some("KEY=VALUE".into()),
        help: "Overrides or adds project variables, can be used multiple times to declare \
multiple variables.\nUse in the format of '--define-var key=value' or '-D key=value'"
            .into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::EmptyMap,
        repeatable: true,
    }
}

// ---------------------------------------------------------------------------
// version
// ---------------------------------------------------------------------------

fn build_gerber() -> Parser {
    // command_gerber.h
    let mut p = Parser::new("gerber");
    p.description = "View and compare existing Gerber/Excellon files. To export Gerbers from a \
                     PCB, use 'pcb export gerbers'"
        .into();

    // command_gerber_convert.h
    let mut convert = Parser::new("convert");
    convert.description = "Convert Gerber/Excellon files to other formats".into();

    // command_gerber_convert_png.cpp
    let mut png = Parser::new("png");
    png.description = "Convert a Gerber or Excellon file to PNG image".into();
    png.add_positional(pos_input_file());
    png.add_optional(opt_output_file());
    png.add_optional(opt_str(
        vec!["--dpi"],
        Some("DPI"),
        "Resolution in DPI (default: 300)",
        "300",
    ));
    png.add_optional(opt_str(
        vec!["--width"],
        Some("PIXELS"),
        "Output width in pixels (overrides DPI)",
        "0",
    ));
    png.add_optional(opt_str(
        vec!["--height"],
        Some("PIXELS"),
        "Output height in pixels (overrides DPI)",
        "0",
    ));
    png.add_optional(flag(vec!["--no-antialias"], "Disable anti-aliasing"));
    png.add_optional(flag(vec!["--transparent"], "Use transparent background (default)"));
    png.add_optional(flag(vec!["--strict"], "Fail on any parse warnings or errors"));
    png.add_optional(opt_str(
        vec!["--units"],
        Some("UNITS"),
        "Units for viewport parameters, options: mm, inch, mils (default: mm)",
        "mm",
    ));
    png.add_optional(opt_str(vec!["--origin-x"], Some("VALUE"), "Viewport origin X", "0"));
    png.add_optional(opt_str(vec!["--origin-y"], Some("VALUE"), "Viewport origin Y", "0"));
    png.add_optional(opt_str(
        vec!["--window-width"],
        Some("VALUE"),
        "Viewport width (enables viewport mode)",
        "0",
    ));
    png.add_optional(opt_str(
        vec!["--window-height"],
        Some("VALUE"),
        "Viewport height (enables viewport mode)",
        "0",
    ));
    png.add_optional(opt_str(
        vec!["--foreground"],
        Some("COLOR"),
        "Foreground color as hex (e.g., '#FFFFFF')",
        "",
    ));
    png.add_optional(opt_str(
        vec!["--background"],
        Some("COLOR"),
        "Background color as hex (e.g., '#000000')",
        "",
    ));
    convert.add_subparser(png);
    p.add_subparser(convert);

    // command_gerber_info.cpp
    let mut info = Parser::new("info");
    info.description = "Display information about a Gerber or Excellon file".into();
    info.add_positional(pos_input_file());
    info.add_optional(opt_str(
        vec!["--format"],
        Some("FORMAT"),
        "Output format, options: text, json",
        "text",
    ));
    info.add_optional(opt_str(
        vec!["--units"],
        Some("UNITS"),
        "Output units, options: mm, inch, mils (default: mm)",
        "mm",
    ));
    info.add_optional(flag(vec!["--area"], "Calculate and display copper area"));
    info.add_optional(flag(vec!["--strict"], "Fail on any parse warnings or errors"));
    p.add_subparser(info);

    // command_gerber_diff.cpp
    let mut diff = Parser::new("diff");
    diff.description = "Compare two Gerber or Excellon files and show differences".into();
    diff.add_optional(opt_output_file());
    diff.add_positional(Arg {
        names: vec!["file1".into()],
        metavar: Some("FILE1".into()),
        help: "Reference file (first Gerber/Excellon file)".into(),
        nargs: NArgs::ExactlyOne,
        default: DefaultRepr::None,
        repeatable: false,
    });
    diff.add_positional(Arg {
        names: vec!["file2".into()],
        metavar: Some("FILE2".into()),
        help: "Comparison file (second Gerber/Excellon file)".into(),
        nargs: NArgs::ExactlyOne,
        default: DefaultRepr::None,
        repeatable: false,
    });
    diff.add_optional(opt_str(
        vec!["--format"],
        Some("FORMAT"),
        "Output format: png, text, or json (default: png)",
        "png",
    ));
    diff.add_optional(opt_str(
        vec!["--dpi"],
        Some("DPI"),
        "Resolution in DPI for PNG output (default: 300)",
        "300",
    ));
    diff.add_optional(flag(vec!["--no-antialias"], "Disable anti-aliasing for PNG output"));
    diff.add_optional(flag(
        vec!["--transparent"],
        "Use transparent background for PNG output",
    ));
    diff.add_optional(flag(
        vec!["--exit-code-only"],
        "Only set exit code (0=identical, 1=different), no output",
    ));
    diff.add_optional(opt_str(
        vec!["--tolerance"],
        Some("TOLERANCE"),
        "Tolerance in nm for floating point comparisons (default: 0)",
        "0",
    ));
    diff.add_optional(flag(vec!["--strict"], "Fail on any parse warnings or errors"));
    diff.add_optional(flag(
        vec!["--no-align"],
        "Skip bounding-box origin alignment; catches absolute-placement regressions",
    ));
    p.add_subparser(diff);

    p
}

fn build_version() -> Parser {
    let mut p = Parser::new("version");
    p.description = "Reports the version info in various formats".into();
    // command_version.cpp:37
    p.add_optional(Arg {
        names: vec!["--format".into()],
        metavar: None,
        help: "version info format (plain, commit, about)".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str("plain".into()),
        repeatable: false,
    });
    p
}

// ---------------------------------------------------------------------------
// sym
// ---------------------------------------------------------------------------

fn build_sym_upgrade() -> Parser {
    // command_sym_upgrade.cpp
    let mut p = Parser::new("upgrade");
    p.description =
        "Upgrades the symbol library to the current kicad version format".into();
    p.add_positional(pos_input_file_or_dir());
    p.add_optional(opt_output_file_or_dir());
    p.add_optional(flag(
        vec!["--force"],
        "Forces the symbol library to be resaved regardless of versioning",
    ));
    p
}

fn build_sym_export_svg() -> Parser {
    // command_sym_export_svg.cpp — stubbed (needs sch-plot sibling).
    let mut p = Parser::new("svg");
    p.description = "Exports the symbol or entire symbol library to SVG".into();
    p.add_positional(pos_input_file());
    p.add_optional(opt_output_dir());
    p.add_optional(flag(vec!["--black-and-white"], "Black and white only"));
    p.add_optional(Arg {
        names: vec!["--symbol".into()],
        metavar: None,
        help: "Specific symbol to export within the library".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str(String::new()),
        repeatable: false,
    });
    p.add_optional(flag(vec!["--include-hidden-pins"], "Include hidden pins"));
    p.add_optional(flag(
        vec!["--include-hidden-fields"],
        "Include hidden fields",
    ));
    p
}

fn build_sym() -> Parser {
    let mut p = Parser::new("sym");
    p.description = "Symbol and Symbol Libraries".into();
    let mut export = Parser::new("export");
    export.description = "Export utilities (svg)".into();
    export.add_subparser(build_sym_export_svg());
    p.add_subparser(export);
    p.add_subparser(build_sym_upgrade());
    p
}

// ---------------------------------------------------------------------------
// fp
// ---------------------------------------------------------------------------

fn build_fp_upgrade() -> Parser {
    // command_fp_upgrade.cpp — input dir, output dir
    let mut p = Parser::new("upgrade");
    p.description =
        "Upgrades the footprint library to the current kicad version format".into();
    p.add_positional(pos_input_dir());
    p.add_optional(opt_output_dir());
    p.add_optional(flag(
        vec!["--force"],
        "Forces the footprint library to be resaved regardless of versioning",
    ));
    p
}

fn build_fp_export_svg() -> Parser {
    let mut p = Parser::new("svg");
    p.description = "Exports the footprint or entire footprint library to SVG".into();
    p.add_positional(pos_input_file());
    p.add_optional(opt_output_dir());
    p
}

fn build_fp() -> Parser {
    let mut p = Parser::new("fp");
    p.description = "Footprint and Footprint Libraries".into();
    let mut export = Parser::new("export");
    export.description = "Export utilities (svg)".into();
    export.add_subparser(build_fp_export_svg());
    p.add_subparser(export);
    p.add_subparser(build_fp_upgrade());
    p
}

// ---------------------------------------------------------------------------
// pcb
// ---------------------------------------------------------------------------

fn build_pcb_drc() -> Parser {
    // command_pcb_drc.cpp
    let mut p = Parser::new("drc");
    p.description = "Runs the Design Rules Check (DRC) on the PCB and creates a report".into();
    p.add_positional(pos_input_file());
    p.add_optional(opt_output_file());
    p.add_optional(opt_define_var());
    p.add_optional(Arg {
        names: vec!["--format".into()],
        metavar: Some("FORMAT".into()),
        help: "Output file format, options: json, report".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str("report".into()),
        repeatable: false,
    });
    p.add_optional(flag(
        vec!["--all-track-errors"],
        "Report all errors for each track",
    ));
    p.add_optional(flag(
        vec!["--schematic-parity"],
        "Test for parity between PCB and schematic",
    ));
    p.add_optional(Arg {
        names: vec!["--units".into()],
        metavar: Some("UNITS".into()),
        help: "Report units; valid options: in, mm, mils".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str("mm".into()),
        repeatable: false,
    });
    p.add_optional(flag(
        vec!["--severity-all"],
        "Report all DRC violations, this is equivalent to including all the other severity arguments",
    ));
    p.add_optional(flag(
        vec!["--severity-error"],
        "Report all DRC error level violations, this can be combined with the other severity arguments",
    ));
    p.add_optional(flag(
        vec!["--severity-warning"],
        "Report all DRC warning level violations, this can be combined with the other severity arguments",
    ));
    p.add_optional(flag(
        vec!["--severity-exclusions"],
        "Report all excluded DRC violations, this can be combined with the other severity arguments",
    ));
    p.add_optional(flag(
        vec!["--exit-code-violations"],
        "Return a nonzero exit code if DRC violations exist",
    ));
    // master-only (not in 9.0.2): command_pcb_drc.cpp:94,98
    p.add_optional(flag(vec!["--refill-zones"], "Refill zones before running DRC"));
    p.add_optional(flag(
        vec!["--save-board"],
        "Save the board after DRC, must be used with --refill-zones",
    ));
    p
}

fn opt_str(names: Vec<&str>, metavar: Option<&str>, help: &str, default: &str) -> Arg {
    Arg {
        names: names.into_iter().map(|s| s.to_string()).collect(),
        metavar: metavar.map(|s| s.to_string()),
        help: help.into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str(default.into()),
        repeatable: false,
    }
}

fn arg_layers() -> Arg {
    opt_str(
        vec!["-l", "--layers"],
        Some("LAYER_LIST"),
        "Comma separated list of untranslated layer names to include such as F.Cu,B.Cu",
        "",
    )
}

fn arg_common_layers() -> Arg {
    opt_str(
        vec!["--cl", "--common-layers"],
        Some("COMMON_LAYER_LIST"),
        "Layers to include on each plot, comma separated list of untranslated layer names to include such as F.Cu,B.Cu",
        "",
    )
}

/// The shared gerber (single+multi) flag set (`command_pcb_export_gerber.cpp`).
fn add_gerber_args(c: &mut Parser) {
    c.add_positional(pos_input_file());
    c.add_optional(opt_output_file());
    c.add_optional(arg_layers());
    c.add_optional(arg_common_layers());
    c.add_optional(opt_define_var());
    c.add_optional(flag(vec!["--erd", "--exclude-refdes"], "Exclude the reference designator text"));
    c.add_optional(flag(vec!["--ev", "--exclude-value"], "Exclude the value text"));
    c.add_optional(flag(vec!["--ibt", "--include-border-title"], "Include the border and title block"));
    c.add_optional(flag(vec!["--no-x2"], "Do not use the extended X2 format"));
    c.add_optional(flag(vec!["--no-netlist"], "Do not generate netlist attributes"));
    c.add_optional(flag(vec!["--subtract-soldermask"], "Subtract soldermask from silkscreen"));
    c.add_optional(flag(vec!["--disable-aperture-macros"], "Disable aperture macros"));
    c.add_optional(flag(vec!["--use-drill-file-origin"], "Use drill/place file origin"));
    c.add_optional(Arg {
        names: vec!["--precision".into()],
        metavar: Some("PRECISION".into()),
        help: "Precision of Gerber coordinates, valid options: 5 or 6".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str("6".into()),
        repeatable: false,
    });
    c.add_optional(flag(vec!["--no-protel-ext"], "Use KiCad Gerber file extension"));
}

fn build_pcb_export() -> Parser {
    let mut p = Parser::new("export");
    p.description = "Export utilities (Gerbers, drill, position files, etc)".into();

    // gerber (single file)
    let mut gerber = Parser::new("gerber");
    gerber.description = "Plot given layers to a single Gerber file".into();
    add_gerber_args(&mut gerber);
    p.add_subparser(gerber);

    // gerbers (multi-file)
    let mut gerbers = Parser::new("gerbers");
    gerbers.description =
        "Plot multiple Gerbers for a PCB, including the ability to use stored board plot settings".into();
    add_gerber_args(&mut gerbers);
    gerbers.add_optional(flag(
        vec!["--board-plot-params"],
        "Use the Gerber plot settings already configured in the board file",
    ));
    p.add_subparser(gerbers);

    // drill
    let mut drill = Parser::new("drill");
    drill.description = "Generate Drill Files".into();
    drill.add_positional(pos_input_file());
    drill.add_optional(opt_output_dir());
    drill.add_optional(opt_str(vec!["--format"], Some("FORMAT"), "Valid options excellon, gerber.", "excellon"));
    drill.add_optional(opt_str(vec!["--drill-origin"], Some("DRILL_ORIGIN"), "Valid options are: absolute, plot", "absolute"));
    drill.add_optional(opt_str(vec!["--excellon-zeros-format"], Some("ZEROS_FORMAT"), "Valid options are: decimal, suppressleading, suppresstrailing, keep.", "decimal"));
    drill.add_optional(opt_str(vec!["--excellon-oval-format"], Some("OVAL_FORMAT"), "Valid options are: route, alternate.", "alternate"));
    drill.add_optional(opt_str(vec!["-u", "--excellon-units"], Some("UNITS"), "Output units, valid options: in, mm", "mm"));
    drill.add_optional(flag(vec!["--excellon-mirror-y"], "Mirror Y axis"));
    drill.add_optional(flag(vec!["--excellon-min-header"], "Minimal header"));
    drill.add_optional(flag(vec!["--excellon-separate-th"], "Generate independent files for NPTH and PTH holes"));
    drill.add_optional(flag(vec!["--generate-map"], "Generate map / summary of drill hits"));
    drill.add_optional(flag(vec!["--generate-report"], "Generate report of drill hits"));
    drill.add_optional(opt_str(vec!["--report-path"], Some("REPORT_FILE"), "Report output file path", ""));
    drill.add_optional(flag(vec!["--generate-tenting"], "Generate a file specifically for tenting"));
    drill.add_optional(opt_str(vec!["--map-format"], Some("MAP_FORMAT"), "Valid options: pdf, gerberx2, ps, dxf, svg", "pdf"));
    drill.add_optional(opt_str(vec!["--gerber-precision"], None, "Precision of Gerber coordinates (5 or 6)", "6"));
    p.add_subparser(drill);

    // pos
    let mut pos = Parser::new("pos");
    pos.description = "Generate Position File".into();
    pos.add_positional(pos_input_file());
    pos.add_optional(opt_output_file());
    pos.add_optional(opt_str(vec!["--side"], None, "Valid options: front, back, both. Gerber format only supports \"front\" or \"back\".", "both"));
    pos.add_optional(opt_str(vec!["--format"], Some("FORMAT"), "Valid options: ascii, csv, gerber", "ascii"));
    pos.add_optional(opt_str(vec!["--units"], Some("UNITS"), "Output units; ascii or csv format only; valid options: in, mm", "in"));
    pos.add_optional(flag(vec!["--bottom-negate-x"], "Use negative X coordinates for footprints on bottom layer (ascii or csv formats only)"));
    pos.add_optional(flag(vec!["--use-drill-file-origin"], "Use drill/place file origin (ascii or csv only)"));
    pos.add_optional(flag(vec!["--smd-only"], "Include only SMD footprints (ascii or csv only)"));
    pos.add_optional(flag(vec!["--exclude-fp-th"], "Exclude all footprints with through-hole pads (ascii or csv only)"));
    pos.add_optional(flag(vec!["--exclude-dnp"], "Exclude all footprints with the Do Not Populate flag set"));
    pos.add_optional(flag(vec!["--gerber-board-edge"], "Include board edge layer (Gerber only)"));
    pos.add_optional(opt_variants());
    p.add_subparser(pos);

    // svg / pdf / dxf / ps / png (plot)
    for (name, desc) in [
        ("dxf", "Generate a DXF from a list of layers"),
        ("pdf", "Generate PDF from a list of layers"),
        ("png", "Generate PNG images of a given layer list"),
        ("ps", "Generate Postscript outputs of a given layer list"),
        ("svg", "Generate SVG outputs of a given layer list"),
    ] {
        let mut c = Parser::new(name);
        c.description = desc.into();
        add_plot_args(&mut c, name);
        p.add_subparser(c);
    }

    // Unsupported-in-port 3D / fab formats: registered (positional + output)
    // for help/usage, routed to the not-implemented stub.
    for (name, desc) in [
        ("brep", "Export BREP"),
        ("gencad", "Export the PCB in Gencad format"),
        ("glb", "Export GLB (binary GLTF)"),
        ("ipc2581", "Export the PCB in IPC-2581 format"),
        ("ipcd356", "Generate IPC-D-356 netlist file"),
        ("odb", "Export the PCB in ODB++ format"),
        ("ply", "Export PLY"),
        ("step", "Export STEP"),
        ("stl", "Export STL"),
        ("vrml", "Export VRML"),
        ("xao", "Export XAO"),
    ] {
        let mut c = Parser::new(name);
        c.description = desc.into();
        c.add_positional(pos_input_file());
        c.add_optional(opt_output_file());
        p.add_subparser(c);
    }
    p
}

/// Common plot-command arg set (svg/pdf/dxf/ps), per
/// `command_pcb_export_{svg,pdf,dxf,ps}.cpp`.
fn add_plot_args(c: &mut Parser, name: &str) {
    c.add_positional(pos_input_file());
    c.add_optional(opt_output_file());
    c.add_optional(arg_layers());
    c.add_optional(arg_common_layers());
    c.add_optional(opt_define_var());
    c.add_optional(flag(vec!["-m", "--mirror"], "Mirror the board (useful for trying to show bottom layers)"));
    c.add_optional(flag(vec!["--erd", "--exclude-refdes"], "Exclude the reference designator text"));
    c.add_optional(flag(vec!["--ev", "--exclude-value"], "Exclude the value text"));
    c.add_optional(flag(vec!["--ibt", "--include-border-title"], "Include the border and title block"));
    c.add_optional(flag(vec!["--subtract-soldermask"], "Subtract soldermask from silkscreen"));
    c.add_optional(flag(vec!["--negative", "-n"], "Plot as negative (useful for directly etching from the export)"));
    c.add_optional(flag(vec!["--black-and-white"], "Black and white only"));
    c.add_optional(opt_str(vec!["-t", "--theme"], Some("THEME_NAME"), "Color theme to use (will default to PCB editor settings)", ""));
    c.add_optional(Arg {
        names: vec!["--drill-shape-opt".into()],
        metavar: Some("SHAPE_OPTION".into()),
        help: "Set pad/via drill shape option (0 = no shape, 1 = small shape, 2 = actual shape)".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str("2".into()),
        repeatable: false,
    });
    c.add_optional(opt_str(vec!["--scale"], Some("SCALE"), "Scale value to manipulate the size of the plot", "1.0"));
    if name == "svg" || name == "dxf" {
        c.add_optional(flag(vec!["--mode-single"], "Generates a single file with the output arg path acting as the complete directory and filename path. COMMON_LAYER_LIST does not function in this mode. Instead LAYER_LIST controls all layers plotted."));
        c.add_optional(flag(vec!["--mode-multi"], "Generates one file per layer as a prefixed within a output directory."));
    }
    if name == "svg" {
        // command_pcb_export_svg.cpp ARG_PAGE_SIZE ("legacy compat" mode arg).
        c.add_optional(Arg {
            names: vec!["--page-size-mode".into()],
            metavar: Some("MODE".into()),
            help: "Set page sizing mode (0 = page with frame and title block, 1 = \
current page size, 2 = board area only)"
                .into(),
            nargs: NArgs::ZeroOrOne,
            default: DefaultRepr::Str("0".into()),
            repeatable: false,
        });
        c.add_optional(flag(vec!["--fit-page-to-board"], "Fit the page to the board"));
        c.add_optional(flag(vec!["--exclude-drawing-sheet"], "No drawing sheet"));
    }
    if name == "png" {
        // command_pcb_export_png.cpp ARG_DPI / ARG_NO_ANTIALIAS.
        c.add_optional(opt_str(
            vec!["--dpi"],
            Some("DPI"),
            "Resolution in dots per inch (default 300)",
            "300",
        ));
        c.add_optional(flag(vec!["--no-antialias"], "Disable anti-aliasing"));
    }
    if name == "dxf" {
        c.add_optional(flag(vec!["--uc", "--use-contours"], "Plot graphic items using their contours"));
        c.add_optional(flag(vec!["--udo", "--use-drill-origin"], "Use drill/place file origin"));
        c.add_optional(opt_str(vec!["--ou", "--output-units"], Some("UNITS"), "Output units, valid options:in,mm", "in"));
    }
}

fn build_pcb_import() -> Parser {
    // command_pcb_import.cpp
    let mut p = Parser::new("import");
    p.description = "Import a non-KiCad PCB file to KiCad format".into();
    p.add_positional(pos_input_file());
    p.add_optional(opt_output_file());
    p.add_optional(opt_str(
        vec!["--format"],
        Some("FORMAT"),
        "Input format hint: auto, pads, altium, eagle, cadstar, fabmaster, pcad, solidworks (default: auto)",
        "auto",
    ));
    p.add_optional(opt_str(
        vec!["--report-format"],
        Some("FORMAT"),
        "Import report format: none, json, text (default: none)",
        "none",
    ));
    p.add_optional(opt_str(
        vec!["--report-file"],
        Some("FILE"),
        "File path for import report (default: stdout)",
        "",
    ));
    p
}

fn build_pcb() -> Parser {
    let mut p = Parser::new("pcb");
    p.description = "PCB".into();
    p.add_subparser(build_pcb_drc());
    p.add_subparser(build_pcb_export());
    p.add_subparser(build_pcb_import());
    let mut render = Parser::new("render");
    render.description = "Renders the PCB in 3D view to PNG or JPEG image".into();
    render.add_positional(pos_input_file());
    render.add_optional(opt_output_file());
    p.add_subparser(render);
    p
}

// ---------------------------------------------------------------------------
// sch
// ---------------------------------------------------------------------------

fn build_sch_erc() -> Parser {
    // command_sch_erc.cpp
    let mut p = Parser::new("erc");
    p.description =
        "Runs the Electrical Rules Check (ERC) on the schematic and creates a report".into();
    p.add_positional(pos_input_file());
    p.add_optional(opt_output_file());
    p.add_optional(opt_define_var());
    p.add_optional(Arg {
        names: vec!["--format".into()],
        metavar: None,
        help: "Output file format, options: json, report".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str("report".into()),
        repeatable: false,
    });
    p.add_optional(Arg {
        names: vec!["--units".into()],
        metavar: None,
        help: "Report units; valid options: in, mm, mils".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str("mm".into()),
        repeatable: false,
    });
    p.add_optional(flag(
        vec!["--severity-all"],
        "Report all ERC violations, this is equivalent to including all the other severity arguments",
    ));
    p.add_optional(flag(
        vec!["--severity-error"],
        "Report all ERC error level violations, this can be combined with the other severity arguments",
    ));
    p.add_optional(flag(
        vec!["--severity-warning"],
        "Report all ERC warning level violations, this can be combined with the other severity arguments",
    ));
    p.add_optional(flag(
        vec!["--severity-exclusions"],
        "Report all excluded ERC violations, this can be combined with the other severity arguments",
    ));
    p.add_optional(flag(
        vec!["--exit-code-violations"],
        "Return a nonzero exit code if ERC violations exist",
    ));
    // NOTE(kicad parity / deviation): not an upstream `kicad-cli` arg — the
    // command-line spelling of a `.kicad_pro` `erc.rule_severities` entry.
    p.add_optional(Arg {
        names: vec!["--erc-severity".into()],
        metavar: Some("RULE=LEVEL".into()),
        help: "Override the severity of one ERC rule, can be used multiple times.\n\
Use in the format of '--erc-severity rule_id=error|warning|ignore', where rule_id is the \
bracketed id shown in the report (e.g. lib_symbol_issues)"
            .into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::EmptyMap,
        repeatable: true,
    });
    p
}

fn opt_variants() -> Arg {
    // addVariantsArg (command.cpp:227)
    Arg {
        names: vec!["--variant".into()],
        metavar: None,
        help: "The variant name(s) to output, can be used multiple times to specify \
multiple variants.\nWhen specifying multiple variants, use ${VARIANT} in the output path to \
generate separate files for each variant.\nWhen no --variant argument is provided, the default \
variant is output."
            .into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::EmptyMap,
        repeatable: true,
    }
}

fn build_sch_export_netlist() -> Parser {
    // command_sch_export_netlist.cpp
    let mut p = Parser::new("netlist");
    p.description = "Export a netlist".into();
    p.add_positional(pos_input_file());
    p.add_optional(opt_output_file());
    p.add_optional(opt_variants());
    p.add_optional(Arg {
        names: vec!["--format".into()],
        metavar: Some("FORMAT".into()),
        help: "Netlist output format, valid options: kicadsexpr, kicadxml, \
cadstar, orcadpcb2, spice, spicemodel, pads, allegro"
            .into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str("kicadsexpr".into()),
        repeatable: false,
    });
    p
}

fn build_sch_export_bom() -> Parser {
    // command_sch_export_bom.cpp
    let mut p = Parser::new("bom");
    p.description = "Generate a Bill of Materials (BOM)".into();
    p.add_positional(pos_input_file());
    p.add_optional(opt_output_file());
    p.add_optional(opt_variants());
    p.add_optional(opt_str(vec!["--preset"], Some("PRESET"), "Use a named BOM preset setting from the schematic, e.g. \"Grouped By Value\"", ""));
    p.add_optional(opt_str(vec!["--format-preset"], Some("FMT_PRESET"), "Use a named BOM format preset setting from the schematic, e.g. CSV.", ""));
    p.add_optional(opt_str(vec!["--fields"], Some("FIELDS"), "An ordered list of fields to export. See documentation for special substitutions.", "Reference,Value,Footprint,QUANTITY,DNP"));
    p.add_optional(opt_str(vec!["--labels"], Some("LABELS"), "An ordered list of labels to apply the exported fields.", "Refs,Value,Footprint,Qty,DNP"));
    p.add_optional(opt_str(vec!["--group-by"], Some("GROUP_BY"), "Fields to group references by when field values match.", ""));
    p.add_optional(opt_str(vec!["--sort-field"], Some("SORT_BY"), "Field name to sort by.", "Reference"));
    p.add_optional(opt_str(vec!["--sort-asc"], None, "Sort ascending (true) or descending (false).", "true"));
    p.add_optional(opt_str(vec!["--filter"], None, "Filter string to remove output lines.", ""));
    p.add_optional(flag(vec!["--exclude-dnp"], "Exclude symbols marked Do-Not-Populate."));
    p.add_optional(flag(vec!["--include-excluded-from-bom"], "Deprecated.  Has no effect."));
    p.add_optional(opt_str(vec!["--field-delimiter"], Some("FIELD_DELIM"), "Separator between output fields/columns.", ","));
    p.add_optional(opt_str(vec!["--string-delimiter"], Some("STR_DELIM"), "Character to surround fields with.", "\""));
    p.add_optional(opt_str(vec!["--ref-delimiter"], Some("REF_DELIM"), "Character to place between individual references.", ","));
    p.add_optional(opt_str(vec!["--ref-range-delimiter"], Some("REF_RANGE_DELIM"), "Character to place in ranges of references. Leave blank for no ranges.", "-"));
    p.add_optional(flag(vec!["--keep-tabs"], "Keep tab characters from input fields. Stripped by default."));
    p.add_optional(flag(vec!["--keep-line-breaks"], "Keep line break characters from input fields. Stripped by default."));
    p
}

/// Shared schematic plot args (`command_sch_export_plot.cpp`), per format.
fn add_sch_plot_args(c: &mut Parser, name: &str) {
    c.add_positional(pos_input_file());
    c.add_optional(opt_output_file());
    // `COMMAND::addDrawingSheetArg()` (`kicad/cli/command.cpp:204`), which
    // `SCH_EXPORT_PLOT_COMMAND` calls right after `addCommonArgs`.
    c.add_optional(opt_str(
        vec!["--drawing-sheet"],
        Some("SHEET_PATH"),
        "Path to drawing sheet, this overrides any existing project defined sheet when used",
        "",
    ));
    c.add_optional(opt_define_var());
    c.add_optional(opt_str(vec!["-t", "--theme"], Some("THEME_NAME"), "Color theme to use (will default to schematic settings)", ""));
    c.add_optional(flag(vec!["-b", "--black-and-white"], "Black and white only"));
    c.add_optional(flag(vec!["-e", "--exclude-drawing-sheet"], "No drawing sheet"));
    c.add_optional(opt_str(vec!["--default-font"], None, "Default font name", ""));
    c.add_optional(flag(vec!["--draw-hop-over"], "Draw hop over arcs at wire crossings"));
    c.add_optional(opt_str(vec!["--pages"], Some("PAGE_LIST"), "List of page numbers separated by comma to print, blank or unspecified is equivalent to all pages", ""));
    // NOTE(kicad parity / deviation switch): not an upstream `kicad-cli` arg.
    // It exposes `SCH_PLOT_OPTS`-adjacent `SchPlotOpts::plot_dnp_master`, i.e.
    // KiCad *master*'s `SCH_SYMBOL::Plot` behaviour (body + pins + the
    // `PlotDNP` cross-out).  Default off = `kicad-cli` 9.0.2 oracle behaviour,
    // which omits DNP symbols entirely.  See kicad-sch-plot/COVERAGE.md.
    c.add_optional(flag(
        vec!["--plot-dnp"],
        "Plot Do-Not-Populate symbols with a cross-out marker instead of omitting them \
         (kicad-rs extension; KiCad master behaviour)",
    ));
    if name == "pdf" {
        c.add_optional(flag(vec!["--exclude-pdf-property-popups"], "Do not generate property popups in PDF"));
        c.add_optional(flag(vec!["--exclude-pdf-hierarchical-links"], "Do not generate hierarchical links in PDF"));
        c.add_optional(flag(vec!["--exclude-pdf-metadata"], "Do not generate PDF metadata from AUTHOR and SUBJECT variables"));
    }
    // master: PDF | POST | SVG | PNG get -n/--no-background-color
    // (command_sch_export_plot.cpp:103). DXF does not, but the pre-existing
    // registration kept it there; retain for compatibility.
    if name == "svg" || name == "ps" || name == "dxf" || name == "pdf" || name == "png" {
        c.add_optional(flag(vec!["-n", "--no-background-color"], "Avoid setting a background color (regardless of theme)"));
    }
    if name == "png" {
        // command_sch_export_plot.cpp ARG_DPI / ARG_NO_ANTIALIAS.
        c.add_optional(opt_str(
            vec!["--dpi"],
            Some("DPI"),
            "Resolution in dots per inch (default 300)",
            "300",
        ));
        c.add_optional(flag(vec!["--no-antialias"], "Disable anti-aliasing"));
    }
}

fn build_sch_export() -> Parser {
    let mut p = Parser::new("export");
    p.description = "Export utilities (netlist, pdf, bom, etc)".into();
    p.add_subparser(build_sch_export_netlist());
    p.add_subparser(build_sch_export_bom());

    for (name, desc) in [
        ("dxf", "Export DXF"),
        ("pdf", "Export PDF"),
        ("png", "Export PNG"),
        ("ps", "Export PS"),
        ("svg", "Export SVG"),
    ] {
        let mut c = Parser::new(name);
        c.description = desc.into();
        add_sch_plot_args(&mut c, name);
        p.add_subparser(c);
    }

    // hpgl is deprecated/rejected; python-bom is wired elsewhere.
    let mut hpgl = Parser::new("hpgl");
    hpgl.description = "Export HPGL".into();
    hpgl.add_positional(pos_input_file());
    hpgl.add_optional(opt_output_file());
    p.add_subparser(hpgl);

    let mut pybom = Parser::new("python-bom");
    pybom.description =
        "Export the legacy BOM XML format used in the schematic editor with Python scripts".into();
    pybom.add_positional(pos_input_file());
    pybom.add_optional(opt_output_file());
    p.add_subparser(pybom);

    p
}

fn build_sch() -> Parser {
    let mut p = Parser::new("sch");
    p.description = "Schematics".into();
    p.add_subparser(build_sch_erc());
    p.add_subparser(build_sch_export());
    p
}

// ---------------------------------------------------------------------------
// jobset
// ---------------------------------------------------------------------------

fn build_jobset() -> Parser {
    let mut p = Parser::new("jobset");
    p.description = "Jobset".into();
    let mut run = Parser::new("run");
    run.description = "Runs a jobset file".into();
    // command_jobset_run.cpp:44 addCommonArgs( true, false, FILE, FILE ) adds the
    // positional INPUT_FILE.
    run.add_positional(Arg {
        names: vec!["input".into()],
        metavar: Some("INPUT_FILE".into()),
        help: "Input file".into(),
        nargs: NArgs::ExactlyOne,
        default: DefaultRepr::None,
        repeatable: false,
    });
    // command_jobset_run.cpp:48
    run.add_optional(flag(
        vec!["--stop-on-error"],
        "Stops processing jobs as they are executed sequentially on the first failure of a job",
    ));
    // command_jobset_run.cpp:53 — ARG_JOB_FILE, "-f", metavar JOB_FILE.
    run.add_optional(Arg {
        names: vec!["--file".into(), "-f".into()],
        metavar: Some("JOB_FILE".into()),
        help: "Jobset file to be run".into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str(String::new()),
        repeatable: false,
    });
    // command_jobset_run.cpp:58 — ARG_OUTPUT, metavar OUTPUT.
    run.add_optional(Arg {
        names: vec!["--output".into()],
        metavar: Some("OUTPUT".into()),
        help: "Jobset file output to generate, leave blank for all outputs defined in the jobset"
            .into(),
        nargs: NArgs::ZeroOrOne,
        default: DefaultRepr::Str(String::new()),
        repeatable: false,
    });
    p.add_subparser(run);
    p
}

/// Build the root `kicad-cli` parser with the full command tree.
///
/// NOTE(kicad parity): the root parser uses `default_arguments::none`, so it
/// adds `-v/--version` and `-h/--help` itself (the latter is also added by
/// `Parser::new`, so we replace it to get the `-v` ordering right).
pub fn build_root() -> Parser {
    let mut root = Parser::new("kicad-cli");
    // Replace the default help arg so we can place --version first, matching
    // kicad_cli.cpp:504 (version) then :509 (help).
    root.optionals.clear();
    root.add_optional(flag(
        vec!["-v", "--version"],
        "prints version information and exits",
    ));
    root.add_optional(flag(vec!["-h", "--help"], "Shows help message and exits"));

    // commandStack order does not matter; subcommands render alphabetically.
    root.add_subparser(build_fp());
    root.add_subparser(build_gerber());
    root.add_subparser(build_jobset());
    root.add_subparser(build_pcb());
    root.add_subparser(build_sch());
    root.add_subparser(build_sym());
    root.add_subparser(build_version());
    root
}
