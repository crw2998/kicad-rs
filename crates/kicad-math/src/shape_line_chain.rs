//! Ported from `libs/kimath/include/geometry/shape_line_chain.h` and
//! `libs/kimath/src/geometry/shape_line_chain.cpp`.
//!
//! `SHAPE_LINE_CHAIN`: a polyline of points with optional *arc metadata*.
//! Each point carries a pair of arc indices (`m_shapes` in the C++); `-1`
//! (`SHAPE_IS_PT`) means "plain point".  The second element is only used when
//! a point is shared between two consecutive arcs.
//!
//! The `SHAPE_LINE_CHAIN_BASE` C++ class is modelled by the [`LineChainBase`]
//! trait (point-in-polygon, edge tests and the base collision routines), which
//! is also implemented by `SHAPE_SIMPLE` and the triangulation triangles.

use crate::box2::Box2I;
use crate::eda_angle::EdaAngle;
use crate::seg::{Ecoord, Seg};
use crate::shape::{Shape, ShapeType};
use crate::shape_arc::{FlipDirection, ShapeArc};
use crate::trigo::test_segment_hit;
use crate::util::rescale_i32;
use crate::vector2d::{Vector2D, Vector2I, Vector2L};

/// `SHAPE_LINE_CHAIN::SHAPE_IS_PT`
pub const SHAPE_IS_PT: i32 = -1;

/// `SHAPE_LINE_CHAIN::SHAPES_ARE_PT`
pub const SHAPES_ARE_PT: (i32, i32) = (SHAPE_IS_PT, SHAPE_IS_PT);

/// `getArcPolygonizationMaxError()`
pub fn arc_polygonization_max_error() -> i32 {
    ShapeArc::default_accuracy_for_pcb() / 5
}

/// `alg::run_on_pair`
#[inline]
fn run_on_pair(pair: &mut (i32, i32), mut f: impl FnMut(&mut i32)) {
    f(&mut pair.0);
    f(&mut pair.1);
}

/// `alg::pair_contains`
#[inline]
fn pair_contains(pair: (i32, i32), v: i32) -> bool {
    pair.0 == v || pair.1 == v
}

/// `SHAPE_LINE_CHAIN::INTERSECTION`: an intersection between two line chains
/// (or a chain and a segment).
#[derive(Copy, Clone, Debug)]
pub struct Intersection {
    /// Point of intersection between our and their.
    pub p: Vector2I,
    /// Index of the intersecting corner/segment in the 'our' (`self`) line.
    pub index_our: i32,
    /// Index of the intersecting corner/segment in the 'their' line.
    pub index_their: i32,
    /// When true, the corner `[index_our]` of the 'our' line lies exactly on 'their' line.
    pub is_corner_our: bool,
    /// When true, the corner `[index_their]` of the 'their' line lies exactly on 'our' line.
    pub is_corner_their: bool,
    /// Auxiliary flag used by intersection-refining code.
    pub valid: bool,
}

impl Default for Intersection {
    fn default() -> Self {
        Intersection {
            p: Vector2I::default(),
            index_our: -1,
            index_their: -1,
            is_corner_our: false,
            is_corner_their: false,
            valid: false,
        }
    }
}

/// `SHAPE_LINE_CHAIN_BASE`: the minimal interface shared by `SHAPE_LINE_CHAIN`,
/// `SHAPE_SIMPLE` and `TRIANGULATED_POLYGON::TRI`, with the C++ base-class
/// algorithms as provided methods.
pub trait LineChainBase {
    fn get_point(&self, index: i32) -> Vector2I;
    fn get_segment(&self, index: i32) -> Seg;
    fn get_point_count(&self) -> usize;
    fn get_segment_count(&self) -> usize;
    fn is_closed_chain(&self) -> bool;

    /// `Type()` of the implementor (`SH_LINE_CHAIN`, `SH_SIMPLE`, ...).
    fn chain_shape_type(&self) -> ShapeType;

    /// Downcast hook used by the collision code (replaces the C++ `dynamic_cast`).
    fn as_line_chain(&self) -> Option<&ShapeLineChain> {
        None
    }

    /// `SHAPE_LINE_CHAIN_BASE::PointInside`
    fn point_inside(&self, pt: Vector2I, accuracy: i32, _use_bbox_cache: bool) -> bool {
        // NOTE(kicad parity): the bbox-cache early-out is only used when a cached
        // bbox exists; the trait implementors that need it override this method.
        if !self.is_closed_chain() || self.get_point_count() < 3 {
            return false;
        }

        let point_count = self.get_point_count() as i32;
        let mut inside = false;

        let mut i = 0;
        while i < point_count {
            let p1 = self.get_point(i);
            i += 1;
            let p2 = self.get_point(if i == point_count { 0 } else { i });
            let diff = p2 - p1;

            if diff.y == 0 {
                continue;
            }

            let d = rescale_i32(diff.x, pt.y - p1.y, diff.y);

            if ((p1.y >= pt.y) != (p2.y >= pt.y)) && (pt.x - p1.x < d) {
                inside = !inside;
            }
        }

        if accuracy <= 1 {
            inside
        } else {
            inside || self.point_on_edge(pt, accuracy)
        }
    }

    /// `SHAPE_LINE_CHAIN_BASE::PointOnEdge`
    fn point_on_edge(&self, pt: Vector2I, accuracy: i32) -> bool {
        self.edge_containing_point(pt, accuracy) >= 0
    }

    /// `SHAPE_LINE_CHAIN_BASE::EdgeContainingPoint`
    fn edge_containing_point(&self, pt: Vector2I, accuracy: i32) -> i32 {
        let threshold = accuracy + 1;
        let threshold_sq = threshold as i64 * threshold as i64;
        let point_count = self.get_point_count();

        if point_count == 0 {
            return -1;
        } else if point_count == 1 {
            let dist_sq = self.get_point(0).squared_distance(pt);
            return if dist_sq <= threshold_sq { 0 } else { -1 };
        }

        let seg_count = self.get_segment_count();

        for i in 0..seg_count {
            let s = self.get_segment(i as i32);

            if s.a == pt || s.b == pt {
                return i as i32;
            }

            if s.squared_distance(pt) <= threshold_sq {
                return i as i32;
            }
        }

        -1
    }

    /// `SHAPE_LINE_CHAIN_BASE::SquaredDistance`
    fn squared_distance(&self, p: Vector2I, outline_only: bool) -> Ecoord {
        let mut d = i64::MAX;

        if self.is_closed_chain() && self.point_inside(p, 0, false) && !outline_only {
            return 0;
        }

        for s in 0..self.get_segment_count() {
            d = d.min(self.get_segment(s as i32).squared_distance(p));
        }

        d
    }

    /// `SHAPE_LINE_CHAIN_BASE::Collide( const VECTOR2I& ... )`
    fn collide_point_base(
        &self,
        p: Vector2I,
        clearance: i32,
        mut actual: Option<&mut i32>,
        mut location: Option<&mut Vector2I>,
    ) -> bool {
        if self.is_closed_chain() && self.point_inside(p, clearance, false) {
            if let Some(loc) = location.as_deref_mut() {
                *loc = p;
            }
            if let Some(act) = actual.as_deref_mut() {
                *act = 0;
            }
            return true;
        }

        let mut closest_dist_sq: Ecoord = i64::MAX;
        let clearance_sq = Seg::square(clearance);
        let mut nearest = Vector2I::default();

        for i in 0..self.get_segment_count() {
            let s = self.get_segment(i as i32);
            let pn = s.nearest_point(p);
            let dist_sq = (pn - p).squared_euclidean_norm();

            if dist_sq < closest_dist_sq {
                nearest = pn;
                closest_dist_sq = dist_sq;

                if closest_dist_sq == 0 {
                    break;
                }

                // If we're not looking for aActual then any collision will do
                if closest_dist_sq < clearance_sq && actual.is_none() {
                    break;
                }
            }
        }

        if closest_dist_sq == 0 || closest_dist_sq < clearance_sq {
            if let Some(loc) = location {
                *loc = nearest;
            }
            if let Some(act) = actual {
                *act = (closest_dist_sq as f64).sqrt() as i32;
            }
            return true;
        }

        false
    }

    /// `SHAPE_LINE_CHAIN_BASE::Collide( const SEG& ... )`
    fn collide_seg_base(
        &self,
        seg: &Seg,
        clearance: i32,
        mut actual: Option<&mut i32>,
        mut location: Option<&mut Vector2I>,
    ) -> bool {
        if self.is_closed_chain() && self.point_inside(seg.a, 0, false) {
            if let Some(loc) = location.as_deref_mut() {
                *loc = seg.a;
            }
            if let Some(act) = actual.as_deref_mut() {
                *act = 0;
            }
            return true;
        }

        let mut closest_dist_sq: Ecoord = i64::MAX;
        let clearance_sq = Seg::square(clearance);
        let mut nearest = Vector2I::default();

        for i in 0..self.get_segment_count() {
            let s = self.get_segment(i as i32);
            let dist_sq = s.squared_distance_seg(seg);

            if dist_sq < closest_dist_sq {
                if location.is_some() {
                    nearest = s.nearest_point_seg(seg);
                }

                closest_dist_sq = dist_sq;

                if closest_dist_sq == 0 {
                    break;
                }

                if closest_dist_sq < clearance_sq && actual.is_none() {
                    break;
                }
            }
        }

        if closest_dist_sq == 0 || closest_dist_sq < clearance_sq {
            if let Some(loc) = location {
                *loc = nearest;
            }
            if let Some(act) = actual {
                *act = (closest_dist_sq as f64).sqrt() as i32;
            }
            return true;
        }

        false
    }
}

/// `SHAPE_LINE_CHAIN`
#[derive(Clone, Debug, Default)]
pub struct ShapeLineChain {
    /// array of vertices
    points: Vec<Vector2I>,
    /// arc-index pairs (see C++ `m_shapes` docs)
    shapes: Vec<(i32, i32)>,
    arcs: Vec<ShapeArc>,
    /// is the line chain closed?
    closed: bool,
    /// width of the segments (for BBox calculations)
    width: i32,
    /// cached bounding box
    bbox: Box2I,
}

impl PartialEq for ShapeLineChain {
    /// C++ `operator!=` inverted: equal point counts and equal points.
    fn eq(&self, other: &Self) -> bool {
        if self.point_count() != other.point_count() {
            return false;
        }
        for i in 0..self.point_count() {
            if self.cpoint(i) != other.cpoint(i) {
                return false;
            }
        }
        true
    }
}

impl ShapeLineChain {
    pub fn new() -> Self {
        Self::default()
    }

    /// `SHAPE_LINE_CHAIN( const std::vector<int>& )`
    pub fn from_ints(v: &[i32]) -> Self {
        let mut chain = Self::new();
        let mut i = 0;
        while i + 1 < v.len() {
            chain.append_xy(v[i], v[i + 1]);
            i += 2;
        }
        chain
    }

    /// `SHAPE_LINE_CHAIN( const std::vector<VECTOR2I>&, bool )`
    pub fn from_points(v: &[Vector2I], closed: bool) -> Self {
        let mut chain = Self {
            points: v.to_vec(),
            shapes: vec![SHAPES_ARE_PT; v.len()],
            ..Self::default()
        };
        chain.set_closed(closed);
        chain
    }

    /// `SHAPE_LINE_CHAIN( const SHAPE_ARC&, bool, std::optional<int> )`
    pub fn from_arc(arc: &ShapeArc, closed: bool, max_error: Option<i32>) -> Self {
        let mut chain = Self {
            width: arc.get_width(),
            ..Self::default()
        };
        match max_error {
            Some(err) => chain.append_arc_with_accuracy(arc, err),
            None => chain.append_arc(arc),
        }
        chain.set_closed(closed);
        chain
    }

    /// `SHAPE_LINE_CHAIN( const Clipper2Lib::Path64&, zValues, arcBuffer )`:
    /// rebuild a chain from a boolean-op result path.  `path` carries an
    /// optional "z value" per point: a pair of indices into `arc_buffer`
    /// (`(-1, -1)` for plain points).
    pub fn from_path_with_arcs(
        path: &[(Vector2I, (i32, i32))],
        arc_buffer: &[ShapeArc],
    ) -> Self {
        let mut chain = Self {
            closed: true,
            ..Self::default()
        };

        let mut loaded_arcs: std::collections::BTreeMap<i32, i32> = std::collections::BTreeMap::new();

        let mut load_arc = |arc_index: i32, arcs: &mut Vec<ShapeArc>| -> i32 {
            if arc_index == SHAPE_IS_PT {
                return SHAPE_IS_PT;
            }
            if let Some(local) = loaded_arcs.get(&arc_index) {
                return *local;
            }
            let local = arcs.len() as i32;
            loaded_arcs.insert(arc_index, local);
            arcs.push(arc_buffer[arc_index as usize].clone());
            local
        };

        for (p, z) in path {
            let before = chain.points.len();
            chain.append(*p);

            // Append() can drop duplicate contiguous points; only set shape info
            // for points that were actually added (mirrors the C++ indexing by ii,
            // which assumes no duplicates are returned by Clipper).
            if chain.points.len() == before {
                continue;
            }

            let ii = chain.points.len() - 1;
            chain.shapes[ii].0 = load_arc(z.0, &mut chain.arcs);
            chain.shapes[ii].1 = load_arc(z.1, &mut chain.arcs);
        }

        chain.fix_indices_rotation();
        chain
    }

    /// `convertToClipper2`: return the chain's points in the required
    /// orientation together with per-point arc-index pairs offset by the
    /// current size of `arc_buffer`; appends this chain's arcs to `arc_buffer`.
    pub(crate) fn convert_to_clipper2(
        &self,
        required_orientation: bool,
        arc_buffer: &mut Vec<ShapeArc>,
    ) -> Vec<(Vector2I, (i32, i32))> {
        let orientation = self.area(false) >= 0.0;
        let shape_offset = arc_buffer.len() as i32;

        let input: ShapeLineChain = if orientation != required_orientation {
            self.reverse()
        } else {
            self.clone()
        };

        let mut path = Vec::with_capacity(input.points.len());

        for i in 0..input.points.len() {
            let mut z = input.shapes[i];
            run_on_pair(&mut z, |v| {
                if *v >= 0 {
                    *v += shape_offset;
                }
            });
            path.push((input.points[i], z));
        }

        arc_buffer.extend(input.arcs.iter().cloned());

        path
    }

    /// `fixIndicesRotation`: rotate the points so no arc is split across the
    /// wrap-around point.
    pub(crate) fn fix_indices_rotation(&mut self) {
        if self.shapes.len() != self.points.len() || self.shapes.len() <= 1 {
            return;
        }

        let mut rotations = 0usize;

        while self.arc_index(0) != SHAPE_IS_PT && !self.is_arc_start(0) {
            // Rotate right
            self.points.rotate_right(1);
            self.shapes.rotate_right(1);

            rotations += 1;
            if rotations > self.shapes.len() {
                return;
            }
        }
    }

    /// `mergeFirstLastPointIfNeeded`
    fn merge_first_last_point_if_needed(&mut self) {
        if self.closed {
            if self.points.len() > 1 && self.points.first() == self.points.last() {
                if self.arc_index(self.shapes.len() as i32 - 1) != SHAPE_IS_PT {
                    self.shapes[0].1 = self.shapes[0].0;
                    self.shapes[0].0 = self.arc_index(self.shapes.len() as i32 - 1);
                }

                self.points.pop();
                self.shapes.pop();

                self.fix_indices_rotation();
            }
        } else if self.points.len() > 1 && self.is_shared_pt(0) {
            // Create a duplicate point at the end
            self.points.push(self.points[0]);
            self.shapes.push((self.shapes[0].0, SHAPE_IS_PT));
            self.shapes[0].0 = self.shapes[0].1;
            self.shapes[0].1 = SHAPE_IS_PT;
        }
    }

    /// `convertArc`: remove arc `arc_index`, leaving its polyline points.
    fn convert_arc(&mut self, mut arc_index: i32) {
        if arc_index < 0 {
            arc_index += self.arcs.len() as i32;
        }

        if arc_index >= self.arcs.len() as i32 || arc_index < 0 {
            return;
        }

        for sh in self.shapes.iter_mut() {
            run_on_pair(sh, |v| {
                if *v == arc_index {
                    *v = SHAPE_IS_PT;
                }
                if *v > arc_index {
                    *v -= 1;
                }
            });

            if sh.1 != SHAPE_IS_PT && sh.0 == SHAPE_IS_PT {
                std::mem::swap(&mut sh.0, &mut sh.1);
            }
        }

        self.arcs.remove(arc_index as usize);
    }

    /// `amendArc`
    fn amend_arc(&mut self, arc_index: usize, new_start: Vector2I, new_end: Vector2I) {
        if arc_index >= self.arcs.len() {
            return;
        }

        let the_arc = &self.arcs[arc_index];

        // Try to preserve the centre of the original arc
        let mut new_arc = ShapeArc::default();
        new_arc.construct_from_start_end_center(
            new_start,
            new_end,
            the_arc.get_center(),
            the_arc.is_clockwise(),
            0.0,
        );

        self.arcs[arc_index] = new_arc;
    }

    /// `splitArc`
    fn split_arc(&mut self, mut pt_index: i32, coincident: bool) {
        if pt_index < 0 {
            pt_index += self.shapes.len() as i32;
        }

        if !self.is_shared_pt(pt_index) && self.is_arc_start(pt_index) {
            return; // Nothing to do
        }

        if !self.is_pt_on_arc(pt_index) {
            return; // Nothing to do
        }

        if pt_index >= self.shapes.len() as i32 {
            return;
        }

        if self.is_shared_pt(pt_index) || self.is_arc_end(pt_index) {
            if coincident || pt_index == 0 {
                return; // nothing to do
            }

            let first_arc_index = self.shapes[pt_index as usize].0;

            let new_start = self.arcs[first_arc_index as usize].get_p0(); // don't amend the start
            let new_end = self.points[pt_index as usize - 1];
            self.amend_arc(first_arc_index as usize, new_start, new_end);

            if self.is_shared_pt(pt_index) {
                self.shapes[pt_index as usize].0 = self.shapes[pt_index as usize].1;
                self.shapes[pt_index as usize].1 = SHAPE_IS_PT;
            } else {
                self.shapes[pt_index as usize] = SHAPES_ARE_PT;
            }

            return;
        }

        let curr_arc_idx = self.arc_index(pt_index);
        let current_arc = self.arcs[curr_arc_idx as usize].clone();

        let arc1_end = if coincident {
            self.points[pt_index as usize]
        } else {
            self.points[pt_index as usize - 1]
        };
        let arc2_start = self.points[pt_index as usize];

        let mut new_arc1 = ShapeArc::default();
        let mut new_arc2 = ShapeArc::default();

        new_arc1.construct_from_start_end_center(
            current_arc.get_p0(),
            arc1_end,
            current_arc.get_center(),
            current_arc.is_clockwise(),
            0.0,
        );

        new_arc2.construct_from_start_end_center(
            arc2_start,
            current_arc.get_p1(),
            current_arc.get_center(),
            current_arc.is_clockwise(),
            0.0,
        );

        if !coincident && self.arc_index(pt_index - 1) != curr_arc_idx {
            // Ignore newArc1 as it has zero points
            self.arcs[curr_arc_idx as usize] = new_arc2;
        } else {
            self.arcs[curr_arc_idx as usize] = new_arc1;
            self.arcs.insert(curr_arc_idx as usize + 1, new_arc2);

            let mut pt_index = pt_index;

            if coincident {
                self.shapes[pt_index as usize].1 = curr_arc_idx + 1;
                pt_index += 1;
            }

            // Only change the arc indices for the second half of the point range
            for i in pt_index..self.point_count() {
                run_on_pair(&mut self.shapes[i as usize], |v| {
                    if *v != SHAPE_IS_PT {
                        *v += 1;
                    }
                });
            }
        }
    }

    /// `Clear()`
    pub fn clear(&mut self) {
        self.points.clear();
        self.arcs.clear();
        self.shapes.clear();
        self.closed = false;
    }

    /// `SetClosed( aClosed )`
    pub fn set_closed(&mut self, closed: bool) {
        self.closed = closed;
        self.merge_first_last_point_if_needed();
    }

    /// `IsClosed()`
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// `SetWidth( aWidth )`
    pub fn set_width(&mut self, width: i32) {
        self.width = width;
    }

    /// `Width()`
    pub fn width(&self) -> i32 {
        self.width
    }

    /// `SegmentCount()`
    pub fn segment_count(&self) -> i32 {
        let mut c = self.points.len() as i32 - 1;
        if self.closed {
            c += 1;
        }
        c.max(0)
    }

    /// `PointCount()`
    pub fn point_count(&self) -> i32 {
        self.points.len() as i32
    }

    /// `ShapeCount()`
    pub fn shape_count(&self) -> i32 {
        if self.points.len() != self.shapes.len() {
            return 0;
        }

        if self.points.len() < 2 {
            return 0;
        }

        let mut num_shapes = 1;
        let mut i = self.next_shape(0);

        while i != -1 {
            num_shapes += 1;
            i = self.next_shape(i);
        }

        num_shapes
    }

    /// `Segment( aIndex )` / `CSegment( aIndex )`
    pub fn segment(&self, mut index: i32) -> Seg {
        let seg_count = self.segment_count();

        if index < 0 {
            index += seg_count;
        }

        if index >= seg_count || index < 0 {
            return if !self.points.is_empty() {
                let last = *self.points.last().unwrap();
                Seg::new(last, last)
            } else {
                Seg::from_coords(0, 0, 0, 0)
            };
        }

        if index == self.points.len() as i32 - 1 && self.closed {
            Seg::with_index(self.points[index as usize], self.points[0], index)
        } else {
            Seg::with_index(
                self.points[index as usize],
                self.points[index as usize + 1],
                index,
            )
        }
    }

    /// `CSegment`
    pub fn csegment(&self, index: i32) -> Seg {
        self.segment(index)
    }

    /// `NextShape( aPointIndex )`
    pub fn next_shape(&self, mut point_index: i32) -> i32 {
        if point_index < 0 {
            point_index += self.point_count();
        }

        if point_index < 0 {
            return -1;
        }

        let last_index = self.point_count() - 1;

        // Last point?
        if point_index >= last_index {
            return -1; // we don't want to wrap around
        }

        if self.shapes[point_index as usize] == SHAPES_ARE_PT {
            if point_index == last_index - 1 {
                if self.closed {
                    return last_index;
                } else {
                    return -1;
                }
            } else {
                return point_index + 1;
            }
        }

        let arc_start = point_index;

        if self.shapes[point_index as usize].0 == SHAPE_IS_PT {
            return -1; // malformed chain
        }

        let current_arc_idx = self.arc_index(point_index);

        // Now skip the rest of the arc
        while point_index < last_index && self.arc_index(point_index) == current_arc_idx {
            point_index += 1;
        }

        let index_still_on_arc = pair_contains(self.shapes[point_index as usize], current_arc_idx);

        // We want the last vertex of the arc if the initial point was the start of one
        // Well-formed arcs should generate more than one point to travel above
        if point_index - arc_start > 1 && !index_still_on_arc {
            point_index -= 1;
        }

        if point_index == last_index {
            if !self.closed || self.is_arc_segment(point_index) {
                return -1; // no shape
            } else {
                return last_index; // Segment between last point and the start of the chain
            }
        }

        point_index
    }

    /// `SetPoint( aIndex, aPos )`
    pub fn set_point(&mut self, mut index: i32, pos: Vector2I) {
        if index < 0 {
            index += self.point_count();
        } else if index >= self.point_count() {
            index -= self.point_count();
        }

        self.points[index as usize] = pos;

        // NOTE(kicad parity): the C++ `alg::run_on_pair` passes *references* into
        // the pair; convertArc() mutates the pair in place (clears, shifts and
        // swaps), so the second lambda call sees the already-updated value.  We
        // replicate that by re-reading the pair between conversions.
        let first = self.shapes[index as usize].0;
        if first != SHAPE_IS_PT {
            self.convert_arc(first);
        }

        let second = self.shapes[index as usize].1;
        if second != SHAPE_IS_PT {
            self.convert_arc(second);
        }
    }

    /// `CPoint( aIndex )`
    pub fn cpoint(&self, mut index: i32) -> Vector2I {
        if index < 0 {
            index += self.point_count();
        } else if index >= self.point_count() {
            index -= self.point_count();
        }

        self.points[index as usize]
    }

    /// `CPoints()`
    pub fn cpoints(&self) -> &[Vector2I] {
        &self.points
    }

    /// `CLastPoint()`
    pub fn clast_point(&self) -> Vector2I {
        self.points[self.points.len() - 1]
    }

    /// `CArcs()`
    pub fn carcs(&self) -> &[ShapeArc] {
        &self.arcs
    }

    /// `CShapes()`
    pub fn cshapes(&self) -> &[(i32, i32)] {
        &self.shapes
    }

    /// `BBox( aClearance )`
    pub fn bbox(&self, clearance: i32) -> Box2I {
        let mut bbox = Box2I::default();
        bbox.compute(&self.points);

        if clearance != 0 || self.width != 0 {
            bbox.inflate(clearance + self.width);
        }

        bbox
    }

    /// `GenerateBBoxCache()`
    pub fn generate_bbox_cache(&mut self) {
        self.bbox.compute(&self.points);

        if self.width != 0 {
            self.bbox.inflate(self.width);
        }
    }

    /// `GetCachedBBox()`
    pub fn cached_bbox(&self) -> &Box2I {
        &self.bbox
    }

    /// `Reverse()`
    pub fn reverse(&self) -> ShapeLineChain {
        let mut a = self.clone();

        a.points.reverse();
        a.shapes.reverse();
        a.arcs.reverse();

        let arcs_len = a.arcs.len() as i32;

        for sh in a.shapes.iter_mut() {
            if *sh != SHAPES_ARE_PT {
                run_on_pair(sh, |v| {
                    if *v != SHAPE_IS_PT {
                        *v = arcs_len - *v - 1;
                    }
                });

                if sh.1 != SHAPE_IS_PT {
                    std::mem::swap(&mut sh.0, &mut sh.1);
                }
            }
        }

        for arc in a.arcs.iter_mut() {
            arc.reverse();
        }

        a.closed = self.closed;

        a
    }

    /// `ClearArcs()`
    pub fn clear_arcs(&mut self) {
        for arc_index in (0..self.arcs.len() as i32).rev() {
            self.convert_arc(arc_index);
        }
    }

    /// `Length()`
    pub fn length(&self) -> i64 {
        let mut l: i64 = 0;

        for i in 0..self.segment_count() {
            // Only include segments that aren't part of arc shapes
            if !self.is_arc_segment(i) {
                l += self.csegment(i).length() as i64;
            }
        }

        for arc in &self.arcs {
            l += arc.get_length() as i64;
        }

        l
    }

    /// `ReservePoints( aSize )`
    pub fn reserve_points(&mut self, size: usize) {
        self.points.reserve(size);
        self.shapes.reserve(size);
    }

    /// `Append( aX, aY, aAllowDuplication )`
    pub fn append_xy(&mut self, x: i32, y: i32) {
        self.append(Vector2I::new(x, y));
    }

    /// `Append( aP, false )`
    pub fn append(&mut self, p: Vector2I) {
        self.append_with_duplication(p, false);
    }

    /// `Append( aP, aAllowDuplication )`
    pub fn append_with_duplication(&mut self, p: Vector2I, allow_duplication: bool) {
        if self.points.is_empty() {
            self.bbox = Box2I::new(p, Vector2L::new(0, 0));
        }

        if self.points.is_empty() || allow_duplication || self.clast_point() != p {
            self.points.push(p);
            self.shapes.push(SHAPES_ARE_PT);
            self.bbox.merge_point(p);
        }
    }

    /// `Append( const SHAPE_LINE_CHAIN& )`
    pub fn append_chain(&mut self, other_line: &ShapeLineChain) {
        debug_assert_eq!(self.shapes.len(), self.points.len());

        if other_line.point_count() == 0 {
            return;
        }

        let num_arcs = self.arcs.len() as i32;
        self.arcs.extend(other_line.arcs.iter().cloned());

        let fix_shape_indices = |shape_indices: (i32, i32)| -> (i32, i32) {
            let mut retval = shape_indices;
            run_on_pair(&mut retval, |v| {
                if *v != SHAPE_IS_PT {
                    *v += num_arcs;
                }
            });
            retval
        };

        if self.point_count() == 0 || other_line.cpoint(0) != self.clast_point() {
            let p = other_line.cpoint(0);
            self.points.push(p);
            self.shapes.push(fix_shape_indices(other_line.cshapes()[0]));
            self.bbox.merge_point(p);
        } else if other_line.is_arc_segment(0) {
            // Associate the new arc shape with the last point of this chain
            let last = self.shapes.last_mut().unwrap();
            if *last == SHAPES_ARE_PT {
                last.0 = other_line.cshapes()[0].0 + num_arcs;
            } else {
                last.1 = other_line.cshapes()[0].0 + num_arcs;
            }
        }

        for i in 1..other_line.point_count() {
            let p = other_line.cpoint(i);
            self.points.push(p);

            let arc_index = other_line.arc_index(i);

            if arc_index != SHAPE_IS_PT {
                self.shapes
                    .push(fix_shape_indices(other_line.shapes[i as usize]));
            } else {
                self.shapes.push(SHAPES_ARE_PT);
            }

            self.bbox.merge_point(p);
        }

        self.merge_first_last_point_if_needed();

        debug_assert_eq!(self.shapes.len(), self.points.len());
    }

    /// `Append( const SHAPE_ARC& )`
    pub fn append_arc(&mut self, arc: &ShapeArc) {
        self.append_arc_with_accuracy(arc, arc_polygonization_max_error());
    }

    /// `SHAPE_ARC::ConvertToPolyline` returns a `SHAPE_LINE_CHAIN` in C++; the
    /// Rust base layer returns raw points, so rebuild the chain with the same
    /// duplicate-dropping `Append` the C++ uses.
    fn arc_polyline_chain(arc: &ShapeArc, max_error: i32) -> ShapeLineChain {
        let mut chain = ShapeLineChain::new();
        for p in arc.convert_to_polyline(max_error, None) {
            chain.append(p);
        }
        chain
    }

    /// `Append( const SHAPE_ARC&, int aMaxError )`
    pub fn append_arc_with_accuracy(&mut self, arc: &ShapeArc, max_error: i32) {
        let mut chain = Self::arc_polyline_chain(arc, max_error);

        if chain.point_count() > 2 {
            chain.arcs.push(arc.clone());
            chain.arcs.last_mut().unwrap().set_width(0);

            for sh in chain.shapes.iter_mut() {
                sh.0 = 0;
            }
        }

        self.append_chain(&chain);

        debug_assert_eq!(self.shapes.len(), self.points.len());
    }

    /// `Insert( aVertex, aP )`
    pub fn insert(&mut self, vertex: usize, p: Vector2I) {
        if vertex == self.points.len() {
            self.append(p);
            return;
        }

        if vertex > self.points.len() {
            return;
        }

        if vertex > 0 && self.is_pt_on_arc(vertex as i32) {
            self.split_arc(vertex as i32, false);
        }

        self.points.insert(vertex, p);
        self.shapes.insert(vertex, SHAPES_ARE_PT);

        debug_assert_eq!(self.shapes.len(), self.points.len());
    }

    /// `Insert( aVertex, aArc )`
    pub fn insert_arc(&mut self, vertex: usize, arc: &ShapeArc) {
        self.insert_arc_with_accuracy(vertex, arc, arc_polygonization_max_error());
    }

    /// `Insert( aVertex, aArc, aMaxError )`
    pub fn insert_arc_with_accuracy(&mut self, vertex: usize, arc: &ShapeArc, max_error: i32) {
        if vertex >= self.points.len() {
            return;
        }

        if vertex > 0 && self.is_pt_on_arc(vertex as i32) {
            self.split_arc(vertex as i32, false);
        }

        // Step 1: Find the position for the new arc in the existing arc vector.
        // NOTE(kicad parity): the C++ iterates `m_shapes.rbegin()`..`rend() +
        // aVertex` (i.e. the *tail* of the chain from aVertex onwards, scanned
        // backwards) and keeps overwriting arc_pos, so the effective result is
        // (max pair index of the first shape-carrying entry at or after aVertex,
        // scanning forward) + 1, or m_arcs.size() if none.
        let mut arc_pos = self.arcs.len() as i32;

        for sh in self.shapes[vertex..].iter().rev() {
            if *sh != SHAPES_ARE_PT {
                arc_pos = sh.0.max(sh.1);
                arc_pos += 1;
            }
        }

        // Increment all arc indices before inserting the new arc
        for sh in self.shapes.iter_mut() {
            run_on_pair(sh, |v| {
                if *v >= arc_pos {
                    *v += 1;
                }
            });
        }

        let mut arc_copy = arc.clone();
        arc_copy.set_width(0);
        self.arcs.insert(arc_pos as usize, arc_copy);

        // Step 2: Add the arc polyline points to the chain
        let chain_pts: Vec<Vector2I> =
            Self::arc_polyline_chain(arc, max_error).cpoints().to_vec();
        for (off, pt) in chain_pts.iter().enumerate() {
            self.points.insert(vertex + off, *pt);
        }

        // Step 3: Add the vector of indices to the shape vector
        for off in 0..chain_pts.len() {
            self.shapes.insert(vertex + off, (arc_pos, SHAPE_IS_PT));
        }

        debug_assert_eq!(self.shapes.len(), self.points.len());
    }

    /// `Replace( aStartIndex, aEndIndex, aP )`
    pub fn replace(&mut self, start_index: i32, end_index: i32, p: Vector2I) {
        self.remove(start_index, end_index);
        self.insert(start_index as usize, p);
        debug_assert_eq!(self.shapes.len(), self.points.len());
    }

    /// `Replace( aStartIndex, aEndIndex, const SHAPE_LINE_CHAIN& )`
    pub fn replace_chain(&mut self, mut start_index: i32, mut end_index: i32, line: &ShapeLineChain) {
        if end_index < 0 {
            end_index += self.point_count();
        }

        if start_index < 0 {
            start_index += self.point_count();
        }

        // We only process lines in order in this house
        if start_index > end_index || end_index >= self.points.len() as i32 {
            return;
        }

        let mut new_line = line.clone();

        // Zero points to add?
        if new_line.point_count() == 0 {
            self.remove(start_index, end_index);
            return;
        }

        // Remove coincident points in the new line
        if new_line.points[0] == self.points[start_index as usize] {
            start_index += 1;
            new_line.remove_one(0);

            // Zero points to add?
            if new_line.point_count() == 0 {
                self.remove(start_index, end_index);
                return;
            }
        }

        if *new_line.points.last().unwrap() == self.points[end_index as usize] && end_index > 0 {
            end_index -= 1;
            new_line.remove_one(-1);
        }

        self.remove(start_index, end_index);

        // Zero points to add?
        if new_line.point_count() == 0 {
            return;
        }

        // The total new arcs index is added to the new arc indices
        let prev_arc_count = self.arcs.len() as i32;
        let mut new_shapes = new_line.shapes.clone();

        for shape_pair in new_shapes.iter_mut() {
            run_on_pair(shape_pair, |v| {
                if *v != SHAPE_IS_PT {
                    *v += prev_arc_count;
                }
            });
        }

        // splice in
        let at = start_index as usize;
        self.shapes.splice(at..at, new_shapes);
        self.points.splice(at..at, new_line.points.iter().cloned());
        self.arcs.extend(new_line.arcs.iter().cloned());

        debug_assert_eq!(self.shapes.len(), self.points.len());
    }

    /// `Remove( aStartIndex, aEndIndex )`
    pub fn remove(&mut self, mut start_index: i32, mut end_index: i32) {
        if self.shapes.len() != self.points.len() {
            return;
        }

        // Unwrap the chain first (correctly handling removing arc at
        // end of chain coincident with start)
        let closed_state = self.is_closed();
        self.set_closed(false);

        if end_index < 0 {
            end_index += self.point_count();
        }

        if start_index < 0 {
            start_index += self.point_count();
        }

        if start_index >= self.point_count()
            || end_index >= self.point_count()
            || start_index > end_index
        {
            self.set_closed(closed_state);
            return;
        }

        // Split arcs, making arcs coincident
        if !self.is_arc_start(start_index) && self.is_pt_on_arc(start_index) {
            self.split_arc(start_index, false);
        }

        if self.is_shared_pt(start_index) {
            // Don't delete the shared point
            start_index += 1;
        }

        if !self.is_arc_end(end_index)
            && self.is_pt_on_arc(end_index)
            && end_index < self.point_count() - 1
        {
            self.split_arc(end_index + 1, true);
        }

        if self.is_shared_pt(end_index) {
            // Don't delete the shared point
            end_index -= 1;
        }

        if start_index > end_index {
            self.set_closed(closed_state);
            return;
        }

        let mut extra_arcs: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();

        // Remove any overlapping arcs in the point range
        for i in start_index..=end_index {
            if self.is_shared_pt(i) {
                if i == start_index {
                    // Only remove the arc on the second index
                    let idx = self.shapes[i as usize].1;
                    if idx != SHAPE_IS_PT {
                        extra_arcs.insert(idx);
                    }
                    continue;
                } else if i == end_index {
                    // Only remove the arc on the first index
                    let idx = self.shapes[i as usize].0;
                    if idx != SHAPE_IS_PT {
                        extra_arcs.insert(idx);
                    }
                    continue;
                }
            } else {
                let sh = self.shapes[i as usize];
                if sh.0 != SHAPE_IS_PT {
                    extra_arcs.insert(sh.0);
                }
                if sh.1 != SHAPE_IS_PT {
                    extra_arcs.insert(sh.1);
                }
            }
        }

        // NOTE(kicad parity): C++ iterates the std::set in ascending order;
        // convertArc shifts higher indices down, so later removals reference the
        // already-shifted indices.  We mirror that behaviour exactly.
        for arc in extra_arcs {
            self.convert_arc(arc);
        }

        self.shapes
            .drain(start_index as usize..=end_index as usize);
        self.points
            .drain(start_index as usize..=end_index as usize);
        debug_assert_eq!(self.shapes.len(), self.points.len());

        self.set_closed(closed_state);
    }

    /// `Remove( aIndex )`
    pub fn remove_one(&mut self, index: i32) {
        self.remove(index, index);
    }

    /// `RemoveShape( aPointIndex )`
    pub fn remove_shape(&mut self, mut point_index: i32) {
        if point_index < 0 {
            point_index += self.point_count();
        }

        if point_index >= self.point_count() || point_index < 0 {
            return; // Invalid index, fail gracefully
        }

        if self.shapes[point_index as usize] == SHAPES_ARE_PT {
            self.remove_one(point_index);
            return;
        }

        let mut start = point_index;
        let mut end = point_index;
        let arc_idx = self.arc_index(point_index);

        if !self.is_arc_start(start) {
            // aPointIndex is not a shared point, so iterate backwards to find the
            // start of the arc
            while start > 0 && self.arc_index(start - 1) == arc_idx {
                start -= 1;
            }
        }

        if !self.is_arc_end(end) || start == end {
            end = self.next_shape(end); // can be -1 to indicate end of chain
        }

        self.remove(start, end);
    }

    /// `Split( aP, aExact )`
    pub fn split_at(&mut self, p: Vector2I, exact: bool) -> i32 {
        let mut ii = -1;
        let mut min_dist = 2;

        let found_index = self.find(p, 0);

        if found_index >= 0 && exact {
            return found_index;
        }

        for s in 0..self.segment_count() {
            let seg = self.csegment(s);
            let dist = seg.distance(p);

            // make sure we are not producing a 'slightly concave' primitive. This
            // might happen if aP lies very close to one of already existing points.
            if dist < min_dist && seg.a != p && seg.b != p {
                min_dist = dist;
                // NOTE(kicad parity): identical branches kept separate in C++
                #[allow(clippy::if_same_then_else)]
                if found_index < 0 {
                    ii = s;
                } else if s < found_index {
                    ii = s;
                }
            }
        }

        if ii < 0 {
            ii = found_index;
        }

        if ii >= 0 {
            // Don't create duplicate points
            if self.cpoint(ii) == p {
                return ii;
            }

            let new_index = ii as usize + 1;

            if self.is_arc_segment(ii) {
                self.points.insert(new_index, p);
                self.shapes.insert(new_index, (self.arc_index(ii), SHAPE_IS_PT));
                self.split_arc(new_index as i32, true); // Make the inserted point a shared point
            } else {
                self.insert(new_index, p);
            }

            return new_index as i32;
        }

        -1
    }

    /// `Split( aStart, aEnd, aPre, aMid, aPost )`
    pub fn split_three(
        &self,
        start: Vector2I,
        end: Vector2I,
    ) -> (ShapeLineChain, ShapeLineChain, ShapeLineChain) {
        let cp = end;

        let n = self.nearest_point(cp, false);
        let m = self.nearest_point(start, false);

        let mut l = self.clone();
        l.split_at(n, true);
        l.split_at(m, true);

        let mut i_start = l.find(m, 0);
        let mut i_end = l.find(n, 0);

        if i_start > i_end {
            l = l.reverse();
            i_start = l.find(m, 0);
            i_end = l.find(n, 0);
        }

        let pre = l.slice(0, i_start);
        let post = l.slice(i_end, -1);
        let mid = l.slice(i_start, i_end);

        (pre, mid, post)
    }

    /// `Find( aP, aThreshold )`
    pub fn find(&self, p: Vector2I, threshold: i32) -> i32 {
        for s in 0..self.point_count() {
            if threshold == 0 {
                if self.cpoint(s) == p {
                    return s;
                }
            } else if (self.cpoint(s) - p).euclidean_norm() <= threshold {
                return s;
            }
        }

        -1
    }

    /// `FindSegment( aP, aThreshold )`
    pub fn find_segment(&self, p: Vector2I, threshold: i32) -> i32 {
        for s in 0..self.segment_count() {
            if self.csegment(s).distance(p) <= threshold {
                return s;
            }
        }

        -1
    }

    /// `Slice( aStartIndex, aEndIndex )`
    pub fn slice(&self, start_index: i32, end_index: i32) -> ShapeLineChain {
        self.slice_with_accuracy(start_index, end_index, arc_polygonization_max_error())
    }

    /// `Slice( aStartIndex, aEndIndex, aMaxError )`
    pub fn slice_with_accuracy(
        &self,
        mut start_index: i32,
        mut end_index: i32,
        max_error: i32,
    ) -> ShapeLineChain {
        let mut rv = ShapeLineChain::new();

        if end_index < 0 {
            end_index += self.point_count();
        }

        if start_index < 0 {
            start_index += self.point_count();
        }

        // Bad programmer checks
        if start_index < 0
            || end_index < 0
            || start_index >= self.point_count()
            || end_index >= self.point_count()
            || end_index < start_index
        {
            return ShapeLineChain::new();
        }

        let num_points = self.points.len() as i32;

        if self.is_arc_segment(start_index) && !self.is_arc_start(start_index) {
            // Cutting in middle of an arc, lets split it
            let arc_to_split_index = self.arc_index(start_index);
            let arc_to_split = &self.arcs[arc_to_split_index as usize];

            // Copy the points as arc points
            let mut i = start_index as usize;
            while i < self.points.len() && arc_to_split_index == self.arc_index(i as i32) {
                rv.points.push(self.points[i]);
                rv.shapes.push((rv.arcs.len() as i32, SHAPE_IS_PT));
                rv.bbox.merge_point(self.points[i]);
                i += 1;
            }

            // Create a new arc from the existing one, with different start point.
            let mut new_arc = ShapeArc::default();
            let new_arc_start = self.points[start_index as usize];
            new_arc.construct_from_start_end_center(
                new_arc_start,
                arc_to_split.get_p1(),
                arc_to_split.get_center(),
                arc_to_split.is_clockwise(),
                0.0,
            );

            rv.arcs.push(new_arc);

            start_index += rv.point_count();
        }

        let mut i = start_index;
        while i <= end_index && i < num_points {
            if i == -1 {
                return rv; // NextShape reached the end
            }

            let next_shape = self.next_shape(i);
            let is_last_shape = next_shape < 0;

            if self.is_arc_start(i) {
                if (is_last_shape && end_index != num_points - 1) || next_shape > end_index {
                    if i == end_index {
                        // Single point on an arc, just append the single point
                        rv.append(self.points[i as usize]);
                        return rv;
                    }

                    // Cutting in middle of an arc, lets split it
                    let arc_index = self.arc_index(i);
                    let current_arc = &self.arcs[arc_index as usize];

                    // Copy the points as arc points
                    while i <= end_index && i < num_points {
                        if arc_index != self.arc_index(i) {
                            break;
                        }

                        rv.points.push(self.points[i as usize]);
                        rv.shapes.push((rv.arcs.len() as i32, SHAPE_IS_PT));
                        rv.bbox.merge_point(self.points[i as usize]);
                        i += 1;
                    }

                    // Create a new arc from the existing one, with different end point.
                    let mut new_arc = ShapeArc::default();
                    let new_arc_end = self.points[end_index as usize];
                    new_arc.construct_from_start_end_center(
                        current_arc.get_p0(),
                        new_arc_end,
                        current_arc.get_center(),
                        current_arc.is_clockwise(),
                        0.0,
                    );

                    rv.arcs.push(new_arc);

                    return rv;
                } else {
                    // append the whole arc
                    let current_arc = self.arcs[self.arc_index(i) as usize].clone();
                    rv.append_arc_with_accuracy(&current_arc, max_error);
                }

                if is_last_shape {
                    return rv;
                }
            } else {
                if i == start_index {
                    rv.append(self.points[i as usize]);
                }

                let next_point_is_arc = if is_last_shape {
                    false
                } else {
                    self.is_arc_segment(next_shape)
                };

                if !next_point_is_arc && i < self.segment_count() && i < end_index {
                    rv.append(self.segment(i).b);
                }
            }

            i = self.next_shape(i);
            if i == -1 {
                break;
            }
        }

        debug_assert_eq!(rv.points.len(), rv.shapes.len());

        rv
    }

    /// `Intersects( const SEG& )`
    pub fn intersects_seg(&self, seg: &Seg) -> bool {
        let seg_count = self.segment_count();
        let pt_count = self.points.len() as i32;

        let seg_min_x = seg.a.x.min(seg.b.x);
        let seg_max_x = seg.a.x.max(seg.b.x);
        let seg_min_y = seg.a.y.min(seg.b.y);
        let seg_max_y = seg.a.y.max(seg.b.y);

        for s in 0..seg_count {
            let pt_a = self.points[s as usize];
            let pt_b = self.points[if s + 1 < pt_count { s as usize + 1 } else { 0 }];

            if pt_a.x.max(pt_b.x) < seg_min_x
                || pt_a.x.min(pt_b.x) > seg_max_x
                || pt_a.y.max(pt_b.y) < seg_min_y
                || pt_a.y.min(pt_b.y) > seg_max_y
            {
                continue;
            }

            if Seg::new(pt_a, pt_b).intersects(seg) {
                return true;
            }
        }

        false
    }

    /// `Intersects( const SHAPE_LINE_CHAIN& )`
    pub fn intersects_chain(&self, chain: &ShapeLineChain) -> bool {
        let mut dummy = Vec::new();
        self.intersect_chain(chain, &mut dummy, false) != 0
    }

    /// `Intersect( const SEG&, INTERSECTIONS& )`
    pub fn intersect_seg(&self, seg: &Seg, ips: &mut Vec<Intersection>) -> usize {
        let seg_count = self.segment_count();
        let pt_count = self.points.len() as i32;

        let seg_min_x = seg.a.x.min(seg.b.x);
        let seg_max_x = seg.a.x.max(seg.b.x);
        let seg_min_y = seg.a.y.min(seg.b.y);
        let seg_max_y = seg.a.y.max(seg.b.y);

        for s in 0..seg_count {
            let pt_a = self.points[s as usize];
            let pt_b = self.points[if s + 1 < pt_count { s as usize + 1 } else { 0 }];

            if pt_a.x.max(pt_b.x) < seg_min_x
                || pt_a.x.min(pt_b.x) > seg_max_x
                || pt_a.y.max(pt_b.y) < seg_min_y
                || pt_a.y.min(pt_b.y) > seg_max_y
            {
                continue;
            }

            if let Some(p) = Seg::with_index(pt_a, pt_b, s).intersect(seg, false, false) {
                ips.push(Intersection {
                    valid: true,
                    index_our: s,
                    index_their: -1,
                    is_corner_our: false,
                    is_corner_their: false,
                    p,
                });
            }
        }

        let origin = seg.a;
        ips.sort_by_key(|is| (Vector2L::from(origin) - Vector2L::from(is.p)).squared_euclidean_norm());

        ips.len()
    }

    /// `Intersect( const SHAPE_LINE_CHAIN&, INTERSECTIONS&, bool, BOX2I* )`
    pub fn intersect_chain(
        &self,
        chain: &ShapeLineChain,
        ips: &mut Vec<Intersection>,
        exclude_colinear_and_touching: bool,
    ) -> usize {
        let our_seg_count = self.segment_count();
        let their_seg_count = chain.segment_count();

        if our_seg_count == 0 || their_seg_count == 0 {
            return 0;
        }

        let bb_other = chain.bbox(0);
        let our_pt_count = self.points.len() as i32;
        let their_pt_count = chain.cpoints().len() as i32;
        let their_pts = chain.cpoints();

        struct SegExtent {
            min_x: i32,
            max_x: i32,
            min_y: i32,
            max_y: i32,
            seg_idx: usize,
        }

        let mut their_segs = Vec::with_capacity(their_seg_count as usize);
        let mut sorted = Vec::with_capacity(their_seg_count as usize);

        for i in 0..their_seg_count {
            let pa = their_pts[i as usize];
            let pb = their_pts[if i + 1 < their_pt_count { i as usize + 1 } else { 0 }];
            their_segs.push(Seg::with_index(pa, pb, i));
        }

        for (i, s) in their_segs.iter().enumerate() {
            sorted.push(SegExtent {
                min_x: s.a.x.min(s.b.x),
                max_x: s.a.x.max(s.b.x),
                min_y: s.a.y.min(s.b.y),
                max_y: s.a.y.max(s.b.y),
                seg_idx: i,
            });
        }

        sorted.sort_by_key(|e| e.min_x);

        for s1 in 0..our_seg_count {
            let a1 = self.points[s1 as usize];
            let b1 = self.points[if s1 + 1 < our_pt_count { s1 as usize + 1 } else { 0 }];

            let our_min_x = a1.x.min(b1.x);
            let our_max_x = a1.x.max(b1.x);
            let our_min_y = a1.y.min(b1.y);
            let our_max_y = a1.y.max(b1.y);

            if our_max_x < bb_other.get_left()
                || our_min_x > bb_other.get_right()
                || our_max_y < bb_other.get_top()
                || our_min_y > bb_other.get_bottom()
            {
                continue;
            }

            let a = Seg::with_index(a1, b1, s1);

            // Find the right boundary in the sorted extents: first entry where
            // minX > ourMaxX.
            let right_end = sorted.partition_point(|e| e.min_x <= our_max_x);

            for jt in sorted[..right_end].iter() {
                if jt.max_x < our_min_x || jt.max_y < our_min_y || jt.min_y > our_max_y {
                    continue;
                }

                let b = &their_segs[jt.seg_idx];

                let mut is = Intersection {
                    index_our: s1,
                    index_their: jt.seg_idx as i32,
                    is_corner_our: false,
                    is_corner_their: false,
                    valid: true,
                    p: Vector2I::default(),
                };

                let p = a.intersect(b, false, false);

                if !exclude_colinear_and_touching && a.collinear(b) {
                    if a.contains_point(b.a) {
                        is.p = b.a;
                        is.is_corner_their = true;
                        ips.push(is);
                    }

                    if a.contains_point(b.b) {
                        is.p = b.b;
                        is.index_their += 1;
                        is.is_corner_their = true;
                        ips.push(is);
                    }

                    if b.contains_point(a.a) {
                        is.p = a.a;
                        is.is_corner_our = true;
                        ips.push(is);
                    }

                    if b.contains_point(a.b) {
                        is.p = a.b;
                        is.index_our += 1;
                        is.is_corner_our = true;
                        ips.push(is);
                    }
                } else if let Some(p) = p {
                    is.p = p;
                    is.is_corner_our = false;
                    is.is_corner_their = false;

                    if p == a.a {
                        is.is_corner_our = true;
                    }

                    if p == a.b {
                        is.is_corner_our = true;
                        is.index_our += 1;
                    }

                    if p == b.a {
                        is.is_corner_their = true;
                    }

                    if p == b.b {
                        is.is_corner_their = true;
                        is.index_their += 1;
                    }

                    ips.push(is);
                }
            }
        }

        ips.len()
    }

    /// `PathLength( aP, aIndex )`
    pub fn path_length(&self, p: Vector2I, index: i32) -> i32 {
        let mut sum = 0;

        for i in 0..self.segment_count() {
            let seg = self.csegment(i);
            let mut index_match = true;

            if index >= 0 {
                if index == self.segment_count() {
                    index_match = i == self.segment_count() - 1;
                } else {
                    index_match = i == index;
                }
            }

            if index_match {
                sum += (p - seg.a).euclidean_norm();
                return sum;
            } else {
                sum += seg.length();
            }
        }

        -1
    }

    /// `SHAPE_LINE_CHAIN::PointInside` (overridden in C++ to use direct point
    /// access; same algorithm as the base).
    pub fn point_inside_chain(&self, pt: Vector2I, accuracy: i32, use_bbox_cache: bool) -> bool {
        if use_bbox_cache && !self.bbox.contains(pt) {
            return false;
        }

        let point_count = self.points.len() as i32;

        if !self.closed || point_count < 3 {
            return false;
        }

        let mut inside = false;

        let mut i = 0;
        while i < point_count {
            let p1 = self.points[i as usize];
            i += 1;
            let p2 = self.points[if i == point_count { 0 } else { i as usize }];
            let diff = p2 - p1;

            if diff.y == 0 {
                continue;
            }

            let d = rescale_i32(diff.x, pt.y - p1.y, diff.y);

            if ((p1.y >= pt.y) != (p2.y >= pt.y)) && (pt.x - p1.x < d) {
                inside = !inside;
            }
        }

        if accuracy <= 1 {
            inside
        } else {
            inside || self.point_on_edge(pt, accuracy)
        }
    }

    /// `CheckClearance( aP, aDist )`
    pub fn check_clearance(&self, p: Vector2I, dist: i32) -> bool {
        if self.point_count() == 0 {
            return false;
        } else if self.point_count() == 1 {
            return self.points[0] == p;
        }

        for i in 0..self.segment_count() {
            let s = self.csegment(i);

            if s.a == p || s.b == p {
                return true;
            }

            if s.distance(p) <= dist {
                return true;
            }
        }

        false
    }

    /// `SelfIntersecting()`
    pub fn self_intersecting(&self) -> Option<Intersection> {
        let seg_count = self.segment_count();
        let pt_count = self.points.len() as i32;
        let closed = self.closed;

        if seg_count < 2 {
            return None;
        }

        let end_idx = |i: i32| -> i32 {
            let next = i + 1;
            if next < pt_count { next } else { 0 }
        };

        for s1 in 0..seg_count {
            let a1 = self.points[s1 as usize];
            let b1 = self.points[end_idx(s1) as usize];

            // Expand by 2 to account for Contains() tolerance (SquaredDistance <= 3)
            let s1_min_x = a1.x.min(b1.x) - 2;
            let s1_max_x = a1.x.max(b1.x) + 2;
            let s1_min_y = a1.y.min(b1.y) - 2;
            let s1_max_y = a1.y.max(b1.y) + 2;

            for s2 in s1 + 1..seg_count {
                let a2 = self.points[s2 as usize];
                let b2 = self.points[end_idx(s2) as usize];

                let s2_min_x = a2.x.min(b2.x);
                let s2_max_x = a2.x.max(b2.x);

                if s1_max_x < s2_min_x || s2_max_x < s1_min_x {
                    continue;
                }

                let s2_min_y = a2.y.min(b2.y);
                let s2_max_y = a2.y.max(b2.y);

                if s1_max_y < s2_min_y || s2_max_y < s1_min_y {
                    continue;
                }

                let seg1 = Seg::with_index(a1, b1, s1);

                if s1 + 1 != s2 && seg1.contains_point(a2) {
                    return Some(Intersection {
                        index_our: s1,
                        index_their: s2,
                        p: a2,
                        ..Default::default()
                    });
                } else if seg1.contains_point(b2)
                    && !(closed && s1 == 0 && s2 == seg_count - 1)
                {
                    return Some(Intersection {
                        index_our: s1,
                        index_their: s2,
                        p: b2,
                        ..Default::default()
                    });
                } else if let Some(p) = seg1.intersect(&Seg::with_index(a2, b2, s2), true, false) {
                    return Some(Intersection {
                        index_our: s1,
                        index_their: s2,
                        p,
                        ..Default::default()
                    });
                }
            }
        }

        None
    }

    /// `SelfIntersectingWithArcs()`
    pub fn self_intersecting_with_arcs(&self) -> Option<Intersection> {
        let points_close = |pt1: Vector2I, pt2: Vector2I| -> bool {
            (Vector2D::from(pt1) - Vector2D::from(pt2)).squared_euclidean_norm() <= 2.0
        };

        let collide_arc_seg = |arc: &ShapeArc, seg: &Seg, clearance: i32, location: &mut Vector2I| -> bool {
            let center = arc.get_center();
            let circle = crate::circle::Circle::new(center, arc.get_radius() as i32);

            let candidate_pts = circle.intersect_seg(seg);

            for candidate in candidate_pts {
                // Skip shared points
                if arc.get_p1() == seg.a && points_close(candidate, seg.a) {
                    continue;
                }

                if seg.b == arc.get_p0() && points_close(candidate, seg.b) {
                    continue;
                }

                if arc.collide_point(candidate, clearance, None, Some(location)) {
                    return true;
                }
            }

            false
        };

        let collide_arc_arc = |arc1: &ShapeArc, arc2: &ShapeArc, location: &mut Vector2I| -> bool {
            let candidate_pts = arc1.intersect_arc(arc2);

            for candidate in candidate_pts {
                // Skip shared points
                if arc1.get_p1() == arc2.get_p0() && points_close(candidate, arc1.get_p1()) {
                    continue;
                }

                if arc2.get_p1() == arc1.get_p0() && points_close(candidate, arc2.get_p1()) {
                    continue;
                }

                *location = candidate;
                return true;
            }

            false
        };

        let collide_seg_seg = |s1: i32, s2: i32, is: &mut Intersection| -> bool {
            let seg1 = self.csegment(s1);
            let seg2 = self.csegment(s2);

            let s2a = seg2.a;
            let s2b = seg2.b;

            if s1 + 1 != s2 && seg1.contains_point(s2a) {
                is.index_our = s1;
                is.index_their = s2;
                is.p = s2a;
                return true;
            } else if seg1.contains_point(s2b)
                && !(self.is_closed() && s1 == 0 && s2 == self.segment_count() - 1)
            {
                is.index_our = s1;
                is.index_their = s2;
                is.p = s2b;
                return true;
            } else if let Some(p) = seg1.intersect(&seg2, true, false) {
                is.index_our = s1;
                is.index_their = s2;
                is.p = p;
                return true;
            }

            false
        };

        let mut is = Intersection::default();

        struct ShapeKey {
            first_idx: i32,
            arc_idx: i32,
            bbox: Box2I,
        }

        let mut shape_cache: Vec<ShapeKey> = Vec::new();
        let mut si = 0;
        while si != -1 {
            let arci = self.arc_index(si);

            let bbox = if arci == -1 {
                let seg = self.csegment(si);
                Box2I::by_corners(seg.a, seg.b)
            } else {
                self.arcs[arci as usize].bbox(0)
            };

            shape_cache.push(ShapeKey {
                first_idx: si,
                arc_idx: arci,
                bbox,
            });

            si = self.next_shape(si);
        }

        for sk1 in 0..shape_cache.len() {
            for sk2 in sk1 + 1..shape_cache.len() {
                let mut loc = Vector2I::default();
                let k1 = &shape_cache[sk1];
                let k2 = &shape_cache[sk2];

                if !k1.bbox.intersects(&k2.bbox) {
                    continue;
                }

                if k1.arc_idx == -1 && k2.arc_idx == -1 {
                    if collide_seg_seg(k1.first_idx, k2.first_idx, &mut is) {
                        return Some(is);
                    }
                } else if k1.arc_idx != -1 && k2.arc_idx == -1 {
                    if collide_arc_seg(
                        &self.arcs[k1.arc_idx as usize],
                        &self.csegment(k2.first_idx),
                        0,
                        &mut loc,
                    ) {
                        is.index_our = k1.first_idx;
                        is.index_their = k2.first_idx;
                        is.p = loc;
                        return Some(is);
                    }
                } else if k1.arc_idx == -1 && k2.arc_idx != -1 {
                    if collide_arc_seg(
                        &self.arcs[k2.arc_idx as usize],
                        &self.csegment(k1.first_idx),
                        0,
                        &mut loc,
                    ) {
                        is.index_our = k1.first_idx;
                        is.index_their = k2.first_idx;
                        is.p = loc;
                        return Some(is);
                    }
                } else if k1.arc_idx != -1
                    && k2.arc_idx != -1
                    && collide_arc_arc(
                        &self.arcs[k1.arc_idx as usize],
                        &self.arcs[k2.arc_idx as usize],
                        &mut loc,
                    )
                {
                    is.index_our = k1.first_idx;
                    is.index_their = k2.first_idx;
                    is.p = loc;
                    return Some(is);
                }
            }
        }

        None
    }

    /// `NearestSegment( aP )`
    pub fn nearest_segment(&self, p: Vector2I) -> i32 {
        let mut min_d = i32::MAX;
        let mut nearest = 0;

        for i in 0..self.segment_count() {
            let d = self.csegment(i).distance(p);

            if d < min_d {
                min_d = d;
                nearest = i;
            }
        }

        nearest
    }

    /// `NearestPoint( aP, aAllowInternalShapePoints )`
    pub fn nearest_point(&self, p: Vector2I, allow_internal_shape_points: bool) -> Vector2I {
        if self.point_count() == 0 {
            // The only right answer here is "don't crash".
            return Vector2I::new(0, 0);
        }

        let mut min_d = i32::MAX;
        let mut nearest = 0;

        for i in 0..self.segment_count() {
            let d = self.csegment(i).distance(p);

            if d < min_d {
                min_d = d;
                nearest = i;
            }
        }

        if !allow_internal_shape_points {
            // Snap to arc end points if the closest found segment is part of an arc segment
            if nearest > 0 && nearest < self.point_count() && self.is_arc_segment(nearest) {
                let pt_to_seg_start = self.csegment(nearest).a - p;
                let pt_to_seg_end = self.csegment(nearest).b - p;

                let mut nearest = nearest;

                if pt_to_seg_start.euclidean_norm() > pt_to_seg_end.euclidean_norm() {
                    nearest += 1;
                }

                // Is this the start or end of an arc?  If so, return it directly
                if self.is_arc_start(nearest) || self.is_arc_end(nearest) {
                    return self.points[nearest as usize];
                } else {
                    let nearest_arc = &self.arcs[self.arc_index(nearest) as usize];
                    let pt_to_arc_start = nearest_arc.get_p0() - p;
                    let pt_to_arc_end = nearest_arc.get_p1() - p;

                    if pt_to_arc_start.euclidean_norm() > pt_to_arc_end.euclidean_norm() {
                        return nearest_arc.get_p1();
                    } else {
                        return nearest_arc.get_p0();
                    }
                }
            }
        }

        self.csegment(nearest).nearest_point(p)
    }

    /// `NearestPoint( const SEG&, int& dist )`
    pub fn nearest_point_seg(&self, seg: &Seg, dist: &mut i32) -> Vector2I {
        if self.point_count() == 0 {
            return Vector2I::new(0, 0);
        }

        let mut nearest = 0;
        *dist = i32::MAX;

        for i in 0..self.point_count() {
            let d = seg.line_distance(self.cpoint(i), false);

            if d < *dist {
                *dist = d;
                nearest = i;
            }
        }

        self.cpoint(nearest)
    }

    /// `ClosestPoints` (static range version)
    fn closest_points_ranges(
        my_pts: &[Vector2I],
        other_pts: &[Vector2I],
        pt0: &mut Vector2I,
        pt1: &mut Vector2I,
    ) -> Option<Ecoord> {
        let mut closest_dist_sq: Ecoord = i64::MAX;

        for pt_a in my_pts {
            for pt_b in other_pts {
                let dx = pt_b.x as i64 - pt_a.x as i64;
                let dy = pt_b.y as i64 - pt_a.y as i64;

                let dist_sq = dx * dx + dy * dy;

                if dist_sq < closest_dist_sq {
                    closest_dist_sq = dist_sq;
                    *pt0 = *pt_a;
                    *pt1 = *pt_b;
                }
            }
        }

        if closest_dist_sq != i64::MAX {
            Some(closest_dist_sq)
        } else {
            None
        }
    }

    /// `ClosestPoints( const SHAPE_LINE_CHAIN&, VECTOR2I&, VECTOR2I& )`
    pub fn closest_points(
        &self,
        other: &ShapeLineChain,
        pt0: &mut Vector2I,
        pt1: &mut Vector2I,
    ) -> bool {
        Self::closest_points_ranges(&self.points, &other.points, pt0, pt1).is_some()
    }

    /// `ClosestSegments` over the full chains.
    ///
    /// NOTE(kicad parity): the C++ `ClosestSegmentsFast` partitions the chains
    /// into up to 100 bounding boxes and only tests the 5 closest box pairs; we
    /// run the exact full scan instead (same or better answer, slower).
    pub fn closest_segments_fast(
        &self,
        other: &ShapeLineChain,
        pt0: &mut Vector2I,
        pt1: &mut Vector2I,
    ) -> bool {
        if self.points.is_empty() || other.points.is_empty() {
            return false;
        }

        let mut closest_dist_sq: Ecoord = i64::MAX;
        let my_prev = *self.points.last().unwrap();
        let other_prev = *other.points.last().unwrap();

        let mut last_pt_a = my_prev;

        for pt_a in &self.points {
            let mut last_pt_b = other_prev;

            for pt_b in &other.points {
                let seg_a = Seg::new(last_pt_a, *pt_a);
                let seg_b = Seg::new(last_pt_b, *pt_b);

                let (nearest_a, nearest_b, dist_sq) = seg_a.nearest_points(&seg_b);

                if dist_sq < closest_dist_sq {
                    closest_dist_sq = dist_sq;
                    *pt0 = nearest_a;
                    *pt1 = nearest_b;
                }

                last_pt_b = *pt_b;
            }

            last_pt_a = *pt_a;
        }

        closest_dist_sq != i64::MAX
    }

    /// `CompareGeometry( aOther, aCyclicalCompare, aEpsilon )`
    pub fn compare_geometry(
        &self,
        other: &ShapeLineChain,
        cyclical_compare: bool,
        epsilon: i32,
    ) -> bool {
        let mut a = self.clone();
        let mut b = other.clone();
        a.simplify(0);
        b.simplify(0);

        if a.points.len() != b.points.len() {
            return false;
        }

        if cyclical_compare {
            let mut a_verts = a.points.clone();
            let mut b_verts = b.points.clone();

            let centroid = |pts: &[Vector2I]| -> (f64, f64) {
                let mut sx = 0.0;
                let mut sy = 0.0;
                for p in pts {
                    sx += p.x as f64;
                    sy += p.y as f64;
                }
                (sx / pts.len() as f64, sy / pts.len() as f64)
            };

            let a_c = centroid(&a_verts);
            let b_c = centroid(&b_verts);

            let angle_cmp = |c: (f64, f64), p1: &Vector2I, p2: &Vector2I| -> std::cmp::Ordering {
                let a1 = (p1.y as f64 - c.1).atan2(p1.x as f64 - c.0);
                let a2 = (p2.y as f64 - c.1).atan2(p2.x as f64 - c.0);
                a1.partial_cmp(&a2).unwrap_or(std::cmp::Ordering::Equal)
            };

            // sort by angle around centroid so that cyclic vertex order doesn't matter
            a_verts.sort_by(|p1, p2| angle_cmp(a_c, p1, p2));
            b_verts.sort_by(|p1, p2| angle_cmp(b_c, p1, p2));

            for i in 0..a_verts.len() {
                if (a_verts[i].x - b_verts[i].x).abs() > epsilon
                    || (a_verts[i].y - b_verts[i].y).abs() > epsilon
                {
                    return false;
                }
            }
        } else {
            for i in 0..a.point_count() {
                if (a.cpoint(i).x - b.cpoint(i).x).abs() > epsilon
                    || (a.cpoint(i).y - b.cpoint(i).y).abs() > epsilon
                {
                    return false;
                }
            }
        }

        true
    }

    /// `Move( aVector )`
    pub fn move_by(&mut self, vector: Vector2I) {
        for pt in self.points.iter_mut() {
            *pt += vector;
        }

        for arc in self.arcs.iter_mut() {
            arc.move_by(vector);
        }

        self.bbox.move_by(vector);
    }

    /// `Mirror( aRef, aFlipDirection )`
    pub fn mirror(&mut self, reference: Vector2I, flip_direction: FlipDirection) {
        for pt in self.points.iter_mut() {
            if flip_direction == FlipDirection::LeftRight {
                pt.x = -pt.x + 2 * reference.x;
            } else {
                pt.y = -pt.y + 2 * reference.y;
            }
        }

        for arc in self.arcs.iter_mut() {
            arc.mirror(reference, flip_direction);
        }
    }

    /// `Mirror( const SEG& axis )`
    pub fn mirror_axis(&mut self, axis: &Seg) {
        for pt in self.points.iter_mut() {
            *pt = axis.reflect_point(*pt);
        }

        for arc in self.arcs.iter_mut() {
            arc.mirror_axis(axis);
        }
    }

    /// `Rotate( aAngle, aCenter )`
    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        for pt in self.points.iter_mut() {
            crate::trigo::rotate_point_about(pt, center, angle);
        }

        for arc in self.arcs.iter_mut() {
            arc.rotate(angle, center);
        }
    }

    /// `PointAlong( aPathLength )`
    pub fn point_along(&self, path_length: i32) -> Vector2I {
        let mut total = 0;

        if path_length == 0 {
            return self.cpoint(0);
        }

        for i in 0..self.segment_count() {
            let s = self.csegment(i);
            let l = s.length();

            if total + l >= path_length {
                let d = s.b - s.a;
                return s.a + d.resize(path_length - total);
            }

            total += l;
        }

        self.clast_point()
    }

    /// `Area( aAbsolute )`
    pub fn area(&self, absolute: bool) -> f64 {
        // see https://www.mathopenref.com/coordpolygonarea2.html
        if !self.closed {
            return 0.0;
        }

        let mut area = 0.0;
        let size = self.points.len();

        let mut j = size.wrapping_sub(1);
        for i in 0..size {
            area += (self.points[j].x as f64 + self.points[i].x as f64)
                * (self.points[j].y as f64 - self.points[i].y as f64);
            j = i;
        }

        if absolute {
            (area * 0.5).abs()
        } else {
            -area * 0.5
        }
    }

    /// `ArcCount()`
    pub fn arc_count(&self) -> usize {
        self.arcs.len()
    }

    /// `ArcIndex( aSegment )`
    pub fn arc_index(&self, segment: i32) -> i32 {
        if segment < 0 || segment as usize >= self.shapes.len() {
            return SHAPE_IS_PT;
        }
        if self.is_shared_pt(segment) {
            self.shapes[segment as usize].1
        } else {
            self.shapes[segment as usize].0
        }
    }

    /// `Arc( aArc )`
    pub fn arc(&self, arc: usize) -> &ShapeArc {
        &self.arcs[arc]
    }

    /// `IsSharedPt( aIndex )`
    pub fn is_shared_pt(&self, index: i32) -> bool {
        index >= 0
            && (index as usize) < self.shapes.len()
            && self.shapes[index as usize].0 != SHAPE_IS_PT
            && self.shapes[index as usize].1 != SHAPE_IS_PT
    }

    /// `IsPtOnArc( aPtIndex )`
    pub fn is_pt_on_arc(&self, pt_index: i32) -> bool {
        pt_index >= 0
            && (pt_index as usize) < self.shapes.len()
            && self.shapes[pt_index as usize] != SHAPES_ARE_PT
    }

    /// `IsArcSegment( aSegment )`
    pub fn is_arc_segment(&self, segment: i32) -> bool {
        if segment < 0 || segment as usize >= self.shapes.len() {
            return false;
        }

        let mut next_idx = segment as usize + 1;

        if next_idx > self.shapes.len() - 1 {
            if next_idx == self.shapes.len() && self.closed && self.is_shared_pt(0) {
                next_idx = 0; // segment between end point and first point
            } else {
                return false;
            }
        }

        self.is_pt_on_arc(segment) && self.arc_index(segment) == self.shapes[next_idx].0
    }

    /// `IsArcStart( aIndex )`
    pub fn is_arc_start(&self, index: i32) -> bool {
        if !self.is_arc_segment(index) {
            // also does bound checking
            return false;
        }

        if self.is_shared_pt(index) {
            return true;
        }

        let arc = &self.arcs[self.arc_index(index) as usize];

        arc.get_p0() == self.points[index as usize]
    }

    /// `IsArcEnd( aIndex )`
    pub fn is_arc_end(&self, index: i32) -> bool {
        let prev_index = if index == 0 {
            self.points.len() as i32 - 1
        } else if index > self.points.len() as i32 - 1 {
            return false; // invalid index requested
        } else {
            index - 1
        };

        if !self.is_arc_segment(prev_index) {
            return false;
        }

        if self.is_shared_pt(index) {
            return true;
        }

        let arc = &self.arcs[self.arc_index(index) as usize];

        arc.get_p1() == self.points[index as usize]
    }

    /// `Distance( aP, aOutlineOnly )`
    pub fn distance(&self, p: Vector2I, outline_only: bool) -> i32 {
        (self.squared_distance(p, outline_only) as f64).sqrt() as i32
    }

    /// `RemoveDuplicatePoints()`
    pub fn remove_duplicate_points(&mut self) {
        // Always try to keep at least 2 points otherwise, we're not really a line
        if self.point_count() < 3 {
            return;
        } else if self.point_count() == 3 {
            if self.points[0] == self.points[1] {
                self.remove_one(1);
            }
            return;
        }

        let mut pts_unique = Vec::new();
        let mut shapes_unique = Vec::new();

        let mut i = 0usize;

        while i < self.points.len() {
            let mut j = i + 1;

            // We can eliminate duplicate vertices as long as they are part of the
            // same shape, OR if one of them is part of a shape and one is not.
            while j < self.points.len()
                && self.points[i] == self.points[j]
                && (self.shapes[i] == self.shapes[j]
                    || self.shapes[i] == SHAPES_ARE_PT
                    || self.shapes[j] == SHAPES_ARE_PT)
            {
                j += 1;
            }

            let mut shape_to_keep = self.shapes[i];

            if shape_to_keep == SHAPES_ARE_PT {
                shape_to_keep = self.shapes[j - 1];
            }

            pts_unique.push(self.points[i]);
            shapes_unique.push(shape_to_keep);

            i = j;
        }

        self.points = pts_unique;
        self.shapes = shapes_unique;
    }

    /// `Simplify( aTolerance )`: the current master algorithm.
    pub fn simplify(&mut self, tolerance: i32) {
        if self.point_count() < 3 {
            return;
        }

        let len = self.points.len();

        let mut new_points: Vec<Vector2I> = Vec::with_capacity(len);
        let mut new_shapes: Vec<(i32, i32)> = Vec::with_capacity(len);

        let mut start_idx = 0usize;
        while start_idx < len {
            new_points.push(self.points[start_idx]);
            new_shapes.push(self.shapes[start_idx]);

            // If the line is not closed, we need at least 3 points before simplifying
            if !self.closed && start_idx == len - 2 {
                break;
            }

            // Initialize the end index to be two points ahead of start
            let mut end_idx = (start_idx + 2) % len;
            let mut can_simplify = true;

            while can_simplify && end_idx != start_idx && (end_idx > start_idx || self.closed) {
                // Test all points between start_idx and end_idx
                let mut test_idx = (start_idx + 1) % len;
                while test_idx != end_idx {
                    // Only intermediate test points must be regular points (not arcs).
                    if self.shapes[test_idx].0 != SHAPE_IS_PT {
                        can_simplify = false;
                        break;
                    }

                    // Test if the point is within the allowed error
                    if !test_segment_hit(
                        self.points[test_idx],
                        self.points[start_idx],
                        self.points[end_idx],
                        tolerance,
                    ) {
                        can_simplify = false;
                        break;
                    }

                    test_idx = (test_idx + 1) % len;
                }

                if can_simplify {
                    // If we can simplify, move end_idx one further
                    end_idx = (end_idx + 1) % len;
                }
            }

            // If we couldn't simplify at all, move to the next point
            if end_idx == (start_idx + 2) % len {
                start_idx += 1;
            } else {
                // Otherwise, jump to the last point we could include in the simplification
                let new_start_idx = (end_idx + len - 1) % len;

                // If we looped all the way around, we're done
                if new_start_idx <= start_idx {
                    break;
                }

                start_idx = new_start_idx;
            }
        }

        // If we have only one point, we need to add a second point to make a line
        if new_points.len() == 1 {
            new_points.push(*self.points.last().unwrap());
            new_shapes.push(*self.shapes.last().unwrap());
        }

        // If we are not closed, then the start and end points of the original line
        // need to be the start and end points of the new line.
        if !self.closed && self.points.last() != new_points.last() {
            new_points.push(*self.points.last().unwrap());
            new_shapes.push(*self.shapes.last().unwrap());
        }

        self.points = new_points;
        self.shapes = new_shapes;
    }

    /// `Simplify2( aRemoveColinear )`: legacy simplify, used by the router.
    pub fn simplify2(&mut self, remove_colinear: bool) -> &mut Self {
        // Always try to keep at least 2 points otherwise, we're not really a line
        if self.point_count() < 3 {
            return self;
        } else if self.point_count() == 3 {
            if self.points[0] == self.points[1] {
                self.remove_one(1);
            }
            return self;
        }

        let mut pts_unique = Vec::new();
        let mut shapes_unique = Vec::new();

        let mut i = 0usize;
        let mut np = self.point_count() as usize;

        // stage 1: eliminate duplicate vertices
        while i < np {
            let mut j = i + 1;

            while j < np
                && self.points[i] == self.points[j]
                && (self.shapes[i] == self.shapes[j]
                    || self.shapes[i] == SHAPES_ARE_PT
                    || self.shapes[j] == SHAPES_ARE_PT)
            {
                j += 1;
            }

            let mut shape_to_keep = self.shapes[i];

            if shape_to_keep == SHAPES_ARE_PT {
                shape_to_keep = self.shapes[j - 1];
            }

            pts_unique.push(self.points[i]);
            shapes_unique.push(shape_to_keep);

            i = j;
        }

        self.points.clear();
        self.shapes.clear();
        np = pts_unique.len();

        let mut i = 0usize;

        // stage 2: eliminate colinear segments
        while i + 2 < np {
            let p0 = pts_unique[i];
            let mut n = i;

            if remove_colinear
                && shapes_unique[i] == SHAPES_ARE_PT
                && shapes_unique[i + 1] == SHAPES_ARE_PT
            {
                while n + 2 < np
                    && (Seg::new(p0, pts_unique[n + 2]).line_distance(pts_unique[n + 1], false) <= 1
                        || Seg::new(p0, pts_unique[n + 2])
                            .collinear(&Seg::new(p0, pts_unique[n + 1])))
                {
                    n += 1;
                }
            }

            self.points.push(p0);
            self.shapes.push(shapes_unique[i]);

            if n > i {
                i = n;
            }

            if n + 2 == np {
                self.points.push(pts_unique[np - 1]);
                self.shapes.push(shapes_unique[np - 1]);
                return self;
            }

            i += 1;
        }

        if np > 1 {
            self.points.push(pts_unique[np - 2]);
            self.shapes.push(shapes_unique[np - 2]);
        }

        self.points.push(pts_unique[np - 1]);
        self.shapes.push(shapes_unique[np - 1]);

        debug_assert_eq!(self.points.len(), self.shapes.len());

        self
    }

    /// `Collide( const VECTOR2I&, ... )` (arc-aware override)
    pub fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        mut actual: Option<&mut i32>,
        mut location: Option<&mut Vector2I>,
    ) -> bool {
        if self.is_closed() && self.point_inside_chain(p, clearance, false) {
            if let Some(loc) = location.as_deref_mut() {
                *loc = p;
            }
            if let Some(act) = actual.as_deref_mut() {
                *act = 0;
            }
            return true;
        }

        let mut closest_dist_sq: Ecoord = i64::MAX;
        let clearance_sq = Seg::square(clearance);
        let mut nearest = Vector2I::default();

        // Collide line segments
        for i in 0..self.segment_count() {
            if self.is_arc_segment(i) {
                continue;
            }

            let s = self.csegment(i);
            let pn = s.nearest_point(p);
            let dist_sq = (pn - p).squared_euclidean_norm();

            if dist_sq < closest_dist_sq {
                nearest = pn;
                closest_dist_sq = dist_sq;

                if closest_dist_sq == 0 {
                    break;
                }

                // If we're not looking for aActual then any collision will do
                if closest_dist_sq < clearance_sq && actual.is_none() {
                    break;
                }
            }
        }

        if closest_dist_sq == 0 || closest_dist_sq < clearance_sq {
            if let Some(loc) = location {
                *loc = nearest;
            }
            if let Some(act) = actual {
                *act = (closest_dist_sq as f64).sqrt() as i32;
            }
            return true;
        }

        // Collide arc segments
        for arc in &self.arcs {
            if arc.collide_point(p, clearance, actual.as_deref_mut(), location.as_deref_mut()) {
                return true;
            }
        }

        false
    }

    /// `Collide( const SEG&, ... )` (arc-aware override)
    pub fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        mut actual: Option<&mut i32>,
        mut location: Option<&mut Vector2I>,
    ) -> bool {
        if self.is_closed() && self.point_inside_chain(seg.a, 0, false) {
            if let Some(loc) = location.as_deref_mut() {
                *loc = seg.a;
            }
            if let Some(act) = actual.as_deref_mut() {
                *act = 0;
            }
            return true;
        }

        let mut closest_dist_sq: Ecoord = i64::MAX;
        let clearance_sq = Seg::square(clearance);
        let mut nearest = Vector2I::default();

        // Collide line segments
        for i in 0..self.segment_count() {
            if self.is_arc_segment(i) {
                continue;
            }

            let s = self.csegment(i);
            let dist_sq = s.squared_distance_seg(seg);

            if dist_sq < closest_dist_sq {
                if location.is_some() {
                    nearest = s.nearest_point_seg(seg);
                }

                closest_dist_sq = dist_sq;

                if closest_dist_sq == 0 {
                    break;
                }

                if closest_dist_sq < clearance_sq && actual.is_none() {
                    break;
                }
            }
        }

        if closest_dist_sq == 0 || closest_dist_sq < clearance_sq {
            if let Some(loc) = location {
                *loc = nearest;
            }
            if let Some(act) = actual {
                *act = (closest_dist_sq as f64).sqrt() as i32;
            }
            return true;
        }

        let mut closest_dist = (closest_dist_sq as f64).sqrt() as i64;

        // Collide arc segments
        for arc in &self.arcs {
            let mut dist = i32::MAX;
            let mut pos = Vector2I::default();

            let want_dist = actual.is_some() || location.is_some();

            if arc.collide_seg(
                seg,
                clearance,
                if want_dist { Some(&mut dist) } else { None },
                if location.is_some() { Some(&mut pos) } else { None },
            ) {
                if actual.is_none() {
                    return true;
                }

                if (dist as i64) < closest_dist {
                    closest_dist = dist as i64;
                    nearest = pos;
                }
            }
        }

        if closest_dist == 0 || closest_dist < clearance as i64 {
            if let Some(loc) = location {
                *loc = nearest;
            }
            if let Some(act) = actual {
                *act = closest_dist as i32;
            }
            return true;
        }

        false
    }

    /// `Format()`
    pub fn format(&self) -> String {
        let mut s = String::from("SHAPE_LINE_CHAIN( { ");

        for i in 0..self.point_count() {
            s.push_str(&format!(
                "VECTOR2I( {}, {})",
                self.points[i as usize].x, self.points[i as usize].y
            ));

            if i != self.point_count() - 1 {
                s.push_str(", ");
            }
        }

        s.push_str(&format!("}}, {} );", if self.closed { "true" } else { "false" }));

        s
    }
}

impl LineChainBase for ShapeLineChain {
    fn get_point(&self, index: i32) -> Vector2I {
        self.cpoint(index)
    }

    fn get_segment(&self, index: i32) -> Seg {
        self.csegment(index)
    }

    fn get_point_count(&self) -> usize {
        self.point_count() as usize
    }

    fn get_segment_count(&self) -> usize {
        self.segment_count() as usize
    }

    fn is_closed_chain(&self) -> bool {
        self.is_closed()
    }

    fn chain_shape_type(&self) -> ShapeType {
        ShapeType::LineChain
    }

    fn as_line_chain(&self) -> Option<&ShapeLineChain> {
        Some(self)
    }

    fn point_inside(&self, pt: Vector2I, accuracy: i32, use_bbox_cache: bool) -> bool {
        self.point_inside_chain(pt, accuracy, use_bbox_cache)
    }
}

impl Shape for ShapeLineChain {
    fn shape_type(&self) -> ShapeType {
        ShapeType::LineChain
    }

    fn bbox(&self, clearance: i32) -> Box2I {
        ShapeLineChain::bbox(self, clearance)
    }

    fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapeLineChain::collide_seg(self, seg, clearance, actual, location)
    }

    fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapeLineChain::collide_point(self, p, clearance, actual, location)
    }

    fn is_solid(&self) -> bool {
        false
    }

    fn get_width(&self) -> i32 {
        self.width
    }
}
