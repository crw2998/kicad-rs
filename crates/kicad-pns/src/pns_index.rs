//! Ported from `pcbnew/router/pns_index.h/.cpp` — `PNS::INDEX`.
//!
//! The C++ uses one `SHAPE_INDEX` (an R-tree over item bounding boxes) per
//! layer. Here each sub-index is an `rstar::RTree` over `(ItemId, bbox)`
//! entries — chosen over a hand-port of the C++ R-tree because the query
//! contract is identical (pure bounding-box overlap with an inflation
//! margin; exact collision refinement happens in the visitor) and `rstar` is
//! already a workspace dependency. Clones for `NODE::Branch()` are deep
//! (O(n)) rather than the C++ copy-on-write, which only affects performance.

use std::collections::{BTreeSet, HashMap};

use kicad_math::{Box2I, Shape, ShapeRef};
use rstar::{RTree, RTreeObject, AABB};

use crate::pns_item::{ItemData, ItemId, ItemView, NetHandle};

#[derive(Clone, Debug)]
struct IndexEntry {
    id: ItemId,
    min: [i64; 2],
    max: [i64; 2],
}

impl PartialEq for IndexEntry {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl RTreeObject for IndexEntry {
    type Envelope = AABB<[i64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(self.min, self.max)
    }
}

/// Bounding box of any [`ShapeRef`] (the C++ `SHAPE::BBox()`).
pub(crate) fn shape_ref_bbox(shape: &ShapeRef, clearance: i32) -> Box2I {
    match shape {
        ShapeRef::Null => Box2I::default(),
        ShapeRef::Circle(s) => s.bbox(clearance),
        ShapeRef::Rect(s) => s.bbox(clearance),
        ShapeRef::Segment(s) => s.bbox(clearance),
        ShapeRef::Arc(s) => s.bbox(clearance),
        ShapeRef::LineChain(s) => s.bbox(clearance),
        ShapeRef::Simple(s) => s.bbox(clearance),
        ShapeRef::PolySet(s) => s.bbox(clearance),
        ShapeRef::Compound(s) => s.bbox(clearance),
        ShapeRef::Triangle(_) => Box2I::default(),
    }
}

fn entry_for(id: ItemId, item: &ItemData, layer: i32) -> Option<IndexEntry> {
    let view = match item {
        ItemData::Solid(s) => ItemView::Solid(s),
        ItemData::Segment(s) => ItemView::Segment(s),
        ItemData::Arc(a) => ItemView::Arc(a),
        ItemData::Via(v) => ItemView::Via(v),
        ItemData::Hole(h) => ItemView::Hole { hole: h, parent: None },
    };

    let shape = view.shape(layer)?;
    let bbox = shape_ref_bbox(&shape, 0);
    Some(IndexEntry {
        id,
        min: [bbox.get_left() as i64, bbox.get_top() as i64],
        max: [bbox.get_right() as i64, bbox.get_bottom() as i64],
    })
}

/// `PNS::INDEX`.
#[derive(Clone, Debug, Default)]
pub struct Index {
    sub_indices: Vec<RTree<IndexEntry>>,
    net_map: HashMap<NetHandle, Vec<ItemId>>,
    all_items: BTreeSet<ItemId>,
    deferred: bool,
}

impl Index {
    pub fn new() -> Self {
        Index::default()
    }

    /// `INDEX::SetDeferred`
    pub fn set_deferred(&mut self, deferred: bool) {
        self.deferred = deferred;
    }

    /// `INDEX::Add`. The item's net is read through `net` (HOLE delegation
    /// is resolved by the caller, matching the C++ virtual `Net()` call).
    pub fn add(&mut self, id: ItemId, item: &ItemData, net: Option<NetHandle>) {
        let range = item.base().layers;
        debug_assert!(range.start() != -1 && range.end() != -1);
        if range.start() < 0 || range.end() < 0 {
            return;
        }

        if self.sub_indices.len() <= range.end() as usize {
            self.sub_indices.resize_with(range.end() as usize + 1, RTree::new);
        }

        if !self.deferred {
            for i in range.start()..=range.end() {
                if let Some(entry) = entry_for(id, item, i) {
                    self.sub_indices[i as usize].insert(entry);
                }
            }
        }

        self.all_items.insert(id);

        if let Some(net) = net {
            self.net_map.entry(net).or_default().push(id);
        }
    }

    /// `INDEX::BuildSpatialIndex`: bulk load each sub-index from the
    /// registered items.
    pub fn build_spatial_index<'a>(&mut self, lookup: impl Fn(ItemId) -> &'a ItemData) {
        let mut layer_items: HashMap<i32, Vec<IndexEntry>> = HashMap::new();

        for id in &self.all_items {
            let item = lookup(*id);
            let range = item.base().layers;

            for i in range.start()..=range.end() {
                if let Some(entry) = entry_for(*id, item, i) {
                    layer_items.entry(i).or_default().push(entry);
                }
            }
        }

        for (layer, items) in layer_items {
            if (layer as usize) < self.sub_indices.len() {
                self.sub_indices[layer as usize] = RTree::bulk_load(items);
            }
        }
    }

    /// `INDEX::Remove`
    pub fn remove(&mut self, id: ItemId, item: &ItemData, net: Option<NetHandle>) {
        let range = item.base().layers;
        debug_assert!(range.start() != -1 && range.end() != -1);

        if range.start() >= 0 && self.sub_indices.len() > range.end() as usize {
            for i in range.start()..=range.end() {
                if let Some(entry) = entry_for(id, item, i) {
                    self.sub_indices[i as usize].remove(&entry);
                }
            }
        } else if range.end() >= 0 && self.sub_indices.len() <= range.end() as usize {
            // C++ returns early without touching the metadata in this case.
            return;
        }

        self.all_items.remove(&id);

        if let Some(net) = net {
            if let Some(list) = self.net_map.get_mut(&net) {
                list.retain(|x| *x != id);
            }
        }
    }

    /// `INDEX::GetItemsForNet`
    pub fn get_items_for_net(&self, net: NetHandle) -> Option<&Vec<ItemId>> {
        self.net_map.get(&net)
    }

    /// `INDEX::Contains`
    pub fn contains(&self, id: ItemId) -> bool {
        self.all_items.contains(&id)
    }

    /// `INDEX::Size`
    pub fn size(&self) -> usize {
        self.all_items.len()
    }

    /// Iteration over all stored items (`begin()`/`end()`), in deterministic
    /// (id) order rather than C++ hash order.
    pub fn iter(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.all_items.iter().copied()
    }

    pub fn layer_count(&self) -> usize {
        self.sub_indices.len()
    }

    /// `INDEX::querySingle`: visit all items on `layer` whose stored bbox
    /// intersects `shape`'s bbox inflated by `min_distance`. The visitor
    /// returns `false` to stop the search; the function returns `false` if
    /// the search was aborted.
    pub fn query_layer(
        &self,
        layer: i32,
        shape: &ShapeRef,
        min_distance: i32,
        visitor: &mut impl FnMut(ItemId, i32) -> bool,
    ) -> bool {
        if layer < 0 || layer as usize >= self.sub_indices.len() {
            return true;
        }

        let mut bbox = shape_ref_bbox(shape, 0);
        bbox.inflate(min_distance);

        let envelope = AABB::from_corners(
            [bbox.get_left() as i64, bbox.get_top() as i64],
            [bbox.get_right() as i64, bbox.get_bottom() as i64],
        );

        for entry in self.sub_indices[layer as usize].locate_in_envelope_intersecting(envelope) {
            if !visitor(entry.id, layer) {
                return false;
            }
        }

        true
    }
}
