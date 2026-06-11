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

fn build_pcb_export() -> Parser {
    let mut p = Parser::new("export");
    p.description = "Export utilities (Gerbers, drill, position files, etc)".into();
    // The 3D-format commands (brep/glb/step/...) and plot commands. Argument
    // sets are stubbed; only their registration/descriptions matter for the
    // skeleton. See COVERAGE.md for the wave-B plumbing seams.
    for (name, desc) in [
        ("brep", "Export BREP"),
        ("drill", "Generate Drill Files"),
        ("dxf", "Generate a DXF from a list of layers"),
        ("gencad", "Export the PCB in Gencad format"),
        ("gerber", "Plot given layers to a single Gerber file"),
        (
            "gerbers",
            "Plot multiple Gerbers for a PCB, including the ability to use stored board plot settings",
        ),
        ("glb", "Export GLB (binary GLTF)"),
        ("ipc2581", "Export the PCB in IPC-2581 format"),
        ("ipcd356", "Generate IPC-D-356 netlist file"),
        ("odb", "Export the PCB in ODB++ format"),
        ("pdf", "Generate PDF from a list of layers"),
        ("ply", "Export PLY"),
        ("pos", "Generate Position File"),
        ("step", "Export STEP"),
        ("stl", "Export STL"),
        ("svg", "Generate SVG outputs of a given layer list"),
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

fn build_pcb() -> Parser {
    let mut p = Parser::new("pcb");
    p.description = "PCB".into();
    p.add_subparser(build_pcb_drc());
    p.add_subparser(build_pcb_export());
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

fn build_sch_export() -> Parser {
    let mut p = Parser::new("export");
    p.description = "Export utilities (netlist, pdf, bom, etc)".into();
    p.add_subparser(build_sch_export_netlist());
    for (name, desc) in [
        ("bom", "Generate a Bill of Materials (BOM)"),
        ("dxf", "Export DXF"),
        ("hpgl", "Export HPGL"),
        ("pdf", "Export PDF"),
        ("ps", "Export PS"),
        (
            "python-bom",
            "Export the legacy BOM XML format used in the schematic editor with Python scripts",
        ),
        ("svg", "Export SVG"),
    ] {
        let mut c = Parser::new(name);
        c.description = desc.into();
        c.add_positional(pos_input_file());
        c.add_optional(opt_output_file());
        p.add_subparser(c);
    }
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
    root.add_subparser(build_jobset());
    root.add_subparser(build_pcb());
    root.add_subparser(build_sch());
    root.add_subparser(build_sym());
    root.add_subparser(build_version());
    root
}
