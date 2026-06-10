//! The keyword table must match the C++ `eeschema/schematic.keywords` file
//! (from which CMake generates `schematic_lexer.h`) exactly, in order.

use kicad_sch::schematic_keywords::{SchematicKeyword, ALL_KEYWORDS};
use kicad_sexpr::Keyword;

fn load_keywords(path: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(str::to_owned)
            .collect(),
    )
}

#[test]
fn schematic_keywords_match_cpp_table() {
    let Some(cpp) = load_keywords("/root/workspace/kicad/eeschema/schematic.keywords") else {
        eprintln!("C++ tree not available; skipping");
        return;
    };

    let ours: Vec<&str> = ALL_KEYWORDS.iter().map(|(_, s)| *s).collect();

    assert_eq!(
        ours.len(),
        cpp.len(),
        "keyword count mismatch: ours {} vs eeschema/schematic.keywords {}",
        ours.len(),
        cpp.len()
    );

    for (i, (a, b)) in ours.iter().zip(cpp.iter()).enumerate() {
        assert_eq!(a, b, "keyword {i} differs");
    }

    // Every keyword round-trips through the Keyword trait.
    for (kw, text) in ALL_KEYWORDS {
        assert_eq!(kw.name(), *text);
        assert_eq!(SchematicKeyword::from_token(text), Some(*kw));
    }
}
