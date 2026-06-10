//! Property tests:
//!
//! 1. Random well-formed arithmetic expressions compile and evaluate without
//!    panicking, and the UOP VM result matches a direct tree-walking
//!    reference evaluator over the parsed AST (VM vs tree-walk equivalence).
//! 2. Flat (unparenthesized) operator chains: parse may legitimately fail
//!    (`%nonassoc` comparison chains), but never panics; when it succeeds the
//!    VM matches the reference.
//! 3. Arbitrary input strings never panic the compiler or the VM.

use proptest::prelude::*;

use kicad_eval::{
    double_value_from_string, Compiler, Context, NullResolver, PcbUnitResolver, TreeNode, Ucode,
    TR_NUMBER, TR_OP_ADD, TR_OP_BOOL_AND, TR_OP_BOOL_NOT, TR_OP_BOOL_OR, TR_OP_DIV, TR_OP_EQUAL,
    TR_OP_GREATER, TR_OP_GREATER_EQUAL, TR_OP_LESS, TR_OP_LESS_EQUAL, TR_OP_MUL, TR_OP_NOT_EQUAL,
    TR_OP_SUB,
};

/// Tree-walking reference evaluator over the parsed AST, mirroring the
/// numeric semantics of `UOP::Exec` (strings/identifiers are not generated
/// by these strategies).
fn ref_eval(node: &TreeNode) -> f64 {
    let leaf = |i: usize| node.leaf[i].as_deref().map(ref_eval).unwrap_or(0.0);

    match node.op {
        TR_NUMBER => node.value_str.as_deref().map(double_value_from_string).unwrap_or(0.0),
        TR_OP_ADD => leaf(0) + leaf(1),
        TR_OP_SUB => leaf(0) - leaf(1),
        TR_OP_MUL => leaf(0) * leaf(1),
        TR_OP_DIV => leaf(0) / leaf(1),
        TR_OP_LESS => bool_to_f64(leaf(0) < leaf(1)),
        TR_OP_GREATER => bool_to_f64(leaf(0) > leaf(1)),
        TR_OP_LESS_EQUAL => bool_to_f64(leaf(0) <= leaf(1)),
        TR_OP_GREATER_EQUAL => bool_to_f64(leaf(0) >= leaf(1)),
        TR_OP_EQUAL => bool_to_f64(leaf(0) == leaf(1)),
        TR_OP_NOT_EQUAL => bool_to_f64(leaf(0) != leaf(1)),
        TR_OP_BOOL_AND => bool_to_f64(leaf(0) != 0.0 && leaf(1) != 0.0),
        TR_OP_BOOL_OR => bool_to_f64(leaf(0) != 0.0 || leaf(1) != 0.0),
        TR_OP_BOOL_NOT => bool_to_f64(leaf(0) == 0.0),
        _ => 0.0,
    }
}

fn bool_to_f64(b: bool) -> f64 {
    if b {
        1.0
    } else {
        0.0
    }
}

const BINARY_OPS: &[&str] =
    &["+", "-", "*", "/", "<", ">", "<=", ">=", "==", "!=", "&&", "||"];

fn arb_number() -> impl Strategy<Value = String> {
    prop_oneof![
        (0u32..100000).prop_map(|n| n.to_string()),
        (0u32..1000, 0u32..1000).prop_map(|(a, b)| format!("{a}.{b}")),
    ]
}

fn arb_binary_op() -> impl Strategy<Value = &'static str> {
    proptest::sample::select(BINARY_OPS)
}

/// Fully parenthesized random expressions (always well-formed).
fn arb_expr() -> impl Strategy<Value = String> {
    arb_number().prop_recursive(6, 48, 3, |inner| {
        prop_oneof![
            (inner.clone(), arb_binary_op(), inner.clone())
                .prop_map(|(a, op, b)| format!("({a} {op} {b})")),
            inner.clone().prop_map(|a| format!("(-{a})")),
            inner.clone().prop_map(|a| format!("(+{a})")),
            inner.clone().prop_map(|a| format!("(!{a})")),
            inner.prop_map(|a| format!("({a})")),
        ]
    })
}

/// Flat chains exercising the precedence table: `n1 op n2 op n3 ...`.
fn arb_chain() -> impl Strategy<Value = String> {
    (
        arb_number(),
        proptest::collection::vec((arb_binary_op(), arb_number()), 0..8),
    )
        .prop_map(|(first, rest)| {
            let mut s = first;

            for (op, num) in rest {
                s.push_str(&format!(" {op} {num}"));
            }

            s
        })
}

fn results_match(vm: f64, reference: f64) -> bool {
    vm == reference || (vm.is_nan() && reference.is_nan())
}

fn compile_and_compare(expr: &str) {
    let mut compiler = Compiler::new();

    let tree = match compiler.parse_tree(expr) {
        Ok(Some(tree)) => tree,
        Ok(None) => return,
        Err(_) => return, // legitimate syntax error (e.g. nonassoc chains)
    };

    let mut ucode = Ucode::new();
    let mut context = Context::new();
    let mut preflight = Context::new();

    assert!(
        compiler.compile(expr, &mut ucode, &mut preflight, &NullResolver),
        "parsed expression failed to compile: {expr:?}"
    );

    let vm = ucode.run(&mut context).as_double();
    let reference = ref_eval(&tree);

    assert!(
        results_match(vm, reference),
        "VM/tree-walk mismatch for {expr:?}: vm={vm}, ref={reference}"
    );
}

proptest! {
    /// Well-formed parenthesized expressions: VM == tree-walk, no panics.
    #[test]
    fn vm_matches_tree_walk(expr in arb_expr()) {
        compile_and_compare(&expr);
    }

    /// Flat operator chains: parse errors allowed, no panics, VM == tree-walk
    /// when parseable.
    #[test]
    fn flat_chains_no_panic(expr in arb_chain()) {
        compile_and_compare(&expr);
    }

    /// Arbitrary ASCII soup never panics (errors are fine).
    #[test]
    fn fuzz_ascii_no_panic(expr in "[ -~]{0,64}") {
        let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
        let mut ucode = Ucode::new();
        let mut context = Context::new();
        let mut preflight = Context::new();

        if compiler.compile(&expr, &mut ucode, &mut preflight, &NullResolver) {
            let _ = ucode.run(&mut context);
        }
    }

    /// Arbitrary unicode strings never panic either.
    #[test]
    fn fuzz_unicode_no_panic(expr in "\\PC{0,32}") {
        let mut compiler = Compiler::new();
        let mut ucode = Ucode::new();
        let mut context = Context::new();
        let mut preflight = Context::new();

        if compiler.compile(&expr, &mut ucode, &mut preflight, &NullResolver) {
            let _ = ucode.run(&mut context);
        }
    }

    /// Expression-shaped soup (operators, parens, quotes, units, identifiers)
    /// never panics.
    #[test]
    fn fuzz_expression_soup_no_panic(
        tokens in proptest::collection::vec(
            proptest::sample::select(vec![
                "1", "2.5", "0,5", "mm", "mil", "in", "A", "B", "xyz", "_id",
                "'str'", "'a*'", "+", "-", "*", "/", "<", ">", "<=", ">=",
                "==", "!=", "&&", "||", "!", "(", ")", ".", ",", ";", " ",
                "${", "}", "'",
            ]),
            0..24,
        )
    ) {
        let expr = tokens.concat();
        let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
        let mut ucode = Ucode::new();
        let mut context = Context::new();
        let mut preflight = Context::new();

        if compiler.compile(&expr, &mut ucode, &mut preflight, &NullResolver) {
            let _ = ucode.run(&mut context);
        }
    }
}
