//! Parser unit tests, including the two `DRC_RULES_PARSER` cases ported from
//! `qa/tests/pcbnew/drc/test_drc_stub_length.cpp` (lines 547-618).

use kicad_drc::drc_rule::{ConstraintOption, DrcConstraintType, Severity, ZoneConnection};
use kicad_drc::drc_rule_parser::{DrcRulesParser, Reporter};
use kicad_drc::drc_rule::{
    DRC_DISALLOW_BLIND_VIAS, DRC_DISALLOW_BURIED_VIAS, DRC_DISALLOW_MICRO_VIAS,
    DRC_DISALLOW_THROUGH_VIAS,
};

fn parse(src: &str) -> (Vec<kicad_drc::drc_rule::DrcRule>, Reporter) {
    let mut parser = DrcRulesParser::new(src, "test");
    let mut reporter = Reporter::default();
    let rules = parser.parse(&mut reporter).expect("parse should not throw");
    (rules, reporter)
}

/// `test_drc_stub_length.cpp::StubLengthAcceptsTimeDomainUnits`.
#[test]
fn stub_length_accepts_time_domain_units() {
    let src = r#"
(version 1)
(rule "StubBudgetTime"
    (condition "A.NetClass == 'Default'")
    (constraint stub_length (max 100ps)))
"#;
    let (rules, reporter) = parse(src);

    assert!(!reporter.has_error(), "unexpected errors: {:?}", reporter.messages);
    assert_eq!(rules.len(), 1);

    let c = rules[0]
        .find_constraint(DrcConstraintType::NetChainStubLength)
        .expect("expected a stub_length constraint");

    assert!(c.get_option(ConstraintOption::TimeDomain), "TIME_DOMAIN should be set");
    assert!(!c.get_option(ConstraintOption::SpaceDomain), "SPACE_DOMAIN should not be set");

    // 1 ps = 1e6 internal time units (attoseconds): 100ps -> 100 * 1e6.
    assert_eq!(c.value.max(), 100 * 1_000_000);
}

/// `test_drc_stub_length.cpp::ReturnPathDoesNotCarryTimeDomainOption`.
#[test]
fn return_path_does_not_carry_time_domain_option() {
    let src = r#"
(version 1)
(rule "GoodReturnPath"
    (condition "A.NetClass == 'Default'")
    (constraint return_path (layer "B.Cu")))
"#;
    let (rules, reporter) = parse(src);

    assert!(!reporter.has_error(), "unexpected errors: {:?}", reporter.messages);
    assert_eq!(rules.len(), 1);

    let c = rules[0]
        .find_constraint(DrcConstraintType::NetChainReturnPath)
        .expect("expected a return_path constraint");

    assert!(!c.get_option(ConstraintOption::TimeDomain), "return_path is space-domain");
    assert_eq!(c.reference_layer, "B.Cu");
}

#[test]
fn clearance_min_value_in_iu() {
    let (rules, reporter) = parse("(version 1)(rule r (constraint clearance (min 0.2mm)))");
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::Clearance).unwrap();
    assert_eq!(c.value.min(), 200_000); // 0.2 mm
}

#[test]
fn via_min_opt_max() {
    let src = "(version 1)(rule r (constraint via_diameter (min 0.5mm)(opt 0.6mm)(max 0.8mm)))";
    let (rules, reporter) = parse(src);
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::ViaDiameter).unwrap();
    assert_eq!(c.value.min(), 500_000);
    assert_eq!(c.value.opt(), 600_000);
    assert_eq!(c.value.max(), 800_000);
}

#[test]
fn track_angle_is_unitless() {
    // track_angle is a unitless constraint: the value is parsed by the
    // unit-less resolver, so a bare number is the canonical form.
    let (rules, reporter) = parse("(version 1)(rule r (constraint track_angle (min 45)))");
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::TrackAngle).unwrap();
    assert_eq!(c.value.min(), 45);
}

#[test]
fn via_count_is_unitless() {
    let (rules, reporter) = parse("(version 1)(rule r (constraint via_count (max 10)))");
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::ViaCount).unwrap();
    assert_eq!(c.value.max(), 10);
}

#[test]
fn disallow_via_sets_all_via_flags() {
    let (rules, reporter) = parse("(version 1)(rule r (constraint disallow via))");
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::Disallow).unwrap();
    let expected = DRC_DISALLOW_THROUGH_VIAS
        | DRC_DISALLOW_BLIND_VIAS
        | DRC_DISALLOW_BURIED_VIAS
        | DRC_DISALLOW_MICRO_VIAS;
    assert_eq!(c.disallow_flags, expected);
}

#[test]
fn disallow_multiple_tokens() {
    let (rules, reporter) = parse("(version 1)(rule r (constraint disallow track pad zone))");
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::Disallow).unwrap();
    assert!(c.disallow_flags & kicad_drc::drc_rule::DRC_DISALLOW_TRACKS != 0);
    assert!(c.disallow_flags & kicad_drc::drc_rule::DRC_DISALLOW_PADS != 0);
    assert!(c.disallow_flags & kicad_drc::drc_rule::DRC_DISALLOW_ZONES != 0);
}

#[test]
fn zone_connection_solid() {
    let (rules, reporter) = parse("(version 1)(rule r (constraint zone_connection solid))");
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::ZoneConnection).unwrap();
    assert_eq!(c.zone_connection, ZoneConnection::Full);
}

#[test]
fn min_resolved_spokes_bare_number() {
    // `min_resolved_spokes` takes a bare number (no min/opt/max structure),
    // per parseConstraint in drc_rule_parser.cpp.
    let (rules, reporter) = parse("(version 1)(rule r (constraint min_resolved_spokes 3))");
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::MinResolvedSpokes).unwrap();
    assert_eq!(c.value.min(), 3);
}

#[test]
fn skew_within_diff_pairs_option() {
    let src = "(version 1)(rule r (constraint skew (max 1mm)(within_diff_pairs)))";
    let (rules, reporter) = parse(src);
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::Skew).unwrap();
    assert!(c.get_option(ConstraintOption::SkewWithinDiffPairs));
    assert_eq!(c.value.max(), 1_000_000);
}

#[test]
fn severity_override() {
    let src = "(version 1)(rule r (constraint clearance (min 1mm)) (severity warning))";
    let (rules, _) = parse(src);
    assert_eq!(rules[0].severity, Severity::Warning);
}

#[test]
fn layer_outer_and_inner() {
    let (rules, reporter) = parse("(version 1)(rule r (layer outer) (constraint clearance (min 1mm)))");
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    assert_eq!(rules[0].layer_source, "outer");

    let (rules2, reporter2) =
        parse("(version 1)(rule r (layer inner) (constraint clearance (min 1mm)))");
    assert!(!reporter2.has_error(), "{:?}", reporter2.messages);
    assert_eq!(rules2[0].layer_source, "inner");
}

#[test]
fn assertion_constraint_stores_expression() {
    let src = r#"(version 1)(rule r (constraint assertion "A.Orientation == 0"))"#;
    let (rules, reporter) = parse(src);
    assert!(!reporter.has_error(), "{:?}", reporter.messages);
    let c = rules[0].find_constraint(DrcConstraintType::Assertion).unwrap();
    assert!(c.test.is_some());
    assert_eq!(c.test.as_ref().unwrap().expression(), "A.Orientation == 0");
}

#[test]
fn deprecated_keyword_rewrites_with_warning() {
    let src = "(version 1)(rule r (constraint mechanical_clearance (min 1mm)))";
    let (rules, reporter) = parse(src);
    // Rewritten to physical_clearance, with a deprecation warning.
    assert!(rules[0].find_constraint(DrcConstraintType::PhysicalClearance).is_some());
    assert!(reporter.messages.iter().any(|(s, m)| *s == Severity::Warning
        && m.contains("mechanical_clearance")));
}

#[test]
fn missing_version_is_reported() {
    let (_rules, reporter) = parse("(rule r (constraint clearance (min 1mm)))");
    assert!(reporter
        .messages
        .iter()
        .any(|(_, m)| m.contains("Missing version statement")));
}
