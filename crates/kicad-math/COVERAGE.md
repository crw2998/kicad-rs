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
| `geometry/shape_collisions.cpp` | `src/shape_collisions.rs` | Ported | The full pairwise `Collide` matrix between circle/rect/segment/arc/line-chain/simple/poly-set/triangle with clearance, actual-distance, location and MTV semantics (`pushoutForce`, `CollCaseReversed` MTV negation, compound largest-MTV merge). Dispatch is the `ShapeRef` enum + `collide_shapes` (replaces `SHAPE::Collide(SHAPE*)`). `SHAPE_ELLIPSE` collisions are not ported (ellipse shape out of scope). Two exact, perf-only pre-filters not in the C++ (2026-10-19, results identical on the power-board DRC): `collide_chain_base_chain_base` returns `false` when the two chains' vertex bboxes are ≥ `clearance` apart, and the poly-set triangle fallback skips triangles whose bbox is out of reach of a polygonal shape (KiCad's DRC gets the same effect from its zone R-tree). |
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
7. `splitCollinearOutlines` visits candidate segment pairs (bboxes touching)
   in ascending `(i, j)` index order rather than in the C++ R-tree's hit
   order. Outlines with more than 32 points enumerate the candidates through
   an `rstar` R-tree whose hits are sorted back into index order; smaller ones
   use the all-pairs scan. Both modes return the same first pair
   (`find_collinear_waist`; proptest `collinear_waist_tests`), so this is a
   pure speed-up (2026-10-23: the O(n²) scan was ~25 % of a full DRC of the
   power board, via the sliver checker's per-layer `Simplify()`).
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

## Vendored i_overlay 7.0.0 (`third_party/i_overlay`) — issue7325 robustness fix

`ShapePolySet` boolean ops are backed by i_overlay 7.0.0. The corpus
zone-fill keystone found one NO-GO-grade defect: refilling
`qa/data/pcbnew/issue7325.kicad_pcb` zone 3 on B.Cu (the fill minus its
clearance knockouts, 347 contours / ~18.5k vertices) hung inside
`OverlayGraph::extract::find_contour`, growing a contour `Vec` without
bound (~2 GB single allocation before abort). 1 of ~750 corpus zone-layer
fills. The workspace now builds against a vendored copy of the crate
(`[patch.crates-io]` in the root `Cargo.toml`; upstream license
MIT OR Apache-2.0, license texts preserved in `third_party/i_overlay/`).

### Root cause (three layers)

1. **Fragmentation split solver drops collinear-overlap split points**
   (`src/split/solver_fragment.rs`, `cross_fragments`, `CrossType::Overlay`
   branch). For inputs above 16,000 segments (or explicit `Solver::FRAG`)
   i_overlay splits segments into grid-column *fragments* and only tests
   fragment pairs per column. For a **partial collinear overlap** the code
   gated *all four* candidate split marks on a single containment test of
   `fi.x_segment.a` (an endpoint of the *full* segment) against the current
   *column windows*. When the overlap's endpoints fall in different grid
   columns that gate is false in every column — in `fi.a`'s own column the
   other segment has no fragment at all, so the pair is never tested there —
   and the overlap split marks are silently lost. The two exactly-coincident
   sub-segments are then never split.
   The list and tree split strategies do not window the segments and are
   unaffected, which is why only large operands (>16k segments) failed.
2. **Unsplit coincident segments corrupt the winding counts** computed by the
   sweep, so the boolean-rule link filter selects *open* "whisker" chains —
   links whose far endpoint is a degree-1 node — that can never close a
   contour.
3. **The contour walk does not handle dead ends**
   (`src/core/extract.rs`). A walk entering a whisker gets stranded at a node
   where every link is already visited; `GraphUtil::find_nearest_link_to`
   then fell through and returned `first_index = 0` — an arbitrary, unrelated
   link — making the walk teleport and bounce between two nodes forever while
   pushing points (the unbounded allocation).

Validation against ground truth: KiCad 9.0.2's Clipper2 (pcbnew python
bindings) on the captured fatal operands returns net area 6.195451e15 nm² /
113 contours; stock i_overlay's `LIST` and `TREE` strategies return exactly
the same; stock `FRAG`/`AUTO` hung (or with only the termination guards
applied, returned 6.941325e15 nm² over 1307 shattered contours — i.e. missing
clearance knockouts worth ~0.75 mm² and 217 DRC clearance violations). All
655 boolean ops of the zone-3-B.Cu fill match Clipper2 areas after the fix
(two residual sub-ppm deltas, rel ≤ 2.7e-7, are the documented cross-engine
vertex-rounding class; all i_overlay strategies agree with each other there).

### Fix (in the vendored copy)

* **`split/solver_fragment.rs`** — the real fix: gate each collinear-overlap
  mark point *individually* on the column windows of both fragments (the
  same rule the point-cross paths already use), so every mark is emitted by
  exactly the column(s) containing it.
* **`core/extract.rs`** (defence in depth, keeps extraction total even on
  inputs with inconsistent winding):
  - `prune_dead_end_links`: after the overlay-rule filter, iteratively drop
    links incident to filtered-degree-1 nodes (they can never belong to a
    closed contour, so this is loss-free);
  - `GraphUtil::next_link` returns a `DEAD_END` sentinel instead of garbage
    when a walk is stranded (also covers degenerate `Bridge([i, i])`
    self-loops); `find_contour` (and the OGC/vector walkers in
    `core/extract_ogc.rs`, `vector/extract.rs`) abort the degenerate contour
    instead of looping forever.
* **`tests/fragment_tests.rs`** — 16-point regression test
  (`test_frag_partial_collinear_overlap`, delta-debug reduced from the
  issue7325 operands): on stock 7.0.0 it hangs/OOMs with `Solver::FRAG`.

Not touched: `string/extract.rs` has a separate walker with its own fill
bookkeeping (not reachable from kicad-math's boolean/offset usage).

### Verification

* Vendored crate's own suite: 347 unit + 313 integration + 18 doc tests pass.
* `kicad-math` regression test
  `tests/test_boolean_issue7325_regression.rs` runs the exact fatal operand
  pair (fixture `tests/geom_fixtures/issue7325_zone3_bcu_subtract.txt`)
  through `ShapePolySet::boolean_subtract_of` and asserts the Clipper2
  reference area/contour count and determinism. The operands are kept
  full-size on purpose — the buggy code path needs >16k segments. Runtime
  ~0.05 s, peak memory well inside the CI container.
* Zone-filler: `qa/data/pcbnew/issue7325` re-enabled in the stored-fill
  differential (zone 3 B.Cu went from hang/OOM to rel-area-delta 3.6e-5 vs
  the stored fill; clearance DRC on our refill: 0 violations, same as the
  stored fills). See `crates/kicad-zone-filler/COVERAGE.md`.

### Upstreamable patch (vendored copy vs crates.io 7.0.0)

```diff
diff -ur '--exclude=LICENSE-MIT' '--exclude=LICENSE-APACHE' '--exclude=Cargo.toml.orig' '--exclude=.cargo-ok' '--exclude=Cargo.lock' '--exclude=target' a/src/core/extract.rs b/src/core/extract.rs
--- a/src/core/extract.rs	2006-07-24 01:21:28.000000000 +0000
+++ b/src/core/extract.rs	2026-06-11 12:41:44.685689305 +0000
@@ -71,6 +71,7 @@
     ) -> IntShapes<I> {
         self.links
             .filter_by_overlay_into(overlay_rule, &mut buffer.visited);
+        self.prune_dead_end_links(&mut buffer.visited);
         if self.options.ogc {
             self.extract_ogc(overlay_rule, buffer)
         } else {
@@ -98,9 +99,63 @@
     ) {
         self.links
             .filter_by_overlay_into(overlay_rule, &mut buffer.visited);
+        self.prune_dead_end_links(&mut buffer.visited);
         self.extract_contours(overlay_rule, buffer, output);
     }
 
+    /// KICAD-RS PATCH(dead-end): iteratively remove links that cannot belong to any
+    /// closed contour from the filtered link set.
+    ///
+    /// On degenerate fill topologies (e.g. an almost-zero-width "whisker" of a polygon
+    /// that collapses to a single dangling segment after intersection splitting and
+    /// rounding) the overlay-rule filter can select a link whose endpoint is a degree-1
+    /// node. A contour walk that enters such a link gets stranded at its far end and —
+    /// before this patch set — looped forever (see `DEAD_END`). Any link incident to a
+    /// node with filtered degree 1 can never be part of a closed tour, so dropping it
+    /// (and propagating: its removal may expose the next dangling link of a whisker
+    /// chain) is loss-free for the extracted shapes.
+    fn prune_dead_end_links(&self, visited: &mut [VisitState]) {
+        // Filtered degree (number of unvisited links) per node.
+        let mut degree = vec![0u32; self.nodes.len()];
+        for (link, state) in self.links.iter().zip(visited.iter()) {
+            if *state == VisitState::Unvisited {
+                degree[link.a.id] += 1;
+                degree[link.b.id] += 1;
+            }
+        }
+
+        let mut stack: Vec<usize> = (0..self.nodes.len())
+            .filter(|&node_id| degree[node_id] == 1)
+            .collect();
+
+        while let Some(node_id) = stack.pop() {
+            if degree[node_id] != 1 {
+                continue;
+            }
+            let link_index = match &self.nodes[node_id] {
+                OverlayNode::Bridge(bridge) => {
+                    bridge.iter().copied().find(|&i| visited.is_not_visited(i))
+                }
+                OverlayNode::Cross(indices) => {
+                    indices.iter().copied().find(|&i| visited.is_not_visited(i))
+                }
+            };
+            let Some(link_index) = link_index else {
+                continue;
+            };
+
+            visited.visit_edge(link_index, VisitState::Skipped);
+            degree[node_id] = 0;
+
+            let link = &self.links[link_index];
+            let other = if link.a.id == node_id { link.b.id } else { link.a.id };
+            degree[other] = degree[other].saturating_sub(1);
+            if degree[other] == 1 {
+                stack.push(other);
+            }
+        }
+    }
+
     pub(crate) fn extract(
         &self,
         overlay_rule: OverlayRule,
@@ -215,6 +270,14 @@
         while node_id != last_node_id {
             link_id = GraphUtil::next_link(self.links, self.nodes, link_id, node_id, clockwise, visited);
 
+            // KICAD-RS PATCH(dead-end): the walk got stranded (no unvisited link at this
+            // node); the tour cannot be closed. Drop the degenerate contour — an empty
+            // point list fails `validate()` and is skipped by every caller.
+            if link_id == DEAD_END {
+                points.clear();
+                return;
+            }
+
             let link = unsafe {
                 // Safety: `link_id` is always derived from a previous in-bounds index or
                 // from `find_left_top_link`, so it remains in `0..self.links.len()`.
@@ -394,6 +457,13 @@
     }
 }
 
+/// KICAD-RS PATCH(dead-end): sentinel returned by [`GraphUtil::next_link`] when the
+/// contour walk reaches a node with no usable (unvisited) link. This happens on
+/// degenerate fill topologies — e.g. a dangling "whisker" segment whose far endpoint
+/// is a degree-1 node — where the walk can enter a node it can never leave.
+/// Callers must abort the current contour when they see this value.
+pub(crate) const DEAD_END: usize = usize::MAX;
+
 pub(crate) struct GraphUtil;
 
 impl GraphUtil {
@@ -497,10 +567,16 @@
         };
         match node {
             OverlayNode::Bridge(bridge) => {
-                if bridge[0] == link_id {
-                    bridge[1]
+                let other = if bridge[0] == link_id { bridge[1] } else { bridge[0] };
+                // KICAD-RS PATCH(dead-end): a well-formed walk only arrives at a bridge
+                // node when its second link is still unvisited; on degenerate topology
+                // (e.g. a zero-length self-loop link, `bridge == [i, i]`) the "other"
+                // link can already be consumed and the walk would re-traverse links
+                // forever. Report the dead end instead.
+                if visited.is_not_visited(other) {
+                    other
                 } else {
-                    bridge[0]
+                    DEAD_END
                 }
             }
             OverlayNode::Cross(indices) => {
@@ -538,6 +614,14 @@
             }
         }
 
+        if is_first {
+            // KICAD-RS PATCH(dead-end): no unvisited link is left at this node, so the
+            // contour walk cannot continue. The previous code fell through and returned
+            // `first_index == 0` (an arbitrary, unrelated link), which made the walk
+            // teleport across the graph and bounce between two nodes forever, growing
+            // the contour Vec without bound (OOM). Signal the dead end instead.
+            return DEAD_END;
+        }
         if second_index == usize::MAX {
             return first_index;
         }
diff -ur '--exclude=LICENSE-MIT' '--exclude=LICENSE-APACHE' '--exclude=Cargo.toml.orig' '--exclude=.cargo-ok' '--exclude=Cargo.lock' '--exclude=target' a/src/core/extract_ogc.rs b/src/core/extract_ogc.rs
--- a/src/core/extract_ogc.rs	2006-07-24 01:21:28.000000000 +0000
+++ b/src/core/extract_ogc.rs	2026-06-11 11:58:29.965349339 +0000
@@ -1,7 +1,7 @@
 use crate::bind::segment::{ContourIndex, IdSegment};
 use crate::bind::solver::{JoinHoles, LeftBottomSegment};
 use crate::core::extract::{
-    BooleanExtractionBuffer, GraphContour, GraphUtil, StartPathData, Visit, VisitState,
+    BooleanExtractionBuffer, GraphContour, GraphUtil, StartPathData, Visit, VisitState, DEAD_END,
 };
 use crate::core::graph::OverlayGraph;
 use crate::core::overlay::ContourDirection;
@@ -202,6 +202,12 @@
         while node_id != last_node_id {
             link_id = GraphUtil::next_link(self.links, self.nodes, link_id, node_id, clockwise, visited);
 
+            // KICAD-RS PATCH(dead-end): stranded walk; the links marked so far stay
+            // consumed, the (degenerate) contour is simply not closed.
+            if link_id == DEAD_END {
+                return;
+            }
+
             let link = unsafe {
                 // Safety: `link_id` is always derived from a previous in-bounds index or
                 // from `find_left_top_link`, so it remains in `0..self.links.len()`.
@@ -250,6 +256,19 @@
                 global_visited,
             );
 
+            // KICAD-RS PATCH(dead-end): stranded walk — this shape cannot be closed.
+            // Re-skip the contour edges recorded so far in `contour_visited` (they were
+            // marked `Unvisited` as "belongs to this contour") so the leftover marks
+            // cannot leak into a later shape's self-touch hole pass.
+            if link_id == DEAD_END {
+                for state in contour_visited.iter_mut() {
+                    if *state == VisitState::Unvisited {
+                        *state = VisitState::Skipped;
+                    }
+                }
+                return None;
+            }
+
             let link = unsafe {
                 // Safety: `link_id` is always derived from a previous in-bounds index or
                 // from `find_left_top_link`, so it remains in `0..self.links.len()`.
diff -ur '--exclude=LICENSE-MIT' '--exclude=LICENSE-APACHE' '--exclude=Cargo.toml.orig' '--exclude=.cargo-ok' '--exclude=Cargo.lock' '--exclude=target' a/src/split/solver_fragment.rs b/src/split/solver_fragment.rs
--- a/src/split/solver_fragment.rs	2006-07-24 01:21:28.000000000 +0000
+++ b/src/split/solver_fragment.rs	2026-06-11 12:39:40.374635248 +0000
@@ -242,34 +242,46 @@
                     return false;
                 }
 
-                if !(fi.rect.contains_with_radius(fi.x_segment.a, r)
-                    || fj.rect.contains_with_radius(fi.x_segment.a, r))
-                {
-                    return false;
-                }
+                // KICAD-RS PATCH(frag-overlay): `fi.rect`/`fj.rect` are the *grid-column
+                // windows* of the two segments, while the mask points are endpoints of the
+                // *full* segments. The previous code pushed either all four candidate marks
+                // or none, gated on a single test of `fi.x_segment.a` against this column's
+                // rects. For a partial collinear overlap whose endpoints fall in different
+                // grid columns that gate is false in every column (in `fi.x_segment.a`'s own
+                // column the other segment has no fragment, so the pair is never even
+                // tested), and the overlap split points are silently lost. The resulting
+                // unsplit coincident segments corrupt the winding counts downstream
+                // (dangling "whisker" links, missing knockout holes).
+                //
+                // Gate each mark point individually on the column windows of both
+                // fragments — the same rule the point-cross paths below use — so every
+                // mark is emitted exactly by the column(s) that contain it.
+                let in_window = |p| {
+                    fi.rect.contains_with_radius(p, r) && fj.rect.contains_with_radius(p, r)
+                };
 
-                if mask.is_target_a() {
+                if mask.is_target_a() && in_window(fi.x_segment.a) {
                     marks.push(LineMark {
                         index: fj.index,
                         point: fi.x_segment.a,
                     });
                 }
 
-                if mask.is_target_b() {
+                if mask.is_target_b() && in_window(fi.x_segment.b) {
                     marks.push(LineMark {
                         index: fj.index,
                         point: fi.x_segment.b,
                     });
                 }
 
-                if mask.is_other_a() {
+                if mask.is_other_a() && in_window(fj.x_segment.a) {
                     marks.push(LineMark {
                         index: fi.index,
                         point: fj.x_segment.a,
                     });
                 }
 
-                if mask.is_other_b() {
+                if mask.is_other_b() && in_window(fj.x_segment.b) {
                     marks.push(LineMark {
                         index: fi.index,
                         point: fj.x_segment.b,
diff -ur '--exclude=LICENSE-MIT' '--exclude=LICENSE-APACHE' '--exclude=Cargo.toml.orig' '--exclude=.cargo-ok' '--exclude=Cargo.lock' '--exclude=target' a/src/vector/extract.rs b/src/vector/extract.rs
--- a/src/vector/extract.rs	2006-07-24 01:21:28.000000000 +0000
+++ b/src/vector/extract.rs	2026-06-11 11:59:04.286233767 +0000
@@ -1,7 +1,7 @@
 use crate::bind::segment::{ContourIndex, IdSegment, IdSegments};
 use crate::bind::solver::{ShapeBinder, SortByAngle};
 use crate::core::edge_data::OverlayEdgeData;
-use crate::core::extract::{BooleanExtractionBuffer, GraphUtil, Visit, VisitState};
+use crate::core::extract::{BooleanExtractionBuffer, GraphUtil, Visit, VisitState, DEAD_END};
 use crate::core::graph::OverlayGraph;
 use crate::core::link::{OverlayLink, OverlayLinkFilter};
 use crate::core::overlay::ContourDirection;
@@ -156,6 +156,13 @@
         while node_id != last_node_id {
             link_id = GraphUtil::next_link(self.links, self.nodes, link_id, node_id, clockwise, visited);
 
+            // KICAD-RS PATCH(dead-end): stranded walk; drop the degenerate contour
+            // (an empty path is rejected by the caller's validation).
+            if link_id == DEAD_END {
+                contour.clear();
+                return contour;
+            }
+
             let link = unsafe {
                 // SAFETY: `link_id` is always a valid link index obtained from the
                 // traversal helpers, so this stays in-bounds.
diff -ur '--exclude=LICENSE-MIT' '--exclude=LICENSE-APACHE' '--exclude=Cargo.toml.orig' '--exclude=.cargo-ok' '--exclude=Cargo.lock' '--exclude=target' a/tests/fragment_tests.rs b/tests/fragment_tests.rs
--- a/tests/fragment_tests.rs	2006-07-24 01:21:28.000000000 +0000
+++ b/tests/fragment_tests.rs	2026-06-11 12:43:40.376538870 +0000
@@ -118,6 +118,58 @@
         }
     }
 
+    // KICAD-RS PATCH(frag-overlay) regression: a partial collinear overlap whose
+    // endpoints fall in different grid columns. Before the fix the fragment
+    // solver dropped the overlap split marks (the gate tested only
+    // `fi.x_segment.a` against one column window), the coincident segments were
+    // never split, the winding counts became inconsistent, and the contour
+    // extraction looped forever growing an unbounded point Vec.
+    //
+    // Reduced (delta-debug) from refilling KiCad's qa/data/pcbnew/issue7325
+    // board, zone 3 on B.Cu (coordinates are i32 nanometres).
+    #[test]
+    fn test_frag_partial_collinear_overlap() {
+        let subj: Vec<IntContour<i32>> = vec![vec![
+            IntPoint::new(104753339, 61703419),
+            IntPoint::new(104762750, 61706274),
+            IntPoint::new(104900346, 61732660),
+            IntPoint::new(175134654, 61732660),
+        ]];
+        let clip: Vec<IntContour<i32>> = vec![vec![
+            IntPoint::new(175781200, 60950864),
+            IntPoint::new(175781200, 61091056),
+            IntPoint::new(175753850, 61228555),
+            IntPoint::new(175700201, 61358077),
+            IntPoint::new(175622314, 61474643),
+            IntPoint::new(175523183, 61573774),
+            IntPoint::new(175406617, 61651661),
+            IntPoint::new(175277095, 61705310),
+            IntPoint::new(175139596, 61732660),
+            IntPoint::new(161042596, 61732660),
+            IntPoint::new(160902404, 61732660),
+            IntPoint::new(147072596, 61732660),
+        ]];
+
+        let options = keep_all_points_options();
+
+        let list_result =
+            Overlay::with_contours_custom(&subj, &clip, options, Solver::LIST)
+                .overlay(OverlayRule::Difference, FillRule::NonZero);
+        let frag_result =
+            Overlay::with_contours_custom(&subj, &clip, options, Solver::FRAG)
+                .overlay(OverlayRule::Difference, FillRule::NonZero);
+        let tree_result =
+            Overlay::with_contours_custom(&subj, &clip, options, Solver::TREE)
+                .overlay(OverlayRule::Difference, FillRule::NonZero);
+
+        assert_eq!(list_result, frag_result);
+        assert_eq!(list_result, tree_result);
+    }
+
+    fn keep_all_points_options() -> i_overlay::core::overlay::IntOverlayOptions<u64> {
+        i_overlay::core::overlay::IntOverlayOptions::keep_all_points()
+    }
+
     #[test]
     fn test_crosses() {
         let n = 10;
```
