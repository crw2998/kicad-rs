//! Spatial index of one zone fill island — the Rust counterpart of
//! `CN_ZONE_LAYER::m_rTree` (`connectivity_items.h`, `BuildRTree`,
//! `ContainsPoint`, `Collide`).
//!
//! KiCad answers "does this anchor / effective shape touch this island?" by
//! searching an R-tree of the island's fill *triangles* for the query bbox, so
//! a pad or track only ever meets the handful of triangles under it. This port
//! has always answered the same questions with different (but fixed) exact
//! predicates — parity point-in-polygon on the island outline, and
//! `SHAPE_POLY_SET::Collide` against the whole island (squared distance to
//! every island edge for segments and circles, the triangulated fallback for
//! polygons and arcs) — and each of those walked every vertex of the island
//! (or re-triangulated it) per query. On a poured 4-layer board that made
//! `check_zone_item` (track/via/pad × every overlapping island of every net)
//! dominate `ConnectivityData::build`.
//!
//! [`IslandIndex`] keeps those exact predicates and only changes which edges /
//! triangles are visited:
//!
//! * **Edges** (every segment `SHAPE_POLY_SET::IterateSegmentsWithHoles`
//!   yields for the island polygon, tagged with its contour) live in one
//!   bulk-loaded R-tree.
//!   * *Parity* (`SHAPE_LINE_CHAIN::PointInside`, accuracy ≤ 1): an edge can
//!     only toggle the crossing parity if it straddles `pt.y` and its crossing
//!     lies right of `pt.x`, so the edges outside the ray box
//!     `[pt.x - 2, +∞) × [pt.y, pt.y]` never toggle. The surviving edges run
//!     the identical integer test (`rescale` and all), so the parity is the
//!     same bit.
//!   * *Distance* (`SHAPE_POLY_SET::Collide( SEG / VECTOR2I, clearance )`):
//!     only the predicate `min_dist² == 0 || min_dist² < clearance²` is ever
//!     consumed, and an edge whose bbox lies farther than
//!     `clearance + DIST_SLACK` from the query cannot satisfy it (the computed
//!     distances are within a few IU of the true ones), so only edges in the
//!     inflated query box are measured.
//! * **Triangles** (the polygon/arc fallback of `SHAPE_POLY_SET::Collide`):
//!   the triangulation the old code rebuilt on *every* call
//!   (`build_triangulation(false)` of an untriangulated island) is built once,
//!   lazily, and R-tree indexed; the query box is exactly the shape bbox that
//!   `collide_polyset_shape`'s own exact pre-filter uses, and that pre-filter is
//!   re-applied, so the same set of triangles reaches the same `collide_shapes`
//!   call. Shapes without a vertex bbox (arcs) still visit every triangle —
//!   just without re-triangulating.
//!
//! Every query result is bit-identical to the brute-force predicate it
//! replaces; `ConnectivityAlgo::verify_zone_index_against_brute_force` (used by
//! `tests/zone_index.rs` on the corpus) checks that pair by pair.

use std::sync::OnceLock;

use rstar::{RStarInsertionStrategy, RTree, RTreeObject, RTreeParams, AABB};

use kicad_math::seg::Seg;
use kicad_math::shape_collisions::{collide_shapes, ShapeRef};
use kicad_math::shape_line_chain::LineChainBase;
use kicad_math::shape_poly_set::{ShapePolySet, TriRef};
use kicad_math::util::rescale_i32;
use kicad_math::vector2d::Vector2I;

/// Slack (IU) added to the distance-query boxes. The squared distances that
/// `SEG::SquaredDistance` computes carry at most a few hundred IU² of f64 /
/// integer-rounding error on board-sized coordinates, while an edge whose bbox
/// is `clearance + DIST_SLACK` away is at least `DIST_SLACK² = 10⁶` IU² past
/// the threshold, so no edge outside the box can pass the predicate.
const DIST_SLACK: i64 = 1_000;

/// Slack (IU) on the left end of the parity ray box: the crossing abscissa
/// `p1.x + rescale(...)` is a rounding of a point inside the edge's x-range,
/// so it can never lie left of `min(p1.x, p2.x)`; 2 IU covers any rounding.
const RAY_SLACK: i64 = 2;

/// Node fan-out for the island trees. They are only ever bulk-loaded and
/// queried, and the (default 6-wide) bulk load's recursive partitioning was
/// the larger part of their cost on big pours; wider nodes halve the depth
/// for a slightly longer leaf scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct IslandParams;

impl RTreeParams for IslandParams {
    const MIN_SIZE: usize = 8;
    const MAX_SIZE: usize = 24;
    const REINSERTION_COUNT: usize = 6;
    type DefaultInsertionStrategy = RStarInsertionStrategy;
}

type IslandTree<T> = RTree<T, IslandParams>;

/// One island edge, exactly as `IterateSegmentsWithHoles` yields it. The
/// envelope is stored: bulk loading asks for it many times per element.
#[derive(Debug, Clone, Copy)]
struct EdgeEntry {
    seg: Seg,
    /// 0 = outline, `1 + h` = hole `h`.
    contour: u32,
    env: AABB<[i64; 2]>,
}

impl EdgeEntry {
    fn new(seg: Seg, contour: u32) -> Self {
        let env = AABB::from_corners(
            [seg.a.x as i64, seg.a.y as i64],
            [seg.b.x as i64, seg.b.y as i64],
        );
        EdgeEntry { seg, contour, env }
    }
}

impl RTreeObject for EdgeEntry {
    type Envelope = AABB<[i64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.env
    }
}

/// One triangle of the island's `build_triangulation(false)`.
#[derive(Debug, Clone, Copy)]
struct TriEntry {
    tri: TriRef,
    env: AABB<[i64; 2]>,
}

impl TriEntry {
    fn new(t: TriRef) -> Self {
        let env = AABB::from_corners(
            [
                t.a.x.min(t.b.x).min(t.c.x) as i64,
                t.a.y.min(t.b.y).min(t.c.y) as i64,
            ],
            [
                t.a.x.max(t.b.x).max(t.c.x) as i64,
                t.a.y.max(t.b.y).max(t.c.y) as i64,
            ],
        );
        TriEntry { tri: t, env }
    }
}

impl RTreeObject for TriEntry {
    type Envelope = AABB<[i64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.env
    }
}

#[derive(Debug, Clone)]
struct TriIndex {
    tree: IslandTree<TriEntry>,
}

impl TriIndex {
    fn build(island: &ShapePolySet) -> Self {
        // `CacheTriangulation( false )` stores exactly what
        // `build_triangulation( false )` returns — the temporary triangulation
        // `collide_polyset_shape` builds for an island without a cached one.
        let mut tmp = island.clone();
        tmp.cache_triangulation(false);
        let mut all = Vec::new();
        for i in 0..tmp.triangulated_poly_count() {
            let tp = tmp.triangulated_polygon(i);
            for t in 0..tp.get_triangle_count() {
                all.push(TriEntry::new(tp.triangle(t)));
            }
        }
        TriIndex {
            tree: IslandTree::bulk_load_with_params(all),
        }
    }
}

/// Per-island acceleration structure (see the module docs). Built lazily the
/// first time an island is queried; immutable afterwards.
#[derive(Debug, Clone)]
pub struct IslandIndex {
    edges: IslandTree<EdgeEntry>,
    /// Per contour: does `point_inside_chain` run its parity loop at all
    /// (`closed && point_count >= 3`)? Index 0 = outline, `1 + h` = hole `h`.
    parity_ok: Vec<bool>,
    /// `SHAPE_POLY_SET::Collide( VECTOR2I )`'s
    /// `IsEmpty() || VertexCount() == 0` early-out.
    point_collide_disabled: bool,
    tris: OnceLock<TriIndex>,
}

impl IslandIndex {
    /// Index polygon 0 of `island` (a [`crate::connectivity_items::ZoneLayerData`]
    /// island always holds exactly one polygon; `None` otherwise, and the
    /// caller falls back to the brute-force predicates).
    pub fn build(island: &ShapePolySet) -> Option<Self> {
        if island.outline_count() != 1 {
            return None;
        }
        let poly = island.polygon(0);
        let parity_ok: Vec<bool> = poly
            .iter()
            .map(|c| c.is_closed() && c.point_count() >= 3)
            .collect();
        let mut edges = Vec::new();
        let mut it = island.iterate_segments_with_holes_of(0);
        while let Some((seg, index)) = it.next_seg() {
            edges.push(EdgeEntry::new(seg, index.contour as u32));
        }
        Some(IslandIndex {
            edges: IslandTree::bulk_load_with_params(edges),
            parity_ok,
            point_collide_disabled: island.is_empty() || island.vertex_count(-1, -1) == 0,
            tris: OnceLock::new(),
        })
    }

    /// Crossing parity of every contour for the `+x` ray from `pt`, with the
    /// exact integer test of `SHAPE_LINE_CHAIN::PointInside`. Returns
    /// `(outline parity, any hole parity)`, each only for contours whose
    /// parity loop runs (`parity_ok`).
    fn ray_parities(&self, pt: Vector2I) -> (bool, bool) {
        let ray = AABB::from_corners(
            [pt.x as i64 - RAY_SLACK, pt.y as i64],
            [i32::MAX as i64 + 1, pt.y as i64],
        );
        let ncontours = self.parity_ok.len();
        let mut outline = false;
        // Holes are rare (stored fills are fractured), so only allocate for them.
        let mut holes: Vec<bool> = Vec::new();
        if ncontours > 1 {
            holes.resize(ncontours - 1, false);
        }
        for e in self.edges.locate_in_envelope_intersecting(ray) {
            let (p1, p2) = (e.seg.a, e.seg.b);
            let diff = p2 - p1;
            if diff.y == 0 {
                continue;
            }
            let d = rescale_i32(diff.x, pt.y - p1.y, diff.y);
            if ((p1.y >= pt.y) != (p2.y >= pt.y)) && (pt.x - p1.x < d) {
                if e.contour == 0 {
                    outline = !outline;
                } else {
                    let h = &mut holes[e.contour as usize - 1];
                    *h = !*h;
                }
            }
        }
        let outline = outline && self.parity_ok.first().copied().unwrap_or(false);
        let any_hole = holes
            .iter()
            .zip(self.parity_ok.iter().skip(1))
            .any(|(&inside, &ok)| inside && ok);
        (outline, any_hole)
    }

    /// `SHAPE_POLY_SET::PointInside( pt, 0, false )` of the island (outline
    /// parity only — `PointInside` does not look at holes).
    pub fn point_inside(&self, pt: Vector2I) -> bool {
        self.ray_parities(pt).0
    }

    /// `SHAPE_POLY_SET::containsSingle( pt, 0, 1, false )`: inside the outline
    /// and in no hole.
    pub fn contains_single(&self, pt: Vector2I) -> bool {
        let (outline, any_hole) = self.ray_parities(pt);
        outline && !any_hole
    }

    /// Does any island edge whose bbox meets `[lo, hi]` satisfy `hit`?
    fn any_edge_near(&self, lo: [i64; 2], hi: [i64; 2], mut hit: impl FnMut(&Seg) -> bool) -> bool {
        let env = AABB::from_corners(lo, hi);
        self.edges
            .locate_in_envelope_intersecting(env)
            .any(|e| hit(&e.seg))
    }

    /// `containsSingle`, short-circuited to `false` for a point the caller
    /// already found outside the outline (`containsSingle` needs the outline
    /// parity, and both are the same pure function of the point).
    fn contains_single_hinted(&self, pt: Vector2I, outside: &[Vector2I]) -> bool {
        !outside.contains(&pt) && self.contains_single(pt)
    }

    /// `SHAPE_POLY_SET::Collide( const SEG&, clearance )` (no actual/location)
    /// on the single-polygon island:
    /// `SquaredDistanceToSeg == 0 || < clearance²`. `outside`: points known
    /// to fail [`IslandIndex::point_inside`] (may be empty).
    pub fn collide_seg_hinted(&self, seg: &Seg, clearance: i32, outside: &[Vector2I]) -> bool {
        // `SquaredDistanceToPolygon( SEG )`: a segment with both ends inside
        // is at distance 0.
        if self.contains_single_hinted(seg.a, outside) && self.contains_single_hinted(seg.b, outside)
        {
            return true;
        }
        let limit = Seg::square(clearance);
        let r = clearance.unsigned_abs() as i64 + DIST_SLACK;
        let lo = [
            seg.a.x.min(seg.b.x) as i64 - r,
            seg.a.y.min(seg.b.y) as i64 - r,
        ];
        let hi = [
            seg.a.x.max(seg.b.x) as i64 + r,
            seg.a.y.max(seg.b.y) as i64 + r,
        ];
        self.any_edge_near(lo, hi, |s| {
            let d = s.squared_distance_seg(seg).max(0);
            d == 0 || d < limit
        })
    }

    /// `SHAPE_POLY_SET::Collide( const VECTOR2I&, clearance )` (no
    /// actual/location) on the single-polygon island. `outside` as for
    /// [`IslandIndex::collide_seg_hinted`].
    pub fn collide_point_hinted(&self, p: Vector2I, clearance: i32, outside: &[Vector2I]) -> bool {
        if self.point_collide_disabled {
            return false;
        }
        if self.contains_single_hinted(p, outside) {
            return true;
        }
        let limit = Seg::square(clearance);
        let r = clearance.unsigned_abs() as i64 + DIST_SLACK;
        let lo = [p.x as i64 - r, p.y as i64 - r];
        let hi = [p.x as i64 + r, p.y as i64 + r];
        self.any_edge_near(lo, hi, |s| {
            let d = s.squared_distance(p);
            d == 0 || d < limit
        })
    }

    /// The triangulated fallback of `SHAPE_POLY_SET::Collide( SHAPE*, 0 )`
    /// (`collide_polyset_shape` for anything but a segment or circle, no
    /// actual/location wanted): any triangle passing the exact bbox pre-filter
    /// that `collide_shapes` says collides.
    pub fn collide_triangulated(&self, island: &ShapePolySet, shape: &ShapeRef) -> bool {
        let tris = self.tris.get_or_init(|| TriIndex::build(island));
        let collides =
            |t: &TriRef| collide_shapes(shape, &ShapeRef::Triangle(t), 0, None, None, None);
        match polygonal_bbox(shape) {
            Some((x0, y0, x1, y1)) => {
                // The pre-filter of `collide_polyset_shape` at clearance 0:
                // skip a triangle iff its bbox is strictly separated from the
                // shape's (gap > 0). The R-tree box query returns exactly the
                // non-separated triangles; re-test the gap anyway so the
                // visited set cannot drift from the filter.
                let out_of_reach = |t: &TriRef| -> bool {
                    let tx0 = t.a.x.min(t.b.x).min(t.c.x) as i64;
                    let ty0 = t.a.y.min(t.b.y).min(t.c.y) as i64;
                    let tx1 = t.a.x.max(t.b.x).max(t.c.x) as i64;
                    let ty1 = t.a.y.max(t.b.y).max(t.c.y) as i64;
                    let gap = (tx0 - x1).max(x0 - tx1).max(ty0 - y1).max(y0 - ty1);
                    gap > 0
                };
                let env = AABB::from_corners([x0, y0], [x1, y1]);
                tris.tree
                    .locate_in_envelope_intersecting(env)
                    .any(|t| !out_of_reach(&t.tri) && collides(&t.tri))
            }
            // No vertex bbox (arcs): every triangle, as the original loop
            // (the answer is an OR, so visiting order is irrelevant).
            None => tris.tree.iter().any(|t| collides(&t.tri)),
        }
    }
}

/// Mirror of `shape_collisions::polygonal_bbox` (private in kicad-math): the
/// vertex bbox of a shape whose collision geometry is exactly its vertices'
/// segments, `None` for anything else.
fn polygonal_bbox(shape: &ShapeRef) -> Option<(i64, i64, i64, i64)> {
    match shape {
        ShapeRef::Simple(s) => chain_point_bbox(*s),
        ShapeRef::LineChain(c) => chain_point_bbox(*c),
        ShapeRef::Rect(r) => {
            let b = r.bbox(0);
            Some((
                b.get_left() as i64,
                b.get_top() as i64,
                b.get_right() as i64,
                b.get_bottom() as i64,
            ))
        }
        _ => None,
    }
}

/// `(min_x, min_y, max_x, max_y)` over a chain's vertices, `None` if empty.
fn chain_point_bbox(c: &dyn LineChainBase) -> Option<(i64, i64, i64, i64)> {
    let n = c.get_point_count();
    if n == 0 {
        return None;
    }
    let p0 = c.get_point(0);
    let mut bb = (p0.x as i64, p0.y as i64, p0.x as i64, p0.y as i64);
    for i in 1..n {
        let p = c.get_point(i as i32);
        bb.0 = bb.0.min(p.x as i64);
        bb.1 = bb.1.min(p.y as i64);
        bb.2 = bb.2.max(p.x as i64);
        bb.3 = bb.3.max(p.y as i64);
    }
    Some(bb)
}
