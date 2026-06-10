//! The keyword tables must match the C++ `.keywords` files (from which CMake
//! generates `pcb_lexer.h` / `pcb_plot_params_lexer.h`) exactly, in order.

use kicad_pcb::pcb_keywords::ALL_KEYWORDS;
use kicad_pcb::pcb_plot_params_parser::PLOT_PARAMS_KEYWORDS;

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
fn pcb_keywords_match_cpp_table() {
    let Some(cpp) = load_keywords("/root/workspace/kicad/common/pcb.keywords") else {
        eprintln!("C++ tree not available; skipping");
        return;
    };

    let ours: Vec<&str> = ALL_KEYWORDS.iter().map(|(_, s)| *s).collect();

    assert_eq!(
        ours.len(),
        cpp.len(),
        "keyword count mismatch: ours {} vs common/pcb.keywords {}",
        ours.len(),
        cpp.len()
    );

    for (i, (a, b)) in ours.iter().zip(cpp.iter()).enumerate() {
        assert_eq!(a, b, "keyword {i} differs");
    }

    // every keyword round-trips through the Keyword trait
    use kicad_sexpr::Keyword;
    for (kw, text) in ALL_KEYWORDS {
        assert_eq!(kw.name(), *text);
        assert_eq!(
            kicad_pcb::pcb_keywords::PcbKeyword::from_token(text),
            Some(*kw)
        );
    }
}

#[test]
fn plot_params_keywords_match_cpp_table() {
    let Some(cpp) = load_keywords("/root/workspace/kicad/common/pcb_plot_params.keywords") else {
        eprintln!("C++ tree not available; skipping");
        return;
    };

    assert_eq!(
        PLOT_PARAMS_KEYWORDS.len(),
        cpp.len(),
        "plot params keyword count mismatch"
    );

    for (i, (a, b)) in PLOT_PARAMS_KEYWORDS.iter().zip(cpp.iter()).enumerate() {
        assert_eq!(a, b, "plot params keyword {i} differs");
    }
}
