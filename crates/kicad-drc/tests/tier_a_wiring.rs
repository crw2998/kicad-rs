//! Integration tests for the Tier A provider wiring in `run_all_drc`.
//!
//! These verify two things the unit tests in `providers_manufacturing.rs`
//! (which feed providers hand-built input vectors) cannot:
//!   1. `board_adapter::build_tier_a_inputs` extracts the right per-item
//!      geometry from a real board (the host-side input builder), and
//!   2. the wired `run_all_drc` actually *runs* the Tier A providers (full set)
//!      and folds their violations into the report, while `quick: true` skips
//!      them.
//!
//! The canonical fixture is the trail-camera JLC board, where KiCad 9.0.2
//! flags exactly 2 `annular_width` violations on J2's PTH mounting pads (1 mm
//! pad / 1 mm drill → zero annulus). The board lives outside the crate's qa
//! corpus, so every test skips gracefully when it is absent.

use std::path::Path;

use kicad_drc::board_adapter::{build_tier_a_inputs, prepare_drc};
use kicad_drc::drc_rule::Severity;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};
use kicad_pcb::board::Board;

const TRAILCAM: &str = "/root/workspace/scratch/route-jlc/rvD/trailcam.kicad_pcb";

/// Load the trail-cam board, or `None` (test skips) if it is missing.
fn load_trailcam() -> Option<Board> {
    let bytes = std::fs::read(TRAILCAM).ok()?;
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, "trailcam").ok()
}

/// Stamp the jlcpcb fab minimums (the five `--fab jlcpcb` overrides) onto a
/// board so the dimensional providers have thresholds to fire against.
fn apply_jlcpcb_fab(board: &mut Board) {
    let mm = |x: f64| (x * 1e6).round() as i32;
    let bds = &mut board.design_settings;
    bds.track_min_width = mm(0.127);
    bds.min_clearance = mm(0.127);
    bds.vias_min_annular_width = mm(0.13);
    bds.min_through_drill = mm(0.2);
    bds.vias_min_size = mm(0.45);
}

/// The input builder pulls every Tier A vector from real board geometry.
#[test]
fn tier_a_input_builder_extracts_geometry() {
    let Some(board) = load_trailcam() else {
        eprintln!("skip: trailcam board missing");
        return;
    };

    let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
    let inputs = build_tier_a_inputs(&board, &prepared.snapshot);

    // The board has tracks, vias and pads with holes, so the dimensional
    // vectors are non-empty.
    assert!(!inputs.tracks.is_empty(), "track_width inputs");
    assert_eq!(
        inputs.tracks.len(),
        inputs.segments.len(),
        "one segment_length input per track/arc"
    );
    assert!(!inputs.vias_diameter.is_empty(), "via_diameter inputs");
    assert!(!inputs.via_holes.is_empty(), "via hole_size inputs");
    assert!(!inputs.via_annular.is_empty(), "via annular inputs");
    assert!(!inputs.pad_holes.is_empty(), "pad hole_size inputs");
    assert!(
        !inputs.disabled_layer_items.is_empty(),
        "disabled-layer-item inputs"
    );

    // J2's two PTH mounting pads (1 mm pad / 1 mm drill) must show up in the
    // pad-annular vector with a zero (or fast-path zero) annulus, and the
    // builder must read their drill geometry.
    let zero_annulus_pads = inputs
        .pad_annular
        .iter()
        .filter(|p| {
            p.layers
                .iter()
                .any(|l| l.drill_x == l.size_x && l.drill_y == l.size_y && l.size_x > 0)
        })
        .count();
    assert!(
        zero_annulus_pads >= 2,
        "expected ≥2 zero-annulus PTH pads (J2), found {zero_annulus_pads}"
    );

    // Every via-annular input carries one entry per unique padstack layer with
    // a positive width and drill (geometry actually read from the board).
    for via in &inputs.via_annular {
        assert!(!via.layers.is_empty(), "via has padstack layers");
        assert!(via.drill > 0, "via drill read");
        assert!(via.layers.iter().all(|l| l.width > 0), "via width per layer");
    }
}

/// The full-set `run_all_drc` runs the Tier A providers; `annular_width` fires
/// the J2 PTH-pad violations (matching the KiCad 9.0.2 baseline of 2) plus the
/// 0.1 mm-annulus vias that the 0.13 mm fab gate rejects.
#[test]
fn annular_fires_full_skips_quick() {
    let Some(mut board) = load_trailcam() else {
        eprintln!("skip: trailcam board missing");
        return;
    };
    apply_jlcpcb_fab(&mut board);

    let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;

    let count_annular = |violations: &[kicad_drc::ResolvedViolation]| {
        violations
            .iter()
            .filter(|v| v.item.code == kicad_drc::DrcCode::AnnularWidth)
            .count()
    };

    // --- full set: Tier A runs ------------------------------------------
    let full_opts = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: Some(Path::new(TRAILCAM)),
        severity_mask: mask,
        quick: false,
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    };
    let full = run_all_drc(&board, None, None, &full_opts).expect("run_all_drc full");
    let full_annular = count_annular(&full.violations);
    assert!(
        full_annular >= 2,
        "full set should fire ≥2 annular_width (got {full_annular})"
    );

    // The two zero-annulus J2 PTH pads sit at (58.57, 37.95)/(58.57, 29.95).
    let j2_pads = full
        .violations
        .iter()
        .filter(|v| v.item.code == kicad_drc::DrcCode::AnnularWidth)
        .filter(|v| {
            v.affected.iter().any(|a| {
                (a.pos.0 - 58.57).abs() < 0.05
                    && ((a.pos.1 - 37.95).abs() < 0.05 || (a.pos.1 - 29.95).abs() < 0.05)
            })
        })
        .count();
    assert_eq!(j2_pads, 2, "the two J2 PTH-pad annular violations");

    // --- quick: Tier A skipped ------------------------------------------
    let quick_opts = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: Some(Path::new(TRAILCAM)),
        severity_mask: mask,
        quick: true,
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    };
    let quick = run_all_drc(&board, None, None, &quick_opts).expect("run_all_drc quick");
    assert_eq!(
        count_annular(&quick.violations),
        0,
        "quick mode must skip the Tier A dimensional providers"
    );
}
