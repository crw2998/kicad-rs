//! Ported from `pcbnew/router/pns_node.h/.cpp` — `PNS::NODE`, plus the
//! collision logic from `pns_item.cpp` (`ITEM::collideSimple`) which needs
//! full access to the world.
//!
//! # Architecture
//!
//! The C++ NODE is an overlay world: the root node owns the board items;
//! branches share the parent's items and track local additions (their own
//! `INDEX`) and removals (`m_override`). Raw pointers and intrusive
//! ownership are replaced by:
//!
//! * [`Arena`]: a generational slot arena owning every storable item
//!   ([`ItemData`]); [`ItemId`] replaces `ITEM*`.
//! * [`World`]: owns the arena **and** the whole node tree ([`NodeId`]
//!   handles); every C++ `NODE` method becomes a `World` method taking the
//!   node id as its first argument.
//! * `OWNABLE_ITEM::m_owner` becomes [`Owner`] stored in each item
//!   (`Owner::Node` / `Owner::Item` for pad/via-owned holes).
//!
//! Branch/commit/restore semantics are preserved exactly:
//! * `branch()` of the root creates an empty child; of a non-root branch
//!   deep-copies index/joints/overrides (C++ clones the same data).
//! * removals of root-owned items in a branch only insert into `overrides`;
//! * `commit()` re-plays the child's overrides as removals on the target and
//!   re-adds (re-owns) every item in the child's index, then kills all
//!   children and releases garbage;
//! * `kill_children()` frees branch-owned items, leaving the parent intact.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use kicad_math::{
    collide_shapes, Box2I, Intersection, ShapeCircle, ShapeLineChain, ShapeRef, Vector2I,
};

use crate::direction45::CornerMode;
use crate::pns_arc::Arc;
use crate::pns_hole::Hole;
use crate::pns_item::{
    BoardItemRef, HoleParent, ItemData, ItemHandle, ItemId, ItemView, Kind, NetHandle, Owner,
    PnsShape, MK_HEAD, MK_VIOLATION,
};
use crate::pns_itemset::ItemSet;
use crate::pns_joint::{Joint, JointTag};
use crate::pns_layerset::LayerRange;
use crate::pns_line::{Line, LineVia};
use crate::pns_segment::Segment;
use crate::pns_solid::Solid;
use crate::pns_utils::hull_intersection;
use crate::pns_via::{Via, ViaHandle};
use crate::pns_index::Index;
use crate::pns_routing_settings::RoutingSettings;

// ---------------------------------------------------------------------------
// Arena
// ---------------------------------------------------------------------------

/// A hole owned by a `VIA`/`SOLID`: inline while the parent is transient,
/// promoted to the arena when the parent is added to a node.
#[derive(Debug)]
pub enum HoleRef {
    Inline(Box<Hole>),
    Arena(ItemId),
}

impl HoleRef {
    pub fn arena_id(&self) -> Option<ItemId> {
        match self {
            HoleRef::Arena(id) => Some(*id),
            HoleRef::Inline(_) => None,
        }
    }
}

#[derive(Debug, Default)]
struct Slot {
    gen: u32,
    data: Option<ItemData>,
}

/// Generational arena of router items (replaces heap `ITEM*` ownership).
#[derive(Debug, Default)]
pub struct Arena {
    slots: Vec<Slot>,
    free: Vec<u32>,
}

impl Arena {
    pub fn new() -> Self {
        Arena::default()
    }

    pub fn alloc(&mut self, data: ItemData) -> ItemId {
        match self.free.pop() {
            Some(idx) => {
                let slot = &mut self.slots[idx as usize];
                slot.data = Some(data);
                ItemId { idx, gen: slot.gen }
            }
            None => {
                let idx = self.slots.len() as u32;
                self.slots.push(Slot { gen: 0, data: Some(data) });
                ItemId { idx, gen: 0 }
            }
        }
    }

    pub fn free(&mut self, id: ItemId) {
        if let Some(slot) = self.slots.get_mut(id.idx as usize) {
            if slot.gen == id.gen && slot.data.is_some() {
                slot.data = None;
                slot.gen = slot.gen.wrapping_add(1);
                self.free.push(id.idx);
            }
        }
    }

    pub fn contains(&self, id: ItemId) -> bool {
        self.get(id).is_some()
    }

    pub fn get(&self, id: ItemId) -> Option<&ItemData> {
        self.slots
            .get(id.idx as usize)
            .filter(|s| s.gen == id.gen)
            .and_then(|s| s.data.as_ref())
    }

    pub fn get_mut(&mut self, id: ItemId) -> Option<&mut ItemData> {
        self.slots
            .get_mut(id.idx as usize)
            .filter(|s| s.gen == id.gen)
            .and_then(|s| s.data.as_mut())
    }

    /// Panicking accessor — ids are internal invariants, never file input.
    #[track_caller]
    pub fn item(&self, id: ItemId) -> &ItemData {
        match self.get(id) {
            Some(item) => item,
            None => panic!("stale ItemId {:?}", id),
        }
    }

    #[track_caller]
    pub fn item_mut(&mut self, id: ItemId) -> &mut ItemData {
        match self.get_mut(id) {
            Some(item) => item,
            None => panic!("stale ItemId {:?}", id),
        }
    }

    #[track_caller]
    pub fn hole(&self, id: ItemId) -> &Hole {
        match self.item(id) {
            ItemData::Hole(h) => h,
            _ => panic!("ItemId {:?} is not a hole", id),
        }
    }

    /// Build an [`ItemView`] resolving a hole's parent pad/via.
    #[track_caller]
    pub fn view(&self, id: ItemId) -> ItemView<'_> {
        match self.item(id) {
            ItemData::Solid(s) => ItemView::Solid(s),
            ItemData::Segment(s) => ItemView::Segment(s),
            ItemData::Arc(a) => ItemView::Arc(a),
            ItemData::Via(v) => ItemView::Via(v),
            ItemData::Hole(h) => {
                let parent = h.parent_pad_via.and_then(|pid| match self.get(pid) {
                    Some(ItemData::Via(v)) => Some(HoleParent::Via(v)),
                    Some(ItemData::Solid(s)) => Some(HoleParent::Solid(s)),
                    _ => None,
                });
                ItemView::Hole { hole: h, parent }
            }
        }
    }

    /// `ITEM::Net()` of an arena item (virtual dispatch incl. HOLE).
    pub fn net_of(&self, id: ItemId) -> Option<NetHandle> {
        self.view(id).net()
    }

    /// `LINKED_ITEM::Uid()` of an arena item, when it is a LINKED_ITEM
    /// (segment/arc/via). Solids and holes are not LINKED_ITEMs in C++;
    /// callers that static_cast them anyway (SHOVE's collision filter) read
    /// garbage uids there — `None` reproduces the practical effect (the
    /// root-line map never matches).
    pub fn uid_of(&self, id: ItemId) -> Option<u64> {
        match self.get(id)? {
            ItemData::Segment(s) => Some(s.uid),
            ItemData::Arc(a) => Some(a.uid),
            ItemData::Via(v) => Some(v.uid),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Rule resolver
// ---------------------------------------------------------------------------

/// `PNS::CONSTRAINT_TYPE`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConstraintType {
    Clearance = 1,
    DiffPairGap = 2,
    Length = 3,
    Width = 4,
    ViaDiameter = 5,
    ViaHole = 6,
    HoleClearance = 7,
    EdgeClearance = 8,
    HoleToHole = 9,
    DiffPairSkew = 10,
    MaxUncoupled = 11,
    PhysicalClearance = 12,
    PhysicalHoleClearance = 13,
}

/// `MINOPTMAX<int>` (core/minoptmax.h), minimal port.
#[derive(Clone, Copy, Debug, Default)]
pub struct MinOptMax {
    pub min: Option<i32>,
    pub opt: Option<i32>,
    pub max: Option<i32>,
}

impl MinOptMax {
    pub fn min(&self) -> i32 {
        self.min.unwrap_or(0)
    }

    pub fn set_min(&mut self, v: i32) {
        self.min = Some(v);
    }
}

/// `PNS::CONSTRAINT`
#[derive(Clone, Debug)]
pub struct Constraint {
    pub constraint_type: ConstraintType,
    pub value: MinOptMax,
    pub allowed: bool,
    pub rule_name: String,
    pub from_name: String,
    pub to_name: String,
    pub is_time_domain: bool,
}

impl Default for Constraint {
    fn default() -> Self {
        Constraint {
            constraint_type: ConstraintType::Clearance,
            value: MinOptMax::default(),
            allowed: false,
            rule_name: String::new(),
            from_name: String::new(),
            to_name: String::new(),
            is_time_domain: false,
        }
    }
}

/// `PNS::RULE_RESOLVER`.
///
/// Methods take `&self`; implementations needing caches should use interior
/// mutability (the C++ resolvers are externally-shared mutable objects).
/// `is_flashed_on_layer` is folded in from `ROUTER_IFACE` (the C++ accesses
/// it through the `ROUTER` singleton inside `collideSimple`).
pub trait RuleResolver {
    fn clearance(&self, a: &ItemView, b: Option<&ItemView>, use_clearance_epsilon: bool) -> i32;

    fn has_user_defined_physical_constraint(&self) -> bool {
        false
    }

    fn dp_coupled_net(&self, _net: Option<NetHandle>) -> Option<NetHandle> {
        None
    }

    fn dp_net_polarity(&self, _net: Option<NetHandle>) -> i32 {
        -1
    }

    /// `DpNetPair`: P/N nets of the pair `item` belongs to.
    fn dp_net_pair(&self, _item: &ItemView) -> Option<(NetHandle, NetHandle)> {
        None
    }

    fn net_code(&self, _net: Option<NetHandle>) -> i32 {
        -1
    }

    fn net_name(&self, _net: Option<NetHandle>) -> String {
        String::new()
    }

    fn is_in_net_tie(&self, _a: &ItemView) -> bool {
        false
    }

    fn is_net_tie_exclusion(
        &self,
        _item: &ItemView,
        _collision_pos: Vector2I,
        _colliding_item: &ItemView,
    ) -> bool {
        false
    }

    fn is_drilled_hole(&self, _item: &ItemView) -> bool {
        false
    }

    fn is_non_plated_slot(&self, _item: &ItemView) -> bool {
        false
    }

    /// Returns true if `obstacle` is a keepout. Sets `enforce` if its rules
    /// exclude `item`.
    fn is_keepout(&self, _obstacle: &ItemView, _item: &ItemView, _enforce: &mut bool) -> bool {
        false
    }

    fn query_constraint(
        &self,
        constraint_type: ConstraintType,
        a: &ItemView,
        b: Option<&ItemView>,
        layer: i32,
        constraint: &mut Constraint,
    ) -> bool;

    fn clearance_epsilon(&self) -> i32 {
        0
    }

    /// From `ROUTER_IFACE::IsFlashedOnLayer` (see module docs).
    fn is_flashed_on_layer(&self, _item: &ItemView, _layers: LayerRange) -> bool {
        true
    }

    /// `RULE_RESOLVER::HullCache` — default has no cache.
    fn hull_cache(
        &self,
        item: &ItemView,
        clearance: i32,
        walkaround_thickness: i32,
        layer: i32,
    ) -> ShapeLineChain {
        item.hull(clearance, walkaround_thickness, layer)
    }
}

// ---------------------------------------------------------------------------
// Collision search structures
// ---------------------------------------------------------------------------

/// `PNS::OBSTACLE`. Ordering/equality use only `(head, item)` — exactly the
/// C++ `operator<`/`operator==` over the two pointers (here: handles, which
/// makes the ordering deterministic).
#[derive(Clone, Copy, Debug)]
pub struct Obstacle {
    /// Head we searched collisions against.
    pub head: ItemHandle,
    /// Item found colliding with the head.
    pub item: ItemHandle,
    /// First intersection between the head and the hull.
    pub ip_first: Vector2I,
    pub clearance: i32,
    pub pos: Vector2I,
    /// Distance to the first intersection.
    pub dist_first: i32,
    /// Worst-case width of the tracks connected to the item.
    pub max_fanout_width: i32,
}

impl PartialEq for Obstacle {
    fn eq(&self, other: &Self) -> bool {
        self.head == other.head && self.item == other.item
    }
}

impl Eq for Obstacle {}

impl PartialOrd for Obstacle {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Obstacle {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.head, self.item).cmp(&(other.head, other.item))
    }
}

/// `NODE::OBSTACLES`
pub type Obstacles = BTreeSet<Obstacle>;

/// `PNS::COLLISION_SEARCH_OPTIONS`
pub struct CollisionSearchOptions<'a> {
    pub different_nets_only: bool,
    pub override_clearance: i32,
    pub limit_count: i32,
    pub kind_mask: i32,
    pub use_clearance_epsilon: bool,
    #[allow(clippy::type_complexity)]
    pub filter: Option<&'a dyn Fn(ItemId) -> bool>,
    pub layer: i32,
}

impl Default for CollisionSearchOptions<'_> {
    fn default() -> Self {
        CollisionSearchOptions {
            different_nets_only: true,
            override_clearance: -1,
            limit_count: -1,
            kind_mask: -1,
            use_clearance_epsilon: true,
            filter: None,
            layer: -1,
        }
    }
}

/// A collision operand: an item view plus its provenance handle.
#[derive(Clone, Copy)]
pub struct Operand<'a> {
    pub view: ItemView<'a>,
    pub handle: ItemHandle,
}

/// Query head for the public collision API.
pub enum QueryHead<'a> {
    Item(ItemId),
    Line(&'a Line),
    Via(&'a Via),
    Segment(&'a Segment),
    Solid(&'a Solid),
    Arc(&'a Arc),
}

struct CollisionContext<'a, 'b> {
    obstacles: &'a mut Obstacles,
    options: &'a CollisionSearchOptions<'b>,
}

// ---------------------------------------------------------------------------
// Node data / World
// ---------------------------------------------------------------------------

/// Handle to a node in the [`World`] tree (replaces `NODE*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId {
    idx: u32,
    gen: u32,
}

#[derive(Debug)]
struct NodeData {
    parent: Option<NodeId>,
    root: NodeId,
    children: Vec<NodeId>,
    depth: i32,
    max_clearance: i32,
    index: Index,
    joints: HashMap<JointTag, Vec<Joint>>,
    overrides: HashSet<ItemId>,
    edge_exclusions: Vec<PnsShape>,
    /// Root only (`m_garbageItems`).
    garbage: HashSet<ItemId>,
}

impl NodeData {
    fn new(self_id: NodeId) -> NodeData {
        NodeData {
            parent: None,
            root: self_id,
            children: Vec::new(),
            depth: 0,
            max_clearance: 800000, // fixme(C++): depends on how thick traces are.
            index: Index::new(),
            joints: HashMap::new(),
            overrides: HashSet::new(),
            edge_exclusions: Vec::new(),
            garbage: HashSet::new(),
        }
    }
}

struct NodeSlot {
    gen: u32,
    data: Option<NodeData>,
}

/// The router world: arena + node tree + rule resolver + settings.
pub struct World {
    arena: Arena,
    nodes: Vec<NodeSlot>,
    root: NodeId,
    resolver: Option<Rc<dyn RuleResolver>>,
    /// Replaces the `ROUTER::GetInstance()->Settings()` singleton accesses
    /// (corner mode in `NearestObstacle`).
    pub settings: RoutingSettings,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    pub fn new() -> World {
        let root = NodeId { idx: 0, gen: 0 };
        World {
            arena: Arena::new(),
            nodes: vec![NodeSlot { gen: 0, data: Some(NodeData::new(root)) }],
            root,
            resolver: None,
            settings: RoutingSettings::default(),
        }
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn arena(&self) -> &Arena {
        &self.arena
    }

    pub fn arena_mut(&mut self) -> &mut Arena {
        &mut self.arena
    }

    fn node(&self, id: NodeId) -> &NodeData {
        match self.nodes.get(id.idx as usize) {
            Some(slot) if slot.gen == id.gen => match &slot.data {
                Some(n) => n,
                None => panic!("dead NodeId {:?}", id),
            },
            _ => panic!("stale NodeId {:?}", id),
        }
    }

    fn node_mut(&mut self, id: NodeId) -> &mut NodeData {
        match self.nodes.get_mut(id.idx as usize) {
            Some(slot) if slot.gen == id.gen => match &mut slot.data {
                Some(n) => n,
                None => panic!("dead NodeId {:?}", id),
            },
            _ => panic!("stale NodeId {:?}", id),
        }
    }

    pub fn node_exists(&self, id: NodeId) -> bool {
        matches!(self.nodes.get(id.idx as usize), Some(slot) if slot.gen == id.gen && slot.data.is_some())
    }

    pub fn is_root(&self, id: NodeId) -> bool {
        self.node(id).parent.is_none()
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    pub fn depth(&self, id: NodeId) -> i32 {
        self.node(id).depth
    }

    /// The node that owns an arena item (`ITEM::Owner()` cast to `NODE*`), if
    /// the item is node-owned (not parent-owned like a pad/via hole).
    pub fn owner_node_of(&self, id: ItemId) -> Option<NodeId> {
        match self.arena.get(id)?.base().owner {
            Some(Owner::Node(n)) => Some(n),
            _ => None,
        }
    }

    /// `NODE::JointCount`
    pub fn joint_count(&self, id: NodeId) -> usize {
        self.node(id).joints.values().map(|v| v.len()).sum()
    }

    pub fn has_children(&self, id: NodeId) -> bool {
        !self.node(id).children.is_empty()
    }

    pub fn set_max_clearance(&mut self, id: NodeId, clearance: i32) {
        self.node_mut(id).max_clearance = clearance;
    }

    pub fn max_clearance(&self, id: NodeId) -> i32 {
        self.node(id).max_clearance
    }

    pub fn set_rule_resolver(&mut self, resolver: Rc<dyn RuleResolver>) {
        self.resolver = Some(resolver);
    }

    pub fn rule_resolver(&self) -> Option<&Rc<dyn RuleResolver>> {
        self.resolver.as_ref()
    }

    /// `NODE::Overrides`
    pub fn overrides(&self, node: NodeId, item: ItemId) -> bool {
        self.node(node).overrides.contains(&item)
    }

    pub fn override_set(&self, node: NodeId) -> &HashSet<ItemId> {
        &self.node(node).overrides
    }

    /// Items in the node's local index (deterministic id order).
    pub fn index_items(&self, node: NodeId) -> Vec<ItemId> {
        self.node(node).index.iter().collect()
    }

    /// `NODE::GetClearance`
    pub fn get_clearance(
        &self,
        a: &ItemView,
        b: Option<&ItemView>,
        use_clearance_epsilon: bool,
    ) -> i32 {
        let Some(resolver) = &self.resolver else {
            return 100000;
        };

        if a.is_virtual() || b.map(|b| b.is_virtual()).unwrap_or(false) {
            return 0;
        }

        resolver.clearance(a, b, use_clearance_epsilon)
    }

    // -----------------------------------------------------------------------
    // Branch / commit / restore
    // -----------------------------------------------------------------------

    fn alloc_node(&mut self, data: NodeData) -> NodeId {
        // reuse a dead slot if any
        for (i, slot) in self.nodes.iter_mut().enumerate() {
            if slot.data.is_none() {
                slot.gen = slot.gen.wrapping_add(1);
                let id = NodeId { idx: i as u32, gen: slot.gen };
                slot.data = Some(data);
                return id;
            }
        }
        let idx = self.nodes.len() as u32;
        self.nodes.push(NodeSlot { gen: 0, data: Some(data) });
        NodeId { idx, gen: 0 }
    }

    /// `NODE::Branch`
    pub fn branch(&mut self, parent: NodeId) -> NodeId {
        let parent_is_root = self.is_root(parent);
        let (depth, root, max_clearance) = {
            let p = self.node(parent);
            (p.depth, p.root, p.max_clearance)
        };

        let child_id = self.alloc_node(NodeData::new(NodeId { idx: 0, gen: 0 }));

        {
            // fill in child data
            let mut data = NodeData::new(child_id);
            data.depth = depth + 1;
            data.parent = Some(parent);
            data.root = if parent_is_root { parent } else { root };
            data.max_clearance = max_clearance;

            // Immediate offspring of the root branch needs not copy anything.
            // For the rest, clone the spatial index, joints, and overridden
            // item maps.
            if !parent_is_root {
                let p = self.node(parent);
                data.index = p.index.clone();
                data.joints = p
                    .joints
                    .iter()
                    .map(|(k, v)| (*k, v.iter().map(Joint::clone_joint).collect()))
                    .collect();
                data.overrides = p.overrides.clone();
            }

            *self.node_mut(child_id) = data;
        }

        self.node_mut(parent).children.push(child_id);
        child_id
    }

    /// `NODE::KillChildren` (release children only; the C++ doc restricts it
    /// to the root but the implementation works on any node).
    pub fn kill_children(&mut self, node: NodeId) {
        self.release_children(node);
    }

    /// `delete aNode` on a branch (the C++ NODE destructor): releases the
    /// node's children and the node itself. Must not be called on the root.
    pub fn destroy_branch(&mut self, node: NodeId) {
        debug_assert!(!self.is_root(node), "destroy_branch on the root node");
        self.release_children(node);
        self.destroy_node(node);
    }

    fn release_children(&mut self, node: NodeId) {
        let kids = self.node(node).children.clone();

        for kid in kids {
            self.release_children(kid);
            self.destroy_node(kid);
        }
    }

    /// `NODE::~NODE` for branches: free items owned by the node, unlink from
    /// the parent.
    fn destroy_node(&mut self, node: NodeId) {
        debug_assert!(self.node(node).children.is_empty(), "freeing a node that has kids");

        let items: Vec<ItemId> = self.node(node).index.iter().collect();

        for id in items {
            let Some(item) = self.arena.get(id) else { continue };
            if item.base().owner != Some(Owner::Node(node)) {
                continue;
            }

            if let ItemData::Hole(h) = item {
                if h.parent_pad_via.is_some() {
                    // freed together with its parent pad/via below
                    continue;
                }
            }

            self.free_item_with_hole(id);
        }

        // unlinkParent
        if let Some(parent) = self.node(node).parent {
            if self.node_exists(parent) {
                self.node_mut(parent).children.retain(|c| *c != node);
            }
        }

        let slot = &mut self.nodes[node.idx as usize];
        slot.data = None;
        slot.gen = slot.gen.wrapping_add(1);
    }

    /// Free an item and any arena hole it owns.
    ///
    /// NOTE(kicad parity): the C++ node destructor leaves node-owned holes of
    /// still-present vias unreferenced ("it's deleted anyway"); a Rust arena
    /// must free them explicitly.
    fn free_item_with_hole(&mut self, id: ItemId) {
        let hole_id = match self.arena.get(id) {
            Some(ItemData::Via(v)) => v.hole_ref().and_then(HoleRef::arena_id),
            Some(ItemData::Solid(s)) => s.hole.as_ref().and_then(HoleRef::arena_id),
            _ => None,
        };

        if let Some(hid) = hole_id {
            if let Some(ItemData::Hole(h)) = self.arena.get(hid) {
                if h.parent_pad_via == Some(id) {
                    self.arena.free(hid);
                }
            }
        }

        self.arena.free(id);
    }

    /// `NODE::releaseGarbage` (root only).
    fn release_garbage(&mut self, node: NodeId) {
        if !self.is_root(node) {
            return;
        }

        // DETERMINISM: the arena is a LIFO free-list, so the ORDER in which we
        // free these garbage ids fixes which slots (idx) the next allocations
        // reuse — and `ItemId` is the sort key of `BTreeSet<Obstacle>`, so a
        // different reuse order flips every nearest-obstacle / collision-first /
        // walkaround-hull tie-break, giving different committed geometry run to
        // run (35 mm one route, 144 mm the next). `garbage` is a `HashSet`, whose
        // drain order is `RandomState`-seeded (fresh per node/process), so we sort
        // the drained ids before freeing — the same fix `commit` already applies
        // to `overrides` (see above). This is the ONLY non-deterministic free path
        // (`destroy_node` frees via the sorted `BTreeSet` index), so sorting here
        // restores stable ItemIds and therefore a stable router.
        let mut garbage: Vec<ItemId> = {
            let n = self.node_mut(node);
            n.garbage.drain().collect()
        };
        garbage.sort();

        for id in garbage {
            let Some(item) = self.arena.get(id) else { continue };
            if item.base().owner != Some(Owner::Node(node)) {
                self.free_item_with_hole(id);
            }
        }
    }

    /// `NODE::Commit( aNode )`: apply the changes of `child` to `target`
    /// (normally the root).
    pub fn commit(&mut self, target: NodeId, child: NodeId) {
        if self.is_root(child) {
            return;
        }

        let mut overrides: Vec<ItemId> = self.node(child).overrides.iter().copied().collect();
        overrides.sort();

        for id in overrides {
            // The override set also contains the holes of removed items;
            // Remove() on them is a no-op dispatch in C++ (see remove_item).
            if self.arena.contains(id) {
                self.remove_item(target, id);
            }
        }

        let items: Vec<ItemId> = self.node(child).index.iter().collect();

        for id in items {
            // item->Hole()->SetOwner( item )
            let hole_id = match self.arena.item(id) {
                ItemData::Via(v) if v.has_hole() => v.hole_ref().and_then(HoleRef::arena_id),
                ItemData::Solid(s) => s.hole.as_ref().and_then(HoleRef::arena_id),
                _ => None,
            };
            if let Some(hid) = hole_id {
                self.arena.item_mut(hid).base_mut().owner = Some(Owner::Item(id));
            }

            {
                let base = self.arena.item_mut(id).base_mut();
                base.rank = -1;
                base.marker = 0; // Unmark()
            }

            self.add_existing(target, id);
        }

        self.release_children(target);
        let root = self.node(target).root;
        self.release_garbage(root);
    }

    /// `NODE::GetUpdatedItems`
    pub fn get_updated_items(&self, node: NodeId) -> (Vec<ItemId>, Vec<ItemId>) {
        if self.is_root(node) {
            return (Vec::new(), Vec::new());
        }

        let n = self.node(node);
        let mut removed: Vec<ItemId> = n.overrides.iter().copied().collect();
        removed.sort();
        let added: Vec<ItemId> = n.index.iter().collect();

        (removed, added)
    }

    // -----------------------------------------------------------------------
    // Joints
    // -----------------------------------------------------------------------

    /// `NODE::FindJoint( aPos, aLayer, aNet )`
    pub fn find_joint(
        &self,
        node: NodeId,
        pos: Vector2I,
        layer: i32,
        net: Option<NetHandle>,
    ) -> Option<&Joint> {
        let tag = JointTag { pos, net };

        let n = self.node(node);
        let list = match n.joints.get(&tag) {
            Some(list) => Some(list),
            None => {
                if !self.is_root(node) {
                    self.node(n.root).joints.get(&tag)
                } else {
                    None
                }
            }
        }?;

        list.iter().find(|j| {
            j.pos() == pos && j.net() == net && j.layers().overlaps_layer(layer)
        })
    }

    /// `NODE::FindJoint( aPos, aItem )`
    pub fn find_joint_for_item(&self, node: NodeId, pos: Vector2I, item: ItemId) -> Option<&Joint> {
        let layer = self.arena.item(item).base().layers.start();
        let net = self.arena.net_of(item);
        self.find_joint(node, pos, layer, net)
    }

    /// `NODE::FindJoint( aPos, const LINE* )` — resolves layer/net from the
    /// line (which is never an arena item).
    pub fn find_joint_for_line(&self, node: NodeId, pos: Vector2I, line: &Line) -> Option<&Joint> {
        let layer = line.base.layers.start();
        let net = line.base.net;
        self.find_joint(node, pos, layer, net)
    }

    /// `NODE::LockJoint`
    pub fn lock_joint(&mut self, node: NodeId, pos: Vector2I, item: ItemId, lock: bool) {
        let layers = self.arena.item(item).base().layers;
        let net = self.arena.net_of(item);
        let (tag, idx) = self.touch_joint(node, pos, layers, net);
        if let Some(list) = self.node_mut(node).joints.get_mut(&tag) {
            list[idx].lock(lock);
        }
    }

    /// `NODE::LockJoint` for a transient LINE (the C++ overload resolves
    /// layers/net through the `ITEM*`; a LINE is never an arena item here).
    pub fn lock_joint_line(&mut self, node: NodeId, pos: Vector2I, line: &Line, lock: bool) {
        let (tag, idx) = self.touch_joint(node, pos, line.base.layers, line.base.net);
        if let Some(list) = self.node_mut(node).joints.get_mut(&tag) {
            list[idx].lock(lock);
        }
    }

    /// `NODE::touchJoint`: find/create the joint, merging overlapping joints.
    /// Returns the (tag, index) of the resulting joint in the node's map.
    fn touch_joint(
        &mut self,
        node: NodeId,
        pos: Vector2I,
        layers: LayerRange,
        net: Option<NetHandle>,
    ) -> (JointTag, usize) {
        let tag = JointTag { pos, net };
        let is_root = self.is_root(node);
        let root = self.node(node).root;

        // not found and we are not root? find in the root and copy results
        // here.
        if !self.node(node).joints.contains_key(&tag) && !is_root {
            let copies: Vec<Joint> = self
                .node(root)
                .joints
                .get(&tag)
                .map(|v| v.iter().map(Joint::clone_joint).collect())
                .unwrap_or_default();

            if !copies.is_empty() {
                self.node_mut(node).joints.insert(tag, copies);
            }
        }

        // now insert and combine overlapping joints
        let mut jt = Joint::new(pos, layers, net);

        let n = self.node_mut(node);
        if let Some(list) = n.joints.get_mut(&tag) {
            loop {
                let mut merged = false;

                for i in 0..list.len() {
                    if layers.overlaps(&list[i].layers()) {
                        let other = list.remove(i);
                        jt.merge(&other);
                        merged = true;
                        break;
                    }
                }

                if !merged {
                    break;
                }
            }
        }

        let list = n.joints.entry(tag).or_default();
        list.push(jt);
        (tag, list.len() - 1)
    }

    /// `NODE::linkJoint`
    fn link_joint(
        &mut self,
        node: NodeId,
        pos: Vector2I,
        layers: LayerRange,
        net: Option<NetHandle>,
        item: ItemId,
    ) {
        let (tag, idx) = self.touch_joint(node, pos, layers, net);
        if let Some(list) = self.node_mut(node).joints.get_mut(&tag) {
            list[idx].link(item);
        }
    }

    /// `NODE::unlinkJoint`
    fn unlink_joint(
        &mut self,
        node: NodeId,
        pos: Vector2I,
        layers: LayerRange,
        net: Option<NetHandle>,
        item: ItemId,
    ) {
        // fixme(C++): remove dangling joints
        let (tag, idx) = self.touch_joint(node, pos, layers, net);
        if let Some(list) = self.node_mut(node).joints.get_mut(&tag) {
            list[idx].unlink(item);
        }
    }

    /// `NODE::rebuildJoint`
    fn rebuild_joint(&mut self, node: NodeId, joint_pos: Vector2I, item: ItemId) {
        // We have to split a single joint (associated with a via or a pad,
        // binding together multiple layers) into multiple independent joints:
        // delete the via/solid and all its links and re-insert them.
        let net = self.arena.net_of(item);
        let item_layers = self.arena.item(item).base().layers;
        let tag = JointTag { pos: joint_pos, net };

        let links: Vec<ItemId> = match self
            .find_joint(node, joint_pos, item_layers.start(), net)
        {
            Some(jt) => jt.link_list(),
            None => return,
        };

        // find and remove all joints containing the item to be removed
        loop {
            let mut split = false;
            let n = self.node_mut(node);

            if let Some(list) = n.joints.get_mut(&tag) {
                for i in 0..list.len() {
                    if item_layers.overlaps(&list[i].layers()) {
                        list.remove(i);
                        split = true;
                        break;
                    }
                }
                if list.is_empty() {
                    n.joints.remove(&tag);
                }
            }

            if !split {
                break;
            }
        }

        let mut completely_erased = false;

        if !self.is_root(node) && !self.node(node).joints.contains_key(&tag) {
            let jt_dummy = Joint::new(tag.pos, LayerRange::single(-1), tag.net);
            self.node_mut(node).joints.insert(tag, vec![jt_dummy]);
            completely_erased = true;
        }

        // and re-link them, using the former via's link list
        for link in links {
            if link != item {
                let layers = self.arena.item(link).base().layers;
                self.link_joint(node, tag.pos, layers, net, link);
            } else if !completely_erased {
                let layers = self.arena.item(link).base().layers;
                self.unlink_joint(node, tag.pos, layers, net, link);
            }
        }
    }

    /// `NODE::QueryJoints` — returns clones (the C++ returns pointers into
    /// the maps).
    pub fn query_joints(
        &self,
        node: NodeId,
        bbox: &Box2I,
        layer_mask: LayerRange,
        kind_mask: i32,
    ) -> Vec<Joint> {
        let mut out = Vec::new();

        let n = self.node(node);

        for list in n.joints.values() {
            for j in list {
                if !j.layers().overlaps(&layer_mask) {
                    continue;
                }

                if bbox.contains(j.pos()) && j.link_count(kind_mask, &self.arena) != 0 {
                    out.push(j.clone_joint());
                }
            }
        }

        if self.is_root(node) {
            return out;
        }

        // NOTE(kicad parity): the C++ checks `Overrides( &j.second )` against
        // root joints, which can never be true (the override set only holds
        // removed *items*), so no override filtering happens here either.
        for list in self.node(n.root).joints.values() {
            for j in list {
                if j.layers().overlaps(&layer_mask)
                    && bbox.contains(j.pos())
                    && j.link_count(kind_mask, &self.arena) != 0
                {
                    out.push(j.clone_joint());
                }
            }
        }

        out
    }

    // -----------------------------------------------------------------------
    // Adding items
    // -----------------------------------------------------------------------

    /// Promote an inline hole to the arena (when its parent is added).
    fn promote_hole(&mut self, parent_id: ItemId) -> Option<ItemId> {
        // take an inline hole out of the parent, if any
        let inline_hole = match self.arena.item_mut(parent_id) {
            ItemData::Via(v) => match v.hole.take() {
                Some(HoleRef::Inline(h)) => Some(*h),
                other => {
                    v.hole = other;
                    None
                }
            },
            ItemData::Solid(s) => match s.hole.take() {
                Some(HoleRef::Inline(h)) => Some(*h),
                other => {
                    s.hole = other;
                    None
                }
            },
            _ => None,
        };

        let mut hole = inline_hole?;
        hole.parent_pad_via = Some(parent_id);
        hole.base.owner = Some(Owner::Item(parent_id));
        let hole_id = self.arena.alloc(ItemData::Hole(hole));

        match self.arena.item_mut(parent_id) {
            ItemData::Via(v) => v.hole = Some(HoleRef::Arena(hole_id)),
            ItemData::Solid(s) => s.hole = Some(HoleRef::Arena(hole_id)),
            _ => {}
        }

        Some(hole_id)
    }

    /// Arena id of the hole owned by a via/solid (`ITEM::Hole()`), if the
    /// hole has been promoted to the arena (i.e. the parent was added to a
    /// node).
    pub fn hole_of_item(&self, id: ItemId) -> Option<ItemId> {
        self.arena_hole_of(id)
    }

    fn arena_hole_of(&self, id: ItemId) -> Option<ItemId> {
        match self.arena.get(id)? {
            ItemData::Via(v) => v.hole_ref().and_then(HoleRef::arena_id),
            ItemData::Solid(s) => s.hole.as_ref().and_then(HoleRef::arena_id),
            _ => None,
        }
    }

    /// Whether `ITEM::HasHole()` is true for an arena item (VVIA: false).
    fn item_has_hole(&self, id: ItemId) -> bool {
        match self.arena.item(id) {
            ItemData::Via(v) => v.has_hole(),
            ItemData::Solid(s) => s.hole.is_some(),
            _ => false,
        }
    }

    /// `NODE::addHole`
    fn add_hole_internal(&mut self, node: NodeId, hole_id: ItemId) {
        // (C++ keeps holes out of the connection graph.)
        self.arena.item_mut(hole_id).base_mut().owner = Some(Owner::Node(node));
        let net = self.arena.net_of(hole_id);
        let item = self.arena.item(hole_id);
        let n = match self.nodes.get_mut(node.idx as usize) {
            Some(slot) if slot.gen == node.gen => slot.data.as_mut(),
            _ => None,
        };
        if let Some(n) = n {
            n.index.add(hole_id, item, net);
        }
    }

    /// `NODE::addSolid`
    fn add_solid_internal(&mut self, node: NodeId, id: ItemId) {
        if let Some(hole_id) = self.promote_hole(id).or_else(|| self.arena_hole_of(id)) {
            if self.item_has_hole(id) {
                self.add_hole_internal(node, hole_id);
            }
        }

        let (routable, pos, layers, net) = match self.arena.item(id) {
            ItemData::Solid(s) => (s.base.routable, s.pos, s.base.layers, s.base.net),
            _ => return,
        };

        if routable {
            self.link_joint(node, pos, layers, net, id);
        }

        self.arena.item_mut(id).base_mut().owner = Some(Owner::Node(node));
        let net = self.arena.net_of(id);
        let item = self.arena.item(id);
        // Split borrows: index add needs &mut node + &item.
        let n = match self.nodes.get_mut(node.idx as usize) {
            Some(slot) if slot.gen == node.gen => slot.data.as_mut(),
            _ => None,
        };
        if let Some(n) = n {
            n.index.add(id, item, net);
        }
    }

    /// `NODE::addVia`
    fn add_via_internal(&mut self, node: NodeId, id: ItemId) {
        let has_hole = self.item_has_hole(id);
        if has_hole {
            if let Some(hole_id) = self.promote_hole(id).or_else(|| self.arena_hole_of(id)) {
                self.add_hole_internal(node, hole_id);
            }
        }

        let (pos, layers, net) = match self.arena.item(id) {
            ItemData::Via(v) => (v.pos(), v.base.layers, v.base.net),
            _ => return,
        };

        self.link_joint(node, pos, layers, net, id);
        self.arena.item_mut(id).base_mut().owner = Some(Owner::Node(node));

        let net = self.arena.net_of(id);
        let item = self.arena.item(id);
        let n = match self.nodes.get_mut(node.idx as usize) {
            Some(slot) if slot.gen == node.gen => slot.data.as_mut(),
            _ => None,
        };
        if let Some(n) = n {
            n.index.add(id, item, net);
        }
    }

    /// `NODE::addSegment`
    fn add_segment_internal(&mut self, node: NodeId, id: ItemId) {
        self.arena.item_mut(id).base_mut().owner = Some(Owner::Node(node));

        let (seg, layers, net) = match self.arena.item(id) {
            ItemData::Segment(s) => (s.seg(), s.base.layers, s.base.net),
            _ => return,
        };

        self.link_joint(node, seg.a, layers, net, id);
        self.link_joint(node, seg.b, layers, net, id);

        let net = self.arena.net_of(id);
        let item = self.arena.item(id);
        let n = match self.nodes.get_mut(node.idx as usize) {
            Some(slot) if slot.gen == node.gen => slot.data.as_mut(),
            _ => None,
        };
        if let Some(n) = n {
            n.index.add(id, item, net);
        }
    }

    /// `NODE::addArc`
    fn add_arc_internal(&mut self, node: NodeId, id: ItemId) {
        self.arena.item_mut(id).base_mut().owner = Some(Owner::Node(node));

        let (a0, a1, layers, net) = match self.arena.item(id) {
            ItemData::Arc(a) => (a.anchor(0), a.anchor(1), a.base.layers, a.base.net),
            _ => return,
        };

        self.link_joint(node, a0, layers, net, id);
        self.link_joint(node, a1, layers, net, id);

        let net = self.arena.net_of(id);
        let item = self.arena.item(id);
        let n = match self.nodes.get_mut(node.idx as usize) {
            Some(slot) if slot.gen == node.gen => slot.data.as_mut(),
            _ => None,
        };
        if let Some(n) = n {
            n.index.add(id, item, net);
        }
    }

    /// `NODE::add( ITEM*, ... )` dispatch for an item already in the arena.
    fn add_existing(&mut self, node: NodeId, id: ItemId) {
        match self.arena.item(id).kind() {
            Kind::Arc => self.add_arc_internal(node, id),
            Kind::Segment => self.add_segment_internal(node, id),
            Kind::Via => self.add_via_internal(node, id),
            Kind::Solid => self.add_solid_internal(node, id),
            // added by parent VIA_T or SOLID_T (pad)
            Kind::Hole => {}
            _ => debug_assert!(false),
        }
    }

    /// `NODE::AddRaw` — adds without redundancy checks.
    pub fn add_raw(&mut self, node: NodeId, item: ItemData) -> ItemId {
        let id = self.arena.alloc(item);
        self.add_existing(node, id);
        id
    }

    /// `NODE::Add( unique_ptr<SOLID> )`
    pub fn add_solid(&mut self, node: NodeId, solid: Solid) -> ItemId {
        let id = self.arena.alloc(ItemData::Solid(solid));
        self.add_solid_internal(node, id);
        id
    }

    /// `NODE::Add( unique_ptr<VIA> )`
    pub fn add_via(&mut self, node: NodeId, via: Via) -> ItemId {
        let id = self.arena.alloc(ItemData::Via(via));
        self.add_via_internal(node, id);
        id
    }

    /// `NODE::Add( unique_ptr<SEGMENT>, aAllowRedundant )`
    pub fn add_segment(
        &mut self,
        node: NodeId,
        segment: Segment,
        allow_redundant: bool,
    ) -> Option<ItemId> {
        if segment.seg().a == segment.seg().b {
            // attempting to add a segment with same end coordinates, ignoring.
            return None;
        }

        if !allow_redundant
            && self
                .find_redundant_segment(node, segment.seg().a, segment.seg().b, segment.base.layers, segment.base.net)
                .is_some()
        {
            return None;
        }

        let id = self.arena.alloc(ItemData::Segment(segment));
        self.add_segment_internal(node, id);
        Some(id)
    }

    /// `NODE::Add( unique_ptr<ARC>, aAllowRedundant )`
    pub fn add_arc(&mut self, node: NodeId, arc: Arc, allow_redundant: bool) -> Option<ItemId> {
        if !allow_redundant
            && self
                .find_redundant_arc(node, arc.anchor(0), arc.anchor(1), arc.base.layers, arc.base.net)
                .is_some()
        {
            return None;
        }

        let id = self.arena.alloc(ItemData::Arc(arc));
        self.add_arc_internal(node, id);
        Some(id)
    }

    /// `NODE::Add( LINE&, aAllowRedundant )`
    pub fn add_line(&mut self, node: NodeId, line: &mut Line, allow_redundant: bool) {
        debug_assert!(!line.is_linked());

        // arcs first (C++ iterates l.ArcCount())
        for i in 0..line.cline().arc_count() {
            let s = line.cline().arc(i).clone();

            let rarc = if !allow_redundant {
                self.find_redundant_arc(node, s.get_p0(), s.get_p1(), line.base.layers, line.base.net)
            } else {
                None
            };

            if let Some(rarc) = rarc {
                line.link(rarc);
            } else {
                let newarc = Arc::from_line(line, &s);
                if let Some(id) = self.add_arc(node, newarc, true) {
                    line.link(id);
                }
            }
        }

        for i in 0..line.cline().segment_count() {
            if line.cline().is_arc_segment(i) {
                continue;
            }

            let s = line.cline().csegment(i);

            if s.a != s.b {
                let rseg = if !allow_redundant {
                    self.find_redundant_segment(node, s.a, s.b, line.base.layers, line.base.net)
                } else {
                    None
                };

                if let Some(rseg) = rseg {
                    // another line could be referencing this segment too :(
                    if !line.contains_link(rseg) {
                        line.link(rseg);
                    }
                } else {
                    let newseg = Segment::from_line(line, s);
                    let id = self.arena.alloc(ItemData::Segment(newseg));
                    line.link(id);
                    self.add_segment_internal(node, id);
                }
            }
        }
    }

    /// `NODE::AddEdgeExclusion`
    pub fn add_edge_exclusion(&mut self, node: NodeId, shape: PnsShape) {
        self.node_mut(node).edge_exclusions.push(shape);
    }

    /// `NODE::QueryEdgeExclusions`
    pub fn query_edge_exclusions(&self, node: NodeId, pos: Vector2I) -> bool {
        let probe = ShapeCircle::new(pos, 0);

        for exclusion in &self.node(node).edge_exclusions {
            if collide_shapes(
                &exclusion.as_shape_ref(),
                &ShapeRef::Circle(&probe),
                0,
                None,
                None,
                None,
            ) {
                return true;
            }
        }

        false
    }

    // -----------------------------------------------------------------------
    // Removing items
    // -----------------------------------------------------------------------

    /// `NODE::doRemove`
    fn do_remove(&mut self, node: NodeId, id: ItemId) {
        let root = self.node(node).root;
        let is_root = self.is_root(node);

        let mut hole_removed = false; // fixme(C++): better logic

        let owner = self.arena.item(id).base().owner;
        let has_hole = self.item_has_hole(id);
        let hole_id = self.arena_hole_of(id);

        // case 1: removing an item that is stored in the root node from any
        // branch: mark it as overridden, but do not remove
        if owner == Some(Owner::Node(root)) && !is_root {
            self.node_mut(node).overrides.insert(id);

            if let (true, Some(hid)) = (has_hole, hole_id) {
                self.node_mut(node).overrides.insert(hid);
            }
        }
        // case 2: the item belongs to this branch or a parent, non-root
        // branch, or the root itself and we are the root: remove from the
        // index
        else if owner != Some(Owner::Node(root)) || is_root {
            self.index_remove(node, id);

            if let (true, Some(hid)) = (has_hole, hole_id) {
                self.index_remove(node, hid);
                hole_removed = true;
            }
        }

        // the item belongs to this particular branch: un-reference it
        if owner == Some(Owner::Node(node)) {
            self.arena.item_mut(id).base_mut().owner = None;
            self.node_mut(root).garbage.insert(id);

            // hole is not directly owned by NODE but by the parent SOLID/VIA.
            if let Some(hid) = hole_id {
                if !hole_removed {
                    self.index_remove(node, hid);
                }
                self.arena.item_mut(hid).base_mut().owner = Some(Owner::Item(id));
            }
        }
    }

    fn index_remove(&mut self, node: NodeId, id: ItemId) {
        let net = self.arena.net_of(id);
        let item = self.arena.item(id);
        let n = match self.nodes.get_mut(node.idx as usize) {
            Some(slot) if slot.gen == node.gen => slot.data.as_mut(),
            _ => None,
        };
        if let Some(n) = n {
            n.index.remove(id, item, net);
        }
    }

    /// `NODE::removeSegmentIndex`
    fn remove_segment_index(&mut self, node: NodeId, id: ItemId) {
        let (seg, layers, net) = match self.arena.item(id) {
            ItemData::Segment(s) => (s.seg(), s.base.layers, s.base.net),
            _ => return,
        };
        self.unlink_joint(node, seg.a, layers, net, id);
        self.unlink_joint(node, seg.b, layers, net, id);
    }

    /// `NODE::removeArcIndex`
    fn remove_arc_index(&mut self, node: NodeId, id: ItemId) {
        let (a0, a1, layers, net) = match self.arena.item(id) {
            ItemData::Arc(a) => (a.anchor(0), a.anchor(1), a.base.layers, a.base.net),
            _ => return,
        };
        self.unlink_joint(node, a0, layers, net, id);
        self.unlink_joint(node, a1, layers, net, id);
    }

    /// `NODE::removeViaIndex`
    fn remove_via_index(&mut self, node: NodeId, id: ItemId) {
        let pos = match self.arena.item(id) {
            ItemData::Via(v) => v.pos(),
            _ => return,
        };
        debug_assert!(
            self.find_joint(node, pos, self.arena.item(id).base().layers.start(), self.arena.net_of(id))
                .is_some()
        );
        self.rebuild_joint(node, pos, id);
    }

    /// `NODE::removeSolidIndex`
    fn remove_solid_index(&mut self, node: NodeId, id: ItemId) {
        let (routable, pos) = match self.arena.item(id) {
            ItemData::Solid(s) => (s.base.routable, s.pos),
            _ => return,
        };

        if !routable {
            return;
        }

        self.rebuild_joint(node, pos, id);
    }

    /// `NODE::Remove( ITEM* )` — kind dispatch.
    pub fn remove_item(&mut self, node: NodeId, id: ItemId) {
        match self.arena.item(id).kind() {
            Kind::Arc => {
                self.remove_arc_index(node, id);
                self.do_remove(node, id);
            }
            Kind::Solid | Kind::Via => {
                // C++ first calls Remove( hole ) — a no-op dispatch — then
                // re-owns the hole by the pad/via.
                if self.item_has_hole(id) {
                    if let Some(hid) = self.arena_hole_of(id) {
                        self.arena.item_mut(hid).base_mut().owner = Some(Owner::Item(id));
                    }
                }

                if self.arena.item(id).kind() == Kind::Solid {
                    self.remove_solid_index(node, id);
                } else {
                    self.remove_via_index(node, id);
                }
                self.do_remove(node, id);
            }
            Kind::Segment => {
                self.remove_segment_index(node, id);
                self.do_remove(node, id);
            }
            // LINE_T handled by remove_line; HOLE_T and others: no-op
            _ => {}
        }
    }

    /// `NODE::Remove( LINE& )`
    pub fn remove_line(&mut self, node: NodeId, line: &mut Line) {
        // LINEs are never truly a member of the tree
        let links: Vec<ItemId> = line.links().to_vec();

        for li in links {
            match self.arena.item(li).kind() {
                Kind::Segment => {
                    self.remove_segment_index(node, li);
                    self.do_remove(node, li);
                }
                Kind::Arc => {
                    self.remove_arc_index(node, li);
                    self.do_remove(node, li);
                }
                Kind::Via => {
                    self.remove_via_index(node, li);
                    self.do_remove(node, li);
                }
                _ => {}
            }
        }

        line.base.owner = None;
        line.clear_links();
    }

    /// `NODE::Replace( ITEM*, unique_ptr<ITEM> )`
    pub fn replace_item(&mut self, node: NodeId, old_item: ItemId, new_item: ItemData) -> ItemId {
        self.remove_item(node, old_item);
        self.add_raw(node, new_item)
    }

    /// `NODE::Replace( LINE&, LINE& )`
    pub fn replace_line(
        &mut self,
        node: NodeId,
        old_line: &mut Line,
        new_line: &mut Line,
        allow_redundant_segments: bool,
    ) {
        self.remove_line(node, old_line);
        self.add_line(node, new_line, allow_redundant_segments);
    }

    /// `NODE::RemoveByMarker`
    pub fn remove_by_marker(&mut self, node: NodeId, marker: i32) {
        let garbage: Vec<ItemId> = self
            .node(node)
            .index
            .iter()
            .filter(|id| self.arena.item(*id).base().marker & marker != 0)
            .collect();

        for id in garbage {
            // skip items already removed as holes of removed parents
            if self.arena.contains(id) {
                self.remove_item(node, id);
            }
        }
    }

    /// `NODE::ClearRanks`
    pub fn clear_ranks(&mut self, node: NodeId, marker_mask: i32) {
        let items: Vec<ItemId> = self.node(node).index.iter().collect();

        for id in items {
            let base = self.arena.item_mut(id).base_mut();
            base.rank = -1;
            base.marker &= !marker_mask;
        }
    }

    pub const DEFAULT_MARKER_MASK: i32 = MK_HEAD | MK_VIOLATION;

    // -----------------------------------------------------------------------
    // Redundancy checks
    // -----------------------------------------------------------------------

    /// `NODE::findRedundantSegment`
    pub fn find_redundant_segment(
        &self,
        node: NodeId,
        a: Vector2I,
        b: Vector2I,
        lr: LayerRange,
        net: Option<NetHandle>,
    ) -> Option<ItemId> {
        let jt_start = self.find_joint(node, a, lr.start(), net)?;

        for id in jt_start.link_list() {
            if let ItemData::Segment(seg2) = self.arena.item(id) {
                let a2 = seg2.seg().a;
                let b2 = seg2.seg().b;

                if seg2.base.layers.start() == lr.start()
                    && ((a == a2 && b == b2) || (a == b2 && b == a2))
                {
                    return Some(id);
                }
            }
        }

        None
    }

    /// `NODE::findRedundantArc`
    pub fn find_redundant_arc(
        &self,
        node: NodeId,
        a: Vector2I,
        b: Vector2I,
        lr: LayerRange,
        net: Option<NetHandle>,
    ) -> Option<ItemId> {
        let jt_start = self.find_joint(node, a, lr.start(), net)?;

        for id in jt_start.link_list() {
            if let ItemData::Arc(arc2) = self.arena.item(id) {
                let a2 = arc2.anchor(0);
                let b2 = arc2.anchor(1);

                if arc2.base.layers.start() == lr.start()
                    && ((a == a2 && b == b2) || (a == b2 && b == a2))
                {
                    return Some(id);
                }
            }
        }

        None
    }

    // -----------------------------------------------------------------------
    // Net / parent lookups
    // -----------------------------------------------------------------------

    /// `NODE::AllItemsInNet`
    pub fn all_items_in_net(
        &self,
        node: NodeId,
        net: NetHandle,
        kind_mask: i32,
    ) -> BTreeSet<ItemId> {
        let mut items = BTreeSet::new();

        if let Some(list) = self.node(node).index.get_items_for_net(net) {
            for id in list {
                let item = self.arena.item(*id);
                if item.kind().mask() & kind_mask != 0 && item.base().routable {
                    items.insert(*id);
                }
            }
        }

        if !self.is_root(node) {
            let root = self.node(node).root;
            if let Some(list) = self.node(root).index.get_items_for_net(net) {
                for id in list {
                    let item = self.arena.item(*id);
                    if !self.overrides(node, *id)
                        && item.kind().mask() & kind_mask != 0
                        && item.base().routable
                    {
                        items.insert(*id);
                    }
                }
            }
        }

        items
    }

    /// `NODE::FindItemByParent`.
    ///
    /// NOTE(kicad parity): the C++ walks the net map of the parent's net; we
    /// scan the index (parents are unique so the result is identical).
    pub fn find_item_by_parent(&self, node: NodeId, parent: BoardItemRef) -> Option<ItemId> {
        self.node(node)
            .index
            .iter()
            .find(|id| self.arena.item(*id).base().parent == Some(parent))
    }

    /// `NODE::FindItemsByParent`
    pub fn find_items_by_parent(&self, node: NodeId, parent: BoardItemRef) -> Vec<ItemId> {
        self.node(node)
            .index
            .iter()
            .filter(|id| self.arena.item(*id).base().parent == Some(parent))
            .collect()
    }

    /// `NODE::FindViaByHandle`
    pub fn find_via_by_handle(&self, node: NodeId, handle: &ViaHandle) -> Option<ItemId> {
        let jt = self.find_joint(node, handle.pos, handle.layers.start(), handle.net)?;

        for id in jt.link_list() {
            if let ItemData::Via(v) = self.arena.item(id) {
                if v.base.net == handle.net && v.base.layers.overlaps(&handle.layers) {
                    return Some(id);
                }
            }
        }

        None
    }

    // -----------------------------------------------------------------------
    // Line assembly
    // -----------------------------------------------------------------------

    /// `NODE::followLine`
    #[allow(clippy::too_many_arguments)]
    fn follow_line(
        &self,
        node: NodeId,
        start: ItemId,
        scan_direction: bool,
        pos: &mut i32,
        limit: i32,
        corners: &mut [Vector2I],
        segments: &mut [Option<ItemId>],
        arc_reversed: &mut [bool],
        guard_hit: &mut bool,
        stop_at_locked_joints: bool,
        follow_locked_segments: bool,
    ) {
        let mut current = start;
        let mut prev_reversed = false;

        let anchor = |id: ItemId, n: bool| -> Vector2I {
            self.arena.view(id).anchor(n as i32)
        };

        let guard = anchor(current, scan_direction);

        let mut count = 0;
        loop {
            let p = anchor(current, scan_direction ^ prev_reversed);
            let jt = match self.find_joint_for_item(node, p, current) {
                Some(j) => j,
                None => break,
            };

            corners[*pos as usize] = jt.pos();
            segments[*pos as usize] = Some(current);
            arc_reversed[*pos as usize] = false;

            if self.arena.item(current).kind() == Kind::Arc
                && ((scan_direction && jt.pos() == anchor(current, false))
                    || (!scan_direction && jt.pos() == anchor(current, true)))
            {
                arc_reversed[*pos as usize] = true;
            }

            *pos += if scan_direction { 1 } else { -1 };

            if count != 0 && guard == p {
                if *pos >= 0 && *pos < limit {
                    segments[*pos as usize] = None;
                }
                *guard_hit = true;
                break;
            }

            let locked = if stop_at_locked_joints { jt.is_locked() } else { false };

            if locked || *pos < 0 || *pos == limit {
                break;
            }

            let next = jt.next_segment(current, follow_locked_segments, &self.arena);

            let Some(next) = next else { break };

            prev_reversed = jt.pos() == anchor(next, scan_direction);
            current = next;
            count += 1;
        }
    }

    /// `NODE::AssembleLine`. Returns the line; `origin_segment_index`
    /// receives the index of `start` within the line when provided.
    pub fn assemble_line(
        &self,
        node: NodeId,
        start: ItemId,
        mut origin_segment_index: Option<&mut i32>,
        stop_at_locked_joints: bool,
        follow_locked_segments: bool,
        allow_segment_size_mismatch: bool,
    ) -> Line {
        const MAX_VERTS: usize = 1024 * 16;

        let mut corners = vec![Vector2I::new(0, 0); MAX_VERTS + 1];
        let mut segs: Vec<Option<ItemId>> = vec![None; MAX_VERTS + 1];
        let mut arc_reversed = vec![false; MAX_VERTS + 1];

        let mut pl = Line::new();
        let mut guard_hit = false;

        let mut i_start = (MAX_VERTS / 2) as i32;
        let mut i_end = i_start + 1;

        let start_view = self.arena.view(start);
        let start_width = start_view.width();
        pl.set_width(start_width);
        pl.base.layers = start_view.layers();
        pl.base.net = start_view.base().net;
        pl.base.parent = None;
        pl.base.source_item = start_view.base().source_item;
        pl.base.owner = Some(Owner::Node(node));

        self.follow_line(
            node,
            start,
            false,
            &mut i_start,
            MAX_VERTS as i32,
            &mut corners,
            &mut segs,
            &mut arc_reversed,
            &mut guard_hit,
            stop_at_locked_joints,
            follow_locked_segments,
        );

        if !guard_hit {
            self.follow_line(
                node,
                start,
                true,
                &mut i_end,
                MAX_VERTS as i32,
                &mut corners,
                &mut segs,
                &mut arc_reversed,
                &mut guard_hit,
                stop_at_locked_joints,
                follow_locked_segments,
            );
        }

        let mut prev_seg: Option<ItemId> = None;
        let mut origin_set = false;

        for i in (i_start + 1)..i_end {
            let p = corners[i as usize];
            let li = segs[i as usize];

            if !allow_segment_size_mismatch {
                if let Some(li) = li {
                    if self.arena.view(li).width() != start_width {
                        continue;
                    }
                }
            }

            let li_is_arc = li.map(|li| self.arena.item(li).kind() == Kind::Arc).unwrap_or(false);

            if !li_is_arc {
                pl.line_mut().append(p);
            }

            if let Some(li) = li {
                if prev_seg != Some(li) {
                    if let ItemData::Arc(arc) = self.arena.item(li) {
                        let sa = arc.carc();

                        if arc_reversed[i as usize] {
                            pl.line_mut().append_arc(&sa.reversed());
                        } else {
                            pl.line_mut().append_arc(sa);
                        }
                    }

                    pl.link(li);

                    // latter condition to avoid loops
                    if li == start && origin_segment_index.is_some() && !origin_set {
                        if let Some(idx) = origin_segment_index.as_deref_mut() {
                            *idx = pl.cline().point_count() - 1;
                        }
                        origin_set = true;
                    }
                }
            }

            prev_seg = li;
        }

        // Remove duplicate verts, but do NOT remove colinear segments here!
        pl.line_mut().remove_duplicate_points();

        // TODO(C++): maintain actual segment index under simplification
        if let Some(idx) = origin_segment_index {
            if *idx >= pl.segment_count() {
                *idx = pl.segment_count() - 1;
            }
        }

        debug_assert!(pl.segment_count() != 0, "assembled line should never be empty");

        pl
    }

    /// `NODE::FindLineEnds` — returns clones of the end joints.
    pub fn find_line_ends(&self, node: NodeId, line: &Line) -> (Option<Joint>, Option<Joint>) {
        let net = line.base.net;
        let layer = line.base.layers.start();
        let a = self.find_joint(node, line.cpoint(0), layer, net).map(Joint::clone_joint);
        let b = self.find_joint(node, line.clast_point(), layer, net).map(Joint::clone_joint);
        (a, b)
    }

    /// `NODE::FindLinesBetweenJoints`
    pub fn find_lines_between_joints(&self, node: NodeId, a: &Joint, b: &Joint) -> Vec<Line> {
        let mut lines = Vec::new();

        for id in a.link_list() {
            let kind = self.arena.item(id).kind();

            if kind == Kind::Segment || kind == Kind::Arc {
                let mut line = self.assemble_line(node, id, None, false, false, true);

                if !line.base.layers.overlaps(&b.layers()) {
                    continue;
                }

                let id_start = line.cline().find(a.pos(), 0);
                let id_end = line.cline().find(b.pos(), 0);

                let (id_start, id_end) =
                    if id_end < id_start { (id_end, id_start) } else { (id_start, id_end) };

                if id_start >= 0 && id_end >= 0 {
                    line.clip_vertex_range(id_start, id_end);
                    lines.push(line);
                }
            }
        }

        lines
    }

    // -----------------------------------------------------------------------
    // FixupVirtualVias
    // -----------------------------------------------------------------------

    /// `NODE::FixupVirtualVias`.
    ///
    /// NOTE(kicad parity): the solder-mask comparison consults the parent
    /// `PCB_TRACK`; without board items the mask is treated as identical for
    /// all segments (only the width-change test applies).
    pub fn fixup_virtual_vias(&mut self, node: NodeId) {
        struct VviaSpec {
            pos: Vector2I,
            layer: i32,
            diameter: i32,
            net: Option<NetHandle>,
        }

        let mut vvias: Vec<VviaSpec> = Vec::new();

        let mut joints: Vec<Joint> = {
            let n = self.node(node);
            n.joints.values().flat_map(|v| v.iter().map(Joint::clone_joint)).collect()
        };
        // DETERMINISM: `joints` is a `HashMap`, so `.values()` yields a
        // RandomState-seeded order; the vvias emitted below get fresh ItemIds via
        // `add_via`, so a hash-ordered emit would perturb the whole board's
        // `BTreeSet<Obstacle>` ordering (same class of bug as `release_garbage`).
        // Canonicalise by joint position + layer before emitting. (Same-position,
        // same-layer joints are degenerate; position+layer is a stable total key.)
        joints.sort_by_key(|j| (j.pos().x, j.pos().y, j.layers().start()));

        for joint in &joints {
            if joint.layers().is_multilayer() {
                continue;
            }

            let n_seg = 0; // NOTE(kicad parity): never incremented in C++ either
            let mut n_solid = 0;
            let mut n_vias = 0;
            let mut prev_w = -1;
            let mut max_w = -1;
            let mut is_width_change = false;
            let mut is_locked = false;
            let mut locked_seg: Option<ItemId> = None;

            for id in joint.link_list() {
                match self.arena.item(id) {
                    ItemData::Via(_) => n_vias += 1,
                    ItemData::Solid(_) => n_solid += 1,
                    ItemData::Segment(t) => {
                        let w = t.width();

                        // NOTE(kicad parity): the C++ also sets prev_w in
                        // the first branch; it is unconditionally overwritten
                        // below.
                        if prev_w >= 0 && w != prev_w {
                            is_width_change = true;
                        }

                        max_w = w.max(max_w);
                        prev_w = w;

                        is_locked = t.base.marker & crate::pns_item::MK_LOCKED != 0;
                        locked_seg = Some(id);
                    }
                    _ => {}
                }
            }

            if (is_width_change || n_seg >= 3 || is_locked) && n_solid == 0 && n_vias == 0 {
                // fixme(C++): the hull margin here is an ugly temporary
                // workaround.
                vvias.push(VviaSpec {
                    pos: joint.pos(),
                    layer: joint.layers().start(),
                    diameter: max_w + 2 * crate::pns_utils::HULL_MARGIN,
                    net: joint.net(),
                });
            }

            if is_locked {
                if let Some(seg_id) = locked_seg {
                    if let ItemData::Segment(seg) = self.arena.item(seg_id) {
                        let second_pos = if seg.seg().a == joint.pos() {
                            seg.seg().b
                        } else {
                            seg.seg().a
                        };

                        vvias.push(VviaSpec {
                            pos: second_pos,
                            layer: joint.layers().start(),
                            diameter: max_w + 2 * crate::pns_utils::HULL_MARGIN,
                            net: joint.net(),
                        });
                    }
                }
            }
        }

        for spec in vvias {
            let vvia = Via::new_virtual(spec.pos, spec.layer, spec.diameter, spec.net);
            self.add_via(node, vvia);
        }
    }

    // -----------------------------------------------------------------------
    // Collision queries
    // -----------------------------------------------------------------------

    fn head_operand<'a>(&'a self, head: &'a QueryHead<'a>) -> Operand<'a> {
        match head {
            QueryHead::Item(id) => Operand { view: self.arena.view(*id), handle: ItemHandle::World(*id) },
            QueryHead::Line(l) => Operand { view: ItemView::Line(l), handle: ItemHandle::Head },
            QueryHead::Via(v) => Operand { view: ItemView::Via(v), handle: ItemHandle::Head },
            QueryHead::Segment(s) => {
                Operand { view: ItemView::Segment(s), handle: ItemHandle::Head }
            }
            QueryHead::Solid(s) => Operand { view: ItemView::Solid(s), handle: ItemHandle::Head },
            QueryHead::Arc(a) => Operand { view: ItemView::Arc(a), handle: ItemHandle::Head },
        }
    }

    /// `NODE::QueryColliding`
    pub fn query_colliding(
        &self,
        node: NodeId,
        head: &QueryHead,
        obstacles: &mut Obstacles,
        opts: &CollisionSearchOptions,
    ) -> usize {
        let op = self.head_operand(head);
        self.query_colliding_op(node, op, obstacles, opts);
        obstacles.len()
    }

    /// Internal query with an explicit head operand (used by
    /// `nearest_obstacle` to give the line's via its own provenance).
    fn query_colliding_op(
        &self,
        node: NodeId,
        head: Operand,
        obstacles: &mut Obstacles,
        opts: &CollisionSearchOptions,
    ) {
        // By default, virtual items cannot collide
        if head.view.is_virtual() {
            return;
        }

        let max_clearance = self.node(node).max_clearance;

        let visit = |this_id: ItemId,
                         layer: i32,
                         override_node: Option<NodeId>,
                         obstacles: &mut Obstacles|
         -> bool {
            let candidate = self.arena.view(this_id);

            if !candidate.of_kind(opts.kind_mask) {
                return true;
            }

            // Collisions with self aren't a thing
            if ItemHandle::World(this_id) == head.handle {
                return true;
            }

            if let Some(filter) = &opts.filter {
                if !filter(this_id) {
                    return true;
                }
            }

            if let Some(override_node) = override_node {
                if self.overrides(override_node, this_id) {
                    return true;
                }
            }

            let this_op = Operand { view: candidate, handle: ItemHandle::World(this_id) };

            let mut ctx = CollisionContext { obstacles, options: opts };

            if !self.collide_simple(node, this_op, head, layer, Some(&mut ctx)) {
                return true;
            }

            if opts.limit_count > 0 && ctx.obstacles.len() as i32 >= opts.limit_count {
                return false;
            }

            true
        };

        // first, look for colliding items in the local index
        self.query_index(node, &head, max_clearance, &mut |id, layer, obstacles| {
            visit(id, layer, None, obstacles)
        }, obstacles);

        // if we haven't found enough items, look in the root branch as well.
        if !self.is_root(node)
            && ((obstacles.len() as i32) < opts.limit_count || opts.limit_count < 0)
        {
            let root = self.node(node).root;
            self.query_index(root, &head, max_clearance, &mut |id, layer, obstacles| {
                visit(id, layer, Some(node), obstacles)
            }, obstacles);
        }
    }

    /// `INDEX::Query( const ITEM*, ... )`: per-layer query using the head's
    /// shape on each spanned layer.
    fn query_index(
        &self,
        node: NodeId,
        head: &Operand,
        min_distance: i32,
        visit: &mut impl FnMut(ItemId, i32, &mut Obstacles) -> bool,
        obstacles: &mut Obstacles,
    ) {
        let layers = head.view.layers();
        let index = &self.node(node).index;

        for i in layers.start()..=layers.end() {
            let Some(shape) = head.view.shape(i) else { continue };

            let keep_going = index.query_layer(i, &shape, min_distance, &mut |id, layer| {
                visit(id, layer, obstacles)
            });

            if !keep_going {
                return;
            }
        }
    }

    /// `NODE::CheckColliding( const ITEM*, aKindMask )`
    pub fn check_colliding(
        &self,
        node: NodeId,
        head: &QueryHead,
        kind_mask: i32,
    ) -> Option<Obstacle> {
        let opts =
            CollisionSearchOptions { kind_mask, limit_count: 1, ..Default::default() };
        self.check_colliding_with_options(node, head, &opts)
    }

    /// `NODE::CheckColliding( const ITEM*, const COLLISION_SEARCH_OPTIONS& )`
    pub fn check_colliding_with_options(
        &self,
        node: NodeId,
        head: &QueryHead,
        opts: &CollisionSearchOptions,
    ) -> Option<Obstacle> {
        let mut obs = Obstacles::new();

        if let QueryHead::Line(line) = head {
            let l = line.cline();

            for i in 0..l.segment_count() {
                let s = Segment::from_line(line, l.csegment(i));
                let n = self.query_colliding(node, &QueryHead::Segment(&s), &mut obs, opts);

                if n > 0 {
                    return obs.iter().next().copied();
                }
            }

            if line.ends_with_via() {
                if let Some(via) = line.via(&self.arena) {
                    let op = self.line_via_operand(line, via);
                    self.query_colliding_op(node, op, &mut obs, opts);

                    if !obs.is_empty() {
                        return obs.iter().next().copied();
                    }
                }
            }

            None
        } else if self.query_colliding(node, head, &mut obs, opts) > 0 {
            obs.iter().next().copied()
        } else {
            None
        }
    }

    /// `NODE::CheckColliding( const ITEM_SET&, aKindMask )`
    pub fn check_colliding_set(
        &self,
        node: NodeId,
        set: &ItemSet,
        kind_mask: i32,
    ) -> Option<Obstacle> {
        for entry in set.items() {
            let obs = match entry {
                crate::pns_itemset::SetEntry::Item(id) => {
                    self.check_colliding(node, &QueryHead::Item(*id), kind_mask)
                }
                crate::pns_itemset::SetEntry::Line(l) => {
                    self.check_colliding(node, &QueryHead::Line(l), kind_mask)
                }
            };

            if obs.is_some() {
                return obs;
            }
        }

        None
    }

    fn line_via_operand<'a>(&'a self, line: &'a Line, via: &'a Via) -> Operand<'a> {
        self.line_via_operand_in(line, via, false)
    }

    /// Operand for a LINE's end via, in the handle family of the line itself
    /// (`Head*` for query heads, `Other*` for the second operand of
    /// `World::collide`). A linked via keeps its arena identity.
    fn line_via_operand_in<'a>(
        &'a self,
        line: &'a Line,
        via: &'a Via,
        other_family: bool,
    ) -> Operand<'a> {
        let handle = match line.line_via() {
            Some(LineVia::Linked(id)) => ItemHandle::World(*id),
            _ => {
                if other_family {
                    ItemHandle::OtherVia
                } else {
                    ItemHandle::HeadVia
                }
            }
        };
        Operand { view: ItemView::Via(via), handle }
    }

    /// `NODE::HitTest`
    pub fn hit_test(&self, node: NodeId, p: Vector2I) -> ItemSet {
        let mut items = ItemSet::new();

        // fixme(C++): we treat a point as an infinitely small circle
        let probe = ShapeCircle::new(p, 0);
        let probe_ref = ShapeRef::Circle(&probe);
        let max_clearance = self.node(node).max_clearance;

        let mut hit_ids: Vec<ItemId> = Vec::new();

        let mut visitor = |id: ItemId| {
            if hit_ids.contains(&id) {
                return true;
            }
            let view = self.arena.view(id);
            // TODO(JE/C++) padstacks -- this may not work
            if let Some(shape) = view.shape(-1) {
                if collide_shapes(&shape, &probe_ref, 0, None, None, None) {
                    hit_ids.push(id);
                }
            }
            true
        };

        // query all sub-indices (all layers)
        let index = &self.node(node).index;
        for layer in 0..index.layer_count() as i32 {
            index.query_layer(layer, &probe_ref, max_clearance, &mut |id, _| visitor(id));
        }

        for id in &hit_ids {
            items.add(*id);
        }

        if !self.is_root(node) {
            let root = self.node(node).root;
            let mut root_ids: Vec<ItemId> = Vec::new();

            let mut root_visitor = |id: ItemId| {
                if root_ids.contains(&id) {
                    return true;
                }
                let view = self.arena.view(id);
                if let Some(shape) = view.shape(-1) {
                    if collide_shapes(&shape, &probe_ref, 0, None, None, None) {
                        root_ids.push(id);
                    }
                }
                true
            };

            let root_index = &self.node(root).index;
            for layer in 0..root_index.layer_count() as i32 {
                root_index.query_layer(layer, &probe_ref, max_clearance, &mut |id, _| {
                    root_visitor(id)
                });
            }

            for id in root_ids {
                if !self.overrides(node, id) {
                    items.add(id);
                }
            }
        }

        items
    }

    /// `NODE::NearestObstacle`
    pub fn nearest_obstacle(
        &self,
        node: NodeId,
        line: &Line,
        opts: &CollisionSearchOptions,
    ) -> Option<Obstacle> {
        let corner_mode = self.settings.corner_mode;
        let mut obstacle_set = Obstacles::new();

        for i in 0..line.cline().segment_count() {
            let s = Segment::from_line(line, line.cline().csegment(i));
            self.query_colliding(node, &QueryHead::Segment(&s), &mut obstacle_set, opts);
        }

        if line.ends_with_via() {
            if let Some(via) = line.via(&self.arena) {
                let op = self.line_via_operand(line, via);
                self.query_colliding_op(node, op, &mut obstacle_set, opts);
            }
        }

        if obstacle_set.is_empty() {
            return None;
        }

        let obstacles: Vec<Obstacle> = obstacle_set.into_iter().collect();

        let layer = line.base.layers.start();
        let simplify_hull =
            corner_mode == CornerMode::Mitered90 || corner_mode == CornerMode::Rounded90;
        let has_via = line.ends_with_via();

        let make_hull = |cached_hull: ShapeLineChain| -> ShapeLineChain {
            if simplify_hull {
                let bbox = cached_hull.bbox(0);
                let mut hull = ShapeLineChain::new();
                hull.append_xy(bbox.get_left(), bbox.get_top());
                hull.append_xy(bbox.get_right(), bbox.get_top());
                hull.append_xy(bbox.get_right(), bbox.get_bottom());
                hull.append_xy(bbox.get_left(), bbox.get_bottom());
                return hull;
            }

            cached_hull
        };

        let resolver = self.resolver.as_ref();
        let line_view = ItemView::Line(line);

        let mut nearest: Option<Obstacle> = None;
        let mut nearest_dist = i32::MAX;

        let line_path = line.cline();

        for obstacle in &obstacles {
            // resolve the obstacle item to a view
            let item_view = match obstacle.item {
                ItemHandle::World(id) => self.arena.view(id),
                ItemHandle::HeadVia => match line.via(&self.arena) {
                    Some(v) => ItemView::Via(v),
                    None => continue,
                },
                _ => continue,
            };

            let clearance =
                self.get_clearance(&item_view, Some(&line_view), opts.use_clearance_epsilon)
                    + line.width() / 2;

            let line_hull = make_hull(match resolver {
                Some(r) => r.hull_cache(&item_view, clearance, 0, layer),
                None => item_view.hull(clearance, 0, layer),
            });

            let process_hull = |hull: &ShapeLineChain,
                                    nearest: &mut Option<Obstacle>,
                                    nearest_dist: &mut i32| {
                let mut ips: Vec<Intersection> = Vec::new();
                hull_intersection(hull, line_path, &mut ips);

                for ip in &ips {
                    if !ip.valid {
                        continue;
                    }

                    let dist = line_path.path_length(ip.p, ip.index_their);

                    if dist < *nearest_dist {
                        *nearest_dist = dist;
                        let mut o = *obstacle;
                        o.dist_first = dist;
                        o.ip_first = ip.p;
                        *nearest = Some(o);
                    }
                }
            };

            process_hull(&line_hull, &mut nearest, &mut nearest_dist);

            if has_via {
                if let Some(via) = line.via(&self.arena) {
                    let via_view = ItemView::Via(via);
                    let via_clearance = self
                        .get_clearance(&item_view, Some(&via_view), opts.use_clearance_epsilon)
                        + via.diameter(line.base.layers.start()) / 2;

                    let via_hull = make_hull(match resolver {
                        Some(r) => r.hull_cache(&item_view, via_clearance, 0, layer),
                        None => item_view.hull(via_clearance, 0, layer),
                    });

                    process_hull(&via_hull, &mut nearest, &mut nearest_dist);
                }
            }

            if nearest_dist == 0 {
                break;
            }
        }

        match nearest {
            Some(n) => Some(n),
            // C++: if nothing intersected, return the first obstacle.
            None => obstacles.first().copied(),
        }
    }

    /// `LINE::ClipToNearestObstacle` (lives on LINE in C++ but needs the
    /// world).
    pub fn clip_line_to_nearest_obstacle(&self, node: NodeId, line: &Line) -> Line {
        const ITERATION_LIMIT: usize = 5;

        let mut l = line.clone_item(&self.arena);
        let mut i = 0;

        while i < ITERATION_LIMIT {
            match self.nearest_obstacle(node, &l, &CollisionSearchOptions::default()) {
                Some(obs) => {
                    l.remove_via();
                    let collision_point = obs.ip_first;
                    let seg_idx = l.cline().nearest_segment(collision_point);

                    if l.cline().is_arc_segment(seg_idx) {
                        // Don't clip at arcs, start again
                        l.line_mut().clear();
                    } else {
                        let nearest_segment = l.cline().csegment(seg_idx);
                        let nearest_pt = nearest_segment.nearest_point(collision_point);
                        let p = l.line_mut().split_at(nearest_pt, false);
                        l.line_mut().remove(p + 1, -1);
                    }
                }
                None => break,
            }
            i += 1;
        }

        if i == ITERATION_LIMIT {
            l.line_mut().clear();
        }

        l
    }

    // -----------------------------------------------------------------------
    // collideSimple (pns_item.cpp)
    // -----------------------------------------------------------------------

    /// Resolve the hole of an operand (if any). For VVIA `has_hole()` is
    /// false and no hole is returned.
    fn hole_of<'a>(&'a self, op: &Operand<'a>) -> Option<Operand<'a>> {
        match op.view {
            ItemView::Via(v) => {
                if !v.has_hole() {
                    return None;
                }
                match v.hole_ref()? {
                    HoleRef::Arena(id) => {
                        Some(Operand { view: self.arena.view(*id), handle: ItemHandle::World(*id) })
                    }
                    HoleRef::Inline(h) => Some(Operand {
                        view: ItemView::Hole { hole: h, parent: Some(HoleParent::Via(v)) },
                        handle: match op.handle {
                            ItemHandle::HeadVia => ItemHandle::HeadViaHole,
                            ItemHandle::OtherVia => ItemHandle::OtherViaHole,
                            ItemHandle::Other => ItemHandle::OtherHole,
                            _ => ItemHandle::HeadHole,
                        },
                    }),
                }
            }
            ItemView::Solid(s) => match s.hole.as_ref()? {
                HoleRef::Arena(id) => {
                    Some(Operand { view: self.arena.view(*id), handle: ItemHandle::World(*id) })
                }
                HoleRef::Inline(h) => Some(Operand {
                    view: ItemView::Hole { hole: h, parent: Some(HoleParent::Solid(s)) },
                    handle: match op.handle {
                        ItemHandle::Other => ItemHandle::OtherHole,
                        _ => ItemHandle::HeadHole,
                    },
                }),
            },
            _ => None,
        }
    }

    /// `ITEM::ParentPadVia()` as an operand (holes only).
    fn parent_pad_via_of<'a>(&'a self, op: &Operand<'a>) -> Option<Operand<'a>> {
        let ItemView::Hole { hole, parent } = op.view else {
            return None;
        };

        match op.handle {
            ItemHandle::World(_) => {
                let pid = hole.parent_pad_via?;
                Some(Operand { view: self.arena.view(pid), handle: ItemHandle::World(pid) })
            }
            ItemHandle::HeadHole => {
                parent.map(|p| Operand { view: p.as_view(), handle: ItemHandle::Head })
            }
            ItemHandle::HeadViaHole => {
                parent.map(|p| Operand { view: p.as_view(), handle: ItemHandle::HeadVia })
            }
            ItemHandle::OtherHole => {
                parent.map(|p| Operand { view: p.as_view(), handle: ItemHandle::Other })
            }
            ItemHandle::OtherViaHole => {
                parent.map(|p| Operand { view: p.as_view(), handle: ItemHandle::OtherVia })
            }
            _ => None,
        }
    }

    /// `shouldWeConsiderHoleCollisions` (pns_item.cpp): prune
    /// self-collisions, i.e. a via/pad annular ring with its own hole.
    fn should_we_consider_hole_collisions(&self, item: &Operand, head: &Operand) -> bool {
        let hole_i = item.view.kind() == Kind::Hole;
        let hole_h = head.view.kind() == Kind::Hole;

        if hole_i && hole_h {
            // hole-to-hole case
            let parent_i = self.parent_pad_via_of(item);
            let parent_h = self.parent_pad_via_of(head);

            let (Some(parent_i), Some(parent_h)) = (parent_i, parent_h) else {
                return true;
            };

            // Treat via holes that are geometrically identical and belonging
            // to the same net as non-colliding (see the C++ "note to self").
            if let (ItemView::Via(via_i), ItemView::Via(via_h)) = (parent_i.view, parent_h.view) {
                if via_i.pos() == via_h.pos()
                    && via_i.padstack_matches(via_h)
                    && via_i.base.net == via_h.base.net
                    && via_i.drill() == via_h.drill()
                {
                    return false;
                }
            }

            return parent_i.handle != parent_h.handle;
        }

        if hole_i {
            return self.parent_pad_via_of(item).map(|p| p.handle) != Some(head.handle);
        } else if hole_h {
            return self.parent_pad_via_of(head).map(|p| p.handle) != Some(item.handle);
        }

        true
    }

    /// `ITEM::Collide` (`item.Collide( head, node, layer )`).
    ///
    /// NOTE(kicad parity): the C++ distinguishes two transient operands by
    /// raw-pointer identity; the second operand is therefore tagged with the
    /// `Other` handle family so two distinct transient items never compare
    /// equal (arena items keep their `World(id)` identity in both positions).
    pub fn collide(
        &self,
        node: NodeId,
        item: &QueryHead,
        head: &QueryHead,
        layer: i32,
    ) -> bool {
        let item_op = self.head_operand(item);
        let head_op = self.other_operand(head);
        self.collide_simple(node, item_op, head_op, layer, None)
    }

    /// Like [`World::head_operand`] but tags transient operands with the
    /// `Other` family (see [`World::collide`]).
    fn other_operand<'a>(&'a self, head: &'a QueryHead<'a>) -> Operand<'a> {
        match head {
            QueryHead::Item(id) => {
                Operand { view: self.arena.view(*id), handle: ItemHandle::World(*id) }
            }
            QueryHead::Line(l) => Operand { view: ItemView::Line(l), handle: ItemHandle::Other },
            QueryHead::Via(v) => Operand { view: ItemView::Via(v), handle: ItemHandle::Other },
            QueryHead::Segment(s) => {
                Operand { view: ItemView::Segment(s), handle: ItemHandle::Other }
            }
            QueryHead::Solid(s) => Operand { view: ItemView::Solid(s), handle: ItemHandle::Other },
            QueryHead::Arc(a) => Operand { view: ItemView::Arc(a), handle: ItemHandle::Other },
        }
    }

    /// `ITEM::collideSimple` — `this_op` plays the C++ `this` (the obstacle
    /// candidate), `head_op` the routing head.
    // The two identical `clearance = -1` flashed-layer arms mirror the C++.
    #[allow(clippy::if_same_then_else)]
    fn collide_simple(
        &self,
        node: NodeId,
        this_op: Operand,
        head_op: Operand,
        layer: i32,
        mut ctx: Option<&mut CollisionContext>,
    ) -> bool {
        // Note: if 'this' is a pad or a via then its hole is a separate item
        // in the node's index. The same is *not* true of the routing "head".
        let hole_h = self.hole_of(&head_op);
        let hole_i = self.hole_of(&this_op);

        let mut line_width_i = 0;
        let mut line_width_h = 0;
        let mut collisions_found = false;

        if this_op.handle == head_op.handle {
            // we cannot be self-colliding
            return false;
        }

        if !self.should_we_consider_hole_collisions(&this_op, &head_op) {
            return false;
        }

        // Physical rules are net-blind: when a user-defined
        // physical(_hole)_clearance rule exists, let the hole recursion run
        // for same-net pairs as well.
        let run_physical_only = self
            .resolver
            .as_ref()
            .map(|r| r.has_user_defined_physical_constraint())
            .unwrap_or(false);

        // Special cases for "head" lines with vias attached at the end.
        if let ItemView::Line(line) = this_op.view {
            if line.ends_with_via() {
                if let Some(via) = line.via(&self.arena) {
                    let via_op = self.line_via_operand_in(
                        line,
                        via,
                        matches!(this_op.handle, ItemHandle::Other),
                    );
                    collisions_found |=
                        self.collide_simple(node, via_op, head_op, layer, ctx.as_deref_mut());
                }
            }
        }

        if let ItemView::Line(line) = head_op.view {
            if line.ends_with_via() {
                if let Some(via) = line.via(&self.arena) {
                    let via_op = self.line_via_operand_in(
                        line,
                        via,
                        matches!(head_op.handle, ItemHandle::Other),
                    );
                    collisions_found |=
                        self.collide_simple(node, via_op, this_op, layer, ctx.as_deref_mut());
                }
            }
        }

        // And a special case for the "head" via's hole.
        if let Some(hole_h) = hole_h {
            if self.should_we_consider_hole_collisions(&this_op, &hole_h) {
                // Skip net check when doing hole-to-hole collisions, or when
                // a user physical rule may apply across nets.
                if this_op.view.kind() == Kind::Hole
                    || this_op.view.net() != hole_h.view.net()
                    || run_physical_only
                {
                    collisions_found |=
                        self.collide_simple(node, this_op, hole_h, layer, ctx.as_deref_mut());
                }
            }
        }

        if let Some(hole_i) = hole_i {
            if self.should_we_consider_hole_collisions(&hole_i, &head_op) {
                collisions_found |=
                    self.collide_simple(node, hole_i, head_op, layer, ctx.as_deref_mut());
            }
        }

        // Collision routines ignore SHAPE_POLY_LINE widths, so pass them in
        // as part of the clearance value.
        if let ItemView::Line(l) = this_op.view {
            line_width_i = l.width() / 2;
        }

        if let ItemView::Line(l) = head_op.view {
            line_width_h = l.width() / 2;
        }

        // check if we are not on completely different layers first
        if !this_op.view.layers().overlaps(&head_op.view.layers()) {
            return false;
        }

        let mut different_nets_only = true;
        let mut enforce = false;

        if let Some(c) = &ctx {
            different_nets_only = c.options.different_nets_only;
        }

        // Hole-to-hole collisions don't have anything to do with nets
        if this_op.view.kind() == Kind::Hole && head_op.view.kind() == Kind::Hole {
            different_nets_only = false;
        }

        let resolver = self.resolver.as_ref();

        let clearance: i32;

        if different_nets_only
            && this_op.view.net() == head_op.view.net()
            && head_op.view.net().is_some()
            && !run_physical_only
        {
            // same nets? no clearance!
            clearance = -1;
        } else if different_nets_only
            && (this_op.view.is_free_pad() || head_op.view.is_free_pad())
            && !run_physical_only
        {
            // a pad associated with a "free" pin (NIC) doesn't have a net
            // until it has been used
            clearance = -1;
        } else if resolver
            .map(|r| {
                r.is_keepout(&this_op.view, &head_op.view, &mut enforce)
                    || r.is_keepout(&head_op.view, &this_op.view, &mut enforce)
            })
            .unwrap_or(false)
        {
            if enforce {
                clearance = 0; // keepouts are exact boundary; no clearance
            } else {
                clearance = -1;
            }
        } else if resolver
            .map(|r| !r.is_flashed_on_layer(&this_op.view, head_op.view.layers()))
            .unwrap_or(false)
        {
            clearance = -1;
        } else if resolver
            .map(|r| !r.is_flashed_on_layer(&head_op.view, this_op.view.layers()))
            .unwrap_or(false)
        {
            clearance = -1;
        } else if ctx.as_ref().map(|c| c.options.override_clearance >= 0).unwrap_or(false) {
            clearance = ctx.as_ref().map(|c| c.options.override_clearance).unwrap_or(-1);
        } else {
            let use_eps =
                ctx.as_ref().map(|c| c.options.use_clearance_epsilon).unwrap_or(false);
            clearance = self.get_clearance(&this_op.view, Some(&head_op.view), use_eps);
        }

        if clearance >= 0 {
            // Note: we can't do castellation or net-tie processing in
            // GetClearance() because they depend on *where* the collision is.
            let check_castellation = this_op
                .view
                .base()
                .parent
                .map(|p| p.on_edge_cuts)
                .unwrap_or(false)
                || resolver.map(|r| r.is_non_plated_slot(&this_op.view)).unwrap_or(false);

            let check_net_tie =
                resolver.map(|r| r.is_in_net_tie(&this_op.view)).unwrap_or(false);

            let shape_i = this_op.view.shape(layer);
            let shape_h = head_op.view.shape(layer);

            let (Some(shape_i), Some(shape_h)) = (shape_i, shape_h) else {
                // NOTE(kicad parity): discards collisions found so far, as in
                // the C++.
                return false;
            };

            // The extra "1" is to account for hulls built to exactly the
            // clearance distance.
            let collision_clearance = clearance + line_width_h + line_width_i - 1;

            if check_castellation || check_net_tie {
                // Slow method
                let mut actual = 0;
                let mut pos = Vector2I::new(0, 0);

                if collide_shapes(
                    &shape_h,
                    &shape_i,
                    collision_clearance,
                    Some(&mut actual),
                    Some(&mut pos),
                    None,
                ) {
                    if check_castellation && self.query_edge_exclusions(node, pos) {
                        return false;
                    }

                    if check_net_tie
                        && resolver
                            .map(|r| {
                                r.is_net_tie_exclusion(&head_op.view, pos, &this_op.view)
                            })
                            .unwrap_or(false)
                    {
                        return false;
                    }

                    if let Some(c) = &mut ctx {
                        collisions_found = true;
                        c.obstacles.insert(Obstacle {
                            head: head_op.handle,
                            item: this_op.handle,
                            ip_first: Vector2I::new(0, 0),
                            clearance,
                            pos: Vector2I::new(0, 0),
                            dist_first: 0,
                            max_fanout_width: 0,
                        });
                    } else {
                        return true;
                    }
                }
            } else {
                // Fast method
                if collide_shapes(&shape_h, &shape_i, collision_clearance, None, None, None) {
                    if let Some(c) = &mut ctx {
                        collisions_found = true;
                        c.obstacles.insert(Obstacle {
                            head: head_op.handle,
                            item: this_op.handle,
                            ip_first: Vector2I::new(0, 0),
                            clearance,
                            pos: Vector2I::new(0, 0),
                            dist_first: 0,
                            max_fanout_width: 0,
                        });
                    } else {
                        return true;
                    }
                }
            }
        }

        collisions_found
    }
}
