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

    // NOTE(kicad parity): nested parser paths use the *parent's name*, not the
    // full path (see `Parser::add_subparser`), so e.g. `sym upgrade` here.
    match path {
        "kicad-cli version" => handlers::version::run(args, false),
        "sym upgrade" => handlers::sym_upgrade::run(args),
        "fp upgrade" => handlers::fp_upgrade::run(args),
        "jobset run" => jobs::run_command::run(args),

        // Checks / exports wired to the engine crates.
        "pcb drc" => handlers::pcb_drc::run(args),
        "sch erc" => handlers::sch_erc::run(args),
        "export netlist" => handlers::sch_export_netlist::run(args),
        "export python-bom" => handlers::sch_export_pythonbom::run(args),

        // Container commands invoked without a subcommand: COMMAND::doPerform
        // prints help and returns OK (e.g. `kicad-cli sym`).
        "kicad-cli sym"
        | "kicad-cli fp"
        | "kicad-cli pcb"
        | "kicad-cli sch"
        | "kicad-cli jobset"
        | "sym export"
        | "fp export"
        | "pcb export"
        | "sch export" => container_help(root, path),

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
    if root.path == path {
        return Some(root);
    }
    for child in root.children.values() {
        if let Some(p) = find_parser(child, path) {
            return Some(p);
        }
    }
    None
}
