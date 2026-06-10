//! Port of `qa/tests/pcbnew/test_libeval_compiler.cpp` (suites
//! `SimpleExpressions`, `IntrospectedProperties`, `InNetChainClassWildcard`),
//! plus additional table-driven coverage of tokenizer/parser/VM semantics.
//!
//! The C++ test uses real `BOARD`/`PCB_TRACK` objects through the pcbnew
//! property system; here an equivalent in-memory `TestResolver`/`BoardData`
//! pair stands in for them.

use std::any::Any;
use std::rc::Rc;

use kicad_eval::{
    wild_compare_string, CompilationStage, Compiler, Context, FuncCallRef, PcbUnitResolver,
    Resolver, Ucode, Value, VarRef, VarType,
};

// ---------------------------------------------------------------------------
// Test scaffolding: a stand-in for the pcbnew BOARD introspection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct TestItem {
    type_name: String,
    width: f64,
    netclass: String,
    layer: String,
    is_micro_via: bool,
    /// `Some(class)` if the item's net chain has a chain-class assigned.
    net_chain_class: Option<String>,
}

/// The per-evaluation data stashed in the `Context` (the equivalent of
/// `PCBEXPR_CONTEXT::SetItems`).
#[derive(Debug, Clone, Default)]
struct BoardData {
    items: [Option<TestItem>; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Prop {
    Object, // bare item ref (method-call target)
    Type,
    Width,
    Netclass,
    Layer,
    ParseError,
}

struct TestVarRef {
    item_index: usize,
    prop: Prop,
}

impl TestVarRef {
    fn item(ctx: &Context, index: usize) -> Option<TestItem> {
        ctx.user_data()
            .and_then(|d| d.downcast_ref::<BoardData>())
            .and_then(|d| d.items[index].clone())
    }
}

impl VarRef for TestVarRef {
    fn var_type(&self) -> VarType {
        match self.prop {
            Prop::Width => VarType::Numeric,
            Prop::ParseError => VarType::ParseError,
            Prop::Object => VarType::Undefined,
            _ => VarType::String,
        }
    }

    fn get_value(&self, ctx: &mut Context) -> Value {
        let Some(item) = Self::item(ctx, self.item_index) else {
            return Value::undefined();
        };

        match self.prop {
            Prop::Type => Value::string(item.type_name),
            Prop::Width => Value::number(item.width),
            Prop::Netclass => Value::string(item.netclass),
            Prop::Layer => Value::string(item.layer),
            Prop::Object | Prop::ParseError => Value::undefined(),
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct TestResolver;

fn vref_index(vref: Option<&dyn VarRef>) -> Option<usize> {
    vref.and_then(|v| v.as_any().downcast_ref::<TestVarRef>()).map(|v| v.item_index)
}

impl Resolver for TestResolver {
    fn create_var_ref(&self, var: &str, field: &str) -> Option<Rc<dyn VarRef>> {
        let item_index = match var {
            "A" => 0,
            "B" => 1,
            _ => return None,
        };

        // Property lookup is case-insensitive in pcbnew.
        let prop = match field.to_lowercase().as_str() {
            "" => Prop::Object,
            "type" => Prop::Type,
            "width" => Prop::Width,
            "netclass" => Prop::Netclass,
            "layer" => Prop::Layer,
            _ => Prop::ParseError,
        };

        Some(Rc::new(TestVarRef { item_index, prop }))
    }

    fn create_func_call(&self, name: &str) -> Option<FuncCallRef> {
        match name {
            "existsOnLayer" => Some(Rc::new(|ctx: &mut Context, vref: Option<&dyn VarRef>| {
                let arg = ctx.pop();
                let pattern = arg.as_string();
                let item = vref_index(vref).and_then(|i| TestVarRef::item(ctx, i));

                let result = matches!(item,
                    Some(item) if !pattern.is_empty()
                        && wild_compare_string(&pattern, &item.layer, false));

                ctx.push(Value::number(if result { 1.0 } else { 0.0 }));
            })),

            "isMicroVia" => Some(Rc::new(|ctx: &mut Context, vref: Option<&dyn VarRef>| {
                let item = vref_index(vref).and_then(|i| TestVarRef::item(ctx, i));
                let result = matches!(item, Some(item) if item.is_micro_via);
                ctx.push(Value::number(if result { 1.0 } else { 0.0 }));
            })),

            "hasNetclass" => Some(Rc::new(|ctx: &mut Context, vref: Option<&dyn VarRef>| {
                let arg = ctx.pop();
                let pattern = arg.as_string();
                let item = vref_index(vref).and_then(|i| TestVarRef::item(ctx, i));

                let result = match item {
                    Some(item) => wild_compare_string(&pattern, &item.netclass, false),
                    None => false,
                };

                ctx.push(Value::number(if result { 1.0 } else { 0.0 }));
            })),

            "inNetChainClass" => Some(Rc::new(|ctx: &mut Context, vref: Option<&dyn VarRef>| {
                let arg = ctx.pop();
                let pattern = arg.as_string();
                let item = vref_index(vref).and_then(|i| TestVarRef::item(ctx, i));

                // A chain with no class assignment must not match any
                // pattern, including the '*' wildcard.
                let result = match item.and_then(|i| i.net_chain_class) {
                    Some(class) => wild_compare_string(&pattern, &class, false),
                    None => false,
                };

                ctx.push(Value::number(if result { 1.0 } else { 0.0 }));
            })),

            "fromTo" => Some(Rc::new(|ctx: &mut Context, _vref: Option<&dyn VarRef>| {
                let _arg_to = ctx.pop();
                let _arg_from = ctx.pop();
                ctx.push(Value::number(0.0));
            })),

            _ => None,
        }
    }
}

const MILS_TO_IU: f64 = 25400.0; // pcbIUScale.MilsToIU( 1 )

fn tracks_a_b() -> BoardData {
    // Mirrors the BOARD set up in IntrospectedProperties: two tracks on
    // F.Cu, widths 10/20 mil, netclasses HV_LINE/otherClass.
    BoardData {
        items: [
            Some(TestItem {
                type_name: "Track".into(),
                width: 10.0 * MILS_TO_IU,
                netclass: "HV_LINE".into(),
                layer: "F.Cu".into(),
                is_micro_via: false,
                net_chain_class: None,
            }),
            Some(TestItem {
                type_name: "Track".into(),
                width: 20.0 * MILS_TO_IU,
                netclass: "otherClass".into(),
                layer: "F.Cu".into(),
                is_micro_via: false,
                net_chain_class: None,
            }),
        ],
    }
}

/// Port of `testEvalExpr()`.
fn test_eval_expr_items(
    expr: &str,
    expected: Value,
    expect_error: bool,
    data: Option<BoardData>,
) -> Compiler {
    let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
    let mut ucode = Ucode::new();
    let mut context = Context::new();
    let mut preflight = Context::new();

    if let Some(d) = data {
        context.set_user_data(Box::new(d));
    }

    let ok = compiler.compile(expr, &mut ucode, &mut preflight, &TestResolver);

    assert_eq!(
        !ok,
        expect_error,
        "expr {expr:?}: unexpected compile status (error: {:?})",
        compiler.error()
    );

    if !ok {
        return compiler;
    }

    let result = ucode.run(&mut context);

    assert!(
        result.equal_to(&expected),
        "expr {expr:?}: got {result:?}, expected {expected:?}\nucode:\n{}",
        ucode.dump()
    );

    if expected.get_type() == VarType::Numeric {
        assert_eq!(result.as_double(), expected.as_double(), "expr {expr:?}");
    } else {
        assert!(
            result.as_string().to_lowercase() == expected.as_string().to_lowercase(),
            "expr {expr:?}: got {:?}, expected {:?}",
            result.as_string(),
            expected.as_string()
        );
    }

    compiler
}

fn test_eval_expr(expr: &str, expected: Value, expect_error: bool) -> Compiler {
    test_eval_expr_items(expr, expected, expect_error, None)
}

// ---------------------------------------------------------------------------
// BOOST_DATA_TEST_CASE( SimpleExpressions )
// ---------------------------------------------------------------------------

#[test]
fn simple_expressions() {
    let num = Value::number;

    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, bool, Value)> = vec![
        ("10mm + 20 mm", false, num(30e6)),
        ("3*(7+8)", false, num((3 * (7 + 8)) as f64)),
        ("3*7+8", false, num((3 * 7 + 8) as f64)),
        ("(3*7)+8", false, num((3 * 7 + 8) as f64)),
        ("10mm + 20)", true, num(0.0)),
        ("1", false, num(1.0)),
        ("1.5", false, num(1.5)),
        ("1,5", false, num(1.5)),
        ("1mm", false, num(1e6)),
        // Any White-space is OK
        ("   1 +     2    ", false, num(3.0)),
        // Decimals are OK in expressions
        ("1.5 + 0.2 + 0.1", false, num(1.8)),
        // Negatives are OK
        ("3 - 10", false, num(-7.0)),
        // Lots of operands
        ("1 + 2 + 10 + 1000.05", false, num(1013.05)),
        // Operator precedence
        ("1 + 2 - 4 * 20 / 2", false, num(-37.0)),
        // Parens
        ("(1)", false, num(1.0)),
        // Parens affect precedence
        ("-(1 + (2 - 4)) * 20.8 / 2", false, num(10.4)),
        // Unary addition is a sign, not a leading operator
        ("+2 - 1", false, num(1.0)),
    ];

    for (expr, expect_error, expected) in cases {
        test_eval_expr(expr, expected, expect_error);
    }
}

// ---------------------------------------------------------------------------
// BOOST_AUTO_TEST_CASE( IntrospectedProperties )
// ---------------------------------------------------------------------------

#[test]
fn introspected_properties() {
    let num = Value::number;

    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, bool, Value)> = vec![
        (
            "A.type == 'Pad' && B.type == 'Pad' && (A.existsOnLayer('F.Cu'))",
            false,
            num(0.0),
        ),
        ("A.Width > B.Width", false, num(0.0)),
        ("A.Width + B.Width", false, num(10.0 * MILS_TO_IU + 20.0 * MILS_TO_IU)),
        ("A.Netclass", false, Value::string("HV_LINE")),
        (
            "(A.Netclass == 'HV_LINE') && (B.netclass == 'otherClass') && (B.netclass != 'F.Cu')",
            false,
            num(1.0),
        ),
        ("A.Netclass + 1.0", false, num(1.0)),
        ("A.hasNetclass('HV_LINE')", false, num(1.0)),
        ("A.hasNetclass('HV_*')", false, num(1.0)),
        ("A.type == 'Track' && B.type == 'Track' && A.layer == 'F.Cu'", false, num(1.0)),
        ("(A.type == 'Track') && (B.type == 'Track') && (A.layer == 'F.Cu')", false, num(1.0)),
        ("A.type == 'Via' && A.isMicroVia()", false, num(0.0)),
        // From qa/tools/libeval_compiler/libeval_compiler_test.cpp:
        ("A.fromTo('U1', 'U3') && A.NetClass == 'DDR3_A' ", false, num(0.0)),
    ];

    for (expr, expect_error, expected) in cases {
        test_eval_expr_items(expr, expected, expect_error, Some(tracks_a_b()));
    }
}

// ---------------------------------------------------------------------------
// BOOST_AUTO_TEST_CASE( InNetChainClassWildcard )
// ---------------------------------------------------------------------------

#[test]
fn in_net_chain_class_wildcard() {
    let item = |chain_class: Option<&str>| {
        Some(TestItem {
            type_name: "Track".into(),
            net_chain_class: chain_class.map(str::to_string),
            ..Default::default()
        })
    };

    let unclassified = BoardData { items: [item(None), item(None)] }; // chain 'ChainOrphan', no class
    let classified = BoardData { items: [item(Some("HighSpeed")), item(Some("HighSpeed"))] };
    let no_chain = BoardData { items: [item(None), item(None)] };

    // A chain with no class assignment must not match any inNetChainClass()
    // pattern, including the '*' wildcard.
    test_eval_expr_items("A.inNetChainClass('*')", Value::number(0.0), false,
                         Some(unclassified.clone()));
    test_eval_expr_items("A.inNetChainClass('HighSpeed')", Value::number(0.0), false,
                         Some(unclassified));

    // Net with no chain at all must not match either.
    test_eval_expr_items("A.inNetChainClass('*')", Value::number(0.0), false, Some(no_chain));

    // Properly classified chain must match both wildcard and exact patterns.
    test_eval_expr_items("A.inNetChainClass('*')", Value::number(1.0), false,
                         Some(classified.clone()));
    test_eval_expr_items("A.inNetChainClass('HighSpeed')", Value::number(1.0), false,
                         Some(classified.clone()));
    test_eval_expr_items("A.inNetChainClass('High*')", Value::number(1.0), false,
                         Some(classified.clone()));
    test_eval_expr_items("A.inNetChainClass('LowSpeed')", Value::number(0.0), false,
                         Some(classified));
}

// ---------------------------------------------------------------------------
// Additional table-driven tests (not from the C++ suite)
// ---------------------------------------------------------------------------

#[test]
fn arithmetic_precedence() {
    let num = Value::number;

    let cases: Vec<(&str, f64)> = vec![
        ("2 + 3 * 4", 14.0),
        ("2 * 3 + 4", 10.0),
        ("2 - 3 - 4", -5.0),
        ("100 / 10 / 5", 2.0),
        ("2 * 3 - 4 / 2", 4.0),
        ("1 + 2 > 2", 1.0),
        ("1 + 2 < 2", 0.0),
        ("3 >= 3", 1.0),
        ("3 <= 2", 0.0),
        ("1 == 1", 1.0),
        ("1 != 1", 0.0),
        ("2 == 2 && 3 == 3", 1.0),
        ("2 == 1 || 3 == 3", 1.0),
        // Unary minus binds looser than * and / (the result is the same
        // because -(a*b) == (-a)*b).
        ("-2 * 3", -6.0),
        ("-2 - 3", -5.0),
        ("- -2", 2.0),
        ("!0", 1.0),
        ("!1", 0.0),
        ("!!1", 1.0),
        ("!5", 0.0),
    ];

    for (expr, expected) in cases {
        test_eval_expr(expr, num(expected), false);
    }
}

#[test]
fn grammar_quirks_ported_from_lemon() {
    let num = Value::number;

    // NOTE(kicad parity): in grammar.lemon `G_BOOL_OR` is declared *after*
    // `G_BOOL_AND`, so `||` binds tighter: `a && b || c` == `a && (b || c)`.
    test_eval_expr("0 && 1 || 1", num(0.0), false);
    test_eval_expr("1 || 0 && 0", num(0.0), false);
    test_eval_expr("(1 || 0) && 0", num(0.0), false);
    test_eval_expr("1 && 1 || 0", num(1.0), false);

    // NOTE(kicad parity): `!` binds looser than arithmetic but tighter than
    // comparisons: `!1 + 1` == `!(1 + 1)`, `!1 == 0` == `(!1) == 0`.
    test_eval_expr("!1 + 1", num(0.0), false);
    test_eval_expr("!0 + 0", num(1.0), false);
    test_eval_expr("!1 == 0", num(1.0), false);
    test_eval_expr("!(1 == 0)", num(1.0), false);

    // %nonassoc comparisons: chaining is a syntax error.
    test_eval_expr("1 < 2 < 3", num(0.0), true);
    test_eval_expr("1 == 2 == 3", num(0.0), true);
    test_eval_expr("1 < 2 == 1", num(0.0), true);
    test_eval_expr("(1 < 2) < 3", num(1.0), false);
    test_eval_expr("1 < (2 < 3)", num(0.0), false);

    // %nonassoc struct ref: A.B.C is a syntax error.
    test_eval_expr("A.B.C", num(0.0), true);

    // Unary plus is the identity on its operand node.
    test_eval_expr("+(3 * 4)", num(12.0), false);
}

#[test]
fn string_compare_semantics() {
    let num = Value::number;

    // Case-insensitive comparison.
    test_eval_expr("'abc' == 'ABC'", num(1.0), false);
    test_eval_expr("'abc' != 'ABC'", num(0.0), false);
    test_eval_expr("'abc' == 'abd'", num(0.0), false);
    test_eval_expr("'' == ''", num(1.0), false);

    // Only the right-hand operand's wildcard flag is honoured.
    test_eval_expr("'abc' == 'a*'", num(1.0), false);
    test_eval_expr("'a*' == 'abc'", num(0.0), false);
    test_eval_expr("'abc' == 'a?c'", num(1.0), false);
    test_eval_expr("'abc' != 'x*'", num(1.0), false);

    // Strings coerce to 0.0 in arithmetic (deferred string→number rule).
    test_eval_expr("'abc' + 1", num(1.0), false);
    test_eval_expr("'5' + 1", num(1.0), false);

    // Mixed string/number equality is always false.
    test_eval_expr("'1' == 1", num(0.0), false);
    test_eval_expr("1 == '1'", num(0.0), false);

    // Escaped quote inside a string literal.
    test_eval_expr(r"'don\'t' == 'DON\'T'", num(1.0), false);

    // NOTE(kicad parity): an unterminated string literal silently yields the
    // rest of the input as the string, with no error.
    test_eval_expr("'abc", Value::string("abc"), false);
}

#[test]
fn unit_suffix_handling() {
    let num = Value::number;

    test_eval_expr("0.5mm", num(0.5e6), false);
    test_eval_expr("0.5 mm", num(0.5e6), false);
    test_eval_expr("1mil", num(25400.0), false);
    test_eval_expr("10mil + 1mm", num(254000.0 + 1e6), false);
    test_eval_expr("1in", num(25.4e6), false);
    test_eval_expr("1in + 0mm", num(25.4e6), false);
    test_eval_expr("2 * 1.5mm", num(3e6), false);
    test_eval_expr("(2mm + 1.5mm) * 3", num(10.5e6), false);
    test_eval_expr("2mm > 20mil", num(1.0), false);
    test_eval_expr("45deg", num(45.0), false);
    // Comma works as a decimal separator inside numbers.
    test_eval_expr("1,5mm", num(1.5e6), false);

    // A *single* unit-less numeric value leaves a pending "Missing units"
    // codegen diagnostic but still compiles and evaluates (returns true).
    let compiler = test_eval_expr("1", num(1.0), false);
    let err = compiler.error().expect("missing-units diagnostic expected");
    assert_eq!(err.stage, CompilationStage::Codegen);
    assert!(err.message.starts_with("Missing units for '1'"), "got {:?}", err.message);

    // Multiple numeric values: no missing-units diagnostic.
    let compiler = test_eval_expr("2 * 1.5mm", num(3e6), false);
    assert!(compiler.error().is_none());

    // Units with the default (unit-less) resolver: "mm" lexes as an
    // identifier and triggers a syntax error.
    let mut compiler = Compiler::new();
    let mut ucode = Ucode::new();
    let mut preflight = Context::new();
    assert!(!compiler.compile("1mm", &mut ucode, &mut preflight, &TestResolver));
    assert_eq!(compiler.error().map(|e| e.message.as_str()), Some("Syntax error"));

    // A unit followed by an alphanumeric character is not a unit.
    test_eval_expr("1mm2", num(0.0), true);
}

#[test]
fn error_cases() {
    let num = Value::number;

    let parse_errors = vec![
        "10mm + 20)",
        "(1 + 2",
        "1 +",
        "*",
        ")",
        "1 2",
        ";",
        "1;",
        "1 ; 2",
        "a b",
        "1 < 2 < 3",
        "1 = 2",   // '=' alone is not a token
        "1 === 2", // '===' is not a token
        "1 &&& 2",
        "1mm mm",
        "f(",
        "A.",
        ".x",
        "1 +\t2", // tab is not whitespace to this tokenizer
    ];

    for expr in parse_errors {
        let compiler = test_eval_expr(expr, num(0.0), true);
        let err = compiler.error().expect("error status expected");
        assert_eq!(err.stage, CompilationStage::Parse, "expr {expr:?}");
    }

    // Unrecognized character message.
    let compiler = test_eval_expr("1 @ 2", num(0.0), true);
    assert_eq!(compiler.error().map(|e| e.message.as_str()), Some("Unrecognized character '@'"));

    // Unresolved text variable reference.
    let compiler = test_eval_expr("${VAR}", num(0.0), true);
    assert_eq!(
        compiler.error().map(|e| e.message.as_str()),
        Some("Unresolved text variable reference")
    );

    // Codegen diagnostics compile "successfully" (mirroring the C++) but
    // leave a pending error; the compiled code evaluates to a safe default.
    let compile_only = |expr: &str| {
        let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
        let mut ucode = Ucode::new();
        let mut context = Context::new();
        let mut preflight = Context::new();
        context.set_user_data(Box::new(tracks_a_b()));
        assert!(
            compiler.compile(expr, &mut ucode, &mut preflight, &TestResolver),
            "expr {expr:?} should 'compile' despite codegen diagnostics"
        );
        let result = ucode.run(&mut context);
        (compiler, result)
    };

    let (compiler, result) = compile_only("Z.Width");
    let err = compiler.error().expect("codegen diagnostic expected");
    assert_eq!(err.stage, CompilationStage::Codegen);
    assert_eq!(err.message, "Unrecognized item 'Z'");
    assert_eq!(result.get_type(), VarType::Undefined); // PUSH VAR with no ref

    let (compiler, result) = compile_only("A.bogus");
    assert_eq!(compiler.error().map(|e| e.message.as_str()), Some("Unrecognized property 'bogus'"));
    assert_eq!(result.get_type(), VarType::Undefined);

    // NOTE(kicad parity): an unrecognized function still emits its argument
    // pushes followed by a null MCALL (a no-op), so the argument itself is
    // left as the result.
    let (compiler, result) = compile_only("A.bogusFunc('x')");
    assert_eq!(
        compiler.error().map(|e| e.message.as_str()),
        Some("Unrecognized function 'bogusFunc'")
    );
    assert_eq!(result.as_string(), "x");

    // Bare function call: "Unknown parent of function parameters", value 0.
    let compiler = test_eval_expr("foo(1)", Value::number(0.0), false);
    assert_eq!(
        compiler.error().map(|e| e.message.as_str()),
        Some("Unknown parent of function parameters")
    );

    // (1+2).x: "Unknown parent of property".
    let compiler = test_eval_expr("(1 + 2).x", Value::number(0.0), false);
    assert_eq!(compiler.error().map(|e| e.message.as_str()), Some("Unknown parent of property"));

    // Unexpected units: a unit suffix with a resolver works, but a number
    // with a unit while the resolver supports none cannot happen (it lexes
    // as identifier); nothing to test here for "Unexpected units".
}

#[test]
fn empty_and_degenerate_expressions() {
    let num = Value::number;

    // Empty expression returns true (1.0).
    test_eval_expr("", num(1.0), false);
    test_eval_expr("   ", num(1.0), false);

    // Division by zero follows IEEE semantics.
    test_eval_expr("1 / 0 > 1000", num(1.0), false);
    test_eval_expr("0 / 0 == 0 / 0", num(0.0), false); // NaN != NaN
    test_eval_expr("-1 / 0 < 0", num(1.0), false);

    // A top-level argument list compiles to a no-op and leaves the stack
    // unbalanced; Run() yields 0 (mirrors the C++ "stack corrupted" path).
    test_eval_expr("(1 , 2)", num(0.0), false);

    // A string expression evaluates to the string itself.
    test_eval_expr("'hello'", Value::string("HELLO"), false);
}

#[test]
fn method_call_argument_order() {
    // The compiler emits argument subtrees in reverse order so the first
    // argument is on top of the stack (matches the C++ codegen; fromToFunc
    // pops "to" first and receives the *first* argument).
    use std::cell::RefCell;

    struct ArgSpy {
        log: Rc<RefCell<Vec<String>>>,
    }

    impl Resolver for ArgSpy {
        fn create_var_ref(&self, var: &str, _field: &str) -> Option<Rc<dyn VarRef>> {
            (var == "A").then(|| Rc::new(TestVarRef { item_index: 0, prop: Prop::Object }) as _)
        }

        fn create_func_call(&self, name: &str) -> Option<FuncCallRef> {
            (name == "spy").then(|| {
                let log = Rc::clone(&self.log);
                Rc::new(move |ctx: &mut Context, _vref: Option<&dyn VarRef>| {
                    let first_pop = ctx.pop();
                    let second_pop = ctx.pop();
                    log.borrow_mut().push(first_pop.as_string());
                    log.borrow_mut().push(second_pop.as_string());
                    ctx.push(Value::number(1.0));
                }) as FuncCallRef
            })
        }
    }

    let log = Rc::new(RefCell::new(Vec::new()));
    let spy = ArgSpy { log: Rc::clone(&log) };

    let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
    let mut ucode = Ucode::new();
    let mut context = Context::new();
    let mut preflight = Context::new();

    assert!(compiler.compile("A.spy('U1', 'U3')", &mut ucode, &mut preflight, &spy));

    log.borrow_mut().clear(); // discard the preflight invocation
    let result = ucode.run(&mut context);
    assert_eq!(result.as_double(), 1.0);
    // First Pop() yields the first source argument.
    assert_eq!(*log.borrow(), vec!["U1".to_string(), "U3".to_string()]);
}

#[test]
fn zero_argument_method_call() {
    let mut data = tracks_a_b();
    if let Some(item) = data.items[0].as_mut() {
        item.type_name = "Via".into();
        item.is_micro_via = true;
    }

    test_eval_expr_items("A.isMicroVia()", Value::number(1.0), false, Some(data.clone()));
    test_eval_expr_items(
        "A.type == 'Via' && A.isMicroVia()",
        Value::number(1.0),
        false,
        Some(data),
    );
}

#[test]
fn value_deferred_evaluation() {
    // SetDeferredEval: the lambda runs once on first access, then caches.
    let mut value = Value::undefined();
    let count = Rc::new(RefCellCounter::default());
    let counter = Rc::clone(&count);

    value.set_deferred_double(Rc::new(move || {
        counter.bump();
        42.0
    }));

    assert_eq!(value.get_type(), VarType::Numeric);
    assert_eq!(value.as_double(), 42.0);
    assert_eq!(value.as_double(), 42.0);
    assert_eq!(count.get(), 1);

    let mut svalue = Value::undefined();
    svalue.set_deferred_string(Rc::new(|| "lazy".to_string()));
    assert_eq!(svalue.get_type(), VarType::String);
    assert_eq!(svalue.as_string(), "lazy");
}

#[derive(Default)]
struct RefCellCounter(std::cell::Cell<u32>);

impl RefCellCounter {
    fn bump(&self) {
        self.0.set(self.0.get() + 1);
    }

    fn get(&self) -> u32 {
        self.0.get()
    }
}

#[test]
fn value_equality_rules() {
    // VALUE::EqualTo / NotEqualTo corner cases (libeval_compiler.cpp).
    let undef = Value::undefined();
    let null1 = Value::null_value();
    let null2 = Value::null_value();
    let one = Value::number(1.0);

    assert!(!undef.equal_to(&undef));
    assert!(!undef.not_equal_to(&undef)); // NB: also false!
    assert!(null1.equal_to(&null2));
    assert!(!one.equal_to(&null1));
    assert!(!one.equal_to(&undef));
    assert!(!one.not_equal_to(&undef));
    assert!(one.equal_to(&Value::number(1.0)));
    assert!(one.not_equal_to(&Value::number(2.0)));

    // Wildcard flag honoured only on the right-hand side.
    let plain = Value::string("HV_LINE");
    let pattern = Value::string_wildcard("HV_*", true);
    assert!(plain.equal_to(&pattern));
    assert!(!pattern.equal_to(&plain));
}
