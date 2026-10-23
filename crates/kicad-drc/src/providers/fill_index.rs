//! Spatial index over one zone fill (one zone, one layer) for the item-vs-zone
//! clearance queries of the copper-clearance and solder-mask providers.
//!
//! KiCad answers `testItemAgainstZone` through `BOARD::m_CopperZoneRTreeCache`
//! (`DRC_RTREE::QueryColliding( bbox, shape, layer, clearance, &actual, &pos )`
//! over the fill's triangles), so a query only visits the fill near the item.
//! The port collides against the whole fill instead (`collide_polyset_shape`
//! through `collide_shapes_with_polyset`): a segment or circle walks every
//! edge of the fill (`SHAPE_POLY_SET::SquaredDistanceToSeg` /
//! `SquaredDistance`) after a containment test that walks every outline and
//! hole (`containsSingle`), and any other shape walks every triangle. On a
//! board-sized pour that is a few hundred thousand edges per query.
//!
//! [`IndexedFill`] is built once per (zone, layer) and returns exactly what
//! `collide_shapes_with_polyset( shapes, fill, clearance )` returns — the same
//! minimum `actual` and the same `location`, with the same tie-breaking — while
//! visiting only the edges / triangles that can decide the answer:
//!
//! * **Distance** (segment / circle): `SquaredDistanceToPolygon` keeps, per
//!   polygon, the FIRST edge (iteration order) with the minimum distance; the
//!   set keeps the first polygon with the minimum. The collide only uses the
//!   result when it is `0` or below `clearance²`, and every edge within that
//!   reach lies in the R-tree query box (inflated by `|clearance|` plus a
//!   margin for the rounding of `SEG::SquaredDistance`, see `QUERY_SLACK`), so
//!   the minimum over the candidates, ties broken by polygon and edge ordinal,
//!   is the same edge whenever the collide reports a hit. Edges are stored
//!   exactly as `IterateSegmentsWithHoles( polygon )` yields them.
//! * **Containment** (`containsSingle`, accuracy 1 = pure crossing parity per
//!   outline / hole): every edge toggles independently, so the parity only
//!   needs the edges that straddle the point's row. Those that toggle cross
//!   the row to the right of the point; because a closed chain has an even
//!   number of straddling edges, the parity of the ones crossing at or left of
//!   the point is the same, so the shorter of the two half-rows is queried.
//!   The per-edge test is `PointInside`'s own expression.
//! * **Triangles** (other shapes): the triangles `collide_polyset_shape` does
//!   not skip as out of reach all lie in the shape's bbox inflated by the
//!   clearance; they are visited in triangulation order, so the strict `<`
//!   minimum picks the same triangle.

use std::cell::OnceCell;
use std::rc::Rc;

use kicad_math::seg::Seg;
use kicad_math::shape_collisions::{collide_polyset_shape, collide_shapes, OwnedShape, ShapeRef};
use kicad_math::shape_line_chain::LineChainBase;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::util::rescale_i32;
use kicad_math::vector2d::Vector2I;
use rstar::{RTree, RTreeObject, AABB};

/// Extra IU added to the distance query box. `SEG::SquaredDistance( SEG )`
/// measures to rounded nearest points and `SEG::SquaredDistance( VECTOR2I )`
/// projects in `f64`, so a computed distance can read slightly below the true
/// one (the f64 error is ~5 · 2^-53 · |AP|², at most ~2·10^4 IU² for any two
/// `i32` points, i.e. < 150 IU even at zero clearance). Only widens the
/// candidate set.
const QUERY_SLACK: i64 = 256;

/// One fill edge, as `IterateSegmentsWithHoles( polygon )` yields it.
struct EdgeEntry {
    env: AABB<[i32; 2]>,
    seg: Seg,
    polygon: u32,
    /// Chain within the polygon (0 = outline, `1 + h` = hole `h`).
    chain: u32,
    /// Position in the polygon's segment iteration (tie-break).
    ordinal: u32,
    /// Also an edge of `PointInside`'s crossing loop (closed chain with ≥ 3
    /// points, not horizontal).
    crossing: bool,
}

impl RTreeObject for EdgeEntry {
    type Envelope = AABB<[i32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.env
    }
}

struct TriEntry {
    env: AABB<[i32; 2]>,
    tpoly: u32,
    tri: u32,
}

impl RTreeObject for TriEntry {
    type Envelope = AABB<[i32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.env
    }
}

fn corners(a: Vector2I, b: Vector2I) -> AABB<[i32; 2]> {
    AABB::from_corners([a.x.min(b.x), a.y.min(b.y)], [a.x.max(b.x), a.y.max(b.y)])
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// `(min_x, min_y, max_x, max_y)` inflated by `by`, as an envelope.
fn inflated_env(min_x: i64, min_y: i64, max_x: i64, max_y: i64, by: i64) -> AABB<[i32; 2]> {
    AABB::from_corners(
        [clamp_i32(min_x - by), clamp_i32(min_y - by)],
        [clamp_i32(max_x + by), clamp_i32(max_y + by)],
    )
}

/// A zone fill with its edge and triangle indexes. See the module docs.
pub struct IndexedFill {
    fill: Rc<ShapePolySet>,
    /// `SHAPE_POLY_SET::Collide( VECTOR2I, … )`'s `IsEmpty() || VertexCount()
    /// == 0` early-out, evaluated once.
    point_collide_empty: bool,
    edges: RTree<EdgeEntry>,
    /// x range of the crossing edges (bounds of the half-row queries).
    cross_min_x: i32,
    cross_max_x: i32,
    /// Triangle index, built on the first non-segment / non-circle query;
    /// `None` when the fill carries no up-to-date triangulation (then the
    /// triangle path falls back to `collide_polyset_shape`).
    triangles: OnceCell<Option<RTree<TriEntry>>>,
}

impl IndexedFill {
    /// Index `fill` (normally `BoardSnapshot::collision_fill`, which carries a
    /// cached triangulation).
    pub fn new(fill: Rc<ShapePolySet>) -> Self {
        let mut edges = Vec::new();
        let mut cross_min_x = i32::MAX;
        let mut cross_max_x = i32::MIN;

        for polygon in 0..fill.outline_count() {
            let chains = fill.polygon(polygon);
            let mut it = fill.iterate_segments_with_holes_of(polygon);
            let mut ordinal: u32 = 0;

            while let Some((seg, index)) = it.next_seg() {
                let chain = &chains[index.contour as usize];
                // `PointInside`'s loop visits (points[i], points[i+1 mod n]) of a
                // closed chain with at least 3 points, skipping horizontal edges;
                // for such a chain these are exactly its `Segment( i )`s.
                let crossing = chain.is_closed()
                    && chain.point_count() >= 3
                    && seg.b.y - seg.a.y != 0;

                if crossing {
                    cross_min_x = cross_min_x.min(seg.a.x.min(seg.b.x));
                    cross_max_x = cross_max_x.max(seg.a.x.max(seg.b.x));
                }

                edges.push(EdgeEntry {
                    env: corners(seg.a, seg.b),
                    seg,
                    polygon: polygon as u32,
                    chain: index.contour as u32,
                    ordinal,
                    crossing,
                });
                ordinal += 1;
            }
        }

        IndexedFill {
            point_collide_empty: fill.is_empty() || fill.vertex_count(-1, -1) == 0,
            fill,
            edges: RTree::bulk_load(edges),
            cross_min_x,
            cross_max_x,
            triangles: OnceCell::new(),
        }
    }

    /// The triangle index (`None` without an up-to-date triangulation).
    fn triangle_tree(&self) -> Option<&RTree<TriEntry>> {
        self.triangles
            .get_or_init(|| {
                let fill = &self.fill;
                fill.is_triangulation_up_to_date().then(|| {
                    let mut tris = Vec::new();
                    for tpoly in 0..fill.triangulated_poly_count() {
                        let tp = fill.triangulated_polygon(tpoly);
                        for tri in 0..tp.get_triangle_count() {
                            let t = tp.triangle(tri);
                            let min = [t.a.x.min(t.b.x).min(t.c.x), t.a.y.min(t.b.y).min(t.c.y)];
                            let max = [t.a.x.max(t.b.x).max(t.c.x), t.a.y.max(t.b.y).max(t.c.y)];
                            tris.push(TriEntry {
                                env: AABB::from_corners(min, max),
                                tpoly: tpoly as u32,
                                tri: tri as u32,
                            });
                        }
                    }
                    RTree::bulk_load(tris)
                })
            })
            .as_ref()
    }

    /// The indexed polygon set.
    pub fn fill(&self) -> &ShapePolySet {
        &self.fill
    }

    /// `collide_shapes_with_polyset( shapes, fill, clearance )`.
    pub fn collide_shapes(&self, shapes: &[OwnedShape], clearance: i32) -> Option<(i32, Vector2I)> {
        let mut best: Option<(i32, Vector2I)> = None;

        for s in shapes {
            if let Some((actual, pos)) = self.collide_shape(&s.as_shape_ref(), clearance) {
                let actual = actual.max(0);
                if best.map(|(ba, _)| actual < ba).unwrap_or(true) {
                    best = Some((actual, pos));
                }
                if actual <= 0 {
                    break;
                }
            }
        }

        best
    }

    /// `collide_polyset_shape( fill, shape, clearance, &actual, &location )`.
    pub fn collide_shape(&self, shape: &ShapeRef, clearance: i32) -> Option<(i32, Vector2I)> {
        match shape {
            ShapeRef::Segment(segment) => {
                let extra = segment.get_width() / 2;
                self.collide_seg(segment.get_seg(), clearance + extra)
                    .map(|(actual, pos)| (0.max(actual - extra), pos))
            }
            ShapeRef::Circle(circle) => {
                let extra = circle.get_radius();
                self.collide_point(circle.get_center(), clearance + extra)
                    .map(|(actual, pos)| (0.max(actual - extra), pos))
            }
            _ => self.collide_triangles(shape, clearance),
        }
    }

    /// The polygons (ascending) whose `containsSingle( pt, polygon, 1, false )`
    /// holds: odd crossing parity of the outline and even parity of every hole.
    fn polygons_containing(&self, pt: Vector2I) -> Vec<u32> {
        if self.cross_min_x > self.cross_max_x {
            return Vec::new();
        }

        // Toggling edges cross the row right of `pt`; the rest of a closed
        // chain's straddling edges (an even total) cross at or left of it.
        let right = (self.cross_max_x as i64 - pt.x as i64) <= (pt.x as i64 - self.cross_min_x as i64);
        let env = if right {
            AABB::from_corners([pt.x, pt.y], [self.cross_max_x.max(pt.x), pt.y])
        } else {
            AABB::from_corners([self.cross_min_x.min(pt.x), pt.y], [pt.x, pt.y])
        };

        let mut toggled: Vec<(u32, u32)> = Vec::new();

        for e in self.edges.locate_in_envelope_intersecting(env) {
            if !e.crossing {
                continue;
            }

            // `SHAPE_LINE_CHAIN::PointInside`'s per-edge test, verbatim.
            let p1 = e.seg.a;
            let p2 = e.seg.b;
            let diff = p2 - p1;
            let d = rescale_i32(diff.x, pt.y - p1.y, diff.y);

            if (p1.y >= pt.y) != (p2.y >= pt.y) && ((pt.x - p1.x < d) == right) {
                toggled.push((e.polygon, e.chain));
            }
        }

        toggled.sort_unstable();

        // Odd runs = chains whose parity says "inside".
        let mut inside_chains: Vec<(u32, u32)> = Vec::new();
        let mut i = 0;
        while i < toggled.len() {
            let mut j = i;
            while j < toggled.len() && toggled[j] == toggled[i] {
                j += 1;
            }
            if (j - i) % 2 == 1 {
                inside_chains.push(toggled[i]);
            }
            i = j;
        }

        let mut out = Vec::new();
        let mut k = 0;
        while k < inside_chains.len() {
            let polygon = inside_chains[k].0;
            let mut outline_inside = false;
            let mut in_hole = false;
            while k < inside_chains.len() && inside_chains[k].0 == polygon {
                if inside_chains[k].1 == 0 {
                    outline_inside = true;
                } else {
                    in_hole = true;
                }
                k += 1;
            }
            if outline_inside && !in_hole {
                out.push(polygon);
            }
        }

        out
    }

    /// Per polygon, the first edge (iteration order) with the minimum
    /// `dist` among the edges intersecting `env`: `(polygon, dist, edge)`,
    /// ascending by polygon.
    fn nearest_edges<'a>(
        &'a self,
        env: &AABB<[i32; 2]>,
        dist: impl Fn(&Seg) -> i64,
    ) -> Vec<(u32, i64, &'a EdgeEntry)> {
        let mut cands: Vec<(u32, i64, u32, &EdgeEntry)> = self
            .edges
            .locate_in_envelope_intersecting(*env)
            .map(|e| (e.polygon, dist(&e.seg), e.ordinal, e))
            .collect();

        cands.sort_unstable_by_key(|&(polygon, d, ordinal, _)| (polygon, d, ordinal));
        cands.dedup_by_key(|c| c.0);
        cands.into_iter().map(|(polygon, d, _, e)| (polygon, d, e)).collect()
    }

    /// `SHAPE_POLY_SET::Collide( const SEG&, clearance, &actual, &location )`.
    fn collide_seg(&self, seg: &Seg, clearance: i32) -> Option<(i32, Vector2I)> {
        let reach = (clearance as i64).abs() + QUERY_SLACK;
        let env = inflated_env(
            seg.a.x.min(seg.b.x) as i64,
            seg.a.y.min(seg.b.y) as i64,
            seg.a.x.max(seg.b.x) as i64,
            seg.a.y.max(seg.b.y) as i64,
            reach,
        );

        // `SquaredDistanceToPolygon( SEG )`: both endpoints contained → 0 at
        // the midpoint; else the edge minimum.
        let mut contained = self.polygons_containing(seg.a);
        if !contained.is_empty() {
            let at_b = self.polygons_containing(seg.b);
            contained.retain(|p| at_b.binary_search(p).is_ok());
        }

        let nearest = self.nearest_edges(&env, |edge| edge.squared_distance_seg(seg));

        // `SquaredDistanceToSeg`: first polygon (ascending) with the minimum.
        let mut min_distance_sq = i64::MAX;
        let mut nearest_pt = Vector2I::default();
        let mut ci = 0;
        let mut ni = 0;
        while ci < contained.len() || ni < nearest.len() {
            let pc = contained.get(ci).copied().unwrap_or(u32::MAX);
            let pn = nearest.get(ni).map(|n| n.0).unwrap_or(u32::MAX);
            let polygon = pc.min(pn);

            let (d, pt) = if pc == polygon {
                (0, (seg.a + seg.b) / 2.0)
            } else {
                let (_, d, edge) = nearest[ni];
                (d, edge.seg.nearest_point_seg(seg))
            };

            if pc == polygon {
                ci += 1;
            }
            if pn == polygon {
                ni += 1;
            }

            if d < min_distance_sq {
                min_distance_sq = d;
                nearest_pt = pt;
            }
        }

        let dist_sq = min_distance_sq;
        if dist_sq == 0 || dist_sq < Seg::square(clearance) {
            Some(((dist_sq as f64).sqrt() as i32, nearest_pt))
        } else {
            None
        }
    }

    /// `SHAPE_POLY_SET::Collide( const VECTOR2I&, clearance, &actual, &location )`.
    fn collide_point(&self, p: Vector2I, clearance: i32) -> Option<(i32, Vector2I)> {
        if self.point_collide_empty {
            return None;
        }

        let reach = (clearance as i64).abs() + QUERY_SLACK;
        let env = inflated_env(p.x as i64, p.y as i64, p.x as i64, p.y as i64, reach);

        let contained = self.polygons_containing(p);
        let nearest = self.nearest_edges(&env, |edge| edge.squared_distance(p));

        // `SquaredDistance( point )`: first polygon (ascending) with the minimum.
        let mut min_distance_sq = i64::MAX;
        let mut nearest_pt = Vector2I::default();
        let mut ci = 0;
        let mut ni = 0;
        while ci < contained.len() || ni < nearest.len() {
            let pc = contained.get(ci).copied().unwrap_or(u32::MAX);
            let pn = nearest.get(ni).map(|n| n.0).unwrap_or(u32::MAX);
            let polygon = pc.min(pn);

            let (d, pt) = if pc == polygon {
                (0, p)
            } else {
                let (_, d, edge) = nearest[ni];
                (d, edge.seg.nearest_point(p))
            };

            if pc == polygon {
                ci += 1;
            }
            if pn == polygon {
                ni += 1;
            }

            if d < min_distance_sq {
                min_distance_sq = d;
                nearest_pt = pt;
            }
        }

        let dist_sq = min_distance_sq;
        if dist_sq == 0 || dist_sq < Seg::square(clearance) {
            Some(((dist_sq as f64).sqrt() as i32, nearest_pt))
        } else {
            None
        }
    }

    /// `collide_polyset_shape`'s triangle loop (with its exact out-of-reach
    /// pre-filter) for shapes other than segments and circles.
    fn collide_triangles(&self, shape: &ShapeRef, clearance: i32) -> Option<(i32, Vector2I)> {
        let (Some((x0, y0, x1, y1)), Some(tree)) = (polygonal_bbox(shape), self.triangle_tree()) else {
            // No pre-filter applies (or no cached triangulation): the plain loop.
            let mut actual = 0;
            let mut pos = Vector2I::default();
            return collide_polyset_shape(&self.fill, shape, clearance, Some(&mut actual), Some(&mut pos))
                .then_some((actual, pos));
        };

        let env = inflated_env(x0, y0, x1, y1, (clearance as i64).max(0));
        let mut cands: Vec<(u32, u32)> = tree
            .locate_in_envelope_intersecting(env)
            .map(|t| (t.tpoly, t.tri))
            .collect();
        cands.sort_unstable();

        let mut best_actual = i32::MAX;
        let mut best_location = Vector2I::default();

        for (tpoly, tri) in cands {
            let tri = self.fill.triangulated_polygon(tpoly as usize).triangle(tri as usize);

            // `collide_polyset_shape`'s `out_of_reach`, verbatim.
            let tx0 = tri.a.x.min(tri.b.x).min(tri.c.x) as i64;
            let ty0 = tri.a.y.min(tri.b.y).min(tri.c.y) as i64;
            let tx1 = tri.a.x.max(tri.b.x).max(tri.c.x) as i64;
            let ty1 = tri.a.y.max(tri.b.y).max(tri.c.y) as i64;
            let gap = (tx0 - x1).max(x0 - tx1).max(ty0 - y1).max(y0 - ty1);
            if gap > 0 && gap >= clearance as i64 {
                continue;
            }

            let mut tri_actual = 0;
            let mut tri_location = Vector2I::default();

            if collide_shapes(
                shape,
                &ShapeRef::Triangle(&tri),
                clearance,
                Some(&mut tri_actual),
                Some(&mut tri_location),
                None,
            ) && tri_actual < best_actual
            {
                best_actual = tri_actual;
                best_location = tri_location;
            }
        }

        (best_actual < i32::MAX).then_some((0.max(best_actual), best_location))
    }
}

/// `collide_polyset_shape`'s `polygonal_bbox`: the vertex bbox of a shape
/// whose collision geometry is exactly its vertices' segments (simple
/// polygons, line chains, rectangles); `None` for anything else.
fn polygonal_bbox(shape: &ShapeRef) -> Option<(i64, i64, i64, i64)> {
    match shape {
        ShapeRef::Simple(s) => chain_point_bbox(*s),
        ShapeRef::LineChain(c) => chain_point_bbox(*c),
        ShapeRef::Rect(r) => {
            let b = r.bbox(0);
            Some((b.get_left() as i64, b.get_top() as i64, b.get_right() as i64, b.get_bottom() as i64))
        }
        _ => None,
    }
}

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
