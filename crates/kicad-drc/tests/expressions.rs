//! Ports of `qa/tests/pcbnew/test_libeval_compiler.cpp` (the PCB-expression
//! evaluation suite) plus the parser's value-with-units sub-grammar
//! (`test_drc_stub_length.cpp`).
//!
//! `testEvalExpr` compiles an expression through the PCB compiler/resolver and
//! asserts the numeric (or string) result for a given A/B item pair. Units:
//! `1mm` → 1e6 IU; mils → `pcbIUScale.MilsToIU(n)` = n*25400.

use kicad_drc::drc_rule::DrcConstraintType;
use kicad_drc::drc_rule_condition::DrcRuleCondition;
use kicad_drc::item::{DrcItem, KicadT, ViaKind};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

use kicad_eval::libeval_compiler::{Compiler, Context, Ucode};
use kicad_eval::pcbexpr_units::PcbUnitResolver;

/// Compile `expr` and run it against `(a, b)`, returning the numeric result.
/// Mirrors `testEvalExpr` (the value path).
fn eval_num(expr: &str, a: Option<&DrcItem>, b: Option<&DrcItem>) -> f64 {
    eval_num_on_layer(expr, a, b, PcbLayerId::FCu)
}

fn eval_num_on_layer(
    expr: &str,
    a: Option<&DrcItem>,
    b: Option<&DrcItem>,
    layer: PcbLayerId,
) -> f64 {
    use kicad_drc::pcbexpr::{PcbExprContext, PcbExprResolver};

    let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
    let mut ucode = Ucode::new();
    let mut preflight = Context::new();
    preflight.set_user_data(Box::new(PcbExprContext::new(DrcConstraintType::Null, layer)));
    let resolver = PcbExprResolver;
    assert!(
        compiler.compile(expr, &mut ucode, &mut preflight, &resolver),
        "compile failed for {expr:?}: {:?}",
        compiler.error()
    );

    let mut ctx = Context::new();
    let mut pcb_ctx = PcbExprContext::new(DrcConstraintType::Null, layer);
    pcb_ctx.items[0] = a.cloned().map(std::rc::Rc::new);
    pcb_ctx.items[1] = b.cloned().map(std::rc::Rc::new);
    ctx.set_user_data(Box::new(pcb_ctx));

    ucode.run(&mut ctx).as_double()
}

/// Compile `expr` and return its string result.
fn eval_str(expr: &str, a: Option<&DrcItem>, b: Option<&DrcItem>) -> String {
    use kicad_drc::pcbexpr::{PcbExprContext, PcbExprResolver};

    let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
    let mut ucode = Ucode::new();
    let mut preflight = Context::new();
    preflight.set_user_data(Box::new(PcbExprContext::new(DrcConstraintType::Null, PcbLayerId::FCu)));
    let resolver = PcbExprResolver;
    compiler.compile(expr, &mut ucode, &mut preflight, &resolver);

    let mut ctx = Context::new();
    let mut pcb_ctx = PcbExprContext::new(DrcConstraintType::Null, PcbLayerId::FCu);
    pcb_ctx.items[0] = a.cloned().map(std::rc::Rc::new);
    pcb_ctx.items[1] = b.cloned().map(std::rc::Rc::new);
    ctx.set_user_data(Box::new(pcb_ctx));

    ucode.run(&mut ctx).as_string()
}

fn mils_to_iu(mils: i32) -> f64 {
    (mils * 25400) as f64
}

// ---------------------------------------------------------------------------
// SimpleExpressions (no board items)
// ---------------------------------------------------------------------------

#[test]
fn simple_expressions() {
    // { expression, expectedValue } from test_libeval_compiler.cpp.
    let cases: &[(&str, f64)] = &[
        ("10mm + 20 mm", 30e6),
        ("3*(7+8)", 45.0),
        ("3*7+8", 29.0),
        ("(3*7)+8", 29.0),
        ("1", 1.0),
        ("1.5", 1.5),
        ("1,5", 1.5), // comma decimal
        ("1mm", 1e6),
        ("   1 +     2    ", 3.0),
        ("1.5 + 0.2 + 0.1", 1.8),
        ("3 - 10", -7.0),
        ("1 + 2 + 10 + 1000.05", 1013.05),
        ("1 + 2 - 4 * 20 / 2", -37.0),
        ("(1)", 1.0),
        ("-(1 + (2 - 4)) * 20.8 / 2", 10.4),
        ("+2 - 1", 1.0),
    ];

    for (expr, expected) in cases {
        let got = eval_num(expr, None, None);
        assert!(
            (got - expected).abs() < 1e-6,
            "{expr:?}: expected {expected}, got {got}"
        );
    }
}

#[test]
fn simple_expression_errors() {
    // "10mm + 20)" is a parse error → result 0.0.
    let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
    let mut ucode = Ucode::new();
    let mut preflight = Context::new();
    let resolver = kicad_eval::libeval_compiler::NullResolver;
    let ok = compiler.compile("10mm + 20)", &mut ucode, &mut preflight, &resolver);
    assert!(!ok, "expected a parse error for unbalanced parens");
}

// ---------------------------------------------------------------------------
// IntrospectedProperties (track A / track B)
// ---------------------------------------------------------------------------

/// Build the two-track fixture of `IntrospectedProperties`:
/// trackA on net1, netclass "HV_LINE", width MilsToIU(10);
/// trackB on net2, netclass "otherClass", layer F.Cu, width MilsToIU(20).
fn introspection_fixture() -> (DrcItem, DrcItem) {
    let track_a = DrcItem {
        kicad_type: Some(KicadT::Trace),
        layer: Some(PcbLayerId::FCu),
        net_name: Some("net1".to_string()),
        netclass_names: vec!["HV_LINE".to_string()],
        width: Some(mils_to_iu(10) as i32),
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    };
    let track_b = DrcItem {
        kicad_type: Some(KicadT::Trace),
        layer: Some(PcbLayerId::FCu),
        net_name: Some("net2".to_string()),
        netclass_names: vec!["otherClass".to_string()],
        width: Some(mils_to_iu(20) as i32),
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    };
    (track_a, track_b)
}

#[test]
fn introspected_properties() {
    let (a, b) = introspection_fixture();
    let a = Some(&a);
    let b = Some(&b);

    // A.type == 'Pad' && B.type == 'Pad' && (A.existsOnLayer('F.Cu')) -> 0.0
    assert_eq!(
        eval_num(
            "A.type == 'Pad' && B.type == 'Pad' && (A.existsOnLayer('F.Cu'))",
            a, b
        ),
        0.0
    );

    // A.Width > B.Width -> 0.0  (10mil < 20mil)
    assert_eq!(eval_num("A.Width > B.Width", a, b), 0.0);

    // A.Width + B.Width
    assert_eq!(
        eval_num("A.Width + B.Width", a, b),
        mils_to_iu(10) + mils_to_iu(20)
    );

    // A.Netclass -> "HV_LINE"
    assert_eq!(eval_str("A.Netclass", a, b), "HV_LINE");

    // (A.Netclass == 'HV_LINE') && (B.netclass == 'otherClass') && (B.netclass != 'F.Cu') -> 1.0
    assert_eq!(
        eval_num(
            "(A.Netclass == 'HV_LINE') && (B.netclass == 'otherClass') && (B.netclass != 'F.Cu')",
            a, b
        ),
        1.0
    );

    // A.hasNetclass('HV_LINE') -> 1.0
    assert_eq!(eval_num("A.hasNetclass('HV_LINE')", a, b), 1.0);
    // A.hasNetclass('HV_*') -> 1.0 (wildcard)
    assert_eq!(eval_num("A.hasNetclass('HV_*')", a, b), 1.0);

    // A.type == 'Track' && B.type == 'Track' && A.layer == 'F.Cu' -> 1.0
    assert_eq!(
        eval_num("A.type == 'Track' && B.type == 'Track' && A.layer == 'F.Cu'", a, b),
        1.0
    );
    assert_eq!(
        eval_num("(A.type == 'Track') && (B.type == 'Track') && (A.layer == 'F.Cu')", a, b),
        1.0
    );

    // A.type == 'Via' && A.isMicroVia() -> 0.0
    assert_eq!(eval_num("A.type == 'Via' && A.isMicroVia()", a, b), 0.0);
}

// ---------------------------------------------------------------------------
// Function-library predicates
// ---------------------------------------------------------------------------

#[test]
fn via_predicates() {
    let micro_via = DrcItem {
        kicad_type: Some(KicadT::Via),
        via_kind: Some(ViaKind::Micro),
        layer: Some(PcbLayerId::FCu),
        on_copper_layer: true,
        ..Default::default()
    };
    let through_via = DrcItem {
        kicad_type: Some(KicadT::Via),
        via_kind: Some(ViaKind::Through),
        layer: Some(PcbLayerId::FCu),
        on_copper_layer: true,
        ..Default::default()
    };

    assert_eq!(eval_num("A.isMicroVia()", Some(&micro_via), None), 1.0);
    assert_eq!(eval_num("A.isMicroVia()", Some(&through_via), None), 0.0);
    assert_eq!(eval_num("A.Via_Type == 'Micro'", Some(&micro_via), None), 1.0);
    assert_eq!(eval_num("A.Via_Type != 'Micro'", Some(&through_via), None), 1.0);

    // isPlated(): a via is plated.
    assert_eq!(eval_num("A.isPlated()", Some(&through_via), None), 1.0);
}

#[test]
fn exists_on_layer_uses_layer_set() {
    let mut set = Lset::new();
    set.set(PcbLayerId::FCu);
    set.set(PcbLayerId::In1Cu);
    let item = DrcItem {
        kicad_type: Some(KicadT::Trace),
        layer: Some(PcbLayerId::FCu),
        layer_set: set,
        on_copper_layer: true,
        ..Default::default()
    };

    assert_eq!(eval_num("A.existsOnLayer('F.Cu')", Some(&item), None), 1.0);
    assert_eq!(eval_num("A.existsOnLayer('In1.Cu')", Some(&item), None), 1.0);
    assert_eq!(eval_num("A.existsOnLayer('B.Cu')", Some(&item), None), 0.0);
}

#[test]
fn in_diff_pair_matches_base_name() {
    // A net named "USB_P" is the + side of base "USB".
    let item = DrcItem {
        kicad_type: Some(KicadT::Trace),
        net_name: Some("USB_P".to_string()),
        layer: Some(PcbLayerId::FCu),
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    };
    assert_eq!(eval_num("A.inDiffPair('USB')", Some(&item), None), 1.0);
    assert_eq!(eval_num("A.inDiffPair('OTHER')", Some(&item), None), 0.0);
    assert_eq!(eval_num("A.inDiffPair('USB*')", Some(&item), None), 1.0);
}

// ---------------------------------------------------------------------------
// The 'L' (active layer) operand
// ---------------------------------------------------------------------------

#[test]
fn active_layer_operand() {
    let item = DrcItem {
        kicad_type: Some(KicadT::Trace),
        layer: Some(PcbLayerId::FCu),
        on_copper_layer: true,
        ..Default::default()
    };
    assert_eq!(
        eval_num_on_layer("L == 'F.SilkS'", Some(&item), None, PcbLayerId::FSilkS),
        1.0
    );
    assert_eq!(
        eval_num_on_layer("L == 'B.SilkS'", Some(&item), None, PcbLayerId::FSilkS),
        0.0
    );
}

// ---------------------------------------------------------------------------
// Condition commutativity + teardrop override
// ---------------------------------------------------------------------------

#[test]
fn condition_is_commutative() {
    // A pad and a track; a condition referencing B.Type=='Pad' should match
    // when the engine tries the swapped order.
    let track = DrcItem {
        kicad_type: Some(KicadT::Trace),
        net_name: Some("n".to_string()),
        layer: Some(PcbLayerId::FCu),
        is_connected: true,
        on_copper_layer: true,
        ..Default::default()
    };
    let pad = DrcItem {
        kicad_type: Some(KicadT::Pad),
        layer: Some(PcbLayerId::FCu),
        on_copper_layer: true,
        ..Default::default()
    };

    let mut cond = DrcRuleCondition::new("A.Type == 'Pad' && B.Type == 'Track'");
    cond.compile().unwrap();

    // (track, pad) fails directly but the commutative retry (pad, track) passes.
    assert!(cond.evaluate_for(
        Some(&track),
        Some(&pad),
        DrcConstraintType::Clearance,
        PcbLayerId::FCu,
        None
    ));
}

#[test]
fn teardrop_zone_reports_as_track() {
    let teardrop = DrcItem {
        kicad_type: Some(KicadT::Zone),
        is_teardrop: true,
        layer: Some(PcbLayerId::FCu),
        on_copper_layer: true,
        ..Default::default()
    };

    let mut cond = DrcRuleCondition::new("A.Type == 'Track'");
    cond.compile().unwrap();
    assert!(cond.evaluate_for(
        Some(&teardrop),
        None,
        DrcConstraintType::Clearance,
        PcbLayerId::FCu,
        None
    ));
}

#[test]
fn var_type_for_unknown_property_is_parse_error() {
    // A property the model doesn't expose compiles with a pending diagnostic.
    let mut cond = DrcRuleCondition::new("A.NonexistentProperty == 5");
    let res = cond.compile();
    assert!(res.is_err(), "expected an Unrecognized property diagnostic");
}
