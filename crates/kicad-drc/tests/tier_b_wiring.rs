//! Integration tests for the Tier B provider wiring in `run_all_drc`.
//!
//! Tier B is the providers whose inputs need a ported model helper or reuse the
//! snapshot's existing geometry: `footprint_checks` (`FOOTPRINT::Check*`
//! helpers), `courtyard_clearance` (the snapshot's chained courtyard polygons),
//! and the rule-driven `matched_length` / `diff_pair_coupling`. (`zone_connections`
//! needs the zone filler, a downstream crate, so its host-supplied wiring is
//! covered by the pcbr `metrics` path; here `zone_connections: None`.)
//!
//! These verify:
//!   1. `board_adapter::build_tier_b_inputs` ports the footprint helper bodies
//!      into the right findings (the J2 PTH "leaves no copper" PADSTACK), and
//!   2. the wired `run_all_drc` runs the Tier B providers (full set), folds
//!      their violations into the report, and `quick: true` skips them; the
//!      courtyard / matched-length / diff-pair providers run without panic or
//!      false-positives on a clean routed board.
//!
//! The canonical fixture is the trail-camera JLC board, which lives outside the
//! crate's qa corpus, so every test skips gracefully when it is absent.

use std::path::Path;

use kicad_drc::board_adapter::{build_tier_b_inputs, prepare_drc};
use kicad_drc::drc_item::DrcCode;
use kicad_drc::drc_rule::Severity;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};
use kicad_pcb::board::Board;

const TRAILCAM: &str = "/root/workspace/scratch/route-jlc/rvD/trailcam.kicad_pcb";

fn load_trailcam() -> Option<Board> {
    let bytes = std::fs::read(TRAILCAM).ok()?;
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, "trailcam").ok()
}

fn options(quick: bool) -> DrcRunOptions<'static> {
    let mask =
        Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
    DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: Some(Path::new(TRAILCAM)),
        severity_mask: mask,
        quick,
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    }
}

/// `build_tier_b_inputs` ports the `FOOTPRINT::CheckPads`/`PAD::doCheckPad`
/// "PTH pad hole leaves no copper" path: the two J2 PTH mounting pads (1 mm pad
/// / 1 mm drill → no annulus) yield exactly two `DRCE_PADSTACK` findings.
#[test]
fn tier_b_footprint_findings_flag_j2_padstack() {
    let Some(board) = load_trailcam() else {
        eprintln!("skip: trailcam board missing");
        return;
    };

    let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
    let inputs = build_tier_b_inputs(&board, &prepared.snapshot, &prepared.engine);

    let padstacks = inputs
        .footprint_findings
        .iter()
        .filter(|f| f.code == DrcCode::Padstack)
        .filter(|f| {
            f.message
                .as_deref()
                .is_some_and(|m| m.contains("leaves no copper"))
        })
        .count();
    assert_eq!(
        padstacks, 2,
        "two J2 PTH pads flagged 'PTH pad hole leaves no copper' \
         (got {} padstack findings total: {:?})",
        inputs.footprint_findings.len(),
        inputs
            .footprint_findings
            .iter()
            .map(|f| (f.code, f.message.clone()))
            .collect::<Vec<_>>()
    );

    // Courtyards were extracted for every footprint (the snapshot's chained
    // courtyard polygons), and the per-footprint state is UUID-sorted.
    assert_eq!(
        inputs.courtyards.len(),
        board.footprints.len(),
        "one courtyard-state entry per footprint"
    );
    let sorted = inputs.courtyards.windows(2).all(|w| w[0].uuid <= w[1].uuid);
    assert!(sorted, "courtyard footprints are UUID-sorted");

    // This board carries no matched-length / diff-pair user rule, so both
    // rule-driven lists are empty (the providers are wired no-ops).
    assert!(
        inputs.matched_length_rules.is_empty(),
        "no matched-length rule on this board"
    );
    assert!(
        inputs.diff_pair_rules.is_empty(),
        "no diff-pair rule on this board"
    );
}

/// The wired `run_all_drc` (full set) flags the two J2 padstack violations and
/// runs the courtyard / matched-length / diff-pair providers without panic or
/// false-positives; `quick: true` drops every Tier B code.
#[test]
fn tier_b_run_all_flags_padstack_and_quick_skips() {
    let Some(board) = load_trailcam() else {
        eprintln!("skip: trailcam board missing");
        return;
    };

    let full = run_all_drc(&board, None, None, &options(false)).expect("run_all full");
    let all: Vec<_> = full.violations.iter().chain(full.parity.iter()).collect();

    // The two J2 PTH pads at (58.57, 37.95)/(58.57, 29.95) flag PADSTACK
    // "leaves no copper".
    let j2_padstack = all
        .iter()
        .filter(|v| v.item.code == DrcCode::Padstack)
        .filter(|v| {
            v.affected.iter().any(|a| {
                (a.pos.0 - 58.57).abs() < 0.05
                    && ((a.pos.1 - 37.95).abs() < 0.05 || (a.pos.1 - 29.95).abs() < 0.05)
            })
        })
        .count();
    assert_eq!(j2_padstack, 2, "two J2 PTH-pad PADSTACK violations");

    // Courtyard-clearance produces no overlap/missing/malformed on this clean
    // routed board (no false-positives).
    let courtyard = all
        .iter()
        .filter(|v| {
            matches!(
                v.item.code,
                DrcCode::OverlappingFootprints
                    | DrcCode::MissingCourtyard
                    | DrcCode::MalformedCourtyard
                    | DrcCode::PthInCourtyard
                    | DrcCode::NpthInCourtyard
            )
        })
        .count();
    assert_eq!(courtyard, 0, "no courtyard violations on this board");

    // Matched-length / diff-pair: wired no-ops (no such rule).
    let length_dp = all
        .iter()
        .filter(|v| {
            matches!(
                v.item.code,
                DrcCode::LengthOutOfRange
                    | DrcCode::SkewOutOfRange
                    | DrcCode::ViaCountOutOfRange
                    | DrcCode::DiffPairGapOutOfRange
                    | DrcCode::DiffPairUncoupledLengthTooLong
            )
        })
        .count();
    assert_eq!(length_dp, 0, "no matched-length / diff-pair violations");

    // --- quick: every Tier B code is dropped ----------------------------
    let quick = run_all_drc(&board, None, None, &options(true)).expect("run_all quick");
    let quick_padstack = quick
        .violations
        .iter()
        .filter(|v| v.item.code == DrcCode::Padstack)
        .count();
    assert_eq!(quick_padstack, 0, "quick skips footprint_checks (Tier B)");
}

// ---------------------------------------------------------------------------
// Courtyard geometry + violation attribution (round-5 K5 fix 1)
// ---------------------------------------------------------------------------

/// Minimal 2-layer board carrying `{FOOTPRINTS}`.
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

/// An HC49-style footprint: a courtyard made of two straight sides closed by
/// two 180° arcs (the real `Crystal_HC49-U_Horizontal` outline). Its leftmost
/// point is `x - 3.59 mm`.
fn hc49(reference: &str, uuid: &str, x: f64, y: f64) -> String {
    format!(
        r#"	(footprint "Crystal:Crystal_HC49-U_Horizontal"
		(layer "F.Cu")
		(uuid "{uuid}")
		(at {x} {y})
		(property "Reference" "{reference}" (at 0 0 0) (layer "F.SilkS") (uuid "{uuid}-ref")
			(effects (font (size 1 1) (thickness 0.15))))
		(fp_line (start -0.76 -2.83) (end 5.64 -2.83)
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-l1"))
		(fp_line (start -0.76 2.83) (end 5.64 2.83)
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-l2"))
		(fp_arc (start -0.76 2.83) (mid -3.59 0) (end -0.76 -2.83)
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-a1"))
		(fp_arc (start 5.64 -2.83) (mid 8.47 0) (end 5.64 2.83)
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-a2"))
	)"#
    )
}

/// A plain rectangular-courtyard footprint, `half_w` × `half_h` about its
/// origin.
fn rect_fp(reference: &str, uuid: &str, x: f64, y: f64, half_w: f64, half_h: f64) -> String {
    format!(
        r#"	(footprint "Package_SO:SOIC-8"
		(layer "F.Cu")
		(uuid "{uuid}")
		(at {x} {y})
		(property "Reference" "{reference}" (at 0 0 0) (layer "F.SilkS") (uuid "{uuid}-ref")
			(effects (font (size 1 1) (thickness 0.15))))
		(fp_line (start {nw} {nh}) (end {nw} {ph})
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-c1"))
		(fp_line (start {nw} {ph}) (end {pw} {ph})
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-c2"))
		(fp_line (start {pw} {ph}) (end {pw} {nh})
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-c3"))
		(fp_line (start {pw} {nh}) (end {nw} {nh})
			(stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "{uuid}-c4"))
	)"#,
        nw = -half_w,
        pw = half_w,
        nh = -half_h,
        ph = half_h,
    )
}

fn board_with(footprints: &[String]) -> Board {
    let text = BOARD_SHELL.replace("{FOOTPRINTS}", &footprints.join("\n"));
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(text.as_bytes(), "synthetic")
        .expect("synthetic board parses")
}

fn courtyard_overlaps(board: &Board) -> Vec<kicad_drc::report::ResolvedViolation> {
    let mask =
        Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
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
    run_all_drc(board, None, None, &opts)
        .expect("drc runs")
        .violations
        .into_iter()
        .filter(|v| v.item.code == DrcCode::OverlappingFootprints)
        .collect()
}

/// `FOOTPRINT::BuildCourtyardCaches` polygonizes arcs with its own
/// `maxError = 0.005 mm` and then deflates the finished polygon by the same
/// amount, "so that touching courtyards … are legal" — the deviation an arc's
/// polyline is allowed to bulge outwards by is given straight back.
///
/// **Regression (round 5, atmega328p field board).** Without that step the port
/// polygonized courtyard arcs at `ARC_LOW_DEF` (0.02 mm) and never deflated, so
/// the HC49 crystal's 180° end arc bulged ~0.0105 mm past its true outline and
/// "collided" with a neighbour whose courtyard is really 0.010 mm away. That
/// was the board's only DRC error, and it was not real.
#[test]
fn courtyard_arc_does_not_overlap_a_neighbour_0p01mm_away() {
    // U2's courtyard right edge: 22.0 + 4.4 = 26.400 mm.
    // Y1's courtyard left edge:  30.0 - 3.59 = 26.410 mm.  Gap: 0.010 mm.
    let board = board_with(&[
        rect_fp("U2", "0704b5fa-3b27-4a30-b16e-cc3326bdada6", 22.0, 34.0, 4.4, 3.6),
        hc49("Y1", "736dec65-1e38-485e-9614-b4e90e8362c4", 30.0, 36.0),
    ]);

    let v = courtyard_overlaps(&board);
    assert!(
        v.is_empty(),
        "courtyards 0.01 mm apart must not overlap; got {:?}",
        v.iter().map(|x| x.item.error_message()).collect::<Vec<_>>()
    );
}

/// A courtyard violation must NAME the footprints it is about.
///
/// **Regression (round 5).** Footprints are not in the snapshot's `items`
/// (only their pads / graphics / fields / zones are), so the report resolver's
/// `item_by_uuid` lookup missed every footprint UUID and fell back to "empty
/// description at the marker position" — and the courtyard provider is a
/// bare-sink provider, whose marker position is (0,0). The board's only DRC
/// error read, in full:
///
/// ```json
/// {"type":"courtyards_overlap","message":"Courtyards overlap",
///  "at":[{"what":"","x":0.0,"y":0.0},{"what":"","x":0.0,"y":0.0}]}
/// ```
///
/// i.e. an error an agent could not act on. `FOOTPRINT::GetItemDescription`
/// gives "Footprint <ref>" and `GetPosition()` gives `m_pos`
/// (`common/rc_item.cpp:198-210`).
#[test]
fn courtyard_overlap_names_both_footprints_and_their_positions() {
    // Two 8.8 x 7.2 mm courtyards 6 mm apart in x: a 2.8 mm overlap.
    let board = board_with(&[
        rect_fp("U1", "11111111-1111-4111-8111-111111111111", 20.0, 30.0, 4.4, 3.6),
        rect_fp("U2", "22222222-2222-4222-8222-222222222222", 26.0, 30.0, 4.4, 3.6),
    ]);

    let v = courtyard_overlaps(&board);
    assert_eq!(v.len(), 1, "expected exactly one courtyards_overlap");

    let names: Vec<&str> = v[0].affected.iter().map(|a| a.description.as_str()).collect();
    assert_eq!(names, vec!["Footprint U1", "Footprint U2"], "violation must name the footprints");

    let at: Vec<(f64, f64)> = v[0].affected.iter().map(|a| a.pos).collect();
    assert_eq!(at, vec![(20.0, 30.0), (26.0, 30.0)], "each item at its own GetPosition()");
}
