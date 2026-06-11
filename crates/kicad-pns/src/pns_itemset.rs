//! Ported from `pcbnew/router/pns_itemset.h/.cpp` — `PNS::ITEM_SET`.
//!
//! The C++ set holds raw `ITEM*` that may point at node-owned items or at
//! owned `LINE` clones (`Add( const LINE& )`). Here the two cases are made
//! explicit: arena ids and owned lines.

use kicad_math::Vector2I;

use crate::pns_item::{ItemHandle, ItemId, Kind, NetHandle, ANY_T};
use crate::pns_layerset::LayerRange;
use crate::pns_line::Line;
use crate::pns_node::Arena;

/// A member of an [`ItemSet`].
#[derive(Debug, Clone)]
pub enum SetEntry {
    /// An item stored in the world arena.
    Item(ItemId),
    /// An owned LINE copy (C++: a `LINE*` clone owned by the set).
    Line(Box<Line>),
}

impl SetEntry {
    pub fn as_id(&self) -> Option<ItemId> {
        match self {
            SetEntry::Item(id) => Some(*id),
            SetEntry::Line(_) => None,
        }
    }

    fn kind(&self, arena: &Arena) -> Kind {
        match self {
            SetEntry::Item(id) => arena.item(*id).kind(),
            SetEntry::Line(_) => Kind::Line,
        }
    }

    fn layers(&self, arena: &Arena) -> LayerRange {
        match self {
            SetEntry::Item(id) => arena.item(*id).base().layers,
            SetEntry::Line(l) => l.base.layers,
        }
    }

    fn net(&self, arena: &Arena) -> Option<NetHandle> {
        match self {
            SetEntry::Item(id) => arena.view(*id).net(),
            SetEntry::Line(l) => l.base.net,
        }
    }

    fn marker(&self, arena: &Arena) -> i32 {
        match self {
            SetEntry::Item(id) => arena.item(*id).base().marker,
            SetEntry::Line(l) => l.marker(arena),
        }
    }
}

/// `PNS::ITEM_SET`.
#[derive(Debug, Default, Clone)]
pub struct ItemSet {
    items: Vec<SetEntry>,
}

impl ItemSet {
    pub fn new() -> Self {
        ItemSet::default()
    }

    pub fn from_item(item: ItemId) -> Self {
        ItemSet { items: vec![SetEntry::Item(item)] }
    }

    /// `Count( aKindMask )`
    pub fn count(&self, kind_mask: i32, arena: &Arena) -> i32 {
        if kind_mask == -1 || kind_mask == ANY_T {
            return self.items.len() as i32;
        }

        let mut n = 0;
        for entry in &self.items {
            if entry.kind(arena).mask() & kind_mask != 0 {
                n += 1;
            }
        }
        n
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn size(&self) -> i32 {
        self.items.len() as i32
    }

    pub fn items(&self) -> &[SetEntry] {
        &self.items
    }

    pub fn items_mut(&mut self) -> &mut Vec<SetEntry> {
        &mut self.items
    }

    /// Iterate over arena member ids (skips owned lines).
    pub fn ids(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.items.iter().filter_map(SetEntry::as_id)
    }

    /// `Add( ITEM* )`
    pub fn add(&mut self, item: ItemId) {
        self.items.push(SetEntry::Item(item));
    }

    /// `Add( const LINE& )` — stores an owned copy.
    pub fn add_line(&mut self, line: &Line, arena: &Arena) {
        self.items.push(SetEntry::Line(Box::new(line.clone_item(arena))));
    }

    /// `Prepend( ITEM* )`
    pub fn prepend(&mut self, item: ItemId) {
        self.items.insert(0, SetEntry::Item(item));
    }

    /// `Prepend( const LINE& )`
    pub fn prepend_line(&mut self, line: &Line, arena: &Arena) {
        self.items.insert(0, SetEntry::Line(Box::new(line.clone_item(arena))));
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// `Contains( ITEM* )` (identity, for arena items).
    pub fn contains(&self, item: ItemId) -> bool {
        self.items.iter().any(|e| e.as_id() == Some(item))
    }

    /// `Erase( ITEM* )` — removes the first occurrence.
    pub fn erase(&mut self, item: ItemId) {
        if let Some(pos) = self.items.iter().position(|e| e.as_id() == Some(item)) {
            self.items.remove(pos);
        }
    }

    /// `FilterKinds( aKindMask, aInvert )`
    pub fn filter_kinds(&mut self, kind_mask: i32, invert: bool, arena: &Arena) -> &mut Self {
        self.items.retain(|e| ((e.kind(arena).mask() & kind_mask) != 0) ^ invert);
        self
    }

    /// `FilterLayers( aStart, aEnd, aInvert )`
    pub fn filter_layers(&mut self, start: i32, end: i32, invert: bool, arena: &Arena) -> &mut Self {
        let l = if end < 0 { LayerRange::single(start) } else { LayerRange::new(start, end) };
        self.items.retain(|e| e.layers(arena).overlaps(&l) ^ invert);
        self
    }

    /// `FilterNet( aNet, aInvert )`
    pub fn filter_net(&mut self, net: Option<NetHandle>, invert: bool, arena: &Arena) -> &mut Self {
        self.items.retain(|e| (e.net(arena) == net) ^ invert);
        self
    }

    /// `FilterMarker( aMarker, aInvert )`
    ///
    /// NOTE(kicad parity): the C++ implementation ignores `aInvert`.
    pub fn filter_marker(&mut self, marker: i32, _invert: bool, arena: &Arena) -> &mut Self {
        self.items.retain(|e| (e.marker(arena) & marker) != 0);
        self
    }

    /// `ExcludeItem( const ITEM* )`
    pub fn exclude_item(&mut self, item: ItemId) -> &mut Self {
        self.items.retain(|e| e.as_id() != Some(item));
        self
    }

    /// `FindVertex( const VECTOR2I& )` — first SEGMENT touching the vertex.
    pub fn find_vertex(&self, v: Vector2I, arena: &Arena) -> Option<ItemId> {
        for entry in &self.items {
            if let SetEntry::Item(id) = entry {
                if let crate::pns_item::ItemData::Segment(seg) = arena.item(*id) {
                    if seg.seg().a == v || seg.seg().b == v {
                        return Some(*id);
                    }
                }
            }
        }
        None
    }

    /// Collision handles of all members, with owned LINEs referenced by
    /// index (used by `NODE::CheckColliding( const ITEM_SET& )`).
    pub fn handles(&self) -> Vec<ItemHandle> {
        self.items.iter().filter_map(|e| e.as_id().map(ItemHandle::World)).collect()
    }
}
