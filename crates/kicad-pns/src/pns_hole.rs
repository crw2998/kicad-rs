//! Ported from `pcbnew/router/pns_hole.h/.cpp` — `PNS::HOLE`.

use kicad_math::{OwnedShape, ShapeCircle, ShapeLineChain, ShapePolySet, Vector2I};

use crate::pns_item::{ItemBase, ItemId, PnsShape};
use crate::pns_layerset::LayerRange;
use crate::pns_utils::{build_hull_for_primitive_shape, octagonal_hull};

/// `PNS::HOLE`. The hole's parent pad/via (`m_parentPadVia`) is an [`ItemId`]
/// when the hole lives in the arena; for holes stored inline in a transient
/// `VIA`/`SOLID` (clones, routing heads) the parent is implied by the
/// containing item and resolved at view-construction time.
#[derive(Clone, Debug)]
pub struct Hole {
    pub base: ItemBase,
    pub shape: Option<PnsShape>,
    pub parent_pad_via: Option<ItemId>,
}

impl Hole {
    pub fn new(shape: PnsShape) -> Self {
        Hole { base: ItemBase::default(), shape: Some(shape), parent_pad_via: None }
    }

    /// `HOLE::MakeCircularHole`
    pub fn make_circular_hole(pos: Vector2I, radius: i32, layers: LayerRange) -> Hole {
        let mut hole =
            Hole::new(PnsShape::Primitive(OwnedShape::Circle(ShapeCircle::new(pos, radius))));
        hole.base.layers = layers;
        hole
    }

    /// `HOLE::Clone()`: deep copy of the shape; owner reset; parent pad/via
    /// link cleared (the C++ clone starts with a null `m_parentPadVia`).
    pub fn clone_item(&self) -> Hole {
        let mut h =
            Hole { base: ItemBase::default(), shape: self.shape.clone(), parent_pad_via: None };
        h.base.layers = self.base.layers;
        h.base.rank = self.base.rank;
        h.base.marker = self.base.marker;
        h.base.parent = self.base.parent;
        h.base.is_virtual = self.base.is_virtual;
        h
    }

    fn circle(&self) -> Option<&ShapeCircle> {
        match &self.shape {
            Some(PnsShape::Primitive(OwnedShape::Circle(c))) => Some(c),
            _ => None,
        }
    }

    /// `HOLE::Radius()` — only meaningful for circular holes.
    pub fn radius(&self) -> i32 {
        match self.circle() {
            Some(c) => c.get_radius(),
            None => {
                debug_assert!(false, "HOLE::Radius on non-circular hole");
                0
            }
        }
    }

    /// `HOLE::SetCenter`
    pub fn set_center(&mut self, center: Vector2I) {
        if let Some(PnsShape::Primitive(OwnedShape::Circle(c))) = &mut self.shape {
            c.set_center(center);
        } else {
            debug_assert!(false, "HOLE::SetCenter on non-circular hole");
        }
    }

    /// `HOLE::SetRadius`
    pub fn set_radius(&mut self, radius: i32) {
        if let Some(PnsShape::Primitive(OwnedShape::Circle(c))) = &mut self.shape {
            c.set_radius(radius);
        } else {
            debug_assert!(false, "HOLE::SetRadius on non-circular hole");
        }
    }

    /// `HOLE::Move`
    pub fn move_by(&mut self, delta: Vector2I) {
        if let Some(shape) = &mut self.shape {
            shape.move_by(delta);
        }
    }

    /// `HOLE::Hull`
    pub fn hull(&self, clearance: i32, walkaround_thickness: i32, _layer: i32) -> ShapeLineChain {
        let Some(shape) = &self.shape else {
            return ShapeLineChain::new();
        };

        match shape {
            PnsShape::Primitive(OwnedShape::Circle(cir)) => {
                let cl = clearance + walkaround_thickness / 2;
                let width = cir.get_radius() * 2;

                // Chamfer = width * ( 1 - sqrt(2)/2 ) for equilateral octagon
                octagonal_hull(
                    cir.get_center() - Vector2I::new(width / 2, width / 2),
                    Vector2I::new(width, width),
                    cl,
                    ((2 * cl + width) as f64 * (1.0 - std::f64::consts::FRAC_1_SQRT_2)) as i32,
                )
            }
            PnsShape::Compound(cmpnd) => {
                compound_hull(cmpnd.shapes(), clearance, walkaround_thickness)
            }
            PnsShape::Primitive(p) => {
                build_hull_for_primitive_shape(&p.as_shape_ref(), clearance, walkaround_thickness)
            }
        }
    }
}

/// Helper to translate any [`OwnedShape`] (the C++ `SHAPE::Move`).
pub(crate) fn move_owned_shape(shape: &mut OwnedShape, delta: Vector2I) {
    match shape {
        OwnedShape::Circle(c) => c.move_by(delta),
        OwnedShape::Rect(r) => r.move_by(delta),
        OwnedShape::Segment(s) => s.move_by(delta),
        OwnedShape::Arc(a) => a.move_by(delta),
        OwnedShape::LineChain(c) => c.move_by(delta),
        OwnedShape::Simple(s) => s.move_by(delta),
    }
}

/// Shared compound-hull logic from `SOLID::Hull`/`HOLE::Hull` for
/// `SHAPE_COMPOUND` shapes: union of per-primitive hulls.
pub(crate) fn compound_hull(
    shapes: &[OwnedShape],
    clearance: i32,
    walkaround_thickness: i32,
) -> ShapeLineChain {
    if shapes.len() == 1 {
        return build_hull_for_primitive_shape(
            &shapes[0].as_shape_ref(),
            clearance,
            walkaround_thickness,
        );
    }

    let mut hull_set = ShapePolySet::new();

    for shape in shapes {
        hull_set.add_outline(&build_hull_for_primitive_shape(
            &shape.as_shape_ref(),
            clearance,
            walkaround_thickness,
        ));
    }

    hull_set.simplify();
    if hull_set.outline_count() > 0 {
        hull_set.outline(0).clone()
    } else {
        ShapeLineChain::new()
    }
}
