//! Ported from `pcbnew/router/pns_segment.h` — `PNS::SEGMENT`.

use kicad_math::{Seg, ShapeLineChain, ShapeSegment, Vector2I};

use crate::pns_item::{ItemBase, NetHandle};
use crate::pns_line::Line;
use crate::pns_utils::segment_hull;

/// `LINKED_ITEM::UNIQ_ID` generator (`genNextUid`).
pub(crate) fn gen_next_uid() -> u64 {
    use std::cell::Cell;
    thread_local! {
        static UID_COUNT: Cell<u64> = const { Cell::new(0) };
    }
    UID_COUNT.with(|c| {
        let v = c.get();
        c.set(v + 1);
        v
    })
}

/// `PNS::SEGMENT`.
#[derive(Debug)]
pub struct Segment {
    pub base: ItemBase,
    pub uid: u64,
    seg: ShapeSegment,
}

impl Segment {
    pub fn new(seg: Seg, net: Option<NetHandle>) -> Self {
        let base = ItemBase { net, ..ItemBase::default() };
        Segment { base, uid: gen_next_uid(), seg: ShapeSegment::from_seg(seg, 0) }
    }

    pub fn from_shape_segment(seg: ShapeSegment, net: Option<NetHandle>) -> Self {
        let base = ItemBase { net, ..ItemBase::default() };
        Segment { base, uid: gen_next_uid(), seg }
    }

    /// `SEGMENT( const LINE& aParentLine, const SEG& aSeg )`
    pub fn from_line(parent_line: &Line, seg: Seg) -> Self {
        let mut base = ItemBase::default();
        base.source_item = parent_line.base.source_item;
        base.net = parent_line.base.net;
        base.layers = parent_line.base.layers;
        base.marker = parent_line.base.marker;
        base.rank = parent_line.base.rank;
        Segment { base, uid: gen_next_uid(), seg: ShapeSegment::from_seg(seg, parent_line.width()) }
    }

    /// `LINKED_ITEM::ResetUid`
    pub fn reset_uid(&mut self) {
        self.uid = gen_next_uid();
    }

    pub fn shape_segment(&self) -> &ShapeSegment {
        &self.seg
    }

    /// `SEGMENT::SetShape`
    pub fn set_shape(&mut self, shape: ShapeSegment) {
        self.seg = shape;
    }

    pub fn set_width(&mut self, width: i32) {
        self.seg.set_width(width);
    }

    pub fn width(&self) -> i32 {
        self.seg.get_width()
    }

    pub fn seg(&self) -> Seg {
        *self.seg.get_seg()
    }

    /// `SEGMENT::CLine()`
    pub fn cline(&self) -> ShapeLineChain {
        ShapeLineChain::from_points(&[self.seg().a, self.seg().b], false)
    }

    pub fn set_ends(&mut self, a: Vector2I, b: Vector2I) {
        self.seg.set_seg(Seg::new(a, b));
    }

    pub fn swap_ends(&mut self) {
        let tmp = self.seg();
        self.seg.set_seg(Seg::new(tmp.b, tmp.a));
    }

    pub fn anchor(&self, n: i32) -> Vector2I {
        if n == 0 {
            self.seg().a
        } else {
            self.seg().b
        }
    }

    /// `SEGMENT::Hull` (pns_line.cpp)
    pub fn hull(&self, clearance: i32, walkaround_thickness: i32, _layer: i32) -> ShapeLineChain {
        segment_hull(&self.seg, clearance, walkaround_thickness)
    }

    /// `SEGMENT::Clone()`: copies geometry/net/layers/marker/rank and keeps
    /// the uid (the C++ copy constructor copies `m_uid`).
    pub fn clone_item(&self) -> Segment {
        Segment { base: self.base.clone_unowned(), uid: self.uid, seg: self.seg.clone() }
    }
}
