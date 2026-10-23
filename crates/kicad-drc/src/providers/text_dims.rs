//! Port of `drc_test_provider_text_dims.cpp`.
//!
//! Text dimension tests: text height (`DRCE_TEXT_HEIGHT`) and text thickness
//! (`DRCE_TEXT_THICKNESS`) against the `TEXT_HEIGHT` / `TEXT_THICKNESS`
//! constraints.
//!
//! ## Deviation: outline (TrueType) font thickness
//! The C++ thickness check has two branches: stroke fonts compare
//! `GetEffectiveTextPenWidth()` against min/max; outline fonts deflate/inflate
//! each glyph polygon to detect "collapsed" (insufficient stroke weight)
//! glyphs. The glyph-collapse branch needs the font-render cache and glyph
//! polygon ops that the Rust port does not (yet) model. This provider ports the
//! **height** check and the **stroke-font thickness** check in full; for
//! outline-font items the caller signals `is_outline_font` and an optional
//! pre-computed `outline_font_collapsed` result (so a host with the font layer
//! can still surface the violation). See COVERAGE.md.

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::DrcConstraintType;
use crate::item::DrcItem;
use crate::test_provider::{DrcTestContext, DrcTestProvider};
use kicad_pcb::layer_ids::PcbLayerId;

use super::{format_msg_distance, severity_is_ignore};

/// Input snapshot for one text-like item (field / text / textbox / table cell
/// / dimension).
#[derive(Debug, Clone)]
pub struct TextInput {
    pub item: DrcItem,
    pub uuid: String,
    pub layer: PcbLayerId,
    /// `IsVisible()`: invisible text is skipped entirely.
    pub visible: bool,
    /// `GetTextSize().y`, IU.
    pub height: i32,
    /// Stroke-font effective pen width (`GetEffectiveTextPenWidth()`), IU.
    pub pen_width: i32,
    /// `GetDrawFont()->IsOutline()`.
    pub is_outline_font: bool,
    /// For outline fonts only: pre-computed glyph-collapse result from a host
    /// that owns the font layer (`None` → not evaluated / treated as no
    /// violation).
    pub outline_font_collapsed: Option<bool>,
}

/// `DRC_TEST_PROVIDER_TEXT_DIMS`.
pub struct TextDimsProvider {
    texts: Vec<TextInput>,
}

impl TextDimsProvider {
    pub fn new(texts: Vec<TextInput>) -> Self {
        TextDimsProvider { texts }
    }
}

impl DrcTestProvider for TextDimsProvider {
    fn name(&self) -> &str {
        "text_dimensions"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        // NOTE(kicad parity): `DRC_TEST_PROVIDER_TEXT_DIMS::Run` returns when
        // neither a TEXT_HEIGHT nor a TEXT_THICKNESS constraint exists ("No text
        // height or text thickness constraints found. Tests not run."). Without
        // them `EvalRules` returns null constraints (no min/max), so the loop
        // could not report anything anyway.
        if !ctx.engine.has_rules_for_constraint_type(DrcConstraintType::TextHeight)
            && !ctx.engine.has_rules_for_constraint_type(DrcConstraintType::TextThickness)
        {
            return true;
        }

        for text in &self.texts {
            if !text.visible {
                continue;
            }
            check_text_thickness(ctx, text);
            check_text_height(ctx, text);
        }
        true
    }
}

fn check_text_height(ctx: &mut DrcTestContext, text: &TextInput) {
    let constraint =
        ctx.engine
            .eval_rules(DrcConstraintType::TextHeight, Some(&text.item), None, text.layer);

    if severity_is_ignore(constraint.severity()) {
        return;
    }

    let actual = text.height;
    let value = constraint.value();

    if value.has_min() && actual < value.min() {
        let mut drc = DrcViolation::create(DrcCode::TextHeight);
        drc.error_message = format_msg_distance(
            "({} min height {}; actual {})",
            &constraint.name(),
            value.min(),
            actual,
        );
        drc.set_items(vec![text.uuid.clone()]);
        super::set_violating_rule(&mut drc, &constraint);
        ctx.report_violation(drc);
    }

    if value.has_max() && actual > value.max() {
        let mut drc = DrcViolation::create(DrcCode::TextHeight);
        drc.error_message = format_msg_distance(
            "({} max height {}; actual {})",
            &constraint.name(),
            value.max(),
            actual,
        );
        drc.set_items(vec![text.uuid.clone()]);
        super::set_violating_rule(&mut drc, &constraint);
        ctx.report_violation(drc);
    }
}

fn check_text_thickness(ctx: &mut DrcTestContext, text: &TextInput) {
    let constraint =
        ctx.engine
            .eval_rules(DrcConstraintType::TextThickness, Some(&text.item), None, text.layer);

    if severity_is_ignore(constraint.severity()) {
        return;
    }

    let value = constraint.value();

    if text.is_outline_font {
        // Outline-font glyph-collapse path (see module docs). Only meaningful
        // when a positive min thickness is set.
        if !value.has_min() || value.min() <= 0 {
            return;
        }

        if text.outline_font_collapsed == Some(true) {
            let mut drc = DrcViolation::create(DrcCode::TextThickness);
            drc.error_message =
                "(TrueType font characters with insufficient stroke weight)".to_string();
            drc.set_items(vec![text.uuid.clone()]);
            super::set_violating_rule(&mut drc, &constraint);
            ctx.report_violation(drc);
        }
        return;
    }

    let actual = text.pen_width;

    if value.has_min() && actual < value.min() {
        let mut drc = DrcViolation::create(DrcCode::TextThickness);
        drc.error_message = format_msg_distance(
            "({} min thickness {}; actual {})",
            &constraint.name(),
            value.min(),
            actual,
        );
        drc.set_items(vec![text.uuid.clone()]);
        super::set_violating_rule(&mut drc, &constraint);
        ctx.report_violation(drc);
    }

    if value.has_max() && actual > value.max() {
        let mut drc = DrcViolation::create(DrcCode::TextThickness);
        drc.error_message = format_msg_distance(
            "({} max thickness {}; actual {})",
            &constraint.name(),
            value.max(),
            actual,
        );
        drc.set_items(vec![text.uuid.clone()]);
        super::set_violating_rule(&mut drc, &constraint);
        ctx.report_violation(drc);
    }
}
