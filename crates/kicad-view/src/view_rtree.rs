//! Port of `include/view/view_rtree.h` (`KIGFX::VIEW_RTREE`) — a non-owning
//! R-tree for fast spatial indexing of view items.
//!
//! The C++ uses `KIRTREE::DYNAMIC_RTREE<VIEW_ITEM*, int, 2>`; this port uses
//! the workspace's `rstar` crate and stores [`ViewItemHandle`]s instead of
//! raw pointers. The stored key is the *insertion* bbox, exactly like the
//! C++ (removal must pass the same bbox that was inserted, or fall back to a
//! full-tree search).

use kicad_math::Box2I;
use rstar::{AABB, RTree, RTreeObject};

use crate::view::ViewItemHandle;

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    min: [i32; 2],
    max: [i32; 2],
    handle: ViewItemHandle,
}

impl RTreeObject for Entry {
    type Envelope = AABB<[i32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(self.min, self.max)
    }
}

fn corners(bbox: &Box2I) -> ([i32; 2], [i32; 2]) {
    // C++ normalizes with std::min/std::max of {GetX, GetRight} and
    // {GetY, GetBottom} (view_rtree.h:55-58).
    let min = [
        bbox.get_x().min(bbox.get_right()),
        bbox.get_y().min(bbox.get_bottom()),
    ];
    let max = [
        bbox.get_x().max(bbox.get_right()),
        bbox.get_y().max(bbox.get_bottom()),
    ];
    (min, max)
}

fn is_maximum_box(bbox: &Box2I) -> bool {
    let mut max_box = Box2I::default();
    max_box.set_maximum();
    bbox.get_origin() == max_box.get_origin() && bbox.get_size() == max_box.get_size()
}

/// `KIGFX::VIEW_RTREE`.
#[derive(Default)]
pub struct ViewRtree {
    tree: RTree<Entry>,
}

impl ViewRtree {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Insert( VIEW_ITEM*, const BOX2I& )`.
    pub fn insert(&mut self, handle: ViewItemHandle, bbox: &Box2I) {
        let (min, max) = corners(bbox);
        self.tree.insert(Entry { min, max, handle });
    }

    /// `Remove( VIEW_ITEM*, const BOX2I* )` — removal compares the handle
    /// (pointer identity in C++). When `bbox` is `Some`, the exact stored
    /// entry is removed; `None` (or a stale bbox) falls back to a full-tree
    /// search, mirroring the `INT_MIN/INT_MAX` fallback in view_rtree.h:79-84.
    pub fn remove(&mut self, handle: ViewItemHandle, bbox: Option<&Box2I>) {
        if let Some(bbox) = bbox {
            let (min, max) = corners(bbox);
            if self.tree.remove(&Entry { min, max, handle }).is_some() {
                return;
            }
        }

        // Full-tree fallback: find the entry by handle regardless of bbox.
        let found = self.tree.iter().find(|e| e.handle == handle).cloned();

        if let Some(entry) = found {
            self.tree.remove(&entry);
        }
    }

    /// `Query( const BOX2I&, Visitor& )` — run `visitor` for every item whose
    /// stored bbox touches or intersects `bounds`; the visitor returns
    /// `false` to stop the query.
    pub fn query<F>(&self, bounds: &Box2I, mut visitor: F)
    where
        F: FnMut(ViewItemHandle) -> bool,
    {
        // The maximum bounding box means "everything", searched with absolute
        // INT_MIN..INT_MAX bounds in C++ (view_rtree.h:99-110).
        let envelope = if is_maximum_box(bounds) {
            AABB::from_corners([i32::MIN, i32::MIN], [i32::MAX, i32::MAX])
        } else {
            let (min, max) = corners(bounds);
            AABB::from_corners(min, max)
        };

        for entry in self.tree.locate_in_envelope_intersecting(envelope) {
            if !visitor(entry.handle) {
                break;
            }
        }
    }

    /// `RemoveAll()`.
    pub fn remove_all(&mut self) {
        self.tree = RTree::new();
    }

    /// `BulkLoad( ... )`.
    ///
    /// NOTE(kicad parity): the C++ uses a packed bulk load for speed; `rstar`
    /// inserts are cheap enough that this port just inserts in a loop — the
    /// resulting item set (the only observable) is identical.
    pub fn bulk_load(&mut self, items: &[(ViewItemHandle, Box2I)]) {
        for (handle, bbox) in items {
            self.insert(*handle, bbox);
        }
    }

    /// `IsEmpty()`.
    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }

    /// Number of stored entries (test helper; no C++ equivalent).
    pub fn size(&self) -> usize {
        self.tree.size()
    }
}
