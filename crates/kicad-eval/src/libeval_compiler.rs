//! Port of `common/libeval_compiler/libeval_compiler.cpp` and
//! `include/libeval_compiler/libeval_compiler.h`.
//!
//! The compilation pipeline mirrors the C++:
//! tokenizer → parser ([`crate::grammar`]) → `TREE_NODE` AST → micro-op
//! (`UOP`) stream → stack VM (`UCODE::Run`).
//!
//! Variable and function resolution is delegated to the [`Resolver`] trait
//! (the C++ virtual `UCODE::CreateVarRef` / `UCODE::CreateFuncCall`), and
//! unit-suffix handling to the [`UnitResolver`] trait
//! (`LIBEVAL::UNIT_RESOLVER`).

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use thiserror::Error;

use crate::eda_units::{double_value_from_string, EdaUnits};
use crate::grammar::{self, format_node, TokenKind, TreeNode};
use crate::string_utils::wild_compare_string;

// ---------------------------------------------------------------------------
// Op codes (libeval_compiler.h). Values are kept identical to the C++.
// ---------------------------------------------------------------------------

pub const TR_OP_BINARY_MASK: i32 = 0x200;
pub const TR_OP_UNARY_MASK: i32 = 0x100;

pub const TR_OP_MUL: i32 = 0x201;
pub const TR_OP_DIV: i32 = 0x202;
pub const TR_OP_ADD: i32 = 0x203;
pub const TR_OP_SUB: i32 = 0x204;
pub const TR_OP_LESS: i32 = 0x205;
pub const TR_OP_GREATER: i32 = 0x206;
pub const TR_OP_LESS_EQUAL: i32 = 0x207;
pub const TR_OP_GREATER_EQUAL: i32 = 0x208;
pub const TR_OP_EQUAL: i32 = 0x209;
pub const TR_OP_NOT_EQUAL: i32 = 0x20a;
pub const TR_OP_BOOL_AND: i32 = 0x20b;
pub const TR_OP_BOOL_OR: i32 = 0x20c;
pub const TR_OP_BOOL_NOT: i32 = 0x100;
pub const TR_OP_FUNC_CALL: i32 = 24;
pub const TR_OP_METHOD_CALL: i32 = 25;
pub const TR_UOP_PUSH_VAR: i32 = 1;
pub const TR_UOP_PUSH_VALUE: i32 = 2;

// TOKEN_TYPE_T (tree node ops). As in the C++ these live in the same numeric
// space as the TR_UOP_* codes but are used in a different context.
pub const TR_UNDEFINED: i32 = 0;
pub const TR_NUMBER: i32 = 1;
pub const TR_IDENTIFIER: i32 = 2;
pub const TR_ASSIGN: i32 = 3;
pub const TR_STRUCT_REF: i32 = 4;
pub const TR_STRING: i32 = 5;
pub const TR_UNIT: i32 = 6;
pub const TR_ARG_LIST: i32 = 7;
pub const TR_NULL: i32 = 8;

/// `formatOpName()` equivalent.
fn format_op_name(op: i32) -> &'static str {
    match op {
        TR_OP_MUL => "MUL",
        TR_OP_DIV => "DIV",
        TR_OP_ADD => "ADD",
        TR_OP_SUB => "SUB",
        TR_OP_LESS => "LESS",
        TR_OP_GREATER => "GREATER",
        TR_OP_LESS_EQUAL => "LESS_EQUAL",
        TR_OP_GREATER_EQUAL => "GREATER_EQUAL",
        TR_OP_EQUAL => "EQUAL",
        TR_OP_NOT_EQUAL => "NEQUAL",
        TR_OP_BOOL_AND => "AND",
        TR_OP_BOOL_OR => "OR",
        TR_OP_BOOL_NOT => "NOT",
        _ => "???",
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// `COMPILATION_STAGE`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompilationStage {
    Parse,
    Codegen,
    Runtime,
}

/// `ERROR_STATUS` (with `pendingError` expressed as `Option<ErrorStatus>` on
/// the compiler).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message} (offset {src_pos})")]
pub struct ErrorStatus {
    pub stage: CompilationStage,
    pub message: String,
    pub src_pos: i32,
}

// ---------------------------------------------------------------------------
// VALUE
// ---------------------------------------------------------------------------

/// `VAR_TYPE_T`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VarType {
    String = 1,
    Numeric,
    NumericDouble,
    #[default]
    Undefined,
    ParseError,
    Null,
}

type DeferredDouble = Rc<dyn Fn() -> f64>;
type DeferredString = Rc<dyn Fn() -> String>;

/// Port of `LIBEVAL::VALUE`: a double/string variant with deferred
/// (lazily-evaluated, cached) value support.
///
/// In the C++, values are shared by pointer between the UOP stream and the
/// CONTEXT stack; here `Value` is cheaply `Clone`-able instead (the deferred
/// closures are `Rc`-shared).
#[derive(Clone, Default)]
pub struct Value {
    vtype: VarType,
    value_dbl: Cell<f64>,
    value_str: RefCell<String>,
    string_is_wildcard: bool,
    deferred_dbl: RefCell<Option<DeferredDouble>>,
    deferred_str: RefCell<Option<DeferredString>>,
    units: EdaUnits,
}

impl Value {
    /// `VALUE( const double aVal )`
    pub fn number(value: f64) -> Self {
        Value { vtype: VarType::Numeric, value_dbl: Cell::new(value), ..Default::default() }
    }

    /// `VALUE( const wxString& aStr, bool aIsWildcard = false )`
    pub fn string(value: impl Into<String>) -> Self {
        Self::string_wildcard(value, false)
    }

    pub fn string_wildcard(value: impl Into<String>, is_wildcard: bool) -> Self {
        Value {
            vtype: VarType::String,
            value_str: RefCell::new(value.into()),
            string_is_wildcard: is_wildcard,
            ..Default::default()
        }
    }

    /// `VALUE::MakeNullValue()`
    pub fn null_value() -> Self {
        Value { vtype: VarType::Null, ..Default::default() }
    }

    /// `VALUE()` — undefined.
    pub fn undefined() -> Self {
        Value::default()
    }

    pub fn get_type(&self) -> VarType {
        self.vtype
    }

    /// `AsDouble()`. A string value yields its raw numeric cache (0.0 unless
    /// `set_double` was called) — string→number coercion happens *here* by
    /// design: arithmetic on strings treats them as 0.0, as in the C++.
    pub fn as_double(&self) -> f64 {
        let deferred = self.deferred_dbl.borrow_mut().take();

        if let Some(lambda) = deferred {
            self.value_dbl.set(lambda());
        }

        self.value_dbl.get()
    }

    /// `AsString()`
    pub fn as_string(&self) -> String {
        let deferred = self.deferred_str.borrow_mut().take();

        if let Some(lambda) = deferred {
            *self.value_str.borrow_mut() = lambda();
        }

        self.value_str.borrow().clone()
    }

    /// `Set( double )`.
    ///
    /// NOTE(kicad parity): like the C++, this does not clear a pending
    /// deferred evaluation; a later `as_double()` would still run (and cache)
    /// the deferred lambda.
    pub fn set_double(&mut self, value: f64) {
        self.vtype = VarType::Numeric;
        self.value_dbl.set(value);
    }

    /// `Set( const wxString& )`
    pub fn set_string(&mut self, value: impl Into<String>) {
        self.vtype = VarType::String;
        *self.value_str.borrow_mut() = value.into();
    }

    /// `Set( const VALUE& )`.
    ///
    /// NOTE(kicad parity): copies the type, raw caches, wildcard flag and
    /// units but — exactly like the C++ — not the deferred lambdas.
    pub fn set_value(&mut self, other: &Value) {
        self.vtype = other.vtype;
        self.value_dbl.set(other.value_dbl.get());
        self.string_is_wildcard = other.string_is_wildcard;
        self.units = other.units;

        if self.vtype == VarType::String {
            *self.value_str.borrow_mut() = other.value_str.borrow().clone();
        }
    }

    /// `SetDeferredEval( std::function<double()> )`
    pub fn set_deferred_double(&mut self, lambda: DeferredDouble) {
        self.vtype = VarType::Numeric;
        *self.deferred_dbl.borrow_mut() = Some(lambda);
    }

    /// `SetDeferredEval( std::function<wxString()> )`
    pub fn set_deferred_string(&mut self, lambda: DeferredString) {
        self.vtype = VarType::String;
        *self.deferred_str.borrow_mut() = Some(lambda);
    }

    pub fn set_units(&mut self, units: EdaUnits) {
        self.units = units;
    }

    pub fn units(&self) -> EdaUnits {
        self.units
    }

    pub fn string_is_wildcard(&self) -> bool {
        self.string_is_wildcard
    }

    /// `EqualTo()`. Numeric vs numeric compares doubles; string vs string is
    /// case-insensitive, and honours the *right-hand* operand's wildcard flag
    /// (`'abc' == 'a*'` is true but `'a*' == 'abc'` is not). Mixed types are
    /// never equal; `UNDEFINED` equals nothing (including itself).
    ///
    /// (The C++ takes a `CONTEXT*` which it never uses; dropped here.)
    pub fn equal_to(&self, b: &Value) -> bool {
        if self.vtype == VarType::Undefined || b.vtype == VarType::Undefined {
            return false;
        }

        if self.vtype == VarType::Null && b.vtype == VarType::Null {
            return true;
        }

        if self.vtype == VarType::Numeric && b.vtype == VarType::Numeric {
            return self.as_double() == b.as_double();
        } else if self.vtype == VarType::String && b.vtype == VarType::String {
            if b.string_is_wildcard {
                return wild_compare_string(&b.as_string(), &self.as_string(), false);
            } else {
                // wxString::IsSameAs( ..., false ): case-insensitive compare.
                return self.as_string().to_lowercase() == b.as_string().to_lowercase();
            }
        }

        false
    }

    /// `NotEqualTo()`. NB: not an inverse of `equal_to` — both return false
    /// for undefined values.
    pub fn not_equal_to(&self, b: &Value) -> bool {
        if self.vtype == VarType::Undefined || b.vtype == VarType::Undefined {
            return false;
        }

        !self.equal_to(b)
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.vtype {
            VarType::Numeric | VarType::NumericDouble => {
                write!(f, "Value::Numeric({})", self.value_dbl.get())
            }
            VarType::String => write!(
                f,
                "Value::String({:?}{})",
                self.value_str.borrow(),
                if self.string_is_wildcard { ", wildcard" } else { "" }
            ),
            VarType::Undefined => write!(f, "Value::Undefined"),
            VarType::ParseError => write!(f, "Value::ParseError"),
            VarType::Null => write!(f, "Value::Null"),
        }
    }
}

// ---------------------------------------------------------------------------
// VAR_REF / function hooks / resolution
// ---------------------------------------------------------------------------

/// Port of `LIBEVAL::VAR_REF`: a compiled reference to an object property
/// (e.g. `A.NetClass`), resolved to a [`Value`] at run time.
pub trait VarRef {
    /// `GetType()`
    fn var_type(&self) -> VarType;

    /// `GetValue( CONTEXT* )`
    fn get_value(&self, ctx: &mut Context) -> Value;

    /// Downcast support so function implementations can recover their
    /// concrete var-ref type (the C++ passes the `VAR_REF` as a `void*`).
    fn as_any(&self) -> &dyn Any;
}

/// Port of `FUNC_CALL_REF` (`std::function<void( CONTEXT*, void* )>`).
///
/// A function pops its arguments from the context stack — the *first*
/// argument is on *top* of the stack (the compiler emits argument subtrees in
/// reverse order, matching the C++ codegen) — and pushes exactly one result.
pub type FuncCallRef = Rc<dyn Fn(&mut Context, Option<&dyn VarRef>)>;

/// Resolution hooks, the equivalent of the virtual `UCODE::CreateVarRef` /
/// `UCODE::CreateFuncCall` methods. A DRC engine implements this to expose
/// `A.NetClass`, `A.intersectsCourtyard('x')` etc.
pub trait Resolver {
    /// Resolve `var.field` (`field` is "" for a bare identifier or for the
    /// object of a method call). Returning `None` triggers an
    /// "Unrecognized item" compile diagnostic; returning a ref whose
    /// `var_type()` is [`VarType::ParseError`] triggers
    /// "Unrecognized property".
    fn create_var_ref(&self, var: &str, field: &str) -> Option<Rc<dyn VarRef>>;

    /// Resolve a function by name. Returning `None` triggers an
    /// "Unrecognized function" compile diagnostic.
    fn create_func_call(&self, _name: &str) -> Option<FuncCallRef> {
        None
    }
}

/// Resolver that knows no variables or functions (base `UCODE` behaviour).
#[derive(Debug, Default, Clone, Copy)]
pub struct NullResolver;

impl Resolver for NullResolver {
    fn create_var_ref(&self, _var: &str, _field: &str) -> Option<Rc<dyn VarRef>> {
        None
    }
}

// ---------------------------------------------------------------------------
// UNIT_RESOLVER
// ---------------------------------------------------------------------------

/// Port of `LIBEVAL::UNIT_RESOLVER`: pluggable unit-suffix support. The
/// tokenizer asks for the supported unit names; the codegen calls `convert`
/// to turn `"0.5"` + unit index into a final double.
pub trait UnitResolver {
    /// `GetSupportedUnits()`
    fn supported_units(&self) -> Vec<String> {
        Vec::new()
    }

    /// `GetSupportedUnitsTypes()`
    fn supported_units_types(&self) -> Vec<EdaUnits> {
        Vec::new()
    }

    /// `GetSupportedUnitsMessage()`. When non-empty, a *single* numeric value
    /// without a unit suffix produces a "Missing units" diagnostic.
    fn supported_units_message(&self) -> String {
        String::new()
    }

    /// `Convert( aString, unitId )`: `aString` is the bare number text.
    fn convert(&self, _text: &str, _unit_id: usize) -> f64 {
        0.0
    }
}

/// The default, unit-less resolver (base `UNIT_RESOLVER` behaviour).
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultUnitResolver;

impl UnitResolver for DefaultUnitResolver {}

// ---------------------------------------------------------------------------
// CONTEXT
// ---------------------------------------------------------------------------

pub type ErrorCallback = Box<dyn FnMut(&str, i32)>;

/// Port of `LIBEVAL::CONTEXT`: the VM value stack plus an error callback.
///
/// `user_data` replaces C++ subclassing (`PCBEXPR_CONTEXT`): callers may
/// stash per-evaluation state (e.g. the DRC items under test) for their
/// [`VarRef`]/function implementations to read back via downcast.
#[derive(Default)]
pub struct Context {
    stack: Vec<Value>,
    error_callback: Option<ErrorCallback>,
    user_data: Option<Box<dyn Any>>,
}

impl Context {
    pub fn new() -> Self {
        Context::default()
    }

    /// `Push()`.
    ///
    /// NOTE(kicad parity): the C++ uses a fixed `VALUE* m_stack[100]` and
    /// overruns it on deeper stacks (undefined behaviour); we use a growable
    /// stack instead of reproducing that.
    pub fn push(&mut self, value: Value) {
        self.stack.push(value);
    }

    /// `Pop()`: popping an empty stack reports "Malformed expression" and
    /// yields an undefined value.
    pub fn pop(&mut self) -> Value {
        match self.stack.pop() {
            Some(v) => v,
            None => {
                self.report_error("Malformed expression");
                Value::undefined()
            }
        }
    }

    /// `SP()`
    pub fn sp(&self) -> usize {
        self.stack.len()
    }

    pub fn set_error_callback(&mut self, callback: ErrorCallback) {
        self.error_callback = Some(callback);
    }

    pub fn has_error_callback(&self) -> bool {
        self.error_callback.is_some()
    }

    /// `ReportError()` (always with offset -1, as in the C++).
    pub fn report_error(&mut self, message: &str) {
        if let Some(cb) = &mut self.error_callback {
            cb(message, -1);
        }
    }

    pub fn set_user_data(&mut self, data: Box<dyn Any>) {
        self.user_data = Some(data);
    }

    pub fn user_data(&self) -> Option<&dyn Any> {
        self.user_data.as_deref()
    }

    pub fn user_data_mut(&mut self) -> Option<&mut dyn Any> {
        self.user_data.as_deref_mut()
    }
}

// ---------------------------------------------------------------------------
// UOP / UCODE
// ---------------------------------------------------------------------------

/// Port of `LIBEVAL::UOP`: one micro-op of the compiled stream.
pub struct Uop {
    op: i32,
    value: Option<Value>,
    vref: Option<Rc<dyn VarRef>>,
    func: Option<FuncCallRef>,
}

impl Uop {
    pub fn push_value(value: Value) -> Self {
        Uop { op: TR_UOP_PUSH_VALUE, value: Some(value), vref: None, func: None }
    }

    pub fn push_var(vref: Option<Rc<dyn VarRef>>) -> Self {
        Uop { op: TR_UOP_PUSH_VAR, value: None, vref, func: None }
    }

    pub fn method_call(func: Option<FuncCallRef>, vref: Option<Rc<dyn VarRef>>) -> Self {
        Uop { op: TR_OP_METHOD_CALL, value: None, vref, func }
    }

    pub fn op_only(op: i32) -> Self {
        Uop { op, value: None, vref: None, func: None }
    }

    pub fn op(&self) -> i32 {
        self.op
    }

    /// `UOP::Format()`
    pub fn format(&self) -> String {
        match self.op {
            TR_UOP_PUSH_VAR => "PUSH VAR".to_string(),
            TR_UOP_PUSH_VALUE => match &self.value {
                None => "PUSH nullptr".to_string(),
                Some(v) if v.get_type() == VarType::Numeric => {
                    format!("PUSH NUM [{:.10}]", v.as_double())
                }
                Some(v) => format!("PUSH STR [{}]", v.as_string()),
            },
            TR_OP_METHOD_CALL => "MCALL".to_string(),
            TR_OP_FUNC_CALL => "FCALL".to_string(),
            op => format!("{} {}", format_op_name(op), op),
        }
    }

    /// The units heuristic for binary op results (`getOpResultUnits`).
    fn op_result_units(a: &Value, b: &Value) -> EdaUnits {
        // This condition can occur in, e.g., a unary negation operation.
        if a.units() == EdaUnits::Unscaled && b.units() != EdaUnits::Unscaled {
            return b.units();
        }

        if a.units() != EdaUnits::Unscaled && b.units() == EdaUnits::Unscaled {
            return a.units();
        }

        b.units()
    }

    /// `UOP::Exec()`
    pub fn exec(&self, ctx: &mut Context) {
        match self.op {
            TR_UOP_PUSH_VAR => {
                let value = match &self.vref {
                    Some(vref) => vref.get_value(ctx),
                    None => Value::undefined(),
                };

                ctx.push(value);
                return;
            }

            TR_UOP_PUSH_VALUE => {
                // The C++ pushes a per-thread copy for strings and a shared
                // pointer for numbers; `Value` is value-typed here so both
                // are simply clones.
                ctx.push(self.value.clone().unwrap_or_default());
                return;
            }

            TR_OP_METHOD_CALL => {
                if let Some(func) = &self.func {
                    func(ctx, self.vref.as_deref());
                }

                return;
            }

            _ => {}
        }

        if self.op & TR_OP_BINARY_MASK != 0 {
            let arg2 = ctx.pop();
            let arg1 = ctx.pop();

            if ctx.has_error_callback() {
                if arg1.get_type() == VarType::String && arg2.get_type() == VarType::Numeric {
                    ctx.report_error(&format!(
                        "Type mismatch between '{}' and {:.6}",
                        arg1.as_string(),
                        arg2.as_double()
                    ));
                } else if arg1.get_type() == VarType::Numeric && arg2.get_type() == VarType::String
                {
                    ctx.report_error(&format!(
                        "Type mismatch between {:.6} and '{}'",
                        arg1.as_double(),
                        arg2.as_string()
                    ));
                }
            }

            let mut result_units = EdaUnits::Unscaled;
            let b2d = |b: bool| if b { 1.0 } else { 0.0 };

            let result = match self.op {
                TR_OP_ADD => {
                    result_units = Self::op_result_units(&arg1, &arg2);
                    arg1.as_double() + arg2.as_double()
                }
                TR_OP_SUB => {
                    result_units = Self::op_result_units(&arg1, &arg2);
                    arg1.as_double() - arg2.as_double()
                }
                TR_OP_MUL => {
                    result_units = Self::op_result_units(&arg1, &arg2);
                    arg1.as_double() * arg2.as_double()
                }
                TR_OP_DIV => {
                    result_units = Self::op_result_units(&arg1, &arg2);
                    arg1.as_double() / arg2.as_double()
                }
                TR_OP_LESS_EQUAL => b2d(arg1.as_double() <= arg2.as_double()),
                TR_OP_GREATER_EQUAL => b2d(arg1.as_double() >= arg2.as_double()),
                TR_OP_LESS => b2d(arg1.as_double() < arg2.as_double()),
                TR_OP_GREATER => b2d(arg1.as_double() > arg2.as_double()),
                TR_OP_EQUAL => {
                    // If arg2 is UNDEFINED the comparison is run the other
                    // way around, as in the C++.
                    b2d(if arg2.get_type() == VarType::Undefined {
                        arg2.equal_to(&arg1)
                    } else {
                        arg1.equal_to(&arg2)
                    })
                }
                TR_OP_NOT_EQUAL => {
                    b2d(if arg2.get_type() == VarType::Undefined {
                        arg2.not_equal_to(&arg1)
                    } else {
                        arg1.not_equal_to(&arg2)
                    })
                }
                TR_OP_BOOL_AND => b2d(arg1.as_double() != 0.0 && arg2.as_double() != 0.0),
                TR_OP_BOOL_OR => b2d(arg1.as_double() != 0.0 || arg2.as_double() != 0.0),
                _ => 0.0,
            };

            let mut rp = Value::number(result);
            rp.set_units(result_units);
            ctx.push(rp);
        } else if self.op & TR_OP_UNARY_MASK != 0 {
            let arg1 = ctx.pop();
            let arg1_value = arg1.as_double();
            let result_units = arg1.units();

            let result = match self.op {
                TR_OP_BOOL_NOT => {
                    if arg1_value != 0.0 {
                        0.0
                    } else {
                        1.0
                    }
                }
                _ if arg1_value != 0.0 => 1.0,
                _ => 0.0,
            };

            let mut rp = Value::number(result);
            rp.set_units(result_units);
            ctx.push(rp);
        }

        // Other ops (e.g. a top-level TR_ARG_LIST) execute as no-ops, leaving
        // the stack unbalanced — Run() then yields 0, exactly as in the C++.
    }
}

/// Port of `LIBEVAL::UCODE`: the compiled micro-op stream.
#[derive(Default)]
pub struct Ucode {
    ops: Vec<Uop>,
}

impl Ucode {
    pub fn new() -> Self {
        Ucode::default()
    }

    /// `AddOp()`
    pub fn add_op(&mut self, uop: Uop) {
        self.ops.push(uop);
    }

    pub fn ops(&self) -> &[Uop] {
        &self.ops
    }

    /// `UCODE::Run()`: execute the stream; a well-formed program leaves
    /// exactly one value on the stack. A corrupted stack yields numeric 0
    /// ("non-well-formed rules should not be fired").
    pub fn run(&self, ctx: &mut Context) -> Value {
        for op in &self.ops {
            op.exec(ctx);
        }

        if ctx.sp() == 1 {
            ctx.pop()
        } else {
            Value::number(0.0)
        }
    }

    /// `UCODE::Dump()`
    pub fn dump(&self) -> String {
        let mut rv = String::new();

        for op in &self.ops {
            rv.push_str(&op.format());
            rv.push('\n');
        }

        rv
    }
}

// ---------------------------------------------------------------------------
// TOKENIZER
// ---------------------------------------------------------------------------

/// Port of `LIBEVAL::TOKENIZER`. Operates on chars; all positions are in
/// characters (the C++ wxString is similarly indexed by character).
pub struct Tokenizer {
    chars: Vec<char>,
    pos: usize,
}

impl Tokenizer {
    pub fn new(s: &str) -> Self {
        Tokenizer { chars: s.chars().collect(), pos: 0 }
    }

    /// `GetChar()`: returns `'\0'` at end of input.
    pub fn get_char(&self) -> char {
        self.chars.get(self.pos).copied().unwrap_or('\0')
    }

    pub fn done(&self) -> bool {
        self.pos >= self.chars.len()
    }

    pub fn next_char(&mut self, advance: usize) {
        self.pos += advance;
    }

    pub fn get_pos(&self) -> usize {
        self.pos
    }

    /// `GetString()`: body of a single-quoted string; `\'` un-escapes to `'`.
    /// NOTE(kicad parity): an unterminated string silently yields the rest of
    /// the input, just like the C++.
    pub fn get_string(&mut self) -> String {
        let mut rv = String::new();

        while self.pos < self.chars.len() && self.chars[self.pos] != '\'' {
            if self.chars[self.pos] == '\\'
                && self.pos + 1 < self.chars.len()
                && self.chars[self.pos + 1] == '\''
            {
                self.pos += 1;
            }

            rv.push(self.chars[self.pos]);
            self.pos += 1;
        }

        self.pos += 1;

        rv
    }

    /// `GetChars()`: non-consuming scan while `cond` holds.
    pub fn get_chars(&self, cond: impl Fn(char) -> bool) -> String {
        let mut rv = String::new();
        let mut p = self.pos;

        while p < self.chars.len() && cond(self.chars[p]) {
            rv.push(self.chars[p]);
            p += 1;
        }

        rv
    }

    /// `MatchAhead()`: true if `m` matches at the cursor and is followed by
    /// end-of-input or a char satisfying `stop_cond`.
    pub fn match_ahead(&self, m: &str, stop_cond: impl Fn(char) -> bool) -> bool {
        let mchars: Vec<char> = m.chars().collect();
        let remaining = self.chars.len().saturating_sub(self.pos);

        if remaining < mchars.len() {
            return false;
        }

        if self.chars[self.pos..self.pos + mchars.len()] == mchars[..] {
            return remaining == mchars.len() || stop_cond(self.chars[self.pos + mchars.len()]);
        }

        false
    }
}

// ---------------------------------------------------------------------------
// Lexer (the lexing half of LIBEVAL::COMPILER)
// ---------------------------------------------------------------------------

/// A lexed token with its source span start (`m_sourcePos` equivalent).
#[derive(Debug, Clone)]
pub struct LexedToken {
    pub kind: TokenKind,
    pub text: Option<String>,
    /// Unit index for [`TokenKind::Unit`] tokens.
    pub idx: i32,
    /// Position recorded before the token was lexed (including any leading
    /// whitespace), mirroring `m_sourcePos`.
    pub start: usize,
}

enum LexerState {
    Default,
    String,
}

/// The tokenizing state machine of `COMPILER` (`getToken`, `lexDefault`,
/// `lexString`, `resolveUnits`).
pub struct Lexer {
    tok: Tokenizer,
    state: LexerState,
    units: Vec<String>,
    source_pos: usize,
}

impl Lexer {
    pub fn new(source: &str, units: Vec<String>) -> Self {
        Lexer { tok: Tokenizer::new(source), state: LexerState::Default, units, source_pos: 0 }
    }

    fn parse_error(&self, message: impl Into<String>, pos: usize) -> ErrorStatus {
        ErrorStatus {
            stage: CompilationStage::Parse,
            message: message.into(),
            src_pos: pos as i32,
        }
    }

    /// `getToken()`
    pub fn next_token(&mut self) -> Result<LexedToken, ErrorStatus> {
        self.source_pos = self.tok.get_pos();

        loop {
            match self.state {
                LexerState::Default => {
                    if let Some(token) = self.lex_default()? {
                        return Ok(token);
                    }
                    // An opening quote switches to string state; loop again.
                }
                LexerState::String => return Ok(self.lex_string()),
            }
        }
    }

    /// `lexString()`
    fn lex_string(&mut self) -> LexedToken {
        let text = self.tok.get_string();
        self.state = LexerState::Default;

        LexedToken {
            kind: TokenKind::String,
            text: Some(text),
            idx: -1,
            start: self.source_pos,
        }
    }

    /// `resolveUnits()`
    fn resolve_units(&mut self) -> Option<usize> {
        for (unit_id, name) in self.units.iter().enumerate() {
            if self.tok.match_ahead(name, |c| !c.is_ascii_alphanumeric()) {
                self.tok.next_char(name.chars().count());
                return Some(unit_id);
            }
        }

        None
    }

    /// `extractNumber()`: digits and decimal separators (`.` and `,`; the
    /// locale separator is fixed to `.`), stopping at a second separator.
    fn extract_number(&mut self) -> String {
        let is_separator = |c: char| c == '.' || c == ',';
        let mut current = String::new();
        let mut have_separator = false;
        let mut ch = self.tok.get_char();

        loop {
            if is_separator(ch) && have_separator {
                break;
            }

            current.push(ch);

            if is_separator(ch) {
                have_separator = true;
            }

            self.tok.next_char(1);
            ch = self.tok.get_char();

            if !(ch.is_ascii_digit() || is_separator(ch)) {
                break;
            }
        }

        // Ensure that the (fixed '.') decimal separator is used.
        current.chars().map(|c| if is_separator(c) { '.' } else { c }).collect()
    }

    /// `lexDefault()`. `Ok(None)` means "switched to string state, call
    /// again".
    fn lex_default(&mut self) -> Result<Option<LexedToken>, ErrorStatus> {
        let start = self.source_pos;
        let token = move |kind| Ok(Some(LexedToken { kind, text: None, idx: -1, start }));

        // Remove whitespace.
        // NOTE(kicad parity): only ' ' is skipped — a tab or newline is an
        // "Unrecognized character" error, as in the C++.
        while self.tok.get_char() == ' ' {
            self.tok.next_char(1);
        }

        let ch = self.tok.get_char();

        if ch == '\0' {
            // End of input.
            return token(TokenKind::Ends);
        } else if ch.is_ascii_digit() {
            // VALUE
            let text = self.extract_number();

            return Ok(Some(LexedToken {
                kind: TokenKind::Value,
                text: Some(text),
                idx: -1,
                start: self.source_pos,
            }));
        } else if let Some(unit_id) = self.resolve_units() {
            // UNIT — units are appended to a VALUE; the conversion is
            // delegated to the unit resolver during codegen.
            return Ok(Some(LexedToken {
                kind: TokenKind::Unit,
                text: None,
                idx: unit_id as i32,
                start: self.source_pos,
            }));
        } else if ch == '\'' {
            // String literal.
            self.state = LexerState::String;
            self.tok.next_char(1);
            return Ok(None);
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let text = self.tok.get_chars(|c| c.is_ascii_alphanumeric() || c == '_');
            self.tok.next_char(text.chars().count());

            return Ok(Some(LexedToken {
                kind: TokenKind::Identifier,
                text: Some(text),
                idx: -1,
                start: self.source_pos,
            }));
        } else if self.tok.match_ahead("==", |c| c != '=') {
            self.tok.next_char(2);
            return token(TokenKind::Equal);
        } else if self.tok.match_ahead("!=", |c| c != '=') {
            self.tok.next_char(2);
            return token(TokenKind::NotEqual);
        } else if self.tok.match_ahead("<=", |c| c != '=') {
            self.tok.next_char(2);
            return token(TokenKind::LessEqual);
        } else if self.tok.match_ahead(">=", |c| c != '=') {
            self.tok.next_char(2);
            return token(TokenKind::GreaterEqual);
        } else if self.tok.match_ahead("&&", |c| c != '&') {
            self.tok.next_char(2);
            return token(TokenKind::BoolAnd);
        } else if self.tok.match_ahead("||", |c| c != '|') {
            self.tok.next_char(2);
            return token(TokenKind::BoolOr);
        }

        // Single char tokens.
        let kind = match ch {
            '+' => Some(TokenKind::Plus),
            '!' => Some(TokenKind::BoolNot),
            '-' => Some(TokenKind::Minus),
            '*' => Some(TokenKind::Mult),
            '/' => Some(TokenKind::Divide),
            '<' => Some(TokenKind::Less),
            '>' => Some(TokenKind::Greater),
            '(' => Some(TokenKind::ParenL),
            ')' => Some(TokenKind::ParenR),
            ';' => Some(TokenKind::Semicolon),
            '.' => Some(TokenKind::StructRef),
            ',' => Some(TokenKind::Comma),
            _ => None,
        };

        match kind {
            Some(kind) => {
                self.tok.next_char(1);
                token(kind)
            }
            None => {
                if self.tok.match_ahead("${", |c| c != '{') {
                    Err(self.parse_error(
                        "Unresolved text variable reference",
                        self.source_pos + 2,
                    ))
                } else {
                    Err(self.parse_error(
                        format!("Unrecognized character '{ch}'"),
                        self.source_pos,
                    ))
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// COMPILER
// ---------------------------------------------------------------------------

#[derive(Default)]
struct CodegenState {
    numeric_value_count: i32,
    missing_units: Option<(String, i32)>,
}

/// Port of `LIBEVAL::COMPILER`.
pub struct Compiler {
    unit_resolver: Box<dyn UnitResolver>,
    error: Option<ErrorStatus>,
    error_callback: Option<ErrorCallback>,
}

impl Compiler {
    /// `COMPILER()` — with the default (unit-less) unit resolver.
    pub fn new() -> Self {
        Compiler::with_unit_resolver(Box::new(DefaultUnitResolver))
    }

    pub fn with_unit_resolver(unit_resolver: Box<dyn UnitResolver>) -> Self {
        Compiler { unit_resolver, error: None, error_callback: None }
    }

    pub fn set_unit_resolver(&mut self, unit_resolver: Box<dyn UnitResolver>) {
        self.unit_resolver = unit_resolver;
    }

    /// `SetErrorCallback()`
    pub fn set_error_callback(&mut self, callback: ErrorCallback) {
        self.error_callback = Some(callback);
    }

    /// `IsErrorPending()`
    pub fn is_error_pending(&self) -> bool {
        self.error.is_some()
    }

    /// `GetError()`
    pub fn error(&self) -> Option<&ErrorStatus> {
        self.error.as_ref()
    }

    fn report_error(&mut self, stage: CompilationStage, message: &str, pos: i32) {
        if let Some(cb) = &mut self.error_callback {
            cb(message, pos);
        }

        self.error = Some(ErrorStatus { stage, message: message.to_string(), src_pos: pos });
    }

    fn set_error(&mut self, error: ErrorStatus) {
        if let Some(cb) = &mut self.error_callback {
            cb(&error.message, error.src_pos);
        }

        self.error = Some(error);
    }

    /// Tokenize + parse only, returning the AST (or `None` for an empty
    /// input). Exposed so callers can inspect/interpret the tree directly.
    pub fn parse_tree(&mut self, source: &str) -> Result<Option<Box<TreeNode>>, ErrorStatus> {
        let mut lexer = Lexer::new(source, self.unit_resolver.supported_units());
        grammar::parse(&mut lexer)
    }

    /// `Compile()`: returns false only on tokenizer/parser errors. Mirroring
    /// the C++, *codegen* diagnostics (unknown items/properties/functions,
    /// missing units, ...) still return true but leave a pending error
    /// retrievable through [`Compiler::error`].
    pub fn compile(
        &mut self,
        source: &str,
        ucode: &mut Ucode,
        preflight_ctx: &mut Context,
        resolver: &dyn Resolver,
    ) -> bool {
        self.error = None;

        if source.is_empty() {
            // Empty expression returns true.
            return self.generate_ucode(None, ucode, preflight_ctx, resolver);
        }

        match self.parse_tree(source) {
            Ok(tree) => self.generate_ucode(tree.as_deref(), ucode, preflight_ctx, resolver),
            Err(err) => {
                self.set_error(err);
                false
            }
        }
    }

    /// `generateUCode()`. Always returns true, as in the C++.
    fn generate_ucode(
        &mut self,
        tree: Option<&TreeNode>,
        ucode: &mut Ucode,
        preflight_ctx: &mut Context,
        resolver: &dyn Resolver,
    ) -> bool {
        let Some(root) = tree else {
            // Empty expression returns true.
            ucode.add_op(Uop::push_value(Value::number(1.0)));
            return true;
        };

        let mut state = CodegenState::default();
        self.gen_node(root, ucode, preflight_ctx, resolver, &mut state);

        // Report the common error condition of a single numeric value with
        // no units (which will result in nanometers, and rarely leads to
        // anything useful). Multiple numeric values are not reported (see
        // the lengthy comment in the C++).
        if let Some((msg, pos)) = state.missing_units {
            if state.numeric_value_count == 1 {
                self.report_error(CompilationStage::Codegen, &msg, pos);
            }
        }

        true
    }

    fn gen_node(
        &mut self,
        node: &TreeNode,
        ucode: &mut Ucode,
        preflight_ctx: &mut Context,
        resolver: &dyn Resolver,
        state: &mut CodegenState,
    ) {
        match node.op {
            TR_OP_FUNC_CALL => {
                // A bare function call: we don't know who to apply it to.
                self.report_error(
                    CompilationStage::Codegen,
                    "Unknown parent of function parameters",
                    node.src_pos,
                );
                ucode.add_op(Uop::push_value(Value::number(0.0)));
            }

            TR_STRUCT_REF => {
                self.gen_struct_ref(node, ucode, preflight_ctx, resolver, state);
            }

            TR_NUMBER => {
                let text = format_node(node);
                let mut units_type = EdaUnits::Unscaled;

                let value = if node.value_str.is_none() {
                    0.0
                } else if let Some(son) = node.leaf[0].as_deref().filter(|n| n.op == TR_UNIT) {
                    if self.unit_resolver.supported_units().is_empty() {
                        self.report_error(
                            CompilationStage::Codegen,
                            &format!("Unexpected units for '{text}'"),
                            node.src_pos,
                        );
                    }

                    let units = son.value_idx.max(0) as usize;
                    units_type = self
                        .unit_resolver
                        .supported_units_types()
                        .get(units)
                        .copied()
                        .unwrap_or(EdaUnits::Unscaled);

                    self.unit_resolver.convert(&text, units)
                } else {
                    let msg = self.unit_resolver.supported_units_message();

                    if !msg.is_empty() {
                        state.missing_units = Some((
                            format!("Missing units for '{text}'| ({msg})"),
                            node.src_pos,
                        ));
                    }

                    double_value_from_string(&text)
                };

                let mut v = Value::number(value);
                v.set_units(units_type);
                ucode.add_op(Uop::push_value(v));
                state.numeric_value_count += 1;
            }

            TR_STRING => {
                let s = format_node(node);
                let is_wildcard = s.contains('?') || s.contains('*');
                ucode.add_op(Uop::push_value(Value::string_wildcard(s, is_wildcard)));
            }

            TR_IDENTIFIER => {
                let name = format_node(node);
                let vref = resolver.create_var_ref(&name, "");

                if vref.is_none() {
                    self.report_error(
                        CompilationStage::Codegen,
                        &format!("Unrecognized item '{name}'"),
                        node.src_pos - name.chars().count() as i32,
                    );
                }

                ucode.add_op(Uop::push_var(vref));
            }

            _ => {
                // Binary/unary operators (and TR_ARG_LIST): post-order —
                // leaf[0] code, leaf[1] code, then the op itself.
                if let Some(l0) = node.leaf[0].as_deref() {
                    self.gen_node(l0, ucode, preflight_ctx, resolver, state);
                }

                if let Some(l1) = node.leaf[1].as_deref() {
                    self.gen_node(l1, ucode, preflight_ctx, resolver, state);
                }

                ucode.add_op(Uop::op_only(node.op));
            }
        }
    }

    fn gen_struct_ref(
        &mut self,
        node: &TreeNode,
        ucode: &mut Ucode,
        preflight_ctx: &mut Context,
        resolver: &dyn Resolver,
        state: &mut CodegenState,
    ) {
        // leaf[0]: object
        // leaf[1]: field (TR_IDENTIFIER) or TR_OP_FUNC_CALL
        let (Some(l0), Some(l1)) = (node.leaf[0].as_deref(), node.leaf[1].as_deref()) else {
            ucode.add_op(Uop::push_value(Value::number(0.0)));
            return;
        };

        if l0.op != TR_IDENTIFIER {
            let mut pos = l0.src_pos;

            if let Some(s) = &l0.value_str {
                pos -= s.chars().count() as i32;
            }

            self.report_error(CompilationStage::Codegen, "Unknown parent of property", pos);
            ucode.add_op(Uop::push_value(Value::number(0.0)));
            return;
        }

        match l1.op {
            TR_IDENTIFIER => {
                // leaf[0]: object, leaf[1]: field
                let item_name = format_node(l0);
                let prop_name = format_node(l1);
                let vref = resolver.create_var_ref(&item_name, &prop_name);

                match &vref {
                    None => {
                        self.report_error(
                            CompilationStage::Codegen,
                            &format!("Unrecognized item '{item_name}'"),
                            l0.src_pos - item_name.chars().count() as i32,
                        );
                    }
                    Some(r) if r.var_type() == VarType::ParseError => {
                        self.report_error(
                            CompilationStage::Codegen,
                            &format!("Unrecognized property '{prop_name}'"),
                            l1.src_pos - prop_name.chars().count() as i32,
                        );
                    }
                    Some(_) => {}
                }

                ucode.add_op(Uop::push_var(vref));
            }

            TR_OP_FUNC_CALL => {
                // leaf[0]: object
                // leaf[1]: TR_OP_FUNC_CALL
                //    leaf[0]: function name
                //    leaf[1]: parameter (possibly a TR_ARG_LIST / TR_NULL)
                let item_name = format_node(l0);
                let vref = resolver.create_var_ref(&item_name, "");

                if vref.is_none() {
                    self.report_error(
                        CompilationStage::Codegen,
                        &format!("Unrecognized item '{item_name}'"),
                        l0.src_pos - item_name.chars().count() as i32,
                    );
                }

                let function_name =
                    l1.leaf[0].as_deref().map(format_node).unwrap_or_default();
                let func = resolver.create_func_call(&function_name);
                let params = squash_param_list(l1.leaf[1].as_deref());

                if func.is_none() {
                    self.report_error(
                        CompilationStage::Codegen,
                        &format!("Unrecognized function '{function_name}'"),
                        l0.src_pos + 1,
                    );
                }

                if let Some(func) = &func {
                    // Preflight the function call: arguments are passed as
                    // their raw source strings; errors the function reports
                    // become codegen diagnostics.
                    for pnode in &params {
                        preflight_ctx.push(Value::string(format_node(pnode)));
                    }

                    let collected: Rc<RefCell<Vec<String>>> = Rc::default();
                    let sink = Rc::clone(&collected);
                    preflight_ctx.set_error_callback(Box::new(move |msg, _| {
                        sink.borrow_mut().push(msg.to_string());
                    }));

                    func(preflight_ctx, vref.as_deref());
                    preflight_ctx.pop(); // return value

                    let loc = l1.leaf[1].as_deref().map(|n| n.src_pos).unwrap_or(0);

                    let msgs = collected.borrow().clone();
                    for msg in msgs {
                        self.report_error(CompilationStage::Codegen, &msg, loc - 1);
                    }
                }

                // Parameters are emitted in *reverse* order (matching the
                // C++ work-stack codegen): at run time the first argument
                // ends up on top of the stack.
                for pnode in params.iter().rev() {
                    self.gen_node(pnode, ucode, preflight_ctx, resolver, state);
                }

                ucode.add_op(Uop::method_call(func, vref));
            }

            _ => {
                // leaf[0]: object, leaf[1]: malformed syntax
                let item_name = format_node(l0);
                let prop_name = format_node(l1);
                let vref = resolver.create_var_ref(&item_name, &prop_name);

                if vref.is_none() {
                    self.report_error(
                        CompilationStage::Codegen,
                        &format!("Unrecognized item '{item_name}'"),
                        l0.src_pos - item_name.chars().count() as i32,
                    );
                }

                self.report_error(
                    CompilationStage::Codegen,
                    &format!("Unrecognized property '{prop_name}'"),
                    l0.src_pos + 1,
                );

                ucode.add_op(Uop::push_value(Value::number(0.0)));
            }
        }
    }
}

impl Default for Compiler {
    fn default() -> Self {
        Compiler::new()
    }
}

/// Port of `squashParamList()`: flatten a (left-nested) TR_ARG_LIST chain
/// into an ordered parameter vector.
fn squash_param_list(root: Option<&TreeNode>) -> Vec<&TreeNode> {
    let mut args: Vec<&TreeNode> = Vec::new();

    let Some(root) = root else {
        return args;
    };

    if root.op != TR_ARG_LIST && root.op != TR_NULL {
        args.push(root);
    } else {
        let mut n: Option<&TreeNode> = Some(root);

        while let Some(cur) = n {
            if let Some(l1) = cur.leaf[1].as_deref() {
                args.push(l1);
            }

            n = cur.leaf[0].as_deref();

            if !matches!(n, Some(next) if next.op == TR_ARG_LIST) {
                break;
            }
        }

        if let Some(tail) = n {
            args.push(tail);
        }
    }

    args.reverse();
    args
}
