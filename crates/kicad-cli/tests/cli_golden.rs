//! Golden-text and behavioural parity tests for `kicad-cli-rs`.
//!
//! The expected strings are the byte-exact output of the C++ `kicad-cli`
//! (master semantics). Where master's argparse text differs from the installed
//! 9.0.2 oracle, the master text is used (see COVERAGE.md "9.0.2 deltas").
//!
//! Ported behaviour mirrors `kicad/qa/tests/cli/test_common.py` and
//! `test_sym.py` (cited inline).

use kicad_cli_rs::run;

fn s(args: &[&str]) -> (String, String, i32) {
    let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let out = run(&v);
    (out.stdout, out.stderr, out.code)
}

// --- root help / usage -----------------------------------------------------

const ROOT_HELP: &str = "Usage: kicad-cli [--version] [--help] {fp,gerber,jobset,pcb,sch,sym,version}\n\
\n\
Optional arguments:\n\
\u{20}\u{20}-v, --version  prints version information and exits \n\
\u{20}\u{20}-h, --help     Shows help message and exits \n\
\n\
Subcommands:\n\
\u{20}\u{20}fp            Footprint and Footprint Libraries\n\
\u{20}\u{20}gerber        View and compare existing Gerber/Excellon files. To export Gerbers from a PCB, use 'pcb export gerbers'\n\
\u{20}\u{20}jobset        Jobset\n\
\u{20}\u{20}pcb           PCB\n\
\u{20}\u{20}sch           Schematics\n\
\u{20}\u{20}sym           Symbol and Symbol Libraries\n\
\u{20}\u{20}version       Reports the version info in various formats\n";

#[test]
fn root_help_byte_exact() {
    let (out, err, code) = s(&["--help"]);
    assert_eq!(out, ROOT_HELP);
    assert_eq!(err, "");
    assert_eq!(code, 0);
}

#[test]
fn no_args_prints_help_exit_1() {
    // kicad_cli.cpp:617 — no subcommand → root help, ERR_ARGS.
    let (out, _err, code) = s(&[]);
    assert_eq!(out, ROOT_HELP);
    assert_eq!(code, 1);
}

#[test]
fn help_literal_is_unknown_subcommand() {
    // test_common.py::test_help — `kicad-cli help` exits 1, stdout non-empty,
    // stderr empty. The C++ prints the "did you mean" line to stdout.
    let (out, err, code) = s(&["help"]);
    assert_eq!(code, 1);
    assert!(out.starts_with("Failed to parse 'help', did you mean 'fp'\n"));
    assert!(!out.is_empty());
    assert_eq!(err, "");
}

// --- version (test_common.py::test_version*) -------------------------------

#[test]
fn version_plain() {
    let (out, err, code) = s(&["version"]);
    assert_eq!(code, 0);
    assert_eq!(err, "");
    // matches \d+.\d+.\d+
    let line = out.trim_end();
    let parts: Vec<&str> = line.split('.').collect();
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())));
}

#[test]
fn version_format_plain_eq_version() {
    assert_eq!(s(&["version", "--format=plain"]), s(&["version"]));
}

#[test]
fn version_format_commit_is_40_hex() {
    let (out, err, code) = s(&["version", "--format=commit"]);
    assert_eq!(code, 0);
    assert_eq!(err, "");
    let h = out.trim_end();
    assert_eq!(h.len(), 40);
    assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn version_redirect_flag() {
    // `kicad-cli --version` / `-v` print plain version, exit 0.
    assert_eq!(s(&["--version"]), s(&["version"]));
    assert_eq!(s(&["-v"]), s(&["version"]));
}

#[test]
fn version_invalid_format() {
    // command_version.cpp:71 — "Invalid format\n" to stderr, ERR_ARGS.
    let (out, err, code) = s(&["version", "--format", "bogus"]);
    assert_eq!(out, "");
    assert_eq!(err, "Invalid format\n");
    assert_eq!(code, 1);
}

#[test]
fn version_help_byte_exact() {
    let (out, _err, code) = s(&["version", "--help"]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "Usage: kicad-cli version [--help] [--format VAR]\n\
\n\
Reports the version info in various formats\n\
\n\
Optional arguments:\n\
\u{20}\u{20}-h, --help  Shows help message and exits \n\
\u{20}\u{20}--format    version info format (plain, commit, about) [nargs=0..1] [default: \"plain\"]\n"
    );
}

#[test]
fn version_unknown_argument() {
    let (out, _err, code) = s(&["version", "--bogus"]);
    assert_eq!(code, 1);
    assert!(out.starts_with("Unknown argument: --bogus\n"));
}

#[test]
fn version_extra_positional_suggests_optional() {
    let (out, _err, code) = s(&["version", "foo"]);
    assert_eq!(code, 1);
    assert!(out.starts_with("Zero positional arguments expected, did you mean --format VAR\n"));
}

// --- sym / unknown subcommand ----------------------------------------------

#[test]
fn sym_no_subcommand_prints_help_exit_0() {
    // Container command with no subcommand: COMMAND::doPerform → help, OK.
    let (out, _err, code) = s(&["sym"]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "Usage: kicad-cli sym [--help] {export,upgrade}\n\
\n\
Symbol and Symbol Libraries\n\
\n\
Optional arguments:\n\
\u{20}\u{20}-h, --help  Shows help message and exits \n\
\n\
Subcommands:\n\
\u{20}\u{20}export     Export utilities (svg)\n\
\u{20}\u{20}upgrade    Upgrades the symbol library to the current kicad version format\n"
    );
}

#[test]
fn sym_unknown_subcommand_did_you_mean() {
    let (out, _err, code) = s(&["sym", "frobnicate"]);
    assert_eq!(code, 1);
    assert!(out.starts_with("Failed to parse 'frobnicate', did you mean 'upgrade'\n"));
}

#[test]
fn sym_upgrade_missing_input() {
    // argparse: `input: 1 argument(s) expected. 0 provided.` to stdout, ERR_ARGS.
    let (out, _err, code) = s(&["sym", "upgrade"]);
    assert_eq!(code, 1);
    assert!(out.starts_with("input: 1 argument(s) expected. 0 provided.\n"));
}

#[test]
fn sym_upgrade_help_byte_exact() {
    // master uses FILE_OR_DIRECTORY (9.0.2 used FILE); see COVERAGE.md.
    let (out, _err, code) = s(&["sym", "upgrade", "--help"]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "Usage: sym upgrade [--help] [--output OUTPUT_FILE_OR_DIR] [--force] INPUT_FILE_OR_DIR\n\
\n\
Upgrades the symbol library to the current kicad version format\n\
\n\
Positional arguments:\n\
\u{20}\u{20}INPUT_FILE_OR_DIR  Input file or directory \n\
\n\
Optional arguments:\n\
\u{20}\u{20}-h, --help         Shows help message and exits \n\
\u{20}\u{20}-o, --output       Output file or directory [nargs=0..1] [default: \"\"]\n\
\u{20}\u{20}--force            Forces the symbol library to be resaved regardless of versioning \n"
    );
}
