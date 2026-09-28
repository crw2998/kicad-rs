//! `ERC_TESTER::TestLibSymbolIssues` (`eeschema/erc/erc.cpp:1863`) — the
//! library-presence subset:
//!
//! * library nickname missing from the sym-lib-table (or disabled row) →
//!   `ERCE_LIB_SYMBOL_ISSUES` "The current configuration does not include
//!   the symbol library '%s'";
//! * library file unloadable → "The symbol library '%s' was not found at
//!   '%s'";
//! * symbol name missing from the loaded library → "Symbol '%s' not found
//!   in symbol library '%s'".
//!
//! NOTE(kicad parity): the `ERCE_LIB_SYMBOL_MISMATCH` deep comparison of the
//! schematic cache copy against the flattened library copy (`Compare` with
//! `EQUALITY|ERC` flags) is deferred — it needs the full `SCH_ITEM::Compare`
//! surface. Boards whose cached symbols diverge from their libraries will
//! under-report `lib_symbol_mismatch`.
//!
//! The sym-lib-table discovery mirrors `LIBRARY_MANAGER`: the global table at
//! `$KICAD_CONFIG_HOME/<major.minor>/sym-lib-table` (the QA harness always
//! sets `KICAD_CONFIG_HOME`) plus the project-local `sym-lib-table` next to
//! the schematic. `${VAR}` expansion in URIs supports literal environment
//! variables and the `KICAD*_<NAME>` versioned fallback
//! (`ENV_VAR::GetVersionedEnvVarValue`, `env_vars.cpp:86`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use kicad_sch::sch_screen::SchItem;
use kicad_sch_conn::connection_graph::ConnectionGraph;

use crate::erc::Violation;
use crate::ErceT;
use crate::erc_settings::{ErcSettings, Severity};

/// One row of a library table (`sym-lib-table` or `fp-lib-table` — the two
/// share the `(lib (name …)(type …)(uri …))` grammar).
#[derive(Debug, Clone, Default)]
pub struct LibTableRow {
    pub nickname: String,
    pub uri: String,
    /// `LIBRARY_TABLE_ROW::Type()` — the plugin name (`"KiCad"`, `"Legacy"`,
    /// `"Altium Designer"`, …). `PCB_IO_MGR::EnumFromStr` /
    /// `SCH_IO_MGR::EnumFromStr` compare it case-insensitively.
    pub lib_type: String,
    pub disabled: bool,
}

/// Parse the `(sym_lib_table (lib (name X)(type T)(uri U)…)…)` format — and
/// the identical `(fp_lib_table …)` one. A minimal recursive S-expression
/// scan; the table grammar is flat.
pub fn parse_lib_table(text: &str) -> Vec<LibTableRow> {
    let mut rows = Vec::new();
    let mut chars = text.char_indices().peekable();
    let bytes = text;

    // Tokenize: parens + atoms/strings.
    let mut tokens: Vec<String> = Vec::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '(' | ')' => tokens.push(c.to_string()),
            '"' => {
                let mut s = String::new();
                for (_, c2) in chars.by_ref() {
                    if c2 == '"' {
                        break;
                    }
                    s.push(c2);
                }
                tokens.push(format!("\"{s}"));
            }
            c if c.is_whitespace() => {}
            _ => {
                let start = i;
                let mut end = start + c.len_utf8();
                while let Some(&(j, c2)) = chars.peek() {
                    if c2.is_whitespace() || c2 == '(' || c2 == ')' || c2 == '"' {
                        break;
                    }
                    end = j + c2.len_utf8();
                    chars.next();
                }
                tokens.push(bytes[start..end].to_owned());
            }
        }
    }

    let unq = |t: &str| t.strip_prefix('"').unwrap_or(t).to_owned();

    let mut i = 0;
    while i < tokens.len() {
        if tokens[i] == "(" && i + 1 < tokens.len() && tokens[i + 1] == "lib" {
            let mut depth = 1;
            let mut j = i + 2;
            let mut row = LibTableRow::default();

            while j < tokens.len() && depth > 0 {
                match tokens[j].as_str() {
                    "(" => {
                        depth += 1;
                        if j + 1 < tokens.len() {
                            match tokens[j + 1].as_str() {
                                "name" => {
                                    if j + 2 < tokens.len() {
                                        row.nickname = unq(&tokens[j + 2]);
                                    }
                                }
                                "uri" => {
                                    if j + 2 < tokens.len() {
                                        row.uri = unq(&tokens[j + 2]);
                                    }
                                }
                                "type" => {
                                    if j + 2 < tokens.len() {
                                        row.lib_type = unq(&tokens[j + 2]);
                                    }
                                }
                                "disabled" => row.disabled = true,
                                _ => {}
                            }
                        }
                    }
                    ")" => depth -= 1,
                    _ => {}
                }
                j += 1;
            }

            rows.push(row);
            i = j;
        } else {
            i += 1;
        }
    }

    rows
}

/// `PROJECT_VAR_NAME` — the project-directory substitution variable KiCad
/// writes into every project-local library table.
pub const PROJECT_VAR_NAME: &str = "KIPRJMOD";

/// `ExpandEnvVarSubstitutions` subset: `${NAME}` from the environment, with
/// the `KICAD*_SUFFIX` versioned fallback.
///
/// `${KIPRJMOD}` is only resolvable against a loaded project; use
/// [`expand_uri_vars_in_project`] when the project directory is known.
pub fn expand_uri_vars(uri: &str) -> String {
    expand_uri_vars_in_project(uri, None)
}

/// [`expand_uri_vars`] with the project directory that `${KIPRJMOD}` names.
///
/// NOTE(kicad parity): **verified against the C++** at the pinned corpus commit
/// `87de73b20bb971b71dcf7f67d54867249acbeb98` (an earlier note here said the
/// precedence "could not be checked"; it can, and here it is).
///
/// `ExpandEnvVarSubstitutions( str, project )` delegates to `KIwxExpandEnvVars`
/// (`common/common.cpp:708-718`, `:480`), whose per-variable resolution order is
/// `common/common.cpp:579-588`:
///
/// ```text
/// if( aProject && aProject->TextVarResolver( &tmp ) )  { … }
/// else if( wxGetEnv( strVarName, &tmp ) )              { … }
/// ```
///
/// So the loaded `PROJECT` is tried **first** and the environment is the
/// fallback — project-first, as assumed here.
///
/// For `KIPRJMOD` specifically the two do not actually compete:
/// `PROJECT::TextVarResolver` (`common/project.cpp:85-127`) knows only
/// `PROJECTNAME`, `CURRENT_DATE`, `CURRENT_TIME_*`, `VCS(SHORT)HASH` and the
/// project file's own `m_TextVars` — never `PROJECT_VAR_NAME`. `KIPRJMOD` is
/// resolved through the *environment*, which
/// `SETTINGS_MANAGER::LoadProject` exports
/// (`common/settings/settings_manager.cpp:1021`,
/// `wxSetEnv( PROJECT_VAR_NAME, projectPath.GetPath() )`; cleared to `""` at
/// `:1129`). The only way the project side can win is a user-defined text
/// variable literally named `KIPRJMOD`.
///
/// kicad-rs has no `PROJECT` object, so the schematic's own directory — the
/// same directory the project-local `sym-lib-table` is read from — stands in
/// for what `LoadProject` would have exported, and an exported `KIPRJMOD` is
/// used when no directory is supplied. Net effect matches the C++ for every
/// case that arises here.
///
/// Without this, every `${KIPRJMOD}/…` row — 34 of the 39 `sym-lib-table`
/// files in the pinned corpus — fails to load and the schematic reports
/// `lib_symbol_issues` for each of its symbols.
pub fn expand_uri_vars_in_project(uri: &str, project_dir: Option<&Path>) -> String {
    let mut out = String::new();
    let mut rest = uri;

    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];

        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };

        let name = &after[..end];
        let project = project_dir
            .filter(|_| name == PROJECT_VAR_NAME)
            .map(|d| d.to_string_lossy().into_owned());
        let value = project.or_else(|| std::env::var(name).ok()).or_else(|| {
            // Versioned fallback: KICAD<n>_<base> matches any KICAD*_<base>.
            let base = name
                .strip_prefix("KICAD")
                .and_then(|r| r.split_once('_'))
                .map(|(_, suffix)| suffix)?;

            for (k, v) in std::env::vars() {
                if let Some(r) = k.strip_prefix("KICAD") {
                    if let Some((_ver, suffix)) = r.split_once('_') {
                        if suffix == base {
                            return Some(v);
                        }
                    }
                }
            }
            None
        });

        match value {
            Some(v) => out.push_str(&v),
            None => {
                out.push_str("${");
                out.push_str(name);
                out.push('}');
            }
        }

        rest = &after[end + 1..];
    }

    out.push_str(rest);
    out
}

/// The global library-table path: `$KICAD_CONFIG_HOME/<major.minor>/<name>`,
/// where `<name>` is `sym-lib-table` or `fp-lib-table`.
pub(crate) fn global_table_path(settings_version: &str, file_name: &str) -> Option<PathBuf> {
    let home = std::env::var("KICAD_CONFIG_HOME").ok()?;
    Some(PathBuf::from(home).join(settings_version).join(file_name))
}

/// Run the lib-symbol-issues check over every screen.
///
/// `settings_version` is the `major.minor` settings dir (e.g. `"10.99"`).
pub fn test_lib_symbol_issues(
    graph: &ConnectionGraph,
    settings: &ErcSettings,
    settings_version: &str,
) -> Vec<Violation> {
    if settings.severity(ErceT::LibSymbolIssues) == Severity::Ignore {
        return Vec::new();
    }

    let sch = graph.schematic();
    let mut rows: HashMap<String, LibTableRow> = HashMap::new();

    // Global table first, then the project table overrides.
    if let Some(global) = global_table_path(settings_version, "sym-lib-table") {
        if let Ok(text) = std::fs::read_to_string(&global) {
            for row in parse_lib_table(&text) {
                rows.insert(row.nickname.clone(), row);
            }
        }
    }

    // The project directory: `${KIPRJMOD}` and the project-local table both
    // resolve against the root schematic's directory.
    let project_dir: Option<PathBuf> = sch
        .screens
        .first()
        .and_then(|root| root.abs_path.parent())
        .map(|d| d.to_path_buf());

    if let Some(dir) = project_dir.as_deref() {
        if let Ok(text) = std::fs::read_to_string(dir.join("sym-lib-table")) {
            for row in parse_lib_table(&text) {
                rows.insert(row.nickname.clone(), row);
            }
        }
    }

    // Loaded libraries cache: nickname → symbol names (None = load failed).
    let mut loaded: HashMap<String, Option<Vec<String>>> = HashMap::new();

    let mut violations = Vec::new();

    // m_screens iteration: one visit per screen; report on the first sheet
    // that uses the screen (the marker is sheet-agnostic).
    let mut screens_seen = std::collections::HashSet::new();

    for (sheet_idx, path) in graph.sheets().paths.iter().enumerate() {
        let screen_idx = path.last_screen().unwrap_or(sch.root_screen);

        if !screens_seen.insert(screen_idx) {
            continue;
        }

        let screen = &sch.screens[screen_idx];

        for entry in &screen.symbols {
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };

            // `GetLibSymbolRef()` null → skip (no cache copy).
            if entry.lib_symbol.is_none() {
                continue;
            }

            let lib_name = symbol.lib_id.library_name.clone();
            let symbol_name = symbol.lib_id.item_name.clone();

            let mut report = |message: String| {
                violations.push(Violation {
                    code: ErceT::LibSymbolIssues,
                    sheet: sheet_idx,
                    pos: symbol.pos,
                    item_uuids: vec![symbol.common.uuid],
                    message,
                });
            };

            let Some(row) = rows.get(&lib_name).filter(|r| !r.disabled) else {
                report(format!(
                    "The current configuration does not include the symbol library '{lib_name}'"
                ));
                continue;
            };

            let names = loaded.entry(lib_name.clone()).or_insert_with(|| {
                let path = expand_uri_vars_in_project(&row.uri, project_dir.as_deref());
                let bytes = std::fs::read(Path::new(&path)).ok()?;
                let lib = kicad_sch::sch_io_kicad_sexpr_lib_cache::load_symbol_lib(
                    &bytes,
                    path.clone(),
                )
                .ok()?;
                Some(lib.file.symbols.iter().map(|s| s.name.clone()).collect())
            });

            let Some(names) = names else {
                let uri = expand_uri_vars_in_project(&row.uri, project_dir.as_deref());
                report(format!(
                    "The symbol library '{lib_name}' was not found at '{uri}'"
                ));
                continue;
            };

            if !names.iter().any(|n| n == &symbol_name) {
                report(format!(
                    "Symbol '{symbol_name}' not found in symbol library '{lib_name}'"
                ));
            }
        }
    }

    violations
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lib_table_rows() {
        let table = r#"(sym_lib_table
  (version 7)
  (lib (name "Device")(type "KiCad")(uri "${KICAD9_SYMBOL_DIR}/Device.kicad_sym")(options "")(descr "Generic"))
  (lib (name "Off")(type "KiCad")(uri "x.kicad_sym")(options "")(descr "")(disabled))
)"#;
        let rows = parse_lib_table(table);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].nickname, "Device");
        assert_eq!(rows[0].uri, "${KICAD9_SYMBOL_DIR}/Device.kicad_sym");
        assert_eq!(rows[0].lib_type, "KiCad");
        assert!(!rows[0].disabled);
        assert!(rows[1].disabled);
    }

    #[test]
    fn expands_versioned_env_vars() {
        std::env::set_var("KICAD_TEST_X_SYMBOL_DIR_UNIQ", "/tmp/libs");
        // Exact match.
        assert_eq!(
            expand_uri_vars("${KICAD_TEST_X_SYMBOL_DIR_UNIQ}/Device.kicad_sym"),
            "/tmp/libs/Device.kicad_sym"
        );
        // Versioned fallback: KICAD9_… resolves through KICAD<any>_….
        std::env::set_var("KICAD17_UNIQSUFFIX_FOR_TEST", "/tmp/v17");
        assert_eq!(
            expand_uri_vars("${KICAD9_UNIQSUFFIX_FOR_TEST}/x"),
            "/tmp/v17/x"
        );
        // Unknown stays literal.
        assert_eq!(expand_uri_vars("${NOPE_NOT_SET_VAR_42}/x"), "${NOPE_NOT_SET_VAR_42}/x");
    }
}
