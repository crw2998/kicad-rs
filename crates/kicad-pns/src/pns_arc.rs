//! Ported from `pcbnew/router/pns_arc.h/.cpp` — `PNS::ARC`.

use kicad_math::{Box2I, ShapeArc, ShapeLineChain, Vector2I};

use crate::pns_item::{ItemBase, NetHandle};
use crate::pns_line::Line;
use crate::pns_segment::gen_next_uid;
use crate::pns_utils::arc_hull;

/// `PNS::ARC`.
#[derive(Debug)]
pub struct Arc {
    pub base: ItemBase,
    pub uid: u64,
    arc: ShapeArc,
}

impl Arc {
    pub fn new(arc: ShapeArc, net: Option<NetHandle>) -> Self {
        let base = ItemBase { net, ..ItemBase::default() };
        Arc { base, uid: gen_next_uid(), arc }
    }

    /// `ARC( const LINE& aParentLine, const SHAPE_ARC& aArc )`
    pub fn from_line(parent_line: &Line, arc: &ShapeArc) -> Self {
        let mut base = ItemBase::default();
        base.net = parent_line.base.net;
        base.layers = parent_line.base.layers;
        base.marker = parent_line.base.marker;
        base.rank = parent_line.base.rank;
        let arc = ShapeArc::from_three_points(
            arc.get_p0(),
            arc.get_arc_mid(),
            arc.get_p1(),
            parent_line.width(),
        );
        Arc { base, uid: gen_next_uid(), arc }
    }

    pub fn reset_uid(&mut self) {
        self.uid = gen_next_uid();
    }

    pub fn carc(&self) -> &ShapeArc {
        &self.arc
    }

    pub fn arc_mut(&mut self) -> &mut ShapeArc {
        &mut self.arc
    }

    pub fn set_width(&mut self, width: i32) {
        self.arc.set_width(width);
    }

    pub fn width(&self) -> i32 {
        self.arc.get_width()
    }

    /// `ARC::CLine()`
    pub fn cline(&self) -> ShapeLineChain {
        ShapeLineChain::from_arc(&self.arc, false, None)
    }

    pub fn anchor(&self, n: i32) -> Vector2I {
        if n == 0 {
            self.arc.get_p0()
        } else {
            self.arc.get_p1()
        }
    }

    /// `ARC::Hull`
    pub fn hull(&self, clearance: i32, walkaround_thickness: i32, _layer: i32) -> ShapeLineChain {
        arc_hull(&self.arc, clearance, walkaround_thickness)
    }

    /// `ARC::ChangedArea`
    pub fn changed_area(&self, other: &Arc) -> Option<Box2I> {
        let mut tmp = self.arc.bbox(0);
        tmp.merge(&other.arc.bbox(0));
        Some(tmp)
    }

    /// `ARC::Clone()`: fresh uid (the C++ clone constructs a new `ARC` from
    /// the shape, which generates a new uid).
    pub fn clone_item(&self) -> Arc {
        let mut a = Arc::new(self.arc.clone(), self.base.net);
        a.base.parent = self.base.parent;
        a.base.source_item = self.base.source_item;
        a.base.movable = self.base.movable;
        a.base.layers = self.base.layers;
        a.base.marker = self.base.marker;
        a.base.rank = self.base.rank;
        a.base.routable = self.base.routable;
        a
    }
}
