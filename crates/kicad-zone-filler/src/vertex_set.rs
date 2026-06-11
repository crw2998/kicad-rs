//! Port of the subset of `libs/kimath/include/geometry/vertex_set.h` /
//! `vertex_set.cpp` needed by `ZONE_FILLER::connect_nearby_polys`, plus the
//! `VERTEX_CONNECTOR` / `RESULTS` helper classes from `pcbnew/zone_filler.cpp`.
//!
//! The C++ uses a circular doubly-linked list of heap-stable `VERTEX` nodes;
//! here the vertices live in an arena (`Vec`) and the links are indices.

use kicad_math::box2::Box2I;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;

const NIL: usize = usize::MAX;

struct Vertex {
    /// `VERTEX::i` — index in the original outline.
    i: i32,
    x: f64,
    y: f64,
    /// outline index (the `void* m_userData` in C++).
    user_data: usize,
    prev: usize,
    next: usize,
    /// Morton code (`VERTEX::z`).
    z: u32,
    prev_z: usize,
    next_z: usize,
}

/// `RESULTS` (zone_filler.cpp): a pair of vertices (by outline + vertex index)
/// to be connected.  Ordered like the C++ `operator<`.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ConnectResult {
    pub outline1: usize,
    pub outline2: usize,
    pub vertex1: i32,
    pub vertex2: i32,
}

/// `VERTEX_CONNECTOR` (zone_filler.cpp) on top of `VERTEX_SET`.
pub struct VertexConnector {
    bbox: Box2I,
    vertices: Vec<Vertex>,
    /// head of the circular list (C++ `m_vertices.front()`).
    dist: i32,
    results: Vec<ConnectResult>,
}

impl VertexConnector {
    /// `VERTEX_CONNECTOR( aBBox, aPolys, aDist )`.
    pub fn new(bbox: &Box2I, polys: &ShapePolySet, dist: i32) -> Self {
        let mut this = VertexConnector {
            bbox: *bbox,
            vertices: Vec::new(),
            dist,
            results: Vec::new(),
        };

        let mut tail = NIL;
        for i in 0..polys.outline_count() {
            tail = this.create_list(polys.outline(i), tail, i as usize);
        }

        if tail != NIL {
            this.update_list();
        }

        this
    }

    // ---- VERTEX_SET ----

    /// `VERTEX_SET::zOrder`.
    fn z_order(&self, x: f64, y: f64) -> u32 {
        let limit_x = ((x - self.bbox.get_x() as f64) / self.bbox.get_width() as f64).clamp(0.0, 1.0);
        let limit_y = ((y - self.bbox.get_y() as f64) / self.bbox.get_height() as f64).clamp(0.0, 1.0);

        let mut x = (limit_x * 32767.0) as u32;
        let mut y = (limit_y * 32767.0) as u32;

        x = (x | (x << 8)) & 0x00FF00FF;
        x = (x | (x << 4)) & 0x0F0F0F0F;
        x = (x | (x << 2)) & 0x33333333;
        x = (x | (x << 1)) & 0x55555555;

        y = (y | (y << 8)) & 0x00FF00FF;
        y = (y | (y << 4)) & 0x0F0F0F0F;
        y = (y | (y << 2)) & 0x33333333;
        y = (y | (y << 1)) & 0x55555555;

        x | (y << 1)
    }

    /// `VERTEX_SET::area( p, q, r )` (twice the signed area).
    fn tri_area(&self, p: usize, q: usize, r: usize) -> f64 {
        let (p, q, r) = (&self.vertices[p], &self.vertices[q], &self.vertices[r]);
        (q.y - p.y) * (r.x - q.x) - (q.x - p.x) * (r.y - q.y)
    }

    /// `VERTEX_SET::insertVertex`.
    fn insert_vertex(&mut self, index: i32, pt: Vector2I, last: usize, user_data: usize) -> usize {
        let id = self.vertices.len();
        self.vertices.push(Vertex {
            i: index,
            x: pt.x as f64,
            y: pt.y as f64,
            user_data,
            prev: NIL,
            next: NIL,
            z: 0,
            prev_z: NIL,
            next_z: NIL,
        });

        if last == NIL {
            self.vertices[id].prev = id;
            self.vertices[id].next = id;
        } else {
            let last_next = self.vertices[last].next;
            self.vertices[id].next = last_next;
            self.vertices[id].prev = last;
            self.vertices[last_next].prev = id;
            self.vertices[last].next = id;
        }
        id
    }

    /// `VERTEX_SET::createList` (simplification level 0).
    fn create_list(&mut self, points: &ShapeLineChain, tail_in: usize, user_data: usize) -> usize {
        let mut tail = tail_in;
        let mut sum = 0.0;

        // Check for winding order
        for i in 0..points.point_count() {
            let p1 = points.cpoint(i);
            let p2 = points.cpoint(i + 1);
            sum += (p2.x as f64 - p1.x as f64) * (p2.y as f64 + p1.y as f64);
        }

        let mut last_pt = Vector2I::new(0, 0);
        let mut first = true;

        let mut add_vertex = |this: &mut Self, i: i32, tail: &mut usize| {
            let pt = points.cpoint(i);
            let dx = (pt.x as i64) - (last_pt.x as i64);
            let dy = (pt.y as i64) - (last_pt.y as i64);

            // m_simplificationLevel == 0: drop only exact duplicates.
            if first || dx * dx + dy * dy > 0 {
                *tail = this.insert_vertex(i, pt, *tail, user_data);
                last_pt = pt;
                first = false;
            }
        };

        if sum > 0.0 {
            for i in (0..points.point_count()).rev() {
                add_vertex(self, i, &mut tail);
            }
        } else {
            for i in 0..points.point_count() {
                add_vertex(self, i, &mut tail);
            }
        }

        if tail != NIL && self.same_xy(tail, self.vertices[tail].next) {
            let tn = self.vertices[tail].next;
            self.remove(tn);
        }

        tail
    }

    fn same_xy(&self, a: usize, b: usize) -> bool {
        self.vertices[a].x == self.vertices[b].x && self.vertices[a].y == self.vertices[b].y
    }

    /// `VERTEX::remove`.
    fn remove(&mut self, p: usize) {
        let (prev, next, prev_z, next_z) = {
            let v = &self.vertices[p];
            (v.prev, v.next, v.prev_z, v.next_z)
        };

        self.vertices[next].prev = prev;
        self.vertices[prev].next = next;

        if prev_z != NIL {
            self.vertices[prev_z].next_z = next_z;
        }
        if next_z != NIL {
            self.vertices[next_z].prev_z = prev_z;
        }

        let v = &mut self.vertices[p];
        v.next = NIL;
        v.prev = NIL;
        v.next_z = NIL;
        v.prev_z = NIL;
    }

    /// `VERTEX::updateList` called on the construction tail; in the C++ the
    /// ZONE_FILLER calls `tail->updateList()`, which walks the whole ring.
    fn update_list(&mut self) {
        // The ring is shared by all vertices, so anchor at vertex 0's ring via
        // the last vertex that is still linked (the tail is always linked).
        let this_v = self.vertices.len() - 1;
        let mut p = self.vertices[this_v].next;

        while p != this_v {
            // Remove duplicates
            if self.same_xy(p, self.vertices[p].next) {
                p = self.vertices[p].prev;
                let pn = self.vertices[p].next;
                self.remove(pn);

                if p == self.vertices[p].next {
                    break;
                }
            }

            self.update_order(p);
            p = self.vertices[p].next;
        }

        self.update_order(this_v);
        self.z_sort(this_v);
    }

    /// `VERTEX::updateOrder`.
    fn update_order(&mut self, p: usize) {
        if self.vertices[p].z == 0 {
            self.vertices[p].z = self.z_order(self.vertices[p].x, self.vertices[p].y);
        }
    }

    /// `VERTEX::zSort`.
    fn z_sort(&mut self, this_v: usize) {
        let mut queue: Vec<usize> = vec![this_v];
        let mut p = self.vertices[this_v].next;
        while p != NIL && p != this_v {
            queue.push(p);
            p = self.vertices[p].next;
        }

        queue.sort_by(|&a, &b| {
            let va = &self.vertices[a];
            let vb = &self.vertices[b];
            va.z.cmp(&vb.z)
                .then(va.x.total_cmp(&vb.x))
                .then(va.y.total_cmp(&vb.y))
                .then(va.i.cmp(&vb.i))
        });

        let mut prev_elem = NIL;
        for &elem in &queue {
            if prev_elem != NIL {
                self.vertices[prev_elem].next_z = elem;
            }
            self.vertices[elem].prev_z = prev_elem;
            prev_elem = elem;
        }
        self.vertices[prev_elem].next_z = NIL;
    }

    /// `VERTEX::inTriangle`.
    fn in_triangle(&self, v: usize, a: usize, b: usize, c: usize) -> bool {
        let (v, a, b, c) = (
            &self.vertices[v],
            &self.vertices[a],
            &self.vertices[b],
            &self.vertices[c],
        );
        (c.x - v.x) * (a.y - v.y) - (a.x - v.x) * (c.y - v.y) >= 0.0
            && (a.x - v.x) * (b.y - v.y) - (b.x - v.x) * (a.y - v.y) >= 0.0
            && (b.x - v.x) * (c.y - v.y) - (c.x - v.x) * (b.y - v.y) >= 0.0
    }

    /// `VERTEX::isEar( aMatchUserData )`.
    fn is_ear(&self, b: usize, match_user_data: bool) -> bool {
        let user_data = self.vertices[b].user_data;
        let mut a = self.vertices[b].prev;
        let mut c = self.vertices[b].next;

        if match_user_data {
            while self.vertices[a].user_data != user_data {
                a = self.vertices[a].prev;
            }
            while self.vertices[c].user_data != user_data {
                c = self.vertices[c].next;
            }
        }

        // If the area >= 0, then the three points form a concave sequence
        // with b as the reflex point
        if self.tri_area(a, b, c) >= 0.0 {
            return false;
        }

        let (ax, ay) = (self.vertices[a].x, self.vertices[a].y);
        let (bx, by) = (self.vertices[b].x, self.vertices[b].y);
        let (cx, cy) = (self.vertices[c].x, self.vertices[c].y);

        // triangle bbox
        let min_tx = ax.min(bx).min(cx);
        let min_ty = ay.min(by).min(cy);
        let max_tx = ax.max(bx).max(cx);
        let max_ty = ay.max(by).max(cy);

        let min_z = self.z_order(min_tx, min_ty);
        let max_z = self.z_order(max_tx, max_ty);

        // first look for points inside the triangle in increasing z-order
        let mut p = self.vertices[b].next_z;
        while p != NIL && self.vertices[p].z <= max_z {
            if (!match_user_data || self.vertices[p].user_data == user_data)
                && p != a
                && p != c
                && self.in_triangle(p, a, b, c)
                && self.tri_area(self.vertices[p].prev, p, self.vertices[p].next) >= 0.0
            {
                return false;
            }
            p = self.vertices[p].next_z;
        }

        // then look for points in decreasing z-order
        let mut p = self.vertices[b].prev_z;
        while p != NIL && self.vertices[p].z >= min_z {
            if (!match_user_data || self.vertices[p].user_data == user_data)
                && p != a
                && p != c
                && self.in_triangle(p, a, b, c)
                && self.tri_area(self.vertices[p].prev, p, self.vertices[p].next) >= 0.0
            {
                return false;
            }
            p = self.vertices[p].prev_z;
        }

        true
    }

    // ---- VERTEX_CONNECTOR ----

    /// `VERTEX_CONNECTOR::getPoint`.
    fn get_point(&self, pt: usize) -> Option<usize> {
        let (ptx, pty) = (self.vertices[pt].x, self.vertices[pt].y);
        let dist = self.dist as f64;

        // z-order range for the current point ± limit bounding box
        let max_z = self.z_order(ptx + dist, pty + dist);
        let min_z = self.z_order(ptx - dist, pty - dist);
        let limit2 = (self.dist as i64 * self.dist as i64) as f64;

        let mut min_dist = f64::MAX;
        let mut retval = None;

        let mut check_pt = |this: &Self, p: usize, min_dist: &mut f64, retval: &mut Option<usize>| {
            let dx = this.vertices[p].x - ptx;
            let dy = this.vertices[p].y - pty;
            let dist2 = dx * dx + dy * dy;

            if dist2 > 0.0 && dist2 < limit2 && dist2 < *min_dist && this.is_ear(p, true) {
                *min_dist = dist2;
                *retval = Some(p);
            }
        };

        // first look for points in increasing z-order
        let mut p = self.vertices[pt].next_z;
        while p != NIL && self.vertices[p].z <= max_z {
            check_pt(self, p, &mut min_dist, &mut retval);
            p = self.vertices[p].next_z;
        }

        let mut p = self.vertices[pt].prev_z;
        while p != NIL && self.vertices[p].z >= min_z {
            check_pt(self, p, &mut min_dist, &mut retval);
            p = self.vertices[p].prev_z;
        }

        retval
    }

    /// `VERTEX_CONNECTOR::FindResults`.
    pub fn find_results(&mut self) {
        if self.vertices.is_empty() {
            return;
        }

        // C++ starts from m_vertices.front().next and iterates until reaching
        // the front again.
        let front = 0usize;

        // NOTE(kicad parity): if the arena-front vertex was unlinked as a
        // duplicate the C++ would walk a broken ring (UB); bail out instead.
        if self.vertices[front].next == NIL {
            return;
        }

        let mut p = self.vertices[front].next;
        let mut visited: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        let mut result_set: std::collections::BTreeSet<ConnectResult> =
            std::collections::BTreeSet::new();

        while p != front {
            // Skip points that are concave
            if !self.is_ear(p, false) {
                p = self.vertices[p].next;
                continue;
            }

            if !visited.contains(&p) {
                if let Some(q) = self.get_point(p) {
                    visited.insert(p);

                    let result = ConnectResult {
                        outline1: self.vertices[p].user_data,
                        outline2: self.vertices[q].user_data,
                        vertex1: self.vertices[p].i,
                        vertex2: self.vertices[q].i,
                    };

                    if !visited.contains(&q) && result_set.insert(result) {
                        // We don't want to connect multiple points in the same
                        // vicinity, so skip 2 points before and after each
                        // point and match.
                        let pp = self.vertices[p].prev;
                        visited.insert(pp);
                        visited.insert(self.vertices[pp].prev);
                        let pn = self.vertices[p].next;
                        visited.insert(pn);
                        visited.insert(self.vertices[pn].next);

                        let qp = self.vertices[q].prev;
                        visited.insert(qp);
                        visited.insert(self.vertices[qp].prev);
                        let qn = self.vertices[q].next;
                        visited.insert(qn);
                        visited.insert(self.vertices[qn].next);

                        visited.insert(q);
                    }
                }
            }

            p = self.vertices[p].next;
        }

        self.results = result_set.into_iter().collect();
    }

    /// `VERTEX_CONNECTOR::GetResults` (already sorted like `std::set<RESULTS>`).
    pub fn results(&self) -> &[ConnectResult] {
        &self.results
    }
}
