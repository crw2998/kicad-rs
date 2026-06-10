//! `PCB_GENERATOR` (`pcbnew/pcb_generator.h`) — a generated object (e.g. a
//! tuning pattern), serialized as `(generated ...)`.
//!
//! The C++ stores its parameters in a `STRING_ANY_MAP` (string → `wxAny`);
//! the writer dispatches on the runtime type (`pcb_io_kicad_sexpr.cpp:2662`).
//! The Rust model uses [`GeneratorPropValue`] with the same variants.

use std::collections::BTreeMap;

use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;

use crate::pcb_group::PcbGroup;

/// One `wxAny` property value as serialized by the `(generated)` writer.
#[derive(Debug, Clone, PartialEq)]
pub enum GeneratorPropValue {
    /// `double` / `int` / `long` / `long long` — all written as `%.10g`.
    Number(f64),
    Bool(bool),
    /// `VECTOR2I` — written as `(key (xy x y))`.
    Point(Vector2I),
    /// `SHAPE_LINE_CHAIN` — written as `(key (pts ...))`.
    Chain(ShapeLineChain),
    /// `wxString` / `std::string`.
    String(String),
}

/// `PCB_GENERATOR` (`pcb_generator.h:43`) — a PCB_GROUP plus generator
/// metadata. (`m_updateOrder` is `#ifdef GENERATOR_ORDER` and not built.)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PcbGenerator {
    /// `PCB_GROUP` base (members + name).
    pub group: PcbGroup,
    /// `m_generatorType` (e.g. "tuning_pattern").
    pub generator_type: String,
    /// `m_origin`.
    pub origin: Vector2I,
    /// `GetProperties()` map.
    pub properties: BTreeMap<String, GeneratorPropValue>,
}
