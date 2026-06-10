# kicad-eval coverage

Port of KiCad's `libeval_compiler` (DRC-rule / text-variable expression
language).

## C++ source → Rust module map

| C++ source / class | Rust | Status |
|---|---|---|
| `common/libeval_compiler/grammar.lemon` (lemon LALR grammar) | `src/grammar.rs` | **Ported** as a hand-written precedence-climbing (Pratt) parser reproducing the lemon precedence/associativity table and the exact `TREE_NODE` AST shapes. `%nonassoc` levels (comparisons, `.`) error when chained, matching lemon's ERROR tie-break. `G_BOOL_XOR`, `G_ASSIGN`, `G_SEMCOL` are declared in the lemon precedence table but used by no production and no lexer rule (`;` lexes but always yields a syntax error) — same here. |
| `libeval_compiler.h` `TR_*` op codes | `src/libeval_compiler.rs` consts | **Ported**, identical numeric values (incl. `TR_OP_BINARY_MASK`/`TR_OP_UNARY_MASK` dispatch). |
| `TREE_NODE` | `grammar::TreeNode` | **Ported** (`op`, `value.str`, `value.idx`, `leaf[2]`, `srcPos`). `valid`/`isTerminal`/`isVisited`/`uop` bookkeeping fields are not needed (ownership replaces the GC lists; recursive codegen replaces the explicit work stack — emission order proven identical, see below). |
| `TOKENIZER` | `libeval_compiler::Tokenizer` | **Ported** (`GetChar`, `Done`, `NextChar`, `GetPos`, `GetString`, `GetChars`, `MatchAhead`). |
| `COMPILER` lexer (`getToken`, `lexDefault`, `lexString`, `resolveUnits`) | `libeval_compiler::Lexer` | **Ported**, including: only `' '` is whitespace; `,` and `.` both act as decimal separators inside numbers (`"1,5"` == 1.5); numbers stop at a second separator; unit names match before identifiers and require a non-alphanumeric follower; single-quoted strings with `\'` escape; unterminated strings silently take the rest of the input; `${` → "Unresolved text variable reference"; `"==="`/`"="` → "Unrecognized character". Double-quoted strings are **not** supported — neither does the C++. |
| `COMPILER::Compile` / `generateUCode` | `Compiler::compile` / `generate_ucode` | **Ported**. `compile` returns `false` only for tokenizer/parser errors; codegen diagnostics (unknown item/property/function, missing/unexpected units) still return `true` with a pending error (`Compiler::error()`), exactly like the C++. Empty input compiles to constant `1.0`. Single unit-less numeric → "Missing units" diagnostic; multiple numerics → none. Method-call params are *preflighted* (pushed as raw strings, function invoked, errors become codegen diagnostics) and emitted in **reverse** order (first arg ends on top of the VM stack), matching the C++ work-stack codegen. Bare function calls → "Unknown parent of function parameters" + constant 0. Unrecognized functions emit a null MCALL (no-op), so the argument value leaks through as the result — ported bug-for-bug. |
| `UOP` / `UOP::Exec` / `UOP::Format` | `libeval_compiler::Uop` | **Ported**: PUSH_VAR / PUSH_VALUE / MCALL; binary/unary mask dispatch; string operands coerce to 0.0 in arithmetic; `==`/`!=` swap direction when arg2 is UNDEFINED; type-mismatch reporting only when the context has an error callback; `getOpResultUnits` heuristic; unknown ops are no-ops (a top-level `TR_ARG_LIST` leaves the stack unbalanced → result 0). |
| `UCODE` (`Run`, `Dump`, `AddOp`) | `libeval_compiler::Ucode` | **Ported**. `Run`'s `try/catch → 0` has no Rust equivalent (functions report through the context instead of throwing); the `SP != 1 → 0` "corrupted stack" path is ported (without the `wxASSERT`). |
| `UCODE::CreateVarRef` / `CreateFuncCall` (virtuals) | `libeval_compiler::Resolver` trait | **Ported** as a trait passed to `compile` (Rust has no implementation inheritance). `NullResolver` = base-class behaviour. |
| `VAR_REF` | `libeval_compiler::VarRef` trait | **Ported** (`var_type`, `get_value(ctx)`), plus `as_any()` for downcasting (replaces the C++ `void* self` passed to functions). |
| `FUNC_CALL_REF` | `libeval_compiler::FuncCallRef` (`Rc<dyn Fn(&mut Context, Option<&dyn VarRef>)>`) | **Ported**. |
| `CONTEXT` | `libeval_compiler::Context` | **Ported** (stack, `Pop` underflow → "Malformed expression" + undefined value, error callback). `AllocValue`/`StoreValue` arena is unnecessary (values are value-typed). `user_data: Box<dyn Any>` replaces C++ subclassing (`PCBEXPR_CONTEXT` items). |
| `VALUE` | `libeval_compiler::Value` | **Ported**: numeric/string/null/undefined/parse-error types, units tag, wildcard flag, deferred (lazy, cached-once) double/string evaluation, `EqualTo`/`NotEqualTo` (case-insensitive; wildcard honoured only on the right operand via `WildCompareString`; UNDEFINED equal to nothing and *also* not-equal to nothing; NULL == NULL). `Set(double/string/VALUE)` quirks ported (deferred state not cleared / not copied). |
| `UNIT_RESOLVER` | `libeval_compiler::UnitResolver` trait + `DefaultUnitResolver` | **Ported** (units list, types list, message, `Convert`). |
| `ERROR_STATUS` / `COMPILATION_STAGE` | `ErrorStatus` (thiserror) / `CompilationStage` | **Ported**; error messages byte-identical to the (untranslated) C++ strings, including the `"Missing units for '%s'| (%s)"` `|` quirk. |
| `newNode`, GC lists (`GcItem`), `freeTree`, `prepareTree` | — | **Deliberately omitted**: memory management replaced by ownership; `prepareTree`'s lemon-workaround (clearing func-name leaves) is unnecessary with a clean parser. |
| `formatOpName`, `dumpNode`, debug tracing | `format_op_name`, `Uop::format`, `Ucode::dump` | Format/dump ported; `wxLogTrace` debug spew omitted. |
| `common/string_utils.cpp::WildCompareString` | `src/string_utils.rs::wild_compare_string` | **Ported** exactly (incl. backtracking algorithm). |
| `common/eda_units.cpp::DoubleValueFromString` (unit-less + IU-scale variants), `FromUserUnit`, `*_TO_IU` macros; `include/base_units.h::EDA_IU_SCALE`/`pcbIUScale` | `src/eda_units.rs` | **Ported** for the paths reachable from libeval (`EDA_DATA_TYPE::DISTANCE`, i.e. one `FromUserUnit` application; in-string unit-designator override incl. `oz`, `ra`, µm variants, time units with the C++ `if`/`else if` bug kept). Other `EDA_DATA_TYPE`s (AREA/VOLUME…), `ToUserUnit`, formatting — omitted (not used by libeval). |
| `pcbnew/pcbexpr_evaluator.cpp::PCBEXPR_UNIT_RESOLVER`, `PCBEXPR_UNITLESS_RESOLVER` | `src/pcbexpr_units.rs::PcbUnitResolver`, `PcbUnitlessResolver` | **Ported** (mil/mm/in/deg/fs/ps, pcb IU scale 1 nm; `wxAtof` prefix-parse semantics; the unitless resolver inheriting the non-empty units message is kept). The rest of `pcbexpr_evaluator`/`pcbexpr_functions` (board introspection, DRC functions) belongs to the future DRC crate. |

## Tests ported

| C++ test | Rust |
|---|---|
| `qa/tests/pcbnew/test_libeval_compiler.cpp` — `SimpleExpressions` (all 17 cases), `IntrospectedProperties` (all 11 cases), `InNetChainClassWildcard` (all 8 cases), `testEvalExpr` harness | `tests/test_libeval_compiler.rs` (board objects emulated by `TestResolver`/`TestVarRef`/`BoardData` over `Context::user_data`) |
| `qa/tools/libeval_compiler/libeval_compiler_test.cpp` (active expression) | folded into `introspected_properties` |

Additional Rust-only tests: arithmetic precedence table, lemon-precedence
quirks (`&&`/`||` inversion, `!` level, `%nonassoc` chains), string-compare
semantics (case-insensitivity, one-sided wildcard, string→0.0 coercion,
escapes, unterminated strings), unit-suffix handling (mm/mil/in/deg,
missing-units diagnostics), error tables (19 parse-error inputs + codegen
diagnostics), method-call argument order, zero-arg methods, deferred `Value`
evaluation, `EqualTo`/`NotEqualTo` corner cases. Property tests
(`tests/proptest_eval.rs`): VM vs tree-walk reference equivalence on random
well-formed expressions and flat operator chains; no-panic fuzzing over ASCII,
unicode, and expression-shaped token soup.

## Semantic deviations (all intentional)

1. **Parser implementation**: precedence-climbing instead of generated LALR
   tables. Precedence/associativity and error behaviour follow grammar.lemon;
   `nt` chains at the same `%nonassoc` level (e.g. `1 < 2 < 3`, `A.B.C`)
   produce "Syntax error" exactly as lemon's ERROR action does.
2. **`srcPos`**: node positions are the start of the lookahead token at node
   creation (≈ the C++, where reductions run after the lookahead is read).
   Exact column numbers of diagnostics may differ by a few characters in
   pathological inputs; messages are identical.
3. **Recursion/stack limits**: the C++ VM stack is a fixed `VALUE*[100]` that
   overruns silently (UB); we use a growable `Vec`. The parser caps nesting at
   256 (lemon's default stack is 100) and reports "Syntax error" instead of
   overflowing.
4. **`VALUE::EqualTo(CONTEXT*, …)`**: the unused `CONTEXT*` parameter is
   dropped; case-insensitive comparison uses Unicode `to_lowercase`/
   `to_uppercase` (wxString uses per-character folding — identical for ASCII).
5. **Value sharing**: C++ shares `VALUE*` between the UOP stream and the
   stack; `Value` is `Clone` (deferred closures `Rc`-shared). Observable
   behaviour is the same except a deferred lambda may run once per clone
   rather than once globally (lambdas are pure in practice).
6. **Preflight error callback**: errors raised by a function during preflight
   are collected and reported after the call rather than re-entrantly during
   it (same diagnostics, same positions).
7. **`Run()` exception guard**: C++ catches C++ exceptions and returns 0;
   Rust functions cannot throw — they report through the context callback.
8. **"Unrecognized character '%c'"** prints the full Unicode character rather
   than a truncated `(char)` cast.
9. **Threading note**: the C++ copies string values per-thread before pushing
   (wxString cache race); `Value` is value-typed so the copy is inherent.
   `Ucode`/`Context` are not `Sync` (deferred closures are `Rc`) — concurrent
   DRC evaluation would use one `Context` per thread plus a `Send` ucode,
   which can be revisited when the DRC crate lands.
