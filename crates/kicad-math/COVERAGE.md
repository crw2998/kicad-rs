# kicad-math coverage (base layer)

Scope of this crate: the **foundation layer** of `libs/kimath` (vectors, boxes,
angles, segments, trigo, arc, circle, shape base).  `SHAPE_LINE_CHAIN`,
`SHAPE_POLY_SET` and the remaining shapes are owned by a later shapes layer that
builds on the `Shape` trait defined here.

## C++ source -> Rust module map

| C++ file / class | Rust module | Status | Notes |
|---|---|---|---|
| `math/util.h` / `src/math/util.cpp` (`KiROUND`, `rescale<int>`, `rescale<int64_t>`, `sign`, `equals`, `KiCheckedCast`) | `src/util.rs` | Ported | `rescale<int64_t>` uses `i128` like the C++ `__int128` path. `KiCheckedCast`/`KiROUND` overflow *logging* omitted (clamping behavior kept). `isqrt` (from `seg.cpp`) lives here. |
| `math/vector2d.h` (`VECTOR2<T>`, `VECTOR2I/L/D`, lexicographical helpers, `KiROUND(VECTOR2D)`) | `src/vector2d.rs` | Ported | Generic over `i32`/`i64`/`f64` via the `VecCoord` trait carrying `extended_type` (`i64` for `i32`). Dot/cross/squared-norm/squared-distance computed in the extended type. `Resize`, `EuclideanNorm` (45-degree fast path + `KiROUND`), `operator/(double)` (KiROUND-with-`int`-return quirk) ported exactly. C++ `operator<` etc. (squared-norm compare) exposed as `norm_lt/le/gt/ge` since a Rust `PartialOrd` impl would contradict `PartialEq`. `float`/`unsigned` specializations and stream operators deliberately omitted (unused by the geometry core). |
| `math/vector3.h` (`VECTOR3<T>`) | `src/vector3.rs` | Ported | `Cross` in coordinate type and truncating `EuclideanNorm`, bug-for-bug. `VECTOR3U` omitted. |
| `math/box2.h` (`BOX2<Vec>`, `BOX2I/L/D`, `BOX2ISafe`, `KiROUND(BOX2D)`) | `src/box2.rs` | Ported | Size stored in the extended type (i64-safe area/diagonal/corners). `Inflate`, `Merge` (box+point), `Intersect(s)`, `Contains`, `SquaredDistance` (point + box), `Normalize`, `NearestPoint`, `FarthestPointTo`, `IntersectsCircle(Edge)`, `GetBoundingBoxRotated`, segment & rotated-rect `Intersects` (Box2I only) ported. `SquaredDistance(point)` keeps the C++ `m_Pos.x - x2` expression bug-for-bug (zero distance beyond right/bottom edge). `IsBOX2Safe`, the `BOX2ISafe(pos,size)` overloads and `GetSizeMax`'s int-narrowing return are simplified/omitted (noted in code). |
| `math/box2_minmax.h`, `math/matrix3x3.h`, `math/vector2wx.h` | — | Deliberately omitted | Not part of the base-layer task (`BOX2_MINMAX` is a triangulation helper; matrix used by view code; wx interop N/A). |
| `geometry/eda_angle.h` / `.cpp` (`EDA_ANGLE`) | `src/eda_angle.rs` | Ported | Degrees-as-f64 storage, the angle-type constructor (`TENTHS_OF_A_DEGREE_T`/`DEGREES_T`/`RADIANS_T`), vector constructor with exact axis/45-degree special cases, `Normalize`, `NormalizeNegative`, `Normalize90/180/720`, exact `Sin`/`Cos` special-casing, `IsCardinal(90)`, `KeepUpright`, `Round`, `IsParallelTo`, all operators and the `ANGLE_*` constants. |
| `geometry/seg.h` / `.cpp` (`SEG`) | `src/seg.rs` | Ported | Integer-exact `SquaredDistance` (point + seg), `NearestPoint` (point + seg), `NearestPoints`, `Intersect`/`Intersects`/`IntersectLines` with the overflow-safe i64 math, collinear-overlap midpoint logic and i32-range overflow rejection, `IntersectsLine(slope, offset)`, `Collide`, `Collinear`/`ApproxCollinear`/`ApproxParallel`/`ApproxPerpendicular` (`mutualDistanceSquared`), `Side`, `LineDistance`, `LineProject`, `ReflectPoint`, `CanonicalCoefs`, `Contains`, `Overlaps`, `Angle`, `TCoef`, `Center`, `PerpendicularSeg`/`ParallelSeg`. Out-parameters modelled as `Option<&mut _>`; `IntersectsLine` returns `Option<Vector2I>`. C++ `operator<` omitted. |
| `trigo.h` / `src/trigo.cpp` | `src/trigo.rs` | Ported | `RotatePoint` (int + double, origin + centre variants, exact cardinal special cases, `KiROUND`), `GetRotated`, `IsPointOnSegment`, `SegmentIntersectsSegment`, `TestSegmentHit`, `CalcArcMid`, `CalcArcCenter` (all three overloads, including the error-propagation + round-number-snapping algorithm and the coincident-point centroid fallback), `InterceptsPositive/NegativeX`, `DEG2RAD`/`RAD2DEG`/`RAD2DECIDEG`, decidegree normalizers. `CalcArcAngles` does not exist in current C++ master; its role is `SHAPE_ARC::Get{Start,End,Central}Angle` (ported). The `#ifdef`'d `CircleCenterFrom3Points` alternative is omitted (disabled in C++ too). |
| `geometry/geometry_utils.h` / `.cpp` | `src/geometry_utils.rs` | Partially ported | `GetArcToSegmentCount`, `CircleToEndSegmentDeltaRadius`, `GetCircleToPolyCorrection`, `GetVectorSnapped45/90`, `GetClampedCoords`, `IsVec2SafeXY`, `ClipLine` (Cohen-Sutherland), `KIGEOM::BoxHitTest` (point/box overloads). Omitted: the process-global `DISABLE_ARC_RADIUS_CORRECTION` RAII switch (callers should pass 0 instead); the `SHAPE_LINE_CHAIN`-based `BoxHitTest`/`ShapeHitTest` overloads (shapes layer). |
| `geometry/circle.h` / `.cpp` (`CIRCLE`) | `src/circle.rs` | Ported | `Intersect(CIRCLE)`, `Intersect(SEG)`, `IntersectLine`, `NearestPoint`/`FurthestPoint` (int + double), both `Contains` overloads (`contains` = on-circumference-within-`MIN_PRECISION_IU`; `contains_inside` = the non-const interior test), `ConstructFromTanTanPt` (fillet construction; `wxCHECK` failures return the partial result without asserting). |
| `geometry/shape.h` (`SHAPE_TYPE`, `SHAPE`, `SHAPE_BASE`) | `src/shape.rs` | Partially ported (by design) | `ShapeType` enum (all 11 variants), `MIN_PRECISION_IU`, and a minimal `Shape` trait: `shape_type()`, `bbox(clearance)`, `centre()` (bbox-centre default), `collide_seg(seg, clearance, actual, location)`, `collide_point` (default = degenerate-seg collide, like C++), `is_solid`, `get_start/get_end/get_width`. Omitted until the shapes layer: shape-vs-shape `Collide` dispatch (`shape_collisions.cpp`), `GetClearance`, `NearestPoints`, `PointInside`, `TransformToPolygon`, `Format`/`Parse`, indexable subshapes. |
| `geometry/shape_circle.h` (`SHAPE_CIRCLE`) | `src/shape_circle.rs` | Ported (core) | BBox, `Collide(SEG)` (with intersection-location logic), getters/setters, move/rotate; implements `Shape`. Needed by `SHAPE_ARC::Collide`. `Format`/`TransformToPolygon` deferred. |
| `geometry/shape_arc.h` / `.cpp` (`SHAPE_ARC`) | `src/shape_arc.rs` | Ported (core) | Start/mid/end representation with cached center/radius/bbox (`update_values`, including the quadrant-point bbox logic); constructors: center+start+angle, three-point, tangent-to-two-segments, `ConstructFromStartEndAngle`, `ConstructFromStartEndCenter` (incl. the C++ quirk of ignoring `aWidth`); `GetStartAngle`/`GetEndAngle`/`GetCentralAngle`/`GetLength`/`GetRadius`/`GetChord`; `BBox`; point collision (`Collide(VECTOR2I)`) and segment collision (`Collide(SEG)`) including the near-INT_MAX-radius fallbacks; `IntersectLine`, `Intersect(CIRCLE)`, `Intersect(SHAPE_ARC)`; `NearestPoint(VECTOR2I)`; `ConvertToPolyline` with the exact `GetArcToSegmentCount`/`CircleToEndSegmentDeltaRadius` max-error logic (returns `Vec<Vector2I>`; the shapes layer wraps it in `SHAPE_LINE_CHAIN`); `IsCCW`, `IsEffectiveLine`, `Move`, `Rotate`, `Mirror` (point + axis), `Reverse(d)`; `ARC_HIGH_DEF`/`ARC_LOW_DEF` constants (5000/20000 nm, from `base_units.h` PCB scale). Omitted: the `NearestPoints(...)` family (needs `SHAPE_RECT`/line chain; the arc/seg/circle variants can be added by the shapes layer), `TransformToPolygon` (needs `SHAPE_POLY_SET`). |
| Other `geometry/*` (line, half_line, ellipse, oval, distribute, convex_hull, corner ops, direction45, vertex_set, triangulation, rtree, shape_index, …) | — | Deliberately omitted | Outside the base-layer scope; for the shapes/extras layers. |

## C++ tests ported (from `qa/tests/libs/kimath/`)

| C++ test file | Rust test file | Notes |
|---|---|---|
| `math/test_util.cpp` | `tests/test_util.rs` | All 48 `rescale<int64_t>` cases incl. the INT64_MAX cases. |
| `math/test_vector2.cpp` | `tests/test_vector2.rs` | `Constexpr` (run-time), cross, dot, resize (exact integer expectations), casting subset for i32/i64/f64 (float/unsigned specializations not implemented). |
| `math/test_box2.cpp` | `tests/test_box2.rs` | All cases (ctor, inflate, ByCorners/ByCenter, merge, nearest/farthest point, circle intersections). |
| `geometry/test_eda_angle.cpp` | `tests/test_eda_angle.rs` | All normalize cases + constants, plus extra exact-trig/cardinal checks encoding eda_angle.h semantics. |
| `geometry/test_segment.cpp` | `tests/test_segment.rs` | All data tables: SegSegDistance, SegVecDistance (incl. issue 18473), SegSegCollision, collinear/parallel/perpendicular, parallel/perpendicular construction, LineDistance(Sided), full SegSegIntersection table and all the focused intersection/IntersectsLine test cases. |
| `geometry/test_circle.cpp` | `tests/test_circle.rs` | Contains, NearestPoint, Intersect(circle/seg/line) incl. the KiROUND-overflow regression cases, ConstructFromTanTanPt. |
| `geometry/test_shape_arc.cpp` | `tests/test_shape_arc.rs` | NullCtor, BasicSMEGeom, BasicCPAGeom, BasicTTRGeom (all 8 segment-order variants), BasicSECGeom, CollidePt (full table incl. issue 11358), CollideSeg (full table incl. collide-point locations), ArcToPolyline, DegenerateArcCoincidentPoints, CollideNearlyFlatArcDoesNotOverflow. **Deferred to shapes layer** (need `SHAPE_LINE_CHAIN`/`SHAPE_POLY_SET`/shape-vs-shape dispatch): CollideArc, CollideCircle, CollideArcToShapeLineChain, CollideArcToPolygonApproximation, TransformShallowArcToPolygon, TransformVeryShallowArcToPolygon, TransformIssue22475ArcToPolygon. |

## Property tests (`tests/proptests.rs`)

- Rotation by 4 x 90 degrees is the identity on integer points; cardinal rotations
  preserve the squared norm exactly.
- `SEG` distance symmetry (`Distance` and `SquaredDistance`).
- `BOX2` merge monotonicity (merged box contains both inputs; idempotent).
- Arc -> polyline max-error bound: every polyline vertex and every sampled
  true-arc point within `max(max_error, actual_error/2 + 1) + 2` of the
  polyline/circle, over random centers/radii/angles/error budgets.
  (Shapes-layer update: the original `max_error + 2` bound was latently flaky -
  the C++ algorithm's `seg360` truncation can push the effective error above
  `aMaxError` for short arcs; the bound now uses the error the algorithm
  itself reports via `aActualError`, matching the C++ contract bug-for-bug.)

## Semantic deviations

1. **No overflow logging/asserts**: `KiROUND`/`KiCheckedCast` clamp silently;
   `wxASSERT`/`wxCHECK` sites return the C++ release-mode fallback values.
2. **Integer overflow wraps deterministically**: C++ signed overflow is UB; the
   port uses `wrapping_*` arithmetic in the vector/box primitives so debug builds
   behave like typical release C++ (two's-complement wrap) instead of panicking.
3. **Out-of-range float->int casts saturate**: C++ `static_cast<int>(huge double)`
   is UB; Rust `as` saturates.  Affected paths are guarded by the same
   `INT_MAX/2` radius checks as the C++.
4. `Vector2`'s C++ `operator< / <= / > / >=` (squared-norm comparison) are
   exposed as named methods (`norm_lt`, ...) to avoid an inconsistent
   `PartialOrd`.
5. `DISABLE_ARC_RADIUS_CORRECTION` (a process-global) is not ported;
   `get_circle_to_poly_correction` always returns `max_error`.
6. `BOX2::SquaredDistance(point)` ports the C++ `m_Pos.x - x2` expression
   bug-for-bug (see `// NOTE(kicad parity)` in `box2.rs`).
7. `EDA_ANGLE::Normalized()` is an alias of `normalize()` (both by-value in Rust).

## API exposed for the shapes layer

`shape::Shape` is the integration point: implement `shape_type()`,
`bbox(clearance) -> Box2I`, `collide_seg(&Seg, clearance, Option<&mut i32>,
Option<&mut Vector2I>) -> bool` and `is_solid()`; `collide_point` and `centre`
have C++-equivalent defaults.  `ShapeArc::convert_to_polyline` returns
`Vec<Vector2I>` ready to be wrapped into `SHAPE_LINE_CHAIN`, and `Seg`/`Circle`/
`ShapeCircle`/`ShapeArc` expose all the primitives `shape_line_chain.cpp` /
`shape_poly_set.cpp` call (`SquaredDistance`, `NearestPoint`, `Intersect`,
`Collide`, canonical coefs, etc.).

---

# Shapes layer

Builds on the base layer above.  Boolean operations use the `i_overlay` crate
(KiCad uses Clipper2); triangulation uses the `i_triangle` crate (KiCad uses
its own ear-clipper in `polygon_triangulation.h`).

## C++ source -> Rust module map (shapes layer)

| C++ file / class | Rust module | Status | Notes |
|---|---|---|---|
| `geometry/shape_line_chain.h` / `src/geometry/shape_line_chain.cpp` (`SHAPE_LINE_CHAIN`, `SHAPE_LINE_CHAIN_BASE`, `CLIPPER_Z_VALUE`) | `src/shape_line_chain.rs` | Ported | Full `m_shapes` arc-metadata bookkeeping (`Append` point/chain/arc, `Insert`, `Replace`, `Remove`, `RemoveShape`, `Slice`, `Split` (point + 3-way), `Simplify` (current master algorithm), `Simplify2`, `RemoveDuplicatePoints`, `convertArc`/`splitArc`/`amendArc`/`fixIndicesRotation`/`mergeFirstLastPointIfNeeded`), `SegmentCount`/`PointCount`/`ShapeCount`/`NextShape` semantics with closed chains, `ArcCount`/`ArcIndex`/`IsArcSegment`/`IsArcStart`/`IsArcEnd`/`IsSharedPt`/`IsPtOnArc`, `Find`/`FindSegment`, `PathLength`, `PointAlong`, `Area`, arc-aware `Collide` (point + seg with clearance/actual/location), `PointInside`/`PointOnEdge`/`EdgeContainingPoint`, `CheckClearance`, `Distance`/`SquaredDistance`, `Intersect` (seg + chain-chain with `INTERSECTION` records and the sorted-extent sweep), `Intersects`, `SelfIntersecting`, `SelfIntersectingWithArcs`, `NearestPoint` (point + seg), `NearestSegment`, `ClosestPoints`, `GenerateBBoxCache` + cached bbox, `CompareGeometry` (incl. cyclical), `Reverse`, `ClearArcs`, `Length`, `Move`/`Mirror` (ref + axis)/`Rotate`, `Width`, `Format`, `OffsetLine` (in `shape_poly_set.rs`, needs the polyset). The Clipper2-path constructor is `from_path_with_arcs` (takes `(point, (arcidx, arcidx))` records). `SHAPE_LINE_CHAIN_BASE` is the `LineChainBase` trait with the C++ base algorithms as provided methods. Omitted: `Parse` (stream IO), `POINT_INSIDE_TRACKER` (unused by tests/this layer). `ClosestSegmentsFast` is implemented as the exact full segment-pair scan (the C++ box-partition heuristic is approximate; ours returns the true minimum — documented deviation). |
| `geometry/shape_rect.h` / `.cpp` (`SHAPE_RECT`) | `src/shape_rect.rs` | Ported (sharp corners) | BBox, `Collide(SEG)` with the bbox-contains early-outs and equal-distance nearest-point tie-break, `Outline`, `GetInflated`, `Diagonal`, `Normalize`, `Rotate`. Rounded-corner support (`m_radius > 0` / `ROUNDRECT`, `TransformToPolygon`) is **not ported**; the radius accessors exist and the `radius > 0` code paths fall back to the sharp outline. |
| `geometry/shape_segment.h` (`SHAPE_SEGMENT`) | `src/shape_segment.rs` | Ported | All collision/getter/transform methods; `BySizeAndCenter` and `Is45Degree` omitted (unused here). |
| `geometry/shape_simple.h` (`SHAPE_SIMPLE`) | `src/shape_simple.rs` | Ported | Closed filled chain implementing `LineChainBase`. |
| `geometry/shape_poly_set.h` / `.cpp` (`SHAPE_POLY_SET`) | `src/shape_poly_set.rs` | Ported (core) | `POLYGON` = `PolySetPolygon`; `NewOutline`/`NewHole`/`AddOutline`/`AddHole`/`AddPolygon`/`Append` (xy/point/arc/set), vertex API (`CVertex`, `InsertVertex`, `SetVertex`, `RemoveVertex`, `GetRelativeIndices`, `GetGlobalIndex`, `GetNeighbourIndexes`, `IsVertexInHole`, `TotalVertices`, `FullPointCount`, `VertexCount`), vertex/segment iterators (`VertexIterator`/`SegmentIterator` with the exact `Advance`/`operator bool` semantics; also Rust `Iterator`), **boolean ops** `BooleanAdd/Subtract/Intersection/Xor` (self + binary) via `i_overlay` `OverlayRule` + `FillRule::NonZero` + `keep_all_points` (mirrors Clipper2 `PreserveCollinear=true`), `BuildPolysetFromOrientedPaths`, `RebuildHolesFromContours`, **Inflate/Deflate/OffsetLineChain/InflateWithLinkedHoles** via `i_overlay` outline/stroke offsetting (segment count from `GetArcToSegmentCount` like the C++), `Simplify` (incl. ported `splitCollinearOutlines`/`isExteriorWaist`), `SimplifyOutlines`, `NormalizeAreaOutlines`, **Fracture/Unfracture** (ports of `fractureSingleCacheFriendly`/`processHole` and `unfractureSingle`), `HasHoles`/`HasTouchingHoles`, `IsSelfIntersecting`/`IsPolygonSelfIntersecting`, `Collide` (point/seg/shape), `CollideVertex`/`CollideEdge`, `Contains`/`containsSingle`/`PointInside`/`PointOnEdge`, `SquaredDistance`/`SquaredDistanceToPolygon` (point + seg)/`SquaredDistanceToSeg`, `BBox`/`BuildBBoxCaches`/`BBoxFromCaches`, `RemoveNullSegments`, `Move`/`Mirror`/`Rotate`/`Scale`, `Area`, `ArcCount`/`GetArcs`/`ClearArcs`, `Subset`/`UnitSet`/`DeletePolygon`/`RemoveContour`/`RemoveOutline`/`RemoveAllContours`, `CacheTriangulation` + `TRIANGULATED_POLYGON` (+ `TRI` as `TriRef`), `GetHash` (std hasher, **not** MMH3-compatible), `Format`. Omitted: `Parse`, `ChamferPolygon`/`FilletPolygon`/`Chamfer`/`Fillet`, `GenerateHatchLines`, `splitSelfTouchingOutlines` (triangulation fallback path not needed with `i_triangle`), the parallel triangulation task submitter. |
| `geometry/shape_collisions.cpp` | `src/shape_collisions.rs` | Ported | The full pairwise `Collide` matrix between circle/rect/segment/arc/line-chain/simple/poly-set/triangle with clearance, actual-distance, location and MTV semantics (`pushoutForce`, `CollCaseReversed` MTV negation, compound largest-MTV merge). Dispatch is the `ShapeRef` enum + `collide_shapes` (replaces `SHAPE::Collide(SHAPE*)`). `SHAPE_ELLIPSE` collisions are not ported (ellipse shape out of scope). |
| `geometry/shape_compound.h` / `.cpp` (`SHAPE_COMPOUND`) | `src/shape_collisions.rs` | Minimal port | `OwnedShape` enum storage, `AddShape`/`Shapes`/`Size`/`BBox`/`Move` + the compound branches of `collideShapes`. `Distance(SEG)`, `Format`, subshape indexing omitted. |
| `src/geometry/convex_hull.cpp` (`BuildConvexHull`) | `src/convex_hull.rs` | Ported | Andrew's monotone chain, all three overloads (point list, polyset, polyset+position/rotation). |
| `geometry/shape_arc.h` `NearestPoints(...)` family | `src/shape_arc.rs` (additions) | Ported | `nearest_points_circle/seg/arc` ported exactly (incl. width adjustment and the colocated-centres epsilon); the `SHAPE_RECT` variant is inlined in `collide_arc_rect` (the C++ goes through `SHAPE::NearestPoints` over the 4 outline segments). |
| `geometry/polygon_triangulation.h` | — (uses `i_triangle`) | Replaced | KiCad's ear-clipper is replaced by `i_triangle` (monotone triangulation, NonZero fill, holes handled natively — no Fracture needed first). Output contract preserved: triangles exactly cover each polygon (verified with the same area-coverage check the C++ applies, and by property tests). Triangle decomposition differs from the C++. |
| `geometry/shape_utils.cpp` (`KIGEOM` helpers) | — | Deliberately omitted | Small decomposition/`RectifyPolygon` helpers used by board code, not by the kimath geometry tests in scope. |

## C++ tests ported (shapes layer)

| C++ test file | Rust test file | Notes |
|---|---|---|
| `geometry/test_shape_line_chain.cpp` | `tests/test_shape_line_chain.rs` | All cases: ClipperConstructorCase1 (z-value path reload), ArcToPolyline(+LargeCoords), SetClosedDuplicatePoint, ToggleClosed (all 11 fixtures), PointInPolygon, Simplify* (DuplicatePoint/KeepEndPoint/PNSChain/ComplexChain/WithToleranceIssue22597 with the full 164-point data/WithArcs all 10 contexts), RemoveShape + RemoveShapeAfterSimplify (all 57 table rows), ShapeCount, NextShape, AppendArc (6 cases), ArcWrappingToStartSharedPoints, Split (5 cases), Slice (10 cases), NearestPointPt, ReplaceChain (8949 crash data), CompareGeometry(+Reversed), all 12 SelfIntersecting cases. |
| `geometry/test_shape_line_chain_collision.cpp` | `tests/test_shape_collisions.rs` | All 5 cases (line-line, line-arc, arc-arc, with/without clearance) through the `collide_shapes` dispatch. |
| `geometry/test_shape_arc.cpp` deferred cases + `test_shape_rect_corner.cpp` | `tests/test_shape_collisions.rs` | `CollideArc` (all 15 data rows x 4 collision routes), `CollideCircle` (issue 20336), `CollideArcToShapeLineChain`. Still not ported: `CollideArcToPolygonApproximation` and `Transform*ArcToPolygon` (need `TransformArcToPolygon` from `common/convert_basic_shapes_to_polygon.cpp`, outside kimath). |
| `geometry/test_shape_poly_set.cpp` | `tests/test_shape_poly_set.rs` | RemoveNullSegments, GetNeighbourIndexes (+MultiOutline). |
| `geometry/test_shape_poly_set_iterator.cpp` | `tests/test_shape_poly_set.rs` | VertexIterator, SegmentIterator, EmptyPolygon, UniqueVertex, TotalVertices, RemoveNullSegments — exact fixture data. |
| `geometry/test_shape_poly_set_collision.cpp` | `tests/test_shape_poly_set_collision.rs` | HasHoles, PointOnEdge, pointInPolygonSet, Collide, CollideVertex(+WithClearance), CollideSegments — exact fixture data and expected locations. |
| `geometry/test_shape_poly_set_distance.cpp` | `tests/test_shape_poly_set_collision.rs` | All 7 SegDistance cases with the `KI_TEST` polyset construction helpers ported. |
| `geometry/test_shape_poly_set_arcs.cpp` | `tests/test_shape_poly_set_booleans.rs` | TestSimplify (arc survival + exact area through Simplify, incl. the issue-9670 wraparound polygon), TestIntersectUnion (0.01% area identity), TestClearArcs. Multi-polygon cases disabled in the C++ remain disabled. |
| `geometry/test_shape_poly_set_split_outlines.cpp` | `tests/test_shape_poly_set_booleans.rs` | Both cases with the exact expected point counts (10 and 7). |
| `qa/.../fixtures_geometry.h`, `geom_test_utils.h` (`IsOutlineValid`/`IsPolySetValid`) | `tests/geom_fixtures/mod.rs` | Full `CommonTestData` (holey/solid/unique/empty + all curved polysets) and the outline-validity checker. |

## New property tests (`tests/proptests_shapes.rs`)

On random rectilinear polygon sets (unions of 1-3 random rectangles):
- `area(A∪B) + area(A∩B) == area(A) + area(B)` exactly;
- `area(A−B) + area(A∩B) == area(A)` exactly;
- `area(A xor B) == area(A∪B) − area(A∩B)` exactly;
- Fracture → Unfracture preserves area exactly and removes/restores holes;
- Inflate(+d) is area-monotonic for miter and round joins; Deflate shrinks;
- triangulation area coverage == polygon area;
- convex hull contains all input points.

`tests/test_boolean_semantics.rs` pins the backend conventions (outline CCW /
hole CW orientation, island-in-hole nesting, inflate grows outlines and
shrinks holes, deflate width arithmetic, fracture round-trip, triangulation
coverage) and `tests/test_shape_poly_set_booleans.rs` contains 5 differential
spot-checks with hand-computed exact vertex lists (union/intersection/xor/
subtract-notch/subtract-split).

## Semantic deviations (shapes layer) — potential DRC risks

1. **Boolean-op backend is `i_overlay`, not Clipper2.** Fill rule (NonZero),
   hole nesting and outline orientation match, and
   `IntOverlayOptions::keep_all_points()` mirrors Clipper2's default
   `PreserveCollinear=true` (verified by the split-outlines tests expecting
   the Clipper2 point counts).  However, vertex placement at intersection
   points is each library's own rounding; degenerate inputs
   (self-touching/zero-area slivers) may resolve to slightly different
   polygon decompositions than Clipper2.  **Track as DRC risk**: any
   downstream test that encodes exact Clipper2 output vertices may differ.
2. **Arc metadata through boolean ops** is emulated with a
   coordinate-keyed map instead of Clipper2's per-vertex Z values: vertices
   that survive the op untouched keep their arc indices; *new intersection
   vertices lose arc association* (KiCad gives them a Z value via its
   ZCallback, but never amends the arc geometry either - see the `@todo` in
   `booleanOp`).  Two distinct input vertices with identical coordinates but
   different arc pairs collapse to one map entry (last-writer-wins).  The
   `test_shape_poly_set_arcs` cases (arc survival through `Simplify`) pass.
3. **Inflate corner strategies** map to `i_overlay` joins:
   ALLOW_ACUTE -> Miter(2·asin(1/10)) (Clipper miterLimit 10),
   CHAMFER_ACUTE and ROUND_ACUTE -> Miter(60°) (Clipper miterLimit 2; the C++
   maps ROUND_ACUTE identically to CHAMFER_ACUTE, bug-for-bug),
   CHAMFER_ALL -> Bevel, ROUND_ALL -> Round(2·sin(pi/n)) with `n` from
   `GetArcToSegmentCount`.  Offsetting runs through `i_overlay`'s float
   pipeline (f64 exactly represents all i32 coords; results are KiROUNDed
   back), so offset vertex positions are close to but not bit-identical with
   Clipper2's integer offsetter.  **Track as DRC risk** for exact-clearance
   corner cases.  Beyond the miter limit i_overlay bevels the corner where
   Clipper2 "squares" it (slightly different chamfer geometry).
4. **Triangulation** uses `i_triangle` instead of KiCad's ear-clipper: same
   coverage contract, different triangle decomposition, and holes are handled
   natively (no internal Fracture).  Only collision queries consume the
   triangulation, so results are equivalent.
5. `CacheTriangulation` is `&mut self` (the C++ const_casts under a mutex);
   `SHAPE_POLY_SET::Collide(SHAPE*)` computes a temporary triangulation when
   the cache is stale instead of caching it (performance-only difference).
6. `GetHash`/`checksum` uses the std hasher, not MMH3 — not comparable with
   C++ hash values.
7. `splitCollinearOutlines` replaces the R-tree candidate query with an
   O(n²) scan + the same bbox-intersection filter (results identical, slower).
8. `SquaredDistanceToPolygon(point)` always reports the nearest point of the
   best segment; the C++ leaves `aNearest` unwritten when the *first* segment
   is already the closest (uninitialized-read bug in the C++; our behaviour
   is a superset, only affects the optional out-param).
9. `RebuildHolesFromContours` is iterative instead of recursive; sibling
   processing order may differ (outline indices may be permuted; parent/hole
   relationships identical). The C++ asserts on inconsistent containment
   (`wxASSERT( relParents.size() == 0 )`); we proceed silently.
10. No `wxASSERT`/`wxCHECK` logging anywhere; release-mode fallback behaviour
    is kept (e.g. boolean ops on multi-outline curved polysets proceed
    without the debug assert).
