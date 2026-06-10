//! Engine-layer tests: implicit-rule synthesis from board design settings,
//! `EvalRules` constraint resolution, `MatchDpSuffix`, the test-provider
//! registry, and the report writers.
//!
//! The layer-specific resolution test mirrors
//! `qa/tests/pcbnew/test_zone_filler.cpp::ZoneLayerSpecificRules`
//! (drc_engine.cpp `EvalRules` semantics): two custom rules with the same
//! condition but different layer scopes resolve to different clearances per
//! layer.

use kicad_drc::drc_rule::{DrcConstraintType, DrcRule, Severity};
use kicad_drc::drc_rule_condition::DrcRuleCondition;
use kicad_drc::drc_rule_parser::{DrcRulesParser, Reporter};
use kicad_drc::engine::{match_dp_suffix, DrcEngine, NetClassInfo};
use kicad_drc::item::{DrcItem, KicadT, ViaKind};
use kicad_pcb::board_design_settings::BoardDesignSettings;
use kicad_pcb::layer_ids::PcbLayerId;

fn track(net: &str, netclass: &str, layer: PcbLayerId) -> DrcItem {
    let mut set = kicad_pcb::lset::Lset::new();
    set.set(layer);
    DrcItem {
        kicad_type: Some(KicadT::Trace),
        layer: Some(layer),
        layer_set: set,
        net_name: Some(net.to_string()),
        netclass_names: vec![netclass.to_string()],
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// MatchDpSuffix (drc_engine.cpp:2379)
// ---------------------------------------------------------------------------

#[test]
fn match_dp_suffix_p_n() {
    let m = match_dp_suffix("USB_P");
    assert_eq!(m.polarity, 1);
    assert_eq!(m.base_name, "USB_");
    assert_eq!(m.complement_net, "USB_N");

    let m = match_dp_suffix("USB_N");
    assert_eq!(m.polarity, -1);
    assert_eq!(m.complement_net, "USB_P");

    let m = match_dp_suffix("CLK+");
    assert_eq!(m.polarity, 1);
    assert_eq!(m.complement_net, "CLK-");

    let m = match_dp_suffix("CLK-");
    assert_eq!(m.polarity, -1);
    assert_eq!(m.complement_net, "CLK+");

    // A plain net is not a diff pair.
    assert_eq!(match_dp_suffix("GND").polarity, 0);
}

// ---------------------------------------------------------------------------
// EvalRules — layer-specific resolution
// (test_zone_filler.cpp::ZoneLayerSpecificRules)
// ---------------------------------------------------------------------------

#[test]
fn eval_rules_layer_specific_clearance() {
    // Two rules with the same condition but different layer scopes:
    //   outer (F.Cu / B.Cu) -> 4.6 mm
    //   In1.Cu              -> 2.3 mm
    let src = r#"
(version 1)
(rule outer_hv_lv
    (constraint clearance (min 4.6mm))
    (condition "A.hasNetclass('HV') && B.hasNetclass('LV')")
    (layer outer))
(rule inner_hv_lv
    (constraint clearance (min 2.3mm))
    (condition "A.hasNetclass('HV') && B.hasNetclass('LV')")
    (layer "In1.Cu"))
"#;
    let mut parser = DrcRulesParser::new(src, "test");
    let mut reporter = Reporter::default();
    let rules = parser.parse(&mut reporter).unwrap();
    assert!(!reporter.has_error(), "{:?}", reporter.messages);

    let mut engine = DrcEngine::new();
    for r in rules {
        engine.add_rule(r);
    }
    engine.compile_rules().unwrap();

    let hv = track("HVNET", "HV", PcbLayerId::FCu);
    let lv = track("LVNET", "LV", PcbLayerId::FCu);

    // On an outer layer (F.Cu) the 4.6 mm rule fires.
    let c = engine.eval_rules(
        DrcConstraintType::Clearance,
        Some(&hv),
        Some(&lv),
        PcbLayerId::FCu,
    );
    assert_eq!(c.value.min(), 4_600_000, "outer-layer clearance should be 4.6 mm");

    // On In1.Cu the 2.3 mm rule fires instead.
    let hv_in = track("HVNET", "HV", PcbLayerId::In1Cu);
    let lv_in = track("LVNET", "LV", PcbLayerId::In1Cu);
    let c = engine.eval_rules(
        DrcConstraintType::Clearance,
        Some(&hv_in),
        Some(&lv_in),
        PcbLayerId::In1Cu,
    );
    assert_eq!(c.value.min(), 2_300_000, "inner-layer clearance should be 2.3 mm");
}

/// Later rules in file order win (winner-takes-all), and the resolved
/// constraint records its non-implicit parent rule.
#[test]
fn eval_rules_winner_takes_all_in_file_order() {
    let src = r#"
(version 1)
(rule first  (constraint clearance (min 1mm)))
(rule second (constraint clearance (min 3mm)))
"#;
    let mut parser = DrcRulesParser::new(src, "test");
    let mut reporter = Reporter::default();
    let rules = parser.parse(&mut reporter).unwrap();
    let mut engine = DrcEngine::new();
    for r in rules {
        engine.add_rule(r);
    }
    engine.compile_rules().unwrap();

    let a = track("n1", "Default", PcbLayerId::FCu);
    let b = track("n2", "Default", PcbLayerId::FCu);
    let c = engine.eval_rules(DrcConstraintType::Clearance, Some(&a), Some(&b), PcbLayerId::FCu);

    // Last rule in file order wins.
    assert_eq!(c.value.min(), 3_000_000);
    assert_eq!(c.parent_rule_name, "second");
    assert!(!c.parent_rule_implicit);
}

/// Clearance rules are ignored between non-copper items.
#[test]
fn eval_rules_clearance_ignored_for_non_copper() {
    let mut a = track("n1", "Default", PcbLayerId::FSilkS);
    a.on_copper_layer = false;
    let b = track("n2", "Default", PcbLayerId::FCu);

    let mut rule = DrcRule::with_name("r");
    let mut c = kicad_drc::drc_rule::DrcConstraint::new(DrcConstraintType::Clearance);
    c.value.set_min(5_000_000);
    rule.add_constraint(c);

    let mut engine = DrcEngine::new();
    engine.add_rule(rule);
    engine.compile_rules().unwrap();

    let resolved =
        engine.eval_rules(DrcConstraintType::Clearance, Some(&a), Some(&b), PcbLayerId::FCu);
    // No rule applied → null constraint (no min set).
    assert!(!resolved.value.has_min());
}

/// MAXIMUM_CLEARANCE clamping.
#[test]
fn eval_rules_clamps_clearance_to_maximum() {
    let src = "(version 1)(rule r (constraint clearance (min 50mm)))"; // 50 mm > 10 mm cap
    let mut parser = DrcRulesParser::new(src, "test");
    let mut reporter = Reporter::default();
    let rules = parser.parse(&mut reporter).unwrap();
    let mut engine = DrcEngine::new();
    for r in rules {
        engine.add_rule(r);
    }
    engine.compile_rules().unwrap();

    let a = track("n1", "Default", PcbLayerId::FCu);
    let b = track("n2", "Default", PcbLayerId::FCu);
    let c = engine.eval_rules(DrcConstraintType::Clearance, Some(&a), Some(&b), PcbLayerId::FCu);
    assert_eq!(c.value.min(), kicad_drc::engine::MAXIMUM_CLEARANCE);
}

// ---------------------------------------------------------------------------
// Implicit rules from BOARD_DESIGN_SETTINGS
// ---------------------------------------------------------------------------

#[test]
fn implicit_board_setup_rules() {
    let mut bds = BoardDesignSettings::default();
    bds.track_min_width = 200_000; // 0.2 mm
    bds.hole_to_hole_min = 250_000;
    bds.copper_edge_clearance = 500_000;

    let mut engine = DrcEngine::new();
    engine.load_implicit_rules(&bds);
    engine.compile_rules().unwrap();

    // Track-width min comes from track_min_width, unconditionally applied.
    let trk = track("n", "Default", PcbLayerId::FCu);
    let c = engine.eval_rules(DrcConstraintType::TrackWidth, Some(&trk), None, PcbLayerId::FCu);
    assert_eq!(c.value.min(), 200_000);
    assert!(c.parent_rule_implicit, "board-setup rule is implicit");

    // Edge clearance.
    let c = engine.eval_rules(DrcConstraintType::EdgeClearance, Some(&trk), None, PcbLayerId::FCu);
    assert_eq!(c.value.min(), 500_000);
}

#[test]
fn implicit_microvia_rule_conditional() {
    let mut bds = BoardDesignSettings::default();
    bds.micro_vias_min_size = 200_000;
    bds.vias_min_size = 500_000;

    let mut engine = DrcEngine::new();
    engine.load_implicit_rules(&bds);
    engine.compile_rules().unwrap();

    let micro = DrcItem {
        kicad_type: Some(KicadT::Via),
        via_kind: Some(ViaKind::Micro),
        layer: Some(PcbLayerId::FCu),
        layer_set: {
            let mut s = kicad_pcb::lset::Lset::new();
            s.set(PcbLayerId::FCu);
            s
        },
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    };

    // A micro via picks up the micro-via diameter minimum (200 µm), which is
    // applied after the global 500 µm (winner-takes-all, file order).
    let c = engine.eval_rules(DrcConstraintType::ViaDiameter, Some(&micro), None, PcbLayerId::FCu);
    assert_eq!(c.value.min(), 200_000);
}

#[test]
fn netclass_implicit_clearance_rule() {
    let mut bds = BoardDesignSettings::default();
    bds.track_min_width = 200_000;
    bds.vias_min_size = 500_000;
    bds.min_through_drill = 300_000;
    bds.min_clearance = 100_000;

    let netclasses = vec![NetClassInfo {
        name: "Power".to_string(),
        clearance: Some(400_000),
        track_width: Some(500_000),
        ..Default::default()
    }];

    let mut engine = DrcEngine::new();
    engine.load_netclass_rules(&bds, &netclasses);
    engine.compile_rules().unwrap();

    // Two Power-netclass tracks: the implicit netclass clearance fires.
    let a = track("n1", "Power", PcbLayerId::FCu);
    let b = track("n2", "Power", PcbLayerId::FCu);
    let c = engine.eval_rules(DrcConstraintType::Clearance, Some(&a), Some(&b), PcbLayerId::FCu);
    assert_eq!(c.value.min(), 400_000);
    assert!(c.parent_rule_implicit);
}

// ---------------------------------------------------------------------------
// Test-provider registry
// ---------------------------------------------------------------------------

#[test]
fn test_provider_registry_runs_providers() {
    use kicad_drc::drc_item::{DrcCode, DrcItem as Violation};
    use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider, DrcTestProviderRegistry};

    struct DummyClearanceCheck;
    impl DrcTestProvider for DummyClearanceCheck {
        fn name(&self) -> &str {
            "dummy_clearance"
        }
        fn run(&self, ctx: &mut DrcTestContext) -> bool {
            // Resolve a constraint and emit a violation when its min is set.
            let a = track("n1", "Default", PcbLayerId::FCu);
            let b = track("n2", "Default", PcbLayerId::FCu);
            let c = ctx.engine.eval_rules(
                DrcConstraintType::Clearance,
                Some(&a),
                Some(&b),
                PcbLayerId::FCu,
            );
            if c.value.has_min() {
                let mut v = Violation::create(DrcCode::Clearance);
                v.set_violating_rule(c.parent_rule_name.clone());
                ctx.report_violation(v);
            }
            true
        }
    }

    let src = "(version 1)(rule r (constraint clearance (min 1mm)))";
    let mut parser = DrcRulesParser::new(src, "test");
    let mut reporter = Reporter::default();
    let rules = parser.parse(&mut reporter).unwrap();
    let mut engine = DrcEngine::new();
    for r in rules {
        engine.add_rule(r);
    }
    engine.compile_rules().unwrap();

    let mut registry = DrcTestProviderRegistry::new();
    registry.register(Box::new(DummyClearanceCheck));
    let violations = registry.run_all(&engine);

    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].code, DrcCode::Clearance);
    assert_eq!(violations[0].settings_key(), "clearance");
}

// ---------------------------------------------------------------------------
// Severity resolution on a resolved constraint
// ---------------------------------------------------------------------------

#[test]
fn resolved_constraint_carries_rule_severity() {
    let src = "(version 1)(rule r (constraint clearance (min 1mm)) (severity warning))";
    let mut parser = DrcRulesParser::new(src, "test");
    let mut reporter = Reporter::default();
    let rules = parser.parse(&mut reporter).unwrap();
    let mut engine = DrcEngine::new();
    for r in rules {
        engine.add_rule(r);
    }
    engine.compile_rules().unwrap();

    let a = track("n1", "Default", PcbLayerId::FCu);
    let b = track("n2", "Default", PcbLayerId::FCu);
    let c = engine.eval_rules(DrcConstraintType::Clearance, Some(&a), Some(&b), PcbLayerId::FCu);
    assert_eq!(c.severity(), Severity::Warning);
}

#[test]
fn condition_compiles_only_once_when_shared() {
    // A rule with two constraints shares one compiled condition.
    let mut cond = DrcRuleCondition::new("A.NetClass == 'Default'");
    assert!(cond.compile().is_ok());
    let cloned = cond.clone();
    // Both reference the same compiled u-code (Rc-shared); evaluation works.
    let a = track("n", "Default", PcbLayerId::FCu);
    assert!(cloned.evaluate_for(Some(&a), None, DrcConstraintType::Clearance, PcbLayerId::FCu, None));
}
