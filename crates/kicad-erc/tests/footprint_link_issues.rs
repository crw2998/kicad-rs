//! `ERCE_FOOTPRINT_LINK_ISSUES` (`footprint_link_issues`) —
//! `ERC_TESTER::TestFootprintLinkIssues` (`eeschema/erc/erc.cpp:1986`) plus
//! `cvpcb`'s `testFootprintLink` (`cvpcb/cvpcb.cpp:40`).
//!
//! Before `kicad-erc::footprint_link_issues` existed the rule id was in the
//! `ErceT` enum with the right default severity but nothing ever emitted it, so
//! a schematic whose `Footprint` field named a library nickname that no
//! `fp-lib-table` row provides, or a footprint no `.pretty` directory holds,
//! passed ERC with 0 errors / 0 warnings. Both round-6 schematic agents hit
//! this independently.
//!
//! The default severity is **warning** (`eeschema/erc/erc_settings.cpp:114`),
//! not `Ignore`, so no project override is needed to see it — but
//! `severities_pin_the_cpp_default` pins that so a drift to `Ignore` cannot
//! quietly disable the whole check, and `ignore_severity_skips_the_check`
//! covers the opt-out direction.
//!
//! Fixture `tests/data/fplink/`: one sheet, six `Device:R` symbols, a
//! project-local `fp-lib-table` with an enabled `fpdemo` row and a
//! `(disabled)` `offlib` row — both `${KIPRJMOD}/fpdemo.pretty` — and a
//! `fpdemo.pretty/` holding exactly `R_0603.kicad_mod`.

use std::path::PathBuf;

use kicad_erc::footprint_link_issues::test_footprint_link_issues;
use kicad_erc::{ErceT, ErcSettings, Severity};
use kicad_sch_conn::{ConnectionGraph, Schematic};

fn fixture(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(rel)
}

fn qa(rel: &str) -> PathBuf {
    PathBuf::from("/root/workspace/kicad/qa/data/eeschema").join(rel)
}

fn messages_for(path: &std::path::Path, setup: impl Fn(&mut ErcSettings)) -> Vec<String> {
    let sch = Schematic::load(path).expect("fixture loads");
    let graph = ConnectionGraph::calculate(&sch);

    // Point the *global* table lookup at a directory that has none, so only
    // the project-local `fp-lib-table` is in play and the result does not
    // depend on the host's KiCad install.
    std::env::set_var("KICAD_CONFIG_HOME", fixture("fplink/no-such-config"));

    let mut settings = ErcSettings::new();
    setup(&mut settings);

    test_footprint_link_issues(&graph, &settings, "9.0")
        .into_iter()
        .map(|v| v.message)
        .collect()
}

fn messages(rel: &str) -> Vec<String> {
    messages_for(&fixture(rel), |_| {})
}

/// KiCad's own default for this rule, so raising or lowering it is a
/// deliberate act and not an accident.
#[test]
fn severities_pin_the_cpp_default() {
    assert_eq!(
        ErcSettings::new().severity(ErceT::FootprintLinkIssues),
        Severity::Warning,
        "erc_settings.cpp:114 m_ERCSeverities[ERCE_FOOTPRINT_LINK_ISSUES] = RPT_SEVERITY_WARNING"
    );
    // The sibling rule really is ignore-by-default; kept here so the two are
    // not confused with each other.
    assert_eq!(
        ErcSettings::new().severity(ErceT::FootprintFilters),
        Severity::Ignore,
        "erc_settings.cpp:115 ERCE_FOOTPRINT_FILTERS = RPT_SEVERITY_IGNORE"
    );
}

/// The whole point: an unresolvable `Lib:Footprint` is now reported, and each
/// of `testFootprintLink`'s three outcomes gets its own C++ message.
///
/// Fails before the fix with an empty `msgs` (the check did not exist).
#[test]
fn unresolvable_footprints_are_reported() {
    let msgs = messages("fplink/fplink.kicad_sch");

    // R2: nickname that no row provides — the reported typo case.
    assert!(
        msgs.contains(
            &"The current configuration does not include the footprint library 'nfc-mic'"
                .to_owned()
        ),
        "{msgs:?}"
    );
    // R3: nickname resolves, footprint file is not in the .pretty.
    assert!(
        msgs.contains(&"Footprint 'R_0806' not found in library 'fpdemo'".to_owned()),
        "{msgs:?}"
    );
    // R4: bare footprint name with no nickname -> empty library name, exactly
    // as `LIB_ID::Parse` + `HasLibrary( "" )` produce in the C++.
    assert!(
        msgs.contains(
            &"The current configuration does not include the footprint library ''".to_owned()
        ),
        "{msgs:?}"
    );
    // R5: the row exists but is `(disabled)`.
    assert!(
        msgs.contains(
            &"The footprint library 'offlib' is not enabled in the current configuration"
                .to_owned()
        ),
        "{msgs:?}"
    );

    // R1 resolves and R6's field is empty, so nothing else is reported.
    assert_eq!(msgs.len(), 4, "one per broken symbol only: {msgs:?}");
}

/// The control, and the `${KIPRJMOD}` half of the job: `fpdemo`'s URI is
/// `${KIPRJMOD}/fpdemo.pretty`, so R1 can only come out clean if the project
/// variable was expanded against the schematic's directory. With the URI left
/// literal there would be a fifth message, "Footprint 'R_0603' not found in
/// library 'fpdemo'".
#[test]
fn resolving_footprint_stays_clean() {
    let msgs = messages("fplink/fplink.kicad_sch");
    assert!(
        !msgs.iter().any(|m| m.contains("R_0603")),
        "fpdemo:R_0603 resolves through ${{KIPRJMOD}}: {msgs:?}"
    );
}

/// The opt-out direction: an author who sets `footprint_link_issues` to
/// `ignore` in `.kicad_pro` turns the whole test off, as `IsTestEnabled`
/// (`erc.cpp:2413`) does in the C++.
#[test]
fn ignore_severity_skips_the_check() {
    let msgs = messages_for(&fixture("fplink/fplink.kicad_sch"), |s| {
        s.set_severity(ErceT::FootprintLinkIssues, Severity::Ignore);
    });
    assert!(msgs.is_empty(), "{msgs:?}");
}

/// A schematic with no `fp-lib-table` beside it: every non-empty footprint is
/// an unknown library. `global_label_twice.kicad_sch` has two symbols whose
/// `Footprint` fields are empty, so it must stay silent — the check does not
/// invent findings for unassigned footprints.
#[test]
fn empty_footprint_fields_are_not_reported() {
    assert!(
        messages("global_label_twice.kicad_sch").is_empty(),
        "an unassigned Footprint field is skipped (`if( footprint.IsEmpty() ) continue;`)"
    );
}

/// Pinned-corpus coverage. `qa/data/eeschema/legacy_hierarchy` ships an
/// `fp-lib-table` whose single row is nickname `complex_hierarchy`, while the
/// schematic's symbols name `Capacitor_THT:…`, `Package_DIP:…`, …. None of
/// those nicknames is in the table (the global table is pointed away), so every
/// assigned footprint is a finding and none is "not found in library" — the
/// corpus exercises the no-library branch only.
///
/// This is the closest the corpus gets: **no** `.pretty` directory exists
/// anywhere under `qa/data/eeschema`, so there is no corpus case in which a
/// footprint link actually resolves. That is why the positive control above is
/// a local fixture.
#[test]
fn corpus_legacy_hierarchy_reports_every_unknown_nickname() {
    let msgs = messages_for(&qa("legacy_hierarchy/legacy_hierarchy.kicad_sch"), |_| {});

    assert!(!msgs.is_empty(), "corpus fixture assigns footprints");
    assert!(
        msgs.iter()
            .all(|m| m.starts_with("The current configuration does not include")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| m.contains("'Capacitor_THT'") || m.contains("'Package_DIP'")),
        "{msgs:?}"
    );

    // Also pins the per-sheet-*path* iteration (`for( SCH_SHEET_PATH& sheet :
    // m_sheetList )`, `erc.cpp:2002`), which is what makes this test differ
    // from `TestLibSymbolIssues`' per-screen walk: the root sheet assigns 10
    // footprints and `ampli_ht.kicad_sch` assigns 30, and the root
    // instantiates `ampli_ht` twice -> 10 + 2*30.
    assert_eq!(msgs.len(), 70, "10 + 2*30, one per sheet path: {}", msgs.len());
}

/// The `.kicad_pro` round trip: `rule_severities.footprint_link_issues` is the
/// exact settings key `ERC_ITEM::footprintLinkIssues` carries
/// (`eeschema/erc/erc_item.cpp:204`), so an author can escalate the rule to an
/// error — or silence it — from the project file, which is what makes this a
/// gate a generator can rely on. `tests/data/fplink/fplink.kicad_pro` sets it
/// to `error`.
#[test]
fn project_file_can_raise_the_severity() {
    let (settings, _exclusions) =
        kicad_erc::load_settings_for_schematic(&fixture("fplink/fplink.kicad_sch"));

    assert_eq!(
        settings.severity(ErceT::FootprintLinkIssues),
        Severity::Error,
        "rule_severities.footprint_link_issues = error was not picked up"
    );

    // And the check still runs (and still finds the four broken links) at the
    // raised severity.
    let msgs = messages_for(&fixture("fplink/fplink.kicad_sch"), |s| {
        s.set_severity(ErceT::FootprintLinkIssues, Severity::Error);
    });
    assert_eq!(msgs.len(), 4, "{msgs:?}");
}
