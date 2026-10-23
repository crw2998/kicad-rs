//! `conflicts` — the inter-net copper-collision check the fan-out merge step
//! gates on. A board is partitioned into spatial clusters, each routed in a
//! parallel subagent on its own board copy, and the results merged back; two
//! clusters can independently lay copper that overlaps or violates clearance
//! between DIFFERENT nets. This command reuses the SAME DRC the `drc` command
//! runs — `metrics::run_drc_result_selected`, threading the sibling
//! `.kicad_pro` net classes (without which it misses project-dependent
//! shorts/clearances) — restricted to the providers that can report a counted
//! type ([`CONFLICT_PROVIDERS`]), and FILTERS it to just those inter-net copper
//! collisions, never the silk/edge/courtyard/unconnected noise, so the
//! orchestrator (and `merge`'s `new_conflicts`) gets a single honest count.

use serde_json::{json, Value};

use kicad_pcb::board::Board;

use kicad_drc::run_all::{DrcProvider, DrcProviderSet};

use crate::load::load;
#[cfg(test)]
use crate::metrics::run_drc_with_project;
use crate::netclass::load_sibling_project;

/// The DRC settings keys that ARE a copper/hole collision (verified
/// empirically against a deliberately-shorted board, see the module test):
///
/// * `clearance` — two nets' copper closer than the clearance rule.
/// * `shorting_items` — two different nets electrically shorted (connectivity).
/// * `solder_mask_bridge` — "aperture bridges items with DIFFERENT nets"; this
///   is what overlapping copper actually trips on the harness's boards (their
///   mask follows copper at `pad_to_mask_clearance 0`), so it is the load-bearing
///   signal for a copper overlap, not mere silk/mask cosmetics.
/// * `hole_clearance` / `hole_to_hole` — two items' drilled holes closer than
///   the hole-clearance/hole-to-hole rule. The agents hit these as the SAME
///   physical collisions `drc` flags (a via dropped on another net's pad shorts
///   AND violates hole clearance), so `conflicts` MUST count them too — else
///   `drc` and `conflicts` report different totals for one board (§5.1). They
///   are genuine copper-stack collisions, not cosmetics.
///
/// Deliberately EXCLUDES silk (`silk_*`), board-edge (`*_edge_clearance`),
/// courtyard (`courtyards_overlap`), and the `unconnected_items` family — those
/// are not copper collisions (and `run_drc` already routes unconnected into a
/// separate bucket, so it never reaches `.violations` anyway). `holes_co_located`
/// (an exact-duplicate-drill WARNING, §5.6) is likewise excluded: it is a
/// duplicate-via manufacturing nit the `via` command now rejects at placement,
/// not an inter-item clearance collision.
const CONFLICT_KEYS: &[&str] = &[
    "clearance",
    "shorting_items",
    "solder_mask_bridge",
    "hole_clearance",
    "hole_to_hole",
    // H4 — two DIFFERENT-net tracks that literally CROSS on one layer are
    // reported by the DRC under their own code (`DRCE_TRACKS_CROSSING`, KiCad's
    // "Tracks crossing"), NOT as a clearance or shorting violation: the crossing
    // test short-circuits the pairwise clearance test for that pair. Leaving it
    // out meant `conflicts` could print 0 on a board where `drc` listed three
    // "Tracks crossing" ERRORS — a dead short that every guard built on this list
    // (`route`'s refusal, `via`'s refusal, `autoroute`'s per-connection back-out)
    // waved through. It is the most severe collision there is; it belongs here.
    "tracks_crossing",
];

/// Is this violation an inter-net copper collision (one of `CONFLICT_KEYS`)?
fn is_conflict(v: &kicad_drc::ResolvedViolation) -> bool {
    CONFLICT_KEYS.contains(&v.item.settings_key())
}

/// The DRC providers that can report a [`CONFLICT_KEYS`] type — `clearance`
/// (CLEARANCE, SHORTING_ITEMS, TRACKS_CROSSING, HOLE_CLEARANCE),
/// `physical_clearance` (CLEARANCE, HOLE_CLEARANCE), `hole_to_hole_clearance`
/// (DRILLED_HOLES_TOO_CLOSE = `hole_to_hole`) and `solder_mask_issues`
/// (SOLDERMASK_BRIDGE); no other provider reports any of those codes. The
/// conflict checks run only these: the DRC caps reports per CODE and runs the
/// selected providers in their usual order, so the counted violations —
/// type, severity, message, located items, rule, order and error-limit
/// truncation — are exactly those the full DRC reports
/// (`conflict_provider_selection_matches_full_drc`), without the rest of the
/// run (edge / sliver / disallow, the Tier A/B/C families with their inputs
/// — incl. the thermal-relief input — and connectivity).
const CONFLICT_PROVIDERS: DrcProviderSet = DrcProviderSet::only(&[
    DrcProvider::CopperClearance,
    DrcProvider::PhysicalClearance,
    DrcProvider::HoleToHole,
    DrcProvider::SolderMask,
]);

/// The board's inter-net copper collisions, in DRC report order: the
/// [`CONFLICT_PROVIDERS`] DRC run filtered to [`CONFLICT_KEYS`].
fn conflict_violations(board: &Board, project: Option<&Value>) -> Vec<kicad_drc::ResolvedViolation> {
    crate::metrics::run_drc_result_selected(board, None, project, false, CONFLICT_PROVIDERS)
        .violations
        .into_iter()
        .filter(is_conflict)
        .collect()
}

/// The board's inter-net copper-collision count — the metric `merge` reports as
/// `new_conflicts` and `conflicts` prints. Runs the shared DRC and keeps only
/// the copper-collision violation types.
///
/// `project` is the parsed sibling `.kicad_pro` (net classes). It MUST be
/// threaded: per-class clearance + shorting violations are project-dependent, so
/// running the DRC with `None` (the old bug) misses them — `conflicts` reported
/// 0 while `drc`, which threads the project, found 12 shorting_items on a real
/// board. Callers load it with `netclass::load_sibling_project(path)`. (Fab stays
/// `None`: a fab only tightens design-rule minimums, which `drc` likewise leaves
/// to an explicit `--fab`; the net-class rules are what `conflicts` was blind to.)
pub fn count_conflicts(board: &Board, project: Option<&Value>) -> usize {
    conflict_violations(board, project).len()
}

/// The board's inter-net conflict count AND its genuine-short subcount, measured
/// against a FRESHLY-REFILLED copy of the board so a stale copper pour can't
/// generate phantom collisions. `route`/`autoroute` lay copper without touching
/// zones, so the on-board pours are stale immediately after a route — counting
/// conflicts against them reports the new track "colliding" with pour copper that
/// a refill would have knocked out (the §2.1 backout bug: a clean route was rolled
/// back because the un-refilled GND pour read as a clearance violation). Refilling
/// a clone first makes the count reflect the real, post-fill situation the agent
/// (and `drc`) would see.
///
/// Returns `(total, shorts)`: `total` is every inter-net copper collision
/// (clearance + shorting + mask bridge); `shorts` is only the genuine ELECTRICAL
/// shorts (`shorting_items`). The autoroute backout uses `shorts` for `--clean`
/// (keep a route unless it electrically shorts another net) and `total` for the
/// default conservative pass (commit only DRC-clean copper).
/// H4 — no longer on any hot path: `autoroute` used to call this after EVERY
/// kept route (a whole-board clone + zone refill + full DRC, twice per edge on a
/// real board) and now uses the fast local [`ConflictDelta::measure`] instead. It
/// stays as the reference the fast guard is cross-validated against
/// (`fast_guard_matches_refilled_delta_on_small_fixtures`).
#[cfg(test)]
pub fn count_conflicts_refilled(board: &Board, project: Option<&Value>) -> (usize, usize) {
    let mut probe = board.clone();
    crate::fill::refill_zones(&mut probe, project, None);
    let mut total = 0usize;
    let mut shorts = 0usize;
    for v in run_drc_with_project(&probe, None, project, false) {
        if is_conflict(&v) {
            total += 1;
            if v.item.settings_key() == "shorting_items" {
                shorts += 1;
            }
        }
    }
    (total, shorts)
}

/// The conflict DELTA a single mutation (`route`, `via`) would cause, and the
/// new collisions themselves. `before`/`after` are the inter-net conflict counts
/// (and `shorts_*` the genuine-short subcounts) measured over the LOCAL
/// neighbourhood of the edit (see [`ConflictDelta::measure`]), NOT board totals —
/// which is why the reports expose only `added()` / `shorts_added()` and the
/// located `new_conflicts`, never the raw local counts.
///
/// It is deliberately a DELTA: a board may already carry conflicts (an earlier
/// deliberate edit, a half-finished merge), and an edit must not be refused for
/// problems it did not create. A mutation is refused only when it RAISES the
/// count. (Limitation, shared with autoroute: it compares counts, so an edit that
/// simultaneously removes one conflict and adds another nets to zero and passes.)
#[derive(Clone, Debug, PartialEq)]
pub struct ConflictDelta {
    pub before: usize,
    pub after: usize,
    pub shorts_before: usize,
    pub shorts_after: usize,
    /// The collisions present after the edit and not before (`conflicts --json`
    /// item shape: `{type, severity, message, at:[{what,x,y}]}`).
    pub new_conflicts: Vec<Value>,
}

impl ConflictDelta {
    /// Measure the conflict delta between `before` and `after`, which must differ
    /// only in `tracks` (what `route` and `via` change).
    ///
    /// FAST, LOCAL form of the refilled whole-board delta
    /// ([`ConflictDelta::measure_refilled`], which `autoroute` still runs per
    /// connection): the whole-board refill + DRC took ~30 s per pass on a real
    /// board, twice per edit. Every counted conflict type (`CONFLICT_KEYS`) is a
    /// PAIRWISE geometric test between two items within the rule distance, so the
    /// only pairs whose status an edit can change are those involving a changed
    /// track item. We therefore run the SAME DRC (same providers, same net-class
    /// resolution) on a small board holding only what could interact with the
    /// edit, before and after:
    ///
    /// * changed items = track items (segments/arcs/vias) added, removed or moved
    ///   (a PNS shove relocates neighbours; old and new positions both count);
    /// * kept: every track item and footprint (whole, so net-tie / mask-bridge
    ///   footprint rules still see all pads) whose conservative bbox comes within
    ///   [`interaction_margin`] of a changed item; all board drawings (copper
    ///   graphics, outline);
    /// * dropped: BOARD copper zones. The slow path refills them before counting,
    ///   and a refill knocks every pour back from other-net copper by its
    ///   clearance, so a refilled pour never collides with the new item — which
    ///   is exactly why a via of net X dropped in a pour of net Y is accepted.
    ///   Footprint-owned zones are kept as-is (the slow path does not refill
    ///   them either).
    ///
    /// Pairs not involving a changed item appear identically in both local
    /// boards and cancel in the delta. Known divergence: the DRC caps each code at
    /// 199 (clearance 499) reports; a whole board past that cap can hide a new
    /// violation from the slow count, the local count cannot.
    // Every production caller changes only tracks and uses `measure_tracks`;
    // the two-board form stays as the general entry the tests cross-validate.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn measure(before: &Board, after: &Board, project: Option<&Value>) -> ConflictDelta {
        ConflictDelta::measure_parts(
            (before, before.tracks.as_slice()),
            (after, after.tracks.as_slice()),
            project,
        )
    }

    /// [`ConflictDelta::measure`] for a mutation of `board`'s TRACKS only:
    /// `before`/`after` are the track lists of the two states, `board` supplies
    /// everything else (footprints, drawings, design settings). Identical to
    /// `measure` on two whole boards that share every non-track field — without
    /// the caller cloning the whole board (zone fills included) to build them.
    pub fn measure_tracks(
        board: &Board,
        before: &[kicad_pcb::board::TrackItem],
        after: &[kicad_pcb::board::TrackItem],
        project: Option<&Value>,
    ) -> ConflictDelta {
        ConflictDelta::measure_parts((board, before), (board, after), project)
    }

    /// The shared body: each state is (board for the non-track fields, its
    /// track list).
    fn measure_parts(
        (before, before_tracks): (&Board, &[kicad_pcb::board::TrackItem]),
        (after, after_tracks): (&Board, &[kicad_pcb::board::TrackItem]),
        project: Option<&Value>,
    ) -> ConflictDelta {
        let (removed, added) = changed_track_items(before_tracks, after_tracks);
        if removed.is_empty() && added.is_empty() {
            return ConflictDelta {
                before: 0,
                after: 0,
                shorts_before: 0,
                shorts_after: 0,
                new_conflicts: Vec::new(),
            };
        }
        let margin = interaction_margin(before, project).max(interaction_margin(after, project));
        let zones: Vec<IBox> = removed
            .iter()
            .chain(added.iter())
            .map(|t| track_item_box(t).inflate(margin))
            .collect();
        let local_before = local_board(before, before_tracks, &zones);
        let local_after = local_board(after, after_tracks, &zones);
        // The two local DRC runs are independent (each builds its own engine,
        // whose `Rc`/`RefCell` state stays on its thread), so run them side by
        // side. `vb`/`va` keep their roles, so the multiset diff below — and
        // every count and `new_conflicts` row — is exactly the sequential one.
        let (vb, va) = std::thread::scope(|scope| {
            let worker = std::thread::Builder::new()
                .name("conflicts-before".to_string())
                .stack_size(DRC_THREAD_STACK)
                .spawn_scoped(scope, || conflict_violations(&local_before, project));
            match worker {
                Ok(handle) => {
                    let va = conflict_violations(&local_after, project);
                    let vb = handle.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
                    (vb, va)
                }
                // No thread to be had (resource limits): the same two runs, in order.
                Err(_) => (
                    conflict_violations(&local_before, project),
                    conflict_violations(&local_after, project),
                ),
            }
        });

        // Multiset difference by signature: what is new after the edit.
        let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for v in &vb {
            *seen.entry(violation_signature(v)).or_default() += 1;
        }
        let mut new_conflicts = Vec::new();
        for v in &va {
            let sig = violation_signature(v);
            match seen.get_mut(&sig) {
                Some(n) if *n > 0 => *n -= 1,
                _ => new_conflicts.push(violation_json(v)),
            }
        }
        let shorts = |vs: &[kicad_drc::ResolvedViolation]| {
            vs.iter().filter(|v| v.item.settings_key() == "shorting_items").count()
        };
        ConflictDelta {
            before: vb.len(),
            after: va.len(),
            shorts_before: shorts(&vb),
            shorts_after: shorts(&va),
            new_conflicts,
        }
    }

    /// The original SLOW guard: refill a clone of each WHOLE board and count every
    /// conflict. Kept (test-only) as the reference the fast local measure is
    /// cross-validated against.
    #[cfg(test)]
    pub fn measure_refilled(before: &Board, after: &Board, project: Option<&Value>) -> ConflictDelta {
        let (before_total, shorts_before) = count_conflicts_refilled(before, project);
        let (after_total, shorts_after) = count_conflicts_refilled(after, project);
        ConflictDelta {
            before: before_total,
            after: after_total,
            shorts_before,
            shorts_after,
            new_conflicts: Vec::new(),
        }
    }

    /// Did the mutation add at least one inter-net conflict?
    pub fn increased(&self) -> bool {
        self.after > self.before
    }

    /// How many conflicts the mutation added (0 when it added none).
    pub fn added(&self) -> usize {
        self.after.saturating_sub(self.before)
    }

    /// How many genuine shorts the mutation added.
    pub fn shorts_added(&self) -> usize {
        self.shorts_after.saturating_sub(self.shorts_before)
    }

    /// One-line human summary: the counts plus the first few new collisions,
    /// e.g. `2 short(s); shorting_items: Pad 2 of U1 @ (15.525, 14.365) / Track [SIG] …`.
    pub fn summary(&self) -> String {
        let mut s = format!("{} short(s)", self.shorts_added());
        for c in self.new_conflicts.iter().take(3) {
            let items: Vec<String> = c["at"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| {
                    format!(
                        "{} @ ({:.3}, {:.3})",
                        a["what"].as_str().unwrap_or_default(),
                        a["x"].as_f64().unwrap_or_default(),
                        a["y"].as_f64().unwrap_or_default()
                    )
                })
                .collect();
            s.push_str(&format!("; {}: {}", c["type"].as_str().unwrap_or_default(), items.join(" / ")));
        }
        if self.new_conflicts.len() > 3 {
            s.push_str(&format!("; … {} more", self.new_conflicts.len() - 3));
        }
        s
    }

    /// Stamp the delta onto a JSON report.
    pub fn put(&self, doc: &mut Value) {
        doc["conflicts_added"] = json!(self.added());
        doc["shorts_added"] = json!(self.shorts_added());
        doc["new_conflicts"] = Value::Array(self.new_conflicts.clone());
    }
}

/// An axis-aligned box in IU (i64, so inflation never overflows).
#[derive(Clone, Copy, Debug)]
struct IBox {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

impl IBox {
    fn around(x: i64, y: i64, r: i64) -> IBox {
        IBox { x0: x - r, y0: y - r, x1: x + r, y1: y + r }
    }
    fn union(self, o: IBox) -> IBox {
        IBox { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    fn inflate(self, d: i64) -> IBox {
        IBox { x0: self.x0 - d, y0: self.y0 - d, x1: self.x1 + d, y1: self.y1 + d }
    }
    fn intersects(&self, o: &IBox) -> bool {
        self.x0 <= o.x1 && o.x0 <= self.x1 && self.y0 <= o.y1 && o.y0 <= self.y1
    }
}

/// 1 mm in IU.
const MM: i64 = 1_000_000;

/// The track items only in `before` (removed or moved away) and only in `after`
/// (added or moved to). Identity is the item's full debug form (uuid AND
/// geometry), so a shoved track whose uuid survived still counts as changed.
fn changed_track_items<'a>(
    before: &'a [kicad_pcb::board::TrackItem],
    after: &'a [kicad_pcb::board::TrackItem],
) -> (Vec<&'a kicad_pcb::board::TrackItem>, Vec<&'a kicad_pcb::board::TrackItem>) {
    use std::collections::HashMap;
    let key = |t: &kicad_pcb::board::TrackItem| format!("{t:?}");
    let mut counts: HashMap<String, i64> = HashMap::new();
    for t in before {
        *counts.entry(key(t)).or_default() += 1;
    }
    let mut added = Vec::new();
    for t in after {
        let k = key(t);
        match counts.get_mut(&k) {
            Some(n) if *n > 0 => *n -= 1,
            _ => added.push(t),
        }
    }
    // Whatever count is left over in `before` was removed/moved.
    let mut removed = Vec::new();
    for t in before {
        let k = key(t);
        if let Some(n) = counts.get_mut(&k) {
            if *n > 0 {
                *n -= 1;
                removed.push(t);
            }
        }
    }
    (removed, added)
}

/// The largest distance at which two items can still produce one of the counted
/// conflicts, plus a 1 mm safety slack: the largest clearance (board minimum,
/// every project net class), hole clearance, hole-to-hole, and the mask-bridge
/// reach (two apertures' expansions plus the minimum web). Per-item local
/// overrides (pad / footprint clearance and mask margin) are folded into each
/// item's own box instead.
fn interaction_margin(board: &Board, project: Option<&Value>) -> i64 {
    let ds = &board.design_settings;
    let mut m = [ds.min_clearance, ds.hole_clearance, ds.hole_to_hole_min]
        .into_iter()
        .map(i64::from)
        .max()
        .unwrap_or(0);
    m = m.max(2 * i64::from(ds.solder_mask_expansion.max(0)) + i64::from(ds.solder_mask_min_width.max(0)));
    if let Some(classes) = project
        .and_then(|p| p.pointer("/net_settings/classes"))
        .and_then(|c| c.as_array())
    {
        for c in classes {
            if let Some(cl) = c["clearance"].as_f64() {
                m = m.max((cl * MM as f64).ceil() as i64);
            }
        }
    }
    m + MM
}

/// A conservative bbox of one track item (IU): segment endpoints ± half width;
/// an arc's full circle (covers any sweep) ± half width; a via's largest
/// per-layer pad size / width / drill.
fn track_item_box(t: &kicad_pcb::board::TrackItem) -> IBox {
    use kicad_pcb::board::TrackItem;
    match t {
        TrackItem::Track(s) => {
            let hw = i64::from(s.width) / 2 + 1;
            IBox::around(s.start.x.into(), s.start.y.into(), hw)
                .union(IBox::around(s.end.x.into(), s.end.y.into(), hw))
        }
        TrackItem::Arc(a) => {
            let hw = i64::from(a.track.width) / 2 + 1;
            let pts = [a.track.start, a.mid, a.track.end];
            let mut b = IBox::around(pts[0].x.into(), pts[0].y.into(), hw);
            for p in &pts[1..] {
                b = b.union(IBox::around(p.x.into(), p.y.into(), hw));
            }
            // Pad by the chord span so even a > 180° bulge is covered.
            let span = (b.x1 - b.x0).max(b.y1 - b.y0);
            b.inflate(span)
        }
        TrackItem::Via(v) => {
            let mut r = i64::from(v.track.width.max(v.padstack.drill.size.x).max(v.padstack.drill.size.y));
            for props in v.padstack.copper_props.values() {
                r = r.max(props.shape.size.x.into()).max(props.shape.size.y.into());
            }
            IBox::around(v.track.start.x.into(), v.track.start.y.into(), r / 2 + 1)
        }
    }
}

/// A conservative bbox of a footprint (IU): every pad's reach (half diagonal of
/// its largest per-layer size incl. trapezoid delta, + offset, + custom-shape
/// extent, + local clearance / mask margin, + drill), every graphic shape, and
/// the anchor — all + 2 mm slack for copper text / strokes.
fn footprint_box(fp: &kicad_pcb::footprint::Footprint) -> IBox {
    use kicad_pcb::footprint::FootprintGraphicItem;
    let mut b = IBox::around(fp.pos.x.into(), fp.pos.y.into(), 0);
    let fp_extra = i64::from(fp.clearance.unwrap_or(0).max(0)) + i64::from(fp.solder_mask_margin.unwrap_or(0).max(0));
    for pad in &fp.pads {
        let ps = &pad.padstack;
        let mut reach = i64::from(ps.drill.size.x.max(ps.drill.size.y)) / 2;
        for props in ps.copper_props.values() {
            let sx = f64::from(props.shape.size.x.abs() + props.shape.trapezoid_delta_size.x.abs());
            let sy = f64::from(props.shape.size.y.abs() + props.shape.trapezoid_delta_size.y.abs());
            let mut r = (sx.hypot(sy) / 2.0).ceil() as i64;
            r += (f64::from(props.shape.offset.x).hypot(f64::from(props.shape.offset.y))).ceil() as i64;
            for cs in &props.custom_shapes {
                let e = &cs.shape;
                let far = [e.start, e.end, e.arc_center, e.arc_mid_data.mid]
                    .iter()
                    .map(|p| f64::from(p.x).hypot(f64::from(p.y)))
                    .fold(0.0_f64, f64::max);
                let radius = f64::from(e.end.x - e.start.x).hypot(f64::from(e.end.y - e.start.y));
                let mut poly_far = 0.0_f64;
                for p in e.poly.iterate_with_holes() {
                    poly_far = poly_far.max(f64::from(p.x).hypot(f64::from(p.y)));
                }
                r = r.max((far + radius).max(poly_far).ceil() as i64 + i64::from(e.stroke.width.max(0)));
            }
            r += i64::from(props.clearance.unwrap_or(0).max(0));
            reach = reach.max(r);
        }
        let mask = i64::from(ps.front_mask_props.solder_mask_margin.unwrap_or(0).max(0))
            .max(ps.back_mask_props.solder_mask_margin.unwrap_or(0).max(0).into());
        b = b.union(IBox::around(pad.pos.x.into(), pad.pos.y.into(), reach + mask + fp_extra));
    }
    for g in &fp.drawings {
        if let FootprintGraphicItem::Shape(s) = g {
            let mut r = crate::geom::Rect::empty();
            r.add_shape(&s.shape);
            if r.valid() {
                let w = i64::from(s.shape.stroke.width.max(0));
                b = b.union(IBox {
                    x0: (r.x0 * MM as f64).floor() as i64 - w,
                    y0: (r.y0 * MM as f64).floor() as i64 - w,
                    x1: (r.x1 * MM as f64).ceil() as i64 + w,
                    y1: (r.y1 * MM as f64).ceil() as i64 + w,
                });
            }
        }
    }
    b.inflate(2 * MM)
}

/// A copy of `board` holding only what can interact with the `zones` (inflated
/// changed-item boxes): the nearby items of `tracks` (the state's track list)
/// and footprints, every drawing, and NO board zones (see
/// [`ConflictDelta::measure`]).
///
/// Built field by field rather than as `board.clone()` + `zones.clear()`: on a
/// filled board the zones are most of the board's memory (an 18 MB file is
/// nearly all fill polygons), and this runs twice per conflict check — up to
/// ~100 times per `route` with escape retries. The destructuring below names
/// every `Board` field, so a field added later is a compile error here rather
/// than silently dropped from the local board.
fn local_board(board: &Board, tracks: &[kicad_pcb::board::TrackItem], zones: &[IBox]) -> Board {
    let hits = |b: IBox| zones.iter().any(|z| z.intersects(&b));
    let Board {
        file_format_version_at_load,
        generator,
        file_name,
        legacy_design_settings_loaded,
        legacy_copper_edge_clearance_loaded,
        legacy_netclasses_loaded,
        legacy_visible_layers,
        legacy_teardrops,
        page_settings,
        title_block,
        layers,
        design_settings,
        properties,
        variants,
        net_info,
        footprints,
        tracks: _,
        zones: _,
        drawings,
        groups,
        generators,
        markers,
        embedded_files,
        outlines_chaining_epsilon,
        project,
    } = board;
    Board {
        file_format_version_at_load: *file_format_version_at_load,
        generator: generator.clone(),
        file_name: file_name.clone(),
        legacy_design_settings_loaded: *legacy_design_settings_loaded,
        legacy_copper_edge_clearance_loaded: *legacy_copper_edge_clearance_loaded,
        legacy_netclasses_loaded: *legacy_netclasses_loaded,
        legacy_visible_layers: *legacy_visible_layers,
        legacy_teardrops: *legacy_teardrops,
        page_settings: page_settings.clone(),
        title_block: title_block.clone(),
        layers: layers.clone(),
        design_settings: design_settings.clone(),
        properties: properties.clone(),
        variants: variants.clone(),
        net_info: net_info.clone(),
        footprints: footprints.iter().filter(|fp| hits(footprint_box(fp))).cloned().collect(),
        tracks: tracks.iter().filter(|t| hits(track_item_box(t))).cloned().collect(),
        zones: Vec::new(),
        drawings: drawings.clone(),
        groups: groups.clone(),
        generators: generators.clone(),
        markers: markers.clone(),
        embedded_files: embedded_files.clone(),
        outlines_chaining_epsilon: *outlines_chaining_epsilon,
        project: project.clone(),
    }
}

/// Stack for the worker thread of [`ConflictDelta::measure`]'s paired DRC
/// runs: the main thread's default (8 MiB), so the DRC has the same headroom
/// on either thread (a spawned thread otherwise gets 2 MiB).
const DRC_THREAD_STACK: usize = 8 << 20;

/// A violation's identity for the before/after multiset difference: its type,
/// message and located affected items.
fn violation_signature(v: &kicad_drc::ResolvedViolation) -> String {
    let mut s = format!("{}|{}", v.item.settings_key(), v.item.error_message());
    for a in &v.affected {
        s.push_str(&format!("|{}@{:.4},{:.4}", a.description, a.pos.0, a.pos.1));
    }
    s
}

/// A conflict as `conflicts --json` reports it: type, severity, message and the
/// affected items with their mm positions.
fn violation_json(v: &kicad_drc::ResolvedViolation) -> Value {
    let at: Vec<Value> = v
        .affected
        .iter()
        .map(|a| {
            json!({
                "what": a.description,
                "x": (a.pos.0 * 1000.0).round() / 1000.0,
                "y": (a.pos.1 * 1000.0).round() / 1000.0,
            })
        })
        .collect();
    json!({
        "type": v.item.settings_key(),
        "severity": format!("{:?}", v.severity),
        "message": v.item.error_message(),
        "at": at,
    })
}

/// `conflicts` — run DRC, filter to inter-net copper collisions, report them.
/// `limit` caps the printed detail rows (§5.7); `None` shows every item.
pub fn conflicts(board_path: &str, limit: Option<usize>, as_json: bool) {
    let board = load(board_path);
    // Load the sibling `.kicad_pro` so per-net-class clearances bind — EXACTLY as
    // the `drc` command does (cmd_drc). Without it `conflicts` under-reports.
    let project = load_sibling_project(board_path);
    let mut items: Vec<kicad_drc::ResolvedViolation> = conflict_violations(&board, project.as_ref());
    // notes.md E10 — Errors before Warnings BEFORE the `--limit` cap (stable
    // within a severity), exactly as `drc` orders its listing.
    items.sort_by_key(|v| crate::metrics::severity_rank(v.severity));
    let count = items.len();
    let cap = limit.unwrap_or(usize::MAX);
    let shown_n = count.min(cap);
    let truncated = shown_n < count;
    // §5.1 — the explicit scope of `count`: only the CONFLICT_KEYS types, never
    // unconnected_items (same shape as `drc --json`'s `scope`).
    let scope = crate::metrics::scope_json("inter_net_copper_collisions", Some(CONFLICT_KEYS), false, false, None);
    // §11.1 — name the rules source so the count isn't silently dependent on the
    // sibling project (WARN when it is absent so board-default rules apply).
    let rules = if project.is_some() {
        "rules: sibling .kicad_pro net classes"
    } else {
        "no .kicad_pro project — board-default netclass rules in effect"
    };

    // §3.3 — a check mints no tag; record the measured conflict count into the
    // CURRENT (HEAD) tag's sidecar and report that tag. `conflicts == 0` is the
    // verified-clean signal that protects a tag from the cap (§3.6).
    let current = crate::state_tag::annotate(board_path, json!({ "conflicts": count }));
    // notes.md E2 — a via with no annular ring collides with nothing, so the
    // count above cannot see what it overlaps. Surface it separately.
    let degenerate = crate::vias::degenerate_vias(&board);

    if as_json {
        let arr: Vec<Value> = items
            .iter()
            .take(cap)
            // Each item carries its affected items with mm positions + a ref/net
            // description, so a clearance / mask conflict is locatable.
            .map(violation_json)
            .collect();
        let mut doc = json!({
            "count": count,
            "rules": rules,
            // notes.md E10 — `items` holds `shown` rows (errors first); `truncated`
            // says whether `--limit` left any out; `limit` is null when uncapped.
            "shown": shown_n,
            "truncated": truncated,
            "limit": limit,
            "scope": scope,
            "items": arr,
        });
        if !degenerate.is_empty() {
            doc["degenerate_vias"] = json!(degenerate.iter().map(|d| d.to_json()).collect::<Vec<_>>());
            doc["degenerate_vias_warning"] = json!(crate::vias::DEGENERATE_MASKING_NOTE);
        }
        if let Some(t) = &current {
            doc["tag"] = json!(t);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("conflicts: {count} inter-net copper conflict(s) ({rules})");
        println!(
            "  scope: inter-net copper collisions only ({}); drc also counts every other rule \
             type (silk, edge, courtyard, dimensional, dangling) and unconnected_items",
            CONFLICT_KEYS.join(", ")
        );
        crate::vias::print_degenerate_warning(&degenerate);
        for v in items.iter().take(cap) {
            println!("  [{:?}] {} — {}", v.severity, v.item.settings_key(), v.item.error_message());
            // Where + what pinched (each affected item's mm position + ref/net), so
            // a clearance/mask conflict is locatable without rendering and guessing.
            for a in &v.affected {
                println!("      @ ({:.3}, {:.3})  {}", a.pos.0, a.pos.1, a.description);
            }
        }
        if truncated {
            println!(
                "  … {} more not shown: listed {shown_n} of {count} (errors first; --limit N to change)",
                count - shown_n
            );
        }
        if let Some(t) = &current {
            println!("current: {t}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // Fast local guard vs the slow refilled whole-board delta (cross-validation).
    // -----------------------------------------------------------------------

    use kicad_pcb::board::TrackItem;
    use kicad_pcb::pcb_track::PcbTrack;

    fn mm(v: f64) -> i32 {
        (v * 1_000_000.0).round() as i32
    }

    /// Copy a fixture (+ its `.kicad_pro` if any) into a temp dir; optionally seed
    /// a Default-class clearance (via the real `netclass` command) so the copper
    /// DRC is not inert on the project-less synthetic boards.
    fn fixture(name: &str, clearance: Option<(f64, &str)>) -> (tempfile::TempDir, Board, Option<Value>) {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let dir = tempfile::tempdir().unwrap();
        let bp = dir.path().join("b.kicad_pcb");
        std::fs::copy(src.join(format!("{name}.kicad_pcb")), &bp).unwrap();
        let pro = src.join(format!("{name}.kicad_pro"));
        if pro.exists() {
            std::fs::copy(&pro, dir.path().join("b.kicad_pro")).unwrap();
        }
        let bps = bp.to_str().unwrap().to_string();
        if let Some((c, nets)) = clearance {
            crate::netclass::netclass(&bps, "Default", None, Some(c), None, None, Some(nets), true);
        }
        let board = load(&bps);
        let project = load_sibling_project(&bps);
        (dir, board, project)
    }

    fn add_track(board: &mut Board, net: &str, a: (f64, f64), b: (f64, f64), w: f64, layer: kicad_pcb::PcbLayerId) {
        let code = board.net_info.net_by_name(net).unwrap().net_code;
        let mut t = PcbTrack { start: kicad_math::vector2d::Vector2I::new(mm(a.0), mm(a.1)), end: kicad_math::vector2d::Vector2I::new(mm(b.0), mm(b.1)), width: mm(w), ..Default::default() };
        t.item.layer = layer;
        t.item.uuid = kicad_core::kiid::Kiid::new();
        t.connected.net_code = code;
        board.tracks.push(TrackItem::Track(t));
    }

    /// One via case: (fast decision, fast added, slow decision, slow added).
    fn via_case(board: &Board, project: Option<&Value>, net: &str, x: f64, y: f64) -> (bool, usize, bool, usize) {
        let code = board.net_info.net_by_name(net).unwrap().net_code;
        let (d, dr) = crate::route::resolve_via_size(board, project, code, None, None);
        let mut after = board.clone();
        after.tracks.push(TrackItem::Via(Box::new(crate::route::through_via(code, x, y, d, dr))));
        let fast = ConflictDelta::measure(board, &after, project);
        let slow = ConflictDelta::measure_refilled(board, &after, project);
        (fast.increased(), fast.added(), slow.increased(), slow.added())
    }

    fn run_cases(label: &str, board: &Board, project: Option<&Value>, cases: &[(&str, f64, f64, &str)]) -> (usize, Vec<String>) {
        let mut bad = Vec::new();
        for (net, x, y, what) in cases {
            let (fr, fa, sr, sa) = via_case(board, project, net, *x, *y);
            let dec = |r: bool| if r { "REFUSE" } else { "accept" };
            let row = format!(
                "| {label} | {net} @ ({x}, {y}) | {what} | {} (+{fa}) | {} (+{sa}) | {} |",
                dec(fr),
                dec(sr),
                if fr == sr { "agree" } else { "DISAGREE" }
            );
            eprintln!("{row}");
            if fr != sr {
                bad.push(row);
            }
        }
        (cases.len(), bad)
    }

    /// The fast local guard makes the SAME accept/refuse decision as the slow
    /// refilled whole-board delta for via placements across the small fixtures
    /// (on-track, near-track, on / near pads incl. no-net pads, open space; with
    /// and without a net-class clearance rule). Prints the full table
    /// (`--nocapture`).
    #[test]
    fn fast_guard_matches_refilled_delta_on_small_fixtures() {
        use kicad_pcb::PcbLayerId::{BCu, FCu};
        let mut total = 0;
        let mut bad = Vec::new();

        let power_cases: &[(&str, f64, f64, &str)] = &[
            ("SIG", 105.0, 100.0, "on PWR F.Cu track"),
            ("SIG", 110.0, 100.0, "on PWR F.Cu track"),
            ("SIG", 119.4, 100.0, "on PWR track by P2"),
            ("PWR", 110.0, 100.0, "on own-net track"),
            ("SIG", 110.0, 100.3, "0.3 mm off PWR track"),
            ("SIG", 110.0, 100.5, "0.5 mm off PWR track"),
            ("SIG", 110.0, 100.7, "0.7 mm off PWR track"),
            ("SIG", 110.0, 100.9, "0.9 mm off PWR track"),
            ("SIG", 110.0, 101.5, "1.5 mm off PWR track"),
            ("SIG", 100.0, 100.0, "on PWR pad P1"),
            ("PWR", 100.0, 110.0, "on SIG pad S1"),
            ("SIG", 120.0, 110.0, "on own-net pad S2"),
            ("PWR", 120.0, 100.0, "on own-net pad P2"),
            ("PWR", 101.0, 110.0, "1.0 mm from SIG pad S1"),
            ("PWR", 101.4, 110.0, "1.4 mm from SIG pad S1"),
            ("PWR", 100.0, 111.0, "1.0 mm below SIG pad S1"),
            ("PWR", 110.0, 105.0, "on SIG B.Cu track"),
            ("PWR", 110.0, 105.5, "0.5 mm off SIG B.Cu track"),
            ("PWR", 110.0, 106.2, "1.2 mm off SIG B.Cu track"),
            ("SIG", 110.0, 105.0, "on own-net B.Cu track"),
            ("PWR", 95.0, 95.0, "open space"),
            ("SIG", 125.0, 115.0, "open space"),
        ];
        for clearance in [None, Some((0.2, "PWR,SIG"))] {
            let (_d, mut b, p) = fixture("power_route", clearance);
            add_track(&mut b, "PWR", (100.0, 100.0), (120.0, 100.0), 0.25, FCu);
            add_track(&mut b, "SIG", (95.0, 105.0), (125.0, 105.0), 0.25, BCu);
            let label = if clearance.is_some() { "power_route+cl0.2" } else { "power_route" };
            let (n, mut e) = run_cases(label, &b, p.as_ref(), power_cases);
            total += n;
            bad.append(&mut e);
        }

        let (_d, b, p) = fixture("close_nets", Some((0.2, "N1,N2")));
        let (n, mut e) = run_cases(
            "close_nets+cl0.2",
            &b,
            p.as_ref(),
            &[
                ("N1", 99.5, 100.0, "0.5 mm left of own pad"),
                ("N1", 100.0, 100.0, "on own pad"),
                ("N1", 100.55, 100.0, "between N1/N2 pads"),
                ("N1", 101.1, 100.0, "on N2 pad"),
                ("N1", 101.8, 100.0, "right of N2 pad"),
                ("N2", 100.0, 100.0, "on N1 pad"),
                ("N2", 100.55, 101.2, "below the gap"),
                ("N2", 105.0, 105.0, "open space"),
            ],
        );
        total += n;
        bad.append(&mut e);

        let (_d, b, p) = fixture("noconn_short", None);
        let (n, mut e) = run_cases(
            "noconn_short",
            &b,
            p.as_ref(),
            &[
                ("SIG", 15.525, 14.365, "on no-net pad U1.2"),
                ("SIG", 20.475, 14.365, "on no-net pad U1.7"),
                ("SIG", 15.525, 15.0, "between no-net pads U1.2/U1.3"),
                ("SIG", 15.525, 13.73, "between no-net pads U1.1/U1.2"),
                ("SIG", 13.9, 14.365, "0.35 mm edge gap outboard of U1.2"),
                ("SIG", 14.15, 14.365, "0.10 mm edge gap outboard of U1.2"),
                ("SIG", 18.0, 15.0, "U1 body centre (no copper)"),
                ("SIG", 18.0, 22.0, "open space"),
                ("SIG", -4.0, 14.365, "on own-net pad J1"),
                ("SIG", -2.2, 14.365, "near own-net pad J1"),
            ],
        );
        total += n;
        bad.append(&mut e);

        eprintln!("{total} via placements cross-validated, {} disagreement(s)", bad.len());
        assert!(total >= 30);
        assert!(bad.is_empty(), "fast guard disagrees with the refilled delta:\n{}", bad.join("\n"));
    }

    /// The same cross-validation on the real, fully-routed trail-cam board with
    /// its GND pours (both layers). Slow (~a minute per case in a debug build:
    /// whole-board refill + DRC), so `#[ignore]`d; run with
    /// `cargo test -p pcbr --bin pcbr fast_guard_matches_refilled_delta_on_routed -- --ignored --nocapture`.
    #[test]
    #[ignore = "slow: whole-board refill + DRC per case (reference path)"]
    fn fast_guard_matches_refilled_delta_on_routed_board() {
        let (_d, b, p) = fixture("routed", None);
        let (n, bad) = run_cases(
            "routed",
            &b,
            p.as_ref(),
            &[
                ("+3V3", 50.0, 50.0, "(a) inside GND pours (both layers), clear of copper"),
                ("SD_CMD", 40.0, 20.0, "(a) inside GND pours (both layers)"),
                ("GND", 38.0, 28.55, "(b) on SD_CMD B.Cu track"),
                ("SD_CMD", 38.0, 28.55, "on own-net SD_CMD track"),
                ("GND", 38.0, 29.05, "0.5 mm off SD_CMD track"),
                ("GND", 38.0, 29.35, "0.8 mm off SD_CMD track"),
                ("GND", 38.0, 29.75, "1.2 mm off SD_CMD track"),
                ("+3V3", 34.03, 58.5, "(c) on no-net pad U2.4"),
                ("GND", 30.0, 30.0, "near U3.22 (unconnected-… net)"),
                ("GND", 12.27, 24.0, "on own-net GND pad U3.37"),
                ("GND", 12.0, 12.0, "B.Cu pour only"),
            ],
        );
        eprintln!("{n} routed-board cases, {} disagreement(s)", bad.len());
        assert!(bad.is_empty(), "fast guard disagrees with the refilled delta:\n{}", bad.join("\n"));
    }

    /// H4 — two DIFFERENT-net tracks that literally CROSS on one layer are a dead
    /// short, and `conflicts` must count them. The DRC reports that pair under
    /// `tracks_crossing` INSTEAD of `clearance`/`shorting_items` (the crossing
    /// test short-circuits the pairwise clearance test), so before
    /// `tracks_crossing` joined `CONFLICT_KEYS` this board counted ZERO conflicts
    /// while `drc` listed the crossing as an ERROR — and every guard built on the
    /// count (`route`'s refusal, `via`'s refusal, `autoroute`'s per-connection
    /// back-out) waved the short through.
    #[test]
    fn crossing_tracks_of_different_nets_are_a_conflict() {
        use kicad_pcb::PcbLayerId::FCu;
        let (_d, mut board, project) = fixture("power_route", Some((0.2, "PWR,SIG")));
        // A clean board first: two parallel same-layer tracks, well apart.
        add_track(&mut board, "PWR", (100.0, 100.0), (120.0, 100.0), 0.25, FCu);
        let before = count_conflicts(&board, project.as_ref());
        assert_eq!(before, 0, "setup: one track alone must not conflict with anything");
        // Now a SIG track laid straight across it on the same layer.
        add_track(&mut board, "SIG", (110.0, 95.0), (110.0, 105.0), 0.25, FCu);
        let after = count_conflicts(&board, project.as_ref());
        assert!(
            after > before,
            "two different-net tracks crossing on F.Cu must raise the conflict count \
             (was {before}, now {after}) — the DRC reports them as `tracks_crossing`"
        );
        // …and the fast local guard, which every mutation guard actually uses,
        // must agree that the crossing track ADDED a conflict.
        let mut clean = board.clone();
        clean.tracks.pop();
        let delta = ConflictDelta::measure(&clean, &board, project.as_ref());
        assert!(
            delta.increased(),
            "the fast local guard must also see the crossing as an added conflict: {delta:?}"
        );
    }

    /// A conflict's full identity for the selection-equivalence check: code,
    /// message, item uuids, violating rule, severity, located affected items
    /// (exact positions) and exclusion.
    fn violation_identity(v: &kicad_drc::ResolvedViolation) -> String {
        let at: Vec<(&str, &str, u64, u64)> = v
            .affected
            .iter()
            .map(|a| (a.uuid.as_str(), a.description.as_str(), a.pos.0.to_bits(), a.pos.1.to_bits()))
            .collect();
        format!(
            "{}|{}|{:?}|{:?}|{:?}|{at:?}|{}|{}",
            v.item.settings_key(),
            v.item.error_message(),
            v.item.ids,
            v.item.violating_rule,
            v.severity,
            v.excluded,
            v.comment
        )
    }

    /// Assert that the `CONFLICT_PROVIDERS` run of `board` reports exactly the
    /// conflicts filtered from the full DRC (every field, in order) and that a
    /// run of only the omitted providers reports no conflict type; returns the
    /// per-type conflict counts.
    fn assert_selection_matches_full(
        label: &str,
        board: &Board,
        project: Option<&Value>,
    ) -> std::collections::BTreeMap<String, usize> {
        let omitted = DrcProviderSet::only(&[
            DrcProvider::EdgeClearance,
            DrcProvider::SliverChecker,
            DrcProvider::Disallow,
            DrcProvider::Creepage,
            DrcProvider::TierA,
            DrcProvider::TierB,
            DrcProvider::TierC,
            DrcProvider::Connectivity,
            DrcProvider::SchematicParity,
        ]);
        let full: Vec<String> = run_drc_with_project(board, None, project, false)
            .iter()
            .filter(|v| is_conflict(v))
            .map(violation_identity)
            .collect();
        let selected: Vec<String> = conflict_violations(board, project).iter().map(violation_identity).collect();
        assert_eq!(selected, full, "{label}: selected-provider conflicts differ from the full DRC");
        let rest = crate::metrics::run_drc_result_selected(board, None, project, false, omitted);
        let leaked: Vec<String> = rest
            .violations
            .iter()
            .chain(&rest.unconnected)
            .chain(&rest.parity)
            .filter(|v| is_conflict(v))
            .map(violation_identity)
            .collect();
        assert!(leaked.is_empty(), "{label}: an omitted provider reported a conflict type: {leaked:?}");
        let mut by_type = std::collections::BTreeMap::new();
        for v in &full {
            *by_type.entry(v.split('|').next().unwrap_or_default().to_string()).or_default() += 1;
        }
        eprintln!("{label}: {} conflict(s), identical: {by_type:?}", full.len());
        by_type
    }

    /// `CONFLICT_PROVIDERS` is result-identical to the full DRC: on each fixture
    /// the conflict list from the selected run — in report order, with every
    /// field — equals the one filtered from the full run, and a run of ONLY the
    /// omitted providers reports no conflict type at all. The via case drops
    /// 250 different-net vias on tracks, past the 199-report cap of
    /// `shorting_items`, so the capped (truncated) list must match too.
    #[test]
    fn conflict_provider_selection_matches_full_drc() {
        use kicad_pcb::PcbLayerId::{BCu, FCu};
        let mut cases: Vec<(&str, tempfile::TempDir, Board, Option<Value>)> = Vec::new();
        for (name, clearance) in [
            ("noconn_short", None),
            ("close_nets", Some((0.2, "N1,N2"))),
            ("power_route", Some((0.2, "PWR,SIG"))),
            ("smoke555", None),
        ] {
            let (d, b, p) = fixture(name, clearance);
            cases.push((name, d, b, p));
        }
        // Crossing / near-miss / shorting copper on the power_route board.
        let (d, mut b, p) = fixture("power_route", Some((0.2, "PWR,SIG")));
        add_track(&mut b, "PWR", (100.0, 100.0), (120.0, 100.0), 0.25, FCu);
        add_track(&mut b, "SIG", (110.0, 95.0), (110.0, 105.0), 0.25, FCu);
        add_track(&mut b, "SIG", (100.0, 100.3), (120.0, 100.3), 0.25, FCu);
        add_track(&mut b, "SIG", (95.0, 105.0), (125.0, 105.0), 0.25, BCu);
        add_track(&mut b, "PWR", (100.0, 110.0), (120.0, 110.0), 0.25, FCu);
        cases.push(("power_route+copper", d, b, p));
        // 25 x 25 different-net crossings: more than the per-code report cap.
        let (d, mut b, p) = fixture("power_route", Some((0.2, "PWR,SIG")));
        for i in 0..25 {
            let y = 90.0 + f64::from(i) * 1.0;
            add_track(&mut b, "PWR", (88.0, y), (122.0, y), 0.2, FCu);
            let x = 90.0 + f64::from(i) * 1.3;
            add_track(&mut b, "SIG", (x, 88.0), (x, 116.0), 0.2, FCu);
        }
        cases.push(("power_route+grid", d, b, p));
        // 25 PWR tracks with 10 SIG vias dropped on each: 250 shorts, past the
        // 199-report cap of `shorting_items`.
        let (d, mut b, p) = fixture("power_route", Some((0.2, "PWR,SIG")));
        let sig = b.net_info.net_by_name("SIG").unwrap().net_code;
        let (vd, vdr) = crate::route::resolve_via_size(&b, p.as_ref(), sig, None, None);
        for i in 0..25 {
            let y = 85.0 + f64::from(i) * 1.5;
            add_track(&mut b, "PWR", (60.0, y), (90.0, y), 0.25, FCu);
            for j in 0..10 {
                let x = 62.0 + f64::from(j) * 2.5;
                b.tracks.push(TrackItem::Via(Box::new(crate::route::through_via(sig, x, y, vd, vdr))));
            }
        }
        cases.push(("power_route+vias", d, b, p));

        let mut total = 0;
        let mut capped = false;
        for (label, _dir, board, project) in &cases {
            let by_type = assert_selection_matches_full(label, board, project.as_ref());
            // A code whose report count sits at its `RunState` cap was truncated.
            capped |= by_type.iter().any(|(key, &n)| {
                let cap = if key == "clearance" {
                    kicad_drc::board_adapter::EXTENDED_ERROR_LIMIT
                } else {
                    kicad_drc::board_adapter::ERROR_LIMIT
                };
                n == cap as usize
            });
            total += by_type.values().sum::<usize>();
        }
        assert!(total > 0, "the fixtures must exercise conflicts");
        assert!(capped, "the via case must hit a per-code report cap");
    }

    /// [`conflict_provider_selection_matches_full_drc`] on real boards: the
    /// `:`-separated `.kicad_pcb` paths in `PCBR_CONFLICT_EQUIV_BOARDS` (each
    /// with its sibling `.kicad_pro`). Slow on a large board, so `#[ignore]`d;
    /// run with `PCBR_CONFLICT_EQUIV_BOARDS=a.kicad_pcb:b.kicad_pcb cargo test
    /// --release -p pcbr --bin pcbr conflict_provider_selection_on_boards --
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "needs PCBR_CONFLICT_EQUIV_BOARDS (real boards; slow)"]
    fn conflict_provider_selection_on_boards() {
        let Some(paths) = std::env::var_os("PCBR_CONFLICT_EQUIV_BOARDS") else {
            eprintln!("PCBR_CONFLICT_EQUIV_BOARDS not set; skipping");
            return;
        };
        for path in paths.to_string_lossy().split(':').filter(|p| !p.is_empty()) {
            let board = load(path);
            let project = load_sibling_project(path);
            assert_selection_matches_full(path, &board, project.as_ref());
        }
    }

    /// The conflict filter keeps copper-collision keys and drops the cosmetic /
    /// connectivity ones — the exact discrimination `count_conflicts` makes.
    /// Pure key logic (no board build), so it is deterministic and fast.
    ///
    /// (The old version also looped `for k in CONFLICT_KEYS { assert!(...contains(k)) }`,
    /// which was tautological — a slice always contains its own elements — so it
    /// was dropped. What carries weight is pinning the EXACT membership: the three
    /// copper-collision keys are present AND the cosmetic/connectivity keys are
    /// absent, so neither a dropped collision key nor an accidentally-added
    /// cosmetic key passes silently. [review conflicts test]
    #[test]
    fn conflict_keys_filter() {
        // Pin the exact set: the copper/hole-collision keys, and no others. The
        // hole keys join the set so `conflicts` agrees with `drc` on a board
        // where a misplaced via both shorts and violates hole clearance (§5.1).
        // H4 — `tracks_crossing` joins it for the same reason: two different-net
        // tracks that literally cross are reported by the DRC under that code
        // INSTEAD of `clearance`/`shorting_items`, so without it `conflicts`
        // printed 0 on a board where `drc` listed three "Tracks crossing" errors.
        assert_eq!(
            CONFLICT_KEYS,
            [
                "clearance",
                "shorting_items",
                "solder_mask_bridge",
                "hole_clearance",
                "hole_to_hole",
                "tracks_crossing",
            ],
            "the conflict key set must be exactly the copper/hole-collision keys"
        );
        // Cosmetic / connectivity / mechanical keys (and the duplicate-drill
        // warning) must NOT be conflict keys — the negative cases that actually
        // constrain the filter.
        for k in [
            "silk_edge_clearance",
            "silk_over_copper",
            "copper_edge_clearance",
            "courtyards_overlap",
            "unconnected_items",
            "holes_co_located",
        ] {
            assert!(!CONFLICT_KEYS.contains(&k), "{k} must NOT be a conflict key");
        }
    }
}
