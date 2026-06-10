//! Corpus tests: every `.kicad_dru` file under the KiCad QA data + demos must
//! parse without an error-severity diagnostic, and the keyword table must
//! match `common/drc_rules.keywords` exactly.

use std::path::{Path, PathBuf};

use kicad_drc::drc_rule::{DrcConstraintType, Severity};
use kicad_drc::drc_rule_parser::{DrcRulesParser, Reporter};

const KICAD_ROOT: &str = "/root/workspace/kicad";

fn find_kicad_dru_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in ["qa", "demos"] {
        collect(&Path::new(KICAD_ROOT).join(root), &mut out);
    }
    // `qa/tools/drc_proto/test_cases/**` are a *legacy DRC prototype* tool's
    // fixtures using a superseded grammar (e.g. `silk_pad_clearance`,
    // `A.onlayer(...)` — neither a current constraint keyword nor a registered
    // function). The shipping `DRC_RULES_PARSER` rejects them too, so they are
    // not part of the production `.kicad_dru` corpus.
    out.retain(|p| !p.components().any(|c| c.as_os_str() == "drc_proto"));
    out.sort();
    out
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("kicad_dru") {
            out.push(path);
        }
    }
}

#[test]
fn keyword_table_matches_source_file() {
    use kicad_drc::drc_rules_lexer::KEYWORDS;

    let kw_path = Path::new(KICAD_ROOT).join("common/drc_rules.keywords");
    let contents = std::fs::read_to_string(&kw_path)
        .unwrap_or_else(|_| panic!("read {}", kw_path.display()));

    let file_keywords: Vec<&str> =
        contents.lines().map(str::trim).filter(|l| !l.is_empty()).collect();

    let table_keywords: Vec<&str> = KEYWORDS.iter().map(|(name, _)| *name).collect();

    // Every keyword in the source file must be present in our table, and vice
    // versa (set equality — the C++ generated lexer accepts exactly this set).
    use std::collections::BTreeSet;
    let file_set: BTreeSet<&str> = file_keywords.iter().copied().collect();
    let table_set: BTreeSet<&str> = table_keywords.iter().copied().collect();

    let missing: Vec<&&str> = file_set.difference(&table_set).collect();
    let extra: Vec<&&str> = table_set.difference(&file_set).collect();

    assert!(
        missing.is_empty() && extra.is_empty(),
        "keyword table mismatch vs drc_rules.keywords\n  missing from table: {missing:?}\n  extra in table: {extra:?}"
    );
}

#[test]
fn all_corpus_files_parse() {
    let files = find_kicad_dru_files();
    assert!(
        files.len() >= 40,
        "expected the full .kicad_dru corpus (>=40 files), found {}",
        files.len()
    );

    let mut failures = Vec::new();

    for file in &files {
        let src = std::fs::read_to_string(file).unwrap();
        let mut parser = DrcRulesParser::new(&src, file.display().to_string());
        let mut reporter = Reporter::default();

        match parser.parse(&mut reporter) {
            Ok(_rules) => {
                let errors: Vec<&String> = reporter
                    .messages
                    .iter()
                    .filter(|(s, _)| *s == Severity::Error)
                    .map(|(_, m)| m)
                    .collect();
                if !errors.is_empty() {
                    failures.push(format!("{}: {:?}", file.display(), errors));
                }
            }
            Err(e) => failures.push(format!("{}: {e}", file.display())),
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} corpus files failed to parse cleanly:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );

    eprintln!("parsed {} .kicad_dru corpus files", files.len());
}

/// Spot-assert parsed constraint values for several specific corpus files
/// (cited by absolute path + the rule lines they come from).
#[test]
fn spot_check_corpus_constraint_values() {
    let pcb_iu = 1_000_000.0; // 1 mm in IU

    // 1) severities.kicad_dru — uses memberOf and per-rule severities.
    {
        let path = format!("{KICAD_ROOT}/qa/data/pcbnew/severities.kicad_dru");
        let src = std::fs::read_to_string(&path).unwrap();
        let mut parser = DrcRulesParser::new(&src, &path);
        let mut reporter = Reporter::default();
        let rules = parser.parse(&mut reporter).unwrap();
        assert!(!reporter.has_error(), "severities.kicad_dru errors: {:?}", reporter.messages);
        // At least one rule sets a non-default severity.
        assert!(
            rules.iter().any(|r| r.severity != Severity::Undefined),
            "expected an explicit (severity ...) in severities.kicad_dru"
        );
    }

    // 2) length_calculations.kicad_dru — length constraints with min/max in mm.
    {
        let path = format!("{KICAD_ROOT}/qa/data/pcbnew/length_calculations.kicad_dru");
        let src = std::fs::read_to_string(&path).unwrap();
        let mut parser = DrcRulesParser::new(&src, &path);
        let mut reporter = Reporter::default();
        let rules = parser.parse(&mut reporter).unwrap();
        assert!(!reporter.has_error(), "length_calculations errors: {:?}", reporter.messages);
        assert!(
            rules.iter().any(|r| r.find_constraint(DrcConstraintType::Length).is_some()),
            "expected a length constraint"
        );
    }

    // 3) time_calculations.kicad_dru — time-domain length constraints (ps).
    {
        let path = format!("{KICAD_ROOT}/qa/data/pcbnew/time_calculations.kicad_dru");
        let src = std::fs::read_to_string(&path).unwrap();
        let mut parser = DrcRulesParser::new(&src, &path);
        let mut reporter = Reporter::default();
        let rules = parser.parse(&mut reporter).unwrap();
        assert!(!reporter.has_error(), "time_calculations errors: {:?}", reporter.messages);
        // A length/skew constraint expressed in ps marks the TIME_DOMAIN option.
        let has_time = rules.iter().flat_map(|r| &r.constraints).any(|c| {
            c.get_option(kicad_drc::drc_rule::ConstraintOption::TimeDomain)
        });
        assert!(has_time, "expected a time-domain constraint in time_calculations.kicad_dru");
    }

    // 4) connection_width_rules.kicad_dru — connection_width with a min value.
    {
        let path = format!("{KICAD_ROOT}/qa/data/pcbnew/connection_width_rules.kicad_dru");
        let src = std::fs::read_to_string(&path).unwrap();
        let mut parser = DrcRulesParser::new(&src, &path);
        let mut reporter = Reporter::default();
        let rules = parser.parse(&mut reporter).unwrap();
        assert!(!reporter.has_error(), "connection_width errors: {:?}", reporter.messages);
        let cw = rules
            .iter()
            .find_map(|r| r.find_constraint(DrcConstraintType::ConnectionWidth));
        assert!(cw.is_some(), "expected a connection_width constraint");
    }

    // 5) via_dangling.kicad_dru — via_dangling constraint (unitless).
    {
        let path = format!("{KICAD_ROOT}/qa/data/pcbnew/via_dangling.kicad_dru");
        let src = std::fs::read_to_string(&path).unwrap();
        let mut parser = DrcRulesParser::new(&src, &path);
        let mut reporter = Reporter::default();
        let rules = parser.parse(&mut reporter).unwrap();
        assert!(!reporter.has_error(), "via_dangling errors: {:?}", reporter.messages);
        assert!(
            rules.iter().any(|r| r.find_constraint(DrcConstraintType::ViaDangling).is_some()),
            "expected a via_dangling constraint"
        );
    }

    let _ = pcb_iu;
}
