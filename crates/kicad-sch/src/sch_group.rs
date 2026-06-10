//! `SCH_GROUP` (`eeschema/sch_group.h`, `eeschema/sch_group.cpp`) over the
//! `EDA_GROUP` mixin (`common/eda_group.h`).
//!
//! The C++ keeps live `EDA_ITEM*` member pointers; the file format stores
//! member UUIDs, which is what the data model keeps.

use kicad_core::kiid::Kiid;
use kicad_eda::LibId;

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;

/// `SCH_GROUP`.
#[derive(Debug, Clone, PartialEq)]
pub struct SchGroup {
    /// Flattened `SCH_ITEM` state (layer `LAYER_GROUP`,
    /// `sch_group.cpp:45`).
    pub common: SchItemCommon,
    /// `EDA_GROUP::m_name` — optional group name.
    pub name: String,
    /// `EDA_GROUP::m_items` — members by UUID (file `(members …)` list).
    pub members: Vec<Kiid>,
    /// `EDA_GROUP::m_designBlockLibId` — optional link to a design block
    /// (file version 20250513+).
    pub design_block_lib_id: LibId,
}

impl Default for SchGroup {
    /// `SCH_GROUP::SCH_GROUP()` (`sch_group.cpp:43`).
    fn default() -> Self {
        SchGroup {
            common: SchItemCommon::new(SchLayerId::Group),
            name: String::new(),
            members: Vec::new(),
            design_block_lib_id: LibId::default(),
        }
    }
}

impl SchGroup {
    /// `EDA_GROUP::HasDesignBlockLink()` (`eda_group.h:75`).
    pub fn has_design_block_link(&self) -> bool {
        self.design_block_lib_id.is_valid()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_defaults() {
        // sch_group.cpp:43-46
        let g = SchGroup::default();
        assert_eq!(g.common.layer, SchLayerId::Group);
        assert!(g.name.is_empty());
        assert!(g.members.is_empty());
        assert!(!g.has_design_block_link());
    }
}
