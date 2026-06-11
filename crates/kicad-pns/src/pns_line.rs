//! Ported from `pcbnew/router/pns_line.h/.cpp` (plus `pns_link_holder.h`) —
//! `PNS::LINE`.
//!
//! LINEs are never stored in the world model; they are assembled on the fly
//! from joints/segments. A LINE may have a VIA at its end: either an owned
//! copy ([`LineVia::Owned`], C++ `m_via->BelongsTo(this)`) or a reference to
//! a node-owned via ([`LineVia::Linked`]).

use kicad_math::{Box2I, Intersection, LineChainBase, Seg, ShapeLineChain, Vector2I};

use crate::direction45::{Direction45, ANG_HALF_FULL, ANG_OBTUSE};
use crate::pns_item::{ItemBase, ItemHandle, ItemId, MK_LOCKED};
use crate::pns_node::Arena;
use crate::pns_utils::hull_intersection;
use crate::pns_via::Via;

/// `PNS_HULL_MARGIN`
pub const PNS_HULL_MARGIN: i32 = 10;

/// The via at the end of a LINE.
#[derive(Debug)]
pub enum LineVia {
    /// Owned copy (C++: `m_via->BelongsTo( this )`).
    Owned(Box<Via>),
    /// Reference to a node-owned via (`LINE::LinkVia`).
    Linked(ItemId),
}

impl Clone for LineVia {
    fn clone(&self) -> Self {
        match self {
            // `VIA::Clone()` regenerates the uid / resets the VVIA flag.
            LineVia::Owned(v) => LineVia::Owned(Box::new(v.clone_item())),
            LineVia::Linked(id) => LineVia::Linked(*id),
        }
    }
}

/// `PNS::LINE`.
///
/// NOTE(kicad parity): `Clone` clones an `Owned` end-via through
/// `VIA::Clone()` (regenerating its uid) and leaves a `Linked` via pointing at
/// the same arena id. This matches `LINE`'s copy constructor for everything
/// except that resolving a `Linked` via to an owned copy still needs the arena
/// (use [`Line::clone_item`] when that promotion is required).
#[derive(Debug, Clone)]
pub struct Line {
    pub base: ItemBase,
    line: ShapeLineChain,
    width: i32,
    snap_threshold: i32,
    via: Option<LineVia>,
    pub blocking_obstacle: Option<ItemHandle>,
    /// `LINK_HOLDER::m_links`
    links: Vec<ItemId>,
}

impl Default for Line {
    fn default() -> Self {
        Line {
            base: ItemBase::default(),
            line: ShapeLineChain::new(),
            width: 1, // Dummy value
            snap_threshold: 0,
            via: None,
            blocking_obstacle: None,
            links: Vec::new(),
        }
    }
}

impl Line {
    pub fn new() -> Line {
        Line::default()
    }

    /// `LINE( const LINE& aBase, const SHAPE_LINE_CHAIN& aLine )`
    pub fn with_shape(base: &Line, chain: ShapeLineChain) -> Line {
        let mut l = Line {
            base: ItemBase::default(),
            line: chain,
            width: base.width,
            snap_threshold: base.snap_threshold,
            via: None,
            blocking_obstacle: None,
            links: base.links.clone(),
        };
        l.base.net = base.base.net;
        l.base.layers = base.base.layers;
        l
    }

    /// `LINE( VIA* aVia )` — a line for a lone (stitching) via.
    pub fn from_linked_via(via_id: ItemId, via: &Via) -> Line {
        let mut l = Line {
            via: Some(LineVia::Linked(via_id)),
            width: via.diameter(via.base.layers.start()),
            ..Line::default()
        };
        l.base.net = via.base.net;
        l.base.layers = via.base.layers;
        l.base.rank = via.base.rank;
        l
    }

    /// The C++ copy constructor / `Clone()`.
    pub fn clone_item(&self, _arena: &Arena) -> Line {
        let mut l = Line {
            base: self.base.clone_unowned(),
            line: self.line.clone(),
            width: self.width,
            snap_threshold: self.snap_threshold,
            via: None,
            blocking_obstacle: self.blocking_obstacle,
            links: self.links.clone(),
        };

        match &self.via {
            Some(LineVia::Owned(v)) => {
                let mut nv = v.clone_item();
                nv.base.net = self.base.net;
                l.via = Some(LineVia::Owned(Box::new(nv)));
            }
            Some(LineVia::Linked(id)) => l.via = Some(LineVia::Linked(*id)),
            None => {}
        }

        l
    }

    // ---- shape accessors -------------------------------------------------

    /// `SetShape`
    pub fn set_shape(&mut self, chain: ShapeLineChain) {
        self.line = chain;
        self.line.set_width(self.width);
    }

    pub fn line_mut(&mut self) -> &mut ShapeLineChain {
        &mut self.line
    }

    pub fn cline(&self) -> &ShapeLineChain {
        &self.line
    }

    pub fn segment_count(&self) -> i32 {
        self.line.segment_count()
    }

    pub fn point_count(&self) -> i32 {
        self.line.point_count()
    }

    pub fn arc_count(&self) -> i32 {
        self.line.arc_count() as i32
    }

    pub fn shape_count(&self) -> i32 {
        self.line.shape_count()
    }

    pub fn cpoint(&self, idx: i32) -> Vector2I {
        self.line.cpoint(idx)
    }

    pub fn clast_point(&self) -> Vector2I {
        self.line.clast_point()
    }

    pub fn csegment(&self, idx: i32) -> Seg {
        self.line.csegment(idx)
    }

    /// `SetWidth`
    pub fn set_width(&mut self, width: i32) {
        self.width = width;
        self.line.set_width(width);
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn set_snap_threshold(&mut self, threshold: i32) {
        self.snap_threshold = threshold;
    }

    pub fn snap_threshold(&self) -> i32 {
        self.snap_threshold
    }

    pub fn anchor(&self, n: i32) -> Vector2I {
        if self.line.point_count() < 1 {
            return Vector2I::new(0, 0);
        }
        if n == 0 {
            self.line.cpoint(0)
        } else {
            self.line.cpoint(-1)
        }
    }

    pub fn anchor_count(&self) -> i32 {
        if self.line.point_count() >= 2 {
            2
        } else {
            self.line.point_count()
        }
    }

    // ---- LINK_HOLDER -----------------------------------------------------

    /// `LINK_HOLDER::Link`
    pub fn link(&mut self, link: ItemId) {
        if self.links.contains(&link) {
            return;
        }
        self.links.push(link);
    }

    /// `LINK_HOLDER::Unlink`
    pub fn unlink(&mut self, link: ItemId) {
        self.links.retain(|l| *l != link);
    }

    pub fn links(&self) -> &[ItemId] {
        &self.links
    }

    pub fn links_mut(&mut self) -> &mut Vec<ItemId> {
        &mut self.links
    }

    pub fn is_linked(&self) -> bool {
        !self.links.is_empty()
    }

    /// `LINE::IsLinkedChecked`
    pub fn is_linked_checked(&self) -> bool {
        self.is_linked() && self.link_count() == self.shape_count()
    }

    pub fn contains_link(&self, item: ItemId) -> bool {
        self.links.contains(&item)
    }

    pub fn get_link(&self, index: i32) -> Option<ItemId> {
        let idx = if index < 0 { index + self.links.len() as i32 } else { index };
        self.links.get(idx as usize).copied()
    }

    pub fn clear_links(&mut self) {
        self.links.clear();
    }

    pub fn link_count(&self) -> i32 {
        self.links.len() as i32
    }

    // ---- markers / rank ----------------------------------------------------

    /// `LINE::Mark`
    pub fn mark(&mut self, marker: i32, arena: &mut Arena) {
        self.base.marker = marker;

        for s in &self.links {
            arena.item_mut(*s).base_mut().marker = marker;
        }
    }

    /// `LINE::Unmark`
    pub fn unmark(&mut self, marker: i32, arena: &mut Arena) {
        for s in &self.links {
            let b = arena.item_mut(*s).base_mut();
            b.marker &= !marker;
        }

        self.base.marker = 0;
    }

    /// `LINE::Marker`
    pub fn marker(&self, arena: &Arena) -> i32 {
        let mut marker = self.base.marker;

        for s in &self.links {
            marker |= arena.item(*s).base().marker;
        }

        marker
    }

    /// `LINE::SetRank`
    pub fn set_rank(&mut self, rank: i32, arena: &mut Arena) {
        self.base.rank = rank;

        for s in &self.links {
            arena.item_mut(*s).base_mut().rank = rank;
        }
    }

    /// `LINE::Rank`
    pub fn rank(&self, arena: &Arena) -> i32 {
        let mut min_rank = i32::MAX;

        if self.is_linked() {
            for s in &self.links {
                min_rank = min_rank.min(arena.item(*s).base().rank);
            }
        } else {
            min_rank = self.base.rank;
        }

        if min_rank == i32::MAX {
            -1
        } else {
            min_rank
        }
    }

    /// `LINE::HasLockedSegments`
    pub fn has_locked_segments(&self, arena: &Arena) -> bool {
        for seg in &self.links {
            if arena.item(*seg).base().marker & MK_LOCKED != 0 {
                return true;
            }
        }
        false
    }

    // ---- via handling ------------------------------------------------------

    pub fn ends_with_via(&self) -> bool {
        self.via.is_some()
    }

    pub fn line_via(&self) -> Option<&LineVia> {
        self.via.as_ref()
    }

    /// `LINE::Via()` — resolves owned or linked via.
    pub fn via<'a>(&'a self, arena: &'a Arena) -> Option<&'a Via> {
        match &self.via {
            Some(LineVia::Owned(v)) => Some(v),
            Some(LineVia::Linked(id)) => match arena.item(*id) {
                crate::pns_item::ItemData::Via(v) => Some(v),
                _ => None,
            },
            None => None,
        }
    }

    /// Mutable access to an owned via (panics never; returns None for
    /// linked/missing).
    pub fn via_owned_mut(&mut self) -> Option<&mut Via> {
        match &mut self.via {
            Some(LineVia::Owned(v)) => Some(v),
            _ => None,
        }
    }

    /// The owned end-via, if this line's via is an owned copy (not linked).
    pub fn via_owned(&self) -> Option<&Via> {
        match &self.via {
            Some(LineVia::Owned(v)) => Some(v),
            _ => None,
        }
    }

    /// `LINE::AppendVia`
    pub fn append_via(&mut self, via: &Via) {
        if self.line.point_count() > 1 && via.pos() == self.line.cpoint(0) {
            self.reverse();
        }

        let mut v = via.clone_item();
        v.base.net = self.base.net;
        self.via = Some(LineVia::Owned(Box::new(v)));
    }

    /// `LINE::LinkVia`
    pub fn link_via(&mut self, via_id: ItemId, arena: &Arena) {
        let pos = match arena.item(via_id) {
            crate::pns_item::ItemData::Via(v) => v.pos(),
            _ => return,
        };

        if self.line.point_count() > 1 && pos == self.line.cpoint(0) {
            self.reverse();
        }

        self.via = Some(LineVia::Linked(via_id));
        self.link(via_id);
    }

    /// `LINE::RemoveVia`
    pub fn remove_via(&mut self) {
        if let Some(LineVia::Linked(id)) = &self.via {
            let id = *id;
            if self.contains_link(id) {
                self.unlink(id);
            }
        }

        self.via = None;
    }

    /// `LINE::SetViaDiameter` (only meaningful for owned vias).
    pub fn set_via_diameter(&mut self, diameter: i32) {
        if let Some(LineVia::Owned(v)) = &mut self.via {
            if v.stack_mode() != crate::pns_via::StackMode::Normal {
                v.set_stack_mode(crate::pns_via::StackMode::Normal);
            }
            v.set_diameter(crate::pns_via::ALL_LAYERS, diameter);
        }
    }

    /// `LINE::SetViaDrill` (only meaningful for owned vias).
    pub fn set_via_drill(&mut self, drill: i32) {
        if let Some(LineVia::Owned(v)) = &mut self.via {
            v.set_drill(drill);
        }
    }

    // ---- geometry ops ------------------------------------------------------

    /// `LINE::CompareGeometry`
    pub fn compare_geometry(&self, other: &Line) -> bool {
        self.line.compare_geometry(&other.line, false, 0)
    }

    /// `LINE::Reverse`
    pub fn reverse(&mut self) {
        self.line = self.line.reverse();
        self.links.reverse();
    }

    /// `LINE::Clear`
    pub fn clear(&mut self) {
        self.clear_links();
        self.remove_via();
        self.line.clear();
    }

    /// `LINE::HasLoops`
    pub fn has_loops(&self) -> bool {
        for i in 0..self.point_count() {
            for j in (i + 2)..self.point_count() {
                if self.cpoint(i) == self.cpoint(j) {
                    return true;
                }
            }
        }
        false
    }

    /// `LINE::CountCorners( aAngles )`
    pub fn count_corners(&self, angles: i32) -> i32 {
        let mut count = 0;

        for i in 0..self.line.segment_count() - 1 {
            let seg1 = self.line.csegment(i);
            let seg2 = self.line.csegment(i + 1);

            let dir1 = Direction45::from_seg(&seg1, false);
            let dir2 = Direction45::from_seg(&seg2, false);

            let a = dir1.angle(&dir2);

            if a & angles != 0 {
                count += 1;
            }
        }

        count
    }

    /// `LINE::FindSegment`
    pub fn find_segment(&self, seg: &Seg) -> i32 {
        for i in 0..self.line.segment_count() {
            let s = self.line.csegment(i);
            if s.a == seg.a && s.b == seg.b {
                return i;
            }
        }
        -1
    }

    /// `LINE::ClipVertexRange`
    pub fn clip_vertex_range(&mut self, start: i32, end: i32) {
        let mut first_link = 0usize;
        let mut last_link = self.links.len().max(1) - 1;
        let mut link_idx = 0usize;

        let mut i = 0i32;
        while i >= 0 && i < self.line.point_count() {
            if i <= start {
                first_link = link_idx;
            }

            if i >= end - 1 || link_idx >= last_link {
                last_link = link_idx;
                break;
            }

            link_idx += 1;
            i = self.line.next_shape(i);
        }

        debug_assert!(last_link >= first_link);

        self.line = self.line.slice(start, end);

        if self.is_linked() {
            debug_assert!(self.links.len() >= last_link - first_link);

            // C++: std::rotate( begin, begin + firstLink, begin + lastLink )
            // then resize( lastLink - firstLink + 1 ).
            if last_link <= self.links.len() && first_link <= last_link {
                self.links[..last_link].rotate_left(first_link);
                self.links.truncate(last_link - first_link + 1);
            }
        }
    }

    /// `LINE::ChangedArea`
    pub fn changed_area(&self, other: &Line) -> Option<Box2I> {
        let mut area = Box2I::default();
        let mut area_defined = false;

        let extend_box = |area: &mut Box2I, defined: &mut bool, p: Vector2I| {
            if *defined {
                area.merge_point(p);
            } else {
                *area = Box2I::by_corners(p, p);
                *defined = true;
            }
        };

        let mut i_start: i32 = -1;
        let mut i_end_self: i32 = -1;
        let mut i_end_other: i32 = -1;

        let mut self_chain = self.line.clone();
        self_chain.simplify(0);
        let mut other_chain = other.line.clone();
        other_chain.simplify(0);

        let np_self = self_chain.point_count();
        let np_other = other_chain.point_count();

        let n = np_self.min(np_other);

        for i in 0..n {
            let p1 = self_chain.cpoint(i);
            let p2 = other_chain.cpoint(i);

            if p1 != p2 {
                if i != n - 1 {
                    let s = self_chain.csegment(i);

                    if !s.contains_point(p2) {
                        i_start = i;
                        break;
                    }
                } else {
                    i_start = i;
                    break;
                }
            }
        }

        for i in 0..n {
            let p1 = self_chain.cpoint(np_self - 1 - i);
            let p2 = other_chain.cpoint(np_other - 1 - i);

            if p1 != p2 {
                i_end_self = np_self - 1 - i;
                i_end_other = np_other - 1 - i;
                break;
            }
        }

        if i_start < 0 {
            i_start = n;
        }

        if i_end_self < 0 {
            i_end_self = np_self - 1;
        }

        if i_end_other < 0 {
            i_end_other = np_other - 1;
        }

        for i in i_start..=i_end_self {
            extend_box(&mut area, &mut area_defined, self_chain.cpoint(i));
        }

        for i in i_start..=i_end_other {
            extend_box(&mut area, &mut area_defined, other_chain.cpoint(i));
        }

        if area_defined {
            area.inflate(self.width().max(other.width()));
            return Some(area);
        }

        None
    }

    // ---- walkaround ---------------------------------------------------------

    /// `LINE::Walkaround( obstacle, path, cw )`: walk the line around a hull.
    // Index-based loops mirror the C++ graph algorithm.
    #[allow(clippy::needless_range_loop)]
    pub fn walkaround(
        &self,
        obstacle: &ShapeLineChain,
        path: &mut ShapeLineChain,
        cw: bool,
    ) -> bool {
        let line = self.cline();

        if line.segment_count() < 1 {
            return false;
        }

        let p_first = line.cpoint(0);

        let in_first =
            obstacle.point_inside_chain(p_first, 0, false) && !obstacle.point_on_edge(p_first, 0);

        // We can't really walk around if the beginning of the path lies
        // inside the obstacle hull.
        if in_first {
            return false;
        }

        #[derive(Clone, Copy, PartialEq)]
        enum VertexType {
            Inside,
            Outside,
            OnEdge,
        }

        #[derive(Clone)]
        struct Vertex {
            vtype: VertexType,
            is_hull: bool,
            pos: Vector2I,
            neighbours: Vec<usize>,
            indexp: i32,
            indexh: i32,
            visited: bool,
        }

        let mut ips: Vec<Intersection> = Vec::new();
        hull_intersection(obstacle, line, &mut ips);

        let mut pnew = line.clone();
        let mut hnew = obstacle.clone();

        // corner case for loopy tracks: insert the end loop point back into
        // the hull
        if let Some(isect) = pnew.self_intersecting() {
            if isect.p != pnew.clast_point() {
                pnew.split_at(isect.p, false);
            }
        }

        // insert all intersections found into the new hull/path SLCs
        for ip in &ips {
            if pnew.find(ip.p, 1) < 0 {
                pnew.split_at(ip.p, false);
            }

            if hnew.find(ip.p, 1) < 0 {
                hnew.split_at(ip.p, false);
            }
        }

        for i in 0..pnew.point_count() {
            let p = pnew.cpoint(i);
            let on_edge = hnew.point_on_edge(p, 0);

            if !on_edge {
                continue;
            }

            let idx = hnew.find(p, 0);

            if idx < 0 {
                hnew.split_at(p, false);
            }
        }

        // we assume the default orientation of the hulls is clockwise, so
        // just reverse the vertex order if the caller wants a
        // counter-clockwise walkaround
        if !cw {
            hnew = hnew.reverse();
        }

        let mut vts: Vec<Vertex> = Vec::with_capacity(2 * (hnew.point_count() + pnew.point_count()) as usize);

        let find_vertex = |vts: &[Vertex], pos: Vector2I| -> Option<usize> {
            vts.iter().position(|v| v.pos == pos)
        };

        // create a graph of hull/path vertices and classify them
        for i in 0..pnew.point_count() {
            let p = pnew.cpoint(i);
            let on_edge = hnew.point_on_edge(p, 0);
            let inside = hnew.point_inside_chain(p, 0, false);

            vts.push(Vertex {
                vtype: if inside && !on_edge {
                    VertexType::Inside
                } else if on_edge {
                    VertexType::OnEdge
                } else {
                    VertexType::Outside
                },
                is_hull: false,
                pos: p,
                neighbours: Vec::new(),
                indexp: i,
                indexh: -1,
                visited: false,
            });
        }

        // each path vertex neighbour list points for sure to the next vertex
        // in the path
        for i in 0..(pnew.point_count() - 1) as usize {
            vts[i].neighbours.push(i + 1);
        }

        for i in 1..pnew.point_count() as usize {
            vts[i].neighbours.push(i - 1);
        }

        // insert hull vertices into the graph
        for i in 0..hnew.point_count() {
            let hp = hnew.cpoint(i);

            match find_vertex(&vts, hp) {
                Some(vn) => {
                    vts[vn].is_hull = true;
                    vts[vn].indexh = i;
                }
                None => {
                    vts.push(Vertex {
                        vtype: VertexType::OnEdge,
                        is_hull: true,
                        pos: hp,
                        neighbours: Vec::new(),
                        indexp: -1,
                        indexh: i,
                        visited: false,
                    });
                }
            }
        }

        // go around the hull and fix up the neighbour link lists
        for i in 0..hnew.point_count() {
            let vc = find_vertex(&vts, hnew.cpoint(i));
            let vnext = find_vertex(&vts, hnew.cpoint(i + 1));

            if let (Some(vc), Some(vnext)) = (vc, vnext) {
                vts[vc].neighbours.push(vnext);
            }
        }

        // In the case that the initial path ends *inside* the current
        // obstacle we want to end the walkaround at the point closest to the
        // cursor
        let last_pt = self.clast_point();
        let in_last = obstacle.point_inside_chain(last_pt, 0, false)
            && !obstacle.point_on_edge(last_pt, 0);
        let mut append_v = true;
        let mut last_dst = i64::MAX;

        let are_neighbours = |x: i32, y: i32, max: i32| -> bool {
            if x > 0 && x - 1 == y {
                return true;
            }
            if x < max - 1 && x + 1 == y {
                return true;
            }
            false
        };

        // vts[0] = start point
        let mut v: usize = 0;
        let mut v_prev: Option<usize> = None;
        let mut out = ShapeLineChain::new();

        let mut iter_limit = 1000;

        // keep scanning the graph until we reach the end point of the path
        while vts[v].indexp != pnew.point_count() - 1 {
            iter_limit -= 1;

            if iter_limit == 0 {
                return false;
            }

            if vts[v].visited {
                // loop found? stop walking
                break;
            }

            out.append(vts[v].pos);

            let mut v_next: Option<usize> = None;

            if vts[v].vtype == VertexType::Outside {
                out.append(vts[v].pos);
                let mut v_next_fallback: Option<usize> = None;

                for &vn in &vts[v].neighbours {
                    if are_neighbours(vts[vn].indexp, vts[v].indexp, pnew.point_count())
                        && vts[vn].vtype != VertexType::Inside
                    {
                        if !vts[vn].visited {
                            v_next = Some(vn);
                            break;
                        } else if Some(vn) != v_prev {
                            v_next_fallback = Some(vn);
                        }
                    }
                }

                if v_next.is_none() {
                    v_next = v_next_fallback;
                }

                if v_next.is_none() {
                    return false;
                }
            } else if vts[v].vtype == VertexType::OnEdge {
                // look first for the first vertex outside the hull
                for &vn in &vts[v].neighbours {
                    if vts[vn].vtype == VertexType::Outside && !vts[vn].visited {
                        v_next = Some(vn);
                        break;
                    }
                }

                // no outside vertices found? continue traversing the hull
                if v_next.is_none() {
                    for &vn in &vts[v].neighbours {
                        if vts[vn].vtype == VertexType::OnEdge
                            && !vts[vn].is_hull
                            && are_neighbours(vts[vn].indexp, vts[v].indexp, pnew.point_count())
                            && vts[vn].indexh == ((vts[v].indexh + 1) % hnew.point_count())
                        {
                            v_next = Some(vn);
                            break;
                        }
                    }
                }

                // still nothing found? try the next (index-wise) point on
                // the hull
                if v_next.is_none() {
                    for &vn in &vts[v].neighbours {
                        if vts[vn].vtype == VertexType::OnEdge
                            && vts[vn].indexh == ((vts[v].indexh + 1) % hnew.point_count())
                        {
                            v_next = Some(vn);
                            break;
                        }
                    }

                    if v_next.is_some() {
                        for vt in vts.iter_mut() {
                            if vt.is_hull {
                                vt.visited = false;
                            }
                        }
                    }

                    // Did we get the next hull point but the end of the line
                    // is inside? Project the endpoint normal onto this next
                    // segment and call it quits.
                    if in_last {
                        if let Some(vn) = v_next {
                            let d = (vts[vn].pos - last_pt).squared_euclidean_norm();

                            if d < last_dst {
                                last_dst = d;
                            } else {
                                let proj =
                                    Seg::new(vts[v].pos, vts[vn].pos).nearest_point(last_pt);
                                out.append(proj);
                                append_v = false;
                                break;
                            }
                        }
                    }
                }
            }

            vts[v].visited = true;
            v_prev = Some(v);

            match v_next {
                Some(vn) => v = vn,
                None => return false,
            }
        }

        if append_v {
            out.append(vts[v].pos);
        }

        *path = out;
        true
    }

    // ---- dragging -----------------------------------------------------------

    /// `LINE::DragCorner`
    pub fn drag_corner(
        &mut self,
        p: Vector2I,
        index: i32,
        free_angle: bool,
        preferred_ending_direction: Direction45,
    ) {
        debug_assert!(index >= 0, "negative index passed to LINE::DragCorner");

        if free_angle {
            self.drag_corner_free(p, index);
        } else {
            self.drag_corner_45(p, index, preferred_ending_direction);
        }
    }

    /// `LINE::DragSegment`
    pub fn drag_segment(&mut self, p: Vector2I, index: i32, free_angle: bool) {
        if free_angle {
            debug_assert!(false);
        } else {
            self.drag_segment_45(p, index);
        }
    }

    fn drag_corner_free(&mut self, p: Vector2I, index: i32) {
        let mut idx = index;
        let numpts = self.line.point_count();

        // If we're asked to drag the end of an arc, insert a new vertex to
        // drag instead
        if self.line.is_pt_on_arc(idx) {
            if idx == 0 || (idx > 0 && !self.line.is_pt_on_arc(idx - 1)) {
                let pt = self.line.cpoint(idx);
                self.line.insert(idx as usize, pt);
            } else if (idx == numpts - 1) || (idx < numpts - 1 && !self.line.is_arc_segment(idx)) {
                idx += 1;
                let pt = self.line.cpoint(idx);
                self.line.insert(idx as usize, pt);
            } else {
                debug_assert!(false, "attempt to dragCornerFree in the middle of an arc");
            }
        }

        self.line.set_point(idx, p);
        self.line.simplify(0);
    }

    fn drag_corner_45(&mut self, p: Vector2I, index: i32, preferred_ending_direction: Direction45) {
        let width = self.line.width();
        let snapped = self.snap_dragged_corner(&self.line, p, index);

        let mut path: ShapeLineChain;

        if index == 0 {
            path = drag_corner_internal(&self.line.reverse(), snapped, preferred_ending_direction)
                .reverse();
        } else if index == self.line.segment_count() {
            path = drag_corner_internal(&self.line, snapped, preferred_ending_direction);
        } else {
            // Are we next to an arc? Insert a new point so we slice correctly
            if self.line.is_pt_on_arc(index + 1) {
                let pt = self.line.cpoint(index + 1);
                self.line.insert((index + 1) as usize, pt);
            }

            // fixme: awkward behaviour for "outwards" drags
            path = drag_corner_internal(
                &self.line.slice(0, index),
                snapped,
                preferred_ending_direction,
            );
            let path_rev = drag_corner_internal(
                &self.line.slice(index, -1).reverse(),
                snapped,
                preferred_ending_direction,
            )
            .reverse();
            path.append_chain(&path_rev);
        }

        path.simplify(0);
        path.set_width(width);
        self.line = path;
    }

    /// `LINE::snapDraggedCorner`
    fn snap_dragged_corner(&self, path: &ShapeLineChain, p: Vector2I, index: i32) -> Vector2I {
        let s_start = (index - 2).max(0);
        let s_end = (index + 2).min(path.segment_count() - 1);

        let mut best_dist = i32::MAX;
        let mut best_snap = p;

        if self.snap_threshold <= 0 {
            return p;
        }

        for i in s_start..=s_end {
            let a = path.csegment(i);

            for j in s_start..i {
                let b = path.csegment(j);

                if !Direction45::from_seg(&a, false).is_obtuse(&Direction45::from_seg(&b, false)) {
                    continue;
                }

                if let Some(ip) = a.intersect_lines(&b) {
                    let dist = (ip - p).euclidean_norm();

                    if dist < self.snap_threshold && dist < best_dist {
                        best_dist = dist;
                        best_snap = ip;
                    }
                }
            }
        }

        best_snap
    }

    /// `LINE::snapToNeighbourSegments`
    fn snap_to_neighbour_segments(
        &self,
        path: &ShapeLineChain,
        p: Vector2I,
        index: i32,
    ) -> Vector2I {
        let mut snap_p = [Vector2I::new(0, 0); 2];
        let drag_dir = Direction45::from_seg(&path.csegment(index), false);
        let mut snap_d = [-1, -1];

        if self.snap_threshold == 0 {
            return p;
        }

        if index >= 2 {
            let s = path.csegment(index - 2);

            if Direction45::from_seg(&s, false) == drag_dir {
                snap_d[0] = s.line_distance(p, false);
            }

            snap_p[0] = s.a;
        }

        if index < path.segment_count() - 2 {
            let s = path.csegment(index + 2);

            if Direction45::from_seg(&s, false) == drag_dir {
                snap_d[1] = s.line_distance(p, false);
            }

            snap_p[1] = s.a;
        }

        let mut best = p;
        let mut min_dist = i32::MAX;

        for i in 0..2 {
            if snap_d[i] >= 0 && snap_d[i] < min_dist && snap_d[i] <= self.snap_threshold {
                min_dist = snap_d[i];
                best = snap_p[i];
            }
        }

        best
    }

    /// `LINE::dragSegment45`
    #[allow(clippy::needless_range_loop)]
    fn drag_segment_45(&mut self, p: Vector2I, a_index: i32) {
        let mut path = self.line.clone();
        let mut target = p;

        debug_assert!(a_index < self.line.point_count());

        let mut index = a_index;

        target = self.snap_to_neighbour_segments(&path, target, a_index);

        // We require a valid s_prev and s_next.
        if index == 0 || path.is_pt_on_arc(index) {
            let pt = path.cpoint(index);
            path.insert(if index > 0 { (index + 1) as usize } else { 0 }, pt);
            index += 1;
        }

        if index == path.segment_count() - 1 {
            let pt = path.clast_point();
            path.insert((path.point_count() - 1) as usize, pt);
        } else if path.is_pt_on_arc(index + 1) {
            let pt = path.cpoint(index + 1);
            path.insert((index + 1) as usize, pt);
        }

        let mut dragged = path.csegment(index);
        let drag_dir = Direction45::from_seg(&dragged, false);

        let mut s_prev = path.csegment(index - 1);
        let mut s_next = path.csegment(index + 1);

        let mut dir_prev = Direction45::from_seg(&s_prev, false);
        let mut dir_next = Direction45::from_seg(&s_next, false);

        if dir_prev == drag_dir {
            dir_prev = dir_prev.left();
            let pt = path.cpoint(index);
            path.insert(index as usize, pt);
            index += 1;
        } else if !dir_prev.is_defined() {
            dir_prev = drag_dir.left();
        }

        if dir_next == drag_dir {
            dir_next = dir_next.right();
            let pt = path.cpoint(index + 1);
            path.insert((index + 1) as usize, pt);
        } else if !dir_next.is_defined() {
            dir_next = drag_dir.right();
        }

        s_prev = path.csegment(index - 1);
        s_next = path.csegment(index + 1);
        dragged = path.csegment(index);

        let mut guide_a = [Seg::new(Vector2I::new(0, 0), Vector2I::new(0, 0)); 2];
        let mut guide_b = [Seg::new(Vector2I::new(0, 0), Vector2I::new(0, 0)); 2];

        if a_index == 0 {
            guide_a[0] = Seg::new(dragged.a, dragged.a + drag_dir.right().to_vector());
            guide_a[1] = Seg::new(dragged.a, dragged.a + drag_dir.left().to_vector());
        } else if dir_prev.angle(&drag_dir) & (ANG_OBTUSE | ANG_HALF_FULL) != 0 {
            guide_a[0] = Seg::new(s_prev.a, s_prev.a + drag_dir.left().to_vector());
            guide_a[1] = Seg::new(s_prev.a, s_prev.a + drag_dir.right().to_vector());
        } else {
            guide_a[0] = Seg::new(dragged.a, dragged.a + dir_prev.to_vector());
            guide_a[1] = guide_a[0];
        }

        if a_index == self.line.segment_count() - 1 {
            guide_b[0] = Seg::new(dragged.b, dragged.b + drag_dir.right().to_vector());
            guide_b[1] = Seg::new(dragged.b, dragged.b + drag_dir.left().to_vector());
        } else if dir_next.angle(&drag_dir) & (ANG_OBTUSE | ANG_HALF_FULL) != 0 {
            guide_b[0] = Seg::new(s_next.b, s_next.b + drag_dir.left().to_vector());
            guide_b[1] = Seg::new(s_next.b, s_next.b + drag_dir.right().to_vector());
        } else {
            guide_b[0] = Seg::new(dragged.b, dragged.b + dir_next.to_vector());
            guide_b[1] = guide_b[0];
        }

        let s_current = Seg::new(target, target + drag_dir.to_vector());

        let mut best_len = i64::MAX;
        let mut best: Option<ShapeLineChain> = None;

        for i in 0..2 {
            for j in 0..2 {
                let ip1 = s_current.intersect_lines(&guide_a[i]);
                let ip2 = s_current.intersect_lines(&guide_b[j]);

                let (Some(ip1), Some(ip2)) = (ip1, ip2) else {
                    continue;
                };

                let mut np = ShapeLineChain::new();

                let s1 = Seg::new(s_prev.a, ip1);
                let s3 = Seg::new(ip2, s_next.b);

                if let Some(ip) = s1.intersect(&s_next, false, false) {
                    np.append(s1.a);
                    np.append(ip);
                    np.append(s_next.b);
                } else if let Some(ip) = s3.intersect(&s_prev, false, false) {
                    np.append(s_prev.a);
                    np.append(ip);
                    np.append(s3.b);
                } else if let Some(ip) = s1.intersect(&s3, false, false) {
                    np.append(s_prev.a);
                    np.append(ip);
                    np.append(s_next.b);
                } else {
                    np.append(s_prev.a);
                    np.append(ip1);
                    np.append(ip2);
                    np.append(s_next.b);
                }

                if np.length() < best_len {
                    best_len = np.length();
                    best = Some(np);
                }
            }
        }

        let Some(best) = best else {
            return;
        };

        if self.line.point_count() == 1 {
            self.line = best;
        } else if a_index == 0 {
            self.line.replace_chain(0, 1, &best);
        } else if a_index == self.line.segment_count() - 1 {
            self.line.replace_chain(-2, -1, &best);
        } else {
            self.line.replace_chain(a_index, a_index + 1, &best);
        }

        self.line.simplify(0);
    }
}

/// `dragCornerInternal` (file-static in pns_line.cpp).
#[allow(clippy::needless_range_loop)]
fn drag_corner_internal(
    origin: &ShapeLineChain,
    p: Vector2I,
    preferred_ending_direction: Direction45,
) -> ShapeLineChain {
    let mut picked: Option<ShapeLineChain> = None;
    let mut i: i32;

    debug_assert!(origin.point_count() > 0);

    if origin.point_count() == 1 {
        return Direction45::default().build_initial_trace(
            origin.cpoint(0),
            p,
            false,
            crate::direction45::CornerMode::Mitered45,
        );
    } else if origin.segment_count() == 1 {
        let dir = Direction45::from_vector(origin.cpoint(0) - origin.cpoint(1), false);

        return Direction45::default().build_initial_trace(
            origin.cpoint(0),
            p,
            dir.is_diagonal(),
            crate::direction45::CornerMode::Mitered45,
        );
    }

    let d = 1;

    i = origin.segment_count() - d;
    while i >= 0 {
        let d_start = Direction45::from_seg(&origin.csegment(i), false);
        let p_start = origin.cpoint(i);
        let mut paths: [ShapeLineChain; 2] = [ShapeLineChain::new(), ShapeLineChain::new()];
        let mut dirs: [Direction45; 2] = [Direction45::default(); 2];
        let d_prev = if i > 0 {
            Direction45::from_seg(&origin.csegment(i - 1), false)
        } else {
            Direction45::default()
        };
        let mut dir_count = 0usize;

        for j in 0..2 {
            paths[j] = d_start.build_initial_trace(
                p_start,
                p,
                j == 1,
                crate::direction45::CornerMode::Mitered45,
            );

            if paths[j].segment_count() < 1 {
                continue;
            }

            dirs[dir_count] = Direction45::from_seg(&paths[j].csegment(0), false);
            dir_count += 1;
        }

        if preferred_ending_direction.is_defined() {
            for j in 0..dir_count {
                let ending_dir = Direction45::from_seg(&paths[j].csegment(-1), false);
                if ending_dir == preferred_ending_direction {
                    picked = Some(paths[j].clone());
                    break;
                }
            }
        }

        if picked.is_none() {
            for j in 0..dir_count {
                if dirs[j] == d_start {
                    picked = Some(paths[j].clone());
                    break;
                }
            }
        }

        if picked.is_some() {
            break;
        }

        for j in 0..dir_count {
            if dirs[j].is_obtuse(&d_prev) {
                picked = Some(paths[j].clone());
                break;
            }
        }

        if picked.is_some() {
            break;
        }

        i -= 1;
    }

    if let Some(picked) = picked {
        let mut path = origin.slice(0, i);
        path.append_chain(&picked);
        return path;
    }

    let dir = Direction45::from_vector(
        origin.clast_point() - origin.cpoint(origin.point_count() - 2),
        false,
    );

    Direction45::default().build_initial_trace(
        origin.cpoint(0),
        p,
        dir.is_diagonal(),
        crate::direction45::CornerMode::Mitered45,
    )
}
