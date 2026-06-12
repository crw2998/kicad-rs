//! `kicad-cli-rs` — a Rust port of `kicad/kicad/kicad_cli.cpp` and the
//! `kicad/kicad/cli/command_*.cpp` command tree (Phase 4 headless CLI parity).
//!
//! The public entry point is [`run`], which takes the argv tail (everything
//! after the program name) and returns an [`handlers::Output`] carrying the
//! stdout/stderr text and process exit code. The binary in `main.rs` is a thin
//! wrapper that prints those streams and exits. Splitting it this way lets the
//! golden tests assert on each stream and the exit code without spawning a
//! subprocess.

#![forbid(unsafe_code)]

pub mod argparse;
pub mod commands;
pub mod exit_codes;
pub mod gerbview;
pub mod handlers;
pub mod jobs;
pub mod string_utils;

use argparse::{Dispatch, ParsedArgs};
use handlers::{todo_subcommand, Output};

/// Execute the CLI for the given argument tail (no program name).
pub fn run(args: &[String]) -> Output {
    let root = commands::build_root();

    // kicad_cli.cpp: an empty invocation prints root help and returns ERR_ARGS.
    let dispatch = root.dispatch(args);

    match dispatch {
        Dispatch::Help(text) => Output::code(exit_codes::OK).out(text),
        Dispatch::Error { message, help } => {
            // kicad_cli.cpp:542 — error to stdout (wxPrintf), then help, ERR_ARGS.
            Output::code(exit_codes::ERR_ARGS)
                .out(format!("{message}\n"))
                .out(help)
        }
        Dispatch::Run { path, args } => route(&root, &path, &args),
    }
}

/// Route a successfully-parsed leaf command to its handler by full path.
fn route(root: &argparse::Parser, path: &str, args: &ParsedArgs) -> Output {
    // Top-level `--version`/`-v` redirects to the version command
    // (kicad_cli.cpp:579).
    if path == "kicad-cli" {
        if args.flag("--version") {
            return handlers::version::run(args, true);
        }
        // No subcommand: print root help, ERR_ARGS (kicad_cli.cpp:617).
        return Output::code(exit_codes::ERR_ARGS).out(root.help());
    }

    // Routing uses the full route path from the root (see `Parser::route_path`),
    // so e.g. `kicad-cli pcb export svg` and `kicad-cli sch export svg` are
    // distinguishable (their *usage* text is still the shared `export svg`).
    use handlers::{pcb_export_plot, sch_export_plot};
    match path {
        "kicad-cli version" => handlers::version::run(args, false),
        "kicad-cli sym upgrade" => handlers::sym_upgrade::run(args),
        "kicad-cli fp upgrade" => handlers::fp_upgrade::run(args),
        "kicad-cli sym export svg" => handlers::sym_export_svg::run(args),
        "kicad-cli fp export svg" => handlers::fp_export_svg::run(args),
        "kicad-cli jobset run" => jobs::run_command::run(args),

        // Gerber viewer commands (gerbview kiface).
        "kicad-cli gerber info" => handlers::gerber_cmds::run_info(args),
        "kicad-cli gerber diff" => handlers::gerber_cmds::run_diff(args),
        "kicad-cli gerber convert png" => handlers::gerber_cmds::run_convert_png(args),

        // Checks / exports wired to the engine crates.
        "kicad-cli pcb drc" => handlers::pcb_drc::run(args),
        "kicad-cli sch erc" => handlers::sch_erc::run(args),
        "kicad-cli sch export netlist" => handlers::sch_export_netlist::run(args),
        "kicad-cli sch export bom" => handlers::sch_export_bom::run(args),
        "kicad-cli sch export python-bom" => handlers::sch_export_pythonbom::run(args),

        // PCB fab / plot exports.
        "kicad-cli pcb export gerbers" => handlers::pcb_export_gerber::run_gerbers(args),
        "kicad-cli pcb export gerber" => handlers::pcb_export_gerber::run_gerber(args),
        "kicad-cli pcb export drill" => handlers::pcb_export_drill::run(args),
        "kicad-cli pcb export pos" => handlers::pcb_export_pos::run(args),
        "kicad-cli pcb export svg" => pcb_export_plot::run(args, pcb_export_plot::Kind::Svg),
        "kicad-cli pcb export pdf" => pcb_export_plot::run(args, pcb_export_plot::Kind::Pdf),
        "kicad-cli pcb export dxf" => pcb_export_plot::run(args, pcb_export_plot::Kind::Dxf),
        "kicad-cli pcb export ps" => pcb_export_plot::run(args, pcb_export_plot::Kind::Ps),
        "kicad-cli pcb export png" => pcb_export_plot::run(args, pcb_export_plot::Kind::Png),
        "kicad-cli pcb import" => handlers::pcb_import::run(args),

        // Schematic plot exports.
        "kicad-cli sch export pdf" => sch_export_plot::run(args, sch_export_plot::Kind::Pdf),
        "kicad-cli sch export svg" => sch_export_plot::run(args, sch_export_plot::Kind::Svg),
        "kicad-cli sch export ps" => sch_export_plot::run(args, sch_export_plot::Kind::Ps),
        "kicad-cli sch export dxf" => sch_export_plot::run(args, sch_export_plot::Kind::Dxf),
        "kicad-cli sch export png" => sch_export_plot::run(args, sch_export_plot::Kind::Png),

        // Container commands invoked without a subcommand: COMMAND::doPerform
        // prints help and returns OK (e.g. `kicad-cli sym`).
        "kicad-cli sym"
        | "kicad-cli fp"
        | "kicad-cli pcb"
        | "kicad-cli sch"
        | "kicad-cli jobset"
        | "kicad-cli sym export"
        | "kicad-cli fp export"
        | "kicad-cli pcb export"
        | "kicad-cli sch export" => container_help(root, path),

        // Everything else is reserved for wave-B sibling crates.
        _ => todo_subcommand(args),
    }
}

/// Print the help for a container command reached with no subcommand.
fn container_help(root: &argparse::Parser, path: &str) -> Output {
    if let Some(p) = find_parser(root, path) {
        Output::code(exit_codes::OK).out(p.help())
    } else {
        Output::code(exit_codes::OK)
    }
}

/// Walk the tree to the parser whose `path` matches.
fn find_parser<'a>(root: &'a argparse::Parser, path: &str) -> Option<&'a argparse::Parser> {
    if root.route_path == path {
        return Some(root);
    }
    for child in root.children.values() {
        if let Some(p) = find_parser(child, path) {
            return Some(p);
        }
    }
    None
}
