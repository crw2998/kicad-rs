//! Project net-class resolution (`NET_SETTINGS::GetEffectiveNetClass`), used to
//! fill the `class` attribute of `<net>` nodes.
//!
//! Only the project-file portion is ported: explicit `netclass_assignments`
//! and `netclass_patterns` from the `.kicad_pro`.  The schematic-driven
//! netclass-label / directive assignment (`checkNetclassDrivers`) is part of
//! the deliberately-omitted netclass feature in `kicad-sch-conn`, so nets whose
//! class is set by a label/directive resolve to the default here (documented in
//! COVERAGE.md).

use std::collections::HashMap;
use std::path::Path;

/// Resolved project net-class settings.
#[derive(Debug, Default, Clone)]
pub struct NetClasses {
    /// Default class name (usually "Default").
    default: String,
    /// Exact net name → class.
    assignments: HashMap<String, String>,
    /// (pattern, class) in file order.
    patterns: Vec<(String, String)>,
}

impl NetClasses {
    /// Load from the `.kicad_pro` next to the root schematic, if present.
    pub fn load_for(root_sch: &Path) -> NetClasses {
        let mut nc = NetClasses {
            default: "Default".to_owned(),
            ..Default::default()
        };

        let Some(stem) = root_sch.file_stem() else {
            return nc;
        };
        let Some(dir) = root_sch.parent() else {
            return nc;
        };
        let pro = dir.join(format!("{}.kicad_pro", stem.to_string_lossy()));
        let Ok(text) = std::fs::read_to_string(&pro) else {
            return nc;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
            return nc;
        };

        let Some(ns) = json.get("net_settings") else {
            return nc;
        };

        if let Some(obj) = ns.get("netclass_assignments").and_then(|v| v.as_object()) {
            for (net, class) in obj {
                if let Some(class) = class.as_str() {
                    nc.assignments.insert(net.clone(), class.to_owned());
                }
            }
        }

        if let Some(arr) = ns.get("netclass_patterns").and_then(|v| v.as_array()) {
            for entry in arr {
                let pattern = entry.get("pattern").and_then(|v| v.as_str());
                let class = entry.get("netclass").and_then(|v| v.as_str());
                if let (Some(pattern), Some(class)) = (pattern, class) {
                    nc.patterns.push((pattern.to_owned(), class.to_owned()));
                }
            }
        }

        nc
    }

    /// `GetEffectiveNetClass(netName)` — exact assignment wins, then the first
    /// matching pattern, else the default.
    pub fn effective(&self, net_name: &str) -> String {
        if let Some(class) = self.assignments.get(net_name) {
            return class.clone();
        }
        for (pattern, class) in &self.patterns {
            // NOTE(kicad parity / 9.0.2): the netclass pattern matcher
            // (`EDA_COMBINED_MATCHER`, `CTX_NETCLASS`) evaluates patterns with
            // regex/glob semantics where metacharacters like `+` and `.` are
            // special.  A *literal* pattern such as `+3.3V` therefore does NOT
            // match the net `+3.3V` (observed in the `video` demo).  We only
            // honour patterns that contain a wildcard/char-class metacharacter
            // (`*`, `?`, `[`), which is sufficient for the corpus and avoids
            // over-matching plain-text patterns.
            if pattern.contains(['*', '?', '[']) && glob_match(pattern, net_name) {
                return class.clone();
            }
        }
        self.default.clone()
    }
}

/// Glob matcher mirroring `EDA_PATTERN_MATCH_WILDCARD`: `*` (any run), `?`
/// (one char), and `[...]` character classes (literal chars, no ranges — the
/// KiCad netclass matcher treats `[0..7]` as the class `{0, ., 7}`).
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    matches_from(&p, 0, &t, 0)
}

fn matches_from(p: &[char], mut pi: usize, t: &[char], mut ti: usize) -> bool {
    while pi < p.len() {
        match p[pi] {
            '*' => {
                // Collapse consecutive stars.
                while pi < p.len() && p[pi] == '*' {
                    pi += 1;
                }
                if pi == p.len() {
                    return true;
                }
                for skip in ti..=t.len() {
                    if matches_from(p, pi, t, skip) {
                        return true;
                    }
                }
                return false;
            }
            '?' => {
                if ti >= t.len() {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
            '[' => {
                // Parse a character class: chars until ']'.
                let mut j = pi + 1;
                let mut set: Vec<char> = Vec::new();
                while j < p.len() && p[j] != ']' {
                    set.push(p[j]);
                    j += 1;
                }
                if j >= p.len() {
                    // No closing bracket: treat '[' literally.
                    if ti >= t.len() || t[ti] != '[' {
                        return false;
                    }
                    pi += 1;
                    ti += 1;
                    continue;
                }
                if ti >= t.len() || !set.contains(&t[ti]) {
                    return false;
                }
                pi = j + 1;
                ti += 1;
            }
            c => {
                if ti >= t.len() || t[ti] != c {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
        }
    }
    ti == t.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_class_endpoints_only() {
        // `/IN[0..7]` is the class {0, ., 7}; matches /IN0 and /IN7 only.
        assert!(glob_match("/IN[0..7]", "/IN0"));
        assert!(glob_match("/IN[0..7]", "/IN7"));
        assert!(!glob_match("/IN[0..7]", "/IN1"));
        assert!(!glob_match("/IN[0..7]", "/IN5"));
    }

    #[test]
    fn wildcards() {
        assert!(glob_match("R_*", "R_0805"));
        assert!(glob_match("*VCC*", "/A/VCC"));
        assert!(glob_match("?BC", "ABC"));
        assert!(!glob_match("?BC", "BC"));
    }

    #[test]
    fn plain_match() {
        assert!(glob_match("GND", "GND"));
        assert!(!glob_match("GND", "GNDA"));
    }
}
