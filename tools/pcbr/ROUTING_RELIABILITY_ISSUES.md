# pcbr routing-reliability issues (blocking autonomous routing)

Status: bug spec / fix-direction proposal (not implemented). Authored 2026-07-03
after the rvE→rvI trail-cam routing campaign. These are the pcbr issues that
**materially cost autonomous agents time and reliability** — distinct from the
many small ergonomic gaps already catalogued in the `section_*` ignored tests and
the `pcbr-routing-gaps` memory. Each cost real budget in a routing run; the rvI
from-scratch placement run in particular spent the majority of its ~150-tool-use
budget fighting #1 and #2 rather than routing (only 4 `route` + 2 `autoroute`
calls got made before it ran out — it reached 82/101).

Follow-real-KiCad applies: fixes should mirror how KiCad's router + zones behave
(C++ at /root/workspace/kicad), not invent bespoke semantics.

---

## Issue 1 — Filled pours statically block routing ("fill boxes pads in")

**Symptom.** Once a zone is `fill`ed, its `filled_polygon` copper becomes a hard
obstacle to the router. A pad that the pour surrounds can no longer be routed
to/from (the track can't get out through the pour), and routing any *different*-net
track through a poured region fails on clearance. The agent's only escape today is
to **manually strip `filled_polygon` blocks out of the board file**, route, then
re-`fill`.

**Evidence.**
- rvI: **~27 manual `filled_polygon` strip/edit operations** in one run. Agent
  report verbatim: *"`route` refuses same-net pads and filled pours box pads in —
  together these made pour-based +3V3 distribution very painful. Fix: unfill (I had
  to strip `filled_polygon` blocks from the board file), route, refill."*
- rvG/rvH: both adopted a "route-all, fill-last" discipline specifically to avoid
  this; when they filled early to check DRC, later nets got boxed.
- Already known as the "fill-before-drc" hazard in `pcbr-routing-gaps`.

**Root cause (hypothesis).** pcbr's `fill` writes **static** `filled_polygon`
copper, and the PNS router then loads it as ordinary existing copper / obstacle.
KiCad zones are **dynamic**: after any edit the zone's filled area is regenerated
to knock out around the new track (with clearance), so a track routes freely and
the pour yields around it; and a pad sitting in a same-net pour is *already
connected by the pour* (connectivity flows through zone fill), so you never needed
to route to it. pcbr has neither behaviour — the stale fill just sits there as an
obstacle, and connectivity does not flow through the pour.

**Agent impact.** Biggest single time sink in the rvI run; forces a fragile
route-order discipline and hand-editing of the board file (exactly the by-hand
surgery the state/zone tooling was meant to end).

**Fix directions (cheapest → most faithful).**
1. **`pcbr unfill [--net N] [--layer L]`** — a first-class inverse of `fill` (drop
   the `filled_polygon` blocks, keep the zone outlines), so agents stop hand-editing
   the board. Pair with the documented **route-all → fill-last** workflow. Cheap,
   removes the 27-hand-strips failure immediately.
2. **Connectivity-through-zones** — count a pad/track connected via a same-net
   filled pour as *connected* in `status`/`netcheck`/`islands` and to the router, so
   the agent doesn't try to route pads the pour already joins. This is the
   KiCad-faithful connectivity model (`CN_CONNECTIVITY_ALGO` already treats zone
   fill as connective — see the island work in `connectivity_algo.rs`). The
   `islands` command already clusters through fill; extend the same to the
   routing/route-target path.
3. **Dynamic re-pour after routing** (full KiCad model) — after a committed route,
   re-fill the affected zone so the pour knocks out around the new track. Correct but
   expensive; do #1 + #2 first.

---

## Issue 2 — The router (PNS) is non-deterministic for identical input

**Symptom.** The same `route` call on the same board produces **different copper
run-to-run** — sometimes a clean short path, sometimes a wild detour. `--waypoints`
and `--via2-at` make it worse, inducing enormous loops.

**Evidence.**
- rvI: *"identical `route` calls gave 35 mm one run and 144 mm the next."* Observed
  committed detours of **144 / 213 / 224 / 225 / 250 / 253 / 265 mm** on nets whose
  direct path is ~10–30 mm (a 10–25× blow-up).
- The `greedy_loop_forms_persistent_copper` unit test was **33% flaky** (4/6) until
  I rewrote it to assert a per-route invariant instead of a specific outcome — the
  flakiness was traced to PNS shove non-determinism, not the assertion.
- `section_01` ignored test §1.4: *"route outcome depends on pad order (A→B !=
  B→A)"* — the asymmetric symptom of the same non-determinism.

**Root cause (hypothesis).** Order-dependent iteration inside the PNS shove/walk —
almost certainly a `HashMap`/`HashSet` whose iteration order feeds the search
frontier or the obstacle set, or an unstable tie-break in the shove heuristic. KiCad's
PNS is deterministic for a fixed board + settings; pcbr diverges. (Note: the *zone
filler* was verified byte-deterministic this session — 5 identical fills — so this is
specifically the **router**, not fill.)

**Agent impact.** Agents cannot trust a single `route` call: they must verify by
routed-count (not the `completed` flag), freeze aggressively after every net, and
retry. Recipes built on `--via-at`/`--via2-at`/`--waypoints` are fragile because the
same command yields different geometry. This multiplies the tool-call cost of every
hard net.

**Fix directions.**
1. Audit the PNS search + shove for `HashMap`/`HashSet` iteration that affects
   ordering; replace with `BTreeMap`/sorted iteration or an explicit canonical sort of
   the frontier/obstacle lists. Same for any tie-break in cost comparison (add a stable
   secondary key).
2. Make A→B and B→A canonical (sort the endpoint pair before search) so §1.4 goes away.
3. Add a determinism test: route the same net N× in-process, assert identical committed
   geometry (the analogue of the fill determinism check).

---

## Issue 3 — `route` targets nearest net-copper and mislabels non-connection

**Symptom.** Routing to a pad on a **multi-pad net that already carries copper**
frequently (a) *wanders* — PNS heads for the nearest same-net copper rather than the
requested pad, producing long detours — or (b) returns `COMMITTED_NOT_CONNECTED`
even when the pads are geometrically adjacent, and it is **direction-sensitive**
(A→B fails, B→A succeeds). Worse, the outcome is sometimes **mislabelled as
success** (`copper_added: true` / `completed: true`) while the target pad is not
actually connected.

**Evidence.**
- rvH: *"`COMMITTED_NOT_CONNECTED` routing *into* a boxed pad, but routing *from* the
  big pad *to* it succeeds (direction-sensitive)."*
- rvG: *"`route` wanders (ignores waypoints, 100 mm paths, big shoves) when
  connecting a pad on a multi-pad net that already has copper — it targets nearest
  net-copper. Workaround: route the hard edge when *both* endpoints are isolated."*
- rvI: 2 `COMMITTED_NOT_CONNECTED` even after the placement was clean.
- `section_01` §1.1 (ignored): *"committed_not_connected reports `copper_added:true`
  but persists nothing"*; `section_02` §2.5: *"autoroute commits vias on a FAILED
  (committed_not_connected) row + mislabels it."* (The autoroute per-route
  `verify_connectivity` path was fixed this session; the standalone `route`
  labelling still has this.)

**Root cause (hypothesis).** PNS targets "nearest item on the net" (net-code goal),
not the specific requested pad, so once a net has copper the goal is satisfied by
touching that copper — which may leave the actual pad stranded and produces the
detour-to-existing-copper behaviour. The success flag is derived from
"copper committed / goal reached," not from an independent check that the *requested
pad* joined the net.

**Agent impact.** Forces the agent to route every hard net **while both endpoints are
still isolated** (before any other copper exists on the net), which over-constrains
routing order and makes all late-stage work — distribution nets, GND stitch, adding a
leg to an existing net — unreliable. Combined with Issue 1, this is why the *last*
15% of any board (distribution + stitching) is where runs stall or give up.

**Fix directions.**
1. Target the **specific requested pad** (or, if targeting nearest net-copper by
   design, additionally verify the requested pad ends in the net's cluster and report
   honestly). The autoroute path already does a per-route connectivity verify
   (`verify_connectivity: true`) — route the standalone `route` through the same check.
2. Honest labelling: `COMMITTED_NOT_CONNECTED` must never report `copper_added:true`/
   `completed:true`; the row is a failure and must roll its copper back (mirror the
   §2.5 autoroute fix).
3. Make it direction-symmetric (ties to Issue 2's endpoint canonicalisation).

---

## Priority

1. **Issue 1, part 1 (`unfill` + route-all/fill-last)** — smallest change, removes the
   single biggest observed time sink (27 hand-strips), no algorithm risk.
2. **Issue 2 (router determinism)** — highest *reliability* leverage; makes every
   recipe reproducible and unblocks trustable `--via-at` recipes.
3. **Issue 3 (target the pad + honest labelling)** — unblocks late-stage / add-to-
   existing-net routing, where runs currently stall.
4. **Issue 1, parts 2–3 (connectivity-through-zones, dynamic re-pour)** — the deeper
   KiCad-faithful fixes; do after the above.

All four are routing-*reliability* issues: none is a fundamental 2-layer limit (the
same board was routed to 101/101 clean on 2 layers in rvE and rvG). They are why an
agent that *can* reach 101/101 sometimes doesn't.
