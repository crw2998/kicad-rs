//! Ported from `pcbnew/router/pns_item.h/.cpp` (plus `pns_linked_item.h`).
//!
//! The C++ `PNS::ITEM` hierarchy (virtual base class + `PnsKind` bitmask
//! downcasts + raw-pointer identity) is modelled as:
//!
//! * [`ItemData`] — an enum of the five *storable* item kinds (SOLID, SEGMENT,
//!   ARC, VIA, HOLE), owned by the [`Arena`](crate::pns_node::Arena) inside
//!   the [`World`](crate::pns_node::World). `LINE` and `JOINT` are never
//!   stored in the node tree in C++ either; they remain plain values.
//! * [`ItemId`] — a generational handle replacing `ITEM*` identity.
//! * [`ItemView`] — a borrowed, enum-dispatched view used wherever the C++
//!   passes `const ITEM*` for items that may or may not live in the arena
//!   (e.g. the routing "head" line and its attached via).
//! * [`ItemHandle`] — provenance of a collision operand, replacing C++
//!   pointer identity in `OBSTACLE` and the self-collision checks.

use kicad_math::{OwnedShape, ShapeCompound, ShapeLineChain, ShapeRef, Vector2I};

use crate::pns_arc::Arc;
use crate::pns_hole::Hole;
use crate::pns_layerset::LayerRange;
use crate::pns_line::Line;
use crate::pns_segment::Segment;
use crate::pns_solid::Solid;
use crate::pns_via::Via;

/// An owned shape as held by `SOLID`/`HOLE` (`SHAPE*` in C++): either a
/// primitive or a `SHAPE_COMPOUND`.
#[derive(Clone, Debug)]
pub enum PnsShape {
    Primitive(OwnedShape),
    Compound(ShapeCompound),
}

impl PnsShape {
    pub fn as_shape_ref(&self) -> ShapeRef<'_> {
        match self {
            PnsShape::Primitive(s) => s.as_shape_ref(),
            PnsShape::Compound(c) => ShapeRef::Compound(c),
        }
    }

    pub fn move_by(&mut self, delta: Vector2I) {
        match self {
            PnsShape::Primitive(s) => crate::pns_hole::move_owned_shape(s, delta),
            PnsShape::Compound(c) => c.move_by(delta),
        }
    }
}

/// `PNS::LineMarker` flags.
pub const MK_HEAD: i32 = 1 << 0;
pub const MK_VIOLATION: i32 = 1 << 3;
pub const MK_LOCKED: i32 = 1 << 4;
pub const MK_DP_COUPLED: i32 = 1 << 5;

/// `PNS::NET_HANDLE` — an opaque net identifier (`void*` in C++). The
/// internal value is owned by the router interface; `None` replaces the C++
/// `nullptr` (no net).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NetHandle(pub u64);

/// Stand-in for the C++ `BOARD_ITEM*` parent link. The router only ever uses
/// the parent for identity comparisons, KIID round-tripping and the
/// `GetLayer() == Edge_Cuts` test in `collideSimple`, so we keep an opaque id
/// (KIID-like) plus that one flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BoardItemRef {
    /// Opaque identity (e.g. a KIID hash) assigned by the board interface.
    pub id: u64,
    /// True if the parent lives on the Edge.Cuts layer (used for the
    /// castellated-pad collision exclusions).
    pub on_edge_cuts: bool,
}

/// `ITEM::PnsKind` (bitmask values preserved).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum Kind {
    Solid = 1,
    Line = 2,
    Joint = 4,
    Segment = 8,
    Arc = 16,
    Via = 32,
    DiffPair = 64,
    Hole = 128,
}

pub const INVALID_T: i32 = 0;
pub const SOLID_T: i32 = 1;
pub const LINE_T: i32 = 2;
pub const JOINT_T: i32 = 4;
pub const SEGMENT_T: i32 = 8;
pub const ARC_T: i32 = 16;
pub const VIA_T: i32 = 32;
pub const DIFF_PAIR_T: i32 = 64;
pub const HOLE_T: i32 = 128;
pub const ANY_T: i32 = 0xffff;
pub const LINKED_ITEM_MASK_T: i32 = SOLID_T | SEGMENT_T | ARC_T | VIA_T | HOLE_T;

impl Kind {
    pub fn mask(self) -> i32 {
        self as i32
    }

    /// `ITEM::KindStr()`
    pub fn kind_str(self) -> &'static str {
        match self {
            Kind::Arc => "arc",
            Kind::Line => "line",
            Kind::Segment => "segment",
            Kind::Via => "via",
            Kind::Joint => "joint",
            Kind::Solid => "solid",
            Kind::DiffPair => "diff-pair",
            Kind::Hole => "hole",
        }
    }
}

/// Owner of an arena item — replaces `OWNABLE_ITEM::m_owner` for the cases
/// that matter to the world model (`NODE` ownership and hole-owned-by-pad/via
/// ownership). Transient owners (LINE, ITEM_SET) are represented by `None` +
/// context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Node(crate::pns_node::NodeId),
    Item(ItemId),
}

/// Generational handle to an item stored in the arena (replaces `ITEM*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId {
    pub(crate) idx: u32,
    pub(crate) gen: u32,
}

/// Provenance of a collision operand. C++ records raw `ITEM*` pointers in
/// `OBSTACLE`; transient heads (the routed line, its attached via and their
/// holes) are not arena residents, so they get dedicated tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemHandle {
    /// An item stored in the world arena.
    World(ItemId),
    /// The transient head item itself.
    Head,
    /// The via attached to the end of a transient head LINE.
    HeadVia,
    /// The hole owned by the transient head item (via or solid head).
    HeadHole,
    /// The hole of the via attached to the end of a transient head LINE.
    HeadViaHole,
    /// Second transient operand of `World::collide` (the C++ compares raw
    /// pointers, so two distinct transient items never alias; the `Other`
    /// family preserves that distinction for transient-vs-transient
    /// collisions — e.g. SHOVE's `vtest.Collide( aCurrent, ... )`).
    Other,
    /// The via attached to the end of a transient `Other` LINE.
    OtherVia,
    /// The hole owned by the transient `Other` item.
    OtherHole,
    /// The hole of the via attached to the end of a transient `Other` LINE.
    OtherViaHole,
}

/// Common data shared by every item — the fields of the C++ `ITEM` base
/// class (minus the kind, which is implied by the containing enum variant).
#[derive(Clone, Debug)]
pub struct ItemBase {
    pub parent: Option<BoardItemRef>,
    pub source_item: Option<BoardItemRef>,
    pub layers: LayerRange,
    pub movable: bool,
    pub net: Option<NetHandle>,
    pub marker: i32,
    pub rank: i32,
    pub routable: bool,
    pub is_virtual: bool,
    pub is_free_pad: bool,
    pub is_compound_shape_primitive: bool,
    pub owner: Option<Owner>,
}

impl Default for ItemBase {
    fn default() -> Self {
        ItemBase {
            parent: None,
            source_item: None,
            layers: LayerRange::default(),
            movable: true,
            net: None,
            marker: 0,
            rank: -1,
            routable: true,
            is_virtual: false,
            is_free_pad: false,
            is_compound_shape_primitive: false,
            owner: None,
        }
    }
}

impl ItemBase {
    /// `ITEM` copy constructor semantics: everything is copied except the
    /// owner, which is reset.
    pub fn clone_unowned(&self) -> ItemBase {
        let mut b = self.clone();
        b.owner = None;
        b
    }

    /// `ITEM::SetParent` — also updates the source item when non-null.
    pub fn set_parent(&mut self, parent: Option<BoardItemRef>) {
        self.parent = parent;
        if parent.is_some() {
            self.source_item = parent;
        }
    }

    pub fn set_layer(&mut self, layer: i32) {
        self.layers = LayerRange::single(layer);
    }
}

/// A storable router item (the kinds `NODE`/`INDEX` can hold).
#[derive(Debug)]
pub enum ItemData {
    Solid(Solid),
    Segment(Segment),
    Arc(Arc),
    Via(Via),
    Hole(Hole),
}

impl ItemData {
    pub fn kind(&self) -> Kind {
        match self {
            ItemData::Solid(_) => Kind::Solid,
            ItemData::Segment(_) => Kind::Segment,
            ItemData::Arc(_) => Kind::Arc,
            ItemData::Via(_) => Kind::Via,
            ItemData::Hole(_) => Kind::Hole,
        }
    }

    pub fn base(&self) -> &ItemBase {
        match self {
            ItemData::Solid(x) => &x.base,
            ItemData::Segment(x) => &x.base,
            ItemData::Arc(x) => &x.base,
            ItemData::Via(x) => &x.base,
            ItemData::Hole(x) => &x.base,
        }
    }

    pub fn base_mut(&mut self) -> &mut ItemBase {
        match self {
            ItemData::Solid(x) => &mut x.base,
            ItemData::Segment(x) => &mut x.base,
            ItemData::Arc(x) => &mut x.base,
            ItemData::Via(x) => &mut x.base,
            ItemData::Hole(x) => &mut x.base,
        }
    }
}

/// Parent of a HOLE when viewed (`HOLE::ParentPadVia()`).
#[derive(Clone, Copy)]
pub enum HoleParent<'a> {
    Via(&'a Via),
    Solid(&'a Solid),
}

impl<'a> HoleParent<'a> {
    pub fn as_view(self) -> ItemView<'a> {
        match self {
            HoleParent::Via(v) => ItemView::Via(v),
            HoleParent::Solid(s) => ItemView::Solid(s),
        }
    }
}

/// Borrowed, kind-dispatched view of any item (`const ITEM*`).
#[derive(Clone, Copy)]
pub enum ItemView<'a> {
    Solid(&'a Solid),
    Segment(&'a Segment),
    Arc(&'a Arc),
    Via(&'a Via),
    Hole {
        hole: &'a Hole,
        /// `HOLE::m_parentPadVia`, resolved at view-construction time.
        parent: Option<HoleParent<'a>>,
    },
    Line(&'a Line),
}

impl<'a> ItemView<'a> {
    pub fn kind(&self) -> Kind {
        match self {
            ItemView::Solid(_) => Kind::Solid,
            ItemView::Segment(_) => Kind::Segment,
            ItemView::Arc(_) => Kind::Arc,
            ItemView::Via(_) => Kind::Via,
            ItemView::Hole { .. } => Kind::Hole,
            ItemView::Line(_) => Kind::Line,
        }
    }

    /// `ITEM::OfKind`
    pub fn of_kind(&self, kind_mask: i32) -> bool {
        (kind_mask & self.kind().mask()) != 0
    }

    pub fn base(&self) -> &'a ItemBase {
        match self {
            ItemView::Solid(x) => &x.base,
            ItemView::Segment(x) => &x.base,
            ItemView::Arc(x) => &x.base,
            ItemView::Via(x) => &x.base,
            ItemView::Hole { hole, .. } => &hole.base,
            ItemView::Line(x) => &x.base,
        }
    }

    /// `ITEM::Net()` (virtual; HOLE delegates to its parent pad/via).
    pub fn net(&self) -> Option<NetHandle> {
        match self {
            ItemView::Hole { hole, parent } => match parent {
                Some(p) => p.as_view().base().net,
                None => hole.base.net,
            },
            _ => self.base().net,
        }
    }

    pub fn layers(&self) -> LayerRange {
        self.base().layers
    }

    /// `ITEM::LayersOverlap`
    pub fn layers_overlap(&self, other: &ItemView) -> bool {
        self.layers().overlaps(&other.layers())
    }

    /// `ITEM::Marker()` (LINE aggregates its links' markers — that variant
    /// needs the arena, see [`Line::marker`]).
    pub fn marker_simple(&self) -> i32 {
        self.base().marker
    }

    /// `ITEM::IsLocked()` on the simple (non-LINE) marker.
    pub fn is_locked(&self) -> bool {
        self.marker_simple() & MK_LOCKED != 0
    }

    pub fn is_virtual(&self) -> bool {
        self.base().is_virtual
    }

    pub fn is_routable(&self) -> bool {
        self.base().routable
    }

    /// `ITEM::IsFreePad()`: free-pad flag of the item or of its parent
    /// pad/via (for holes).
    pub fn is_free_pad(&self) -> bool {
        if self.base().is_free_pad {
            return true;
        }
        if let ItemView::Hole { parent: Some(p), .. } = self {
            return p.as_view().base().is_free_pad;
        }
        false
    }

    /// `ITEM::HasHole()` (virtual; only VIA and SOLID may have one, VVIA
    /// reports false).
    pub fn has_hole(&self) -> bool {
        match self {
            ItemView::Via(v) => v.has_hole(),
            ItemView::Solid(s) => s.hole.is_some(),
            _ => false,
        }
    }

    /// `ITEM::Shape( aLayer )`
    pub fn shape(&self, layer: i32) -> Option<ShapeRef<'a>> {
        match self {
            ItemView::Solid(s) => s.shape.as_ref().map(|sh| sh.as_shape_ref()),
            ItemView::Segment(s) => Some(ShapeRef::Segment(s.shape_segment())),
            ItemView::Arc(a) => Some(ShapeRef::Arc(a.carc())),
            ItemView::Via(v) => v.shape(layer),
            ItemView::Hole { hole, .. } => hole.shape.as_ref().map(|sh| sh.as_shape_ref()),
            ItemView::Line(l) => Some(ShapeRef::LineChain(l.cline())),
        }
    }

    /// `ITEM::UniqueShapeLayers()`
    pub fn unique_shape_layers(&self) -> Vec<i32> {
        match self {
            ItemView::Via(v) => v.unique_shape_layers(),
            _ => vec![-1],
        }
    }

    /// `ITEM::HasUniqueShapeLayers()`
    pub fn has_unique_shape_layers(&self) -> bool {
        matches!(self, ItemView::Via(_))
    }

    /// `ITEM::RelevantShapeLayers( aOther )`
    pub fn relevant_shape_layers(&self, other: &ItemView) -> Vec<i32> {
        if !self.has_unique_shape_layers() && !other.has_unique_shape_layers() {
            return vec![-1];
        }

        let mut layers = self.unique_shape_layers();
        layers.extend(other.unique_shape_layers());
        layers.sort_unstable();
        layers.dedup();
        layers
    }

    /// `ITEM::Anchor( n )`
    pub fn anchor(&self, n: i32) -> Vector2I {
        match self {
            ItemView::Solid(s) => s.anchor(n),
            ItemView::Segment(s) => s.anchor(n),
            ItemView::Arc(a) => a.anchor(n),
            ItemView::Via(v) => v.anchor(n),
            ItemView::Hole { .. } => Vector2I::new(0, 0),
            ItemView::Line(l) => l.anchor(n),
        }
    }

    /// `ITEM::AnchorCount()`
    pub fn anchor_count(&self) -> i32 {
        match self {
            ItemView::Solid(s) => s.anchor_count(),
            ItemView::Segment(_) | ItemView::Arc(_) => 2,
            ItemView::Via(_) => 1,
            ItemView::Hole { .. } => 0,
            ItemView::Line(l) => l.anchor_count(),
        }
    }

    /// `LINKED_ITEM::Width()` (0 for non-linked items, as in C++).
    pub fn width(&self) -> i32 {
        match self {
            ItemView::Segment(s) => s.width(),
            ItemView::Arc(a) => a.width(),
            _ => 0,
        }
    }

    /// `ITEM::Hull( aClearance, aWalkaroundThickness, aLayer )`.
    ///
    /// NOTE(kicad parity): `VIA::Hull` in C++ consults the global
    /// `ROUTER_IFACE::IsFlashedOnLayer` singleton to shrink the hull of
    /// unflashed vias to the hole size; the singleton does not exist here, so
    /// the via is always treated as flashed. The board-backed rule resolver
    /// can compensate via `RuleResolver::hull_cache`.
    pub fn hull(&self, clearance: i32, walkaround_thickness: i32, layer: i32) -> ShapeLineChain {
        match self {
            ItemView::Solid(s) => s.hull(clearance, walkaround_thickness, layer),
            ItemView::Segment(s) => s.hull(clearance, walkaround_thickness, layer),
            ItemView::Arc(a) => a.hull(clearance, walkaround_thickness, layer),
            ItemView::Via(v) => v.hull(clearance, walkaround_thickness, layer),
            ItemView::Hole { hole, .. } => hole.hull(clearance, walkaround_thickness, layer),
            // ITEM base class default: empty hull.
            ItemView::Line(_) => ShapeLineChain::new(),
        }
    }

    /// `ITEM::Format()` (no net name without an interface).
    pub fn format(&self) -> String {
        format!(
            "{} layers {} {}",
            self.kind().kind_str(),
            self.layers().start(),
            self.layers().end()
        )
    }
}
