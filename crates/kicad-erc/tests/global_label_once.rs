//! Behaviour pins for the "a global label appears exactly once" neighbourhood.
//!
//! These tests are **deliberate behaviour pins**, not regression tests for a
//! bug fix: they passed before and after the change that added them. They
//! exist because the question "does kicad-rs warn about a global label that
//! now has a single user?" was raised against the port, and the answer (see
//! `COVERAGE.md`, "Global label used exactly once") is subtle enough to be
//! worth pinning:
//!
//! * `ERCE_SINGLE_GLOBAL_LABEL` (`single_global_label`) is implemented
//!   (`ercCheckSingleGlobalLabel`) but its **default severity is
//!   `RPT_SEVERITY_IGNORE`** (`erc_settings.cpp:98`), so the check does not
//!   run unless the project enables it. That is KiCad's default, not a port
//!   deviation.
//! * The check that *does* fire by default on the "typo created an orphan
//!   net" case is `ERCE_LABEL_SINGLE_PIN` (`isolated_pin_label`, default
//!   warning) from `ercCheckLabels`.
//!
//! Fixtures (`tests/data/`): two `Device:R` resistors joined at their bottom
//! pins; each top pin carries a wire stub to a global label. In
//! `global_label_once` the two labels are `NET_A` / `NET_B` (the typo: each
//! global label has exactly one user and exactly one pin); in
//! `global_label_twice` both are `NET_A` (the control: one two-pin net).

use std::path::PathBuf;

use kicad_erc::{run_erc, ErceT, ErcSettings, Severity};
use kicad_sch_conn::{ConnectionGraph, Schematic};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// Run ERC on a fixture and count one code. `setup` may change severities.
fn count(name: &str, code: ErceT, setup: impl Fn(&mut ErcSettings)) -> usize {
    let sch = Schematic::load(&fixture(name)).expect("fixture loads");
    let graph = ConnectionGraph::calculate(&sch);

    let mut settings = ErcSettings::new();
    // The fixtures reference `Device:R` with no symbol library table on the
    // test path; the library-presence check is a CLI-side concern.
    settings.set_severity(ErceT::LibSymbolIssues, Severity::Ignore);
    settings.set_severity(ErceT::LibSymbolMismatch, Severity::Ignore);
    setup(&mut settings);

    run_erc(&graph, &settings, false)
        .iter()
        .filter(|v| v.code == code)
        .filter(|v| {
            matches!(
                settings.severity(v.code),
                Severity::Error | Severity::Warning
            )
        })
        .count()
}

/// Default severities: `single_global_label` is ignored (so the check never
/// runs), but the orphan net is still caught, as `isolated_pin_label`.
#[test]
fn single_use_global_label_reports_isolated_pin_label_by_default() {
    assert_eq!(
        ErcSettings::new().severity(ErceT::SingleGlobalLabel),
        Severity::Ignore,
        "erc_settings.cpp:98 default for ERCE_SINGLE_GLOBAL_LABEL"
    );
    assert_eq!(
        ErcSettings::new().severity(ErceT::LabelSinglePin),
        Severity::Warning,
        "erc_settings.cpp:98 default for ERCE_LABEL_SINGLE_PIN"
    );

    assert_eq!(
        count("global_label_once.kicad_sch", ErceT::SingleGlobalLabel, |_| {}),
        0,
        "single_global_label is ignore-by-default, so nothing is emitted"
    );
    assert_eq!(
        count("global_label_once.kicad_sch", ErceT::LabelSinglePin, |_| {}),
        2,
        "each mistyped global label is a one-pin net -> isolated_pin_label"
    );
}

/// Control: the same two labels spelled the same way form one two-pin net and
/// produce neither code.
#[test]
fn two_use_global_label_is_clean() {
    assert_eq!(
        count("global_label_twice.kicad_sch", ErceT::LabelSinglePin, |_| {}),
        0,
        "a two-pin labelled net is not isolated"
    );
    assert_eq!(
        count("global_label_twice.kicad_sch", ErceT::SingleGlobalLabel, |s| {
            s.set_severity(ErceT::SingleGlobalLabel, Severity::Warning);
        }),
        0,
        "NET_A appears twice, so the single-global-label check stays quiet"
    );
}

/// Enabling the check (as a project's `erc.rule_severities` would) makes
/// `ercCheckSingleGlobalLabel` fire once per singly-used global label.
#[test]
fn single_use_global_label_reported_when_check_enabled() {
    assert_eq!(
        count("global_label_once.kicad_sch", ErceT::SingleGlobalLabel, |s| {
            s.set_severity(ErceT::SingleGlobalLabel, Severity::Warning);
        }),
        2,
        "NET_A and NET_B each appear exactly once"
    );
}
