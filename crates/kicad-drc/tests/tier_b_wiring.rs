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
