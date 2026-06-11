//! `CLI::VERSION_COMMAND::doPerform` (`kicad/cli/command_version.cpp`).

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::Output;

/// `GetMajorMinorPatchVersion()` analogue. We emit our own version data, but in
/// the same FORMAT as 9.0.2 (`MAJOR.MINOR.PATCH`). The MAJOR.MINOR component is
/// aligned with the master generator stamp our writers emit (`10.99`, the
/// `GetMajorMinorVersion()` of the pinned tree, see
/// kicad-sch `GENERATOR_VERSION`).
pub const MAJOR_MINOR_PATCH: &str = "10.99.0";

/// `GetCommitHash()` — a 40-char hex string. Development builds report all
/// zeros (matching the installed 9.0.2 oracle).
pub const COMMIT_HASH: &str = "0000000000000000000000000000000000000000";

/// `GetVersionInfoData( "kicad-cli" )` — the multi-line "about" block. We emit
/// a minimal version of the same shape.
fn version_info_data() -> String {
    format!(
        "Application: kicad-cli\nVersion: {MAJOR_MINOR_PATCH}\n"
    )
}

/// `doPerform`. `redirected` is true when reached via the top-level
/// `--version`/`-v` flag (command_version.cpp:44): in that case the format arg
/// was never parsed and we always print plain.
pub fn run(args: &ParsedArgs, redirected: bool) -> Output {
    if redirected {
        return Output::code(exit_codes::OK).out(format!("{MAJOR_MINOR_PATCH}\n"));
    }

    let format = args.get_or_default("--format", "plain");
    match format {
        "plain" => Output::code(exit_codes::OK).out(format!("{MAJOR_MINOR_PATCH}\n")),
        "commit" => Output::code(exit_codes::OK).out(format!("{COMMIT_HASH}\n")),
        "about" => Output::code(exit_codes::OK).out(format!("{}\n", version_info_data())),
        // command_version.cpp:71 — "Invalid format\n" to stderr, ERR_ARGS.
        _ => Output::code(exit_codes::ERR_ARGS).err("Invalid format\n"),
    }
}
