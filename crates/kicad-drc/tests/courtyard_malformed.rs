//! A BROKEN courtyard must be reported as malformed, not as missing.
//!
//! `FOOTPRINT::BuildCourtyardCaches` (`pcbnew/footprint.cpp:3717`, corpus
//! commit `87de73b20bb971b71dcf7f67d54867249acbeb98`) branches on
//! `ConvertOutlineToPolygon`'s return value:
//!
//! ```cpp
//! if( ConvertOutlineToPolygon( list_front, m_courtyard_cache->front, maxError,
//!                              chainingEpsilon, true, aErrorHandler ) )
//! { ... }
//! else
//! {
//!     SetFlags( MALFORMED_F_COURTYARD );
//! }
//! ```
//!
//! and `DRC_TEST_PROVIDER_COURTYARD_CLEARANCE::testFootprintCourtyardDefinitions`
//! (`drc_test_provider_courtyard_clearance.cpp:96-124`) then splits on the
//! flag: `MALFORMED_COURTYARDS` → re-run the build with an
//! `OUTLINE_ERROR_HANDLER` and emit one `DRCE_MALFORMED_COURTYARD` per outline
//! error; only *otherwise*, if both courtyards have `OutlineCount() == 0`, is
//! `DRCE_MISSING_COURTYARD` reported.
//!
//! **Regression (round 6, M5 item 2).** This port's `chain_courtyard_shapes`
//! dropped an unclosed chain and returned an empty polyset, so
//! `front_outline_count == 0` and the provider took the *missing* branch. The
//! two diagnoses call for completely different fixes — repair the library
//! footprint's outline vs. give the footprint a courtyard at all — and no
//! board in the corpus exercises the malformed path, hence the synthetic
//! fixtures below.

use kicad_drc::board_adapter::{build_tier_b_inputs, chain_courtyard_shapes_checked, prepare_drc};
use kicad_drc::drc_item::DrcCode;
use kicad_drc::drc_rule::Severity;
use kicad_drc::report::ResolvedViolation;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};
use kicad_pcb::board::Board;

const BOARD_SHELL: &str = r#"(kicad_pcb
	(version 20260603)
	(generator "pcbnew")
	(generator_version "10.99")
	(general (thickness 1.6) (legacy_teardrops no))
	(paper "A4")
	(layers
		(0 "F.Cu" signal)
		(2 "B.Cu" signal)
		(5 "F.SilkS" user "F.Silkscreen")
		(7 "B.SilkS" user "B.Silkscreen")
		(1 "F.Mask" user)
		(3 "B.Mask" user)
		(25 "Edge.Cuts" user)
		(31 "F.CrtYd" user "F.Courtyard")
		(29 "B.CrtYd" user "B.Courtyard")
		(35 "F.Fab" user)
		(33 "B.Fab" user)
	)
	(setup (pad_to_mask_clearance 0))
{FOOTPRINTS}
)
"#;

fn fp_header(reference: &str, uuid: &str, x: f64, y: f64) -> String {
    format!(
        r#"	(footprint "Test:Fixture"
		(layer "F.Cu")
		(uuid "{uuid}")
		(at {x} {y})
		(property "Reference" "{reference}" (at 0 0 0) (layer "F.SilkS") (uuid "{uuid}-ref")
			(effects (font (size 1 1) (thickness 0.15))))"#
    )
}

fn crtyd_line(uuid: &str, tag: &str, a: (f64, f64), b: (f64, f64)) -> String {
    format!(
        r#"		(fp_line (start {} {}) (end {} {})
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-{tag}"))"#,
        a.0, a.1, b.0, b.1
    )
}

/// A closed 2 x 2 mm rectangular courtyard — the control.
fn closed_fp(reference: &str, uuid: &str, x: f64, y: f64) -> String {
    let mut s = fp_header(reference, uuid, x, y);
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c1", (-1.0, -1.0), (1.0, -1.0)));
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c2", (1.0, -1.0), (1.0, 1.0)));
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c3", (1.0, 1.0), (-1.0, 1.0)));
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c4", (-1.0, 1.0), (-1.0, -1.0)));
    s.push_str("\n\t)");
    s
}

/// Three sides of a rectangle: an open "U". The chain never closes.
fn open_u_fp(reference: &str, uuid: &str, x: f64, y: f64) -> String {
    let mut s = fp_header(reference, uuid, x, y);
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c1", (-1.0, -1.0), (1.0, -1.0)));
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c2", (1.0, -1.0), (1.0, 1.0)));
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c3", (1.0, 1.0), (-1.0, 1.0)));
    s.push_str("\n\t)");
    s
}

/// Four sides, but the last one stops 0.5 mm short of the first one's start —
/// far beyond the 0.02 mm `chainingEpsilon`. "Segments that do not meet."
fn gapped_fp(reference: &str, uuid: &str, x: f64, y: f64) -> String {
    let mut s = fp_header(reference, uuid, x, y);
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c1", (-1.0, -1.0), (1.0, -1.0)));
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c2", (1.0, -1.0), (1.0, 1.0)));
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c3", (1.0, 1.0), (-1.0, 1.0)));
    s.push('\n');
    s.push_str(&crtyd_line(uuid, "c4", (-1.0, 1.0), (-1.0, -0.5)));
    s.push_str("\n\t)");
    s
}

/// No courtyard graphics at all.
fn bare_fp(reference: &str, uuid: &str, x: f64, y: f64) -> String {
    let mut s = fp_header(reference, uuid, x, y);
    s.push_str("\n\t)");
    s
}

fn board_with(footprints: &[String]) -> Board {
    let text = BOARD_SHELL.replace("{FOOTPRINTS}", &footprints.join("\n"));
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(text.as_bytes(), "synthetic")
        .expect("synthetic board parses")
}

/// `DRCE_MISSING_COURTYARD` defaults to `RPT_SEVERITY_IGNORE`
/// (`board_design_settings.cpp`), so the missing-courtyard branch is invisible
/// unless the project raises it. That is itself part of why the round-5
/// finding matters: with the old behaviour a BROKEN courtyard produced no
/// violation at all, because it was funnelled into the ignored `missing` code.
fn project_reporting_missing_courtyard() -> serde_json::Value {
    serde_json::json!({
        "board": { "design_settings": { "rules": { "rule_severities": {
            "missing_courtyard": "error"
        }}}}
    })
}

fn run_with_project(board: &Board, project: Option<&serde_json::Value>) -> Vec<ResolvedViolation> {
    let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
    let opts = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: None,
        severity_mask: mask,
        quick: false,
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    };
    run_all_drc(board, project, None, &opts).expect("drc runs").violations
}

fn codes(v: &[ResolvedViolation], code: DrcCode) -> Vec<&ResolvedViolation> {
    v.iter().filter(|x| x.item.code == code).collect()
}

// ---------------------------------------------------------------------------
// The outline builder itself
// ---------------------------------------------------------------------------

/// A closed outline is not malformed and produces a polygon.
#[test]
fn closed_courtyard_is_well_formed() {
    let board = board_with(&[closed_fp("U1", "11111111-1111-4111-8111-111111111111", 10.0, 10.0)]);
    let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
    let fm = &prepared.snapshot.footprints[0];
    assert!(!fm.courtyard_malformed);
    assert!(fm.courtyard_malformed_errors.is_empty());
    assert_eq!(fm.courtyard_front.outline_count(), 1);
}

/// An empty shape list is NOT malformed — `doConvertOutlineToPolygon` returns
/// true for it (`if( aShapeList.size() == 0 ) return true;`). This is the
/// missing-courtyard case and must stay distinct.
#[test]
fn no_courtyard_graphics_is_not_malformed() {
    let out = chain_courtyard_shapes_checked(std::iter::empty());
    assert!(!out.malformed);
    assert!(out.errors.is_empty());
    assert_eq!(out.poly.outline_count(), 0);
}

/// An unclosed chain is malformed, with the C++ handler message.
#[test]
fn unclosed_chain_is_malformed_with_not_a_closed_shape() {
    let board = board_with(&[open_u_fp("U1", "11111111-1111-4111-8111-111111111111", 10.0, 10.0)]);
    let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
    let fm = &prepared.snapshot.footprints[0];
    assert!(fm.courtyard_malformed, "an open 'U' courtyard must be malformed");
    assert_eq!(
        fm.courtyard_malformed_errors,
        vec!["(not a closed shape)".to_string()],
        "one error per unclosed contour, as 9.0.2's handler call at the dead end"
    );
}

// ---------------------------------------------------------------------------
// End-to-end through the provider
// ---------------------------------------------------------------------------

/// **The decisive test.** A footprint whose courtyard does not close is
/// reported as `malformed_courtyard`, NOT as `missing_courtyard`, and the
/// violation names the footprint at its own position.
///
/// Before the fix: zero `malformed_courtyard` and one `missing_courtyard`.
#[test]
fn open_courtyard_reports_malformed_not_missing() {
    let board = board_with(&[open_u_fp("U1", "11111111-1111-4111-8111-111111111111", 10.0, 12.0)]);
    // `missing_courtyard` raised to `error` so that, if the fix regressed, the
    // wrong diagnosis would be VISIBLE here rather than silently ignored.
    let project = project_reporting_missing_courtyard();
    let v = run_with_project(&board, Some(&project));

    let missing = codes(&v, DrcCode::MissingCourtyard);
    assert!(
        missing.is_empty(),
        "a broken courtyard must not be reported as a missing one; got {} missing",
        missing.len()
    );

    let malformed = codes(&v, DrcCode::MalformedCourtyard);
    assert_eq!(malformed.len(), 1, "one item per outline error");
    for m in &malformed {
        assert_eq!(m.item.error_message(), "(not a closed shape)");
        let at: Vec<(&str, (f64, f64))> =
            m.affected.iter().map(|a| (a.description.as_str(), a.pos)).collect();
        assert_eq!(
            at,
            vec![("Footprint U1", (10.0, 12.0))],
            "DRC_ITEM::SetItems( footprint ); RC_ITEM::GetJsonViolation reports \
             the item's own GetPosition()"
        );
    }
}

/// Same for a courtyard whose segments simply do not meet.
#[test]
fn gapped_courtyard_reports_malformed_not_missing() {
    let board = board_with(&[gapped_fp("U2", "22222222-2222-4222-8222-222222222222", 20.0, 20.0)]);
    let project = project_reporting_missing_courtyard();
    let v = run_with_project(&board, Some(&project));

    assert!(codes(&v, DrcCode::MissingCourtyard).is_empty());
    assert_eq!(codes(&v, DrcCode::MalformedCourtyard).len(), 1);
}

/// A footprint that draws NO courtyard is still `missing_courtyard` — the fix
/// must not turn every courtyard-less footprint into a malformed one.
#[test]
fn absent_courtyard_still_reports_missing() {
    let board = board_with(&[bare_fp("U3", "33333333-3333-4333-8333-333333333333", 30.0, 30.0)]);
    let project = project_reporting_missing_courtyard();
    let v = run_with_project(&board, Some(&project));

    assert!(codes(&v, DrcCode::MalformedCourtyard).is_empty());
    assert_eq!(codes(&v, DrcCode::MissingCourtyard).len(), 1);
}

/// A well-formed courtyard reports neither.
#[test]
fn closed_courtyard_reports_neither() {
    let board = board_with(&[closed_fp("U4", "44444444-4444-4444-8444-444444444444", 40.0, 40.0)]);
    let project = project_reporting_missing_courtyard();
    let v = run_with_project(&board, Some(&project));

    assert!(codes(&v, DrcCode::MalformedCourtyard).is_empty());
    assert!(codes(&v, DrcCode::MissingCourtyard).is_empty());
}

/// The Tier B input builder carries the flag and the messages through to the
/// provider's `FootprintCourtyard`.
#[test]
fn tier_b_inputs_carry_the_malformed_flag() {
    let board = board_with(&[
        open_u_fp("U1", "11111111-1111-4111-8111-111111111111", 10.0, 12.0),
        closed_fp("U4", "44444444-4444-4444-8444-444444444444", 40.0, 40.0),
    ]);
    let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
    let inputs = build_tier_b_inputs(&board, &prepared.snapshot, &prepared.engine);

    let broken = inputs
        .courtyards
        .iter()
        .find(|c| c.uuid == "11111111-1111-4111-8111-111111111111")
        .expect("U1 present");
    assert!(broken.malformed);
    assert_eq!(broken.malformed_errors.len(), 1);

    let good = inputs
        .courtyards
        .iter()
        .find(|c| c.uuid == "44444444-4444-4444-8444-444444444444")
        .expect("U4 present");
    assert!(!good.malformed);
    assert!(good.malformed_errors.is_empty());
}

// ---------------------------------------------------------------------------
// Corpus check against the 9.0.2 oracle's expectation
// ---------------------------------------------------------------------------

/// `COVERAGE.md`'s per-board oracle table records **`issue2568 |
/// malformed_courtyard 3`** — a board this port could not reach before,
/// because the courtyard builder never raised the flag. It CAN now: BT1's
/// courtyard ring has one real gap (the second `fp_arc` starts 0.030 mm from
/// the line it should meet, past the 0.020 mm `chainingEpsilon`).
///
/// We report **1** where the 9.0.2 oracle reports **3**: same footprint, same
/// diagnosis, different error granularity. 9.0.2 calls the handler once per
/// discontinuity *walk* and restarts chaining on the unused shapes, so one gap
/// in a ring is reported more than once; this port chains flattened segments
/// and yields one open contour. Matching the count needs the C++'s per-
/// `PCB_SHAPE` chaining and its `SKIP_STRUCT` restart order — a bigger port
/// than the missing-vs-malformed split, and recorded as a gap in
/// `COVERAGE.md`. The assertions below are therefore about the DIAGNOSIS, not
/// the count.
///
/// Ignored by default: needs the QA corpus on disk. Run with
/// `cargo test -p kicad-drc --test courtyard_malformed -- --ignored`.
#[test]
#[ignore]
fn corpus_issue2568_malformed_courtyards() {
    const PATH: &str = "/root/workspace/kicad/qa/data/pcbnew/issue2568.kicad_pcb";
    let Ok(bytes) = std::fs::read(PATH) else {
        eprintln!("skip: {PATH} missing");
        return;
    };
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, "issue2568")
        .expect("parse");
    let project = project_reporting_missing_courtyard();
    let v = run_with_project(&board, Some(&project));

    let malformed = codes(&v, DrcCode::MalformedCourtyard);
    let missing = codes(&v, DrcCode::MissingCourtyard);
    eprintln!(
        "issue2568: malformed_courtyard={} missing_courtyard={} (9.0.2 oracle: 3 malformed)",
        malformed.len(),
        missing.len()
    );

    assert!(!malformed.is_empty(), "issue2568's BT1 courtyard must be reported malformed");
    assert!(
        missing.is_empty(),
        "and NOT as missing — the footprint does draw a courtyard"
    );
    for m in &malformed {
        assert_eq!(m.item.error_message(), "(not a closed shape)");
        assert_eq!(
            m.affected.iter().map(|a| a.description.as_str()).collect::<Vec<_>>(),
            vec!["Footprint BT1"],
        );
    }
}
