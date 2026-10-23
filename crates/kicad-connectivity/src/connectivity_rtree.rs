//! `CN_RTREE` (`connectivity_rtree.h`): the spatial index `CN_LIST::FindNearby`
//! queries for every dirty item in `searchConnections`.
//!
//! The C++ keeps a dynamic 3-D R-tree (layer range × bbox) that is updated as
//! items are added. The Rust engine builds every CN_ITEM from an immutable
//! board before searching, so a 2-D tree is bulk-loaded once per connection
//! search instead; the layer-range test stays a cheap post-filter in
//! `visit_item`.
//!
//! Determinism: `FindNearby` hands candidates to `CN_VISITOR` in tree order,
//! but the Rust port has always visited them in ascending item id (it was a
//! linear scan). [`CnRtree::query`] therefore returns the hits **sorted by
//! id**, so the `CN_VISITOR` call sequence — and with it the deferred via-net
//! assignment order — is exactly what the scan produced.

use rstar::{RTree, RTreeObject, AABB};

use kicad_math::box2::Box2I;

use crate::connectivity_items::{CnItem, CnItemId};

#[derive(Debug, Clone, Copy)]
struct ItemBox {
    id: CnItemId,
    env: AABB<[i64; 2]>,
}

impl RTreeObject for ItemBox {
    type Envelope = AABB<[i64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.env
    }
}

/// The closed box `Box2I::Intersects` compares: the normalized origin and the
/// origin + size, in the extended (i64) coordinate type. Two such boxes
/// intersect (rstar's inclusive `AABB::intersects`) exactly when
/// `Box2I::intersects` says so.
pub(crate) fn box_envelope(b: &Box2I) -> AABB<[i64; 2]> {
    let mut n = *b;
    n.normalize();
    let (x, y) = (n.get_x() as i64, n.get_y() as i64);
    AABB::from_corners(
        [x, y],
        [x.wrapping_add(n.get_width()), y.wrapping_add(n.get_height())],
    )
}

/// Static bbox index over a [`crate::connectivity_items::CnList`]'s items.
#[derive(Debug)]
pub struct CnRtree {
    tree: RTree<ItemBox>,
}

impl CnRtree {
    pub fn build(items: &[CnItem]) -> Self {
        let boxes: Vec<ItemBox> = items
            .iter()
            .enumerate()
            .map(|(id, it)| ItemBox {
                id,
                env: box_envelope(&it.bbox),
            })
            .collect();
        CnRtree {
            tree: RTree::bulk_load(boxes),
        }
    }

    /// Ids of every indexed item whose bbox intersects `bbox`, ascending —
    /// the same set `Box2I::intersects` selects (identical normalized,
    /// extended-coordinate boxes); callers still apply that exact test.
    pub fn query(&self, bbox: &Box2I, out: &mut Vec<CnItemId>) {
        out.clear();
        let env = box_envelope(bbox);
        out.extend(
            self.tree
                .locate_in_envelope_intersecting(env)
                .map(|b| b.id),
        );
        out.sort_unstable();
    }
}
