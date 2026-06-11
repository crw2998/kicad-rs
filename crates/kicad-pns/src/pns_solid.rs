//! Ported from `pcbnew/router/pns_solid.h/.cpp` — `PNS::SOLID`.

use kicad_math::{EdaAngle, ShapeLineChain, Vector2I, ANGLE_0};

use crate::pns_hole::{compound_hull, Hole};
use crate::pns_item::{ItemBase, PnsShape};
use crate::pns_node::{Arena, HoleRef};
use crate::pns_utils::build_hull_for_primitive_shape;

/// `PNS::SOLID` — a pad / graphic obstacle.
#[derive(Debug)]
pub struct Solid {
    pub base: ItemBase,
    pub pos: Vector2I,
    pub shape: Option<PnsShape>,
    pub offset: Vector2I,
    pub pad_to_die: i32,
    pub pad_to_die_delay: i32,
    pub orientation: EdaAngle,
    pub hole: Option<HoleRef>,
    pub anchor_points: Vec<Vector2I>,
}

impl Default for Solid {
    fn default() -> Self {
        let base = ItemBase { movable: false, ..ItemBase::default() };
        Solid {
            base,
            pos: Vector2I::new(0, 0),
            shape: None,
            offset: Vector2I::new(0, 0),
            pad_to_die: 0,
            pad_to_die_delay: 0,
            orientation: ANGLE_0,
            hole: None,
            anchor_points: Vec::new(),
        }
    }
}

impl Solid {
    pub fn new() -> Self {
        Solid::default()
    }

    /// `SOLID::SetShape` (takes ownership; the previous shape is dropped).
    pub fn set_shape(&mut self, shape: PnsShape) {
        self.shape = Some(shape);
    }

    /// `SOLID::SetHole`: the hole becomes owned by the solid (inline) and its
    /// layers are forced to the solid's layers.
    pub fn set_hole(&mut self, mut hole: Hole) {
        // fixme(C++): backdrill vias can have hole layer set different than
        // copper layer set
        hole.base.layers = self.base.layers;
        self.hole = Some(HoleRef::Inline(Box::new(hole)));
    }

    /// `SOLID::SetPos`: moves the shape and hole along.
    pub fn set_pos(&mut self, center: Vector2I) {
        let delta = center - self.pos;

        if let Some(shape) = &mut self.shape {
            shape.move_by(delta);
        }

        if let Some(HoleRef::Inline(hole)) = &mut self.hole {
            hole.move_by(delta);
        }
        // NOTE: arena-held holes are moved by the World (see
        // `World::solid_set_pos`), since they are not reachable from here.

        self.pos = center;
    }

    /// `SOLID::Anchor( aN )`
    pub fn anchor(&self, n: i32) -> Vector2I {
        if self.anchor_points.is_empty() {
            self.pos
        } else {
            self.anchor_points.get(n as usize).copied().unwrap_or(self.pos)
        }
    }

    /// `SOLID::AnchorCount()`
    pub fn anchor_count(&self) -> i32 {
        if self.anchor_points.is_empty() {
            1
        } else {
            self.anchor_points.len() as i32
        }
    }

    /// `SOLID::Hull`
    pub fn hull(&self, clearance: i32, walkaround_thickness: i32, _layer: i32) -> ShapeLineChain {
        let Some(shape) = &self.shape else {
            return ShapeLineChain::new();
        };

        match shape {
            PnsShape::Compound(cmpnd) => {
                compound_hull(cmpnd.shapes(), clearance, walkaround_thickness)
            }
            PnsShape::Primitive(p) => {
                build_hull_for_primitive_shape(&p.as_shape_ref(), clearance, walkaround_thickness)
            }
        }
    }

    /// `SOLID::Clone()` (the copy constructor): deep-copies shape and hole.
    /// Needs the arena to resolve an arena-held hole.
    pub fn clone_item(&self, arena: &Arena) -> Solid {
        let mut s = Solid {
            base: self.base.clone_unowned(),
            pos: self.pos,
            shape: self.shape.clone(),
            offset: self.offset,
            pad_to_die: self.pad_to_die,
            pad_to_die_delay: self.pad_to_die_delay,
            orientation: self.orientation,
            hole: None,
            anchor_points: self.anchor_points.clone(),
        };

        if let Some(hole_ref) = &self.hole {
            let cloned = match hole_ref {
                HoleRef::Inline(h) => h.clone_item(),
                HoleRef::Arena(id) => arena.hole(*id).clone_item(),
            };
            s.set_hole(cloned);
        }

        s
    }

    /// Hole as inline reference, when present and inline.
    pub fn inline_hole(&self) -> Option<&Hole> {
        match &self.hole {
            Some(HoleRef::Inline(h)) => Some(h),
            _ => None,
        }
    }
}
