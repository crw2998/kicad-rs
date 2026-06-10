//! `PCB_GROUP` (`pcbnew/pcb_group.h`) + the `EDA_GROUP` mixin data
//! (`common/eda_group.h`).

use kicad_core::kiid::Kiid;
use kicad_eda::lib_id::LibId;

use crate::board_item::BoardItemCommon;

/// `PCB_GROUP` (`pcb_group.h:48`) — a group of board items.
///
/// The C++ keeps `std::unordered_set<EDA_ITEM*> m_items`; the data model
/// stores member UUIDs (which is also what the file format serializes).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PcbGroup {
    pub item: BoardItemCommon,
    /// `EDA_GROUP::m_name` — optional group name.
    pub name: String,
    /// `EDA_GROUP::m_items` as member UUIDs.
    pub members: Vec<Kiid>,
    /// `EDA_GROUP::m_designBlockLibId` — optional link to a design block.
    pub design_block_lib_id: LibId,
}

impl PcbGroup {
    /// `HasDesignBlockLink` (`eda_group.h:75`).
    pub fn has_design_block_link(&self) -> bool {
        self.design_block_lib_id.is_valid()
    }
}
