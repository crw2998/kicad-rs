//! # kicad-eval
//!
//! Rust port of KiCad's `libeval_compiler` — the expression language used by
//! DRC rule conditions and text variables.
//!
//! C++ sources of truth:
//! - `common/libeval_compiler/libeval_compiler.cpp`
//! - `include/libeval_compiler/libeval_compiler.h`
//! - `common/libeval_compiler/grammar.lemon` (lemon LALR grammar, ported as a
//!   precedence-climbing parser in [`grammar`])
//!
//! The pipeline: [`Compiler`] tokenizes and parses the source into a
//! [`TreeNode`] AST, then compiles it into a [`Ucode`] micro-op stream
//! (`TR_OP_*` codes identical to the C++) which a stack-machine
//! ([`Ucode::run`] over a [`Context`]) evaluates to a [`Value`].
//!
//! Property access (`A.NetClass`) and function calls
//! (`A.intersectsCourtyard('x')`) are resolved through the [`Resolver`] /
//! [`VarRef`] traits; unit suffixes (`0.5mm`) through [`UnitResolver`].

#![forbid(unsafe_code)]

pub mod eda_units;
pub mod grammar;
pub mod libeval_compiler;
pub mod pcbexpr_units;
pub mod string_utils;

pub use eda_units::{
    double_value_from_string, double_value_from_string_units, from_user_unit, EdaIuScale,
    EdaUnits, PCB_IU_SCALE,
};
pub use grammar::{format_node, TokenKind, TreeNode};
pub use libeval_compiler::{
    CompilationStage, Compiler, Context, DefaultUnitResolver, ErrorCallback, ErrorStatus,
    FuncCallRef, LexedToken, Lexer, NullResolver, Resolver, Tokenizer, Ucode, UnitResolver, Uop,
    Value, VarRef, VarType,
};
pub use libeval_compiler::{
    TR_ARG_LIST, TR_ASSIGN, TR_IDENTIFIER, TR_NULL, TR_NUMBER, TR_OP_ADD, TR_OP_BINARY_MASK,
    TR_OP_BOOL_AND, TR_OP_BOOL_NOT, TR_OP_BOOL_OR, TR_OP_DIV, TR_OP_EQUAL, TR_OP_FUNC_CALL,
    TR_OP_GREATER, TR_OP_GREATER_EQUAL, TR_OP_LESS, TR_OP_LESS_EQUAL, TR_OP_METHOD_CALL,
    TR_OP_MUL, TR_OP_NOT_EQUAL, TR_OP_SUB, TR_OP_UNARY_MASK, TR_STRING, TR_STRUCT_REF,
    TR_UNDEFINED, TR_UNIT, TR_UOP_PUSH_VALUE, TR_UOP_PUSH_VAR,
};
pub use pcbexpr_units::{PcbUnitResolver, PcbUnitlessResolver};
pub use string_utils::wild_compare_string;
