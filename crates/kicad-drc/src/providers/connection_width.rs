//! Port of `drc_test_provider_connection_width.cpp` — the minimum-connection
//! ("neck") width check. Emits `DRCE_CONNECTION_WIDTH`.
//!
//! The C++ gathers all copper per (netcode, layer) into a merged, fractured
//! `SHAPE_POLY_SET`, then for each distinct rule min-width `W` runs a
//! `POLYGON_TEST` (a `VERTEX_SET` subclass) that walks each outline finding
//! reflex-vertex pairs closer than `W − epsilon` whose protrusions on both
//! sides are "substantial" (a genuine narrow connection). Each neck is
//! confirmed by hit-testing the midpoint to find the contributing board items,
//! re-evaluating the rules, and reporting iff the governing `Min() == W`.
//!
//! This module ports the **`POLYGON_TEST` algorithm** faithfully
//! (`FindPairs` → `getKink` → `isSubstantial`, with the `VERTEX_SET`
//! `createList`/`zOrder`/`locallyInside`/outline-walk machinery). The copper
//! gathering + `Fracture()` and the midpoint hit-test (which board items are
//! present + their constraint) are board-model operations owned by the host;
//! the host supplies the per-(net,layer) fractured outlines and a confirmation
//! callback. See COVERAGE.md.

use kicad_math::seg::Seg;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::format_msg_distance;

/// A confirmed neck candidate handed to the host for rule re-evaluation.
pub struct NeckCandidate {
    /// Neck midpoint (marker position).
    pub location: Vector2I,
    /// Neck endpoints.
    pub span_a: Vector2I,
    pub span_b: Vector2I,
    /// Actual neck width `|span_a - span_b|`.
    pub dist: i32,
    /// The min-width pass that found this neck (`aMinWidth`).
    pub min_width: i32,
}

/// The host's confirmation of a neck candidate: the contributing item UUIDs,
/// the resolved constraint's `Min()`, name, parent-rule name, and the layer
/// description appended to the message.
pub struct NeckConfirmation {
    pub item_uuids: Vec<String>,
    pub constraint_min: i32,
    pub constraint_name: String,
    pub violating_rule: Option<String>,
    pub layer_desc: String,
}

/// One per-(net, layer) work unit: the fractured copper outlines and the layer
/// description for messages.
pub struct NetLayerPolys {
    pub outlines: Vec<ShapeLineChain>,
}

/// `DRC_TEST_PROVIDER_CONNECTION_WIDTH`.
///
/// `confirm` mirrors the C++ midpoint hit-test + `EvalRules`: given a neck
/// candidate it returns `Some(confirmation)` iff contributing copper is present
/// AND the governing constraint's `Min()` equals `candidate.min_width` (so the
/// neck is reported by exactly the matching min-width pass).
/// The host's neck-confirmation callback (midpoint hit-test + `EvalRules`).
pub type ConfirmFn<'a> = Box<dyn Fn(&NeckCandidate) -> Option<NeckConfirmation> + 'a>;

pub struct ConnectionWidthProvider<'a> {
    datasets: Vec<NetLayerPolys>,
    /// Distinct rule min-widths (`QueryDistinctConstraints`).
    distinct_min_widths: Vec<i32>,
    /// `epsilon` already doubled per the C++ (`2 * (DRCEpsilon + maxError + extra)`).
    epsilon: i32,
    confirm: ConfirmFn<'a>,
}

impl<'a> ConnectionWidthProvider<'a> {
    pub fn new(
        datasets: Vec<NetLayerPolys>,
        distinct_min_widths: Vec<i32>,
        epsilon: i32,
        confirm: ConfirmFn<'a>,
    ) -> Self {
        ConnectionWidthProvider { datasets, distinct_min_widths, epsilon, confirm }
    }
}

impl DrcTestProvider for ConnectionWidthProvider<'_> {
    fn name(&self) -> &str {
        "copper width"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        for dataset in &self.datasets {
            for &min_width in &self.distinct_min_widths {
                if min_width - self.epsilon <= 0 {
                    continue;
                }
                let test_width = min_width - self.epsilon;

                for chain in &dataset.outlines {
                    let mut test = PolygonTest::new(test_width);
                    let pairs = test.find_pairs(chain);

                    for (i, j) in pairs {
                        let a = chain.cpoint(i);
                        let b = chain.cpoint(j);
                        let span = Seg::new(a, b);
                        let location =
                            Vector2I::new((span.a.x + span.b.x) / 2, (span.a.y + span.b.y) / 2);
                        let dist = (span.a - span.b).euclidean_norm();

                        let cand = NeckCandidate {
                            location,
                            span_a: span.a,
                            span_b: span.b,
                            dist,
                            min_width,
                        };

                        if let Some(conf) = (self.confirm)(&cand) {
                            if conf.constraint_min != min_width {
                                continue;
                            }
                            let mut drc = DrcViolation::create(DrcCode::ConnectionWidth);
                            let mut msg = format_msg_distance(
                                "({} minimum connection width {}; actual {})",
                                &conf.constraint_name,
                                conf.constraint_min,
                                dist,
                            );
                            msg.push(' ');
                            msg.push_str(&conf.layer_desc);
                            drc.error_message = msg;
                            drc.set_items(conf.item_uuids);
                            if let Some(rule) = conf.violating_rule {
                                drc.set_violating_rule(rule);
                            }
                            ctx.report_violation(drc);
                        }
                    }
                }
            }
        }
        true
    }
}

// ---------------------------------------------------------------------------
// POLYGON_TEST / VERTEX_SET port (libs/kimath/.../vertex_set.{h,cpp})
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Vertex {
    /// Original chain index (`CPoint(i)`).
    i: i32,
    x: f64,
    y: f64,
    z: u32,
    next: usize,
    prev: usize,
    next_z: Option<usize>,
    prev_z: Option<usize>,
}

/// `POLYGON_TEST : VERTEX_SET`.
struct PolygonTest {
    limit: i32,
    vertices: Vec<Vertex>,
    bbox_left: f64,
    bbox_top: f64,
    bbox_w: f64,
    bbox_h: f64,
}

impl PolygonTest {
    fn new(limit: i32) -> Self {
        PolygonTest {
            limit,
            vertices: Vec::new(),
            bbox_left: 0.0,
            bbox_top: 0.0,
            bbox_w: 0.0,
            bbox_h: 0.0,
        }
    }

    /// `VERTEX_SET::zOrder` — 15-bit-per-axis Morton code over the bbox.
    fn z_order(&self, x: f64, y: f64) -> u32 {
        let mut a = if self.bbox_w > 0.0 {
            (((x - self.bbox_left) / self.bbox_w).clamp(0.0, 1.0) * 32767.0) as u32
        } else {
            0
        };
        let mut b = if self.bbox_h > 0.0 {
            (((y - self.bbox_top) / self.bbox_h).clamp(0.0, 1.0) * 32767.0) as u32
        } else {
            0
        };

        a = (a | (a << 8)) & 0x00FF00FF;
        a = (a | (a << 4)) & 0x0F0F0F0F;
        a = (a | (a << 2)) & 0x33333333;
        a = (a | (a << 1)) & 0x55555555;

        b = (b | (b << 8)) & 0x00FF00FF;
        b = (b | (b << 4)) & 0x0F0F0F0F;
        b = (b | (b << 2)) & 0x33333333;
        b = (b | (b << 1)) & 0x55555555;

        a | (b << 1)
    }

    /// `FindPairs`: returns the set of `(i, j)` chain-index neck pairs.
    fn find_pairs(&mut self, chain: &ShapeLineChain) -> Vec<(i32, i32)> {
        self.vertices.clear();

        let bbox = chain.bbox(0);
        self.bbox_left = bbox.get_left() as f64;
        self.bbox_top = bbox.get_top() as f64;
        self.bbox_w = bbox.get_width() as f64;
        self.bbox_h = bbox.get_height() as f64;

        self.create_list(chain);

        if self.vertices.is_empty() {
            return Vec::new();
        }

        self.update_list();

        let mut hits: std::collections::BTreeSet<(i32, i32)> = std::collections::BTreeSet::new();
        let mut all_hits: std::collections::HashSet<usize> = std::collections::HashSet::new();

        let front = 0usize;
        let mut p = self.vertices[front].next;
        while p != front {
            if all_hits.is_empty() || !all_hits.contains(&p) {
                if let Some(m) = self.get_kink(p) {
                    if !all_hits.contains(&m) {
                        let pi = self.vertices[p].i;
                        let mi = self.vertices[m].i;
                        if hits.insert((pi, mi)) {
                            all_hits.insert(p);
                            all_hits.insert(m);
                            all_hits.insert(self.vertices[p].next);
                            all_hits.insert(self.vertices[p].prev);
                            all_hits.insert(self.vertices[m].next);
                            all_hits.insert(self.vertices[m].prev);
                        }
                    }
                }
            }
            p = self.vertices[p].next;
        }

        hits.into_iter().collect()
    }

    /// `VERTEX_SET::createList` with `m_simplificationLevel = 0` (winding
    /// normalisation + exact-duplicate drop only).
    fn create_list(&mut self, chain: &ShapeLineChain) {
        let n = chain.point_count();
        if n == 0 {
            return;
        }

        // Shoelace sum for winding.
        let mut sum = 0.0_f64;
        for i in 0..n {
            let p1 = chain.cpoint(i);
            let p2 = chain.cpoint(i + 1);
            sum += (p2.x as f64 - p1.x as f64) * (p2.y as f64 + p1.y as f64);
        }

        let order: Vec<i32> = if sum > 0.0 {
            (0..n).rev().collect()
        } else {
            (0..n).collect()
        };

        let mut last: Option<(i32, i32)> = None;
        for &idx in &order {
            let pt = chain.cpoint(idx);
            // m_simplificationLevel == 0: drop only exact duplicate of previous.
            if let Some((lx, ly)) = last {
                if pt.x == lx && pt.y == ly {
                    continue;
                }
            }
            let v = Vertex {
                i: idx,
                x: pt.x as f64,
                y: pt.y as f64,
                z: 0,
                next: 0,
                prev: 0,
                next_z: None,
                prev_z: None,
            };
            self.vertices.push(v);
            last = Some((pt.x, pt.y));
        }

        let count = self.vertices.len();
        if count == 0 {
            return;
        }

        // Drop trailing duplicate of head (createList's tail == head check).
        if count > 1 {
            let head = &self.vertices[0];
            let tail = &self.vertices[count - 1];
            if head.x == tail.x && head.y == tail.y {
                self.vertices.pop();
            }
        }

        // Wire the circular next/prev ring.
        let count = self.vertices.len();
        for k in 0..count {
            self.vertices[k].next = (k + 1) % count;
            self.vertices[k].prev = (k + count - 1) % count;
        }
    }

    /// `updateList` + `zSort`: compute z-order, build the prev/next-Z list.
    fn update_list(&mut self) {
        let count = self.vertices.len();
        for k in 0..count {
            let (x, y) = (self.vertices[k].x, self.vertices[k].y);
            self.vertices[k].z = self.z_order(x, y);
        }

        // zSort: order indices by (z, x, y, i), then link prevZ/nextZ.
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|&a, &b| {
            let va = &self.vertices[a];
            let vb = &self.vertices[b];
            va.z.cmp(&vb.z)
                .then(va.x.partial_cmp(&vb.x).unwrap_or(std::cmp::Ordering::Equal))
                .then(va.y.partial_cmp(&vb.y).unwrap_or(std::cmp::Ordering::Equal))
                .then(va.i.cmp(&vb.i))
        });

        for w in 0..count {
            let cur = order[w];
            self.vertices[cur].prev_z = if w > 0 { Some(order[w - 1]) } else { None };
            self.vertices[cur].next_z = if w + 1 < count { Some(order[w + 1]) } else { None };
        }
    }

    fn same_point(&self, a: usize, b: usize) -> bool {
        self.vertices[a].x == self.vertices[b].x && self.vertices[a].y == self.vertices[b].y
    }

    /// `VERTEX_SET::area(p,q,r)` — twice the signed area.
    fn area(&self, p: usize, q: usize, r: usize) -> f64 {
        let (py, px) = (self.vertices[p].y, self.vertices[p].x);
        let (qy, qx) = (self.vertices[q].y, self.vertices[q].x);
        let (ry, rx) = (self.vertices[r].y, self.vertices[r].x);
        (qy - py) * (rx - qx) - (qx - px) * (ry - qy)
    }

    /// Outline-walk helpers. With a non-self-touching fractured outline the
    /// bridge-skip degenerates to the plain ring step; we walk the ring and
    /// hop over coincident (bridge) points.
    fn next_outline(&self, v: usize) -> usize {
        let nxt = self.vertices[v].next;
        if self.same_point(v, nxt) {
            self.vertices[nxt].next
        } else {
            nxt
        }
    }

    fn prev_outline(&self, v: usize) -> usize {
        let prv = self.vertices[v].prev;
        if self.same_point(v, prv) {
            self.vertices[prv].prev
        } else {
            prv
        }
    }

    /// `VERTEX_SET::locallyInside(a, b)`.
    fn locally_inside(&self, a: usize, b: usize) -> bool {
        let an = self.next_outline(a);
        let ap = self.prev_outline(a);

        if self.area(ap, a, an) < 0.0 {
            self.area(a, b, an) >= 0.0 && self.area(a, ap, b) >= 0.0
        } else {
            self.area(a, b, ap) < 0.0 || self.area(a, an, b) < 0.0
        }
    }

    /// `POLYGON_TEST::getKink`.
    fn get_kink(&self, pt: usize) -> Option<usize> {
        let prev = self.vertices[pt].prev;
        let next = self.vertices[pt].next;
        if self.locally_inside(prev, next) {
            return None;
        }

        let limit = self.limit as f64;
        let max_z = self.z_order(self.vertices[pt].x + limit, self.vertices[pt].y + limit);
        let min_z = self.z_order(self.vertices[pt].x - limit, self.vertices[pt].y - limit);
        let limit2 = (self.limit as i64) * (self.limit as i64);

        let mut min_dist = i64::MAX;
        let mut retval: Option<usize> = None;

        // forward in z
        let mut cur = self.vertices[pt].next_z;
        while let Some(p) = cur {
            if self.vertices[p].z > max_z {
                break;
            }
            self.consider(pt, p, limit2, &mut min_dist, &mut retval);
            cur = self.vertices[p].next_z;
        }

        // backward in z
        let mut cur = self.vertices[pt].prev_z;
        while let Some(p) = cur {
            if self.vertices[p].z < min_z {
                break;
            }
            self.consider(pt, p, limit2, &mut min_dist, &mut retval);
            cur = self.vertices[p].prev_z;
        }

        retval
    }

    fn consider(
        &self,
        pt: usize,
        p: usize,
        limit2: i64,
        min_dist: &mut i64,
        retval: &mut Option<usize>,
    ) {
        let delta_i = (self.vertices[p].i - self.vertices[pt].i).abs();
        let dx = self.vertices[p].x - self.vertices[pt].x;
        let dy = self.vertices[p].y - self.vertices[pt].y;
        let dist2 = (dx * dx + dy * dy) as i64;

        if delta_i > 1
            && dist2 < limit2
            && dist2 < *min_dist
            && dist2 > 0
            && self.locally_inside(p, pt)
            && self.is_substantial(p, pt)
            && self.is_substantial(pt, p)
        {
            *min_dist = dist2;
            *retval = Some(p);
        }
    }

    /// `POLYGON_TEST::isSubstantial(aA, aB)`.
    // The two walk-loop conditions mirror the C++ `while` guards verbatim for
    // reviewability; keep the un-simplified boolean form.
    #[allow(clippy::nonminimal_bool)]
    fn is_substantial(&self, a: usize, b: usize) -> bool {
        let limit = self.limit as f64;
        let total = self.vertices.len();

        // Forward.
        let p0 = a;
        let mut x_change = false;
        let mut y_change = false;
        let mut checked = 0usize;
        let mut p = self.next_outline(p0);

        while !self.same_point(p, b)
            && !self.same_point(p, a)
            && checked < total
            && !(x_change && y_change)
        {
            if (self.vertices[p].x - self.vertices[p0].x).abs() > limit {
                x_change = true;
            }
            if (self.vertices[p].y - self.vertices[p0].y).abs() > limit {
                y_change = true;
            }
            p = self.next_outline(p);
            checked += 1;
        }

        if checked >= total {
            return false; // wxCHECK_MSG fail-safe.
        }

        if !self.same_point(p, a) && (!x_change || !y_change) {
            return false;
        }

        // Backward.
        p = self.prev_outline(p0);
        x_change = false;
        y_change = false;
        checked = 0;

        while !self.same_point(p, b)
            && !self.same_point(p, a)
            && checked < total
            && !(x_change && y_change)
        {
            if (self.vertices[p].x - self.vertices[p0].x).abs() > limit {
                x_change = true;
            }
            if (self.vertices[p].y - self.vertices[p0].y).abs() > limit {
                y_change = true;
            }
            p = self.prev_outline(p);
            checked += 1;
        }

        if checked >= total {
            return false;
        }

        self.same_point(p, a) || (x_change && y_change)
    }
}
