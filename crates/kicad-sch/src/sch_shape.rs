//! `SCH_SHAPE` (`eeschema/sch_shape.h`, `eeschema/sch_shape.cpp`) — an
//! `EDA_SHAPE` placed on a schematic layer; also the base of `SCH_TEXTBOX`
//! and `SCH_RULE_AREA`.

use kicad_eda::eda_shape::{EdaShape, FillT, ShapeT};

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;

/// `SCH_SHAPE`.
#[derive(Debug, Clone)]
pub struct SchShape {
    /// Flattened `SCH_ITEM` state.
    pub common: SchItemCommon,
    /// Flattened `EDA_SHAPE` state (stroke, fill, geometry).
    pub shape: EdaShape,
}

impl Default for SchShape {
    /// `SCH_SHAPE( SHAPE_T aShape = UNDEFINED, SCH_LAYER_ID aLayer =
    /// LAYER_NOTES, int aLineWidth = 0, FILL_T aFillType = NO_FILL, … )`
    /// (`sch_shape.h:36`, `sch_shape.cpp:44`).
    fn default() -> Self {
        SchShape::new(ShapeT::Undefined, SchLayerId::Notes, 0, FillT::NoFill)
    }
}

impl SchShape {
    /// `SCH_SHAPE::SCH_SHAPE( SHAPE_T, SCH_LAYER_ID, int, FILL_T, KICAD_T )`
    /// (`sch_shape.cpp:44`).
    pub fn new(shape: ShapeT, layer: SchLayerId, line_width: i32, fill: FillT) -> Self {
        SchShape {
            common: SchItemCommon::new(layer),
            shape: EdaShape::new(shape, line_width, fill),
        }
    }
}

/// Fill-mode token used by the schematic format — `formatFill`
/// (`sch_io_kicad_sexpr_common.cpp:33`).
pub fn fill_mode_token(fill: FillT) -> &'static str {
    match fill {
        FillT::NoFill => "none",
        FillT::FilledShape => "outline",
        FillT::FilledWithBgBodycolor => "background",
        FillT::FilledWithColor => "color",
        FillT::Hatch => "hatch",
        FillT::ReverseHatch => "reverse_hatch",
        FillT::CrossHatch => "cross_hatch",
    }
}

/// Inverse of [`fill_mode_token`] (the parser's `(fill (type …))` mapping).
pub fn fill_mode_from_token(token: &str) -> Option<FillT> {
    Some(match token {
        "none" => FillT::NoFill,
        "outline" => FillT::FilledShape,
        "background" => FillT::FilledWithBgBodycolor,
        "color" => FillT::FilledWithColor,
        "hatch" => FillT::Hatch,
        "reverse_hatch" => FillT::ReverseHatch,
        "cross_hatch" => FillT::CrossHatch,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shape() {
        // sch_shape.h:36 default args
        let s = SchShape::default();
        assert_eq!(s.common.layer, SchLayerId::Notes);
        assert_eq!(s.shape.shape, ShapeT::Undefined);
        assert_eq!(s.shape.fill, FillT::NoFill);
        assert_eq!(s.shape.stroke.width, 0);
    }

    #[test]
    fn fill_token_round_trip() {
        for fill in [
            FillT::NoFill,
            FillT::FilledShape,
            FillT::FilledWithBgBodycolor,
            FillT::FilledWithColor,
            FillT::Hatch,
            FillT::ReverseHatch,
            FillT::CrossHatch,
        ] {
            assert_eq!(fill_mode_from_token(fill_mode_token(fill)), Some(fill));
        }
        assert_eq!(fill_mode_from_token("bogus"), None);
    }
}
