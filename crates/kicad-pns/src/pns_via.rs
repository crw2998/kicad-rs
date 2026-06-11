//! Ported from `pcbnew/router/pns_via.h/.cpp` — `PNS::VIA` and `PNS::VVIA`,
//! including the force propagation (`PushoutForce`) used by the SHOVE engine.

use std::collections::BTreeMap;

use kicad_math::{collide_shapes, Box2I, Shape, ShapeCircle, ShapeLineChain, ShapeRef, Vector2I};

use crate::pns_hole::Hole;
use crate::pns_item::{ItemBase, ItemHandle, ItemView, NetHandle};
use crate::pns_layerset::LayerRange;
use crate::pns_node::{CollisionSearchOptions, HoleRef, NodeId, QueryHead, World};
use crate::pns_segment::gen_next_uid;
use crate::pns_utils::octagonal_hull;

/// `VIATYPE` (pcbnew/pcb_track_types.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViaType {
    Through,
    Buried,
    Blind,
    MicroVia,
    NotDefined,
}

/// `UNCONNECTED_LAYER_MODE` (pcbnew/padstack.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnconnectedLayerMode {
    KeepAll,
    StartEndOnly,
    RemoveAll,
    RemoveExceptStartAndEnd,
}

/// `PAD_DRILL_POST_MACHINING_MODE` (pcbnew/padstack.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadDrillPostMachining {
    Unknown,
    NotPostMachined,
    Counterbore,
    Countersink,
}

/// `VIA::STACK_MODE`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackMode {
    /// The via is the same size on every layer.
    Normal,
    /// Front / inner / back sizes (only sensible for through vias).
    FrontInnerBack,
    /// A different size on each layer.
    Custom,
}

pub const ALL_LAYERS: i32 = 0;
pub const INNER_LAYERS: i32 = 1;

/// `VIA_HANDLE`: identifies a via within a node without using pointers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViaHandle {
    pub valid: bool,
    pub pos: Vector2I,
    pub layers: LayerRange,
    pub net: Option<NetHandle>,
}

impl Default for ViaHandle {
    fn default() -> Self {
        ViaHandle {
            valid: false,
            pos: Vector2I::new(0, 0),
            layers: LayerRange::default(),
            net: None,
        }
    }
}

/// `PNS::VIA`.
#[derive(Debug)]
pub struct Via {
    pub base: ItemBase,
    pub uid: u64,
    stack_mode: StackMode,
    /// May contain 1..n diameters depending on `stack_mode`.
    diameters: BTreeMap<i32, i32>,
    shapes: BTreeMap<i32, ShapeCircle>,
    drill: i32,
    pos: Vector2I,
    via_type: ViaType,
    unconnected_layer_mode: UnconnectedLayerMode,
    is_free: bool,
    pub(crate) hole: Option<HoleRef>,
    hole_layers: LayerRange,
    pub secondary_hole_layers: Option<LayerRange>,
    pub secondary_drill: Option<i32>,
    pub primary_post_machining: Option<PadDrillPostMachining>,
    pub secondary_post_machining: Option<PadDrillPostMachining>,
    /// True for `VVIA` (virtual via): reports `HasHole() == false`.
    /// NOTE(kicad parity): `VIA::Clone()` of a `VVIA` returns a plain `VIA`
    /// in C++ (Clone is not overridden), so `clone_item` resets this flag.
    vvia: bool,
}

impl Via {
    /// The default `VIA()` constructor (dummy sizes; note the C++ leaves
    /// `m_shapes` empty so `Shape()` returns null).
    pub fn empty() -> Via {
        let mut diameters = BTreeMap::new();
        diameters.insert(0, 2); // Dummy value
        let mut v = Via {
            base: ItemBase::default(),
            uid: gen_next_uid(),
            stack_mode: StackMode::Normal,
            diameters,
            shapes: BTreeMap::new(),
            drill: 1, // Dummy value
            pos: Vector2I::new(0, 0),
            via_type: ViaType::Through,
            unconnected_layer_mode: UnconnectedLayerMode::KeepAll,
            is_free: false,
            hole: None,
            hole_layers: LayerRange::default(),
            secondary_hole_layers: None,
            secondary_drill: None,
            primary_post_machining: None,
            secondary_post_machining: None,
            vvia: false,
        };
        v.set_hole(Hole::make_circular_hole(v.pos, v.drill / 2, LayerRange::default()));
        v
    }

    pub fn new(
        pos: Vector2I,
        layers: LayerRange,
        diameter: i32,
        drill: i32,
        net: Option<NetHandle>,
        via_type: ViaType,
    ) -> Via {
        let mut diameters = BTreeMap::new();
        diameters.insert(0, diameter);
        let mut shapes = BTreeMap::new();
        shapes.insert(0, ShapeCircle::new(pos, diameter / 2));

        let base = ItemBase { net, layers, ..ItemBase::default() };

        let mut v = Via {
            base,
            uid: gen_next_uid(),
            stack_mode: StackMode::Normal,
            diameters,
            shapes,
            drill,
            pos,
            via_type,
            unconnected_layer_mode: UnconnectedLayerMode::KeepAll,
            is_free: false,
            hole: None,
            hole_layers: layers,
            secondary_hole_layers: None,
            secondary_drill: None,
            primary_post_machining: None,
            secondary_post_machining: None,
            vvia: false,
        };
        v.set_hole(Hole::make_circular_hole(pos, drill / 2, LayerRange::default()));
        v
    }

    /// `VVIA( aPos, aLayer, aDiameter, aNet )`
    pub fn new_virtual(pos: Vector2I, layer: i32, diameter: i32, net: Option<NetHandle>) -> Via {
        let mut v = Via::new(
            pos,
            LayerRange::new(layer, layer),
            diameter,
            diameter / 2,
            net,
            ViaType::Through,
        );
        v.base.is_virtual = true;
        v.vvia = true;
        v
    }

    pub fn stack_mode(&self) -> StackMode {
        self.stack_mode
    }

    /// `VIA::SetStackMode`
    pub fn set_stack_mode(&mut self, stack_mode: StackMode) {
        self.stack_mode = stack_mode;
    }

    /// `VIA::EffectiveLayer`
    pub fn effective_layer(&self, layer: i32) -> i32 {
        match self.stack_mode {
            StackMode::Normal => ALL_LAYERS,
            StackMode::FrontInnerBack => {
                if layer == self.base.layers.start() || layer == self.base.layers.end() {
                    return layer;
                }
                if self.base.layers.start() + 1 < self.base.layers.end() {
                    return self.base.layers.start() + 1;
                }
                self.base.layers.start()
            }
            StackMode::Custom => {
                if self.base.layers.overlaps_layer(layer) {
                    layer
                } else {
                    self.base.layers.start()
                }
            }
        }
    }

    /// `VIA::UniqueShapeLayers`
    pub fn unique_shape_layers(&self) -> Vec<i32> {
        match self.stack_mode {
            StackMode::Normal => vec![ALL_LAYERS],
            StackMode::FrontInnerBack => {
                vec![ALL_LAYERS, INNER_LAYERS, self.base.layers.end()]
            }
            StackMode::Custom => (self.base.layers.start()..=self.base.layers.end()).collect(),
        }
    }

    pub fn pos(&self) -> Vector2I {
        self.pos
    }

    /// `VIA::SetPos`
    pub fn set_pos(&mut self, pos: Vector2I) {
        self.pos = pos;

        for shape in self.shapes.values_mut() {
            shape.set_center(pos);
        }

        if let Some(HoleRef::Inline(hole)) = &mut self.hole {
            hole.set_center(pos);
        }
        // NOTE: arena-held holes are recentred by the World wrapper.
    }

    pub fn via_type(&self) -> ViaType {
        self.via_type
    }

    pub fn set_via_type(&mut self, via_type: ViaType) {
        self.via_type = via_type;
    }

    pub fn unconnected_layer_mode(&self) -> UnconnectedLayerMode {
        self.unconnected_layer_mode
    }

    pub fn set_unconnected_layer_mode(&mut self, mode: UnconnectedLayerMode) {
        self.unconnected_layer_mode = mode;
    }

    /// `VIA::ConnectsLayer`
    pub fn connects_layer(&self, layer: i32) -> bool {
        if self.unconnected_layer_mode == UnconnectedLayerMode::StartEndOnly {
            return layer == self.base.layers.start() || layer == self.base.layers.end();
        }
        self.base.layers.overlaps_layer(layer)
    }

    /// `VIA::Diameter( aLayer )`
    pub fn diameter(&self, layer: i32) -> i32 {
        let layer = self.effective_layer(layer);
        match self.diameters.get(&layer) {
            Some(d) => *d,
            // C++ wxCHECK falls back to the first stored diameter.
            None => self.diameters.values().next().copied().unwrap_or(0),
        }
    }

    /// `VIA::SetDiameter( aLayer, aDiameter )`
    pub fn set_diameter(&mut self, layer: i32, diameter: i32) {
        let layer = self.effective_layer(layer);
        self.diameters.insert(layer, diameter);

        match self.shapes.get_mut(&layer) {
            Some(shape) => shape.set_radius(diameter / 2),
            None => {
                self.shapes.insert(layer, ShapeCircle::new(self.pos, diameter / 2));
            }
        }
    }

    /// `VIA::PadstackMatches`
    pub fn padstack_matches(&self, other: &Via) -> bool {
        let my_layers = self.unique_shape_layers();
        let other_layers = other.unique_shape_layers();

        // NOTE(kicad parity): C++ uses std::equal over *our* range, which
        // would read out of bounds if the other list were shorter; we return
        // false in that case instead.
        if other_layers.len() < my_layers.len() {
            return false;
        }

        if !my_layers.iter().zip(other_layers.iter()).all(|(a, b)| a == b) {
            return false;
        }

        for i in my_layers {
            if self.diameter(i) != other.diameter(i) {
                return false;
            }
        }

        true
    }

    pub fn drill(&self) -> i32 {
        self.drill
    }

    /// `VIA::SetDrill`
    pub fn set_drill(&mut self, drill: i32) {
        self.drill = drill;

        if let Some(HoleRef::Inline(hole)) = &mut self.hole {
            hole.set_radius(drill / 2);
        }
        // NOTE: arena-held holes are resized by the World wrapper.
    }

    /// `VIA::SetHoleLayers`
    pub fn set_hole_layers(&mut self, layers: LayerRange) {
        self.hole_layers = layers;

        if let Some(HoleRef::Inline(hole)) = &mut self.hole {
            hole.base.layers = layers;
        }
    }

    pub fn hole_layers(&self) -> LayerRange {
        self.hole_layers
    }

    pub fn is_free(&self) -> bool {
        self.is_free
    }

    pub fn set_is_free(&mut self, free: bool) {
        self.is_free = free;
    }

    /// `VIA::Shape( aLayer )`
    pub fn shape(&self, layer: i32) -> Option<ShapeRef<'_>> {
        let layer = self.effective_layer(layer);
        self.shapes.get(&layer).map(ShapeRef::Circle)
    }

    /// `VIA::SetHole`: the hole becomes inline-owned; its layers are forced
    /// to the via's hole layers.
    pub fn set_hole(&mut self, mut hole: Hole) {
        hole.base.layers = self.hole_layers;
        self.hole = Some(HoleRef::Inline(Box::new(hole)));
    }

    /// `VIA::HasHole` (false for `VVIA`).
    pub fn has_hole(&self) -> bool {
        !self.vvia
    }

    pub fn is_vvia(&self) -> bool {
        self.vvia
    }

    pub fn hole_ref(&self) -> Option<&HoleRef> {
        self.hole.as_ref()
    }

    pub fn inline_hole(&self) -> Option<&Hole> {
        match &self.hole {
            Some(HoleRef::Inline(h)) => Some(h),
            _ => None,
        }
    }

    pub fn anchor(&self, _n: i32) -> Vector2I {
        self.pos
    }

    /// `VIA::Hull`
    pub fn hull(&self, clearance: i32, walkaround_thickness: i32, layer: i32) -> ShapeLineChain {
        debug_assert!(
            layer >= 0 || self.stack_mode == StackMode::Normal,
            "VIA::Hull called with invalid layer but viastack is complex"
        );

        let cl = clearance + walkaround_thickness / 2;
        // NOTE(kicad parity): the unflashed-layer hole-width narrowing
        // (ROUTER_IFACE::IsFlashedOnLayer) is not applied here; see
        // ItemView::hull.
        let width = self.diameter(layer);

        // Chamfer = width * ( 1 - sqrt(2)/2 ) for equilateral octagon
        octagonal_hull(
            self.pos - Vector2I::new(width / 2, width / 2),
            Vector2I::new(width, width),
            cl,
            ((2 * cl + width) as f64 * (1.0 - std::f64::consts::FRAC_1_SQRT_2)) as i32,
        )
    }

    /// `VIA::Clone()`: keeps the uid (fixme: oop in C++), creates a fresh
    /// circular inline hole, and — bug-for-bug — always returns a plain VIA
    /// even when cloning a VVIA.
    pub fn clone_item(&self) -> Via {
        let mut v = Via::empty();

        v.uid = self.uid;
        v.base.parent = self.base.parent;
        v.base.source_item = self.base.source_item;
        v.base.net = self.base.net;
        v.base.layers = self.base.layers;
        v.base.movable = self.base.movable;
        v.pos = self.pos;
        v.stack_mode = self.stack_mode;
        v.diameters = self.diameters.clone();
        v.drill = self.drill;

        v.shapes.clear();
        for (layer, shape) in &self.shapes {
            v.shapes.insert(*layer, ShapeCircle::new(self.pos, shape.get_radius()));
        }

        v.set_hole_layers(self.hole_layers);
        v.unconnected_layer_mode = self.unconnected_layer_mode;
        v.secondary_hole_layers = self.secondary_hole_layers;
        v.secondary_drill = self.secondary_drill;
        v.primary_post_machining = self.primary_post_machining;
        v.secondary_post_machining = self.secondary_post_machining;
        v.set_hole(Hole::make_circular_hole(self.pos, self.drill / 2, LayerRange::default()));
        v.base.rank = self.base.rank;
        v.base.marker = self.base.marker;
        v.base.routable = self.base.routable;
        v.via_type = self.via_type;
        v.is_free = self.is_free;
        v.base.is_virtual = self.base.is_virtual;

        v
    }

    /// The `VIA` copy constructor (`VIA( const VIA& )`) — same data as
    /// `clone_item` but with a *fresh* uid (the C++ copy ctor copies the
    /// LINKED_ITEM base which copies the uid... actually `LINKED_ITEM( const
    /// LINKED_ITEM& )` copies `m_uid`, so we copy it here too).
    pub fn copy(&self) -> Via {
        self.clone_item()
    }

    /// `VIA::ChangedArea`
    pub fn changed_area(&self, other: &Via) -> Option<Box2I> {
        if other.pos != self.pos {
            let mut tmp: Option<Box2I> = None;

            for layer in self.unique_shape_layers() {
                if let Some(ShapeRef::Circle(c)) = self.shape(layer) {
                    let b = c.bbox(0);
                    match &mut tmp {
                        Some(t) => {
                            t.merge(&b);
                        }
                        None => tmp = Some(b),
                    }
                }
            }

            for layer in other.unique_shape_layers() {
                if let Some(ShapeRef::Circle(c)) = other.shape(layer) {
                    let b = c.bbox(0);
                    match &mut tmp {
                        Some(t) => {
                            t.merge(&b);
                        }
                        None => tmp = Some(b),
                    }
                }
            }

            return tmp;
        }

        None
    }

    /// `VIA::MakeHandle`
    pub fn make_handle(&self) -> ViaHandle {
        ViaHandle { valid: true, pos: self.pos, layers: self.base.layers, net: self.base.net }
    }

    /// `VIA::PushoutForce( NODE* aNode, const ITEM* aOther, VECTOR2I& aForce )`
    /// — single-obstacle MTV.
    ///
    /// NOTE(kicad parity): like the C++, `elementForce` is *not* reset
    /// between layers — a layer that does not collide leaves the previous
    /// layer's MTV in place (the collision routine only writes the MTV when
    /// shapes actually collide).
    pub fn pushout_force_from_item(
        &self,
        world: &World,
        other: &ItemView,
        force: &mut Vector2I,
    ) -> bool {
        let self_view = ItemView::Via(self);
        let clearance = world.get_clearance(&self_view, Some(other), false);
        let mut element_force = Vector2I::new(0, 0);

        for layer in self_view.relevant_shape_layers(other) {
            if let (Some(other_shape), Some(my_shape)) = (other.shape(layer), self.shape(layer)) {
                collide_shapes(
                    &other_shape,
                    &my_shape,
                    clearance,
                    None,
                    None,
                    Some(&mut element_force),
                );
            }

            if element_force.squared_euclidean_norm() > force.squared_euclidean_norm() {
                *force = element_force;
            }
        }

        *force != Vector2I::new(0, 0)
    }

    /// `VIA::PushoutForce( NODE*, const VECTOR2I& aDirection, VECTOR2I&
    /// aForce, int aCollisionMask = ANY_T, int aMaxIterations = 10 )` — the
    /// iterative force propagation: keep nudging a via copy out of the way of
    /// the nearest obstacle until it stops colliding, accumulating the total
    /// translation.
    pub fn pushout_force(
        &self,
        world: &World,
        node: NodeId,
        direction: Vector2I,
        force_out: &mut Vector2I,
        collision_mask: i32,
        max_iterations: i32,
    ) -> bool {
        let mut iter = 0;
        let mut mv = self.clone_item();
        let mut total_force = Vector2I::new(0, 0);

        while iter < max_iterations {
            let opt = CollisionSearchOptions {
                limit_count: 1,
                kind_mask: collision_mask,
                use_clearance_epsilon: false,
                ..Default::default()
            };

            let obs = world.check_colliding_with_options(node, &QueryHead::Via(&mv), &opt);

            let Some(obs) = obs else { break };

            let mut force = Vector2I::new(0, 0);
            let coll_found = match obs.item {
                ItemHandle::World(id) => {
                    let other = world.arena().view(id);
                    mv.pushout_force_from_item(world, &other, &mut force)
                }
                // Transient obstacles cannot be reported when the head is a
                // plain via query.
                _ => false,
            };

            if !coll_found {
                // might happen (although rarely) that we see a collision, but
                // the MTV is zero... Assume force propagation has failed in
                // such case.
                return false;
            }

            // TODO(JE/C++) padstacks -- what is the correct logic here?
            let threshold = self.diameter(self.effective_layer(0)) / 4; // another stupid heuristic.
            let force_mag = force.euclidean_norm();

            // We've been through a lot of iterations already and our pushout
            // force is still too big? Perhaps the barycentric force goes in
            // the wrong direction, let's try to move along the 'lead' vector
            // instead (usually backwards to the cursor)
            if iter > max_iterations / 2 && force_mag > threshold {
                let l = direction.resize(threshold);
                total_force += l;
                mv.set_pos(mv.pos() + l);
            } else {
                // push along the minimum translation vector.
                // NOTE(kicad parity): the C++ contains `force.Resize(
                // threshold );` intended to clamp the force magnitude, but
                // `VECTOR2::Resize` is const and the result is discarded —
                // the clamp never happens. Ported bug-for-bug (no clamp).
                total_force += force;
                mv.set_pos(mv.pos() + force);
            }

            iter += 1;
        }

        if iter == max_iterations {
            return false;
        }

        *force_out = total_force;
        true
    }
}
