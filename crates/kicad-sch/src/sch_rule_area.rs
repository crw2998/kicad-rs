//! `SCH_RULE_AREA` (`eeschema/sch_rule_area.h`).
//!
//! A rule area is a `SCH_SHAPE` polygon on `LAYER_RULE_AREAS` with
//! per-area exclusion flags (file version 20250610+).  The directive /
//! contained-item caches are runtime connectivity state and not ported.

use kicad_eda::eda_shape::{FillT, ShapeT};

use crate::layer_ids::SchLayerId;
use crate::sch_shape::SchShape;

/// `SCH_RULE_AREA`.
#[derive(Debug, Clone)]
pub struct SchRuleArea {
    /// The underlying `SCH_SHAPE` (always a `POLY` on `LAYER_RULE_AREAS`).
    pub shape: SchShape,
    /// `m_excludedFromSim` (ctor default false, `sch_rule_area.h:45`).
    pub excluded_from_sim: bool,
    /// `m_excludedFromBOM` (ctor default false).
    pub excluded_from_bom: bool,
    /// `m_excludedFromBoard` (ctor default false).
    pub excluded_from_board: bool,
    /// `m_DNP` (ctor default false).
    pub dnp: bool,
}

impl Default for SchRuleArea {
    /// `SCH_RULE_AREA::SCH_RULE_AREA()` (`sch_rule_area.h:43`):
    /// `SCH_SHAPE( POLY, LAYER_RULE_AREAS, 0, NO_FILL )`, all flags false.
    fn default() -> Self {
        SchRuleArea {
            shape: SchShape::new(ShapeT::Poly, SchLayerId::RuleAreas, 0, FillT::NoFill),
            excluded_from_sim: false,
            excluded_from_bom: false,
            excluded_from_board: false,
            dnp: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_area_defaults() {
        // sch_rule_area.h:43-51
        let r = SchRuleArea::default();
        assert_eq!(r.shape.common.layer, SchLayerId::RuleAreas);
        assert_eq!(r.shape.shape.shape, ShapeT::Poly);
        assert_eq!(r.shape.shape.fill, FillT::NoFill);
        assert!(!r.excluded_from_sim);
        assert!(!r.excluded_from_bom);
        assert!(!r.excluded_from_board);
        assert!(!r.dnp);
    }
}
