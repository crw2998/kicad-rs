//! `SCH_LINE` (`eeschema/sch_line.h`, `eeschema/sch_line.cpp`) and the
//! default line widths (`eeschema/default_values.h`).

use kicad_eda::StrokeParams;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;

/// `DEFAULT_LINE_WIDTH_MILS` (`default_values.h:51`).
pub const DEFAULT_LINE_WIDTH_MILS: i32 = 6;
/// `DEFAULT_WIRE_WIDTH_MILS` (`default_values.h:54`).
pub const DEFAULT_WIRE_WIDTH_MILS: i32 = 6;
/// `DEFAULT_BUS_WIDTH_MILS` (`default_values.h:57`).
pub const DEFAULT_BUS_WIDTH_MILS: i32 = 12;

/// `SCH_LINE` — a wire, bus or graphic line, depending on the layer.
#[derive(Debug, Clone, PartialEq)]
pub struct SchLine {
    /// Flattened `SCH_ITEM` state — the layer is one of `LAYER_WIRE`,
    /// `LAYER_BUS` or `LAYER_NOTES`.
    pub common: SchItemCommon,
    /// `m_start`.
    pub start: Vector2I,
    /// `m_end`.
    pub end: Vector2I,
    /// `m_stroke` (ctor: width 0, style DEFAULT, color UNSPECIFIED,
    /// `sch_line.cpp:57`).
    pub stroke: StrokeParams,
}

impl Default for SchLine {
    fn default() -> Self {
        SchLine::new(Vector2I::new(0, 0), SchLayerId::Notes)
    }
}

impl SchLine {
    /// `SCH_LINE::SCH_LINE( const VECTOR2I&, int layer )`
    /// (`sch_line.cpp:52`): start == end == pos, zero-width default stroke;
    /// any layer other than `LAYER_WIRE` / `LAYER_BUS` falls back to
    /// `LAYER_NOTES`.
    pub fn new(pos: Vector2I, layer: SchLayerId) -> Self {
        let layer = match layer {
            SchLayerId::Wire => SchLayerId::Wire,
            SchLayerId::Bus => SchLayerId::Bus,
            _ => SchLayerId::Notes,
        };

        SchLine {
            common: SchItemCommon::new(layer),
            start: pos,
            end: pos,
            stroke: StrokeParams::default(),
        }
    }

    /// `SCH_LINE::IsWire()` — layer test.
    pub fn is_wire(&self) -> bool {
        self.common.layer == SchLayerId::Wire
    }

    /// `SCH_LINE::IsBus()` — layer test.
    pub fn is_bus(&self) -> bool {
        self.common.layer == SchLayerId::Bus
    }

    /// `SCH_LINE::IsGraphicLine()` — layer test.
    pub fn is_graphic_line(&self) -> bool {
        self.common.layer == SchLayerId::Notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_eda::LineStyle;

    #[test]
    fn line_defaults() {
        // sch_line.cpp:52-66
        let l = SchLine::new(Vector2I::new(10, 20), SchLayerId::Wire);
        assert_eq!(l.start, Vector2I::new(10, 20));
        assert_eq!(l.end, Vector2I::new(10, 20));
        assert_eq!(l.stroke.width, 0);
        assert_eq!(l.stroke.line_style, LineStyle::Default);
        assert!(l.is_wire());
        assert!(!l.is_bus());

        // Any other layer becomes LAYER_NOTES.
        let g = SchLine::new(Vector2I::new(0, 0), SchLayerId::Junction);
        assert!(g.is_graphic_line());
    }
}
