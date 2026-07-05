# kicad-connectivity — coverage

Port of the KiCad board connectivity + ratsnest engine
(`pcbnew/connectivity/`, `pcbnew/ratsnest/ratsnest_data.cpp`) into Rust.

## Architecture / deviations from C++

- **Index-based arenas instead of pointers.** The C++ uses raw
  `BOARD_CONNECTED_ITEM*` / `shared_ptr<CN_ANCHOR>` pointer identity. Here every
  connectable item is assigned a stable `usize` and addressed via
  [`BoardItemRef`]; CN_ITEMs/anchors live in `CnList` vectors. Semantics are
  preserved (binary-search dedup of connections, etc.).
- **Immutable board.** `CONNECTIVITY_DATA::PropagateNets` mutates
  `BOARD_CONNECTED_ITEM::SetNetCode` on the board. Since `kicad-pcb` boards are
  loaded read-only here, propagation writes resolved nets into
  `CnList::net_of` instead. `ConnectivityData::resolved_net()` exposes them.
  Verified bug-for-bug against the file nets on the corpus (0 mismatches).
- **Single-threaded.** The C++ thread-pool zone-RTree build and the parallel
  `searchConnections` / `updateRatsnest` loops are written as sequential loops
  with `NOTE(rayon)` markers; the structure stays rayon-friendly for a later
  phase.
- **Spatial query.** The C++ `CN_RTREE` (a 3-D dynamic R-tree over
  layer+bbox) is replaced by a sequential bbox+layer-range scan with the same
  pruning semantics (`rstar`/a mirrored tree is a later optimization; the
  result is identical). Documented in `connectivity_algo::visit_item`.
- **Zone island containment.** The C++ `CN_ZONE_LAYER` caches a triangulated
  R-tree for `ContainsPoint`. Here the island is stored as a single-polygon
  `SHAPE_POLY_SET` (outline + holes) and `point_inside` is used — hole-respecting
  and semantically equivalent to the triangle search.
- **Effective shapes** (`effective_shape.rs`) are reconstructed locally because
  `kicad-pcb` is data-model-only (no `GetEffectiveShape`). See "partial" below.
- **Dirty-net marking on build.** `CN_CONNECTIVITY_ALGO::Add` calls
  `markItemNetAsDirty(aItem)` for **every** connected item it adds
  (`connectivity_algo.cpp:233`). The Rust `new_item` now mirrors this (it
  previously marked only zone nets), so `m_dirtyNets` / `net_count()` cover all
  nets and the per-net ratsnest (`RN_NET`) is built for every net rather than
  only the lowest-numbered ones. This was the root cause of `UNCONNECTED_ITEMS`
  under-firing on higher-numbered nets. The change is confined to the
  ratsnest/dirty bookkeeping; `search_clusters`/`GetConnectedItems` (the
  router's cluster path) are unchanged.

## C++ source → Rust mapping

| C++ file / class | Rust | Status |
|---|---|---|
| `connectivity_items.h/.cpp` `CN_ANCHOR` | `connectivity_items::CnAnchor` | ported (pos, tag, no_line, cluster, Dist) |
| `CN_ITEM` | `connectivity_items::CnItem` | ported (anchors, layers w/ B_Cu→INT_MAX remap, bbox, connected, AnchorCount, Net) |
| `CN_ZONE_LAYER` | `connectivity_items::ZoneLayerData` + `CnItem.zone` | ported (outline cache, island poly, ContainsPoint, Collide, HasSingleConnection, AnchorCount) |
| `CN_LIST` | `connectivity_items::CnList` | ported (Add overloads → `add_*` in algo; dirty flags) |
| `CN_CLUSTER` | `cluster::CnCluster` | ported (Add net-rank resolution, OriginNet/Pad, conflicting, orphaned) |
| `connectivity_algo.h/.cpp` `CN_CONNECTIVITY_ALGO` | `connectivity_algo::ConnectivityAlgo` | ported: Build, Add(zone/track/arc/via/pad/shape), searchConnections, SearchClusters (3 modes, exclude-zones/single-net), PropagateNets, propagateConnections, FillIsolatedIslandsMap, MarkNetAsDirty, updateJumperPads |
| `CN_VISITOR::operator()` | `ConnectivityAlgo::visit_pair` | ported (validity/same-parent/fixed-net/reciprocal-dedup, zone-zone, zone-item, layer-common collide + flashing) |
| `CN_VISITOR::checkZoneItemConnection` | `check_zone_item` | ported (layer check, ZLO_FORCE_NO_ZONE_CONNECTION, anchor-first, effective-shape fallback, deferred via-net) |
| `CN_VISITOR::checkZoneZoneConnection` | `check_zone_zone` | ported |
| `connectivity_data.h/.cpp` `CONNECTIVITY_DATA` | `connectivity_data::ConnectivityData` | ported: Build, GetNetCount, GetRatsnestForNet, GetUnconnectedCount, GetNodeCount, GetConnectedItems (IGNORE_NETS/EXCLUDE_ZONES), IsConnectedOnLayer, net-name map, RecalculateRatsnest, FillIsolatedIslandsMap, resolved_net, **TestTrackEndpointDangling** |
| `CONNECTIVITY_DATA::TestTrackEndpointDangling` + `getMinDist` | `ConnectivityAlgo::test_track_endpoint_dangling` (+ `test_trace_dangling`/`test_via_dangling`/`get_min_dist`) | ported: trace/arc per-endpoint hit test (`accuracy = width/2`) against connected items' effective shapes, with the zone / both-ends-in-pad early-outs and `getMinDist` start/end attribution; via no-connection (net > 0) / single-layer-only branch |
| `from_to_cache.h/.cpp` `FROM_TO_CACHE` | `from_to_cache::FromToCache` | ported (Rebuild/buildEndpointList, cacheFromToPaths, uniquePathBetweenNodes BFS, IsOnFromToPath, QueryFromToPath, WildCompareString) |
| `ratsnest_data.h/.cpp` `RN_NET` | `ratsnest_data::RnNet` | ported (AddCluster, compute, TRIANGULATOR_STATE delaunay + collinear/coincident chains, kruskalMST, disjoint_set, UpdateNet, Clear) |
| `RN_NET::OptimizeRNEdges` / `NearestBicoloredPair` | — | omitted (UI/dynamic-ratsnest only; see below) |

## Effective shapes (`effective_shape.rs`) — partial

Faithful ports of the connectivity-relevant geometry:

- `PCB_TRACK` → `SHAPE_SEGMENT`; `PCB_ARC` → `SHAPE_ARC`; `PCB_VIA` → annular
  `SHAPE_CIRCLE` (per-layer width). **Complete.**
- `PCB_SHAPE` (copper) → segment / arc / circle / rect / poly. Bezier &
  ellipse approximated by their endpoints (connectivity copper shapes are
  overwhelmingly the former). **Mostly complete.**
  - `shape_connection_points` (the ratsnest anchors + the CN_ITEM coarse
    bbox in `add_shape`) is a faithful port of `PCB_SHAPE::GetConnectionPoints`
    (pcb_shape.cpp:273): solid-filled shapes anchor at the centroid, polys at
    every vertex, rectangles at the 4 corners, arcs at `[mid,start,end]`.
    (Previously only the open-shape `[start,end]` arm was ported, which emitted
    phantom `(0,0)` anchors for a **solid-filled copper polygon** — whose
    `m_start`/`m_end` are unset — creating spurious off-net clusters + airwires
    on RoyalBlue54L-NFC-Antenna. Oracle: kicad-cli DRC = 0 unconnected.)
- `PAD` → circle / oval (fat segment) / rect / trapezoid / round-rect /
  chamfered-rect (polygonised), plus custom-pad primitives; positioned at
  `ShapePos(layer)` and rotated by the padstack orientation. Round/chamfer
  corners are polygon approximations (64-gon circle) rather than exact arcs —
  ample for IU-scale collision. **Mostly complete.**
- `PAD/PCB_VIA::ConditionallyFlashed` is ported and applied in the non-zone
  visitor (a conditionally-flashed pad/via contributes no flashed copper on
  that layer → `FLASHING::NEVER_FLASHED`).

## Deliberately omitted (UI / interactive-edit only)

- `ComputeLocalRatsnest` / `GetLocalRatsnest` / dynamic move ratsnest,
  `RN_NET::NearestBicoloredPair`, `RN_NET::OptimizeRNEdges`,
  `BlockRatsnestItems`, `Move`, `HideLocalRatsnest` — these support the
  interactive "drag" ratsnest and edge-anchor optimisation; deferred per task
  ("local ratsnest for moved items can be deferred"). The static ratsnest
  (cluster MST and unconnected count) is fully ported.
- `RemoveInvalidRefs` / lazy item removal / `Remove` / incremental `Update` —
  the Rust engine rebuilds from an immutable board, so incremental
  invalidation is not needed. `valid`/`dirty` flags are modelled for parity.
- `GetConnectedItemsAtAnchor`, `GetConnectedTracks/Pads/Vias` convenience
  queries — straightforward to add on top of the ported `connected` graph; not
  required by the task scope. (`TestTrackEndpointDangling` is now **ported** —
  see below.)
- The recursive `PAD::FlashLayer` / `IsConnectedOnLayer` resolution for
  `remove_unused_layers` vias on **start/end** layers (see Known gaps).

## Known semantic gaps (verified, whitelisted in the oracle test)

For `remove_unused_layers` (UNCONNECTED_LAYER_MODE) vias, KiCad's full
`PAD::FlashLayer` flashes a copper layer only if the item is *actually*
connected there (`CONNECTIVITY_DATA::IsConnectedOnLayer`) — a recursive,
chicken-and-egg resolution. The port applies `ConditionallyFlashed` for inner
layers but not the recursive "flash-only-if-connected" pass on start/end
layers. This affects 3 specialised QA boards in the oracle comparison
(`issue22010`, `issue23719`, `topology_mismatch`) and no others; it is
whitelisted in `tests/oracle.rs`.

## Verification

- `src/lib.rs` unit tests (7): effective-shape collision (default pad =
  60-mil circle; touching tracks; pad_shape_pos), ratsnest MST (2-node,
  fully-connected cluster, two-cluster link, collinear chain).
- `tests/corpus.rs`: 45 diverse master-format boards — resolved net == file
  net for every connected item, node-count self-consistency, determinism
  across two builds. **45/45 consistent, 7212 items checked, 0 mismatches.**
- `tests/oracle.rs` (`--ignored`): vs `kicad-cli pcb drc` 9.0.2
  `unconnected_items` on 17 KiCad-9.0 boards — **15 exact, 2 whitelisted, 0
  unexplained.**
- The C++ QA tests `qa/tests/pcbnew/test_board_connected_items.cpp` and
  `qa/tests/pcbnew/test_connectivity_algo.cpp` construct boards via the editable
  `BOARD` API (and the latter is actually a *schematic* connectivity test under
  `qa/tests/eeschema/`), which is not ported to `kicad-pcb`. Their intent
  (connected-item enumeration incl. footprint shapes/zones; net consistency) is
  covered by the corpus + oracle tests, cited in `tests/corpus.rs`.
