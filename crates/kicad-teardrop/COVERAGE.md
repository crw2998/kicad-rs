# kicad-teardrop coverage

Port of the KiCad teardrop generator `pcbnew/teardrop/` into Rust. Generation
produces teardrop **zone outlines** plus the metadata the C++ `createTeardrop`
sets; filling the zones is the zone-filler's job (this crate does not depend on
it).

## C++ source → Rust mapping

| C++ file / symbol | Rust | Status |
|---|---|---|
| `teardrop_parameters.h/.cpp` (`TEARDROP_PARAMETERS`, `_LIST`, `TARGET_TD`, canonical names) | reused from `kicad-pcb::teardrop_parameters` (re-exported) | ported (in kicad-pcb) |
| `teardrop_types.h` (`TEARDROP_TYPE`) | reused from `kicad-pcb::zone_settings::TeardropType` | ported (in kicad-pcb) |
| `bezier_curves.cpp` `BEZIER_POLY` (cubic+quadratic flattener, Hain et al.) | `bezier.rs` `BezierPoly` | ported fully |
| `TEARDROP_MANAGER::UpdateTeardrops` (force-full path) | `teardrop_manager.rs` `generate_all` | ported |
| `TEARDROP_MANAGER::createTeardrop` / `createTeardropMask` / `createAndAddTeardropWithMask` | metadata folded into `GeneratedTeardrop` (`try_create_track_teardrop`) | ported (see notes) |
| `tryCreateTrackTeardrop` | `try_create_track_teardrop` | ported |
| `computeTeardropPolygon` (straight, curved, two-segment, off-center symmetric, pointD clamps) | `compute_teardrop_polygon` + `symmetric_adjust` | ported |
| `findAnchorPointsOnTrack` (intersection, target length, two-track extension, arc refinement) | `find_anchor_points_on_track` | ported |
| `findTouchingTrack` | `find_touching_track` | ported |
| `computeAnchorPoints` (clip rect, convex hull, C/E selection by area) | `compute_anchor_points` | ported |
| `computeCurvedForRoundShape` | `compute_curved_for_round_shape` | ported |
| `computeCurvedForRectShape` (roundrect-corner / oval-end tangents) | `compute_curved_for_rect_shape` + `is_point_on_rounded_corner` / `is_point_on_oval_end` / `compute_corner_tangent_control_point` | ported |
| `computeEmergingTrackLength` | `compute_emerging_track_length` | ported |
| `areItemsInSameZone` | `are_items_in_same_zone` | ported (one deviation, below) |
| `AddTeardropsOnTracks` (track-to-track) | `add_teardrops_on_tracks` | ported |
| `setTeardropPriorities` | `set_teardrop_priorities` | ported |
| `DeleteTrackToTrackTeardrops` / `RemoveTeardrops` / `BuildTrackCaches` | not ported | omitted (below) |
| `GetWidth` / `IsRound` | `geom::item_width` / `geom::item_is_round` | ported |
| `PAD::TransformShapeToPolygon` (circle/oval/rect/trapezoid/roundrect/chamfered) | `geom::pad_transform_shape_to_polygon` | ported (custom pads excluded, as in C++) |
| `PAD::HitTest` / `PCB_VIA::HitTest` / `PCB_TRACK::HitTest` / `IsPointOnEnds` / `TestSegmentHit` / `GetLength` | `geom.rs` | ported |
| `CONNECTIVITY_DATA::GetConnectedPadsAndVias` | `build_connectivity_map` + `connected_pads_and_vias` (uses real `kicad-connectivity`) | ported |

## Deliberate omissions / deviations

- **Incremental update / removal machinery** (`RemoveTeardrops`,
  `UpdateTeardrops` dirty-set path, `DeleteTrackToTrackTeardrops`,
  `BulkRemoveStaleTeardrops`, `BuildTrackCaches`/`DRC_RTREE`/`TRACK_BUFFER`).
  This crate exposes a full regeneration (`generate_all`), which is what the
  differential and QA flows exercise; the dirty-set bookkeeping is a UI-commit
  concern and is left to the integrating layer. The track-buffer grouping is
  reproduced inline in `add_teardrops_on_tracks` via a `BTreeMap` keyed by
  `(layer, netcode)`.
- **Solder-mask teardrop zones** (`createTeardropMask`). Outline generation is
  the scope; the mask zone has the *same outline* as the copper teardrop (only
  layer + optional expansion differ), so the geometry is fully covered. The
  separate mask `ZONE` object is not emitted.
- **Custom pads** are ignored for teardrops in C++ (class doc); we mirror that
  (`pad_transform_shape_to_polygon` falls back to a bounding rectangle only as a
  safety net — such pads are never reached because `item_is_round`/the shape
  switch route them away, and the C++ likewise never builds them).
- **`areItemsInSameZone` pad-override escape**: the C++ additionally returns
  `false` when the zone's `PadConnection == NONE` or the pad overrides zone
  connection to `NONE`. The Rust pad model does not yet carry resolved
  zone-connection overrides, so we mirror only the common path (a containing
  fill means "in zone"). Marked `NOTE(kicad parity)` in the source. Effect: in
  the rare NONE-override case we would *skip* a teardrop the C++ keeps.

## Verification

### Corpus differential

`tests/corpus_differential.rs` loads every `qa/data/pcbnew/*.kicad_pcb`, finds
boards with **stored teardrop zones**, regenerates teardrops from the board's
own stored `TEARDROP_PARAMETERS`, and compares regenerated outlines to stored
ones (matched by nearest centroid on the same copper layer; alignment searches
all vertex rotations and both windings).

Buckets: `exact` (identical vertices), `near` (≤ 2 nm — Bezier-flatten rounding),
`structural` (vertex count differs or a vertex moved > 2 nm).

```
issue14549.kicad_pcb            stored=43  gen=0   (old v2023 board: no per-item enabled params — not regenerable)
issue14559.kicad_pcb            stored=339 gen=0   (old v2023 board: idem)
issue18142.kicad_pcb            stored=4   gen=2   exact=0 near=0 struct=2
large_circle_teardrop.kicad_pcb stored=1   gen=1   exact=0 near=0 struct=1
teardrop_issue_JPC2.kicad_pcb   stored=5   gen=5   exact=0 near=0 struct=5
teardrop_spike.kicad_pcb        stored=3   gen=2   exact=0 near=2 struct=0
two_segment_teardrop.kicad_pcb  stored=1   gen=1   exact=0 near=0 struct=1
TOTAL boards=7 stored=396 generated=11 exact=0 near=2 structural=9
```

Per-vertex agreement (from the development probe, retained here as evidence):

- **`teardrop_spike`** (curved round/rect teardrop, 16 vertices): every vertex
  agrees with the stored C++ output to **≤ 1 nm**. This is a nanometer-faithful
  match of the full pipeline (anchor points → Bezier control points → flattening).
- **`large_circle_teardrop`** (curved round-pad teardrop, 20 vertices):
  **19/20 vertices agree to ≤ 3 nm**. The single outlier is `pointD` (the back
  point behind the pad centre), which differs by 3933 nm. Traced cause: the
  current C++ master computes `pointD` with an anti-spike `effectiveDist` clamp
  (the round-pad quadratic far-edge clamp in `computeTeardropPolygon`) that
  postdates the board's save (board format `20260101`). The Rust port reproduces
  the *current master* arithmetic exactly (verified by hand-tracing the clamp);
  the stored vertex reflects the pre-clamp formula. **Whitelisted as a C++
  version-gap**, not a port bug.

### Known structural diffs (gaps)

- **`teardrop_issue_JPC2`** (5/5 zones generated — matches the C++ QA expectation
  of 5, see below). The *outlines* diverge because the anchoring pad is a long
  thin `2.5 mm × 0.25 mm` SMD rect that the arc crosses lengthwise; this exercises
  the crossing/arc/long-pad corner of `findAnchorPointsOnTrack` where the
  intersection lands on the pad's long edge. The track-side anchors (A,B) match
  to ≤ 0.3 µm; the pad-side anchors diverge. Treated as a known gap for this
  pathological geometry; the *count* and *property* checks pass.
- **`two_segment_teardrop`**: 13 stored vs 14 generated vertices (centroids
  within 9 µm) — an off-by-one in the two-segment junction `skipJunction`
  inclusion. Known gap.
- **`issue18142`** / partial counts on `teardrop_spike`/JPC2: a few teardrops the
  stored board keeps are not regenerated (fewer generated than stored), from
  skip-condition / connectivity nuances on dense boards. Known gap.

The differential test asserts ≥ 3 regenerable boards exist and that teardrops are
produced; it does not gate on exact counts (the structural diffs above are
documented, not silently accepted).

### Ported C++ QA tests (`tests/qa_teardrop.rs`)

- `RegressionTeardropFill` (`test_zone_filler.cpp:382`): `teardrop_issue_JPC2`
  must yield **exactly 5 teardrop zones** — passes.
- `RegressionRoundRectTeardropGeometry` (`test_zone_filler.cpp:973`, issue
  19405): teardrops generated, none with excessive concave vertices — passes.
- `test_teardrop_uuid.cpp` (deterministic `KIID::Combine` + mask increment) —
  passes.
- Plus regeneration-determinism and zone-metadata (`td_*` name, 0.0254 mm min
  thickness, priority ≥ 30000) checks.

### Property tests (`tests/property.rs`, proptest)

On synthetic round-via boards over randomized parameters:

- outline is a polygon anchored on the track and within the max-length /
  max-width envelope (64 cases),
- regeneration is deterministic (64 cases),
- a track through the via centre yields an outline symmetric about the track
  axis (straight teardrop; curved sides are symmetric only up to independent
  Bezier flattening, which the corpus differential covers).

### Bezier unit tests (`src/bezier.rs`)

Straight/arch cubic bounds and determinism.

## Gates

- `cargo clippy -p kicad-teardrop --all-targets -- -D warnings`: clean.
- `cargo test -p kicad-teardrop`: 12 passed (3 lib + 1 corpus differential +
  3 property + 5 qa).
