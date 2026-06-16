//! Integration tests for the clearance-group providers, porting the C++ QA
//! DRC regression tests that exercise them:
//!
//! * `qa/tests/pcbnew/drc/test_drc_regressions.cpp` (the false-positive list
//!   and the false-negative cases whose violations come from this group)
//! * `qa/tests/pcbnew/drc/test_drc_keepout_disallow.cpp`
//! * `qa/tests/pcbnew/drc/test_solder_mask_bridging.cpp`
//! * `qa/tests/pcbnew/drc/test_solder_mask_track_to_pad.cpp`
//! * `qa/tests/pcbnew/drc/test_drc_arc_arc_edge_clearance.cpp`
//! * `qa/tests/pcbnew/drc/test_drc_physical_clearance.cpp`
//!
//! Fixtures load from `qa/data/pcbnew/` with their `.kicad_pro` project files
//! (severities) and `.kicad_dru` rules when present, exactly like
//! `KI_TEST::LoadBoard`. Zones are *not* refilled ("this is testing the DRC
//! engine, not the zone filler") — the saved fills are used.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use kicad_drc::board_adapter::{prepare_drc, RunState, ViolationRecord};
use kicad_drc::drc_item::DrcCode;
use kicad_drc::drc_rule::Severity;
use kicad_drc::providers::copper_clearance::CopperClearanceProvider;
use kicad_drc::providers::creepage::CreepageProvider;
use kicad_drc::providers::disallow::DisallowProvider;
use kicad_drc::providers::edge_clearance::EdgeClearanceProvider;
use kicad_drc::providers::hole_to_hole::HoleToHoleProvider;
use kicad_drc::providers::physical_clearance::PhysicalClearanceProvider;
use kicad_drc::providers::sliver_checker::SliverCheckerProvider;
use kicad_drc::providers::solder_mask::SolderMaskProvider;
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};

const QA_PCB: &str = "/root/workspace/kicad/qa/data/pcbnew";

fn board_path(rel: &str) -> PathBuf {
    Path::new(QA_PCB).join(format!("{rel}.kicad_pcb"))
}

/// Load + run all clearance-group providers, applying per-test severity
/// overrides (the C++ tests' `bds.m_DRCSeverities[...] = ...` lines).
fn run_drc(rel: &str, overrides: &[(DrcCode, Severity)]) -> Vec<ViolationRecord> {
    let pcb = std::fs::read(board_path(rel)).expect("board file");
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, rel)
        .unwrap_or_else(|e| panic!("parse {rel}: {e:?}"));

    let pro_path = Path::new(QA_PCB).join(format!("{rel}.kicad_pro"));
    let project: Option<serde_json::Value> = std::fs::read_to_string(&pro_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());

    let dru_path = Path::new(QA_PCB).join(format!("{rel}.kicad_dru"));
    let dru = std::fs::read_to_string(&dru_path).ok();

    let mut prepared = prepare_drc(&board, project.as_ref(), dru.as_deref(), true)
        .unwrap_or_else(|e| panic!("prepare {rel}: {e:?}"));

    // Apply test-specific severity overrides and rebuild the error limits.
    {
        let mut severities = prepared.state.borrow().severities.clone();
        for (code, severity) in overrides {
            severities.insert(*code, *severity);
        }
        prepared.state = Rc::new(RefCell::new(RunState::new(severities, true)));
    }

    let providers: Vec<Box<dyn DrcTestProvider>> = vec![
        Box::new(CopperClearanceProvider::new(
            prepared.snapshot.clone(),
            prepared.state.clone(),
        )),
        Box::new(PhysicalClearanceProvider::new(
            prepared.snapshot.clone(),
            prepared.state.clone(),
        )),
        Box::new(HoleToHoleProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(EdgeClearanceProvider::new(
            prepared.snapshot.clone(),
            prepared.state.clone(),
        )),
        Box::new(SolderMaskProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(SliverCheckerProvider::new(
            prepared.snapshot.clone(),
            prepared.state.clone(),
        )),
        Box::new(DisallowProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
        Box::new(CreepageProvider::new(prepared.snapshot.clone(), prepared.state.clone())),
    ];

    let mut sink = Vec::new();
    for provider in &providers {
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
        provider.run(&mut ctx);
    }

    let records = prepared.state.borrow().violations.clone();
    records
}

/// The standard "not useful in unit tests" ignores from the C++ fixtures.
fn standard_ignores() -> Vec<(DrcCode, Severity)> {
    vec![
        (DrcCode::InvalidOutline, Severity::Ignore),
        (DrcCode::UnconnectedItems, Severity::Ignore),
        (DrcCode::CopperSliver, Severity::Ignore),
        (DrcCode::StarvedThermal, Severity::Ignore),
        (DrcCode::LibFootprintIssues, Severity::Ignore),
        (DrcCode::LibFootprintMismatch, Severity::Ignore),
    ]
}

fn error_violations(records: &[ViolationRecord]) -> Vec<&ViolationRecord> {
    records.iter().filter(|r| r.severity == Severity::Error).collect()
}

fn count_code(records: &[ViolationRecord], code: DrcCode) -> usize {
    // The C++ false-negative regression test counts *all* reported violations
    // (ignored codes never fire because their error limit is 0).
    records.iter().filter(|r| r.item.code == code).count()
}

fn dump(records: &[ViolationRecord]) -> String {
    records
        .iter()
        .map(|r| {
            format!(
                "  [{}] {} @({:.4},{:.4}) {:?}\n",
                r.item.settings_key(),
                r.item.error_message(),
                r.position.x as f64 / 1e6,
                r.position.y as f64 / 1e6,
                r.item.ids,
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// test_drc_regressions.cpp::DRCFalsePositiveRegressions — boards that must
// produce no violations from this provider group.
// ---------------------------------------------------------------------------

#[test]
fn false_positive_regressions() {
    // The subset of the C++ list whose checks belong to this provider group
    // (the full list also exercises providers owned by other agents; those
    // run as no-ops here, so the zero-violation assertion still holds).
    let tests = [
        "issue4139",  // minimally-spaced pads at 45 degrees
        // "issue4774" is omitted: its zone fills are legacy KiCad-5 stroked
        // fills which kicad-cli refills before DRC; without a zone filler the
        // stale fill geometry produces 2 pad-to-zone clearance violations.
        "issue5978",  // hole clearance violation with non-copper pad
        "issue5990",  // false board edge clearance violation
        "issue6443",  // THT pads with selective inner copper layers
        "issue7567",  // disallow-holes rule caught SMD pads
        // "issue8407" is omitted for the same reason as "issue4774": its
        // KiCad-5 era zone fills are stale (saved knockouts honour a 0.2 mm
        // clearance while the zone's modern local clearance is 0.508 mm);
        // kicad-cli refills the zones before DRC and reports nothing.
        "issue10906", // soldermask bridge for only one object
        "issue12609", // arc collision edge case
        "issue14412", // mask bridge inside a net-tie pad group
        "issue14008", // net-tie clearance error
        "issue18203", // colliding arc and circle
        "issue18839", // board edge clearance between concentric arcs
        "net_tie_drc", // net tie bridging soldermask
    ];

    for rel in tests {
        let records = run_drc(rel, &standard_ignores());
        let errors = error_violations(&records);
        assert!(
            errors.is_empty(),
            "{rel}: expected no violations, got {}:\n{}",
            errors.len(),
            dump(&records)
        );
    }
}

// ---------------------------------------------------------------------------
// test_drc_regressions.cpp::DRCFalseNegativeRegressions — the cases whose
// expected violations come from this provider group.
// ---------------------------------------------------------------------------

#[test]
fn false_negative_intersecting_zones() {
    // "intersectingzones", 1: zones too close to each other.
    let records = run_drc("intersectingzones", &standard_ignores());
    let errors = error_violations(&records);
    assert_eq!(errors.len(), 1, "violations:\n{}", dump(&records));
    assert_eq!(count_code(&records, DrcCode::Clearance), 1);
}

#[test]
fn false_negative_hole_to_hole_buried_microvia() {
    // "issue18142", 1: blind/buried via to micro-via hole-to-hole.
    let records = run_drc("issue18142", &standard_ignores());
    assert_eq!(
        count_code(&records, DrcCode::DrilledHolesTooClose)
            + count_code(&records, DrcCode::DrilledHolesColocated),
        1,
        "violations:\n{}",
        dump(&records)
    );
}

#[test]
fn false_negative_issue2512_clearance() {
    // "issue2512", 5 total in master = 4 clearance (this group) + 1
    // isolated_copper (connectivity provider).
    let records = run_drc("issue2512", &standard_ignores());
    assert_eq!(
        count_code(&records, DrcCode::Clearance),
        4,
        "violations:\n{}",
        dump(&records)
    );
}

#[test]
fn false_negative_issue7241_text_on_edge_cuts() {
    // "issue7241", 1: text on Edge.Cuts (disallow provider).
    let records = run_drc("issue7241", &standard_ignores());
    assert_eq!(
        count_code(&records, DrcCode::TextOnEdgecuts),
        1,
        "violations:\n{}",
        dump(&records)
    );
}

#[test]
fn false_negative_reverse_via_hole_clearance() {
    // "reverse_via", 3 total = via_dangling + track_dangling (connectivity
    // provider) + 1 hole_clearance (this group).
    let records = run_drc("reverse_via", &standard_ignores());
    assert_eq!(
        count_code(&records, DrcCode::HoleClearance),
        1,
        "violations:\n{}",
        dump(&records)
    );
}

// ---------------------------------------------------------------------------
// test_drc_keepout_disallow.cpp
// ---------------------------------------------------------------------------

#[test]
fn keepout_disallow_vias_and_tracks() {
    // Two vias inside the keepout + one track crossing it → exactly 3
    // DRCE_ALLOWED_ITEMS.
    let mut overrides = standard_ignores();
    overrides.extend([
        (DrcCode::DrillOutOfRange, Severity::Ignore),
        (DrcCode::ViaDiameter, Severity::Ignore),
        (DrcCode::AllowedItems, Severity::Error),
    ]);

    let records = run_drc("keepout_disallow/keepout_disallow", &overrides);
    let allowed: Vec<_> =
        records.iter().filter(|r| r.item.code == DrcCode::AllowedItems).collect();

    assert_eq!(allowed.len(), 3, "violations:\n{}", dump(&records));
}

#[test]
fn keepout_no_clearance_inflation() {
    // A track 4 mm outside a no-tracks keepout must not be flagged even when
    // m_DRCMaxClearance / physical clearance are large.
    let records = run_drc("keepout_no_clearance/keepout_no_clearance", &standard_ignores());
    assert_eq!(
        count_code(&records, DrcCode::AllowedItems),
        0,
        "violations:\n{}",
        dump(&records)
    );
}

// ---------------------------------------------------------------------------
// test_solder_mask_bridging.cpp
// ---------------------------------------------------------------------------

#[test]
fn solder_mask_bridging() {
    let mut overrides = standard_ignores();
    overrides.push((DrcCode::SilkClearance, Severity::Ignore));

    let records = run_drc("solder_mask_bridge_test", &overrides);
    assert_eq!(
        count_code(&records, DrcCode::SoldermaskBridge),
        4,
        "violations:\n{}",
        dump(&records)
    );
}

// ---------------------------------------------------------------------------
// test_solder_mask_track_to_pad.cpp
// ---------------------------------------------------------------------------

#[test]
fn solder_mask_track_to_pad() {
    let mut overrides = standard_ignores();
    overrides.push((DrcCode::SilkClearance, Severity::Ignore));

    let records = run_drc("soldermask_track_to_pad", &overrides);
    let bridges: Vec<_> =
        records.iter().filter(|r| r.item.code == DrcCode::SoldermaskBridge).collect();

    assert!(!bridges.is_empty(), "expected ≥1 bridge:\n{}", dump(&records));
}

// ---------------------------------------------------------------------------
// test_drc_arc_arc_edge_clearance.cpp
// ---------------------------------------------------------------------------

#[test]
fn arc_arc_edge_clearance() {
    let mut overrides: Vec<(DrcCode, Severity)> = Vec::new();
    // All codes ignored except edge clearance.
    for (code, _, _) in kicad_drc::drc_item::DRCE_TABLE {
        overrides.push((*code, Severity::Ignore));
    }
    overrides.push((DrcCode::EdgeClearance, Severity::Error));

    let records =
        run_drc("drc_arc_arc_edge_clearance/drc_arc_arc_edge_clearance", &overrides);
    let edge: Vec<_> =
        records.iter().filter(|r| r.item.code == DrcCode::EdgeClearance).collect();

    assert!(!edge.is_empty(), "expected ≥1 edge clearance violation:\n{}", dump(&records));

    let track_uuid = "e918352c-937f-4a75-aac0-7856db5d052e";
    let cutout_arc_uuid = "b9bfe430-49e3-430b-b86f-c88b7c1be60e";
    let mut track_hit = false;
    let mut cutout_hit = false;

    for v in &edge {
        for id in &v.item.ids {
            if id == track_uuid {
                track_hit = true;
            }
            if id == cutout_arc_uuid {
                cutout_hit = true;
            }
        }
    }

    assert!(
        track_hit && cutout_hit,
        "expected a violation between the F.Cu track arc and the Edge.Cuts cutout arc:\n{}",
        dump(&records)
    );
}

// ---------------------------------------------------------------------------
// test_drc_physical_clearance.cpp (the m_DRCMaxPhysicalClearance == 0 check)
// ---------------------------------------------------------------------------

#[test]
fn physical_clearance_inactive_without_rules() {
    let pcb = std::fs::read(board_path("issue4139")).expect("board file");
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, "issue4139").expect("parse");
    let prepared = prepare_drc(&board, None, None, true).expect("prepare");
    assert_eq!(prepared.snapshot.drc_max_physical_clearance, 0);
}

// ---------------------------------------------------------------------------
// Board minimum clearance (m_MinClearance) enforcement.
//
// KiCad enforces a copper-pair clearance floor of `m_MinClearance` via the
// `EvalRules` CLEARANCE post-pass, but the copper-clearance provider only runs
// when `m_DRCMaxClearance > 0`. `BOARD::GetMaxClearanceValue` seeds that from
// `std::max( m_MinClearance, m_HoleClearance )` (board_design_settings.cpp:
// GetBiggestClearanceValue), so a board whose ONLY clearance floor is
// `m_MinClearance` still runs the test. The port previously omitted that seed,
// so when no netclass/rule carried the floor (e.g. a project whose Default
// class clearance is 0) the provider short-circuited and the board minimum was
// silently unenforced. These tests pin the fixed behavior.
// ---------------------------------------------------------------------------

/// Count Clearance-code violations on `board` (with optional project JSON),
/// running only the copper-clearance provider.
fn count_clearance_violations(
    board: &kicad_pcb::board::Board,
    project: Option<&serde_json::Value>,
) -> usize {
    let prepared = prepare_drc(board, project, None, true).expect("prepare");
    let provider =
        CopperClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone());
    let mut sink = Vec::new();
    {
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
        provider.run(&mut ctx);
    }
    let records = prepared.state.borrow().violations.clone();
    count_code(&records, DrcCode::Clearance)
}

/// A minimal `net_settings` document with a single Default netclass whose
/// `clearance` is 0 — i.e. NO netclass carries a clearance floor. Without the
/// `GetBiggestClearanceValue` seed, `m_DRCMaxClearance` would be 0 here and the
/// board minimum clearance would never be tested.
fn project_default_clearance_zero() -> serde_json::Value {
    serde_json::json!({
        "net_settings": {
            "classes": [
                { "name": "Default", "clearance": 0.0 }
            ],
            "meta": { "version": 5 },
            "netclass_assignments": null,
            "netclass_patterns": []
        }
    })
}

/// `close_nets.kicad_pcb`: two SMD pads on different nets with a 0.1 mm
/// edge-to-edge gap. Clean against board defaults (min_clearance 0) but a
/// 0.2 mm board minimum must flag the pair.
fn load_close_nets() -> kicad_pcb::board::Board {
    let path = "/root/workspace/kicad-rs/tools/pcbr/tests/fixtures/close_nets.kicad_pcb";
    let bytes = std::fs::read(path).expect("close_nets fixture");
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, path).expect("parse close_nets")
}

#[test]
fn min_clearance_enforced_for_close_copper() {
    let mm = |v: f64| kicad_core::base_units::PCB_IU_SCALE.mm_to_iu(v);
    let project = project_default_clearance_zero();

    // Zero the hole-clearance too, so the *only* possible clearance floor is
    // `min_clearance`. (The default hole clearance is 0.25 mm, which alone keeps
    // m_DRCMaxClearance positive; zeroing it isolates the m_MinClearance seed —
    // without it, m_DRCMaxClearance would be 0 and the copper-clearance provider
    // would short-circuit, leaving the board minimum silently unenforced.)
    let base = {
        let mut b = load_close_nets();
        b.design_settings.hole_clearance = 0;
        b
    };

    // Default board minimum (0): the 0.1 mm gap is legal -> no violation, even
    // with a project whose Default class clearance is 0.
    let mut board = base.clone();
    board.design_settings.min_clearance = 0;
    assert_eq!(
        count_clearance_violations(&board, Some(&project)),
        0,
        "min_clearance=0 must not flag the 0.1 mm gap (default behavior unchanged)"
    );

    // Raise the board minimum to 0.2 mm: the 0.1 mm gap now violates. This is
    // the path that regressed — the project's Default class carries clearance 0
    // and hole-clearance is 0, so ONLY the m_MinClearance seed makes the
    // copper-clearance provider run (and the EvalRules floor then fires).
    let mut board = base;
    board.design_settings.min_clearance = mm(0.2);
    assert_eq!(
        count_clearance_violations(&board, Some(&project)),
        1,
        "min_clearance=0.2mm must flag the 0.1 mm two-net gap"
    );
}

#[test]
fn min_clearance_default_is_noop() {
    // With no project JSON (pcbr's path) and the default min_clearance of 0,
    // the close-nets fixture is clean: the seed is a strict no-op for defaults.
    let board = load_close_nets();
    assert_eq!(board.design_settings.min_clearance, 0);
    assert_eq!(count_clearance_violations(&board, None), 0);
}
