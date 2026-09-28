//! `ERC_TESTER::TestFootprintLinkIssues` (`eeschema/erc/erc.cpp:1986`) —
//! `ERCE_FOOTPRINT_LINK_ISSUES` (`footprint_link_issues`, default
//! **warning**, `eeschema/erc/erc_settings.cpp:114`).
//!
//! Every symbol's `Footprint` field is resolved against the footprint library
//! tables the way `cvpcb`'s `testFootprintLink` (`cvpcb/cvpcb.cpp:40`) does,
//! and three messages can result (`erc.cpp:2030-2058`):
//!
//! * nickname absent from the `fp-lib-table` (or a row whose `type` no plugin
//!   claims) → "The current configuration does not include the footprint
//!   library '%s'";
//! * nickname present but the row is `(disabled)` → "The footprint library
//!   '%s' is not enabled in the current configuration";
//! * row present and enabled but the footprint is not in it → "Footprint '%s'
//!   not found in library '%s'".
//!
//! NOTE(kicad parity): the three-way split is exactly `testFootprintLink`'s,
//! and the reason a missing *directory* lands in the third bucket rather than
//! the first is worth writing down, because it is not obvious:
//!
//! * `HasLibrary( nick, false )` (`common/libraries/library_manager.cpp:1237`)
//!   is true as soon as `fetchIfLoaded` finds the row, and the row gets there
//!   through `loadFromScope` (`:1611`), which only needs
//!   `LIBRARY_MANAGER::GetRow` to find it and `createPlugin` to succeed.
//!   `FOOTPRINT_LIBRARY_ADAPTER::createPlugin`
//!   (`pcbnew/footprint_library_adapter.cpp:486`) only maps the row's `type`
//!   string through `PCB_IO_MGR::EnumFromStr` — **it never touches the
//!   filesystem** for an ordinary row. So a row pointing at a `.pretty`
//!   directory that does not exist still counts as "the configuration includes
//!   this library".
//! * `Rows()` (`:766-800`) keeps `(disabled)` *library* rows (only disabled
//!   nested-*table* rows are skipped), and rows parsed from a table are
//!   `SetOk()` (`common/libraries/library_table.cpp:229`), so neither being
//!   disabled nor pointing nowhere removes a row. That is what makes the
//!   "not enabled" message reachable at all: `HasLibrary( nick, false )` is
//!   true and `HasLibrary( nick, true )` is false.
//! * Footprint existence is a pure filesystem question:
//!   `PCB_IO_KICAD_SEXPR::FootprintExists`
//!   (`pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp:3472`) is
//!   `wxFileName( libraryPath, footprintName, "kicad_mod" ).Exists()` — no
//!   cache, no parse.
//!
//! Deliberate under-reports, all of which fail *quiet* rather than crying
//! wolf:
//!
//! * only `type "KiCad"` rows get the footprint-existence check. For any
//!   other recognised plugin (Altium, Eagle, CADSTAR, …) `PCB_IO` falls back
//!   to `FootprintLoad() != nullptr` (`pcbnew/pcb_io/pcb_io.cpp:136`), which
//!   needs those importers; the library is treated as present and the
//!   footprint is not checked.
//! * a `Footprint` field containing a text variable (`${…}` / `$(…)`) is
//!   skipped: the C++ resolves it with `GetShownText` first, and schematic
//!   text-variable resolution is not ported. `ERCE_UNRESOLVED_VARIABLE`
//!   covers the genuinely unresolvable ones.
//! * per-variant field overrides (`SCH_SYMBOL_INSTANCE::m_Variants`) are not
//!   consulted; the base field text is used.
//!
//! The `'%s' is not a valid footprint identifier` branch (`erc.cpp:2018`) is
//! **unreachable upstream** and so is not ported: it fires on
//! `fpID.Parse( footprint, true ) >= 0`, and with `aFix = true`
//! `LIB_ID::Parse` (`common/lib_id.cpp:52`) can only return `>= 0` from
//! `checkLibNickname`, which searches for `':'` in the substring *before* the
//! first `':'` and therefore always returns -1. See the module test.
//!
//! Table discovery mirrors [`crate::lib_symbol_issues`]: the global
//! `$KICAD_CONFIG_HOME/<major.minor>/fp-lib-table` first, then the
//! project-local `fp-lib-table` next to the root schematic, which overrides it
//! by nickname. URIs go through
//! [`crate::lib_symbol_issues::expand_uri_vars_in_project`] so that
//! `${KIPRJMOD}/…` — what KiCad writes into every project-local table, and
//! what every project-local `fp-lib-table` in the pinned QA corpus uses —
//! resolves against the schematic's directory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use kicad_sch::sch_screen::SchItem;
use kicad_sch::template_fieldnames::FieldT;
use kicad_sch_conn::connection_graph::ConnectionGraph;

use crate::erc::Violation;
use crate::erc_settings::{ErcSettings, Severity};
use crate::lib_symbol_issues::{
    expand_uri_vars_in_project, global_table_path, parse_lib_table, LibTableRow,
};
use crate::ErceT;

/// `FILEEXT::KiCadFootprintFileExtension`.
const KICAD_FOOTPRINT_EXT: &str = "kicad_mod";

/// The `type` string `PCB_IO_MGR` maps to `KICAD_SEXP` (compared with
/// `CmpNoCase`, `pcbnew/pcb_io/pcb_io_mgr.cpp:110`).
const KICAD_PLUGIN_NAME: &str = "kicad";

/// What the footprint-library table says about one nickname — the three states
/// `testFootprintLink` distinguishes.
enum LibState {
    /// No row, or a row whose `type` is empty (`PCB_FILE_UNKNOWN`).
    NoLibrary,
    /// Row present, `(disabled)`.
    NotEnabled,
    /// Row present and enabled. `dir` is the expanded URI; `None` means the
    /// row is not a `type "KiCad"` row, so footprint existence is not checked.
    Enabled { dir: Option<PathBuf> },
}

fn classify(row: Option<&LibTableRow>, project_dir: Option<&Path>) -> LibState {
    let Some(row) = row else {
        return LibState::NoLibrary;
    };

    // createPlugin: an empty / unrecognised type is PCB_FILE_UNKNOWN, which
    // makes the load fail and HasLibrary( nick, false ) false.
    if row.lib_type.is_empty() {
        return LibState::NoLibrary;
    }

    if row.disabled {
        return LibState::NotEnabled;
    }

    let dir = row
        .lib_type
        .eq_ignore_ascii_case(KICAD_PLUGIN_NAME)
        .then(|| PathBuf::from(expand_uri_vars_in_project(&row.uri, project_dir)));

    LibState::Enabled { dir }
}

/// Split a footprint field on the first `':'`, the way `LIB_ID::Parse` does.
/// With no `':'` the nickname is empty and the whole string is the item name —
/// which in the C++ then fails `HasLibrary( "" )` and reports the missing
/// library with an empty name. That is matched here.
fn split_fp_id(footprint: &str) -> (&str, &str) {
    match footprint.find(':') {
        Some(i) => (&footprint[..i], &footprint[i + 1..]),
        None => ("", footprint),
    }
}

/// Run the footprint-link check over every sheet.
///
/// `settings_version` is the `major.minor` settings dir (e.g. `"9.0"`), used
/// to find the global `fp-lib-table` under `$KICAD_CONFIG_HOME`.
///
/// NOTE(kicad parity): the C++ only runs this when the `cvpcb` kiface is
/// available (`erc.cpp:2413`, `… && aCvPcb`); the caller decides, the same way
/// [`crate::lib_symbol_issues::test_lib_symbol_issues`] is called separately
/// from `run_erc`.
pub fn test_footprint_link_issues(
    graph: &ConnectionGraph,
    settings: &ErcSettings,
    settings_version: &str,
) -> Vec<Violation> {
    if settings.severity(ErceT::FootprintLinkIssues) == Severity::Ignore {
        return Vec::new();
    }

    let sch = graph.schematic();
    let mut rows: HashMap<String, LibTableRow> = HashMap::new();

    // Global table first, then the project table overrides by nickname.
    if let Some(global) = global_table_path(settings_version, "fp-lib-table") {
        if let Ok(text) = std::fs::read_to_string(&global) {
            for row in parse_lib_table(&text) {
                rows.insert(row.nickname.clone(), row);
            }
        }
    }

    let project_dir: Option<PathBuf> = sch
        .screens
        .first()
        .and_then(|root| root.abs_path.parent())
        .map(|d| d.to_path_buf());

    if let Some(dir) = project_dir.as_deref() {
        if let Ok(text) = std::fs::read_to_string(dir.join("fp-lib-table")) {
            for row in parse_lib_table(&text) {
                rows.insert(row.nickname.clone(), row);
            }
        }
    }

    let mut violations = Vec::new();

    // NOTE(kicad parity): `for( SCH_SHEET_PATH& sheet : m_sheetList )` — this
    // test walks sheet *paths*, not screens (unlike `TestLibSymbolIssues`), so
    // a screen instantiated twice is reported twice.
    for (sheet_idx, path) in graph.sheets().paths.iter().enumerate() {
        let screen_idx = path.last_screen().unwrap_or(sch.root_screen);
        let screen = &sch.screens[screen_idx];

        for entry in &screen.symbols {
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };

            let Some(field) = symbol.field(FieldT::Footprint) else {
                continue;
            };
            let footprint = field.text.text.as_str();

            // `if( footprint.IsEmpty() ) continue;`
            if footprint.is_empty() {
                continue;
            }

            // Unported `GetShownText` substitution — see the module note.
            if footprint.contains("${") || footprint.contains("$(") {
                continue;
            }

            let (lib_name, fp_name) = split_fp_id(footprint);

            let mut report = |message: String| {
                violations.push(Violation {
                    code: ErceT::FootprintLinkIssues,
                    sheet: sheet_idx,
                    pos: symbol.pos,
                    item_uuids: vec![symbol.common.uuid],
                    message,
                });
            };

            match classify(rows.get(lib_name), project_dir.as_deref()) {
                LibState::NoLibrary => report(format!(
                    "The current configuration does not include the footprint library '{lib_name}'"
                )),
                LibState::NotEnabled => report(format!(
                    "The footprint library '{lib_name}' is not enabled in the current configuration"
                )),
                LibState::Enabled { dir: None } => {}
                LibState::Enabled { dir: Some(dir) } => {
                    // PCB_IO_KICAD_SEXPR::FootprintExists: wxFileName( path,
                    // name, "kicad_mod" ).Exists(). `name` may itself contain
                    // dots, hence the explicit extension.
                    let file = dir.join(format!("{fp_name}.{KICAD_FOOTPRINT_EXT}"));

                    if !file.exists() {
                        report(format!(
                            "Footprint '{fp_name}' not found in library '{lib_name}'"
                        ));
                    }
                }
            }
        }
    }

    violations
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_footprint_ids_like_lib_id_parse() {
        assert_eq!(split_fp_id("Lib:Fp"), ("Lib", "Fp"));
        // Only the first colon separates; the rest belongs to the item name,
        // exactly as `LIB_ID::Parse` leaves it.
        assert_eq!(split_fp_id("Lib:A:B"), ("Lib", "A:B"));
        // No nickname at all -> empty library name, which the C++ then fails
        // to find.
        assert_eq!(split_fp_id("TO92-CBE"), ("", "TO92-CBE"));
    }

    /// `LIB_ID::Parse( id, /* aFix */ true )` can never report a bad id, so
    /// `erc.cpp:2018`'s "not a valid footprint identifier" is unreachable.
    /// Pinning the reasoning: the nickname candidate is the text before the
    /// first `':'`, and `checkLibNickname` looks for `':'` in it.
    #[test]
    fn nickname_never_contains_a_colon() {
        for id in ["a:b:c", ":x", "x:", "no-colon", ":"] {
            assert!(!split_fp_id(id).0.contains(':'), "{id}");
        }
    }
}
