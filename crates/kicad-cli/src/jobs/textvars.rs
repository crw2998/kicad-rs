//! `${...}` / env-var path token expansion, the subset used by the jobset
//! output handlers (`common/common.cpp` `ExpandTextVars` /
//! `ExpandEnvVarSubstitutions`).
//!
//! ## Scope / known limitations
//!
//! The full `ExpandTextVars` (common.cpp:74) supports `@{...}` math
//! expressions, `\${...}` escape markers, and recursive expansion. The jobset
//! output paths only ever use simple `${TOKEN}` substitution (e.g.
//! `output/${PROJECTNAME}-gerber.zip`), so this port implements single-pass
//! `${TOKEN}` replacement with a resolver callback. Escapes (`\${`) and
//! `@{...}` math are documented gaps (see COVERAGE.md) — no jobset fixture uses
//! them.

use crate::jobs::runner::ProjectContext;

/// `OUTPUT_TMP_PATH_VAR_NAME` — the env var the runner exposes to
/// `special_execute` jobs (jobs_runner.cpp:228). The C++ name is `KICAD_TMP`.
pub const OUTPUT_TMP_PATH_VAR_NAME: &str = "KICAD_OUTPUT_TMP_DIR";

/// `ExpandTextVars(aSource, project)`: replace every `${TOKEN}` whose `TOKEN`
/// resolves via the project. Unresolved tokens are left verbatim (matching the
/// C++ behaviour: an unknown token is emitted unchanged as `${TOKEN}`... see
/// note below).
///
/// NOTE(kicad parity): when a resolver fails, C++ `ExpandTextVars` keeps the
/// original `${token}` text. We do the same.
pub fn expand_text_vars(source: &str, project: &ProjectContext) -> String {
    expand_with(source, &|token| project.resolve_token(token))
}

/// `ExpandEnvVarSubstitutions(aString, project)`: in headless contexts this
/// expands `${ENV}` from the process environment (and project vars). We resolve
/// from the process env only here; the runner applies `expand_text_vars` first
/// for project tokens.
pub fn expand_env_vars(source: &str) -> String {
    expand_with(source, &|token| std::env::var(token).ok())
}

/// Single-pass `${TOKEN}` replacement with a resolver. Unresolved tokens are
/// left as-is including their delimiters.
fn expand_with(source: &str, resolver: &dyn Fn(&str) -> Option<String>) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            // Find matching closing brace (no nesting in jobset paths).
            if let Some(close) = source[i + 2..].find('}') {
                let token = &source[i + 2..i + 2 + close];
                match resolver(token) {
                    Some(val) => out.push_str(&val),
                    None => {
                        // keep verbatim
                        out.push_str(&source[i..i + 2 + close + 1]);
                    }
                }
                i = i + 2 + close + 1;
                continue;
            }
        }
        // Copy this UTF-8 char.
        let ch_len = utf8_len(bytes[i]);
        out.push_str(&source[i..i + ch_len]);
        i += ch_len;
    }

    out
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else if b >> 3 == 0b11110 {
        4
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    fn ctx() -> ProjectContext {
        let mut text_vars = HashMap::new();
        text_vars.insert("REVISION".to_string(), "A".to_string());
        ProjectContext {
            project_name: "issue24474".to_string(),
            project_path: PathBuf::from("/tmp/proj"),
            text_vars,
        }
    }

    #[test]
    fn projectname_token() {
        let p = ctx();
        assert_eq!(
            expand_text_vars("output/${PROJECTNAME}-gerber.zip", &p),
            "output/issue24474-gerber.zip"
        );
    }

    #[test]
    fn project_text_var() {
        let p = ctx();
        assert_eq!(expand_text_vars("rev_${REVISION}.txt", &p), "rev_A.txt");
    }

    #[test]
    fn unknown_token_left_verbatim() {
        let p = ctx();
        assert_eq!(expand_text_vars("${UNKNOWN}/x", &p), "${UNKNOWN}/x");
    }

    #[test]
    fn no_tokens() {
        let p = ctx();
        assert_eq!(expand_text_vars("output/", &p), "output/");
    }
}
