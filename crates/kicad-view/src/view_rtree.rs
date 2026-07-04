//! Port of `include/view/view_rtree.h` (`KIGFX::VIEW_RTREE`) over a faithful
//! port of the superliminal `RTree` template it wraps in 9.0.2
//! (`thirdparty/rtree/geometry/rtree.h`, `RTree<VIEW_ITEM*, int, 2,
//! double>`, MAXNODES = 8, MINNODES = 4, spherical volumes).
//!
//! NOTE(kicad parity): the *traversal order* of `Search()` is
//! draw-order-visible — the Cairo canvas inherits line-width parity state
//! (`m_lineWidthIsOdd`) across items on a layer, so pixel-exact rendering
//! requires reproducing the C++ tree structure (insertion algorithm,
//! quadratic split, DFS query order) exactly, not just the query results.
//! Volume math runs in ELEMTYPEREAL = double over int keys — at PCB
//! nanometre coordinates i32 areas would overflow, which is why the C++
//! instantiates the double variant.

use kicad_math::Box2I;

use crate::view::ViewItemHandle;

const MAXNODES: usize = 8;
const MINNODES: usize = 4;

/// `UNIT_SPHERE_VOLUMES[2]` — the C++ table stores the float literal
/// 3.141593f, which is *not* f32::consts::PI-rounded; keep the exact value.
#[allow(clippy::approx_constant)]
const UNIT_SPHERE_VOLUME: f64 = 3.141_593_f32 as f64;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    min: [i32; 2],
    max: [i32; 2],
}

impl Rect {
    fn init() -> Rect {
        Rect { min: [0; 2], max: [0; 2] }
    }
}

/// `CombineRect`.
fn combine_rect(a: &Rect, b: &Rect) -> Rect {
    Rect {
        min: [a.min[0].min(b.min[0]), a.min[1].min(b.min[1])],
        max: [a.max[0].max(b.max[0]), a.max[1].max(b.max[1])],
    }
}

/// `Overlap` (inclusive).
fn overlap(a: &Rect, b: &Rect) -> bool {
    for i in 0..2 {
        if a.min[i] > b.max[i] || b.min[i] > a.max[i] {
            return false;
        }
    }
    true
}

/// `RectSphericalVolume` (RTREE_USE_SPHERICAL_VOLUME is defined).
fn calc_rect_volume(r: &Rect) -> f64 {
    let mut sum_of_squares = 0.0f64;
    for i in 0..2 {
        // The C++ multiplies by the float literal 0.5f after converting the
        // extents to double; keep the same arithmetic.
        let half_extent = (f64::from(r.max[i]) - f64::from(r.min[i])) * 0.5;
        sum_of_squares += half_extent * half_extent;
    }
    sum_of_squares * UNIT_SPHERE_VOLUME
}

#[derive(Clone, Copy)]
enum Child {
    Node(usize),
    Data(ViewItemHandle),
}

#[derive(Clone, Copy)]
struct Branch {
    rect: Rect,
    child: Child,
}

struct Node {
    /// Leaf is zero, others positive.
    level: i32,
    branches: Vec<Branch>,
}

impl Node {
    fn new(level: i32) -> Node {
        Node { level, branches: Vec::with_capacity(MAXNODES + 1) }
    }

    fn is_internal(&self) -> bool {
        self.level > 0
    }
}

/// `RTree<VIEW_ITEM*, int, 2, double>`.
struct RTreeImpl {
    nodes: Vec<Node>,
    root: usize,
    count: usize,
}

/// `PartitionVars`.
struct PartitionVars {
    partition: [i32; MAXNODES + 1],
    taken: [bool; MAXNODES + 1],
    count: [usize; 2],
    cover: [Rect; 2],
    area: [f64; 2],
    branch_buf: Vec<Branch>,
    total: usize,
    min_fill: usize,
    cover_split_area: f64,
}

impl RTreeImpl {
    fn new() -> RTreeImpl {
        let mut t = RTreeImpl { nodes: Vec::new(), root: 0, count: 0 };
        t.root = t.alloc_node(0);
        t
    }

    fn alloc_node(&mut self, level: i32) -> usize {
        self.nodes.push(Node::new(level));
        self.nodes.len() - 1
    }

    /// `Insert`.
    fn insert(&mut self, rect: Rect, data: ViewItemHandle) {
        self.insert_rect(&rect, data, 0);
        self.count += 1;
    }

    /// `InsertRect` — handles root split.
    fn insert_rect(&mut self, rect: &Rect, data: ViewItemHandle, level: i32) {
        if let Some(new_node) = self.insert_rect_rec(*rect, data, self.root, level) {
            // Root split: grow tree taller and new root.
            let old_root = self.root;
            let new_root = self.alloc_node(self.nodes[old_root].level + 1);

            let b0 = Branch {
                rect: self.node_cover(old_root),
                child: Child::Node(old_root),
            };
            self.add_branch_no_split(new_root, b0);

            let b1 = Branch {
                rect: self.node_cover(new_node),
                child: Child::Node(new_node),
            };
            self.add_branch_no_split(new_root, b1);

            self.root = new_root;
        }
    }

    /// `InsertRectRec`. Returns the new (split-off) node, if a split
    /// propagated up.
    fn insert_rect_rec(
        &mut self,
        rect: Rect,
        data: ViewItemHandle,
        node: usize,
        level: i32,
    ) -> Option<usize> {
        if self.nodes[node].level > level {
            // Still above level for insertion, go down tree recursively.
            let index = self.pick_branch(&rect, node);
            let Child::Node(child) = self.nodes[node].branches[index].child else {
                unreachable!("internal node branch must point at a node");
            };

            match self.insert_rect_rec(rect, data, child, level) {
                None => {
                    // Child was not split.
                    let cur = self.nodes[node].branches[index].rect;
                    self.nodes[node].branches[index].rect = combine_rect(&rect, &cur);
                    None
                }
                Some(other_node) => {
                    // Child was split.
                    self.nodes[node].branches[index].rect = self.node_cover(child);
                    let branch = Branch {
                        rect: self.node_cover(other_node),
                        child: Child::Node(other_node),
                    };
                    self.add_branch(node, branch)
                }
            }
        } else {
            // Reached level for insertion. Add rect, split if necessary.
            let branch = Branch { rect, child: Child::Data(data) };
            self.add_branch(node, branch)
        }
    }

    fn add_branch_no_split(&mut self, node: usize, branch: Branch) {
        debug_assert!(self.nodes[node].branches.len() < MAXNODES);
        self.nodes[node].branches.push(branch);
    }

    /// `AddBranch`: returns the new node if a split was necessary.
    fn add_branch(&mut self, node: usize, branch: Branch) -> Option<usize> {
        if self.nodes[node].branches.len() < MAXNODES {
            self.nodes[node].branches.push(branch);
            None
        } else {
            Some(self.split_node(node, branch))
        }
    }

    /// `NodeCover`.
    fn node_cover(&self, node: usize) -> Rect {
        let n = &self.nodes[node];
        let mut rect = Rect::init();
        for (index, b) in n.branches.iter().enumerate() {
            if index == 0 {
                rect = b.rect;
            } else {
                rect = combine_rect(&rect, &b.rect);
            }
        }
        rect
    }

    /// `PickBranch` — least volume increase, ties by smaller volume.
    fn pick_branch(&self, rect: &Rect, node: usize) -> usize {
        let n = &self.nodes[node];
        let mut first_time = true;
        let mut best_incr = -1.0f64;
        let mut best_area = 0.0f64;
        let mut best = 0usize;

        for (index, b) in n.branches.iter().enumerate() {
            let cur_rect = &b.rect;
            let area = calc_rect_volume(cur_rect);
            let temp_rect = combine_rect(rect, cur_rect);
            let increase = calc_rect_volume(&temp_rect) - area;

            if increase < best_incr || first_time {
                best = index;
                best_area = area;
                best_incr = increase;
                first_time = false;
            } else if increase == best_incr && area < best_area {
                best = index;
                best_area = area;
                best_incr = increase;
            }
        }

        best
    }

    /// `SplitNode` (`GetBranches` + `ChoosePartition` + `LoadNodes`).
    fn split_node(&mut self, node: usize, branch: Branch) -> usize {
        let level = self.nodes[node].level;

        // GetBranches: load the branch buffer.
        let mut branch_buf: Vec<Branch> = self.nodes[node].branches.clone();
        branch_buf.push(branch);
        debug_assert_eq!(branch_buf.len(), MAXNODES + 1);

        let mut cover_split = branch_buf[0].rect;
        for b in &branch_buf[1..] {
            cover_split = combine_rect(&cover_split, &b.rect);
        }
        let cover_split_area = calc_rect_volume(&cover_split);

        // InitNode( a_node )
        self.nodes[node].branches.clear();

        let mut par_vars = PartitionVars {
            partition: [-1; MAXNODES + 1],
            taken: [false; MAXNODES + 1],
            count: [0, 0],
            cover: [Rect::init(), Rect::init()],
            area: [0.0, 0.0],
            branch_buf,
            total: MAXNODES + 1,
            min_fill: MINNODES,
            cover_split_area,
        };

        choose_partition(&mut par_vars, MINNODES);

        let new_node = self.alloc_node(level);

        // LoadNodes.
        for index in 0..par_vars.total {
            debug_assert!(par_vars.partition[index] == 0 || par_vars.partition[index] == 1);
            let target = if par_vars.partition[index] == 0 { node } else { new_node };
            // AddBranch never splits here (each group <= MAXNODES).
            self.add_branch_no_split(target, par_vars.branch_buf[index]);
        }

        debug_assert_eq!(
            self.nodes[node].branches.len() + self.nodes[new_node].branches.len(),
            par_vars.total
        );

        new_node
    }

    /// `Search` — DFS in branch order; the visitor returns `false` to stop.
    fn search<F: FnMut(ViewItemHandle) -> bool>(
        &self,
        node: usize,
        rect: &Rect,
        visitor: &mut F,
    ) -> bool {
        let n = &self.nodes[node];

        if n.is_internal() {
            for b in &n.branches {
                if overlap(rect, &b.rect) {
                    let Child::Node(child) = b.child else { unreachable!() };
                    if !self.search(child, rect, visitor) {
                        return false;
                    }
                }
            }
        } else {
            for b in &n.branches {
                if overlap(rect, &b.rect) {
                    let Child::Data(handle) = b.child else { unreachable!() };
                    if !visitor(handle) {
                        return false;
                    }
                }
            }
        }

        true
    }

    /// `RemoveRect` / `RemoveRectRec` — removes one matching data entry and
    /// reinserts orphaned branches, exactly like the C++.
    fn remove(&mut self, rect: &Rect, data: ViewItemHandle) -> bool {
        let mut reinsert_list: Vec<usize> = Vec::new();

        if self.remove_rect_rec(rect, data, self.root, &mut reinsert_list) {
            return false; // not found
        }

        // Found and deleted a data item; reinsert any branches from
        // eliminated nodes (in list order, which mirrors the C++ linked
        // list: nodes were prepended, so iterate as pushed).
        for node in reinsert_list {
            let level = self.nodes[node].level;
            let branches = std::mem::take(&mut self.nodes[node].branches);
            for b in branches {
                match b.child {
                    Child::Data(d) => self.insert_rect(&b.rect, d, level),
                    Child::Node(child) => {
                        // Reinsert the whole subtree branch at its level.
                        self.reinsert_subtree(b.rect, child, level);
                    }
                }
            }
        }

        // Check for redundant root (not leaf, 1 child).
        loop {
            let root = self.root;
            if self.nodes[root].branches.len() == 1 && self.nodes[root].is_internal() {
                let Child::Node(child) = self.nodes[root].branches[0].child else {
                    unreachable!()
                };
                self.root = child;
            } else {
                break;
            }
        }

        self.count -= 1;
        true
    }

    /// InsertRect at a specific level with a node child (C++ reinsertion of
    /// eliminated internal branches).
    fn reinsert_subtree(&mut self, rect: Rect, child: usize, level: i32) {
        // The C++ InsertRect with a_level > 0 inserts the node pointer as
        // the "data" at that level.
        if let Some(new_node) = self.insert_node_rec(rect, child, self.root, level) {
            let old_root = self.root;
            let new_root = self.alloc_node(self.nodes[old_root].level + 1);
            let b0 = Branch { rect: self.node_cover(old_root), child: Child::Node(old_root) };
            self.add_branch_no_split(new_root, b0);
            let b1 = Branch { rect: self.node_cover(new_node), child: Child::Node(new_node) };
            self.add_branch_no_split(new_root, b1);
            self.root = new_root;
        }
    }

    fn insert_node_rec(
        &mut self,
        rect: Rect,
        subtree: usize,
        node: usize,
        level: i32,
    ) -> Option<usize> {
        if self.nodes[node].level > level {
            let index = self.pick_branch(&rect, node);
            let Child::Node(child) = self.nodes[node].branches[index].child else {
                unreachable!()
            };
            match self.insert_node_rec(rect, subtree, child, level) {
                None => {
                    let cur = self.nodes[node].branches[index].rect;
                    self.nodes[node].branches[index].rect = combine_rect(&rect, &cur);
                    None
                }
                Some(other) => {
                    self.nodes[node].branches[index].rect = self.node_cover(child);
                    let branch =
                        Branch { rect: self.node_cover(other), child: Child::Node(other) };
                    self.add_branch(node, branch)
                }
            }
        } else {
            let branch = Branch { rect, child: Child::Node(subtree) };
            self.add_branch(node, branch)
        }
    }

    /// `RemoveRectRec`: returns false when the item was found and removed
    /// (C++ convention: 0 = deleted).
    fn remove_rect_rec(
        &mut self,
        rect: &Rect,
        data: ViewItemHandle,
        node: usize,
        reinsert_list: &mut Vec<usize>,
    ) -> bool {
        if self.nodes[node].is_internal() {
            let branch_count = self.nodes[node].branches.len();
            for index in 0..branch_count {
                let brect = self.nodes[node].branches[index].rect;
                if !overlap(rect, &brect) {
                    continue;
                }
                let Child::Node(child) = self.nodes[node].branches[index].child else {
                    unreachable!()
                };
                if !self.remove_rect_rec(rect, data, child, reinsert_list) {
                    if self.nodes[child].branches.len() >= MINNODES {
                        // Child removed, just resize parent rect.
                        self.nodes[node].branches[index].rect = self.node_cover(child);
                    } else {
                        // Child removed, not enough entries in node,
                        // eliminate node.
                        reinsert_list.push(child);
                        self.disconnect_branch(node, index);
                    }
                    return false;
                }
            }
            true
        } else {
            let branches = &mut self.nodes[node].branches;
            for index in 0..branches.len() {
                if let Child::Data(d) = branches[index].child {
                    if d == data {
                        // DisconnectBranch: replace with the last branch.
                        let last = branches.len() - 1;
                        branches.swap(index, last);
                        branches.pop();
                        return false;
                    }
                }
            }
            true
        }
    }

    /// `DisconnectBranch`: swap-with-last removal.
    fn disconnect_branch(&mut self, node: usize, index: usize) {
        let branches = &mut self.nodes[node].branches;
        let last = branches.len() - 1;
        branches.swap(index, last);
        branches.pop();
    }
}

/// `ChoosePartition` + `PickSeeds` + `Classify` (free functions over
/// [`PartitionVars`]).
fn choose_partition(pv: &mut PartitionVars, min_fill: usize) {
    // InitParVars.
    pv.count = [0, 0];
    pv.area = [0.0, 0.0];
    pv.min_fill = min_fill;
    for i in 0..pv.total {
        pv.taken[i] = false;
        pv.partition[i] = -1;
    }

    pick_seeds(pv);

    while pv.count[0] + pv.count[1] < pv.total
        && pv.count[0] < pv.total - pv.min_fill
        && pv.count[1] < pv.total - pv.min_fill
    {
        let mut biggest_diff = -1.0f64;
        let mut chosen = 0usize;
        let mut better_group = 0usize;

        for index in 0..pv.total {
            if pv.taken[index] {
                continue;
            }

            let cur_rect = &pv.branch_buf[index].rect;
            let rect0 = combine_rect(cur_rect, &pv.cover[0]);
            let rect1 = combine_rect(cur_rect, &pv.cover[1]);
            let growth0 = calc_rect_volume(&rect0) - pv.area[0];
            let growth1 = calc_rect_volume(&rect1) - pv.area[1];
            let mut diff = growth1 - growth0;

            let group = if diff >= 0.0 {
                0usize
            } else {
                diff = -diff;
                1usize
            };

            if diff > biggest_diff {
                biggest_diff = diff;
                chosen = index;
                better_group = group;
            } else if diff == biggest_diff && pv.count[group] < pv.count[better_group] {
                chosen = index;
                better_group = group;
            }
        }

        classify(chosen, better_group, pv);
    }

    // If one group too full, put remaining rects in the other.
    if pv.count[0] + pv.count[1] < pv.total {
        let group = if pv.count[0] >= pv.total - pv.min_fill { 1 } else { 0 };
        for index in 0..pv.total {
            if !pv.taken[index] {
                classify(index, group, pv);
            }
        }
    }
}

/// `PickSeeds`.
fn pick_seeds(pv: &mut PartitionVars) {
    let mut seed0 = 0usize;
    let mut seed1 = 0usize;
    let mut area = [0.0f64; MAXNODES + 1];

    for (index, a) in area.iter_mut().enumerate().take(pv.total) {
        *a = calc_rect_volume(&pv.branch_buf[index].rect);
    }

    let mut worst = -pv.cover_split_area - 1.0;

    for index_a in 0..pv.total - 1 {
        for index_b in index_a + 1..pv.total {
            let one_rect =
                combine_rect(&pv.branch_buf[index_a].rect, &pv.branch_buf[index_b].rect);
            let waste = calc_rect_volume(&one_rect) - area[index_a] - area[index_b];

            if waste >= worst {
                worst = waste;
                seed0 = index_a;
                seed1 = index_b;
            }
        }
    }

    classify(seed0, 0, pv);
    classify(seed1, 1, pv);
}

/// `Classify`.
fn classify(index: usize, group: usize, pv: &mut PartitionVars) {
    debug_assert!(!pv.taken[index]);

    pv.partition[index] = group as i32;
    pv.taken[index] = true;

    if pv.count[group] == 0 {
        pv.cover[group] = pv.branch_buf[index].rect;
    } else {
        pv.cover[group] = combine_rect(&pv.branch_buf[index].rect, &pv.cover[group]);
    }

    pv.area[group] = calc_rect_volume(&pv.cover[group]);
    pv.count[group] += 1;
}

fn rect_of(bbox: &Box2I) -> Rect {
    // C++ VIEW_RTREE normalizes with std::min/std::max of {GetX, GetRight}
    // and {GetY, GetBottom} (view_rtree.h:55-58).
    Rect {
        min: [
            bbox.get_x().min(bbox.get_right()),
            bbox.get_y().min(bbox.get_bottom()),
        ],
        max: [
            bbox.get_x().max(bbox.get_right()),
            bbox.get_y().max(bbox.get_bottom()),
        ],
    }
}

fn is_maximum_box(bbox: &Box2I) -> bool {
    let mut max_box = Box2I::default();
    max_box.set_maximum();
    bbox.get_origin() == max_box.get_origin() && bbox.get_size() == max_box.get_size()
}

/// `KIGFX::VIEW_RTREE`.
pub struct ViewRtree {
    tree: RTreeImpl,
}

impl Default for ViewRtree {
    fn default() -> Self {
        ViewRtree { tree: RTreeImpl::new() }
    }
}

impl ViewRtree {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Insert`.
    pub fn insert(&mut self, handle: ViewItemHandle, bbox: &Box2I) {
        self.tree.insert(rect_of(bbox), handle);
    }

    /// `Remove` — the C++ removes with the insertion bbox when known;
    /// without one it searches the whole tree (here: locate then remove).
    pub fn remove(&mut self, handle: ViewItemHandle, bbox: Option<&Box2I>) {
        if let Some(bbox) = bbox {
            if self.tree.remove(&rect_of(bbox), handle) {
                return;
            }
        }

        // Full-tree fallback: find the stored rect for this handle.
        let mut found: Option<Rect> = None;
        find_rect(&self.tree, self.tree.root, handle, &mut found);
        if let Some(rect) = found {
            self.tree.remove(&rect, handle);
        }
    }

    /// `Query` — visits items in the C++ DFS order; the visitor returns
    /// `false` to stop the search early.
    pub fn query<F>(&self, bounds: &Box2I, mut visitor: F)
    where
        F: FnMut(ViewItemHandle) -> bool,
    {
        // C++ passes BOX2I::Maximum() for whole-tree queries; clamp like the
        // C++ int keys do naturally.
        let rect = if is_maximum_box(bounds) {
            Rect { min: [i32::MIN; 2], max: [i32::MAX; 2] }
        } else {
            rect_of(bounds)
        };
        self.tree.search(self.tree.root, &rect, &mut visitor);
    }

    /// `RemoveAll`.
    pub fn remove_all(&mut self) {
        self.tree = RTreeImpl::new();
    }

    /// Sequential insertion — the C++ has no bulk load; order must match
    /// the per-item `Insert` calls.
    pub fn bulk_load(&mut self, items: &[(ViewItemHandle, Box2I)]) {
        for (handle, bbox) in items {
            self.insert(*handle, bbox);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tree.count == 0
    }

    pub fn size(&self) -> usize {
        self.tree.count
    }
}

fn find_rect(tree: &RTreeImpl, node: usize, handle: ViewItemHandle, found: &mut Option<Rect>) {
    if found.is_some() {
        return;
    }
    let n = &tree.nodes[node];
    for b in &n.branches {
        match b.child {
            Child::Node(child) => find_rect(tree, child, handle, found),
            Child::Data(d) => {
                if d == handle {
                    *found = Some(b.rect);
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bb(x: i32, y: i32, w: i32, h: i32) -> Box2I {
        Box2I::from_pos_size(kicad_math::Vector2I::new(x, y), kicad_math::Vector2I::new(w, h))
    }

    fn handle(i: u32) -> ViewItemHandle {
        ViewItemHandle { index: i, generation: 0 }
    }

    fn key(h: ViewItemHandle) -> u32 {
        h.index
    }

    /// The query must return every inserted item exactly once, and the
    /// order must be the deterministic C++ DFS order (stable across runs).
    #[test]
    fn query_order_is_deterministic_dfs() {
        let build = || {
            let mut t = ViewRtree::new();
            for i in 0..40i32 {
                // A grid with enough spread to force several splits.
                let x = (i % 8) * 1_000_000;
                let y = (i / 8) * 1_000_000;
                t.insert(handle(i as u32), &bb(x, y, 500_000, 500_000));
            }
            t
        };

        let t1 = build();
        let t2 = build();

        let collect = |t: &ViewRtree| {
            let mut out = Vec::new();
            let mut max_box = Box2I::default();
            max_box.set_maximum();
            t.query(&max_box, |h| {
                out.push(key(h));
                true
            });
            out
        };

        let o1 = collect(&t1);
        let o2 = collect(&t2);
        assert_eq!(o1.len(), 40);
        assert_eq!(o1, o2, "traversal order must be deterministic");

        let mut sorted = o1.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..40u32).collect::<Vec<_>>(), "every item exactly once");
    }

    /// Remove reinserts orphans and keeps the remaining items queryable.
    #[test]
    fn remove_keeps_tree_consistent() {
        let mut t = ViewRtree::new();
        for i in 0..24i32 {
            t.insert(handle(i as u32), &bb(i * 100, i * 100, 50, 50));
        }
        assert_eq!(t.size(), 24);

        for i in (0..24i32).step_by(2) {
            t.remove(handle(i as u32), Some(&bb(i * 100, i * 100, 50, 50)));
        }
        assert_eq!(t.size(), 12);

        let mut found = Vec::new();
        let mut max_box = Box2I::default();
        max_box.set_maximum();
        t.query(&max_box, |h| {
            found.push(key(h));
            true
        });
        found.sort_unstable();
        assert_eq!(found, (0..24u32).filter(|i| i % 2 == 1).collect::<Vec<_>>());
    }
}
