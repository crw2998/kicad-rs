//! Command handlers (the `doPerform` bodies of the C++ `CLI::*_COMMAND`s).

pub mod fp_upgrade;
pub mod sym_upgrade;
pub mod version;

use crate::argparse::ParsedArgs;

/// Result of a handler: the process exit code plus the text to print to
/// stdout / stderr. Keeping the streams explicit lets the golden tests assert
/// on each independently (the upstream pytest suite checks `stderr == ''`).
#[derive(Debug, Default)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

impl Output {
    pub fn code(code: i32) -> Self {
        Output {
            code,
            ..Default::default()
        }
    }

    pub fn out(mut self, s: impl Into<String>) -> Self {
        self.stdout.push_str(&s.into());
        self
    }

    pub fn err(mut self, s: impl Into<String>) -> Self {
        self.stderr.push_str(&s.into());
        self
    }
}

/// A `todo_subcommand` stub: prints nothing and returns ERR_UNKNOWN, marking a
/// command reserved for a wave-B sibling crate.
pub fn todo_subcommand(_args: &ParsedArgs) -> Output {
    Output::code(crate::exit_codes::ERR_UNKNOWN)
        .err("This command is not yet implemented in kicad-cli-rs\n")
}
