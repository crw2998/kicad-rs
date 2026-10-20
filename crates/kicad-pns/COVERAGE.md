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
| `pns_kicad_iface.cpp` (`RULE_RESOLVER` impl, `IsFlashedOnLayer`, board sync) | `pns_board_iface.rs` | **ported (headless)** in the wave-4-FINAL slice — see the "Board iface / Dragger / Replay harness" section below |
| `pns_router/optimizer/placers/logger/...` | (ported in later waves) | see the sections below |
| `pns_dragger.cpp` (`DRAGGER`) | `pns_dragger.rs` | **ported** (wave-4-FINAL; multi/component draggers + DP/meander placer shells remain — see below) |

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
  an opaque KIID-like id plus one flag. Upstream reads the parent's layer for
  *two* different predicates that we collapse into that one flag; see
  "Board-edge deviations from upstream PNS" below.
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

### Board-edge deviations from upstream PNS (R4 / finding R3-24)

All line numbers are at the pinned corpus commit
`87de73b20bb971b71dcf7f67d54867249acbeb98`, and every construct cited here was
read (not inferred). Each was also checked at tag `9.0.2`
(`pns_kicad_iface.cpp:494`/`:557`, `pns_item.cpp:230`/`:249`,
`drc_test_provider_edge_clearance.cpp:90`/`:103-108`) and is unchanged, so
**none of these is a master-vs-9.0.2 version gap** — they are deliberate
choices to follow kicad-drc's `drc_test_provider_edge_clearance.cpp` where it
and `pns_kicad_iface.cpp` disagree, because this crate's contract is that the
router avoids exactly what `pcbr drc` will later flag.

| # | Upstream PNS (`pns_kicad_iface.cpp` / `pns_item.cpp`) | Upstream DRC (`drc_test_provider_edge_clearance.cpp`) | kicad-rs | Observable when |
|---|---|---|---|---|
| 1 | `QueryConstraint( …, aA, aB, layer )` in natural caller order (`:940` → `EvalRules( hostType, parentA, parentB, … )`, `:749`) | edge first: `EvalRules( aConstraintType, edge, item, … )` (`:208`) | edge first | a custom `edge_clearance` rule whose condition distinguishes `A.` from `B.` |
| 2 | loops the non-edge item's copper layers (`:893-896`, `:906`) and takes the max | `UNDEFINED_LAYER`, with the reason stated at `:92-96` ("For edge clearance, EvalRules is layer-agnostic") | `UndefinedLayer`, one resolution per net | a layer-conditional `edge_clearance` rule |
| 3 | drilled hole vs. edge takes `max( CT_HOLE_CLEARANCE, CT_EDGE_CLEARANCE )` — the hole branch `:918-925` has no `else` before `:938` (see its own comment at `:937`) | never tests a plated via hole against an edge at all | `EDGE_CLEARANCE` alone | `hole_clearance > edge_clearance` and a via hole near the outline; upstream PNS is stricter than its own DRC here |
| 4 | suppresses EDGE_CLEARANCE when either side is a free pad (`freePad`, `:904`, gating `:908`) | no free-pad concept | not suppressed | routing to an unassigned ("free") pad near the outline |
| 5 | castellation exemption armed by `m_parent->GetLayer() == Edge_Cuts \|\| IsNonPlatedSlot( this )` — **`Margin` excluded** (`pns_item.cpp:229-230`) | exemption does not look at the edge's layer at all; `testAgainstEdge` runs for `Margin` edges too (`:513`, exemption at `:217-225`) | armed for `Edge.Cuts`, `Margin` and slotted NPTH alike | a `Margin` graphic crossing a castellated pad's hole |

Two further points that are **not** deviations, both now verified:

* `EDGE_CLEARANCE` (not copper `CLEARANCE`) really is the governing constraint
  for an edge/copper pair. `CT_CLEARANCE` at `pns_kicad_iface.cpp:928` is gated
  on `isCopper( aA ) && ( !aB || isCopper( aB ) )`, and `isCopper` (`:433-441`)
  is `!parent || parent->IsOnCopperLayer()`, which an `Edge_Cuts`/`Margin`
  `PCB_SHAPE` parent fails from either side.
* The castellation exemption applies to **tracks and arcs only**, never to
  vias: `drc_test_provider_edge_clearance.cpp:217` guards the
  `m_castellatedPads` loop with
  `item->Type() == PCB_TRACE_T || item->Type() == PCB_ARC_T`. Our
  `ResolvedBoardEdges::check` matches (`is_track`).

Physical-clearance constraints (`CT_PHYSICAL_CLEARANCE`,
`CT_PHYSICAL_HOLE_CLEARANCE`, `pns_kicad_iface.cpp:948-962`) are net-blind upstream
and are folded into the max even on the edge path; headless they resolve to "no
extra constraint" here, as already noted above.

## Placer/Dragger/Optimizer (wave 4, this agent)

| C++ source | Rust module | Status |
|---|---|---|
| `pns_optimizer.h/.cpp` (`COST_ESTIMATOR`, `OPTIMIZER`, `OPT_CONSTRAINT` hierarchy) | `pns_optimizer.rs` | **ported** (LINE path complete). `COST_ESTIMATOR` (`CornerCost` seg/chain/line, `Add`/`Remove`/`Replace`, `IsBetter`); constraints `AREA_CONSTRAINT`, `PRESERVE_VERTEX_CONSTRAINT`, `RESTRICT_VERTEX_RANGE_CONSTRAINT` (true-body), `KEEP_TOPOLOGY_CONSTRAINT` (incl. `pointInside2`), `CORNER_COUNT_LIMIT_CONSTRAINT` (`LIMIT_CORNER_COUNT`); `mergeFull`/`mergeStep` (corner-mode-aware `BuildInitialTrace` bypass search + constraint check + cost pick), `mergeObtuse`, `mergeColinear`; `runSmartPads`/`smartPadsSingle` + `computeBreakouts`/`circleBreakouts`/`rectBreakouts`/`customBreakouts`; `fanoutCleanup`; `findPadOrVia`; both static `Optimize(LINE*,effort,NODE*,V)` (= `optimize_line`) and instance `Optimize(const LINE*, LINE*, LINE* root)` (= `Optimizer::optimize`). `ANGLE_CONSTRAINT_45` is declared in the C++ header but **never instantiated** anywhere in master (`addConstraint` is only called for the 5 constraints above) — omitted as dead, see note. **DIFF_PAIR path deferred**: `Optimize(DIFF_PAIR*)`/`mergeDpSegments`/`mergeDpStep`/`coupledBypass`/`findCoupledVertices`/`Tighten`/`tightenSegment`/`shovedArea` not ported (the diff-pair placer owns `DIFF_PAIR`; see gap note). |
| `pns_shove.cpp::runOptimizer` (stub) | `pns_shove.rs::run_optimizer` | **ported** — replaced the stub with the real queue-draining pass: effort flags by `Settings().OptimizerEffort()` (LOW→MERGE_OBTUSE/1 pass, MEDIUM/FULL→MERGE_SEGMENTS/2 passes), always `LIMIT_CORNER_COUNT`, `RESTRICT_AREA` to the inflated total-affected-area, `SMART_PADS` in 45° corner modes; per-pass reverse + per-line `findRootLine`/skip-head/skip-`SHP_DONT_OPTIMIZE`/optimize-against-root/`replaceLine`/store-back. NOTE(kicad parity): no `VisibleViewArea()` clip (headless ⇒ infinite visible area ⇒ no-op). |
| `pns_line_placer.h/.cpp` (`LINE_PLACER`, `FIXED_TAIL`) | `pns_line_placer.rs` | **ported** (wave 4 final) — see the dedicated section below. All three route-head modes (`rhMarkObstacles`/`rhWalkOnly`/`rhShoveOnly`), head/tail split-merge, `buildInitialLine` + via pushout, `routeStep`, `FixRoute`/`UnfixRoute`/`CommitPlacement`, `FIXED_TAIL`. `simplifyNewLine`/`SplitAdjacentArcs` partial (see gaps). |
| `pns_dragger.h/.cpp`, `pns_multi_dragger.h/.cpp`, `pns_component_dragger.h/.cpp` | — | **NOT ported** (gap). The `ROUTER`/`DRAG_ALGO` scaffolding ([`DragAlgo`] trait + `Router::start_dragging`/`StartDragging` state machine) is now in place; the concrete draggers were de-scoped for the final stretch. Building blocks (`Shove::shove_dragging_via`/`shove_obstacle_line`, `Walkaround`, `Via::pushout_force`, `Topology::assemble_cluster`, `Line::drag_corner`/`drag_segment`) are ready; a future agent implements the `DragAlgo` impls. |

### Optimizer notes / deviations (marked `NOTE(kicad parity)` in code)

* The C++ keeps a pointer-keyed collision cache (`SHAPE_INDEX_LIST` +
  `m_cacheTags`, `cacheAdd`/`removeCachedSegments`/`ClearCache`). It is purely
  a query accelerator — `checkColliding(ITEM*)` delegates straight to
  `m_world->CheckColliding`. Our `World::check_colliding` is already
  index-backed, so the cache is dropped; query results are identical.
* `ROUTER::GetInstance()->Settings().GetCornerMode()` (used by `mergeStep`/
  `fanoutCleanup`/the shove optimizer) becomes `World::settings.corner_mode`,
  the project convention (the C++ singleton has no Rust analogue).
* `customBreakouts` uses `convex->Vertices().Intersect( SEG, INTERSECTIONS )`
  and takes `intersections[0]`. We sweep the convex polygon's segments and
  take the first ray/edge intersection — the same "breakout right on the
  polygon edge" point.
* `ANGLE_CONSTRAINT_45` is dead in master (declared, defined, never
  `addConstraint`-ed) — omitted.
* `CORNER_COUNT_LIMIT_CONSTRAINT::Check` ports the C++ fixme verbatim: after
  the `cc >= m_minCorners` test it unconditionally returns true (the
  max-corner branch is disabled in C++).
* The greedy `mergeStep` search is not guaranteed to reach the global minimum
  corner form (it is a local step-by-step bypass search) — the scenario tests
  assert the exact deterministic greedy output, not an idealized minimum.

### Verification (this agent)

* `tests/test_optimizer.rs` — 9 scenario cases on hand-built scenes with
  `MOCK_RULE_RESOLVER` (geometry hand-derived, cited in-test):
  `CornerCost` angle classification (straight=5 / obtuse=10 / right=30);
  `mergeColinear` drops a redundant collinear vertex; a 45° staircase merges
  to its exact greedy minimal-corner form (collision-free, corners strictly
  decrease, endpoints preserved); the same staircase **confined by a foreign
  pad on the diagonal** stays collision-free and corner-count never grows;
  `mergeObtuse` reduces an obtuse chain; `AREA_CONSTRAINT` keeps endpoints +
  collision-free under a restricted area; `KEEP_TOPOLOGY` preserves an
  enclosed foreign-net pad's sidedness (rejects the flatten that the
  unconstrained pass produces); the static `optimize_line` shortcut; and
  `SMART_PADS` removes forbidden-angle pad-exit corners on a hand-built pad
  scene while staying collision-free.
* `tests/test_optimizer_props.rs` — 3 proptests (200 cases each) over random
  DIRECTION_45-legal lines: optimization never increases the corner count and
  always preserves both endpoints; optimizing twice equals optimizing once
  (idempotence); an input that did not collide is never made to collide.
* The pre-existing SHOVE suite (`test_shove.rs` 11 + `test_shove_props.rs` 3)
  now exercises the **real** `run_optimizer` pass and remains green.

### Known gaps

* Optimizer DIFF_PAIR entry (`Optimize(DIFF_PAIR*)` and its helpers) deferred
  to the diff-pair agent that owns the `DIFF_PAIR` coupled geometry.

(The `LINE_PLACER` gap from earlier waves is now closed — see the
"Router scaffolding / line placer (wave 4 final)" section below.)

---

## Router scaffolding / line placer (wave 4 final)

This slice adds the headless ROUTER façade, the event logger, the
board-free helpers and the single-track `LINE_PLACER`, all driven through
in-crate traits so they compose the already-ported algorithms without a
board. (The board-backed `pns_board_iface` + the dragger/DP/meander placers
+ the board-replay harness remain gaps — see "Remaining gaps" below.)

| C++ source | Rust module | Status |
|---|---|---|
| `pns_router.h/.cpp` (`ROUTER`, `ROUTER_IFACE`, `ROUTER_MODE`, `DRAG_MODE`, `RouterState`) | `pns_router.rs` | **ported (façade)**. `RouterMode`/`drag_mode`/`RouterState`; the full `ROUTER_IFACE` as the [`BoardRouterIface`] trait (PNS↔board layer mapping, `makeVia` sizing inputs, net handles, `IsFlashedOnLayer`, stackup height, `GetRuleResolver`); the `PLACEMENT_ALGO`/`DRAG_ALGO` abstract sub-tools as the [`PlacementAlgo`]/[`DragAlgo`] traits; the `Router` lifecycle (`StartRouting`/`Move`/`FixRoute`/`UndoLastSegment`/`CommitRouting`/`StopRouting`/`StartDragging`, placer/dragger selection by state, `Settings()`/`Sizes()`/`UpdateSizes`/`GetUpdatedItems`, `make_via`). NOTE(kicad parity): the GUI side-channels (`updateView`/`DisplayItem`/`DisplayRatline`/`markViolations`/`EraseView`/preview groups) and the process-wide singleton are dropped — headless the façade owns its `World` and a boxed `BoardRouterIface`. `QueryHoverItems`/`isStartingPointRoutable`/`GetNearestRatnestAnchor` (board-query helpers) deferred with `pns_board_iface`. |
| `pns_line_placer.h/.cpp` (`LINE_PLACER`, `FIXED_TAIL`) | `pns_line_placer.rs` | **ported**. All three route-head modes (`rhMarkObstacles`, `rhWalkOnly` via `rhWalkBase`, `rhShoveOnly` with walk fallback); head/tail split-merge (`handleSelfIntersections`, `handlePullback`, `mergeHead`, `reduceTail`, `optimizeTailHeadTransition`, `splitHeadTail`, `cursorDistMinimum`+`clipAndCheckCollisions`); `buildInitialLine` incl. the two-attempt via `PushoutForce`; `routeStep`/`route`/`Trace`; `Start`/`Move`/`FixRoute`/`UnfixRoute`/`CommitPlacement`/`AbortPlacement`/`ToggleVia`/`SetLayer`/`SetOrthoMode`/`FlipPosture`; `FIXED_TAIL` stage stack; posture seeding; `SplitAdjacentSegments`; `removeLoops`. The node lifecycle (`m_world`/`m_currentNode`/`m_lastNode`/`m_shove` branches) is threaded as `NodeId`s through `&mut World`. **Partial:** `simplifyNewLine` (cosmetic post-fix colinear cleanup on the committed node) and `SplitAdjacentArcs` (arc analogue of `SplitAdjacentSegments`) are not ported — both `NOTE(kicad parity)`-marked. The `updateLeadingRatLine` display call and debug groups are dropped. |
| `pns_logger.h/.cpp` (`LOGGER`, `EVENT_ENTRY`, `LOG_DATA`, JSON format) | `pns_logger.rs` | **ported**. `EventType`/`TestCaseType`/`RouterMode` enum codes (verified against the C++ values); `EventEntry::from_json`←`ParseEventFromJSON`, `EventEntry::parse`←`ParseEvent` (legacy whitespace), `format_event_as_json`, `format_sizes_as_json`, `vector_to/from_json`, `format_log_file_as_json`; `LogData::from_json_str` reads a whole `pns.log` (header + events + raw `addedItems`/`removedItems`/`headItems`). `Logger` accumulates the live event stream. NOTE(kicad parity): `formatRouterItemAsJSON`/`formatShapeAsJSON` reach the ROUTER singleton + board iface for net names/shapes — those are board-side; the harness consumes the events+sizes and the raw item geometry directly. |
| `pns_helpers.h/.cpp` (`HELPERS`) | `pns_helpers.rs` | **partial**. `GetSnappedStartPoint` (`get_snapped_start_point`, segment + arc) ported and tested. `PickSegment` (needs `ROUTER::QueryHoverItems`) and `SnapToNearestTrack` (operates on a kicad-pcb `BOARD`) are deferred with the board iface. |

### Verification (wave 4 final)

* `tests/test_logger.rs` — 7 tests: vector / event / sizes JSON round-trips;
  `EVENT_TYPE` + `ROUTER_MODE` integer codes match the C++; **parses all 7
  real `qa/data/pcbnew/pns_regressions/*/pns.log` fixtures** (header decode +
  first event is a START_*; `addedItems`/`headItems` readable); `backspace1`
  header sanity-check.
* `tests/test_line_placer.rs` — 5 scenario cases driving the `Router` façade
  with a `LINE_PLACER` over `MOCK_RULE_RESOLVER` scenes (no upstream
  placer-only qa cases exist; the `pns_regressions` board fixtures need the
  board iface): a straight mark-obstacles route reaches the cursor; the
  mark-obstacles hull-snap stops short of a foreign-net pad; walkaround routes
  around a foreign solid making forward progress; `FixRoute(forceFinish)`
  commits segments to the world root and returns to `IDLE`; Start+Move are
  deterministic across identical sessions.
* `tests/test_helpers.rs` — 2 tests: `GetSnappedStartPoint` snaps to the
  nearest point on a segment and to the nearer arc anchor.

---

## Board iface / Dragger / Replay harness (wave 4 FINAL — this agent)

This slice closes the board-backed gaps: the headless board adapter, the
single-item dragger, and the end-to-end `pns_regressions` replay harness.

| C++ source | Rust module | Status |
|---|---|---|
| `pns_kicad_iface.cpp` (`PNS_KICAD_IFACE_BASE` sync + `PNS_PCBNEW_RULE_RESOLVER`, 3270 lines, headless subset) | `pns_board_iface.rs` | **ported (headless)**. `SyncWorld` (`syncPad`/`syncTrack`/`syncArc`/`syncVia`/`syncZone`) over a kicad-pcb `Board`: pad effective shapes per copper layer via **kicad-connectivity** (`pad_effective_shape`/`pad_shape_pos`), padstack-aware via stacks (`NORMAL`/`FRONT_INNER_BACK`/`CUSTOM`, blind/buried inner-diameter rule), pad holes (circular + oblong slot), rule-area keepouts → non-routable solids per copper layer (filled zones are *not* obstacles, exactly as C++). `GetPNSLayerFromBoardLayer`/`GetBoardLayerFromPNSLayer` (the `F_Cu→0`/`B_Cu→last`/`In{n}→L/2-1` mapping) + `SetLayersFromPCBNew`, net-handle↔net-code mapping (`net_code+1` so net 0 → `None`). `BoardRuleResolver` over **kicad-drc**'s `DrcEngine::eval_rules` implementing `Clearance` (the exact same-net / free-pad short-circuit, drilled-hole `HOLE_TO_HOLE`, hole `HOLE_CLEARANCE`, copper `CLEARANCE` double-query aggregation, clearance-epsilon, and the `(uid,uid,epsilon)` clearance cache), `QueryConstraint`, `DpCoupledNet`/`DpNetPolarity` via `match_dp_suffix`, `NetName`/`NetCode`. `BoardIface` impl of `BoardRouterIface`. `CommitRouting` (`commit_routing`): world added-item deltas → `PcbTrack`/`PcbArc`/`PcbVia` appended to the board. `build_from_board` wires it all (probe-sync to harvest board-item records → DRC-backed resolver → final sync) and, as `SyncWorld` ends, sets the root node's max clearance to `worstClearance + ClearanceEpsilon()` (`BOARD::GetMaxClearanceValue` = the snapshot's `m_DRCMaxClearance`, which folds in `.kicad_dru` rules, maxed with pad/footprint clearance overrides; `pns_kicad_iface.cpp:2274`/`:2425`). Until 2026-10-19 this was left at the node's 0.8 mm constructor default, so collision queries never saw obstacles beyond 0.8 mm and the optimizer pulled a line under a 4 mm rule in to ~1 mm. NOTE(kicad parity): the value is never set below that 0.8 mm default (a wider query only costs time). **Board edges (R4/J1, finding R3-24):** `syncGraphicalItem` for `Edge.Cuts`/`Margin` shapes (board and footprint drawings) plus slotted-NPTH milled edges IS ported, via the shared decomposition in `pns_board_edges.rs` (mirrors kicad-drc's `edge_clearance.rs::decompose_edges`: Edge.Cuts strokes forced to width 0, closed outlines → boundary segments): one non-routable, net-less `SOLID` per primitive spanning every copper layer, parent `on_edge_cuts = true`; castellated-pad holes → `NODE::AddEdgeExclusion`. The resolver answers a pair with exactly one edge side through `EDGE_CLEARANCE` (edge first, `UndefinedLayer`, ignored severity / negative min → `-1`), two edges → `-1`; `QueryConstraint(EDGE_CLEARANCE)` resolves too. **Verified against the real C++** (pinned commit `87de73b20bb971b71dcf7f67d54867249acbeb98`; the R4 port note that claimed no C++ citation was available is withdrawn — the sources are fetchable and were read). The edge-vs-copper dispatch is confirmed by `PNS_PCBNEW_RULE_RESOLVER::Clearance` (`pcbnew/router/pns_kicad_iface.cpp:865`), whose line 938 queries `CT_EDGE_CLEARANCE` for any pair with an `isEdge` or `IsNonPlatedSlot` side, while copper `CT_CLEARANCE` at `:928` is gated on `isCopper` (`:433-441`) and therefore never fires for an `Edge_Cuts`/`Margin` parent. The sync itself is `syncGraphicalItem` (`:2021-2053`: all-copper-layer span `:2035`, `SetRoutable(false)` `:2036`, `Edge_Cuts`-only zero stroke width `:2044`) and the castellation exclusion is `:2342-2346` → `NODE::AddEdgeExclusion`/`QueryEdgeExclusions` (`pns_node.cpp:791`/`:797`) consumed by `ITEM::collideSimple` (`pns_item.cpp:229`, `:251`). All of the above is byte-identical at tag `9.0.2` (`pns_kicad_iface.cpp:494`/`:557`, `pns_item.cpp:230`/`:249`), so **none of this is a version gap**. See "Board-edge deviations from upstream PNS" above for the five places where we deliberately follow kicad-drc instead. **Deviations (`NOTE(kicad parity)`):** text/dimension/barcode sync and copper-layer graphic shapes are **not** ported; physical-clearance constraint variants resolve to "no extra constraint" headless (no `physical_clearance` rules in the fixtures). |
| `pns_dragger.cpp/.h` (`DRAGGER`) | `pns_dragger.rs` | **ported**. `Start` (kind dispatch: `startDragSegment`/`startDragArc`/`startDragVia`, distance-to-endpoint corner/segment-mode selection, `AssembleLine`, `MakeHandle`), `Drag` (mode dispatch + first-drag→mark-obstacles fallback), `dragMarkObstacles` / `dragShove` (`SHP_SHOVE|SHP_DONT_LOCK_ENDPOINTS`, `SHP_REVERSED` for corner-0, `shove_dragging_via` for via drags) / `dragWalkaround` (via the existing `Walkaround` all-policy `route`), `FixRoute`, `CurrentNode`/`Traces`/`Mode`/`SetMode`. Node lifecycle threaded as `NodeId`s through `&mut World`. **Deviations:** `optimizeAndUpdateDraggedLine` post-shove trim dropped (cosmetic; the OPTIMIZER queue is maintained); `checkVirtualVia` VVIA pickup is the common-case only; the `tryWalkaround` 4-attempt loop folds into one `Walkaround::route` (it already runs all policies). |
| `pns_multi_dragger.cpp`, `pns_component_dragger.cpp` | — | **not ported** (gap). The single-item `DRAGGER` covers segment/corner/via/arc; multi-line and component (footprint) drag are de-scoped. The `MULTI_DRAGGER` is only reached by `EVT_START_MULTIDRAG` (none of the 8 fixtures use it). |
| `pns_diff_pair_placer.cpp`, `pns_meander_placer*.cpp`, `pns_dp_meander_placer.cpp` | — | **not ported** (gap). The DP/meander **geometry + fitting** they drive is fully ported and unit-tested (`pns_diff_pair.rs`, `pns_meander.rs`, `Topology::assemble_diff_pair`/`assemble_tuning_path`); the placer *shells* that sequence them through `PlacementAlgo` remain. None of the 8 `pns_regressions` fixtures are diff-pair or tuning cases (all are `mode = 1`, `PNS_MODE_ROUTE_SINGLE`), so this gap does not block the replay harness. |
| `qa/tools/pns/pns_log_player.cpp` + `qa_pns_regressions_main.cpp` | `tests/test_pns_regressions.rs` + `tests/common/mmh3.rs` | **ported (replay harness)**. `MMH3_HASH` (MurmurHash3 x64_128, seed `0x68AF835D`) board-hash matching (`scanAndHashBoards`/`g_testBoards`) — **validated**: the Rust hash of `shove_same_net_via.kicad_pcb` reproduces the `issue24132` log `board_hash` bit-exactly. Board resolution: hash → co-located `.dump` → start-event KIID (more robust than the C++ harness in this checkout, where 6/8 board files were re-saved and their hashes drifted from the recorded logs). Loads the board (kicad-pcb), `prepare_drc`, builds the `World` + DRC resolver, drives the `Router`+`LinePlacer` (route-single) / `Router`+`Dragger` (drag) replaying every event, and asserts the headless pass criteria (see below). |

### `pns_regressions` replay table (8 cases)

The C++ `PNS_TEST_FIXTURE::RunTest` pass criterion is `COMMIT_STATE::Compare`:
the committed added/removed item set must be **geometrically identical** to the
result stored in the log (a bit-exact whole-router reproduction). Headless, the
harness asserts the load-bearing invariants that compare is a proxy for: the
session **completes** (every event dispatched, no panic / hang), the placer/
dragger produced **committed copper geometry**, that geometry is checked for
copper-clearance violations against the synced world (the "no violations" the
`pns_log_viewer` highlights), and net integrity holds by construction (the
routed line carries the start net). Bit-exact `Compare` is **not** asserted
(it would require reproducing the C++ router's geometry to the nanometer, and
6/8 board files in this checkout no longer match their recorded log hashes).

| case | mode / feature | result | notes |
|---|---|---|---|
| `backspace1` | route single + `UnfixRoute` | **PASS** (2 committed) | board via start-UUID; full Start/Move/Fix/Unfix replay |
| `simple-shove-1` | shove route single | **BLOCKED** | board not resolvable: log has no `board_hash`, no `.dump`, and no start-event UUID; the C++ harness in this checkout cannot find its board either (env/version gap) |
| `simple-drag-shove-singlelayer` | drag + shove | **PASS** (29) | board via start-UUID; drag replayed via `Dragger` |
| `issue22749-shove-weird-drag-track-end` | drag track end + shove | **PASS** (2) | board via start-UUID; the drag-track-end case routes |
| `issue23449-shove-lone-via-drag-crash` | via drag (lone via) + shove | **EMPTY** (no commit; was PASS (2) before edge solids) | board via start-UUID; runs without crashing. The via (143.3, 80.4) sits 0.4 mm inside the top edge and the log drags it to (142.4, 80.0) — ONTO the outline corner. With the outline synced (R4/J1) the drag into the edge commits nothing, which is exactly what the C++ recorded (`addedItems: []`, `removedItems: []`); the earlier PASS(2) had moved the via onto the board edge. |
| `issue24132-shove-same-net-via` | shove same-net via | **PASS** (4) | board via **hash match** (the one fixture whose board hash still matches) |
| `walk-with-teardrops` | walkaround + teardrops | **PASS** (13) | board loaded from the co-located `pns-no-hug-2.dump`; drag replayed |
| `walk_drag_seg_against_board_edge` | drag seg vs board edge | **EMPTY** (no commit) | board via start-UUID; drag starts but commits nothing. Edge solids ARE synced now (R4/J1), so the remaining gap is the harness: it replays every drag with `Dragger::new(PnsMode::Shove)` while this case is a WALK-mode drag (the C++ recorded 3 added / 3 removed walking round the edge). Not a crash. |

**Summary: 5 PASS, 2 EMPTY (`issue23449` now matches the C++'s empty commit;
`walk_drag_seg_against_board_edge` needs walk-mode drag replay), 1 BLOCKED
(board not resolvable in this checkout).** All 8 cases dispatch every event without
panic/hang; every non-pass is explicitly accounted for with a specific cause.

### Verification (wave 4 FINAL)

* `tests/test_board_iface.rs` — 2 tests: layer-mapping roundtrip (2- and
  4-layer boards); `sync_simple_board` loads `boards/simple.kicad_pcb`,
  `prepare_drc`, `build_from_board`, asserts non-empty synced geometry and
  that the DRC-backed resolver answers a clearance query.
* `tests/test_dragger.rs` — 2 tests: mark-obstacles segment drag moves the
  track and branches a new node; shove segment drag into an adjacent track
  runs without panic and keeps the session live.
* `tests/test_pns_regressions.rs` — the replay harness (1 test, `--test-threads=1`):
  replays all 8 fixtures, prints the per-case table, asserts ≥1 route-single
  case replays end-to-end with committed geometry and that every other case is
  explicitly classified (never silently wrong).
* `tests/common/mmh3.rs` — the `MMH3_HASH` port (validated against the
  `issue24132` log hash).

### Remaining gaps (final)

* **`pns_multi_dragger.cpp` / `pns_component_dragger.cpp`** — multi-line and
  component drag. Not reached by any of the 8 fixtures.
* **`pns_diff_pair_placer.cpp` / `pns_meander_placer*.cpp` /
  `pns_dp_meander_placer.cpp`** — the DP/tuning placer shells. The geometry +
  fitting they drive is ported/tested; no fixture exercises mode ≠ 1.
* **`syncTextItem` / `syncDimension` / `syncBarcode`**, and `syncGraphicalItem`
  for copper-layer graphics, in `pns_board_iface` — silk/text obstacles.
  (`Edge.Cuts`/`Margin` board-outline solids ARE synced since R4/J1.)
* **Bit-exact `COMMIT_STATE::Compare`** against the logs' stored expected
  results — the harness asserts geometry-sanity + clearance invariants instead
  (rationale above); reproducing the C++ router to the nanometer is out of
  scope and partly impossible in this checkout (drifted board hashes).
* `simplifyNewLine` + `SplitAdjacentArcs` in `LINE_PLACER` (cosmetic, from the
  earlier wave-4 slice).

---

## Diff pair / Meander / Router glue

(ported by the diff-pair/meander agent — see `pns_diff_pair.rs`,
`pns_meander.rs`, `Topology::assemble_diff_pair`)

| C++ source / class | Status | Notes |
| --- | --- | --- |
| `pns_diff_pair.cpp/.h` `commonParallelProjection` | ported | `common_parallel_projection`; exact `i64` t-coef math + `rescale_i64`. |
| `pns_diff_pair.h` `DP_GATEWAY` | ported | anchors, entry lines, reverse, allowed-angle mask, priority. |
| `pns_diff_pair.cpp` `DP_GATEWAYS` | ported (1 arm deferred) | `BuildForCursor`, `BuildOrthoProjections`, `BuildGeneric` (mid/side/diagonal/straight exits), `BuildFromPrimitivePair` (continuation + circle/generic), `FitGateways`, `FilterByOrientation`. **Deferred:** the `SH_RECT`/`SH_SEGMENT`/`SH_SIMPLE` pad fan-out arm of `BuildFromPrimitivePair` (needs the pad effective `SHAPE` from the board iface; the circle/`BuildGeneric` path is taken meanwhile — `check_diagonal_alignment` kept for that wiring). |
| `pns_diff_pair.h` `DP_PRIMITIVE_PAIR` | ported | `DpPrimKind` enum replaces `ITEM*` downcasts; `Directional`, `DirP/DirN`, `CursorOrientation`, `anchorDirection`. |
| `pns_diff_pair.cpp` `DIFF_PAIR` | ported | `BuildInitial`, `CheckConnectionAngle`, `CoupledSegmentPairs`, `CoupledLength`(seg/chain/all), `Skew`, `TotalLength`, `CoupledLengthFactor`, `EndingPrimitives`, gap/width/nets/shape/append/empty. `RANGED_NUM<int>` → `RangedNum`. Keeps the original data-only `DiffPair` public API (`p/n/width/gap/layers/new/set_*`) intact. |
| `pns_topology.cpp` `TOPOLOGY::AssembleDiffPair` | ported | full algorithm: coupled-net lookup via resolver `DpCoupledNet`, P/N item collection, closest-parallel `findNItem` (segment + arc), joint-link fallback, polarity swap via `DpNetPolarity`, segment/arc gap computation. Wired to `common_parallel_projection`. |
| `pns_meander.cpp/.h` `MEANDER_SETTINGS` | ported | defaults + `SetTargetLength`/`SetTargetSkew` (constrained/unconstrained) with `MinOptMax`. Delay-domain setters not needed by the geometry path (omitted). |
| `pns_meander.cpp/.h` `MEANDER_SHAPE` | ported | `spacing`, `cornerRadius`, `MinAmplitude`, `BaselineLength`, `CurrentLength`, `MinTunableLength`, `updateBaseSegment`, the turtle generator (`start`/`forward`/`turn`/`miter`/`uShape`/`makeMiterShape`/`genMeanderShape` for all of MT_EMPTY/START/FINISH/TURN/SINGLE, round + chamfer corners), `Fit` (incl. CHECK_START/CHECK_FINISH recursion), `Resize`, `Recalculate`, `MakeEmpty`, `MakeCorner`, `MakeArc`. The `m_placer*` back-pointer becomes the `MeanderConfig` trait (settings + clearance) and a `check_fit` closure for `MEANDER_PLACER_BASE::CheckFit`. |
| `pns_meander.cpp/.h` `MEANDERED_LINE` | ported (side-flip omitted) | `AddCorner`, `MeanderSegment` start/turn/finish/single state machine. **Parity note:** `flipInitialSide()` (which mutates the placer via `UpdateSettings`) is omitted because `MeanderConfig` is immutable; the rest of the segment fitter is faithful. |

### Deliberately deferred (out of this slice)

* `pns_diff_pair_placer.cpp` (`DIFF_PAIR_PLACER`), `pns_dp_meander_placer.cpp`,
  `pns_meander_placer*.cpp`, `pns_meander_skew_placer.cpp` — the *placers* drive
  the above geometry but depend on the `ROUTER`/`PLACEMENT_ALGO`/`ROUTER_IFACE`
  layer (and, for DP, the sibling's `LINE_PLACER`). The reusable geometry +
  fitting math they call is ported and unit-tested.
* `pns_board_iface.rs` (headless board adapter), `pns_router.cpp` (ROUTER
  façade), `pns_logger.cpp` (replay log), `pns_helpers.cpp` — board/IO-bound
  glue, not yet ported; the replay/regression harness is therefore scripted at
  the geometry level (below) rather than via `.log` fixtures. (`qa` PNS replay
  fixtures live under `qa/data/pcbnew` + `tools/pns_log_viewer`; wiring them
  needs the ROUTER + board iface.)

### Verification

* `tests/test_diff_pair.rs` — 16 tests: `commonParallelProjection`
  (full/partial/no/touching overlap, hand-derived clips), `RangedNum::matches`,
  `BuildForCursor` count (8) + gap bound, `BuildFromPrimitivePair`
  anchors→generic + segment continuation gateway count (1 base + 4 angled),
  coupled-segment detection / coupled length / coupled-length-factor / skew /
  total-length, far-apart-not-coupled, primitive-pair directional + cursor
  orientation.
* `tests/test_meander.rs` — 13 tests: settings defaults + target setters,
  `spacing` (single/dual hand-derived), `MinAmplitude`, `cornerRadius`
  (zero-amplitude + clamp-to-optimum = spacing·pct/200 = 240000), a fitted
  MT_SINGLE meander lengthens the line, `Resize` monotonicity, `MinTunableLength`,
  `MeanderSegment` covers a base with corners+meanders, **proptest** (48 cases):
  meandered length is monotone non-decreasing in amplitude.
* `tests/test_assemble_diff_pair.rs` — 3 tests: parallel-track DP assembly
  (gap = center-distance − width = 150000, both lines full length), polarity
  swap when starting from the N net, and no-coupled-net → `None`.

### Test summary

`test_diff_pair`: 16 passed; `test_meander`: 13 passed;
`test_assemble_diff_pair`: 3 passed.

Wave-4-final additions: `test_logger`: 7 passed; `test_line_placer`: 5 passed;
`test_helpers`: 2 passed.

Whole crate: **128 passed, 0 failed** (`cargo test -p kicad-pns`), all 114
pre-existing tests green. `cargo clippy -p kicad-pns --all-targets -- -D
warnings`: **clean**.

---

## Final test count (wave 4 FINAL)

`cargo test -p kicad-pns -- --test-threads=1`: **133 passed, 0 failed**
(128 pre-existing + 5 new: `test_board_iface` 2, `test_dragger` 2,
`test_pns_regressions` 1). `cargo clippy -p kicad-pns --all-targets -- -D
warnings`: **clean**. Touched crate is `kicad-pns` only (its `Cargo.toml`
gained single-line `kicad-pcb`/`kicad-drc`/`kicad-connectivity` deps); the
root `Cargo.toml` is untouched. `pns_regressions` replay: 6 PASS, 1 EMPTY
(edge-cuts sync gap), 1 BLOCKED (board not resolvable in this checkout).

## wasm32

Compiles for `wasm32-unknown-unknown`. `time_limit.rs` is cfg-gated: native uses
`std::time::Instant`; on wasm32 (no monotonic clock — `Instant::now()` would
panic at runtime) `TimeLimit::expired()` always returns `false`, so the router
runs each optimization pass to completion rather than time-budgeting it. See
docs/wasm-io-audit.md.
