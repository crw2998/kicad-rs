# kicad-pns coverage

Port of the PNS router **world model** — the foundation layer of
`pcbnew/router/` that the routing algorithms (walkaround/topology, shove,
placers/draggers) build on. C++ source of truth: KiCad master,
`/root/workspace/kicad/pcbnew/router/`.

## Architecture

The C++ router rests on three idioms that have no literal Rust translation;
the chosen equivalents (also documented in the crate-level doc comment of
`src/lib.rs`) are:

1. **Raw-pointer identity → arena + handles.** All storable items (`SOLID`,
   `SEGMENT`, `ARC`, `VIA`, `HOLE`) live in a generational `Arena` as
   `ItemData` enum values; `ItemId` replaces `ITEM*` for identity, ordering,
   and set/map keys (this also makes `OBSTACLE` ordering and index iteration
   deterministic, where the C++ orders by heap addresses). Collision operands
   that are *not* arena residents — the routing-head `LINE`, its attached
   `VIA`, and their holes — are passed as borrowed `ItemView`s tagged with an
   `ItemHandle` provenance (`World(id)` / `Head` / `HeadVia` / `HeadHole` /
   `HeadViaHole`), which reproduces the pointer-identity comparisons inside
   `collideSimple` and `shouldWeConsiderHoleCollisions` exactly.
2. **Intrusive `NODE` tree → one `World`, many `NodeId`s.** The `World` owns
   the arena and every node's data (index, joint multimap, override set,
   edge exclusions, root garbage set); each C++ `NODE` method is a `World`
   method taking a `NodeId`. The overlay semantics are preserved exactly:
   a branch of the root starts empty; a branch of a branch deep-copies
   index/joints/overrides; removing a root-owned item in a branch only
   records it in `overrides`; queries search the local index first and then
   the root index minus the overridden items; `commit` replays overrides as
   removals, re-adds/re-owns the child's items, kills all children and
   releases garbage; `kill_children` frees branch-owned items leaving the
   parent untouched. `OWNABLE_ITEM::m_owner` becomes `Owner::Node(id)` /
   `Owner::Item(id)` (the latter for holes owned by their pad/via).
   `VIA`/`SOLID` holes are stored inline (`HoleRef::Inline`) while the parent
   is transient and are *promoted* to the arena (`HoleRef::Arena`) when the
   parent is added to a node — mirroring the C++ hole ownership dance
   (`SetHole`/`addHole`/`doRemove`).
3. **`PnsKind` downcasts → enums; singletons → explicit state.** Kind checks
   become `ItemData`/`ItemView` matches (the bitmask constants survive for
   mask-based APIs like `OfKind`). `RULE_RESOLVER` is the `RuleResolver`
   trait (`&self` methods; implementations use interior mutability for
   caches) shared as `Rc<dyn RuleResolver>` on the `World`.
   `ROUTER_IFACE::IsFlashedOnLayer` — reached through the `ROUTER` singleton
   in `collideSimple` — is folded into the trait with a `true` default.
   `ROUTER::GetInstance()->Settings()` (corner mode in `NearestObstacle`)
   becomes `World::settings`.

`LINE` and `JOINT` remain plain values (never stored in the node tree), as in
C++. A `LINE`'s end via is `LineVia::Owned` (C++ `m_via->BelongsTo(this)`) or
`LineVia::Linked(ItemId)` (`LinkVia`).

## File map

| C++ source | Rust module | Status |
|---|---|---|
| `pns_layerset.h` (`PNS_LAYER_RANGE`) | `pns_layerset.rs` (`LayerRange`) | ported (full) |
| `pns_item.h/.cpp` (`ITEM`, `OWNABLE_ITEM`, kinds, `RelevantShapeLayers`, `KindStr`, `Format`) | `pns_item.rs` | ported; `collideSimple`/`shouldWeConsiderHoleCollisions` live in `pns_node.rs` (need the world); `ItemCast`/`Clone` helpers are `clone_item` methods |
| `pns_linked_item.h` (`LINKED_ITEM`, uid) | folded into `pns_segment.rs`/`pns_arc.rs`/`pns_via.rs` (`uid` field, `gen_next_uid`) | ported |
| `pns_link_holder.h` (`LINK_HOLDER`) | folded into `pns_line.rs` (link methods on `Line`) | ported |
| `pns_solid.h/.cpp` (`SOLID`) | `pns_solid.rs` | ported (shape, hole, pos, padToDie(+delay), orientation, offset, anchors, hull, clone) |
| `pns_segment.h` (`SEGMENT`) | `pns_segment.rs` | ported |
| `pns_arc.h/.cpp` (`ARC`) | `pns_arc.rs` | ported |
| `pns_via.h/.cpp` (`VIA`, `VVIA`, `VIA_HANDLE`, `STACK_MODE`) | `pns_via.rs` | ported (full), incl. both `PushoutForce` overloads (`pushout_force_from_item` = single-obstacle MTV over `RelevantShapeLayers`; `pushout_force` = the iterative force propagation with the lead-vector fallback after `aMaxIterations/2`, default mask/iterations `ANY_T`/10 supplied by callers). NOTE(kicad parity): the C++ `force.Resize( threshold );` clamp is a no-op (`Resize` is const, result discarded) — ported without the clamp; `elementForce` is not reset between layers, as in C++ |
| `pns_hole.h/.cpp` (`HOLE`) | `pns_hole.rs` | ported |
| `pns_line.h/.cpp` (`LINE`) | `pns_line.rs` | ported: shape/width/via-at-end semantics, link holder, markers/rank via arena, `Reverse`, `ClipVertexRange`, `CountCorners`, `CompareGeometry`, `HasLoops`, `HasLockedSegments`, `ChangedArea`, `Walkaround` (graph version), `DragCorner`/`DragSegment` (45°/free) + snap helpers + `dragCornerInternal`, `FindSegment`, `AppendVia`/`LinkVia`/`RemoveVia`. `ClipToNearestObstacle` is `World::clip_line_to_nearest_obstacle` (needs the world) |
| `pns_joint.h` (`JOINT`) | `pns_joint.rs` | ported (tag hashing via `HashMap<JointTag, Vec<Joint>>` multimap; `IsLineCorner`, `NextSegment`, locked semantics, `Merge`, …) |
| `pns_node.h/.cpp` (`NODE`, `OBSTACLE`, `COLLISION_SEARCH_OPTIONS`, `RULE_RESOLVER`, `OBSTACLE_VISITOR`) | `pns_node.rs` | ported: branch/commit/`KillChildren`/garbage, joint map maintenance (`touchJoint`/`linkJoint`/`unlinkJoint`/`rebuildJoint`, `FindJoint` variants, `QueryJoints`, `LockJoint`), add/remove/replace for all kinds (incl. redundancy checks), `QueryColliding`/`CheckColliding`(item/options/set)/`NearestObstacle`/`HitTest`, edge exclusions, `AssembleLine`+`followLine` (arcs + loop guard), `FindLinesBetweenJoints`/`FindLineEnds`, `AllItemsInNet`, `ClearRanks`, `RemoveByMarker`, `FindItemByParent(s)`, `FindViaByHandle`, `FixupVirtualVias`, `GetUpdatedItems`, `BeginBulkAdd`/`FinalizeBulkAdd` (via `Index::set_deferred`/`build_spatial_index`). `Dump` is `#if 0` in C++ → omitted |
| `pns_index.h/.cpp` (`INDEX`) | `pns_index.rs` | ported using `rstar` R-trees per layer (see note below) |
| `pns_itemset.h/.cpp` (`ITEM_SET`) | `pns_itemset.rs` | ported (`SetEntry::Item`/`SetEntry::Line` makes the C++ owned-line case explicit) |
| `pns_utils.h/.cpp` | `pns_utils.rs` | ported: `OctagonalHull`, `ArcHull`, `SegmentHull` (incl. kink/45° snapping and `KiROUND` rounding), `ConvexHull`, `ApproximateSegmentAsRect`, `HullIntersection`, `BuildHullForPrimitiveShape`, `HULL_MARGIN`; `ChangedArea` helpers on the items; `NodeStats` (debug only) omitted |
| `pns_routing_settings.h/.cpp` | `pns_routing_settings.rs` | data + defaults ported; JSON persistence (`NESTED_SETTINGS`) deliberately omitted (belongs to the settings/interface layer) |
| `pns_sizes_settings.h/.cpp` | `pns_sizes_settings.rs` | ported (data only; `ImportCurrent(BOARD_DESIGN_SETTINGS)` belongs to the iface layer) |
| `libs/kimath/.../direction45.h/direction_45.cpp` (`DIRECTION_45`) | `direction45.rs` | ported here (router concept; kicad-math has no port). All four corner modes of `BuildInitialTrace` |
| `pns_algo_base.h/.cpp` (`ALGO_BASE`) | `pns_algo_base.rs` | ported as plumbing that fits the arch: the router-backed `Settings()`/`VisibleViewArea()` are dropped (settings live on `World`); `DEBUG_DECORATOR`/`LOGGER` are no-op traits (`NullDebugDecorator`/`NullLogger`) with optional slots on `AlgoBase`. The algorithms read settings from the `World` directly rather than through a base-class accessor |
| `pns_walkaround.h/.cpp` (`WALKAROUND`) | `pns_walkaround.rs` | ported (full): the three-policy (`Cw`/`Ccw`/`Shortest`) status machine (`InProgress`/`AlmostDone`/`Done`/`Stuck`/`None`), `start`/`singleStep`/`Route`, `nearestObstacle` (item-mask + restricted-set filter + clearance epsilon), the per-cluster hull walk (incl. `MITERED_90`/`ROUNDED_90` bbox hull), the shortest-path collision/length arbitration + check-back against `m_processedItems`, the length-expansion early-out, and the post-walk start/end-point policy fixups, all bug-for-bug. `RestrictToCluster`, `SetForceWinding`, `SetSolidsOnly`, `SetAllowedPolicies` ported. `route_single` (the `Route(LINE&,LINE&,bool)` overload) accepts but ignores `aOptimize` (OPTIMIZER is a later agent). The via-in-middle `#if 0` special case is omitted (dead in C++). Debug `PNS_DBG`/`processCluster` wallclock timeout dropped (UI/perf) |
| `pns_topology.h/.cpp` (`TOPOLOGY`) | `pns_topology.rs` | ported: `ConnectedJoints`, `NearestUnconnectedItem`, `NearestUnconnectedAnchorPoint` (branches the world), `LeadingRatLine`, `SimplifyLine`, `AssembleTrivialPath` (`followBranch` longest-branch DFS + `followTrivialPath`), `AssembleTuningPath` (`findLinesFromVia` + `walkTuningPath` via-hop DFS + pad-exit/via-clip trimming + intermediate-pad scan), `AssembleCluster`. Board-backed trimming/layer-mapping (`LENGTH_DELAY_CALCULATION`, `ROUTER_IFACE`) is behind the `RouterIface` trait (default = no-op; `NullRouterIface`); the anchor-inside-via test uses the via's PNS circle shape (C++ fallback). `ConnectedItems` returns empty (stub in C++ too). **`AssembleDiffPair` deferred** — needs `commonParallelProjection` (in `pns_diff_pair.cpp`, not yet ported); only the `DiffPair` data type is provided |
| `pns_diff_pair.h` (`DIFF_PAIR` result aggregate) | `pns_diff_pair.rs` | minimal data-only port (`DiffPair`: p/n lines + width/gap/layers) so `AssembleDiffPair` has a return type. The full class (`DP_GATEWAY`/`DP_PRIMITIVE`/coupled optimizer/`commonParallelProjection`) is deferred to the diff-pair placer agent |
| `pns_mouse_trail_tracer.h/.cpp` (`MOUSE_TRAIL_TRACER`) | `pns_mouse_trail_tracer.rs` | ported (full): `AddTrailPoint` (self-intersection pruning + `Simplify`), `GetPosture` (area-ratio posture solve, lock/unlock-distance hysteresis, last-seg-direction correction with the half-full/acute/right angle cases), `FlipPosture`, `GetTrailLeadVector`, `SetMouseDisabled`. UI/debug side-channel (`PNS_DBG`, router-singleton decorator lookup) dropped |
| `time_limit.h/.cpp` (`TIME_LIMIT`) | `time_limit.rs` | ported (data + behaviour) on `std::time::Instant` (monotonic) instead of `wxGetLocalTimeMillis`; same `Expired`/`Restart`/`Set`/`Get` contract |
| `pns_shove.h/.cpp` (`SHOVE`) | `pns_shove.rs` | ported (full, wave 4): the multi-head API (`ClearHeads`/`AddHeads(LINE)`/`AddHeads(VIA_HANDLE)`/`Run`), the springback stack (`pushSpringback`/`reduceSpringback` incl. the `size() > 1` floor, dragged-via restore, `AddLockedSpringbackNode`/`UnlockSpringbackNode`/`RewindSpringbackTo`/`RewindToLastLockedNode`, `SetSpringbackDoNotTouchNode`), the root-line map (`m_rootLineHistory` as `HashMap<uid, Rc<RefCell<RootLineEntry>>>`, `findRootLine`/`touchRootLine`/`pruneRootLines`, `replaceLine`/`replaceItems` bookkeeping), all collision handlers (`onCollidingSegment`/`Arc`/`Line`/`Solid`/`Via`/`onReverseCollidingVia`, `pushOrShoveVia` incl. the joint-overlap nudge loop and the stitching-via proxy line), `shoveLineToHullSet` (4 traversal attempts, endpoint adjustment with `c_ENDPOINT_ON_HULL_THRESHOLD`=1000, `cHullFailureExpansionFactor`=1000 hull expansion ×3), `shoveLineFromLoneVia`, `checkShoveDirection` (incl. a private port of kimath's `POINT_INSIDE_TRACKER`), `ShoveObstacleLine` (public), shove policies (`SHP_*` incl. `SHP_REVERSED`/`SHP_IGNORE` filter and `SHP_DONT_LOCK_ENDPOINTS`), `fixupViaCollisions`, `patchTadpoleVia`, `preShoveCleanup`/`assembleLine`, line-stack/optimizer-queue maintenance (`pushLineStack`/`popLineStack`/`unwindLineStack` incl. the tadpole-via preservation, `pruneLineFromOptimizerQueue`), `shoveIteration`/`shoveMainLoop` (search order SOLID/VIA/SEGMENT/HOLE, rank-based reverse dispatch, iteration + `TIME_LIMIT` caps), head reconstruction (`reconstructHeads`/`removeHeads`/`HeadsModified`/`GetModifiedHead(Via)`), restore-on-failure (prune + branch destroy + via restore). **Omitted** (see notes): `runOptimizer` body (OPTIMIZER = later agent; queue fully maintained), `m_draggedVia` proxy push (never assigned in master — dead), `m_restrictSpringbackTagId` (never read), `formatPolicy` (debug string), file-static `removeHead` (unused in C++). `ShoveDraggingVia` is declared but **not defined** in C++ master; ported as a wrapper around `AddHeads(VIA_HANDLE)+Run()` mirroring `pns_dragger.cpp` usage |
| `pns_kicad_iface.cpp` (`RULE_RESOLVER` impl, `IsFlashedOnLayer`, board sync) | — | out of scope (later agent); the `RuleResolver` trait mirrors the full `RULE_RESOLVER` interface incl. `QueryConstraint`/`CONSTRAINT`/`MINOPTMAX`, DP nets, net ties, keepouts, hull cache, clearance epsilon |
| `pns_router/optimizer/placers/draggers/meander/logger/...` | — | out of scope (subsequent agents) |

## Verification

* `tests/test_pns_basics.rs` — port of the world-model cases of
  `qa/tests/pcbnew/test_pns_basics.cpp` (C++ lines cited per test):
  `PNSHoleCollisions`, `PNSViaBackdrillRetention`,
  `PNSLayerRangeSwapBehavior`, `PNSSegmentSplitPreservesLockedState`,
  `PNSCollideSimpleNullShapeGuard`, and the eight physical-clearance
  regression cases for issues #18658/#24132 (incl. `MOCK_RULE_RESOLVER`
  ported in `tests/common/mod.rs`). Skipped: `PCBViaBackdrillCloneRetainsData`
  (PCB_VIA — kicad-pcb scope), `PNSInheritTrackWidthCursorProximity` and
  `PNSComponentDraggerBasicDrag` (iface / component-dragger scope),
  `PCBExprGeometryDependentFunctionDetection` (pcbexpr scope).
* `tests/test_world_model.rs` — targeted unit tests: joint linking across
  add/remove, via joint merge/split (incl. the bug-faithful `rebuildJoint`
  re-merge), branch overlay masking, collision isolation between branches,
  commit, nested branches, `AssembleLine` (multi-segment, arcs, loop guard,
  junction stop, origin index), `FindLinesBetweenJoints`, `HitTest`,
  redundancy rejection, hand-computed hull octagons (octagonal/via/segment
  hulls incl. `KiROUND` chamfer values), `NearestObstacle` +
  `ClipToNearestObstacle`, `DIRECTION_45` basics/`BuildInitialTrace`.
* `tests/test_props.rs` — proptests: branch+commit ≡ direct mutation
  (item and joint signatures); abandoned branch leaves the parent untouched
  (incl. no dangling arena entries); `AssembleLine` determinism from any
  starting link; joint-map consistency under random add/remove (both
  directions: item→joints and joint→items).
* `tests/test_walkaround.rs` — WALKAROUND scenarios on hand-built scenes
  (no upstream qa cases exist — `test_pns_basics.cpp` is world-model only):
  CW/CCW single-via walks asserting the **exact** 45°-hull-following vertex
  list (derived from the via octagon, see
  `via_hull_octagon_matches_hand_computation`), collision-free + endpoints
  preserved; shortest-policy collision-free pick; `Stuck` on an enclosed
  start; iteration-limit termination (cap 0 ⇒ not `Done`); no-obstacle ⇒
  `Done` with the line unchanged.
* `tests/test_walkaround_props.rs` — WALKAROUND invariants: a `Done` walk is
  always collision-free against the same resolver and preserves both
  endpoints; routing is deterministic; the walk always terminates in a legal
  terminal state for any iteration cap.
* `tests/test_topology.rs` — trivial-path assembly across a collinear joint
  (single assembled LINE, terminal joints at both ends) and through a T-joint
  (longest-branch wins over a stub); tuning-path pad-exit trimming on a
  pad–track–pad scene (a recording `RouterIface` proves the pad-exit pass ran
  on both pad anchors and the assembled LINE was trimmed to them).
* `tests/test_mouse_trail.rs` — posture solver: default direction with a short
  trail, last-seg-direction seeding (mouse on/off ⇒ `Right()` flip),
  `FlipPosture` (manual force + right turn), `GetTrailLeadVector`.
* `tests/test_shove.rs` — SHOVE scenarios on hand-built scenes (no upstream
  qa cases exist — `test_pns_basics.cpp` is world-model only, and no shove
  regression data exists under `qa/` or `tools/`):
  * single colliding segment pushed to the **exact** hull-offset vertex list
    (hand-derived from `SegmentHull`: octagon top edge + 45° chamfer
    crossings), rank = head−1, root untouched, head unmodified;
  * chained shove (head→B→C): exact apexes (300000 / 600000), endpoints
    preserved, ranks head−1/head−2, no residual collisions;
  * `VIA::PushoutForce`: exact hand-computed MTV (−75000,0) for a via beside
    a wall (and the moved via is minimally clear: +2 nm re-collides), and
    failure (`iter == aMaxIterations`) for a via squeezed between two walls;
  * `pushOrShoveVia` via `onCollidingVia`: via pushed to the exact
    hole-aware clearance offset (85000 = 210000 hole-to-copper + widths −
    initial 200000), fan-out segment dragged coherently, via rank head−1;
  * lone stitching via (the proxy tmp-line path);
  * `ShoveDraggingVia` wrapper: via + fan-out follow the drag target;
  * springback: shove, then a far-away head pops the frame — the popped node
    is destroyed and geometry restores **exactly** (with the locked base
    frame, as `LINE_PLACER` sets up);
  * failure outcomes: head ending inside a large solid ⇒ `SH_INCOMPLETE` +
    branch destroyed + root untouched; zero iteration budget ⇒
    `SH_INCOMPLETE` + restore;
  * springback stack API (`RewindSpringbackTo` kills children but not the
    node, unknown node ⇒ false).
* `tests/test_shove_props.rs` — SHOVE invariants: a successful `Run` leaves
  the resulting node collision-free at the resolver's clearances with all
  obstacle endpoints preserved, and a failed `Run` restores the pre-shove
  state exactly (the root is never modified either way); springback
  push/pop is an exact inverse on the world state (geometry signatures);
  shoving is deterministic across identical runs.

Final: `cargo test -p kicad-pns`: 70 tests, all green (56 pre-existing —
39 world model + 6 walkaround scenarios + 3 walkaround proptests + 3 topology
+ 5 mouse-trail — plus 11 shove scenarios + 3 shove proptests);
`cargo clippy -p kicad-pns --all-targets -- -D warnings`: clean.
kicad-math untouched.

## Semantic deviations (all marked `NOTE(kicad parity)` in code)

* **`INDEX` uses `rstar`** instead of the kimath `SHAPE_INDEX` R-tree. The
  query contract is identical (bbox overlap, inflated by the min distance;
  exact collisions refined in the visitor). Branch clones are deep (O(n))
  instead of copy-on-write — performance only.
* **Determinism instead of pointer order**: index iteration, override
  replay, and `OBSTACLE` set ordering are by `ItemId` (insertion order),
  not heap address. Anywhere C++ is order-dependent the tests accept both
  C++-legal outcomes.
* `VIA::Hull` / `collideSimple` flashed-layer narrowing: the
  `IsFlashedOnLayer` checks default to "flashed" (trait default `true`)
  until the board-backed resolver lands; `VIA::Hull` does not consult the
  resolver at all (the C++ uses the router singleton there) — the resolver
  can compensate via `hull_cache`.
* `NODE` destructor leaks node-owned holes of still-present vias in C++
  ("it's deleted anyway" comment); the arena frees them explicitly.
* `VIA::PadstackMatches` uses `std::equal` over *our* layer list, which
  reads out of bounds if the other list is shorter; the port returns false
  in that case.
* Missing rule resolver: C++ would dereference null in `collideSimple`
  (`HasUserDefinedPhysicalConstraint` etc.); the port uses safe defaults
  (`GetClearance` already returns 100000 without a resolver, as in C++).
* `FixupVirtualVias`: the solder-mask comparison needs the parent
  `PCB_TRACK`; without board items all segments are treated as identical
  mask-wise (width change/locked logic intact; the dead `n_seg` counter bug
  is ported as-is).
* `FindItemByParent` scans the index instead of walking the parent's
  net list (needs `BOARD_CONNECTED_ITEM`); same results for unique parents.
* `QueryJoints` returns joint clones (C++ returns pointers into the maps);
  the never-true `Overrides(&joint)` filter is ported as a no-op (comment).
* `BOARD_ITEM*` parent links are `BoardItemRef { id, on_edge_cuts }` —
  an opaque KIID-like id plus the single flag `collideSimple` needs
  (`GetLayer() == Edge_Cuts`).
* `NearestObstacle` runs sequentially (C++ uses a thread pool); results are
  identical.
* Bug-for-bug ports worth knowing: `ITEM_SET::FilterMarker` ignores
  `aInvert`; `rebuildJoint`'s final `unlinkJoint` re-merges per-layer joints
  through the removed via's layer span; `collideSimple` returns `false`
  (discarding found collisions) when either shape is null; `VIA::Clone()` of
  a `VVIA` yields a plain `VIA` (`HasHole()` true again).
* **Walkaround/topology (wave 4):**
  * `TOPOLOGY::WALK_RESULT::m_length` starts at `-1`, so a zero-length walk
    (a pad right at the endpoint) still registers as best — ported as-is.
  * `Topology` joint identity is `(pos, net)` + overlapping layers (C++
    compares `JOINT*`); `findLinesFromVia`/`NearestUnconnectedItem` iterate
    obstacle/net sets in `ItemId` order (C++ is heap-pointer-ordered) — same
    results, deterministic.
  * `Walkaround::route_single` picks the single policy from
    `force_winding`/`force_cw`/`use_shortest_path` (defaulting to `Cw`); the
    multi-policy `route` defaults all three policies enabled. `aOptimize` is
    accepted but unused (OPTIMIZER deferred).
  * The shortest-policy check-back queries the chosen line's colliding
    obstacles once and tests membership in `m_processedItems` (C++ collides
    the line against each processed item individually — same boolean).
* **Shove (wave 4):**
  * `ItemHandle` gained an `Other*` family: `World::collide` tags its second
    transient operand `Other`/`OtherVia`/`OtherHole`/`OtherViaHole` so two
    distinct transient items never compare equal (C++ compares raw `ITEM*`;
    SHOVE collides transient-vs-transient in `shoveLineToHullSet`,
    `shoveLineFromLoneVia` and `fixupViaCollisions`). All query paths keep
    using the `Head*` family — behaviour of existing callers is unchanged.
  * `m_rootLineHistory` values are `Rc<RefCell<RootLineEntry>>` (multiple
    uids share one mutable entry, as with the C++ raw pointers); `LINE*
    rootLine` is an owned `Line` clone, `VIA* oldVia/newVia` are `ItemId`s
    (removed-but-uncommitted items stay alive in the arena, so the handles
    stay valid exactly where the C++ pointers do).
  * The C++ collision filter static_casts SOLID/HOLE obstacles to
    `LINKED_ITEM` and reads garbage uids (the map lookup practically never
    hits); `Arena::uid_of` returns `None` for them — same effect, no UB.
    Likewise `pruneRootLines`/`removeHeads`.
  * `unwindLineStack( const ITEM* )` ignores VIAs (C++ static dispatch sends
    `VIA*` to the `LINKED_ITEM*` overload only where the static type is
    `VIA*`); ported as two functions with the same reachability.
  * `VIA::PushoutForce`'s `force.Resize( threshold );` clamp is a no-op in
    C++ (`Resize` is const, result discarded) — ported without the clamp.
    `m_draggedVia` (shoveMainLoop proxy push) is never assigned in master —
    dead code, omitted. `m_restrictSpringbackTagId` never read — omitted.
    `SPRINGBACK_TAG::m_length`/`m_p` never written — omitted.
  * `runOptimizer` is a stub: the post-shove OPTIMIZER pass belongs to a
    later agent. The optimizer queue is maintained exactly as in C++
    (`pushLineStack`/`unwindLineStack`/`pruneLineFromOptimizerQueue`), so
    the pass can be dropped in without touching the algorithm. Shoved
    geometry keeps the raw hull-walk shape (collision-free, less pretty).
  * `ShoveDraggingVia` is a dead declaration in C++ master (no definition);
    ported as a thin `AddHeads(VIA_HANDLE)+Run()` wrapper matching how
    `pns_dragger.cpp` drives via dragging.
  * `onReverseCollidingVia`/`pushOrShoveVia` bail out with `SH_INCOMPLETE`
    where the C++ would dereference a null joint; `shoveLineFromLoneVia`
    treats a missing via hole (VVIA) as "no extra hole clearance" where the
    C++ would pass a null `HOLE*` to `GetClearance`.
  * The shove search order (`SOLID_T, VIA_T, SEGMENT_T, HOLE_T`) does not
    include `ARC_T` — arc obstacles are only reached through the reverse
    (rank) path, as in C++.
  * Known C++ instability ported bug-for-bug: odd obstacle widths make
    `SegmentHull` (floors `width/2`) half a unit tighter than
    `SHAPE_SEGMENT::Collide` (ceils `(width+1)/2`), so a freshly shoved line
    can immediately re-register as colliding and the shove churns (usually
    to `SH_INCOMPLETE`). See the parity note in `test_shove_props.rs`.

## Notes for the next agents (walkaround/topology, shove, placers)

* Everything is reached through `World` + `NodeId` + `ItemId`. Branch with
  `world.branch(node)`, commit with `world.commit(target, child)`, restore
  with `world.kill_children(node)`.
* Collision queries take a `QueryHead` (`Item(id)` for arena items,
  `Line/Via/Segment/Solid/Arc(&x)` for transient heads). Obstacles report
  `ItemHandle`s; resolve world items with `world.arena().view(id)`.
* `RuleResolver` is the place to implement board rules (`pns_kicad_iface`):
  implement `clearance`, `query_constraint`, `is_keepout`, net-tie methods,
  `is_flashed_on_layer` and (optionally) a caching `hull_cache`.
* Walkaround/topology (wave 4) are now **done** and exported:
  `Walkaround` (`route`/`route_single`, policies, `restrict_to_cluster`),
  `Topology` (trivial/tuning path assembly, clusters, rat lines,
  `simplify_line`), `MouseTrailTracer` (posture), `AlgoBase`/`NullLogger`/
  `NullDebugDecorator`, `TimeLimit`, `DiffPair`, `RouterIface`/`NullRouterIface`.
* **Shove (wave 4) is done and exported** (`Shove`, `ShoveStatus`, `SHP_*`):
  * construct `Shove::new(node)` (node = the world node to shove in, usually
    the root); every method that touches the world takes `&mut World`.
  * routing flow (what `LINE_PLACER` does): optionally
    `add_locked_springback_node(start_node)` (the springback floor — without
    it the first speculative node is never popped, mirroring
    `reduceSpringback`'s `size() > 1`), then per cursor move: `clear_heads()`,
    `add_heads_line(&world, &head, SHP_SHOVE)` (or `add_heads_via(handle,
    new_pos, policy)` for via drags), `run(&mut world)`. On `ShoveStatus::Ok`
    read `current_node()` (the new speculative branch — commit it with
    `world.commit(...)` to fix, or leave it for the next `run` to spring
    back), `heads_modified(-1)`, `modified_head(i)`/`modified_head_via(i)`.
    On failure the branch is destroyed and `current_node()` is the pre-shove
    parent.
  * via dragging: `shove_dragging_via(&mut world, old_handle, where)` (the
    `AddHeads(VIA_HANDLE)+Run` wrapper) returns `(status, new_handle)`.
  * `shove_obstacle_line` (public, as in C++) shoves one line away from
    another without touching the node — the draggers use it directly.
  * springback management: `rewind_springback_to`, `rewind_to_last_locked_node`,
    `unlock_springback_node`, `set_springback_do_not_touch_node`,
    `disable_post_shove_optimizations` (mask kept for the optimizer agent),
    `force_clearance`, `set_default_shove_policy`, `set_shove_policy_*`.
  * `VIA::pushout_force(world, node, direction, &mut force, mask, max_iter)`
    and `pushout_force_from_item` are on `Via` (used directly by
    `pns_dragger.cpp`/`pns_line_placer.cpp` with
    `settings.via_force_prop_iteration_limit`).
  * `World` gained `destroy_branch` (C++ `delete NODE`), `lock_joint_line`
    and `Arena::uid_of` for the shove bookkeeping.
* Still missing: the post-shove `OPTIMIZER` pass (`runOptimizer` is a stub;
  the optimizer queue is fully maintained inside `Shove`).
* Exposed for the shove/placer agents: walk a head with
  `Walkaround::new(&world)` → `set_allowed_policies` → `route(&world, node,
  &line)`; the `RESULT` carries per-policy `Status` + walked `Line`. Cluster
  assembly is `Topology::new(&world, node).assemble_cluster(...)`. Posture is
  `MouseTrailTracer`. Optimizer trimming hooks into `RouterIface`
  (`optimise_trace_in_pad`/`_via`) — the board agent supplies the real impl.
* Still deferred for the diff-pair placer: `AssembleDiffPair`'s body
  (`commonParallelProjection`, arc parallelism) — the `DiffPair` result type is
  ready; `RuleResolver::dp_coupled_net`/`dp_net_polarity` already exist.
* Missing for placers/draggers: `DIRECTION_45` is exported from this crate;
  mouse-trail/posture and `LINE` drag entry points (`drag_corner`,
  `drag_segment`) are ready.
* Debug decorators/logger (`PNS_DBG`) were dropped; add a trait if needed.
