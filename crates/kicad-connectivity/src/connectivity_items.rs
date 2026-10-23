//! CN_ANCHOR / CN_ITEM / CN_ZONE_LAYER / CN_CLUSTER / CN_LIST.
//!
//! Port of `pcbnew/connectivity/connectivity_items.{h,cpp}`. The C++ uses raw
//! pointers + `shared_ptr`; we use an index-based arena ([`CnList`]). Each
//! [`CnItem`] owns its anchors and precomputed geometry.

use std::sync::OnceLock;

use kicad_math::box2::Box2I;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;

use kicad_pcb::layer_ids::PcbLayerId;

use crate::board_index::{BoardItemRef, ItemKind};
use crate::zone_layer_index::IslandIndex;

/// B_Cu is nominally layer id 2, but the connectivity layer-range logic remaps
/// it to `i32::MAX` so it always sorts above inner layers (mirrors
/// `CN_ITEM::SetLayers`). This returns the connectivity-space layer index.
pub fn cn_layer(layer: PcbLayerId) -> i32 {
    if layer == PcbLayerId::BCu {
        i32::MAX
    } else {
        layer.as_i32()
    }
}

/// Index of a CN_ITEM inside a [`CnList`].
pub type CnItemId = usize;

/// `CN_ANCHOR`: a connectable point owned by a CN_ITEM.
#[derive(Debug, Clone)]
pub struct CnAnchor {
    pub pos: Vector2I,
    pub item: CnItemId,
    /// Tag used by the ratsnest MST.
    pub tag: i32,
    /// Whether this node can be a ratsnest target.
    pub no_line: bool,
    /// Cluster this anchor belongs to (set during ratsnest build).
    pub cluster: Option<usize>,
}

impl CnAnchor {
    pub fn new(pos: Vector2I, item: CnItemId) -> Self {
        CnAnchor {
            pos,
            item,
            tag: -1,
            no_line: false,
            cluster: None,
        }
    }

    pub fn dist(&self, other: &CnAnchor) -> u32 {
        let dx = (self.pos.x - other.pos.x) as i64;
        let dy = (self.pos.y - other.pos.y) as i64;
        (((dx * dx + dy * dy) as f64).sqrt()).round() as u32
    }
}

/// Zone-layer specific data for a CN_ITEM that is a zone island.
#[derive(Debug, Clone)]
pub struct ZoneLayerData {
    pub zone: usize,
    pub subpoly_index: i32,
    pub layer: PcbLayerId,
    /// Cached copy of the island outer outline (the subpoly's contour 0).
    /// Used for anchors, teardrop collision and zone-zone connection.
    pub outline: ShapeLineChain,
    /// The full island polygon (outline + holes) as a single-polygon
    /// SHAPE_POLY_SET, used for hole-respecting point containment — the
    /// equivalent of the C++ triangulated-polygon RTree search.
    pub island: ShapePolySet,
    pub is_teardrop: bool,
    /// `CN_ZONE_LAYER::m_rTree`: the island's edge/triangle index, built on
    /// first query (`None` inside if the island is not a single polygon, in
    /// which case the brute-force predicates are used).
    pub(crate) index: OnceLock<Option<IslandIndex>>,
}

impl ZoneLayerData {
    /// The island's copper area in IU² (nm²): the absolute area of the filled
    /// OUTLINE (contour 0). Mirrors KiCad's island-area test at
    /// `zone_filler.cpp:988` (`outline.Area( true )`) used for MIN_ISLAND_AREA
    /// island removal — holes (thermal antipads) are NOT subtracted. The small
    /// public accessor the `islands` report uses to size each filled region
    /// without reaching into the geometry itself.
    pub fn area_iu(&self) -> f64 {
        self.outline.area(true)
    }

    /// The island's spatial index (`CN_ZONE_LAYER::BuildRTree`), built once on
    /// first use.
    pub(crate) fn island_index(&self) -> Option<&IslandIndex> {
        self.index
            .get_or_init(|| IslandIndex::build(&self.island))
            .as_ref()
    }
}

/// `CN_ITEM` (and `CN_ZONE_LAYER` via [`ZoneLayerData`]).
#[derive(Debug, Clone)]
pub struct CnItem {
    pub parent: BoardItemRef,
    pub kind: ItemKind,
    /// Net code as stored on the board (the *origin* net; propagation result
    /// lives in [`CnList::net_of`]).
    pub board_net: i32,
    /// Can the net propagator modify the netcode for this item?
    pub can_change_net: bool,
    pub valid: bool,
    pub dirty: bool,
    pub start_layer: i32,
    pub end_layer: i32,
    pub bbox: Box2I,
    pub anchors: Vec<usize>,
    /// Indices of physically-touching CN_ITEMs (sorted, deduped).
    pub connected: Vec<CnItemId>,
    /// Present iff this item is a zone island.
    pub zone: Option<ZoneLayerData>,
}

impl CnItem {
    /// `CN_ITEM::AnchorCount`.
    pub fn anchor_count(&self) -> usize {
        if !self.valid {
            return 0;
        }
        if let Some(z) = &self.zone {
            return if z.outline.point_count() > 0 { 1 } else { 0 };
        }
        match self.kind {
            ItemKind::Track | ItemKind::Arc => 2,
            ItemKind::Shape => self.anchors.len(),
            _ => 1,
        }
    }

    pub fn add_connection(&mut self, other: CnItemId) {
        if let Err(pos) = self.connected.binary_search(&other) {
            self.connected.insert(pos, other);
        }
    }
}

/// `CN_LIST`: arena of CN_ITEMs and their anchors.
#[derive(Debug, Default)]
pub struct CnList {
    pub items: Vec<CnItem>,
    pub anchors: Vec<CnAnchor>,
    pub dirty: bool,
    /// Propagated net codes (index = CnItemId). Initialized to `board_net`.
    pub net_of: Vec<i32>,
}

impl CnList {
    pub fn new() -> Self {
        CnList::default()
    }

    /// `CN_ITEM::Net()` — propagated net (or board net if not propagated yet).
    pub fn net(&self, id: CnItemId) -> i32 {
        let it = &self.items[id];
        if !it.valid {
            return -1;
        }
        self.net_of[id]
    }

    pub fn add_anchor(&mut self, item: CnItemId, pos: Vector2I) -> usize {
        let aid = self.anchors.len();
        self.anchors.push(CnAnchor::new(pos, item));
        self.items[item].anchors.push(aid);
        aid
    }

    pub fn connect(&mut self, a: CnItemId, b: CnItemId) {
        self.items[a].add_connection(b);
        self.items[b].add_connection(a);
    }
}
