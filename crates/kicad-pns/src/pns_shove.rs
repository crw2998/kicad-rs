//! Ported from `pcbnew/router/pns_shove.h/.cpp` — `PNS::SHOVE`, the actual
//! Push and Shove algorithm.
//!
//! Architecture notes (vs. the C++):
//!
//! * `SHOVE` holds `NodeId`s instead of `NODE*`; every method that needs the
//!   world takes `&mut World` (or `&World`) explicitly.
//! * `ROOT_LINE_ENTRY*` map values become `Rc<RefCell<RootLineEntry>>` —
//!   multiple uids share one mutable entry, exactly like the raw pointers in
//!   `m_rootLineHistory` (`HashMap<LINKED_ITEM::UNIQ_ID, ROOT_LINE_ENTRY*>`).
//!   `LINE* rootLine` / `VIA* oldVia/newVia` become owned `Line` clones and
//!   arena `ItemId`s respectively (removed-but-not-committed items stay alive
//!   in the arena, preserving the C++ pointer validity rules).
//! * The springback stack stores `NodeId`s; "delete NODE" is
//!   [`World::destroy_branch`].
//! * `SHAPE_LINE_CHAIN::POINT_INSIDE_TRACKER` (kimath) is ported privately
//!   here — `checkShoveDirection` is its only router user.
//! * Debug decorators / loggers (`PNS_DBG`) are dropped, as in the rest of
//!   the crate.
//!
//! Deliberate omissions, all marked below: the post-shove `OPTIMIZER` pass
//! (later agent; the optimizer queue bookkeeping is fully maintained),
//! `m_draggedVia` (never assigned in master — dead), and
//! `m_restrictSpringbackTagId` (initialised but never read in master).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use kicad_math::{collide_shapes, Box2I, ShapeLineChain, Vector2I};

use crate::direction45::Direction45;
use crate::pns_item::{
    HoleParent, ItemData, ItemHandle, ItemId, ItemView, Kind, ANY_T, HOLE_T, MK_LOCKED,
    SEGMENT_T, SOLID_T, VIA_T,
};
use crate::pns_line::{Line, LineVia};
use crate::pns_node::{
    CollisionSearchOptions, HoleRef, NodeId, Obstacle, QueryHead, World,
};
use crate::pns_segment::Segment;
use crate::pns_topology::Topology;
use crate::pns_via::{Via, ViaHandle};
use crate::pns_walkaround::{Status as WalkStatus, WalkPolicy, Walkaround};
use crate::time_limit::TimeLimit;

// ---------------------------------------------------------------------------
// Status / policy constants
// ---------------------------------------------------------------------------

/// `SHOVE::SHOVE_STATUS`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShoveStatus {
    /// `SH_OK`
    Ok = 0,
    /// `SH_NULL`
    Null,
    /// `SH_INCOMPLETE`
    Incomplete,
    /// `SH_HEAD_MODIFIED`
    HeadModified,
    /// `SH_TRY_WALK`
    TryWalk,
}

/// `SHOVE::SHOVE_POLICY` flags.
pub const SHP_DEFAULT: i32 = 0;
pub const SHP_SHOVE: i32 = 0x1;
pub const SHP_WALK_FORWARD: i32 = 0x2;
pub const SHP_WALK_BACK: i32 = 0x4;
pub const SHP_IGNORE: i32 = 0x8;
pub const SHP_DONT_OPTIMIZE: i32 = 0x10;
pub const SHP_DONT_LOCK_ENDPOINTS: i32 = 0x20;
pub const SHP_REVERSED: i32 = 0x40;

/// `KiROUND( SHAPE_ARC::DefaultAccuracyForPCB() )` = 0.005 mm in pcbnew IU.
const ARC_DEFAULT_ACCURACY_FOR_PCB: i32 = 5000;

// ---------------------------------------------------------------------------
// POINT_INSIDE_TRACKER (kimath shape_line_chain.cpp) — checkShoveDirection's
// incremental point-in-polygon test over multiple polylines.
// ---------------------------------------------------------------------------

struct PointInsideTracker {
    point: Vector2I,
    last_point: Vector2I,
    first_point: Vector2I,
    state: i32,
    count: i32,
}

impl PointInsideTracker {
    fn new(point: Vector2I) -> Self {
        PointInsideTracker {
            point,
            last_point: Vector2I::new(0, 0),
            first_point: Vector2I::new(0, 0),
            state: 0,
            count: 0,
        }
    }

    fn process_vertex(&mut self, ip: Vector2I, ip_next: Vector2I) -> bool {
        if ip_next.y == self.point.y
            && (ip_next.x == self.point.x
                || (ip.y == self.point.y
                    && ((ip_next.x > self.point.x) == (ip.x < self.point.x))))
        {
            self.state = -1;
            return false;
        }

        if (ip.y < self.point.y) != (ip_next.y < self.point.y) {
            if ip.x >= self.point.x {
                if ip_next.x > self.point.x {
                    self.state = 1 - self.state;
                } else {
                    let d = (ip.x.wrapping_sub(self.point.x)) as f64
                        * (ip_next.y.wrapping_sub(self.point.y)) as f64
                        - (ip_next.x.wrapping_sub(self.point.x)) as f64
                            * (ip.y.wrapping_sub(self.point.y)) as f64;

                    if d == 0.0 {
                        self.state = -1;
                        return false;
                    }

                    if (d > 0.0) == (ip_next.y > ip.y) {
                        self.state = 1 - self.state;
                    }
                }
            } else if ip_next.x > self.point.x {
                let d = (ip.x.wrapping_sub(self.point.x)) as f64
                    * (ip_next.y.wrapping_sub(self.point.y)) as f64
                    - (ip_next.x.wrapping_sub(self.point.x)) as f64
                        * (ip.y.wrapping_sub(self.point.y)) as f64;

                if d == 0.0 {
                    self.state = -1;
                    return false;
                }

                if (d > 0.0) == (ip_next.y > ip.y) {
                    self.state = 1 - self.state;
                }
            }
        }

        true
    }

    fn add_polyline(&mut self, polyline: &ShapeLineChain) {
        if polyline.point_count() == 0 {
            return;
        }

        if self.count == 0 {
            self.last_point = polyline.cpoint(0);
            self.first_point = polyline.cpoint(0);
        }

        self.count += polyline.point_count();

        for i in 1..polyline.point_count() {
            let p = polyline.cpoint(i);

            if !self.process_vertex(self.last_point, p) {
                return;
            }

            self.last_point = p;
        }
    }

    fn is_inside(&mut self) -> bool {
        self.process_vertex(self.last_point, self.first_point);
        self.state > 0
    }
}

// ---------------------------------------------------------------------------
// Internal data
// ---------------------------------------------------------------------------

/// `SHOVE::ROOT_LINE_ENTRY` — the unmodified (pre-shove) version of an
/// affected track plus the latest shoved replacement.
#[derive(Debug, Default)]
struct RootLineEntry {
    root_line: Option<Line>,
    old_via: Option<ItemId>,
    new_via: Option<ItemId>,
    new_line: Option<Line>,
    policy: i32,
    is_head: bool,
}

type RootEntryRef = Rc<RefCell<RootLineEntry>>;

/// `SHOVE::HEAD_LINE_ENTRY`
struct HeadLineEntry {
    geometry_modified: bool,
    prev_via: Option<ViaHandle>,
    the_via: Option<ViaHandle>,
    dragged_via: Option<ItemId>,
    via_new_pos: Vector2I,
    orig_head: Option<Line>,
    new_head: Option<Line>,
    policy: i32,
}

impl HeadLineEntry {
    /// `HEAD_LINE_ENTRY( const LINE&, int )` — stores a links-cleared copy.
    fn from_line(orig: Line, policy: i32) -> Self {
        let mut orig = orig;
        orig.clear_links();
        HeadLineEntry {
            geometry_modified: false,
            prev_via: None,
            the_via: None,
            dragged_via: None,
            via_new_pos: Vector2I::new(0, 0),
            orig_head: Some(orig),
            new_head: None,
            policy,
        }
    }

    /// `HEAD_LINE_ENTRY( VIA_HANDLE, int )`
    fn from_via(via: ViaHandle, policy: i32) -> Self {
        HeadLineEntry {
            geometry_modified: false,
            prev_via: None,
            the_via: Some(via),
            dragged_via: None,
            via_new_pos: Vector2I::new(0, 0),
            orig_head: None,
            new_head: None,
            policy,
        }
    }
}

/// `SHOVE::SPRINGBACK_TAG`.
///
/// NOTE(kicad parity): `m_length` and `m_p` are never written in master —
/// omitted.
struct SpringbackTag {
    dragged_vias: Vec<ViaHandle>,
    node: NodeId,
    affected_area: Option<Box2I>,
    seq: i32,
    locked: bool,
}

/// `aCurrent` of `onCollidingVia` — a LINE or a solid arena item.
enum CurrentRef<'a> {
    Line(&'a Line),
    Item(ItemId),
}

/// Entries of the transient head set passed to `reduceSpringback`
/// (`ITEM_SET` of clones in C++).
enum HeadSetEntry {
    Via(Via),
    Line(Line),
}

/// `ITEM::Hole()` of a via/solid view (arena holes resolve to views, inline
/// holes to borrowed hole views with their parent attached).
fn hole_view<'a>(world: &'a World, view: &ItemView<'a>) -> Option<ItemView<'a>> {
    match view {
        ItemView::Via(v) => {
            if !v.has_hole() {
                return None;
            }
            match v.hole_ref()? {
                HoleRef::Arena(id) => Some(world.arena().view(*id)),
                HoleRef::Inline(h) => {
                    Some(ItemView::Hole { hole: h, parent: Some(HoleParent::Via(v)) })
                }
            }
        }
        ItemView::Solid(s) => match s.hole.as_ref()? {
            HoleRef::Arena(id) => Some(world.arena().view(*id)),
            HoleRef::Inline(h) => {
                Some(ItemView::Hole { hole: h, parent: Some(HoleParent::Solid(s)) })
            }
        },
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// SHOVE
// ---------------------------------------------------------------------------

/// `PNS::SHOVE` — the Push and Shove algorithm.
pub struct Shove {
    node_stack: Vec<SpringbackTag>,
    line_stack: Vec<Line>,
    optimizer_queue: Vec<Line>,
    head_lines: VecDeque<HeadLineEntry>,
    root_line_history: HashMap<u64, RootEntryRef>,
    root: NodeId,
    current_node: NodeId,
    springback_do_not_touch_node: Option<NodeId>,
    iter: i32,
    heads_modified: bool,
    force_clearance: i32,
    multi_line_mode: bool,
    opt_flag_disable_mask: i32,
    default_policy: i32,
    affected_area: Option<Box2I>,
}

impl Shove {
    /// `SHOVE( NODE* aWorld, ROUTER* aRouter )`
    pub fn new(world_node: NodeId) -> Self {
        Shove {
            node_stack: Vec::new(),
            line_stack: Vec::new(),
            optimizer_queue: Vec::new(),
            head_lines: VecDeque::new(),
            root_line_history: HashMap::new(),
            root: world_node,
            current_node: world_node,
            springback_do_not_touch_node: None,
            iter: 0,
            heads_modified: false,
            force_clearance: -1,
            multi_line_mode: false,
            opt_flag_disable_mask: 0,
            default_policy: SHP_SHOVE,
            affected_area: None,
        }
    }

    // -- public API ----------------------------------------------------------

    /// `SetDefaultShovePolicy`
    pub fn set_default_shove_policy(&mut self, policy: i32) {
        self.default_policy = policy;
    }

    /// `SetShovePolicy( const LINKED_ITEM*, int )`
    pub fn set_shove_policy_item(&mut self, world: &World, item: ItemId, policy: i32) {
        let rl = self.touch_root_line_item(world, item);
        rl.borrow_mut().policy = policy;
    }

    /// `SetShovePolicy( const LINE&, int )`
    pub fn set_shove_policy_line(&mut self, world: &World, line: &Line, policy: i32) {
        let rl = self.touch_root_line_line(world, line);
        rl.borrow_mut().policy = policy;
    }

    /// `ClearHeads`
    pub fn clear_heads(&mut self) {
        self.head_lines.clear();
    }

    /// `AddHeads( const LINE&, int )`
    pub fn add_heads_line(&mut self, world: &World, head: &Line, policy: i32) {
        self.head_lines
            .push_back(HeadLineEntry::from_line(head.clone_item(world.arena()), policy));
        self.set_shove_policy_line(world, head, policy);
    }

    /// `AddHeads( VIA_HANDLE, VECTOR2I, int )`
    pub fn add_heads_via(&mut self, via: ViaHandle, new_pos: Vector2I, policy: i32) {
        let mut ent = HeadLineEntry::from_via(via, policy);
        ent.via_new_pos = new_pos;
        ent.prev_via = Some(via);
        ent.the_via = Some(via);
        self.head_lines.push_back(ent);
    }

    /// `ForceClearance`
    pub fn force_clearance(&mut self, enabled: bool, clearance: i32) {
        self.force_clearance = if enabled { clearance } else { -1 };
    }

    /// `CurrentNode`
    pub fn current_node(&self) -> NodeId {
        self.current_node
    }

    /// `HeadsModified( aIndex = -1 )`
    pub fn heads_modified(&self, index: i32) -> bool {
        if index < 0 {
            self.heads_modified
        } else {
            self.head_lines[index as usize].geometry_modified
        }
    }

    /// `GetModifiedHead`
    pub fn modified_head(&self, index: usize) -> Option<Line> {
        self.head_lines[index].new_head.clone()
    }

    /// `GetModifiedHeadVia`
    pub fn modified_head_via(&self, index: usize) -> Option<ViaHandle> {
        self.head_lines[index].the_via
    }

    /// `AddLockedSpringbackNode`
    pub fn add_locked_springback_node(&mut self, node: NodeId) -> bool {
        self.node_stack.push(SpringbackTag {
            dragged_vias: Vec::new(),
            node,
            affected_area: None,
            seq: 0,
            locked: true,
        });
        true
    }

    /// `RewindSpringbackTo`: kills the children of `node` and pops all stack
    /// frames from (and including) the frame holding `node`.
    pub fn rewind_springback_to(&mut self, world: &mut World, node: NodeId) -> bool {
        let Some(pos) = self.node_stack.iter().position(|t| t.node == node) else {
            return false;
        };

        world.kill_children(node);
        self.node_stack.truncate(pos);

        self.current_node = match self.node_stack.last() {
            Some(t) => t.node,
            None => self.root,
        };

        true
    }

    /// `RewindToLastLockedNode`
    pub fn rewind_to_last_locked_node(&mut self) -> bool {
        if self.node_stack.is_empty() {
            return false;
        }

        while !self.node_stack.last().map(|t| t.locked).unwrap_or(true)
            && self.node_stack.len() > 1
        {
            self.node_stack.pop();
        }

        let last = self.node_stack.last().expect("stack non-empty");
        self.current_node = last.node;
        last.locked
    }

    /// `UnlockSpringbackNode`
    pub fn unlock_springback_node(&mut self, node: NodeId) {
        if let Some(tag) = self.node_stack.iter_mut().find(|t| t.node == node) {
            tag.locked = false;
        }
    }

    /// `DisablePostShoveOptimizations`
    pub fn disable_post_shove_optimizations(&mut self, mask: i32) {
        self.opt_flag_disable_mask = mask;
    }

    /// `SetSpringbackDoNotTouchNode`
    pub fn set_springback_do_not_touch_node(&mut self, node: Option<NodeId>) {
        self.springback_do_not_touch_node = node;
    }

    /// `ShoveDraggingVia`.
    ///
    /// NOTE(kicad parity): declared but *not defined* in current master
    /// (`pns_shove.h:85`); the DRAGGER drives via shoving through
    /// `AddHeads( VIA_HANDLE ) + Run()` instead (`pns_dragger.cpp:665`).
    /// This wrapper mirrors that call sequence and reports the resulting
    /// via handle.
    pub fn shove_dragging_via(
        &mut self,
        world: &mut World,
        old_via: ViaHandle,
        where_: Vector2I,
    ) -> (ShoveStatus, ViaHandle) {
        self.clear_heads();
        self.add_heads_via(old_via, where_, SHP_DEFAULT);
        let st = self.run(world);
        let new_via = self
            .head_lines
            .front()
            .and_then(|h| h.the_via)
            .unwrap_or_default();
        (st, new_via)
    }

    // -- root line map ---------------------------------------------------------

    /// `findRootLine( const LINE& )`
    fn find_root_line_line(&self, world: &World, line: &Line) -> Option<RootEntryRef> {
        for link in line.links() {
            if let Some(uid) = world.arena().uid_of(*link) {
                if let Some(e) = self.root_line_history.get(&uid) {
                    return Some(e.clone());
                }
            }
        }
        None
    }

    /// `findRootLine( const LINKED_ITEM* )`
    fn find_root_line_item(&self, world: &World, item: ItemId) -> Option<RootEntryRef> {
        let uid = world.arena().uid_of(item)?;
        self.root_line_history.get(&uid).cloned()
    }

    /// `touchRootLine( const LINE& )`
    fn touch_root_line_line(&mut self, world: &World, line: &Line) -> RootEntryRef {
        if let Some(e) = self.find_root_line_line(world, line) {
            return e;
        }

        let entry: RootEntryRef = Rc::new(RefCell::new(RootLineEntry {
            root_line: Some(line.clone_item(world.arena())),
            ..Default::default()
        }));

        for link in line.links() {
            if let Some(uid) = world.arena().uid_of(*link) {
                self.root_line_history.insert(uid, entry.clone());
            }
        }

        entry
    }

    /// `touchRootLine( const LINKED_ITEM* )`
    fn touch_root_line_item(&mut self, world: &World, item: ItemId) -> RootEntryRef {
        if let Some(uid) = world.arena().uid_of(item) {
            if let Some(e) = self.root_line_history.get(&uid) {
                return e.clone();
            }

            let entry: RootEntryRef = Rc::new(RefCell::new(RootLineEntry::default()));
            self.root_line_history.insert(uid, entry.clone());
            entry
        } else {
            // NOTE(kicad parity): C++ would key the map on a garbage uid
            // (static_cast of a non-LINKED_ITEM); the entry is unreachable
            // either way.
            Rc::new(RefCell::new(RootLineEntry::default()))
        }
    }

    /// `pruneRootLines`
    fn prune_root_lines(&mut self, world: &World, removed_node: NodeId) {
        let (_removed, added) = world.get_updated_items(removed_node);

        for id in added {
            // C++ filters OfKind( LINKED_ITEM_MASK_T ); only true LINKED_ITEMs
            // have uids (see Arena::uid_of).
            if let Some(uid) = world.arena().uid_of(id) {
                self.root_line_history.remove(&uid);
            }
        }
    }

    // -- bookkeeping helpers ---------------------------------------------------

    fn merge_affected(&mut self, area: Box2I) {
        match &mut self.affected_area {
            Some(a) => {
                a.merge(&area);
            }
            None => self.affected_area = Some(area),
        }
    }

    /// `SHOVE::replaceItems`.
    ///
    /// NOTE(kicad parity): only ever called with VIAs in master
    /// (`pushOrShoveVia`); ported for vias.
    fn replace_items_via(&mut self, world: &mut World, old: ItemId, new_via: Via) -> ItemId {
        let changed = match world.arena().item(old) {
            ItemData::Via(vold) => vold.changed_area(&new_via),
            _ => None,
        };

        if let Some(c) = changed {
            self.merge_affected(c);
        }

        let mut re: Option<RootEntryRef> = None;
        let mut new_uid: Option<u64> = None;

        if matches!(world.arena().item(old), ItemData::Via(_)) {
            re = Some(self.touch_root_line_item(world, old));
            new_uid = Some(new_via.uid);
        }

        let new_id = world.replace_item(self.current_node, old, ItemData::Via(new_via));

        if let Some(re) = re {
            re.borrow_mut().new_via = Some(new_id);
            if let Some(uid) = new_uid {
                self.root_line_history.insert(uid, re);
            }
        }

        new_id
    }

    /// `SHOVE::replaceLine`
    fn replace_line(
        &mut self,
        world: &mut World,
        old: &mut Line,
        new: &mut Line,
        include_in_changed_area: bool,
        allow_redundant_segments: bool,
        node: Option<NodeId>,
    ) -> RootEntryRef {
        if include_in_changed_area {
            if let Some(area) = old.changed_area(new) {
                self.merge_affected(area);
            }
        }

        if old.ends_with_via() {
            let via_link = old
                .links()
                .iter()
                .copied()
                .find(|l| matches!(world.arena().get(*l), Some(ItemData::Via(_))));

            if let Some(vl) = via_link {
                old.unlink(vl);
            }
        }

        // Keep track of the 'root lines', i.e. the unmodified (pre-shove)
        // versions of the affected tracks.
        let mut root_entry: Option<RootEntryRef> = None;

        for link in old.links() {
            if let Some(uid) = world.arena().uid_of(*link) {
                if let Some(e) = self.root_line_history.get(&uid) {
                    root_entry = Some(e.clone());
                    break;
                }
            }
        }

        // If not found, create a new entry (a genuine new 'root' line).
        if root_entry.is_none() {
            let entry: RootEntryRef = Rc::new(RefCell::new(RootLineEntry {
                root_line: Some(old.clone_item(world.arena())),
                ..Default::default()
            }));

            for link in old.links() {
                if let Some(uid) = world.arena().uid_of(*link) {
                    self.root_line_history.insert(uid, entry.clone());
                }
            }

            root_entry = Some(entry);
        }

        // Now update the NODE (Replace invalidates the old line's links).
        let target = node.unwrap_or(self.current_node);
        world.replace_line(target, old, new, allow_redundant_segments);

        let entry = root_entry.expect("root entry always set");

        // point the new line's links to the oldest ancestor
        for link in new.links() {
            if let Some(uid) = world.arena().uid_of(*link) {
                self.root_line_history.insert(uid, entry.clone());
            }
        }

        entry.borrow_mut().new_line = Some(new.clone());

        entry
    }

    /// `SHOVE::getClearance`
    fn get_clearance(&self, world: &World, a: &ItemView, b: &ItemView) -> i32 {
        if self.force_clearance >= 0 {
            return self.force_clearance;
        }

        let mut clearance = world.get_clearance(a, Some(b), false);

        if a.has_hole() {
            if let Some(hole) = hole_view(world, a) {
                clearance = clearance.max(world.get_clearance(&hole, Some(b), false));
            }
        }

        if b.has_hole() {
            if let Some(hole) = hole_view(world, b) {
                clearance = clearance.max(world.get_clearance(a, Some(&hole), false));
            }
        }

        clearance
    }

    /// `SHOVE::assembleLine`
    fn assemble_line(
        &mut self,
        world: &mut World,
        seg: ItemId,
        index: Option<&mut i32>,
        pre_cleanup: bool,
    ) -> Line {
        let mut cur = world.assemble_line(self.current_node, seg, index, true, false, true);

        if pre_cleanup {
            if let Some(cleaned) = self.pre_shove_cleanup(world, &mut cur) {
                return cleaned;
            }
        }

        cur
    }

    /// `SHOVE::preShoveCleanup` — returns the cleaned line when the original
    /// had removable vertices.
    fn pre_shove_cleanup(&mut self, world: &mut World, old: &mut Line) -> Option<Line> {
        let mut orig = old.cline().clone();

        let vc_prev = orig.point_count();
        orig.simplify2(true);
        let vc_post = orig.point_count();

        let mut new = old.clone();

        if vc_prev != vc_post {
            new.clear_links();
            new.set_shape(orig);
            self.replace_line(world, old, &mut new, true, true, None);
            return Some(new);
        }

        None
    }

    // -- line stack / optimizer queue -------------------------------------------

    /// `SHOVE::pushLineStack`
    fn push_line_stack(&mut self, world: &World, l: &Line, keep_current_on_top: bool) -> bool {
        if !l.is_linked() && l.segment_count() != 0 {
            return false;
        }

        if keep_current_on_top && !self.line_stack.is_empty() {
            let idx = self.line_stack.len() - 1;
            self.line_stack.insert(idx, l.clone());
        } else {
            self.line_stack.push(l.clone());
        }

        self.prune_line_from_optimizer_queue(world, l);
        self.optimizer_queue.push(l.clone());

        true
    }

    /// `SHOVE::popLineStack`
    fn pop_line_stack(&mut self, world: &World) {
        if let Some(l) = self.line_stack.last().cloned() {
            self.prune_line_from_optimizer_queue(world, &l);
        }
        self.line_stack.pop();
    }

    /// `SHOVE::pruneLineFromOptimizerQueue`
    fn prune_line_from_optimizer_queue(&mut self, world: &World, line: &Line) -> bool {
        let mut i = 0;

        while i < self.optimizer_queue.len() {
            let mut found = false;

            for s in line.links() {
                if self.optimizer_queue[i].contains_link(*s)
                    && !matches!(world.arena().get(*s), Some(ItemData::Via(_)))
                {
                    self.optimizer_queue.remove(i);
                    found = true;
                    break;
                }
            }

            if !found {
                i += 1;
            }
        }

        true
    }

    /// `unwindLineStack( const LINKED_ITEM* )`
    fn unwind_line_stack_linked(&mut self, world: &World, seg: ItemId) {
        let is_via = matches!(world.arena().get(seg), Some(ItemData::Via(_)));

        let mut i = 0;
        while i < self.line_stack.len() {
            if self.line_stack[i].contains_link(seg) {
                // note to my future self: if we have a "tadpole" in the stack,
                // keep track of the via even if the parent line has been
                // deleted. otherwise the via will be ignored in collisions
                // with tracks on another layer.
                if self.line_stack[i].ends_with_via() && !is_via {
                    // C++ takes the *last* via link found.
                    let via_link = self.line_stack[i]
                        .links()
                        .iter()
                        .copied()
                        .rfind(|l| matches!(world.arena().get(*l), Some(ItemData::Via(_))));

                    if let Some(via) = via_link {
                        let l = &mut self.line_stack[i];
                        l.clear_links();
                        l.line_mut().clear();
                        l.link_via(via, world.arena());
                    }
                    i += 1;
                } else {
                    self.line_stack.remove(i);
                }
            } else {
                i += 1;
            }
        }

        let mut i = 0;
        while i < self.optimizer_queue.len() {
            if self.optimizer_queue[i].contains_link(seg) && !is_via {
                self.optimizer_queue.remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// `unwindLineStack( const ITEM* )` with a LINE argument.
    fn unwind_line_stack_line(&mut self, world: &World, line: &Line) {
        for link in line.links().to_vec() {
            self.unwind_line_stack_linked(world, link);
        }
    }

    /// `unwindLineStack( const ITEM* )` with an arena item.
    ///
    /// NOTE(kicad parity): the C++ `ITEM*` overload only dispatches SEGMENT/
    /// ARC (and LINE) — a VIA passed through this overload is ignored (vias
    /// reach the LINKED_ITEM overload through static dispatch elsewhere).
    fn unwind_line_stack_item(&mut self, world: &World, item: ItemId) {
        let kind = world.arena().item(item).kind();

        if kind == Kind::Segment || kind == Kind::Arc {
            self.unwind_line_stack_linked(world, item);
        }
    }

    // -- shove geometry ----------------------------------------------------------

    /// `SHOVE::checkShoveDirection` — heuristic test that the shoved line went
    /// "outwards" of the pusher.
    fn check_shove_direction(
        &self,
        world: &World,
        cur_line: &Line,
        obstacle_line: &Line,
        shoved_line: &Line,
    ) -> bool {
        let root = self.find_root_line_line(world, cur_line);

        let lone_via = cur_line.point_count() == 0 && cur_line.ends_with_via();

        let mut cp = if lone_via {
            cur_line
                .via(world.arena())
                .map(|v| v.pos())
                .unwrap_or_else(|| Vector2I::new(0, 0))
        } else {
            cur_line.cpoint(0)
        };

        // head is reversed (first vertex being the pusher — as in segment
        // endpoint dragging): take the last point as the checker instead.
        if let Some(root) = &root {
            if root.borrow().policy & SHP_REVERSED != 0 && !lone_via {
                cp = cur_line.cpoint(-1);
            }
        }

        let mut checker = PointInsideTracker::new(cp);
        checker.add_polyline(obstacle_line.cline());
        let rev = shoved_line.cline().reverse();
        checker.add_polyline(&rev);

        !checker.is_inside()
    }

    /// `SHOVE::shoveLineFromLoneVia`: push `obstacle_line` away from
    /// `cur_line`'s via by the clearance distance.
    fn shove_line_from_lone_via(
        &self,
        world: &World,
        cur_line: &Line,
        obstacle_line: &Line,
        result: &mut Line,
    ) -> bool {
        // Build a hull for cur_line's via and re-walk obstacle_line around it.
        let obstacle_line_width = obstacle_line.width();

        let Some(via) = cur_line.via(world.arena()) else {
            return false;
        };

        let via_view = ItemView::Via(via);
        let obs_view = ItemView::Line(obstacle_line);

        let mut clearance = self.get_clearance(world, &via_view, &obs_view);

        // NOTE(kicad parity): a VVIA has no hole; C++ would pass a null HOLE*
        // into GetClearance — we keep the plain clearance in that case.
        let hole_clearance = match hole_view(world, &via_view) {
            Some(h) => self.get_clearance(world, &h, &obs_view),
            None => clearance,
        };

        let layer = obstacle_line.base.layers.start();

        if hole_clearance + via.drill() / 2 > clearance + via.diameter(layer) / 2 {
            clearance = hole_clearance + via.drill() / 2 - via.diameter(layer) / 2;
        }

        let hull = via.hull(clearance, obstacle_line_width, cur_line.base.layers.start());
        let mut path_cw = ShapeLineChain::new();
        let mut path_ccw = ShapeLineChain::new();

        if !obstacle_line.walkaround(&hull, &mut path_cw, true) {
            return false;
        }

        if !obstacle_line.walkaround(&hull, &mut path_ccw, false) {
            return false;
        }

        result.set_shape(path_cw);

        if !self.check_shove_direction(world, cur_line, obstacle_line, result) {
            result.set_shape(path_ccw);
        }

        if result.cline().point_count() < 2 {
            return false;
        }

        if obstacle_line.clast_point() != result.cline().clast_point() {
            return false;
        }

        if obstacle_line.cpoint(0) != result.cline().cpoint(0) {
            return false;
        }

        if world.collide(
            self.current_node,
            &QueryHead::Line(result),
            &QueryHead::Line(cur_line),
            result.base.layers.start(),
        ) {
            return false;
        }

        true
    }

    /// `SHOVE::shoveLineToHullSet`: re-walk `obstacle_line` around the given
    /// set of hulls.
    #[allow(clippy::too_many_arguments)] // mirrors the C++ signature
    fn shove_line_to_hull_set(
        &self,
        world: &World,
        cur_line: &Line,
        obstacle_line: &Line,
        result: &mut Line,
        hulls: &[ShapeLineChain],
        permit_adjusting_start: bool,
        permit_adjusting_end: bool,
    ) -> bool {
        const ENDPOINT_ON_HULL_THRESHOLD: i32 = 1000; // c_ENDPOINT_ON_HULL_THRESHOLD
        let permit_adjusting_endpoints = permit_adjusting_start || permit_adjusting_end;

        for attempt in 0..4 {
            let invert_traversal = attempt >= 2;
            let clockwise = attempt % 2 == 1;

            let mut obs = obstacle_line.cline().clone();
            let mut l = obstacle_line.clone();
            let mut path = l.cline().clone();

            if permit_adjusting_endpoints && l.segment_count() >= 1 {
                let min_dist_p = |pref: Vector2I| -> (Vector2I, i32) {
                    let mut min_dist = i32::MAX;
                    let mut nearest_p = Vector2I::new(0, 0);

                    for i in 0..hulls.len() {
                        let hull = &hulls[if invert_traversal { hulls.len() - 1 - i } else { i }];
                        let p = hull.nearest_point(pref, true);

                        let dist = if hull.point_inside_chain(pref, 0, false) {
                            0
                        } else {
                            (p - pref).euclidean_norm()
                        };

                        if dist < ENDPOINT_ON_HULL_THRESHOLD && dist < min_dist {
                            min_dist = dist;
                            nearest_p = p;
                        }
                    }

                    (nearest_p, min_dist)
                };

                let (p0, min_dist0) = min_dist_p(l.cpoint(0));
                let (p1, min_dist1) = min_dist_p(l.clast_point());

                if min_dist1 < ENDPOINT_ON_HULL_THRESHOLD && permit_adjusting_end {
                    l.line_mut().append(p1);
                    obs = l.cline().clone();
                    path = l.cline().clone();
                }

                if min_dist0 < ENDPOINT_ON_HULL_THRESHOLD && permit_adjusting_start {
                    l.line_mut().insert(0, p0);
                    obs = l.cline().clone();
                    path = l.cline().clone();
                }
            }

            let mut fail_walk = false;

            for i in 0..hulls.len() {
                let hull = &hulls[if invert_traversal { hulls.len() - 1 - i } else { i }];

                if !l.walkaround(hull, &mut path, clockwise) {
                    fail_walk = true;
                    break;
                }

                path.simplify2(true);
                l.set_shape(path.clone());
            }

            if fail_walk {
                continue;
            }

            let mut v_first = -1;
            let mut v_last = -1;

            for i in 0..path.point_count().min(obs.point_count()) {
                if path.cpoint(i) != obs.cpoint(i) {
                    v_first = i;
                    break;
                }
            }

            let mut k = obs.point_count() - 1;
            let mut i = path.point_count() - 1;

            while i >= 0 && k >= 0 {
                if path.cpoint(i) != obs.cpoint(k) {
                    v_last = i;
                    break;
                }
                i -= 1;
                k -= 1;
            }

            if (v_first < 0 || v_last < 0) && !path.compare_geometry(&obs, false, 0) {
                continue;
            }

            if path.clast_point() != obs.clast_point() || path.cpoint(0) != obs.cpoint(0) {
                continue;
            }

            if !self.check_shove_direction(world, cur_line, obstacle_line, &l) {
                result.set_shape(l.cline().clone());
                continue;
            }

            if path.self_intersecting().is_some() {
                continue;
            }

            let colliding = world.collide(
                self.current_node,
                &QueryHead::Line(&l),
                &QueryHead::Line(cur_line),
                l.base.layers.start(),
            );

            if colliding {
                continue;
            }

            result.set_shape(l.cline().clone());

            return true;
        }

        false
    }

    /// `SHOVE::ShoveObstacleLine` (public in C++): push `obstacle_line` away
    /// from `cur_line` by the clearance distance.
    pub fn shove_obstacle_line(
        &self,
        world: &World,
        cur_line: &Line,
        obstacle_line_in: &Line,
        result: &mut Line,
    ) -> bool {
        const HULL_FAILURE_EXPANSION_FACTOR: i32 = 1000; // cHullFailureExpansionFactor
        let mut extra_hull_expansion = 0;

        let mut voe_start = false;
        let mut voe_end = false;

        if obstacle_line_in.point_count() >= 2 {
            if let Some(jt) = world.find_joint_for_line(
                self.current_node,
                obstacle_line_in.cpoint(0),
                obstacle_line_in,
            ) {
                voe_start = jt.via(world.arena()).is_some();
            }

            if let Some(jt) = world.find_joint_for_line(
                self.current_node,
                obstacle_line_in.clast_point(),
                obstacle_line_in,
            ) {
                voe_end = jt.via(world.arena()).is_some();
            }
        }

        result.clear_links();
        let via_on_end = cur_line.ends_with_via();

        let mut obstacle_line = obstacle_line_in.clone();
        let mut obs_via: Option<Via> = None;

        if obstacle_line.ends_with_via() {
            obs_via = obstacle_line_in.via(world.arena()).map(|v| v.clone_item());
            obstacle_line.remove_via();
        }

        if via_on_end
            && (!cur_line.base.layers.overlaps(&obstacle_line.base.layers)
                || cur_line.segment_count() == 0)
        {
            // Shove obstacle_line to the hull of cur_line's via.
            self.shove_line_from_lone_via(world, cur_line, &obstacle_line, result)
        } else {
            // Build a set of hulls around the segments of cur_line. Hulls are
            // at the clearance distance + obstacle_line's linewidth so that
            // when re-walking obstacle_line along the hull it will be at the
            // appropriate clearance.
            let obstacle_line_width = obstacle_line.width();
            let mut clearance = self.get_clearance(
                world,
                &ItemView::Line(cur_line),
                &ItemView::Line(&obstacle_line),
            );
            let current_line_segment_count = cur_line.segment_count();

            for attempt in 0..3 {
                let mut hulls: Vec<ShapeLineChain> =
                    Vec::with_capacity(current_line_segment_count as usize + 1);

                for i in 0..current_line_segment_count {
                    let seg = Segment::from_line(cur_line, cur_line.csegment(i));

                    // Arcs need additional clearance to ensure the hulls are
                    // always bigger than the arc.
                    // NOTE(kicad parity): like the C++, the addition
                    // accumulates (`clearance` is shared across segments and
                    // attempts).
                    if cur_line.cline().is_arc_segment(i) {
                        clearance += ARC_DEFAULT_ACCURACY_FOR_PCB;
                    }

                    let hull = seg.hull(
                        clearance + extra_hull_expansion,
                        obstacle_line_width,
                        obstacle_line.base.layers.start(),
                    );

                    hulls.push(hull);
                }

                if via_on_end {
                    let via = cur_line.via(world.arena()).expect("via_on_end");
                    let via_view = ItemView::Via(via);
                    let mut via_clearance = self.get_clearance(
                        world,
                        &via_view,
                        &ItemView::Line(&obstacle_line),
                    );

                    // NOTE(kicad parity): null-HOLE guard as in
                    // shove_line_from_lone_via.
                    let hole_clearance = match hole_view(world, &via_view) {
                        Some(h) => {
                            self.get_clearance(world, &h, &ItemView::Line(&obstacle_line))
                        }
                        None => via_clearance,
                    };

                    let layer = obstacle_line_in.base.layers.start();

                    if hole_clearance + via.drill() / 2
                        > via_clearance + via.diameter(layer) / 2
                    {
                        via_clearance =
                            hole_clearance + via.drill() / 2 - via.diameter(layer) / 2;
                    }

                    hulls.push(via.hull(via_clearance, obstacle_line_width, layer));
                }

                let permit_moving_start = attempt >= 2 && !voe_start;
                let permit_moving_end = attempt >= 2 && !voe_end;

                if self.shove_line_to_hull_set(
                    world,
                    cur_line,
                    &obstacle_line,
                    result,
                    &hulls,
                    permit_moving_start,
                    permit_moving_end,
                ) {
                    if let Some(ov) = &obs_via {
                        result.append_via(ov);
                    }

                    return true;
                }

                extra_hull_expansion += HULL_FAILURE_EXPANSION_FACTOR;
            }

            false
        }
    }

    // -- collision handlers --------------------------------------------------------

    /// `SHOVE::onCollidingSegment`
    fn on_colliding_segment(
        &mut self,
        world: &mut World,
        current: &Line,
        obstacle_seg: ItemId,
    ) -> ShoveStatus {
        let mut seg_index = 0i32;

        let mut obstacle_line = self.assemble_line(world, obstacle_seg, Some(&mut seg_index), true);
        let mut shoved_line = obstacle_line.clone();

        if obstacle_line.has_locked_segments(world.arena()) {
            return ShoveStatus::TryWalk;
        }

        let shove_ok = self.shove_obstacle_line(world, current, &obstacle_line, &mut shoved_line);

        debug_assert!(obstacle_line.base.layers.overlaps(&shoved_line.base.layers));

        if shove_ok {
            let rank = current.rank(world.arena());

            shoved_line.set_rank(rank - 1, world.arena_mut());
            shoved_line.line_mut().simplify2(true);

            self.unwind_line_stack_line(world, &obstacle_line);

            self.replace_line(world, &mut obstacle_line, &mut shoved_line, true, false, None);

            if !self.push_line_stack(world, &shoved_line, false) {
                return ShoveStatus::Incomplete;
            }

            return ShoveStatus::Ok;
        }

        ShoveStatus::Incomplete
    }

    /// `SHOVE::onCollidingArc`
    fn on_colliding_arc(
        &mut self,
        world: &mut World,
        current: &Line,
        obstacle_arc: ItemId,
    ) -> ShoveStatus {
        let mut seg_index = 0i32;
        let mut obstacle_line = self.assemble_line(world, obstacle_arc, Some(&mut seg_index), false);
        let mut shoved_line = obstacle_line.clone();

        if obstacle_line.has_locked_segments(world.arena()) {
            return ShoveStatus::TryWalk;
        }

        let shove_ok = self.shove_obstacle_line(world, current, &obstacle_line, &mut shoved_line);

        const EXTENSION_WALK_THRESHOLD: f64 = 1.0;

        let obs_len = obstacle_line.cline().length() as f64;
        let shoved_len = shoved_line.cline().length() as f64;
        let mut extension_factor = 0.0;

        if obs_len != 0.0 {
            extension_factor = shoved_len / obs_len - 1.0;
        }

        if extension_factor > EXTENSION_WALK_THRESHOLD {
            return ShoveStatus::TryWalk;
        }

        debug_assert!(obstacle_line.base.layers.overlaps(&shoved_line.base.layers));

        if shove_ok {
            let rank = current.rank(world.arena());
            shoved_line.set_rank(rank - 1, world.arena_mut());

            self.replace_line(world, &mut obstacle_line, &mut shoved_line, true, false, None);

            if !self.push_line_stack(world, &shoved_line, false) {
                return ShoveStatus::Incomplete;
            }
        }

        ShoveStatus::Ok
    }

    /// `SHOVE::onCollidingLine`
    fn on_colliding_line(
        &mut self,
        world: &mut World,
        current: &Line,
        obstacle: &mut Line,
        next_rank: i32,
    ) -> ShoveStatus {
        let mut shoved_line = obstacle.clone();

        let shove_ok = self.shove_obstacle_line(world, current, obstacle, &mut shoved_line);

        if shove_ok {
            self.replace_line(world, obstacle, &mut shoved_line, true, false, None);

            shoved_line.set_rank(next_rank, world.arena_mut());

            if !self.push_line_stack(world, &shoved_line, false) {
                return ShoveStatus::Incomplete;
            }

            return ShoveStatus::Ok;
        }

        ShoveStatus::Incomplete
    }

    /// `SHOVE::onCollidingSolid`
    fn on_colliding_solid(
        &mut self,
        world: &mut World,
        current: &mut Line,
        obstacle: ItemId,
        obstacle_info: &Obstacle,
    ) -> ShoveStatus {
        let mut walkaround_line = current.clone();

        if current.ends_with_via() {
            let via_pos = match current.via(world.arena()) {
                Some(v) => v.pos(),
                None => return ShoveStatus::Incomplete,
            };

            let Some(jt_start) = world.find_joint_for_line(self.current_node, via_pos, current)
            else {
                return ShoveStatus::Incomplete;
            };

            let via_id = jt_start
                .link_list()
                .into_iter()
                .find(|id| matches!(world.arena().item(*id), ItemData::Via(_)));

            // TODO(JE/C++) viastacks -- can aObstacle be a via?
            if let Some(via_id) = via_id {
                let obstacle_layer = world.arena().item(obstacle).base().layers.start();

                if world.collide(
                    self.current_node,
                    &QueryHead::Item(via_id),
                    &QueryHead::Item(obstacle),
                    obstacle_layer,
                ) {
                    let obstacle_rank = world.arena().item(obstacle).base().rank;
                    return self.on_colliding_via(
                        world,
                        CurrentRef::Item(obstacle),
                        via_id,
                        obstacle_info,
                        obstacle_rank - 1,
                    );
                }
            }
        }

        let cluster = Topology::new(world, self.current_node).assemble_cluster(
            obstacle,
            current.base.layers.start(),
            10.0,
            None,
        );

        let mut walkaround = Walkaround::new(world);
        walkaround.set_solids_only(false);
        walkaround.restrict_to_cluster(world, true, &cluster);
        walkaround.set_allowed_policies(&[WalkPolicy::Shortest]);
        // fixme(C++): make configurable
        walkaround.set_iteration_limit(world.settings.walkaround_iteration_limit);

        let current_rank = current.rank(world.arena());
        let mut next_rank = current_rank;

        let mut success = false;

        for attempt in 0..2 {
            if attempt == 1 || world.settings.jump_over_obstacles {
                next_rank = current_rank - 1;
            } else {
                next_rank = current_rank + 10000;
            }

            let status = walkaround.route(world, self.current_node, current);

            // fixme(C++): policies!
            if status.status[WalkPolicy::Shortest as usize] != WalkStatus::Done {
                continue;
            }

            walkaround_line =
                status.lines[WalkPolicy::Shortest as usize].clone_item(world.arena());

            walkaround_line.clear_links();
            walkaround_line.unmark(-1, world.arena_mut());
            walkaround_line.line_mut().simplify2(true);

            if walkaround_line.has_loops() {
                continue;
            }

            if !self.line_stack.is_empty() {
                let last_line = self.line_stack.first().expect("non-empty").clone();

                if world.collide(
                    self.current_node,
                    &QueryHead::Line(&last_line),
                    &QueryHead::Line(&walkaround_line),
                    last_line.base.layers.start(),
                ) {
                    let mut dummy = last_line.clone();

                    if self.shove_obstacle_line(world, &walkaround_line, &last_line, &mut dummy) {
                        success = true;
                        break;
                    }
                } else {
                    success = true;
                    break;
                }
            }
        }

        if !success {
            return ShoveStatus::Incomplete;
        }

        self.replace_line(world, current, &mut walkaround_line, true, false, None);
        walkaround_line.set_rank(next_rank, world.arena_mut());

        self.pop_line_stack(world);

        if !self.push_line_stack(world, &walkaround_line, false) {
            return ShoveStatus::Incomplete;
        }

        ShoveStatus::Ok
    }

    /// `SHOVE::onCollidingVia`: calculate the MTV for the colliding via and
    /// shove it by that distance.
    fn on_colliding_via(
        &mut self,
        world: &mut World,
        current: CurrentRef,
        obstacle_via: ItemId,
        obstacle_info: &Obstacle,
        next_rank: i32,
    ) -> ShoveStatus {
        let clearance = {
            let cur_view = match &current {
                CurrentRef::Line(l) => ItemView::Line(l),
                CurrentRef::Item(id) => world.arena().view(*id),
            };
            let via_view = world.arena().view(obstacle_via);
            self.get_clearance(world, &cur_view, &via_view)
        };

        let mut line_collision = false;
        let mut via_collision = false;
        let mut solid_collision = false;
        let mut mtv_line = Vector2I::new(0, 0);
        let mut mtv_via = Vector2I::new(0, 0);
        let mut mtv_solid = Vector2I::new(0, 0);

        match &current {
            CurrentRef::Line(current_line) => {
                let layer = current_line.base.layers.start();

                let mut vtmp = match world.arena().item(obstacle_via) {
                    ItemData::Via(v) => v.clone_item(),
                    _ => return ShoveStatus::Incomplete,
                };

                if obstacle_info.max_fanout_width > 0
                    && obstacle_info.max_fanout_width > vtmp.diameter(layer)
                {
                    vtmp.set_diameter(layer, obstacle_info.max_fanout_width);
                }

                if let (Some(vshape), Some(lshape)) =
                    (vtmp.shape(layer), ItemView::Line(current_line).shape(-1))
                {
                    line_collision = collide_shapes(
                        &vshape,
                        &lshape,
                        clearance + current_line.width() / 2,
                        None,
                        None,
                        Some(&mut mtv_line),
                    );
                }

                // Check the via if present. Via takes priority.
                if current_line.ends_with_via() {
                    if let Some(current_via) = current_line.via(world.arena()) {
                        let via_clearance = self.get_clearance(
                            world,
                            &ItemView::Via(current_via),
                            &ItemView::Via(&vtmp),
                        );

                        // NOTE(kicad parity): layer_mtv is not reset between
                        // layers, as in C++.
                        let mut layer_mtv = Vector2I::new(0, 0);

                        for via_layer in ItemView::Via(current_via)
                            .relevant_shape_layers(&ItemView::Via(&vtmp))
                        {
                            if let (Some(a), Some(b)) =
                                (current_via.shape(via_layer), vtmp.shape(via_layer))
                            {
                                via_collision |= collide_shapes(
                                    &a,
                                    &b,
                                    via_clearance,
                                    None,
                                    None,
                                    Some(&mut layer_mtv),
                                );
                            }

                            if layer_mtv.squared_euclidean_norm()
                                > mtv_via.squared_euclidean_norm()
                            {
                                mtv_via = layer_mtv;
                            }
                        }
                    }
                }
            }
            CurrentRef::Item(id) => {
                if world.arena().item(*id).kind() == Kind::Solid {
                    // TODO(JE/C++) if this case is real, handle via stacks
                    let cur_view = world.arena().view(*id);
                    let via_view = world.arena().view(obstacle_via);

                    if let (Some(a), Some(b)) = (cur_view.shape(-1), via_view.shape(-1)) {
                        solid_collision =
                            collide_shapes(&a, &b, clearance, None, None, Some(&mut mtv_solid));
                    }
                    // TODO(C++): is this possible at all? We don't shove solids.
                }
            }
        }

        // fixme(C++): we may have a sign issue in Collide(CIRCLE, LINE_CHAIN)
        let mtv = if via_collision {
            Vector2I::new(-mtv_via.x, -mtv_via.y)
        } else if line_collision {
            Vector2I::new(-mtv_line.x, -mtv_line.y)
        } else if solid_collision {
            Vector2I::new(-mtv_solid.x, -mtv_solid.y)
        } else {
            Vector2I::new(0, 0)
        };

        self.push_or_shove_via(world, obstacle_via, Vector2I::new(-mtv.x, -mtv.y), next_rank, false)
    }

    /// `SHOVE::pushOrShoveVia`: push or shove a via by at least `force` (it
    /// might be pushed slightly further to keep it from landing on an
    /// existing joint).
    fn push_or_shove_via(
        &mut self,
        world: &mut World,
        via_id: ItemId,
        force: Vector2I,
        new_rank: i32,
        dont_unwind_stack: bool,
    ) -> ShoveStatus {
        let (p0, via_layers, via_net, via_marker) = {
            let ItemData::Via(v) = world.arena().item(via_id) else {
                return ShoveStatus::Incomplete;
            };
            (v.pos(), v.base.layers, v.base.net, v.base.marker)
        };

        let jt = world.find_joint(self.current_node, p0, via_layers.start(), via_net);
        let mut p0_pushed = p0 + force;

        // nothing to do...
        if force.x == 0 && force.y == 0 {
            return ShoveStatus::Ok;
        }

        let Some(jt) = jt else {
            // weird, can't find the center-of-via joint
            return ShoveStatus::Incomplete;
        };

        let jt_links = jt.link_list();
        let jt_locked = jt.is_locked();

        if !world.settings.shove_vias || via_marker & MK_LOCKED != 0 {
            return ShoveStatus::TryWalk;
        }

        if jt_locked {
            return ShoveStatus::Incomplete;
        }

        // make sure the pushed via does not overlap with any existing joint
        loop {
            if world
                .find_joint(self.current_node, p0_pushed, via_layers.start(), via_net)
                .is_none()
            {
                break;
            }

            p0_pushed += force.resize(2);
        }

        let mut pushed_via = {
            let ItemData::Via(v) = world.arena().item(via_id) else {
                return ShoveStatus::Incomplete;
            };
            v.clone_item()
        };
        pushed_via.set_pos(p0_pushed);
        pushed_via.base.marker = via_marker;

        let mut dragged_lines: Vec<(Line, Line)> = Vec::new();

        for li in &jt_links {
            let kind = world.arena().item(*li).kind();

            if kind == Kind::Segment || kind == Kind::Arc {
                let mut seg_index = 0i32;
                let mut first = self.assemble_line(world, *li, Some(&mut seg_index), false);

                if first.has_locked_segments(world.arena()) {
                    return ShoveStatus::TryWalk;
                }

                debug_assert!(seg_index == 0 || seg_index == first.segment_count() - 1);

                if seg_index == 0 {
                    first.reverse();
                }

                let mut second = first.clone();
                second.clear_links();
                let drag_idx = second.cline().find(p0, 0);
                second.drag_corner(p0_pushed, drag_idx, false, Direction45::default());
                second.line_mut().simplify2(true);

                dragged_lines.push((first, second));
            }
        }

        pushed_via.base.rank = new_rank;

        if !dont_unwind_stack {
            self.unwind_line_stack_linked(world, via_id);
        }

        let v2 = self.replace_items_via(world, via_id, pushed_via);

        if dragged_lines.is_empty() {
            // stitching via? make sure the router won't forget about it
            let mut tmp_line = Line::new();
            tmp_line.link_via(v2, world.arena());

            if !self.push_line_stack(world, &tmp_line, false) {
                return ShoveStatus::Incomplete;
            }
        }

        for (mut first, mut second) in dragged_lines {
            if !dont_unwind_stack {
                self.unwind_line_stack_line(world, &first);
            }

            if second.segment_count() != 0 {
                second.clear_links();
                let root_entry =
                    self.replace_line(world, &mut first, &mut second, true, true, None);

                second.link_via(v2, world.arena());

                if !dont_unwind_stack {
                    self.unwind_line_stack_line(world, &second);
                }

                second.set_rank(new_rank, world.arena_mut());

                // fixme(C++): it's inelegant
                root_entry.borrow_mut().new_line = Some(second.clone());

                if !self.push_line_stack(world, &second, false) {
                    return ShoveStatus::Incomplete;
                }
            } else {
                world.remove_line(self.current_node, &mut first);
            }
        }

        ShoveStatus::Ok
    }

    /// `SHOVE::onReverseCollidingVia`
    fn on_reverse_colliding_via(
        &mut self,
        world: &mut World,
        current: &mut Line,
        obstacle_via: ItemId,
        obstacle_info: &Obstacle,
    ) -> ShoveStatus {
        let mut n = 0;

        if current.ends_with_via() {
            let mut via_collision = false;

            {
                let Some(cur_via) = current.via(world.arena()) else {
                    return ShoveStatus::Incomplete;
                };
                let obs_via_view = world.arena().view(obstacle_via);
                let clearance =
                    self.get_clearance(world, &ItemView::Via(cur_via), &obs_via_view);

                for via_layer in
                    ItemView::Via(cur_via).relevant_shape_layers(&obs_via_view)
                {
                    if let (Some(a), Some(b)) =
                        (cur_via.shape(via_layer), obs_via_view.shape(via_layer))
                    {
                        via_collision |= collide_shapes(&a, &b, clearance, None, None, None);
                    }
                }
            }

            if via_collision {
                let rank = current.rank(world.arena());
                return self.on_colliding_via(
                    world,
                    CurrentRef::Line(current),
                    obstacle_via,
                    obstacle_info,
                    rank - 1,
                );
            }
        }

        let mut cur = current.clone();
        cur.clear_links();

        let via_pos = match world.arena().item(obstacle_via) {
            ItemData::Via(v) => v.pos(),
            _ => return ShoveStatus::Incomplete,
        };

        let jt_links = world
            .find_joint_for_item(self.current_node, via_pos, obstacle_via)
            .map(|j| j.link_list());

        let mut shoved = current.clone();
        shoved.clear_links();

        cur.remove_via();
        self.unwind_line_stack_line(world, current);

        // NOTE(kicad parity): the C++ dereferences the joint without a null
        // check (would crash); we bail out instead.
        let Some(jt_links) = jt_links else {
            return ShoveStatus::Incomplete;
        };

        for li in jt_links {
            let (kind, overlaps) = {
                let item = world.arena().item(li);
                (item.kind(), item.base().layers.overlaps(&current.base.layers))
            };

            if (kind == Kind::Segment || kind == Kind::Arc) && overlaps {
                let mut head = self.assemble_line(world, li, None, false);

                let via_clone = match world.arena().item(obstacle_via) {
                    ItemData::Via(v) => v.clone_item(),
                    _ => continue,
                };
                head.append_via(&via_clone);

                let shove_ok = self.shove_obstacle_line(world, &head, &cur, &mut shoved);

                if !shove_ok {
                    return ShoveStatus::Incomplete;
                }

                cur.set_shape(shoved.cline().clone());
                n += 1;
            }
        }

        if n == 0 {
            let mut head = current.clone();
            head.line_mut().clear();

            let via_clone = match world.arena().item(obstacle_via) {
                ItemData::Via(v) => v.clone_item(),
                _ => return ShoveStatus::Incomplete,
            };
            head.append_via(&via_clone);
            head.clear_links();

            let shove_ok = self.shove_obstacle_line(world, &head, current, &mut shoved);

            if !shove_ok {
                return ShoveStatus::Incomplete;
            }

            cur.set_shape(shoved.cline().clone());
        }

        if current.ends_with_via() {
            if let Some(v) = current.via(world.arena()) {
                let vc = v.clone_item();
                shoved.append_via(&vc);
            }
        }

        let current_rank = current.rank(world.arena());
        self.unwind_line_stack_line(world, current);
        self.replace_line(world, current, &mut shoved, true, false, None);

        if !self.push_line_stack(world, &shoved, false) {
            return ShoveStatus::Incomplete;
        }

        shoved.set_rank(current_rank, world.arena_mut());

        ShoveStatus::Ok
    }

    // -- iteration loop ----------------------------------------------------------

    /// `SHOVE::fixupViaCollisions`: if the colliding item is (or is attached
    /// to) a via whose diameter is smaller than its widest connected trace,
    /// force-propagate the via instead of shoving the trace.
    fn fixup_via_collisions(
        &self,
        world: &World,
        current: &Line,
        obs: &mut Obstacle,
    ) -> bool {
        let layer = current.base.layers.start();

        let ItemHandle::World(obs_id) = obs.item else {
            return false;
        };

        // our colliding item is a via: just find the max width of the traces
        // connected to it
        if let ItemData::Via(v) = world.arena().item(obs_id) {
            let mut maxw = 0;

            if let Some(jv) = world.find_joint_for_item(self.current_node, v.pos(), obs_id) {
                for link in jv.link_list() {
                    match world.arena().item(link) {
                        ItemData::Segment(s) => maxw = maxw.max(s.width()),
                        ItemData::Arc(a) => maxw = maxw.max(a.width()),
                        _ => {}
                    }
                }
            }

            obs.max_fanout_width = 0;

            if maxw > 0 && maxw >= v.diameter(layer) {
                obs.max_fanout_width = maxw + 1;
                return true;
            }

            return false;
        }

        // our colliding item is a segment: check if it has a via on either end
        let ItemData::Segment(s) = world.arena().item(obs_id) else {
            return false;
        };

        let sl = s.base.layers.start();
        let (sa, sb, sw) = (s.seg().a, s.seg().b, s.width());

        let via_a = world
            .find_joint_for_item(self.current_node, sa, obs_id)
            .and_then(|j| j.via(world.arena()));
        let via_b = world
            .find_joint_for_item(self.current_node, sb, obs_id)
            .and_then(|j| j.via(world.arena()));

        for v_id in [via_a, via_b].into_iter().flatten() {
            let vtest = {
                let ItemData::Via(v) = world.arena().item(v_id) else { continue };

                // via diameter is larger than the segment width - cool, the
                // force propagation algo will be able to deal with it
                if v.diameter(sl) > sw {
                    continue;
                }

                // enlarge the via to the width of the segment
                let mut vtest = v.clone_item();
                vtest.set_diameter(sl, sw);
                vtest
            };

            if world.collide(
                self.current_node,
                &QueryHead::Via(&vtest),
                &QueryHead::Line(current),
                current.base.layers.start(),
            ) {
                // if colliding, drop the segment in the shove iteration loop
                // and force-propagate the via instead
                obs.item = ItemHandle::World(v_id);
                obs.max_fanout_width = sw + 1;
                return true;
            }
        }

        false
    }

    /// `SHOVE::patchTadpoleVia`.
    ///
    /// NOTE(kicad parity): always returns false, as in C++ (the return value
    /// is unused; the side effect is `current.LinkVia`).
    fn patch_tadpole_via(&self, world: &World, current: &mut Line) -> bool {
        if current.cline().point_count() < 1 {
            return false;
        }

        let via_end = match world.find_joint_for_line(
            self.current_node,
            current.cline().clast_point(),
            current,
        ) {
            Some(jt) => jt.via(world.arena()),
            None => return false,
        };

        let Some(via_end) = via_end else {
            return false;
        };

        let colliding = world
            .check_colliding(self.current_node, &QueryHead::Item(via_end), ANY_T)
            .is_some();

        if !current.ends_with_via() && colliding {
            current.link_via(via_end, world.arena());
        }

        false
    }

    /// `SHOVE::shoveIteration`: resolve the next collision.
    fn shove_iteration(&mut self, world: &mut World, _iter: i32) -> ShoveStatus {
        let mut current_line = self.line_stack.last().expect("line stack non-empty").clone();
        let mut st = ShoveStatus::Null;

        let mut nearest: Option<Obstacle> = None;

        {
            let history = &self.root_line_history;
            let default_policy = self.default_policy;
            let arena = world.arena();

            let filter = |id: ItemId| -> bool {
                let mut rv = true;
                let kind = arena.item(id).kind().mask();

                if kind & (SEGMENT_T | crate::pns_item::ARC_T | VIA_T | SOLID_T | HOLE_T) != 0 {
                    // NOTE(kicad parity): C++ static_casts SOLID/HOLE to
                    // LINKED_ITEM and reads garbage uids — the map lookup
                    // never hits for them; uid_of returns None likewise.
                    let ent = arena.uid_of(id).and_then(|u| history.get(&u));

                    if ent.is_none() && default_policy & SHP_IGNORE != 0 {
                        rv = false;
                    }

                    if let Some(ent) = ent {
                        if ent.borrow().policy & SHP_IGNORE != 0 {
                            rv = false;
                        }
                    }
                } else if default_policy & SHP_IGNORE != 0 {
                    rv = false;
                }

                rv
            };

            // NOTE(kicad parity): the search order tries SOLID, VIA, SEGMENT
            // and HOLE kind masks; ARC_T is *not* in the list (arcs are only
            // reached through the reverse-collision path) — as in C++.
            for search_order in [SOLID_T, VIA_T, SEGMENT_T, HOLE_T] {
                let opts = CollisionSearchOptions {
                    kind_mask: search_order,
                    filter: Some(&filter),
                    ..Default::default()
                };

                nearest = world.nearest_obstacle(self.current_node, &current_line, &opts);

                if nearest.is_some() {
                    break;
                }
            }
        }

        let Some(mut nearest) = nearest else {
            // no nearest item
            self.line_stack.pop();
            return ShoveStatus::Ok;
        };

        let _via_fixup = self.fixup_via_collisions(world, &current_line, &mut nearest);

        let ItemHandle::World(ni) = nearest.item else {
            return ShoveStatus::Incomplete;
        };

        self.unwind_line_stack_item(world, ni);

        let ni_kind = world.arena().item(ni).kind();
        let ni_rank = world.arena().item(ni).base().rank;
        let cur_rank = current_line.rank(world.arena());

        if ni_kind != Kind::Solid && ni_rank >= 0 && ni_rank > cur_rank {
            // Collision with a higher-ranking object (i.e. one that we've
            // already shoved)
            match ni_kind {
                Kind::Via => {
                    self.patch_tadpole_via(world, &mut current_line);

                    // TODO(JE/C++) viastacks -- via-via collisions here?
                    let mut head_via_collides = false;

                    if current_line.ends_with_via() {
                        let ni_layer = world.arena().item(ni).base().layers.start();

                        if let Some(cur_via) = current_line.via(world.arena()) {
                            head_via_collides = world.collide(
                                self.current_node,
                                &QueryHead::Item(ni),
                                &QueryHead::Via(cur_via),
                                ni_layer,
                            );
                        }
                    }

                    if head_via_collides {
                        st = self.on_colliding_via(
                            world,
                            CurrentRef::Line(&current_line),
                            ni,
                            &nearest,
                            ni_rank + 1,
                        );
                    } else {
                        st = self.on_reverse_colliding_via(
                            world,
                            &mut current_line,
                            ni,
                            &nearest,
                        );
                    }
                }

                Kind::Segment => {
                    let mut rev_line = self.assemble_line(world, ni, None, false);

                    self.pop_line_stack(world);
                    self.unwind_line_stack_line(world, &rev_line);
                    self.patch_tadpole_via(world, &mut current_line);

                    let mut head_via_collides = false;

                    if current_line.ends_with_via() {
                        if let Some(cur_via) = current_line.via(world.arena()) {
                            head_via_collides = world.collide(
                                self.current_node,
                                &QueryHead::Via(cur_via),
                                &QueryHead::Item(ni),
                                current_line.base.layers.start(),
                            );
                        }
                    }

                    if head_via_collides {
                        let vh = current_line.via(world.arena()).map(|v| ViaHandle {
                            valid: true,
                            pos: v.pos(),
                            layers: v.base.layers,
                            net: v.base.net,
                        });

                        let rvia =
                            vh.and_then(|h| world.find_via_by_handle(self.current_node, &h));

                        match rvia {
                            None => st = ShoveStatus::Incomplete,
                            Some(rvia) => {
                                let rev_rank = rev_line.rank(world.arena());
                                st = self.on_colliding_via(
                                    world,
                                    CurrentRef::Line(&rev_line),
                                    rvia,
                                    &nearest,
                                    rev_rank + 1,
                                );
                            }
                        }
                    } else {
                        let rev_rank = rev_line.rank(world.arena());
                        st = self.on_colliding_line(
                            world,
                            &rev_line,
                            &mut current_line,
                            rev_rank + 1,
                        );
                    }

                    if !self.push_line_stack(world, &rev_line, false) {
                        return ShoveStatus::Incomplete;
                    }

                    // NOTE(kicad parity): rev_line is pushed as-is; the
                    // C++ stack copy shares the same LINKED_ITEMs.
                    let _ = &mut rev_line;
                }

                Kind::Arc => {
                    // TODO(snh/C++): Handle Arc shove separate from track
                    let rev_line = self.assemble_line(world, ni, None, false);

                    self.pop_line_stack(world);
                    let rev_rank = rev_line.rank(world.arena());
                    st = self.on_colliding_line(
                        world,
                        &rev_line,
                        &mut current_line,
                        rev_rank - 1,
                    );

                    if !self.push_line_stack(world, &rev_line, false) {
                        return ShoveStatus::Incomplete;
                    }
                }

                _ => {
                    debug_assert!(false);
                }
            }
        } else {
            // Collision with a lower-ranking object or a solid
            match ni_kind {
                Kind::Segment => {
                    st = self.on_colliding_segment(world, &current_line, ni);

                    if st == ShoveStatus::TryWalk {
                        st = self.on_colliding_solid(world, &mut current_line, ni, &nearest);
                    }
                }

                // TODO(snh/C++): Customize Arc collide
                Kind::Arc => {
                    st = self.on_colliding_arc(world, &current_line, ni);

                    if st == ShoveStatus::TryWalk {
                        st = self.on_colliding_solid(world, &mut current_line, ni, &nearest);
                    }
                }

                Kind::Via => {
                    st = self.on_colliding_via(
                        world,
                        CurrentRef::Line(&current_line),
                        ni,
                        &nearest,
                        cur_rank - 1,
                    );

                    if st == ShoveStatus::TryWalk {
                        st = self.on_colliding_solid(world, &mut current_line, ni, &nearest);
                    }
                }

                Kind::Hole | Kind::Solid => {
                    st = self.on_colliding_solid(world, &mut current_line, ni, &nearest);
                }

                _ => {}
            }
        }

        st
    }

    /// `SHOVE::shoveMainLoop`: resolve collisions. Each iteration pushes the
    /// next colliding object out of the way; iterations continue as long as
    /// they propagate further collisions, or until the time/iteration limit.
    fn shove_main_loop(&mut self, world: &mut World) -> ShoveStatus {
        let mut st = ShoveStatus::Ok;

        self.affected_area = None;

        let iter_limit = world.settings.shove_iteration_limit;
        let mut time_limit = TimeLimit::new(world.settings.shove_time_limit as i32);

        self.iter = 0;

        time_limit.restart();

        // NOTE(kicad parity): the C++ pushes a proxy LINE for `m_draggedVia`
        // here, but `m_draggedVia` is never assigned in master — dead code.

        while !self.line_stack.is_empty() {
            st = self.shove_iteration(world, self.iter);

            self.iter += 1;

            if st == ShoveStatus::Incomplete || time_limit.expired() || self.iter >= iter_limit {
                st = ShoveStatus::Incomplete;
                break;
            }
        }

        st
    }

    /// `SHOVE::totalAffectedArea`
    fn total_affected_area(&self) -> Option<Box2I> {
        let mut area = self.node_stack.last().and_then(|t| t.affected_area);

        match (&mut area, &self.affected_area) {
            (Some(a), Some(b)) => {
                a.merge(b);
            }
            (None, b) => area = *b,
            _ => {}
        }

        area
    }

    /// `SHOVE::runOptimizer` — the post-shove OPTIMIZER pass.
    ///
    /// Drains/optimizes `m_optimizerQueue` against the current node, exactly
    /// as C++: effort flags chosen by the routing settings' optimizer effort,
    /// `LIMIT_CORNER_COUNT` always set, `RESTRICT_AREA` to the total affected
    /// area (inflated by max line width), `SMART_PADS` in 45-degree modes.
    /// Each non-head, non-`SHP_DONT_OPTIMIZE` queue line is optimized against
    /// its pre-shove root line and re-installed via `replaceLine`.
    ///
    /// NOTE(kicad parity): the C++ intersects the area with
    /// `VisibleViewArea()` (a UI concept). With no UI there is no visible-area
    /// clip — the affected area is used as-is. The visible area is "infinite"
    /// in headless use, so the intersection is a no-op anyway.
    fn run_optimizer(&mut self, world: &mut World) {
        use crate::pns_optimizer::{
            Optimizer, LIMIT_CORNER_COUNT, MERGE_OBTUSE, MERGE_SEGMENTS, SMART_PADS,
        };

        let node = self.current_node;
        let mut opt_flags = 0;
        let n_passes;

        let effort = world.settings.optimizer_effort;

        let mut area = self.total_affected_area();

        let mut max_width = 0;
        for line in &self.optimizer_queue {
            max_width = std::cmp::max(line.width(), max_width);
        }

        if let Some(a) = &mut area {
            a.inflate(max_width);
            // NOTE(kicad parity): no VisibleViewArea() clip (headless).
        }

        match effort {
            crate::pns_routing_settings::OptimizationEffort::Low => {
                opt_flags |= MERGE_OBTUSE;
                n_passes = 1;
            }
            crate::pns_routing_settings::OptimizationEffort::Medium => {
                opt_flags |= MERGE_SEGMENTS;
                n_passes = 2;
            }
            crate::pns_routing_settings::OptimizationEffort::Full => {
                opt_flags = MERGE_SEGMENTS;
                n_passes = 2;
            }
        }

        opt_flags |= LIMIT_CORNER_COUNT;

        let corner_mode = world.settings.corner_mode;
        let is_45 = corner_mode == crate::direction45::CornerMode::Mitered45
            || corner_mode == crate::direction45::CornerMode::Rounded45;

        if world.settings.smart_pads && is_45 {
            opt_flags |= SMART_PADS;
        }

        let effort_level = opt_flags & !self.opt_flag_disable_mask;

        for _pass in 0..n_passes {
            self.optimizer_queue.reverse();

            for i in 0..self.optimizer_queue.len() {
                // Resolve the root line (pre-shove) and skip head /
                // do-not-optimize lines.
                let mut line_to_opt = self.optimizer_queue[i].clone_item(world.arena());

                let root_entry = self.find_root_line_line(world, &line_to_opt);
                let mut root_line: Option<Line> = None;

                if let Some(entry) = &root_entry {
                    let e = entry.borrow();

                    if e.policy & SHP_DONT_OPTIMIZE != 0 {
                        continue;
                    }
                    if e.is_head {
                        continue;
                    }

                    root_line = e.root_line.as_ref().map(|l| l.clone_item(world.arena()));
                }

                let (changed, mut optimized) = {
                    let mut optimizer = Optimizer::new(world, node);
                    optimizer.set_effort_level(effort_level);
                    optimizer.set_collision_mask(ANY_T);

                    if let Some(a) = area {
                        optimizer.set_restrict_area(a, false);
                    }

                    optimizer.optimize(&line_to_opt, root_line.as_ref())
                };

                if changed {
                    self.replace_line(
                        world,
                        &mut line_to_opt,
                        &mut optimized,
                        false,
                        false,
                        Some(node),
                    );
                    // keep links in the queued line up to date
                    self.optimizer_queue[i] = optimized;
                }
            }
        }
    }

    // -- springback stack --------------------------------------------------------

    /// `SHOVE::reduceSpringback`: pops NODE stackframes which no longer
    /// collide with the head set.
    fn reduce_springback(&mut self, world: &mut World, head_set: &[HeadSetEntry]) -> NodeId {
        while self.node_stack.len() > 1 {
            let (tag_node, tag_locked) = {
                let tag = self.node_stack.last().expect("non-empty");
                (tag.node, tag.locked)
            };

            // Prevent the springback algo from erasing NODEs that might
            // contain items used by the ROUTER_TOOL/LINE_PLACER.
            if Some(tag_node) == self.springback_do_not_touch_node {
                break;
            }

            let mut colliding = false;

            for entry in head_set {
                let obs = match entry {
                    HeadSetEntry::Via(v) => {
                        world.check_colliding(tag_node, &QueryHead::Via(v), ANY_T)
                    }
                    HeadSetEntry::Line(l) => {
                        world.check_colliding(tag_node, &QueryHead::Line(l), ANY_T)
                    }
                };

                if obs.is_some() {
                    colliding = true;
                    break;
                }
            }

            if !colliding && !tag_locked {
                self.prune_root_lines(world, tag_node);
                world.destroy_branch(tag_node);
                self.node_stack.pop();
            } else {
                break;
            }
        }

        if self.node_stack.is_empty() {
            return self.root;
        }

        let dragged: Vec<ViaHandle> =
            self.node_stack.last().expect("non-empty").dragged_vias.clone();

        for (i, vh) in dragged.iter().enumerate() {
            if vh.valid && i < self.head_lines.len() {
                self.head_lines[i].prev_via = Some(*vh);
                self.head_lines[i].the_via = Some(*vh);
                self.head_lines[i].geometry_modified = true;
            }
        }

        self.node_stack.last().expect("non-empty").node
    }

    /// `SHOVE::pushSpringback`: push the current NODE onto the stack. The
    /// dragged vias are recorded *before* the push (restored if the
    /// stackframe is popped).
    fn push_springback(&mut self, node: NodeId, affected_area: Option<Box2I>) -> bool {
        let prev_area = self.node_stack.last().and_then(|t| t.affected_area);

        let mut dragged_vias = vec![ViaHandle::default(); self.head_lines.len()];

        for (n, head) in self.head_lines.iter().enumerate() {
            if let Some(vh) = head.the_via {
                dragged_vias[n] = vh;
            }
        }

        let area = match (prev_area, affected_area) {
            (Some(mut p), Some(a)) => {
                p.merge(&a);
                Some(p)
            }
            (None, Some(a)) => Some(a),
            (p, None) => p,
        };

        let seq = self.node_stack.last().map(|t| t.seq + 1).unwrap_or(1);

        self.node_stack.push(SpringbackTag {
            dragged_vias,
            node,
            affected_area: area,
            seq,
            locked: false,
        });

        true
    }

    // -- head reconstruction -------------------------------------------------------

    /// `SHOVE::reconstructHeads`
    fn reconstruct_heads(&mut self, world: &World, _shove_failed: bool) {
        for hi in 0..self.head_lines.len() {
            if self.head_lines[hi].orig_head.is_some() {
                let root_entry = {
                    let orig = self.head_lines[hi].orig_head.as_ref().expect("checked");
                    self.find_root_line_line(world, orig)
                };

                debug_assert!(root_entry.is_some(), "head without root entry");

                if let Some(root_entry) = root_entry {
                    let re = root_entry.borrow();

                    if let Some(new_line) = &re.new_line {
                        let geometry_modified = match &re.root_line {
                            Some(root) => {
                                !new_line.cline().compare_geometry(root.cline(), false, 0)
                            }
                            None => true,
                        };

                        self.head_lines[hi].new_head = Some(new_line.clone());
                        self.head_lines[hi].geometry_modified = geometry_modified;
                    }
                }
            } else {
                let root_entry = self.head_lines[hi]
                    .dragged_via
                    .and_then(|d| self.find_root_line_item(world, d));

                // NOTE(kicad parity): C++ dereferences rootEntry blindly.
                if let Some(root_entry) = root_entry {
                    let re = root_entry.borrow();

                    if let Some(nv) = re.new_via {
                        self.head_lines[hi].geometry_modified = true;

                        if let ItemData::Via(v) = world.arena().item(nv) {
                            self.head_lines[hi].the_via = Some(v.make_handle());
                        }
                    } else if let Some(ov) = re.old_via {
                        if let ItemData::Via(v) = world.arena().item(ov) {
                            self.head_lines[hi].the_via = Some(v.make_handle());
                        }
                    }
                }
            }

            self.heads_modified |= self.head_lines[hi].geometry_modified;
        }
    }

    /// `SHOVE::removeHeads`
    fn remove_heads(&mut self, world: &mut World) {
        let (_removed, added) = world.get_updated_items(self.current_node);

        for id in added {
            if !world.arena().contains(id) {
                continue;
            }

            let is_head = world
                .arena()
                .uid_of(id)
                .and_then(|u| self.root_line_history.get(&u))
                .map(|e| e.borrow().is_head)
                .unwrap_or(false);

            if is_head {
                world.remove_item(self.current_node, id);
            }
        }
    }

    // -- Run ------------------------------------------------------------------------

    /// `SHOVE::Run` — the "new algo" multi-head entry point.
    pub fn run(&mut self, world: &mut World) -> ShoveStatus {
        let mut st = ShoveStatus::Ok;

        self.multi_line_mode = false;
        let mut current_head_id = 0;
        let _total_heads = self.head_lines.len();

        self.heads_modified = false;
        self.line_stack.clear();
        self.optimizer_queue.clear();

        let mut head_set: Vec<HeadSetEntry> = Vec::new();

        for l in &self.head_lines {
            if let Some(vh) = &l.the_via {
                let real = world.find_via_by_handle(self.current_node, vh);
                debug_assert!(real.is_some(), "head via not found in current node");

                if let Some(rid) = real {
                    if let ItemData::Via(v) = world.arena().item(rid) {
                        head_set.push(HeadSetEntry::Via(v.clone_item()));
                    }
                }
            } else if let Some(h) = &l.orig_head {
                head_set.push(HeadSetEntry::Line(h.clone_item(world.arena())));
            }
        }

        // Pop NODEs containing previous shoves which are no longer necessary
        let parent = self.reduce_springback(world, &head_set);
        self.current_node = world.branch(parent);
        world.clear_ranks(self.current_node, World::DEFAULT_MARKER_MASK);

        // Push each head to its new location
        for hi in 0..self.head_lines.len() {
            world.clear_ranks(self.current_node, World::DEFAULT_MARKER_MASK);

            if let Some(the_via) = self.head_lines[hi].the_via {
                let Some(via_to_drag) = world.find_via_by_handle(self.current_node, &the_via)
                else {
                    st = ShoveStatus::Incomplete;
                    break;
                };

                let via_root = self.touch_root_line_item(world, via_to_drag);
                via_root.borrow_mut().old_via = Some(via_to_drag);
                self.head_lines[hi].dragged_via = Some(via_to_drag);

                let pos = match world.arena().item(via_to_drag) {
                    ItemData::Via(v) => v.pos(),
                    _ => Vector2I::new(0, 0),
                };

                st = self.push_or_shove_via(
                    world,
                    via_to_drag,
                    self.head_lines[hi].via_new_pos - pos,
                    0,
                    true,
                );

                if st != ShoveStatus::Ok {
                    break;
                }
            } else {
                let mut orig_head = self.head_lines[hi]
                    .orig_head
                    .take()
                    .expect("head entry without line or via");

                debug_assert!(orig_head.link_count() == 0);
                world.add_line(self.current_node, &mut orig_head, true);

                let mut head = orig_head.clone();

                // empty head? nothing to shove...
                if head.segment_count() == 0 && !head.ends_with_via() {
                    self.head_lines[hi].orig_head = Some(orig_head);
                    st = ShoveStatus::Incomplete;
                    break;
                }

                current_head_id += 1;
                let _ = current_head_id;
                let policy = self.head_lines[hi].policy;

                if policy & SHP_DONT_LOCK_ENDPOINTS == 0 {
                    if head.point_count() > 0 {
                        world.lock_joint_line(self.current_node, head.cpoint(0), &head, true);
                    }

                    if !head.ends_with_via() {
                        world.lock_joint_line(
                            self.current_node,
                            head.clast_point(),
                            &head,
                            true,
                        );
                    }
                }

                // SetShovePolicy( head, policy )
                {
                    let rl = self.touch_root_line_line(world, &head);
                    rl.borrow_mut().policy = policy;
                }

                head.set_rank(100000, world.arena_mut());

                if head.ends_with_via() {
                    let mut head_via = head
                        .via(world.arena())
                        .map(|v| v.clone_item())
                        .expect("ends_with_via");
                    head_via.base.rank = 100000;

                    let vid = world.add_via(self.current_node, head_via);
                    orig_head.link_via(vid, world.arena());
                    head.link_via(vid, world.arena());
                }

                let head_root = self.touch_root_line_line(world, &orig_head);
                {
                    let mut hr = head_root.borrow_mut();
                    hr.is_head = true;
                    hr.root_line = Some(orig_head.clone_item(world.arena()));
                    hr.policy = policy;
                }

                if orig_head.ends_with_via() {
                    if let Some(LineVia::Linked(vid)) = orig_head.line_via() {
                        if let Some(uid) = world.arena().uid_of(*vid) {
                            self.root_line_history.insert(uid, head_root.clone());
                        }
                    }
                }

                let pushed = self.push_line_stack(world, &head, false);
                self.head_lines[hi].orig_head = Some(orig_head);

                if !pushed {
                    st = ShoveStatus::Incomplete;
                    break;
                }
            }

            st = self.shove_main_loop(world);

            if st != ShoveStatus::Ok {
                break;
            }
        }

        if st == ShoveStatus::Ok {
            self.run_optimizer(world);
            self.reconstruct_heads(world, false);
            self.remove_heads(world);

            // this must be called after reconstructHeads as it requires
            // up-to-date via handles
            self.push_springback(self.current_node, self.affected_area);
        } else {
            for hi in 0..self.head_lines.len() {
                if let Some(prev) = self.head_lines[hi].prev_via {
                    // fail: restore the via to its previous position
                    self.head_lines[hi].the_via = Some(prev);
                    self.head_lines[hi].geometry_modified = true;
                    self.heads_modified = true;
                }
            }

            // The NODE's destruction invalidates all linked items in the
            // LINEs stored in the stack/queue. Erase them first.
            self.line_stack.clear();
            self.optimizer_queue.clear();

            self.prune_root_lines(world, self.current_node);

            world.destroy_branch(self.current_node);
            self.current_node = parent;
        }

        st
    }
}
