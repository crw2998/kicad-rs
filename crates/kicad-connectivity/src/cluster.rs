//! `CN_CLUSTER`: a connected set of CN_ITEMs with a resolved origin net.
//!
//! Port of `CN_CLUSTER` (`connectivity_items.{h,cpp}`).

use std::collections::HashMap;

use crate::board_index::{BoardAccess, ItemKind};
use crate::connectivity_items::{CnItemId, CnList};

#[derive(Debug, Clone)]
pub struct CnCluster {
    pub conflicting: bool,
    pub origin_net: i32,
    /// CN_ITEM id of the dominating pad, if any.
    pub origin_pad: Option<CnItemId>,
    pub items: Vec<CnItemId>,
    net_ranks: HashMap<i32, i32>,
}

impl Default for CnCluster {
    fn default() -> Self {
        CnCluster {
            conflicting: false,
            origin_net: -1,
            origin_pad: None,
            items: Vec::new(),
            net_ranks: HashMap::new(),
        }
    }
}

impl CnCluster {
    pub fn new() -> Self {
        CnCluster::default()
    }

    pub fn has_valid_net(&self) -> bool {
        self.origin_net > 0
    }

    pub fn is_orphaned(&self) -> bool {
        self.origin_pad.is_none()
    }

    pub fn is_conflicting(&self) -> bool {
        self.conflicting
    }

    pub fn size(&self) -> usize {
        self.items.len()
    }

    pub fn contains(&self, id: CnItemId) -> bool {
        self.items.contains(&id)
    }

    /// `CN_CLUSTER::Add`. The net-resolution order is load-bearing: a non-free
    /// pad with the highest net-rank becomes the origin; conflicts are flagged.
    pub fn add(&mut self, id: CnItemId, list: &CnList, access: &BoardAccess) {
        self.items.push(id);

        let net_code = list.net(id);
        if net_code <= 0 {
            return;
        }

        if self.origin_net <= 0 {
            self.origin_net = net_code;
            self.net_ranks.insert(self.origin_net, 0);
        }

        let item = &list.items[id];
        let is_pad = item.kind == ItemKind::Pad;
        // NOTE(kicad parity): PAD::IsFreePad() reflects an interactive "free pad"
        // flag (m_isFreePad) that is not persisted in the .kicad_pcb file and is
        // not present in the kicad-pcb data model, so loaded pads are never free.
        let _ = access;
        let is_free_pad = false;

        if is_pad && !is_free_pad {
            let rank = {
                let entry = self.net_ranks.entry(net_code).or_insert(0);
                *entry += 1;
                *entry
            };

            let origin_rank = *self.net_ranks.get(&self.origin_net).unwrap_or(&0);
            if self.origin_pad.is_none() || rank > origin_rank {
                self.origin_pad = Some(id);
                self.origin_net = net_code;
            }

            if self.origin_pad.is_some() && net_code != self.origin_net {
                self.conflicting = true;
            }
        }
    }
}
