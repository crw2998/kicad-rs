//! Ported from `pcbnew/router/pns_joint.h` — `PNS::JOINT`.

use kicad_math::Vector2I;

use crate::pns_item::{ItemData, ItemId, Kind, NetHandle, ARC_T, SEGMENT_T, VIA_T};
use crate::pns_itemset::ItemSet;
use crate::pns_layerset::LayerRange;
use crate::pns_node::Arena;

/// `JOINT::HASH_TAG` — joints are hashed by position and net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JointTag {
    pub pos: Vector2I,
    pub net: Option<NetHandle>,
}

/// `PNS::JOINT`: a point on given layers/net linking several items.
#[derive(Debug, Clone)]
pub struct Joint {
    tag: JointTag,
    layers: LayerRange,
    linked_items: ItemSet,
    locked: bool,
}

impl Joint {
    pub fn new(pos: Vector2I, layers: LayerRange, net: Option<NetHandle>) -> Joint {
        Joint { tag: JointTag { pos, net }, layers, linked_items: ItemSet::new(), locked: false }
    }

    pub fn clone_joint(&self) -> Joint {
        let mut linked_items = ItemSet::new();
        for id in self.linked_items.ids() {
            linked_items.add(id);
        }
        Joint { tag: self.tag, layers: self.layers, linked_items, locked: self.locked }
    }

    pub fn tag(&self) -> JointTag {
        self.tag
    }

    pub fn pos(&self) -> Vector2I {
        self.tag.pos
    }

    pub fn net(&self) -> Option<NetHandle> {
        self.tag.net
    }

    pub fn layers(&self) -> LayerRange {
        self.layers
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// `JOINT::Lock`
    pub fn lock(&mut self, lock: bool) {
        self.locked = lock;
    }

    /// `JOINT::Link`
    pub fn link(&mut self, item: ItemId) {
        if self.linked_items.contains(item) {
            return;
        }
        self.linked_items.add(item);
    }

    /// `JOINT::Unlink` — returns true if the joint became dangling.
    pub fn unlink(&mut self, item: ItemId) -> bool {
        self.linked_items.erase(item);
        if self.linked_items.size() == 0 {
            self.layers = LayerRange::single(-1);
        }
        self.linked_items.size() == 0
    }

    /// `JOINT::LinkList` (arena ids).
    pub fn link_list(&self) -> Vec<ItemId> {
        self.linked_items.ids().collect()
    }

    pub fn links(&self) -> &ItemSet {
        &self.linked_items
    }

    /// `JOINT::LinkCount( aMask )`
    pub fn link_count(&self, mask: i32, arena: &Arena) -> i32 {
        self.linked_items.count(mask, arena)
    }

    /// `JOINT::IsLineCorner( aAllowLockedSegs )`
    pub fn is_line_corner(&self, allow_locked_segs: bool, arena: &Arena) -> bool {
        if self.linked_items.size() == 2 && self.linked_items.count(SEGMENT_T | ARC_T, arena) == 2 {
            let ids = self.link_list();
            let seg1 = arena.item(ids[0]);
            let seg2 = arena.item(ids[1]);

            if !allow_locked_segs
                && (seg1.base().marker & crate::pns_item::MK_LOCKED != 0
                    || seg2.base().marker & crate::pns_item::MK_LOCKED != 0)
            {
                return false;
            }

            // joints between segments of different widths are not considered
            // trivial.
            return linked_width(seg1) == linked_width(seg2);
        } else if self.linked_items.size() > 2
            && self.linked_items.count(SEGMENT_T | ARC_T, arena) == 2
        {
            if !allow_locked_segs {
                return false;
            }

            // There will be multiple VVIAs on joints between two locked
            // segments, because we naively add a VVIA to each end of a
            // locked segment.
            let mut seg1: Option<&ItemData> = None;
            let mut seg2: Option<&ItemData> = None;

            for id in self.linked_items.ids() {
                let item = arena.item(id);

                if item.base().is_virtual {
                    continue;
                }

                match item.kind() {
                    Kind::Segment | Kind::Arc => {
                        if seg1.is_none() {
                            seg1 = Some(item);
                        } else {
                            seg2 = Some(item);
                        }
                    }
                    _ => return false,
                }
            }

            if let (Some(s1), Some(s2)) = (seg1, seg2) {
                return linked_width(s1) == linked_width(s2);
            }
        }

        false
    }

    /// `JOINT::IsNonFanoutVia`
    pub fn is_non_fanout_via(&self, arena: &Arena) -> bool {
        let mut vias = 0;
        let mut segs = 0;
        let mut real_items = 0;

        for id in self.linked_items.ids() {
            let item = arena.item(id);

            if item.base().is_virtual {
                continue;
            }

            match item.kind() {
                Kind::Via => vias += 1,
                Kind::Segment | Kind::Arc => segs += 1,
                _ => {}
            }

            real_items += 1;
        }

        real_items == 3 && vias == 1 && segs == 2
    }

    /// `JOINT::IsStitchingVia`
    pub fn is_stitching_via(&self, arena: &Arena) -> bool {
        self.linked_items.size() == 1 && self.linked_items.count(VIA_T, arena) == 1
    }

    /// `JOINT::IsTrivialEndpoint`
    pub fn is_trivial_endpoint(&self, arena: &Arena) -> bool {
        // fixme(C++): Arcs & trivial endpoint vias
        self.linked_items.size() == 1 && self.linked_items.count(SEGMENT_T, arena) == 1
    }

    /// `JOINT::IsTraceWidthChange`
    pub fn is_trace_width_change(&self, arena: &Arena) -> bool {
        if self.linked_items.count(SEGMENT_T, arena) != 2 {
            return false;
        }

        let mut seg1: Option<&ItemData> = None;
        let mut seg2: Option<&ItemData> = None;

        for id in self.linked_items.ids() {
            let item = arena.item(id);

            if item.base().is_virtual {
                continue;
            }

            match item.kind() {
                Kind::Via => return false,
                Kind::Segment | Kind::Arc => {
                    if seg1.is_none() {
                        seg1 = Some(item);
                    } else {
                        seg2 = Some(item);
                    }
                }
                _ => {}
            }
        }

        match (seg1, seg2) {
            (Some(s1), Some(s2)) => linked_width(s1) != linked_width(s2),
            _ => false,
        }
    }

    /// `JOINT::NextSegment`: for trivial joints, return the linked item
    /// adjacent to `current`; otherwise `None` (end of line).
    pub fn next_segment(
        &self,
        current: ItemId,
        allow_locked_segs: bool,
        arena: &Arena,
    ) -> Option<ItemId> {
        let current_item = arena.item(current);
        let current_net = arena.view(current).net();
        let current_layers = current_item.base().layers;

        let mut other_item: Option<ItemId> = None;

        for id in self.linked_items.ids() {
            if id == current {
                continue;
            }

            let item = arena.item(id);

            if matches!(item.kind(), Kind::Segment | Kind::Arc) {
                if arena.view(id).net() == current_net
                    && item.base().layers.overlaps(&current_layers)
                {
                    if other_item.is_some() {
                        return None;
                    }

                    let locked = item.base().marker & crate::pns_item::MK_LOCKED != 0;

                    if !locked || allow_locked_segs {
                        other_item = Some(id);
                    }
                }
            } else if matches!(item.kind(), Kind::Solid | Kind::Via) {
                if item.kind() == Kind::Via && item.base().is_virtual && allow_locked_segs {
                    // Virtual via will be added at the joint between an
                    // unlocked and locked seg
                    continue;
                }

                return None;
            }
        }

        other_item
    }

    /// `JOINT::Via()` — the first via linked to this joint.
    pub fn via(&self, arena: &Arena) -> Option<ItemId> {
        self.linked_items.ids().find(|id| arena.item(*id).kind() == Kind::Via)
    }

    /// `JOINT::Merge`
    pub fn merge(&mut self, other: &Joint) {
        if !self.overlaps(other) {
            return;
        }

        self.layers.merge(&other.layers);

        if other.is_locked() {
            self.locked = true;
        }

        for id in other.linked_items.ids() {
            // ITEM_SET::Add in C++ appends unconditionally here, but
            // JOINT::Link dedups; Merge uses the raw Add. Keep raw append.
            self.linked_items.add(id);
        }
    }

    /// `JOINT::Overlaps`
    pub fn overlaps(&self, rhs: &Joint) -> bool {
        self.tag.pos == rhs.tag.pos
            && self.tag.net == rhs.tag.net
            && self.layers.overlaps(&rhs.layers)
    }
}

fn linked_width(item: &ItemData) -> i32 {
    match item {
        ItemData::Segment(s) => s.width(),
        ItemData::Arc(a) => a.width(),
        // LINKED_ITEM::Width() base returns 0.
        _ => 0,
    }
}
