//! Port of `drc_rule_condition.cpp`/`.h`: [`DrcRuleCondition`]
//! (`DRC_RULE_CONDITION`).
//!
//! A condition wraps an expression string, compiles it through the
//! [`kicad_eval`] PCB-expression compiler ([`crate::pcbexpr`]) into a u-code,
//! and evaluates it against a pair of board items. As in the C++, conditions
//! are commutative: if the expression is false for `(a, b)` it is retried for
//! `(b, a)`.

use std::rc::Rc;

use kicad_eval::libeval_compiler::{Compiler, Context, Ucode};
use kicad_eval::pcbexpr_units::PcbUnitResolver;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_rule::DrcConstraintType;
use crate::item::{DrcItem, KicadT};
use crate::pcbexpr::{
    expression_has_geometry_dependent_functions, GeometryProvider, PcbExprContext,
    PcbExprResolver,
};

/// Port of `DRC_RULE_CONDITION`.
pub struct DrcRuleCondition {
    expression: String,
    ucode: Option<Rc<Ucode>>,
    has_geometry_dependent: bool,
}

impl std::fmt::Debug for DrcRuleCondition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrcRuleCondition")
            .field("expression", &self.expression)
            .field("compiled", &self.ucode.is_some())
            .finish()
    }
}

impl Clone for DrcRuleCondition {
    fn clone(&self) -> Self {
        // The compiled u-code is shared (Rc); cloning a condition shares it.
        DrcRuleCondition {
            expression: self.expression.clone(),
            ucode: self.ucode.clone(),
            has_geometry_dependent: self.has_geometry_dependent,
        }
    }
}

impl DrcRuleCondition {
    /// `DRC_RULE_CONDITION( const wxString& aExpression )`.
    pub fn new(expression: impl Into<String>) -> Self {
        DrcRuleCondition {
            expression: expression.into(),
            ucode: None,
            has_geometry_dependent: false,
        }
    }

    pub fn expression(&self) -> &str {
        &self.expression
    }

    pub fn set_expression(&mut self, expression: impl Into<String>) {
        self.expression = expression.into();
        self.ucode = None;
    }

    /// `HasGeometryDependentFunctions()`.
    pub fn has_geometry_dependent_functions(&self) -> bool {
        self.has_geometry_dependent
    }

    /// `Compile()`. Returns `Ok(())` on success; `Err(messages)` collects the
    /// compiler's diagnostics (the C++ reports them through a `REPORTER`).
    /// Mirroring the C++, only tokenizer/parser failures make `Compile()`
    /// return false; codegen diagnostics are still returned but the condition
    /// is considered compiled.
    pub fn compile(&mut self) -> Result<(), Vec<String>> {
        self.has_geometry_dependent =
            expression_has_geometry_dependent_functions(&self.expression);

        let mut compiler = Compiler::with_unit_resolver(Box::new(PcbUnitResolver));
        let errors: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
        let sink = Rc::clone(&errors);
        compiler.set_error_callback(Box::new(move |msg, _off| {
            sink.borrow_mut().push(msg.to_string());
        }));

        let mut ucode = Ucode::new();
        let mut preflight = Context::new();
        preflight.set_user_data(Box::new(PcbExprContext::new(
            DrcConstraintType::Null,
            PcbLayerId::FCu,
        )));

        let resolver = PcbExprResolver;
        let parsed_ok = compiler.compile(
            &self.expression,
            &mut ucode,
            &mut preflight,
            &resolver,
        );

        self.ucode = Some(Rc::new(ucode));

        let msgs = errors.borrow().clone();

        if !parsed_ok {
            return Err(msgs);
        }

        // Codegen diagnostics (unknown item/property/function, missing units)
        // are non-fatal but surfaced to the caller.
        if msgs.is_empty() {
            Ok(())
        } else {
            Err(msgs)
        }
    }

    /// `EvaluateFor()`. Empty expression is always true. Conditions are
    /// commutative when `b` is present.
    pub fn evaluate_for(
        &self,
        a: Option<&DrcItem>,
        b: Option<&DrcItem>,
        constraint: DrcConstraintType,
        layer: PcbLayerId,
        geometry: Option<Rc<dyn GeometryProvider>>,
    ) -> bool {
        if self.expression.is_empty() {
            return true;
        }
        self.evaluate_for_shared(&SharedItems::new(a, b), constraint, layer, geometry)
    }

    /// [`Self::evaluate_for`] on items already prepared by [`SharedItems`], so
    /// one `EvalRules` call copies its two items once for all the rule
    /// conditions it evaluates, not once per condition.
    pub fn evaluate_for_shared(
        &self,
        items: &SharedItems,
        constraint: DrcConstraintType,
        layer: PcbLayerId,
        geometry: Option<Rc<dyn GeometryProvider>>,
    ) -> bool {
        if self.expression.is_empty() {
            return true;
        }

        let Some(ucode) = &self.ucode else {
            return false;
        };

        if self.run(ucode, items.a.clone(), items.b.clone(), constraint, layer, geometry.clone()) {
            return true;
        }

        if items.b.is_some() {
            // Commutative retry with the items swapped.
            return self.run(ucode, items.b.clone(), items.a.clone(), constraint, layer, geometry);
        }

        false
    }

    fn run(
        &self,
        ucode: &Ucode,
        a: Option<Rc<DrcItem>>,
        b: Option<Rc<DrcItem>>,
        constraint: DrcConstraintType,
        layer: PcbLayerId,
        geometry: Option<Rc<dyn GeometryProvider>>,
    ) -> bool {
        let mut ctx = Context::new();
        let mut pcb_ctx = PcbExprContext::new(constraint, layer);

        pcb_ctx.items[0] = a;
        pcb_ctx.items[1] = b;
        pcb_ctx.geometry = geometry;

        ctx.set_user_data(Box::new(pcb_ctx));

        ucode.run(&mut ctx).as_double() != 0.0
    }
}

/// The item pair a condition is evaluated against, copied once (the
/// expression context owns its items) with the teardrop-zone-as-track type
/// override already applied.
pub struct SharedItems {
    a: Option<Rc<DrcItem>>,
    b: Option<Rc<DrcItem>>,
}

impl SharedItems {
    pub fn new(a: Option<&DrcItem>, b: Option<&DrcItem>) -> Self {
        // Teardrop-area zones are treated as tracks for rule matching.
        SharedItems {
            a: a.cloned().map(with_teardrop_override).map(Rc::new),
            b: b.cloned().map(with_teardrop_override).map(Rc::new),
        }
    }
}

/// Apply the teardrop-zone-as-track type override (mirrors
/// `DRC_RULE_CONDITION::EvaluateFor`'s `SetTypeOverride`).
fn with_teardrop_override(mut item: DrcItem) -> DrcItem {
    if item.is_teardrop_for_override() {
        item.type_override = Some(KicadT::Trace);
    }
    item
}
