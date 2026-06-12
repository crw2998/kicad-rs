//! Command handlers (the `doPerform` bodies of the C++ `CLI::*_COMMAND`s).

pub mod fp_export_svg;
pub mod fp_upgrade;
pub mod gerber_cmds;
pub mod pcb_drc;
pub mod pcb_export;
pub mod pcb_export_drill;
pub mod pcb_export_gerber;
pub mod pcb_export_pos;
pub mod pcb_export_plot;
pub mod pcb_import;
pub mod sch_export_plot;
pub mod sch_erc;
pub mod sch_export_bom;
pub mod sch_export_netlist;
pub mod sch_export_pythonbom;
pub mod sym_export_svg;
pub mod sym_upgrade;
pub mod util;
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

    /// Override the exit code, preserving accumulated stdout/stderr.
    pub fn code_set(mut self, code: i32) -> Self {
        self.code = code;
        self
    }
}

/// A `todo_subcommand` stub: prints nothing and returns ERR_UNKNOWN, marking a
/// command reserved for a wave-B sibling crate.
pub fn todo_subcommand(_args: &ParsedArgs) -> Output {
    Output::code(crate::exit_codes::ERR_UNKNOWN)
        .err("This command is not yet implemented in kicad-cli-rs\n")
}
