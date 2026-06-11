//! Shared plumbing for the clearance-group providers (copper / physical /
//! hole-to-hole / edge / solder-mask / sliver / disallow / creepage): the
//! violation construction + reporting glue between [`crate::board_adapter`]
//! and the `DRC_TEST_PROVIDER::reportViolation` family.

use std::cell::RefCell;
use std::rc::Rc;

use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::board_adapter::{BoardSnapshot, RunState};
use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::{DrcConstraint, Severity};
use crate::test_provider::DrcTestContext;

/// The per-provider run context: snapshot + mutable run state.
pub struct ClearanceRun {
    pub snap: Rc<BoardSnapshot>,
    pub state: Rc<RefCell<RunState>>,
}

impl ClearanceRun {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        ClearanceRun { snap, state }
    }

    /// `IsErrorLimitExceeded`.
    pub fn limit_exceeded(&self, code: DrcCode) -> bool {
        self.state.borrow().is_error_limit_exceeded(code)
    }

    pub fn report_all_track_errors(&self) -> bool {
        self.state.borrow().report_all_track_errors
    }

    /// `GetDRCEpsilon`-adjusted clearance: `std::max( 0, c - m_drcEpsilon )`.
    pub fn sub_e(&self, clearance: i32) -> i32 {
        0.max(clearance - self.snap.drc_epsilon)
    }

    /// Construct + report a violation. `detail` is appended to the code title
    /// (`SetErrorDetail`); `message` overrides the whole message
    /// (`SetErrorMessage`). Item ids are translated to UUIDs.
    #[allow(clippy::too_many_arguments)]
    pub fn report(
        &self,
        code: DrcCode,
        detail: Option<String>,
        message: Option<String>,
        item_ids: &[usize],
        constraint: Option<&DrcConstraint>,
        pos: Vector2I,
        layer: PcbLayerId,
    ) {
        let mut violation = DrcViolation::create(code);

        if let Some(msg) = message {
            violation.error_message = msg;
        } else if let Some(detail) = detail {
            violation.error_message = format!("{} {}", code.title(), detail);
        }

        violation.ids = item_ids.iter().map(|&id| self.snap.items[id].uuid.clone()).collect();

        let mut rule_severity = Severity::Undefined;
        if let Some(c) = constraint {
            if c.parent_rule.is_some() {
                violation.set_violating_rule(c.parent_rule_name.clone());
            }
            rule_severity = c.severity();
        }

        self.state.borrow_mut().report_violation(violation, pos, layer, rule_severity);
    }

    /// Report with explicit UUIDs (for synthetic items like rule names).
    #[allow(clippy::too_many_arguments)]
    pub fn report_uuids(
        &self,
        code: DrcCode,
        detail: Option<String>,
        message: Option<String>,
        uuids: Vec<String>,
        constraint: Option<&DrcConstraint>,
        pos: Vector2I,
        layer: PcbLayerId,
    ) {
        let mut violation = DrcViolation::create(code);
        if let Some(msg) = message {
            violation.error_message = msg;
        } else if let Some(detail) = detail {
            violation.error_message = format!("{} {}", code.title(), detail);
        }
        violation.ids = uuids;

        let mut rule_severity = Severity::Undefined;
        if let Some(c) = constraint {
            if c.parent_rule.is_some() {
                violation.set_violating_rule(c.parent_rule_name.clone());
            }
            rule_severity = c.severity();
        }
        self.state.borrow_mut().report_violation(violation, pos, layer, rule_severity);
    }

    /// Copy the violations recorded since `start` into the registry sink.
    pub fn flush_into(&self, ctx: &mut DrcTestContext, start: usize) {
        let state = self.state.borrow();
        for record in &state.violations[start..] {
            ctx.report_violation(record.item.clone());
        }
    }

    /// Canonical pair ordering for reporting (the C++ swaps so the lower
    /// `m_Uuid` comes first).
    pub fn ordered_pair(&self, a: usize, b: usize) -> (usize, usize) {
        if self.snap.items[a].uuid > self.snap.items[b].uuid {
            (b, a)
        } else {
            (a, b)
        }
    }
}
