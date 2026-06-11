//! Algorithmic-port tests for the geometry-heavy manufacturing providers:
//! the `connection_width` POLYGON_TEST neck detector and the `track_angle`
//! corner-angle computation. These exercise the genuinely algorithmic Rust
//! ports (not just the constraint plumbing).

use kicad_drc::drc_item::{DrcCode, DrcItem as DrcViolation};
use kicad_drc::drc_rule::{DrcConstraintType, DrcRule, Severity};
use kicad_drc::engine::DrcEngine;
use kicad_drc::item::{DrcItem, KicadT};
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

use kicad_drc::providers::connection_width::{
    ConnectionWidthProvider, NetLayerPolys, NeckConfirmation,
};
use kicad_drc::providers::track_angle::{AngleTrackInput, TrackAngleProvider};

use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;

fn run<P: DrcTestProvider>(engine: &DrcEngine, provider: &P) -> Vec<DrcViolation> {
    let mut violations = Vec::new();
    let mut ctx = DrcTestContext::new(engine, &mut violations);
    provider.run(&mut ctx);
    violations
}

fn trace(layer: PcbLayerId) -> DrcItem {
    let mut set = Lset::new();
    set.set(layer);
    DrcItem {
        kicad_type: Some(KicadT::Trace),
        layer: Some(layer),
        layer_set: set,
        on_copper_layer: true,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// connection_width: a dumbbell polygon with a thin neck
// ---------------------------------------------------------------------------

/// Build a dumbbell: two 2mm × 2mm pads joined by a thin `neck`-wide bridge,
/// traced CCW. The narrowest connection is `neck` wide.
fn dumbbell(neck: i32) -> ShapeLineChain {
    let mm = 1_000_000;
    let half = neck / 2;
    // Left pad spans x∈[0,2], right pad x∈[4,6], y∈[0,2]; bridge x∈[2,4] at
    // y∈[1-half, 1+half].
    let pts = [
        Vector2I::new(0, 0),
        Vector2I::new(2 * mm, 0),
        Vector2I::new(2 * mm, mm - half),
        Vector2I::new(4 * mm, mm - half),
        Vector2I::new(4 * mm, 0),
        Vector2I::new(6 * mm, 0),
        Vector2I::new(6 * mm, 2 * mm),
        Vector2I::new(4 * mm, 2 * mm),
        Vector2I::new(4 * mm, mm + half),
        Vector2I::new(2 * mm, mm + half),
        Vector2I::new(2 * mm, 2 * mm),
        Vector2I::new(0, 2 * mm),
    ];
    ShapeLineChain::from_points(&pts, true)
}

#[test]
fn connection_width_detects_thin_neck() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();

    let neck = 100_000; // 0.1 mm neck
    let min_width = 200_000; // require 0.2 mm
    let outline = dumbbell(neck);

    let datasets = vec![NetLayerPolys { outlines: vec![outline] }];

    let confirm = Box::new(move |cand: &kicad_drc::providers::connection_width::NeckCandidate| {
        // Host confirms: copper present, governing min == this pass's min.
        Some(NeckConfirmation {
            item_uuids: vec!["track1".into()],
            constraint_min: cand.min_width,
            constraint_name: "board setup constraints".into(),
            violating_rule: None,
            layer_desc: "(F.Cu)".into(),
        })
    });

    let provider =
        ConnectionWidthProvider::new(datasets, vec![min_width], /*epsilon*/ 0, confirm);
    let v = run(&engine, &provider);

    assert!(!v.is_empty(), "expected a connection-width violation for the 0.1mm neck");
    assert_eq!(v[0].code, DrcCode::ConnectionWidth);
    assert!(
        v[0].error_message().contains("minimum connection width"),
        "{}",
        v[0].error_message()
    );
    assert!(v[0].error_message().contains("(F.Cu)"));
}

#[test]
fn connection_width_wide_neck_ok() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();

    // A wide neck (1.0mm) is not narrower than the 0.2mm requirement.
    let outline = dumbbell(1_000_000);
    let datasets = vec![NetLayerPolys { outlines: vec![outline] }];
    let confirm = Box::new(move |cand: &kicad_drc::providers::connection_width::NeckCandidate| {
        Some(NeckConfirmation {
            item_uuids: vec!["track1".into()],
            constraint_min: cand.min_width,
            constraint_name: "r".into(),
            violating_rule: None,
            layer_desc: "(F.Cu)".into(),
        })
    });
    let provider = ConnectionWidthProvider::new(datasets, vec![200_000], 0, confirm);
    assert!(run(&engine, &provider).is_empty());
}

#[test]
fn connection_width_mismatched_min_not_reported() {
    // The neck is narrow, but the governing constraint's Min differs from the
    // pass min_width → not reported by this pass (the exact-equality gate).
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();
    let outline = dumbbell(100_000);
    let datasets = vec![NetLayerPolys { outlines: vec![outline] }];
    let confirm = Box::new(move |_cand: &kicad_drc::providers::connection_width::NeckCandidate| {
        Some(NeckConfirmation {
            item_uuids: vec!["t".into()],
            constraint_min: 999_999, // != pass min_width
            constraint_name: "r".into(),
            violating_rule: None,
            layer_desc: "(F.Cu)".into(),
        })
    });
    let provider = ConnectionWidthProvider::new(datasets, vec![200_000], 0, confirm);
    assert!(run(&engine, &provider).is_empty());
}

// ---------------------------------------------------------------------------
// track_angle: two segments meeting at an acute angle
// ---------------------------------------------------------------------------

fn engine_track_angle_min(min_deg: i32) -> DrcEngine {
    let mut rule = DrcRule::with_name("angle rule");
    rule.severity = Severity::Error;
    let mut c = kicad_drc::drc_rule::DrcConstraint::new(DrcConstraintType::TrackAngle);
    c.value.set_min(min_deg);
    rule.add_constraint(c);
    let mut engine = DrcEngine::new();
    engine.add_rule(rule);
    engine.compile_rules().unwrap();
    engine
}

#[test]
fn track_angle_acute_corner_flagged() {
    // Two segments meeting at the origin with a 45° turn (well below a 90° min).
    let engine = engine_track_angle_min(90);
    let mm = 1_000_000;

    let tracks = vec![
        AngleTrackInput {
            item: trace(PcbLayerId::FCu),
            uuid: "a".into(),
            layer: PcbLayerId::FCu,
            start: Vector2I::new(0, 0),
            end: Vector2I::new(mm, 0),
            connected: vec![1],
        },
        AngleTrackInput {
            item: trace(PcbLayerId::FCu),
            uuid: "b".into(),
            layer: PcbLayerId::FCu,
            start: Vector2I::new(0, 0),
            end: Vector2I::new(mm, mm), // 45° from the +x axis
            connected: vec![0],
        },
    ];

    let provider = TrackAngleProvider::without_pads(tracks);
    let v = run(&engine, &provider);
    assert!(!v.is_empty(), "expected a track-angle violation for the 45° corner");
    assert_eq!(v[0].code, DrcCode::TrackAngle);
    assert!(v[0].error_message().contains("min angle"));
}

#[test]
fn track_angle_straight_through_ok() {
    // Collinear continuation (180°) is not below a 90° min.
    let engine = engine_track_angle_min(90);
    let mm = 1_000_000;
    let tracks = vec![
        AngleTrackInput {
            item: trace(PcbLayerId::FCu),
            uuid: "a".into(),
            layer: PcbLayerId::FCu,
            start: Vector2I::new(-mm, 0),
            end: Vector2I::new(0, 0),
            connected: vec![1],
        },
        AngleTrackInput {
            item: trace(PcbLayerId::FCu),
            uuid: "b".into(),
            layer: PcbLayerId::FCu,
            start: Vector2I::new(0, 0),
            end: Vector2I::new(mm, 0),
            connected: vec![0],
        },
    ];
    let provider = TrackAngleProvider::without_pads(tracks);
    assert!(run(&engine, &provider).is_empty());
}
