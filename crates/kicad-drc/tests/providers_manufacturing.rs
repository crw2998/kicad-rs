//! Tests for the wave-2 manufacturing-group DRC providers.
//!
//! These exercise each provider against a `DrcEngine` carrying explicit
//! constraints, asserting the emitted `DrcItem` codes, messages and item
//! lists. They mirror the intent of the C++ qa DRC tests for these codes
//! (`qa/tests/pcbnew/drc/`): track/segment/angle/width/diameter/hole/annular
//! min-max enforcement, text dims/mirroring, the disabled-layer and
//! courtyard/silk decision logic. Where a C++ qa fixture board is the natural
//! oracle it is cited in the test; the count-level oracle comparison against
//! `kicad-cli` lives in the report.

use kicad_drc::drc_item::{DrcCode, DrcItem as DrcViolation};
use kicad_drc::drc_rule::{DrcConstraintType, DrcRule, Severity};
use kicad_drc::engine::DrcEngine;
use kicad_drc::item::{DrcItem, KicadT, PadKind, ViaKind};
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

use kicad_drc::providers::annular_width::{
    AnnularWidthProvider, PadAnnularInput, PadLayerInput, ViaAnnularInput, ViaLayerInput,
};
use kicad_drc::providers::courtyard_clearance::{
    CourtyardClearanceProvider, FootprintCourtyard, HoleInCourtyardResult, OverlapResult,
};
use kicad_drc::providers::hole_size::{HoleSizeProvider, PadHoleInput, ViaHoleInput};
use kicad_drc::providers::misc::{DisabledLayerItemInput, MiscProvider};
use kicad_drc::providers::text_dims::{TextDimsProvider, TextInput};
use kicad_drc::providers::text_mirroring::{TextMirrorInput, TextMirroringProvider};
use kicad_drc::providers::track_segment_length::{SegmentInput, TrackSegmentLengthProvider};
use kicad_drc::providers::track_width::{TrackInput, TrackWidthProvider};
use kicad_drc::providers::via_diameter::{ViaDiameterProvider, ViaInput};

use kicad_math::vector2d::Vector2I;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// Build an engine with a single explicit rule carrying one min/opt/max
/// constraint of the given type, condition-free (matches everything).
fn engine_with_minmax(
    ct: DrcConstraintType,
    min: Option<i32>,
    max: Option<i32>,
    severity: Severity,
) -> DrcEngine {
    let mut rule = DrcRule::with_name("test rule");
    rule.severity = severity;
    let mut c = kicad_drc::drc_rule::DrcConstraint::new(ct);
    if let Some(m) = min {
        c.value.set_min(m);
    }
    if let Some(m) = max {
        c.value.set_max(m);
    }
    rule.add_constraint(c);

    let mut engine = DrcEngine::new();
    engine.add_rule(rule);
    engine.compile_rules().unwrap();
    engine
}

fn run<P: DrcTestProvider>(engine: &DrcEngine, provider: &P) -> Vec<DrcViolation> {
    let mut violations = Vec::new();
    let mut ctx = DrcTestContext::new(engine, &mut violations);
    provider.run(&mut ctx);
    violations
}

fn copper_item(kind: KicadT, layer: PcbLayerId) -> DrcItem {
    let mut set = Lset::new();
    set.set(layer);
    DrcItem {
        kicad_type: Some(kind),
        layer: Some(layer),
        layer_set: set,
        on_copper_layer: true,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// track_width
// ---------------------------------------------------------------------------

#[test]
fn track_width_min_violation() {
    let engine =
        engine_with_minmax(DrcConstraintType::TrackWidth, Some(150_000), None, Severity::Error);
    let tracks = vec![TrackInput {
        item: copper_item(KicadT::Trace, PcbLayerId::FCu),
        uuid: "t1".into(),
        layer: PcbLayerId::FCu,
        width: 100_000, // below min
    }];
    let v = run(&engine, &TrackWidthProvider::new(tracks));
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::TrackWidth);
    assert!(v[0].error_message().contains("min width 0.1500 mm"), "{}", v[0].error_message());
    assert!(v[0].error_message().contains("actual 0.1000 mm"));
    assert_eq!(v[0].ids, vec!["t1".to_string()]);
}

#[test]
fn track_width_max_violation() {
    let engine =
        engine_with_minmax(DrcConstraintType::TrackWidth, None, Some(200_000), Severity::Error);
    let tracks = vec![TrackInput {
        item: copper_item(KicadT::Trace, PcbLayerId::FCu),
        uuid: "t1".into(),
        layer: PcbLayerId::FCu,
        width: 300_000,
    }];
    let v = run(&engine, &TrackWidthProvider::new(tracks));
    assert_eq!(v.len(), 1);
    assert!(v[0].error_message().contains("max width"));
}

#[test]
fn track_width_within_range_ok() {
    let engine = engine_with_minmax(
        DrcConstraintType::TrackWidth,
        Some(100_000),
        Some(300_000),
        Severity::Error,
    );
    let tracks = vec![TrackInput {
        item: copper_item(KicadT::Trace, PcbLayerId::FCu),
        uuid: "t1".into(),
        layer: PcbLayerId::FCu,
        width: 200_000,
    }];
    assert!(run(&engine, &TrackWidthProvider::new(tracks)).is_empty());
}

#[test]
fn track_width_severity_ignore_skips() {
    let engine =
        engine_with_minmax(DrcConstraintType::TrackWidth, Some(150_000), None, Severity::Ignore);
    let tracks = vec![TrackInput {
        item: copper_item(KicadT::Trace, PcbLayerId::FCu),
        uuid: "t1".into(),
        layer: PcbLayerId::FCu,
        width: 100_000,
    }];
    assert!(run(&engine, &TrackWidthProvider::new(tracks)).is_empty());
}

#[test]
fn track_width_no_rule_no_violation() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();
    let tracks = vec![TrackInput {
        item: copper_item(KicadT::Trace, PcbLayerId::FCu),
        uuid: "t1".into(),
        layer: PcbLayerId::FCu,
        width: 1,
    }];
    assert!(run(&engine, &TrackWidthProvider::new(tracks)).is_empty());
}

// ---------------------------------------------------------------------------
// via_diameter
// ---------------------------------------------------------------------------

#[test]
fn via_diameter_min_violation() {
    let engine =
        engine_with_minmax(DrcConstraintType::ViaDiameter, Some(600_000), None, Severity::Error);
    let mut item = copper_item(KicadT::Via, PcbLayerId::FCu);
    item.via_kind = Some(ViaKind::Through);
    let vias = vec![ViaInput { item, uuid: "v1".into(), width: 400_000 }];
    let v = run(&engine, &ViaDiameterProvider::new(vias));
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::ViaDiameter);
    assert!(v[0].error_message().contains("min diameter"));
}

// ---------------------------------------------------------------------------
// track_segment_length
// ---------------------------------------------------------------------------

#[test]
fn segment_length_max_violation() {
    let engine = engine_with_minmax(
        DrcConstraintType::TrackSegmentLength,
        None,
        Some(1_000_000),
        Severity::Error,
    );
    let segs = vec![SegmentInput {
        item: copper_item(KicadT::Trace, PcbLayerId::FCu),
        uuid: "s1".into(),
        layer: PcbLayerId::FCu,
        length: 5_000_000,
    }];
    let v = run(&engine, &TrackSegmentLengthProvider::new(segs));
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::TrackSegmentLength);
    assert!(v[0].error_message().contains("max length"));
}

// ---------------------------------------------------------------------------
// hole_size
// ---------------------------------------------------------------------------

#[test]
fn hole_size_pad_min_violation() {
    let engine =
        engine_with_minmax(DrcConstraintType::HoleSize, Some(300_000), None, Severity::Error);
    let mut item = copper_item(KicadT::Pad, PcbLayerId::FCu);
    item.has_hole = true;
    item.pad_kind = Some(PadKind::Pth);
    let pads = vec![PadHoleInput { item, uuid: "p1".into(), drill_x: 200_000, drill_y: 200_000 }];
    let v = run(&engine, &HoleSizeProvider::new(pads, vec![]));
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::DrillOutOfRange);
    assert!(v[0].error_message().contains("min hole"));
}

#[test]
fn hole_size_zero_minor_drill_skipped() {
    let engine =
        engine_with_minmax(DrcConstraintType::HoleSize, Some(300_000), None, Severity::Error);
    let mut item = copper_item(KicadT::Pad, PcbLayerId::FCu);
    item.has_hole = true;
    let pads = vec![PadHoleInput { item, uuid: "p1".into(), drill_x: 0, drill_y: 200_000 }];
    assert!(run(&engine, &HoleSizeProvider::new(pads, vec![])).is_empty());
}

#[test]
fn hole_size_microvia_uses_microvia_code() {
    let engine =
        engine_with_minmax(DrcConstraintType::HoleSize, Some(150_000), None, Severity::Error);
    let mut item = copper_item(KicadT::Via, PcbLayerId::FCu);
    item.via_kind = Some(ViaKind::Micro);
    item.has_hole = true;
    let vias = vec![ViaHoleInput {
        item,
        uuid: "v1".into(),
        drill: 100_000,
        via_kind: ViaKind::Micro,
    }];
    let v = run(&engine, &HoleSizeProvider::new(vec![], vias));
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::MicroviaDrillOutOfRange);
}

// ---------------------------------------------------------------------------
// annular_width
// ---------------------------------------------------------------------------

#[test]
fn annular_width_via_min_violation() {
    let engine =
        engine_with_minmax(DrcConstraintType::AnnularWidth, Some(150_000), None, Severity::Error);
    let mut item = copper_item(KicadT::Via, PcbLayerId::FCu);
    item.via_kind = Some(ViaKind::Through);
    let via = ViaAnnularInput {
        item,
        uuid: "v1".into(),
        position: Vector2I::new(0, 0),
        drill: 400_000,
        // annulus = (width - drill)/2 = (600k-400k)/2 = 100k < 150k
        layers: vec![ViaLayerInput { layer: PcbLayerId::FCu, width: 600_000 }],
    };
    let v = run(&engine, &AnnularWidthProvider::new(vec![via], vec![]));
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::AnnularWidth);
    assert!(v[0].error_message().contains("min annular width"));
}

#[test]
fn annular_width_pad_fast_path_ok() {
    let engine =
        engine_with_minmax(DrcConstraintType::AnnularWidth, Some(100_000), None, Severity::Error);
    let mut item = copper_item(KicadT::Pad, PcbLayerId::FCu);
    item.has_hole = true;
    item.pad_kind = Some(PadKind::Pth);
    let pad = PadAnnularInput {
        item,
        uuid: "p1".into(),
        position: Vector2I::new(0, 0),
        orientation_deg: 0.0,
        // size 1.0mm, drill 0.5mm -> annulus 0.25mm > 0.1mm min: OK
        layers: vec![PadLayerInput {
            layer: PcbLayerId::FCu,
            zero_offset: true,
            fast_path_eligible: true,
            size_x: 1_000_000,
            size_y: 1_000_000,
            drill_x: 500_000,
            drill_y: 500_000,
            slow_path_points: None,
        }],
    };
    assert!(run(&engine, &AnnularWidthProvider::new(vec![], vec![pad])).is_empty());
}

// ---------------------------------------------------------------------------
// text_dims
// ---------------------------------------------------------------------------

#[test]
fn text_height_min_violation() {
    let engine =
        engine_with_minmax(DrcConstraintType::TextHeight, Some(1_000_000), None, Severity::Error);
    let texts = vec![TextInput {
        item: copper_item(KicadT::Text, PcbLayerId::FSilkS),
        uuid: "x1".into(),
        layer: PcbLayerId::FSilkS,
        visible: true,
        height: 500_000,
        pen_width: 150_000,
        is_outline_font: false,
        outline_font_collapsed: None,
    }];
    let v = run(&engine, &TextDimsProvider::new(texts));
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::TextHeight);
    assert!(v[0].error_message().contains("min height"));
}

#[test]
fn text_thickness_invisible_skipped() {
    let engine = engine_with_minmax(
        DrcConstraintType::TextThickness,
        Some(200_000),
        None,
        Severity::Error,
    );
    let texts = vec![TextInput {
        item: copper_item(KicadT::Text, PcbLayerId::FSilkS),
        uuid: "x1".into(),
        layer: PcbLayerId::FSilkS,
        visible: false,
        height: 1_500_000,
        pen_width: 50_000,
        is_outline_font: false,
        outline_font_collapsed: None,
    }];
    assert!(run(&engine, &TextDimsProvider::new(texts)).is_empty());
}

// ---------------------------------------------------------------------------
// text_mirroring (mirrors test_drc_incorrect_text_mirror.cpp intent)
// ---------------------------------------------------------------------------

#[test]
fn mirrored_text_on_front_flagged() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();
    let texts = vec![
        // mirrored on F.Cu -> violation
        TextMirrorInput {
            uuid: "a".into(),
            layer: PcbLayerId::FCu,
            mirrored: true,
            visible: true,
            layer_enabled: true,
            layer_visible: true,
        },
        // non-mirrored on B.SilkS -> violation
        TextMirrorInput {
            uuid: "b".into(),
            layer: PcbLayerId::BSilkS,
            mirrored: false,
            visible: true,
            layer_enabled: true,
            layer_visible: true,
        },
        // correct: non-mirrored on front -> ok
        TextMirrorInput {
            uuid: "c".into(),
            layer: PcbLayerId::FSilkS,
            mirrored: false,
            visible: true,
            layer_enabled: true,
            layer_visible: true,
        },
    ];
    let v = run(&engine, &TextMirroringProvider::new(texts));
    let codes: Vec<_> = v.iter().map(|x| x.code).collect();
    assert!(codes.contains(&DrcCode::MirroredTextOnFrontLayer));
    assert!(codes.contains(&DrcCode::NonmirroredTextOnBackLayer));
    assert_eq!(v.len(), 2);
}

#[test]
fn text_mirroring_invisible_layer_skipped() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();
    let texts = vec![TextMirrorInput {
        uuid: "a".into(),
        layer: PcbLayerId::FCu,
        mirrored: true,
        visible: true,
        layer_enabled: false, // disabled layer -> skip
        layer_visible: true,
    }];
    assert!(run(&engine, &TextMirroringProvider::new(texts)).is_empty());
}

// ---------------------------------------------------------------------------
// misc: disabled-layer items
// ---------------------------------------------------------------------------

#[test]
fn disabled_layer_item_flagged() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();

    // Enabled layers: F.Cu + B.Cu only (2-layer board). In1.Cu is disabled.
    let enabled = Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::BCu]);

    let mut set = Lset::new();
    set.set(PcbLayerId::In1Cu);
    let item = DrcItem {
        kicad_type: Some(KicadT::Trace),
        layer: Some(PcbLayerId::In1Cu),
        layer_set: set,
        on_copper_layer: true,
        ..Default::default()
    };

    let inputs = vec![DisabledLayerItemInput {
        item,
        uuid: "t1".into(),
        layer: Some(PcbLayerId::In1Cu),
        via_layer_pair: None,
        layer_set: set,
        layer_name: |_| "In1.Cu".to_string(),
    }];

    let provider = MiscProvider::new(inputs, enabled, vec![], vec![]);
    let v = run(&engine, &provider);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::DisabledLayerItem);
    assert!(v[0].error_message().contains("In1.Cu"));
}

#[test]
fn disabled_layer_th_pad_not_flagged() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();
    let enabled = Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::BCu]);

    let mut set = Lset::new();
    set.set(PcbLayerId::In1Cu);
    let mut item = DrcItem {
        kicad_type: Some(KicadT::Pad),
        layer: Some(PcbLayerId::In1Cu),
        layer_set: set,
        on_copper_layer: true,
        ..Default::default()
    };
    item.pad_kind = Some(PadKind::Pth); // PTH pierces all -> not flagged

    let inputs = vec![DisabledLayerItemInput {
        item,
        uuid: "p1".into(),
        layer: Some(PcbLayerId::In1Cu),
        via_layer_pair: None,
        layer_set: set,
        layer_name: |_| "In1.Cu".to_string(),
    }];
    let provider = MiscProvider::new(inputs, enabled, vec![], vec![]);
    assert!(run(&engine, &provider).is_empty());
}

// ---------------------------------------------------------------------------
// courtyard_clearance: missing/malformed/overlap decision logic
// ---------------------------------------------------------------------------

#[test]
fn courtyard_missing_flagged() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();

    let fp = FootprintCourtyard {
        item: copper_item(KicadT::Footprint, PcbLayerId::FCu),
        uuid: "fp1".into(),
        front_outline_count: 0,
        back_outline_count: 0,
        malformed: false,
        allow_missing: false,
        malformed_errors: vec![],
    };
    let provider = CourtyardClearanceProvider::new(vec![fp], vec![], vec![]);
    let v = run(&engine, &provider);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::MissingCourtyard);
}

#[test]
fn courtyard_missing_allowed_skipped() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();
    let fp = FootprintCourtyard {
        item: copper_item(KicadT::Footprint, PcbLayerId::FCu),
        uuid: "fp1".into(),
        front_outline_count: 0,
        back_outline_count: 0,
        malformed: false,
        allow_missing: true,
        malformed_errors: vec![],
    };
    let provider = CourtyardClearanceProvider::new(vec![fp], vec![], vec![]);
    assert!(run(&engine, &provider).is_empty());
}

#[test]
fn courtyard_overlap_flagged_with_clearance_message() {
    // COURTYARD_CLEARANCE min 0.2mm; collision actual 0.05mm.
    let engine = engine_with_minmax(
        DrcConstraintType::CourtyardClearance,
        Some(200_000),
        None,
        Severity::Error,
    );

    let fps = vec![
        FootprintCourtyard {
            item: copper_item(KicadT::Footprint, PcbLayerId::FCu),
            uuid: "fpA".into(),
            front_outline_count: 1,
            back_outline_count: 0,
            malformed: false,
            allow_missing: false,
            malformed_errors: vec![],
        },
        FootprintCourtyard {
            item: copper_item(KicadT::Footprint, PcbLayerId::FCu),
            uuid: "fpB".into(),
            front_outline_count: 1,
            back_outline_count: 0,
            malformed: false,
            allow_missing: false,
            malformed_errors: vec![],
        },
    ];
    let overlaps = vec![OverlapResult {
        fp_a: 0,
        fp_b: 1,
        copper_layer: PcbLayerId::FCu,
        collides: true,
        actual: 50_000,
    }];
    let provider = CourtyardClearanceProvider::new(fps, overlaps, vec![]);
    let v = run(&engine, &provider);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::OverlappingFootprints);
    assert!(v[0].error_message().contains("clearance 0.2000 mm"));
    assert_eq!(v[0].ids, vec!["fpA".to_string(), "fpB".to_string()]);
}

#[test]
fn courtyard_pth_in_courtyard_flagged() {
    let mut engine = DrcEngine::new();
    engine.compile_rules().unwrap();
    let fp = FootprintCourtyard {
        item: copper_item(KicadT::Footprint, PcbLayerId::FCu),
        uuid: "fp1".into(),
        front_outline_count: 1,
        back_outline_count: 0,
        malformed: false,
        allow_missing: false,
        malformed_errors: vec![],
    };
    let holes = vec![HoleInCourtyardResult {
        pad_uuid: "padX".into(),
        footprint_uuid: "fp1".into(),
        code: DrcCode::PthInCourtyard,
        layer: PcbLayerId::FCrtYd,
    }];
    let provider = CourtyardClearanceProvider::new(vec![fp], vec![], holes);
    let v = run(&engine, &provider);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].code, DrcCode::PthInCourtyard);
    assert_eq!(v[0].ids, vec!["padX".to_string(), "fp1".to_string()]);
}
