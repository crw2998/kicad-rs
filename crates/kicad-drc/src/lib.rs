//! # kicad-drc
//!
//! Rust port of the KiCad DRC **engine layer** (Phase 3). This crate provides
//! the rules language, expression context, constraint resolution and reporting
//! types that the per-check geometry providers (wave 2) build on top of.
//!
//! C++ sources of truth (under `pcbnew/drc/` unless noted):
//! - [`drc_rule`] ← `drc_rule.h/.cpp`
//! - [`drc_rule_condition`] ← `drc_rule_condition.cpp`
//! - [`drc_rule_parser`] + [`drc_rules_lexer`] ← `drc_rule_parser.cpp`,
//!   `common/drc_rules.keywords`
//! - [`pcbexpr`] ← `pcbnew/pcbexpr_evaluator.cpp`, `pcbnew/pcbexpr_functions.cpp`
//! - [`engine`] ← `drc_engine.cpp`
//! - [`drc_item`] ← `drc_item.cpp`
//! - [`report`] ← `drc_report.cpp`, `include/rc_json_schema.h`
//! - [`test_provider`] ← `drc_test_provider.h`
//!
//! ## How wave-2 providers plug in
//! A check is a module implementing [`test_provider::DrcTestProvider`]; an
//! aggregator registers instances into a
//! [`test_provider::DrcTestProviderRegistry`]. Each provider's `run` receives a
//! [`test_provider::DrcTestContext`] exposing the [`engine::DrcEngine`] (call
//! [`engine::DrcEngine::eval_rules`] to resolve a constraint for an item pair)
//! and a violation sink. Geometry-dependent expression functions
//! (`intersectsArea`, courtyards, …) read through a
//! [`pcbexpr::GeometryProvider`] hook installed on the engine, so a provider
//! that owns the board geometry can answer them. Items are passed as
//! [`item::DrcItem`] snapshots (build them from `kicad-pcb` structs).

#![forbid(unsafe_code)]

pub mod board_adapter;
pub mod drc_item;
pub mod drc_rule;
pub mod drc_rule_condition;
pub mod drc_rule_parser;
pub mod drc_rules_lexer;
pub mod engine;
pub mod item;
pub mod pcbexpr;
pub mod providers;
pub mod report;
pub mod run_all;
pub mod test_provider;

pub use drc_item::{DrcCode, DrcItem as DrcViolationItem, DRCE_TABLE};
pub use drc_rule::{
    ConstraintOption, DrcConstraint, DrcConstraintType, DrcImplicitSource, DrcRule, Severity,
    ZoneConnection,
};
pub use drc_rule_condition::DrcRuleCondition;
pub use drc_rule_parser::{DrcParseError, DrcRulesParser, Reporter};
pub use engine::{
    match_dp_suffix, DpMatch, DrcEngine, KeepoutZoneInfo, NetClassInfo, MAXIMUM_CLEARANCE,
};
pub use item::{DrcItem, KicadT, PadKind, ViaKind};
pub use pcbexpr::{GeometryProvider, PcbExprContext, PcbExprResolver};
pub use report::{AffectedItem, DrcReport, ResolvedViolation};
pub use test_provider::{DrcTestContext, DrcTestProvider, DrcTestProviderRegistry};
