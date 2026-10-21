//! Rule-aware questions about a pad, answered by the same DRC engine `drc` and
//! `locate --grid` use.
//!
//! The router and the DRC know what clearance a track of net N needs from an
//! item on layer L; an agent reading a refusal did not. Three checks build on
//! that one lookup ([`RuleProbe::clearance`]):
//!
//! * [`package_floor`] — pads that NO routing can connect under the rule file:
//!   every point of the pad is closer to another-net pad of the SAME footprint
//!   than the rule allows for the copper that leaves it. The footprint's own
//!   pads are exempt from each other (`memberOfFootprint` rules), the track or
//!   via that connects a pad is not. `drc --floor` lists them up front and a
//!   failed `route` names them.
//! * [`pad_escape`] — can ANY point of a pad start a track of width W on layer
//!   L without breaking clearance to the copper already on the board (zone
//!   fills included, as the router sees them)? This is what tells a failed
//!   route "the problem is at this pad" from "the problem is between them".
//! * [`override_warnings`] — pads whose local or footprint-level clearance
//!   override is smaller than what the rules would otherwise require. KiCad
//!   lets such an override win over custom rules; nothing says so.
//!
//! The probe is a zero-length track of the net being asked about, added to a
//! scratch copy of the board, so rule conditions on `A.NetClass`, `A.Type`,
//! `A.Layer` and so on see a real track.

use std::collections::{BTreeMap, HashMap, HashSet};

use kicad_drc::board_adapter::{
    append_shape_to_polyset, collide_shape_lists, collide_shapes_with_polyset, prepare_drc,
    shapes_collide_point, AdapterItem, BoardSnapshot, PreparedDrc,
};
use kicad_drc::drc_rule::{DrcConstraintType, Severity};
use kicad_drc::KicadT;
use kicad_math::shape_circle::ShapeCircle;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::shape_segment::ShapeSegment;
use kicad_math::vector2d::Vector2I;
use kicad_math::OwnedShape;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::lset::Lset;
use kicad_pcb::PcbLayerId;
use serde_json::{json, Value};

use crate::load::iu_mm;
use crate::route::PadIdx;

/// Sample-grid resolution: the larger side of a pad is cut into this many
/// steps. 24 keeps a 2512 shunt's grid at ~0.27 mm and a 0402's at ~0.04 mm.
const GRID_STEPS: i32 = 24;

/// The finest sample pitch (IU), so a tiny pad does not get a sub-micron grid.
const MIN_STEP_IU: i32 = 10_000;

/// One rule lookup result: the clearance (IU) and the name of what set it
/// (`rule 'HV-GND outer'`, a netclass, `board setup constraints`, …).
#[derive(Clone, Debug)]
pub(crate) struct Rule {
    pub(crate) min_iu: i32,
    pub(crate) name: String,
}

/// A DRC snapshot of the board with probe tracks for the (net, layer) pairs a
/// check asks about.
pub(crate) struct RuleProbe {
    prepared: PreparedDrc,
    probe_ids: HashMap<(i32, PcbLayerId), usize>,
    probe_set: HashSet<usize>,
}

impl RuleProbe {
    /// Snapshot `board` with one zero-length probe track per `(net, layer, at)`.
    /// `None` when the rule engine cannot be built (the caller then skips the
    /// rule-aware part of its report instead of failing).
    pub(crate) fn build(
        board: &Board,
        project: Option<&Value>,
        probes: &[(i32, PcbLayerId, Vector2I)],
        width: i32,
    ) -> Option<RuleProbe> {
        let mut scratch = board.clone();
        let mut uuids: Vec<((i32, PcbLayerId), String)> = Vec::new();
        let mut seen: HashSet<(i32, PcbLayerId)> = HashSet::new();
        for &(net, layer, at) in probes {
            if !seen.insert((net, layer)) {
                continue;
            }
            let mut t = kicad_pcb::pcb_track::PcbTrack {
                start: at,
                end: at,
                width: width.max(1),
                ..Default::default()
            };
            t.item.layer = layer;
            t.item.uuid = kicad_core::kiid::Kiid::new();
            t.connected.net_code = net;
            uuids.push(((net, layer), t.item.uuid.as_string()));
            scratch.tracks.push(TrackItem::Track(t));
        }
        let prepared =
            prepare_drc(&scratch, project, crate::netclass::rules_text(project), true).ok()?;
        let mut probe_ids = HashMap::new();
        for (key, uuid) in uuids {
            if let Some(&id) = prepared.snapshot.item_by_uuid.get(&uuid) {
                probe_ids.insert(key, id);
            }
        }
        let probe_set = probe_ids.values().copied().collect();
        Some(RuleProbe { prepared, probe_ids, probe_set })
    }

    pub(crate) fn snapshot(&self) -> &BoardSnapshot {
        &self.prepared.snapshot
    }

    /// The snapshot item for a board item uuid.
    pub(crate) fn item_id(&self, uuid: &str) -> Option<usize> {
        self.snapshot().item_by_uuid.get(uuid).copied()
    }

    fn is_probe(&self, id: usize) -> bool {
        self.probe_set.contains(&id)
    }

    /// The clearance a track of `net` on `layer` needs from snapshot item
    /// `other`. `None` when there is no probe for that pair or the governing
    /// rule is ignored.
    pub(crate) fn clearance(&self, net: i32, layer: PcbLayerId, other: usize) -> Option<Rule> {
        self.constraint(DrcConstraintType::Clearance, net, layer, other)
    }

    /// The copper-to-edge clearance a track of `net` on `layer` needs, judged
    /// against the first Edge.Cuts item of the board.
    pub(crate) fn edge_clearance(&self, net: i32, layer: PcbLayerId) -> Option<Rule> {
        let edge = self
            .snapshot()
            .items
            .iter()
            .find(|it| it.kind == KicadT::Shape && it.layer_set.test(PcbLayerId::EdgeCuts))?;
        self.constraint(DrcConstraintType::EdgeClearance, net, layer, edge.id)
    }

    fn constraint(
        &self,
        ct: DrcConstraintType,
        net: i32,
        layer: PcbLayerId,
        other: usize,
    ) -> Option<Rule> {
        let probe = *self.probe_ids.get(&(net, layer))?;
        let snap = self.snapshot();
        let c = self.prepared.engine.eval_rules(
            ct,
            Some(&snap.items[probe].drc),
            Some(&snap.items[other].drc),
            layer,
        );
        if c.severity() == Severity::Ignore {
            return None;
        }
        Some(Rule { min_iu: c.value().min().max(0), name: c.name() })
    }
}

/// The copper layers `item` is flashed on, front to back.
fn flashed_layers(board: &Board, item: &AdapterItem) -> Vec<PcbLayerId> {
    board
        .enabled_layers()
        .cu_stack()
        .into_iter()
        .filter(|&l| item.layer_set.test(l) && item.flash_layer(l))
        .collect()
}

/// Points of a pad's copper on `layer` where a track's centreline could end:
/// a grid over the pad plus the vertices of its outline (the corners are
/// where the farthest point from a neighbour usually is).
fn pad_samples(item: &AdapterItem, layer: PcbLayerId) -> Vec<Vector2I> {
    let shapes = item.shape(layer);
    let mut outline = ShapePolySet::new();
    for s in shapes.iter() {
        append_shape_to_polyset(&mut outline, s, 0);
    }
    let mut out: Vec<Vector2I> = Vec::new();
    for o in 0..outline.outline_count() {
        let chain = outline.outline(o);
        for i in 0..chain.point_count() {
            out.push(chain.cpoint(i));
        }
    }
    if outline.outline_count() > 0 {
        let bb = outline.bbox(0);
        let (x0, y0) = (bb.get_left(), bb.get_top());
        let (x1, y1) = (bb.get_right(), bb.get_bottom());
        let step = ((x1 - x0).max(y1 - y0) / GRID_STEPS).max(MIN_STEP_IU);
        let mut y = y0 + step / 2;
        while y < y1 {
            let mut x = x0 + step / 2;
            while x < x1 {
                let p = Vector2I::new(x, y);
                if shapes_collide_point(shapes, p, 0) {
                    out.push(p);
                }
                x += step;
            }
            y += step;
        }
    }
    out.push(item.position);
    out.sort_by_key(|p| (p.x, p.y));
    out.dedup();
    out
}

/// Gap (IU) between two boxes, 0 when they touch or overlap.
fn box_gap(a: &kicad_math::box2::Box2I, b: &kicad_math::box2::Box2I) -> i64 {
    let dx = (b.get_left() as i64 - a.get_right() as i64)
        .max(a.get_left() as i64 - b.get_right() as i64)
        .max(0);
    let dy = (b.get_top() as i64 - a.get_bottom() as i64)
        .max(a.get_top() as i64 - b.get_bottom() as i64)
        .max(0);
    ((dx * dx + dy * dy) as f64).sqrt() as i64
}

/// The widest track (IU, to 1 µm) in `[lo, hi)` that can leave pad `ix`,
/// given that `lo` can and `hi` cannot. Bisection over [`floor_for_pad`].
pub(crate) fn widest_exit(
    board: &Board,
    probe: &RuleProbe,
    names: &crate::netindex::NetIndex,
    ix: PadIdx,
    lo: i32,
    hi: i32,
) -> i32 {
    let (mut lo, mut hi) = (lo, hi);
    while hi - lo > 1_000 {
        let mid = lo + (hi - lo) / 2;
        if floor_for_pad(board, probe, names, ix, mid).is_some() {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lo / 1_000 * 1_000
}

/// Distance (IU) from `p` to the nearest edge of `shapes` (0 inside).
fn dist_to(shapes: &[OwnedShape], p: Vector2I) -> i32 {
    let pt = [OwnedShape::Circle(ShapeCircle::new(p, 0))];
    collide_shape_lists(&pt, shapes, i32::MAX / 4).map(|(d, _)| d).unwrap_or(i32::MAX / 4)
}

/// Does a track end of half-width `r` centred at `p` keep `cl` from `shapes`?
fn track_end_blocked(shapes: &[OwnedShape], p: Vector2I, r: i32, cl: i32, eps: i32) -> bool {
    let body = [OwnedShape::Circle(ShapeCircle::new(p, r))];
    collide_shape_lists(&body, shapes, (cl - eps).max(0)).is_some()
}

fn pad_label(board: &Board, ix: PadIdx) -> String {
    let fp = &board.footprints[ix.fp];
    format!("{}.{}", fp.reference(), fp.pads[ix.pad].number)
}

fn net_label(names: &crate::netindex::NetIndex, code: i32) -> String {
    let n = names.code_name(code);
    if n.is_empty() {
        "<no net>".to_string()
    } else {
        n
    }
}

// ---------------------------------------------------------------------------
// Package floor
// ---------------------------------------------------------------------------

/// One same-footprint pad that keeps a floored pad's connecting copper out.
#[derive(Clone, Debug)]
pub(crate) struct FloorBlock {
    pub(crate) other_pad: String,
    pub(crate) other_net: String,
    pub(crate) rule: String,
    /// The clearance the rule requires between the connecting copper and the
    /// other pad.
    pub(crate) required_mm: f64,
    /// The farthest any point of the floored pad gets from the other pad.
    pub(crate) farthest_mm: f64,
    /// How many of the pad's sample points this pad rules out on its own.
    blocked: usize,
}

/// The floor verdict for one layer of a pad.
#[derive(Clone, Debug)]
pub(crate) struct FloorLayer {
    pub(crate) layer: String,
    pub(crate) blocks: Vec<FloorBlock>,
}

/// A pad no routing can connect without breaking a clearance rule.
#[derive(Clone, Debug)]
pub(crate) struct FloorRow {
    pub(crate) pad: String,
    pub(crate) net: String,
    pub(crate) part_value: String,
    /// The track width the verdict assumes.
    pub(crate) width_mm: f64,
    pub(crate) layers: Vec<FloorLayer>,
    /// Set by `route` when the pad is floored only at the width it routed
    /// with: the widest track that CAN leave the pad. `None` = a package floor
    /// (even the board's minimum width cannot).
    pub(crate) max_width_mm: Option<f64>,
}

impl FloorRow {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "pad": self.pad,
            "net": self.net,
            "value": self.part_value,
            "width_mm": self.width_mm,
            "kind": if self.max_width_mm.is_some() { "width" } else { "package" },
            "max_width_mm": self.max_width_mm,
            "layers": self.layers.iter().map(|l| json!({
                "layer": l.layer,
                "blocked_by": l.blocks.iter().map(|b| json!({
                    "pad": b.other_pad,
                    "net": b.other_net,
                    "rule": b.rule,
                    "required_mm": b.required_mm,
                    "farthest_mm": b.farthest_mm,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    /// "a 0.300 mm track leaving C110.1 [VBAT_AUX] cannot be legal — on F.Cu
    /// it cannot keep rule 'HV-GND' (2.500 mm) from C110.2 [GND]: the pad's
    /// farthest point is 1.900 mm from it".
    pub(crate) fn one_line(&self) -> String {
        let per_layer: Vec<String> = self
            .layers
            .iter()
            .map(|l| {
                let names: Vec<String> =
                    l.blocks.iter().take(3).map(|b| format!("{} [{}]", b.other_pad, b.other_net)).collect();
                let mut rules: Vec<String> = Vec::new();
                for b in l.blocks.iter().take(3) {
                    let r = format!("{} ({:.3} mm)", b.rule, b.required_mm);
                    if !rules.contains(&r) {
                        rules.push(r);
                    }
                }
                // The farthest point explains a single wall; with several the
                // union of their bands is what covers the pad.
                let why = match l.blocks.as_slice() {
                    [b] => format!(": the pad's farthest point is {:.3} mm from it", b.farthest_mm),
                    _ => String::new(),
                };
                format!(
                    "on {} it cannot keep {} from {}{why}",
                    l.layer,
                    rules.join(" / "),
                    names.join(" and ")
                )
            })
            .collect();
        format!(
            "a {:.3} mm track leaving {} [{}] cannot be legal — {}",
            self.width_mm,
            self.pad,
            self.net,
            per_layer.join("; ")
        )
    }
}

/// Pads (all of them, or just `only`) that cannot be connected by any track of
/// `width` IU under the board's rules: on every copper layer the pad is flashed
/// on, every point of it is closer to some other-net pad of the same footprint
/// than the clearance the connecting copper needs.
///
/// Only pads whose net also has a pad on ANOTHER footprint are considered (a
/// net that stays inside the part needs no connecting copper), and net-tie
/// footprints are skipped (their pads are meant to touch).
pub(crate) fn package_floor(
    board: &Board,
    project: Option<&Value>,
    only: Option<&[PadIdx]>,
    width: i32,
) -> Vec<FloorRow> {
    // Which footprints each net has pads on.
    let mut net_fps: HashMap<i32, HashSet<usize>> = HashMap::new();
    for (fi, fp) in board.footprints.iter().enumerate() {
        for pad in &fp.pads {
            net_fps.entry(pad.connected.net_code).or_default().insert(fi);
        }
    }
    let candidates: Vec<PadIdx> = match only {
        Some(list) => list.to_vec(),
        None => board
            .footprints
            .iter()
            .enumerate()
            .flat_map(|(fi, fp)| (0..fp.pads.len()).map(move |pi| PadIdx::new(fi, pi)))
            .collect(),
    }
    .into_iter()
    .filter(|ix| {
        let fp = &board.footprints[ix.fp];
        let net = fp.pads[ix.pad].connected.net_code;
        net > 0
            && fp.net_tie_pad_groups.is_empty()
            && net_fps.get(&net).map(|s| s.len() > 1).unwrap_or(false)
            && fp.pads.iter().any(|q| q.connected.net_code != net)
    })
    .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let enabled = board.enabled_layers().cu_stack();
    let probes: Vec<(i32, PcbLayerId, Vector2I)> = candidates
        .iter()
        .flat_map(|ix| {
            let pad = &board.footprints[ix.fp].pads[ix.pad];
            let (net, at) = (pad.connected.net_code, pad.pos);
            enabled.iter().map(move |&l| (net, l, at))
        })
        .collect();
    let Some(probe) = RuleProbe::build(board, project, &probes, width) else {
        return Vec::new();
    };
    let names = crate::netindex::NetIndex::build(board);
    let mut rows = Vec::new();
    for ix in candidates {
        if let Some(row) = floor_for_pad(board, &probe, &names, ix, width) {
            rows.push(row);
        }
    }
    rows
}

/// The floor verdict for one pad (see [`package_floor`]); `None` when some
/// layer has a point the connecting copper may use.
pub(crate) fn floor_for_pad(
    board: &Board,
    probe: &RuleProbe,
    names: &crate::netindex::NetIndex,
    ix: PadIdx,
    width: i32,
) -> Option<FloorRow> {
    let fp = &board.footprints[ix.fp];
    let pad = &fp.pads[ix.pad];
    let net = pad.connected.net_code;
    let snap = probe.snapshot();
    let pid = probe.item_id(&pad.item.uuid.as_string())?;
    let item = &snap.items[pid];
    let layers = flashed_layers(board, item);
    if layers.is_empty() {
        return None;
    }
    let others: Vec<(usize, usize)> = fp
        .pads
        .iter()
        .enumerate()
        .filter(|(qi, q)| *qi != ix.pad && q.connected.net_code != net)
        .filter_map(|(qi, q)| probe.item_id(&q.item.uuid.as_string()).map(|id| (qi, id)))
        .collect();
    let half = width / 2;
    let eps = snap.drc_epsilon;
    let mut out_layers = Vec::new();
    for layer in layers {
        let samples = pad_samples(item, layer);
        let mut free = vec![true; samples.len()];
        let mut blocks: Vec<FloorBlock> = Vec::new();
        for &(qi, qid) in &others {
            let q = &snap.items[qid];
            if !(q.layer_set.test(layer) && q.flash_layer(layer)) {
                continue;
            }
            let Some(rule) = probe.clearance(net, layer, qid) else { continue };
            // Too far away to rule out any point of the pad.
            if box_gap(&item.bbox, &q.bbox) >= rule.min_iu as i64 + half as i64 {
                continue;
            }
            let shapes = q.shape(layer);
            let mut blocked = 0usize;
            let mut farthest = 0i32;
            for (k, &s) in samples.iter().enumerate() {
                if track_end_blocked(shapes, s, half, rule.min_iu, eps) {
                    blocked += 1;
                    free[k] = false;
                }
                farthest = farthest.max(dist_to(shapes, s));
            }
            if blocked > 0 {
                let qpad = &fp.pads[qi];
                blocks.push(FloorBlock {
                    other_pad: format!("{}.{}", fp.reference(), qpad.number),
                    other_net: net_label(names, qpad.connected.net_code),
                    rule: rule.name,
                    required_mm: iu_mm(rule.min_iu),
                    farthest_mm: iu_mm(farthest),
                    blocked,
                });
            }
        }
        if free.iter().any(|&f| f) {
            return None; // this layer has a legal exit
        }
        // An exposed pad is often several pads sharing one number: name it once,
        // by the copy that rules out the most points.
        blocks.sort_by_key(|b| std::cmp::Reverse(b.blocked));
        let mut named: HashSet<String> = HashSet::new();
        blocks.retain(|b| named.insert(b.other_pad.clone()));
        out_layers.push(FloorLayer { layer: Lset::name(layer), blocks });
    }
    Some(FloorRow {
        pad: pad_label(board, ix),
        net: net_label(names, net),
        part_value: fp.value().to_string(),
        width_mm: iu_mm(width),
        layers: out_layers,
        max_width_mm: None,
    })
}

// ---------------------------------------------------------------------------
// Pad escape
// ---------------------------------------------------------------------------

/// What rules out a pad's track starts: one item and how many sample points it
/// blocks on its own.
#[derive(Clone, Debug)]
pub(crate) struct EscapeBlock {
    pub(crate) what: String,
    pub(crate) net: String,
    pub(crate) rule: String,
    pub(crate) required_mm: f64,
    /// The gap the blocker leaves to the pad's own copper.
    pub(crate) gap_mm: f64,
    pub(crate) blocked: usize,
}

/// Can a track of the probe width start on this pad, and get away from it, on
/// this layer?
#[derive(Clone, Debug)]
pub(crate) struct PadEscape {
    pub(crate) pad: String,
    pub(crate) layer: String,
    pub(crate) samples: usize,
    pub(crate) free: usize,
    /// The items that block the most sample points, worst first (at most 3).
    pub(crate) blocked_by: Vec<EscapeBlock>,
    /// How far (mm, beyond the pad's bounding box) the escape search looks.
    pub(crate) reach_mm: f64,
    /// Whether a legal track centreline leads from the pad to `reach_mm` away.
    /// `None` when no track can even start on the pad (`free == 0`).
    pub(crate) escapes: Option<bool>,
    /// When it does not escape: the copper bordering the region a track can
    /// reach, most cells walled first (at most 3) — what boxes the pad in.
    pub(crate) walls: Vec<EscapeBlock>,
}

impl PadEscape {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "pad": self.pad,
            "layer": self.layer,
            "samples": self.samples,
            "free": self.free,
            "blocked_by": self.blocked_by.iter().map(EscapeBlock::to_json).collect::<Vec<_>>(),
            "reach_mm": self.reach_mm,
            "escapes": self.escapes,
            "walls": self.walls.iter().map(EscapeBlock::to_json).collect::<Vec<_>>(),
        })
    }
}

impl EscapeBlock {
    fn to_json(&self) -> Value {
        json!({
            "what": self.what,
            "net": self.net,
            "rule": self.rule,
            "required_mm": self.required_mm,
            "gap_mm": self.gap_mm,
            "samples_blocked": self.blocked,
        })
    }

    /// `F.Cu track [GND] (rule 'X' 0.200 mm, 1.000 mm from the pad)`.
    pub(crate) fn one_line(&self) -> String {
        format!(
            "{} [{}] ({} {:.3} mm, {:.3} mm from the pad)",
            self.what, self.net, self.rule, self.required_mm, self.gap_mm
        )
    }
}

/// Test every sample point of pad `ix` on `layer` for a legal track start of
/// `width` IU: clearance to every other-net track, via, pad, zone fill and the
/// board edge, under the rules `probe` was built with (it must carry a probe
/// for the pad's net on `layer`). Then flood-fill the legal track-centre
/// positions outward from the pad (a grid at half the track width) to see
/// whether a track can get [`escape_reach`] away from it at all: a pad inside
/// a ring of foreign copper has legal start points but no way out. Reaching
/// the `toward` pad (the other end of the route, if it is on `layer`) counts as
/// getting out. `None` when the pad or the probe is missing.
pub(crate) fn pad_escape(
    board: &Board,
    probe: &RuleProbe,
    names: &crate::netindex::NetIndex,
    ix: PadIdx,
    layer: PcbLayerId,
    width: i32,
    toward: Option<PadIdx>,
) -> Option<PadEscape> {
    let pad = &board.footprints[ix.fp].pads[ix.pad];
    let net = pad.connected.net_code;
    probe.probe_ids.get(&(net, layer))?;
    let snap = probe.snapshot();
    let pid = probe.item_id(&pad.item.uuid.as_string())?;
    let item = &snap.items[pid];
    let samples = pad_samples(item, layer);
    let half = width / 2;
    let eps = snap.drc_epsilon;
    let reach = snap.drc_max_clearance.max(0) + width;
    let radius = escape_reach(snap.drc_max_clearance.max(0), width);

    // Every obstacle near the pad, with the clearance it needs.
    struct Obstacle {
        id: usize,
        shapes: Vec<OwnedShape>,
        fill: Option<ShapePolySet>,
        rule: Rule,
    }
    let mut search = item.bbox;
    search.inflate(radius);
    let mut obstacles: Vec<Obstacle> = Vec::new();
    for oid in snap.copper_tree.query(layer, &search, reach) {
        if oid == pid || probe.is_probe(oid) {
            continue;
        }
        let other = &snap.items[oid];
        if other.is_connected && other.net_code == net && net > 0 {
            continue;
        }
        if !(other.layer_set.test(layer) && other.flash_layer(layer)) {
            continue;
        }
        let Some(rule) = probe.clearance(net, layer, oid) else { continue };
        obstacles.push(Obstacle { id: oid, shapes: other.shape(layer).to_vec(), fill: None, rule });
    }
    // Zone fills of other nets (the router treats them as obstacles too). Only
    // fills that reach the pad's neighbourhood: a plane's fill polygon is large,
    // and colliding every sample point with every fill was most of the cost.
    let mut near = search;
    near.inflate(reach);
    let window = {
        let mut w = ShapePolySet::new();
        w.new_outline();
        for (x, y) in [
            (near.get_left(), near.get_top()),
            (near.get_right(), near.get_top()),
            (near.get_right(), near.get_bottom()),
            (near.get_left(), near.get_bottom()),
        ] {
            w.append_xy(x, y, -1, -1, true);
        }
        w
    };
    for other in &snap.items {
        if other.kind != KicadT::Zone {
            continue;
        }
        let Some(zi) = other.zone_idx else { continue };
        let zone = &snap.zones[zi];
        if zone.is_rule_area || (zone.net_code == net && net > 0) {
            continue;
        }
        let Some(fill) = zone.fills.get(&layer) else { continue };
        if fill.outline_count() == 0
            || !zone.fill_bboxes.get(&layer).map(|bb| bb.intersects(&near)).unwrap_or(true)
        {
            continue;
        }
        let Some(rule) = probe.clearance(net, layer, other.id) else { continue };
        // Clip the fill to the neighbourhood once. Everything a sample can
        // collide with lies inside it, and the new edges along the box sit
        // `reach` from the pad, beyond any clearance in play.
        let mut local = fill.clone_drop_triangulation();
        local.boolean_intersection(&window);
        if local.outline_count() == 0 {
            continue;
        }
        obstacles.push(Obstacle { id: other.id, shapes: Vec::new(), fill: Some(local), rule });
    }
    // The board edge, stroke forced to zero like the edge-clearance test.
    for other in &snap.items {
        if other.kind != KicadT::Shape
            || !other.layer_set.test(PcbLayerId::EdgeCuts)
            || !other.bbox.intersects(&near)
        {
            continue;
        }
        let Some(rule) = probe.constraint(DrcConstraintType::EdgeClearance, net, layer, other.id)
        else {
            continue;
        };
        let mut shapes = Vec::new();
        for s in other.default_shapes.iter() {
            match s {
                OwnedShape::Segment(seg) => shapes.push(OwnedShape::Segment(ShapeSegment::new(
                    seg.get_seg().a,
                    seg.get_seg().b,
                    0,
                ))),
                OwnedShape::Simple(simple) => {
                    let ch = simple.vertices();
                    for i in 0..ch.segment_count() {
                        let sg = ch.segment(i);
                        shapes.push(OwnedShape::Segment(ShapeSegment::new(sg.a, sg.b, 0)));
                    }
                }
                o => shapes.push(o.clone()),
            }
        }
        obstacles.push(Obstacle { id: other.id, shapes, fill: None, rule });
    }

    let pad_shapes = item.shape(layer);
    // Each obstacle's box grown by what it can block, for a cheap prefilter.
    let reach_box: Vec<kicad_math::box2::Box2I> = obstacles
        .iter()
        .map(|o| {
            let mut b = match &o.fill {
                Some(f) => f.bbox(0),
                None => snap.items[o.id].bbox,
            };
            if o.fill.is_none() && snap.items[o.id].kind == KicadT::Shape {
                // Edge primitives: the bbox of the zero-width copies.
                b = shapes_box(&o.shapes).unwrap_or(b);
            }
            b.inflate(o.rule.min_iu + half);
            b
        })
        .collect();
    // Which obstacles a track end centred at `p` collides with.
    let hits = |p: Vector2I, out: &mut Vec<usize>| {
        out.clear();
        let body = [OwnedShape::Circle(ShapeCircle::new(p, half))];
        for (k, o) in obstacles.iter().enumerate() {
            if !reach_box[k].contains(p) {
                continue;
            }
            let hit = match &o.fill {
                Some(fill) => {
                    collide_shapes_with_polyset(&body, fill, (o.rule.min_iu - eps).max(0)).is_some()
                }
                None => track_end_blocked(&o.shapes, p, half, o.rule.min_iu, eps),
            };
            if hit {
                out.push(k);
            }
        }
    };

    let mut free = 0usize;
    let mut tally: Vec<usize> = vec![0; obstacles.len()];
    let mut buf: Vec<usize> = Vec::new();
    for &p in &samples {
        hits(p, &mut buf);
        if buf.is_empty() {
            free += 1;
        }
        for &k in &buf {
            tally[k] += 1;
        }
    }

    // The flood fill: legal centreline positions on a grid over the search
    // window, seeded at the legal cells on (or within a cell of) the pad.
    let mut escapes = None;
    let mut wall_tally: Vec<usize> = vec![0; obstacles.len()];
    if free > 0 {
        let span = (search.get_right() as i64 - search.get_left() as i64)
            .max(search.get_bottom() as i64 - search.get_top() as i64);
        let pitch = (half.max(MIN_STEP_IU) as i64).max(span / ESCAPE_GRID_MAX).max(1) as i32;
        let cols = ((search.get_right() as i64 - search.get_left() as i64) / pitch as i64 + 1) as usize;
        let rows = ((search.get_bottom() as i64 - search.get_top() as i64) / pitch as i64 + 1) as usize;
        let at = |c: usize, r: usize| {
            Vector2I::new(search.get_left() + c as i32 * pitch, search.get_top() + r as i32 * pitch)
        };
        // 0 = unknown, 1 = legal, 2 = blocked.
        let mut state = vec![0u8; cols * rows];
        let mut b = Vec::new();
        let mut legal = |i: usize| -> bool {
            if state[i] == 0 {
                hits(at(i % cols, i / cols), &mut b);
                state[i] = if b.is_empty() { 1 } else { 2 };
            }
            state[i] == 1
        };
        // The other end of the route, when it is on this layer.
        let target: Option<std::rc::Rc<Vec<OwnedShape>>> = toward
            .filter(|t| *t != ix)
            .and_then(|t| probe.item_id(&board.footprints[t.fp].pads[t.pad].item.uuid.as_string()))
            .map(|id| &snap.items[id])
            .filter(|it| it.layer_set.test(layer) && it.flash_layer(layer))
            .map(|it| it.shape(layer).clone());
        let mut queue: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        let mut seen = vec![false; cols * rows];
        for r in 0..rows {
            for c in 0..cols {
                let i = r * cols + c;
                if shapes_collide_point(pad_shapes, at(c, r), pitch) && legal(i) {
                    seen[i] = true;
                    queue.push_back(i);
                }
            }
        }
        // No grid cell on the pad is legal although a sample was (a pad
        // smaller than the grid): say nothing rather than guess.
        let unseeded = queue.is_empty();
        let mut esc = false;
        while let Some(i) = queue.pop_front() {
            let (c, r) = (i % cols, i / cols);
            if c == 0
                || r == 0
                || c + 1 == cols
                || r + 1 == rows
                || target.as_ref().map(|t| shapes_collide_point(t, at(c, r), pitch)).unwrap_or(false)
            {
                esc = true;
                break;
            }
            for j in [i - 1, i + 1, i - cols, i + cols] {
                if seen[j] {
                    continue;
                }
                seen[j] = true;
                if legal(j) {
                    queue.push_back(j);
                }
            }
        }
        // Boxed in: tally what blocks the cells bordering the region reached.
        if !esc {
            let mut b = Vec::new();
            for i in 0..cols * rows {
                if state[i] != 2 {
                    continue;
                }
                let (c, r) = (i % cols, i / cols);
                let touches = [(c > 0, i.wrapping_sub(1)), (c + 1 < cols, i + 1),
                    (r > 0, i.wrapping_sub(cols)), (r + 1 < rows, i + cols)]
                    .iter()
                    .any(|&(ok, j)| ok && state[j] == 1 && seen[j]);
                if touches {
                    hits(at(c, r), &mut b);
                    for &k in &b {
                        wall_tally[k] += 1;
                    }
                }
            }
        }
        if !unseeded {
            escapes = Some(esc);
        }
    }

    let describe = |k: usize, count: usize| {
        let o = &obstacles[k];
        let other = &snap.items[o.id];
        let gap = match &o.fill {
            Some(fill) => collide_shapes_with_polyset(pad_shapes, fill, i32::MAX / 4)
                .map(|(d, _)| d)
                .unwrap_or(0),
            None => collide_shape_lists(pad_shapes, &o.shapes, i32::MAX / 4)
                .map(|(d, _)| d)
                .unwrap_or(0),
        };
        EscapeBlock {
            what: describe_item(snap, other, layer),
            net: if other.kind == KicadT::Shape {
                "<board edge>".to_string()
            } else {
                net_label(names, other.net_code)
            },
            rule: o.rule.name.clone(),
            required_mm: iu_mm(o.rule.min_iu),
            gap_mm: iu_mm(gap),
            blocked: count,
        }
    };
    let top = |t: &[usize]| -> Vec<EscapeBlock> {
        let mut order: Vec<usize> = (0..t.len()).filter(|&k| t[k] > 0).collect();
        order.sort_by_key(|&k| std::cmp::Reverse(t[k]));
        // Several pieces of one net's copper read the same: name each once,
        // with their counts summed.
        let mut out: Vec<EscapeBlock> = Vec::new();
        for k in order {
            let b = describe(k, t[k]);
            match out.iter_mut().find(|o| o.what == b.what && o.net == b.net) {
                Some(o) => {
                    o.blocked += b.blocked;
                    o.gap_mm = o.gap_mm.min(b.gap_mm);
                }
                None => out.push(b),
            }
        }
        out.truncate(3);
        out
    };
    let blocked_by = top(&tally);
    let walls = if escapes == Some(false) { top(&wall_tally) } else { Vec::new() };
    Some(PadEscape {
        pad: pad_label(board, ix),
        layer: Lset::name(layer),
        samples: samples.len(),
        free,
        blocked_by,
        reach_mm: iu_mm(radius),
        escapes,
        walls,
    })
}

/// How far beyond a pad's bounding box the escape search looks: the blocker
/// probe distance `route` reports within, or far enough to clear the largest
/// clearance plus two track widths if that is more.
pub(crate) fn escape_reach(max_clearance: i32, width: i32) -> i32 {
    (2_000_000).max(max_clearance.saturating_add(width.saturating_mul(2)))
}

/// The grid of the escape search is at most this many cells a side.
const ESCAPE_GRID_MAX: i64 = 160;

/// Bounding box of a list of segment/arc/circle shapes.
fn shapes_box(shapes: &[OwnedShape]) -> Option<kicad_math::box2::Box2I> {
    let mut pts: Vec<Vector2I> = Vec::new();
    for s in shapes {
        match s {
            OwnedShape::Segment(seg) => {
                pts.push(seg.get_seg().a);
                pts.push(seg.get_seg().b);
            }
            OwnedShape::Circle(c) => {
                let r = c.get_radius();
                let p = c.get_center();
                pts.push(Vector2I::new(p.x - r, p.y - r));
                pts.push(Vector2I::new(p.x + r, p.y + r));
            }
            _ => return None,
        }
    }
    let (x0, y0) = (pts.iter().map(|p| p.x).min()?, pts.iter().map(|p| p.y).min()?);
    let (x1, y1) = (pts.iter().map(|p| p.x).max()?, pts.iter().map(|p| p.y).max()?);
    Some(kicad_math::box2::Box2I::by_corners(Vector2I::new(x0, y0), Vector2I::new(x1, y1)))
}

/// `F.Cu zone`, `F.Cu pad C412.2`, `F.Cu track`, `via`, `board edge`.
fn describe_item(snap: &BoardSnapshot, it: &AdapterItem, layer: PcbLayerId) -> String {
    let l = Lset::name(layer);
    match it.kind {
        KicadT::Pad => {
            let r = it.parent_fp.map(|f| snap.footprints[f].reference.clone()).unwrap_or_default();
            let n = it.pad.as_ref().map(|p| p.number.clone()).unwrap_or_default();
            format!("{l} pad {r}.{n}")
        }
        KicadT::Zone => format!("{l} zone"),
        KicadT::Via => "via".to_string(),
        KicadT::Arc => format!("{l} arc"),
        KicadT::Shape => "board edge".to_string(),
        _ => format!("{l} track"),
    }
}

// ---------------------------------------------------------------------------
// Clearance-override audit
// ---------------------------------------------------------------------------

/// A footprint (or pad) whose clearance override is smaller than a rule it
/// silently replaces.
#[derive(Clone, Debug)]
pub(crate) struct OverrideWarning {
    pub(crate) reference: String,
    /// `footprint` or `pad`.
    pub(crate) source: &'static str,
    pub(crate) override_mm: f64,
    /// The largest rule value the override replaces, and that rule.
    pub(crate) rule: String,
    pub(crate) rule_mm: f64,
    /// The other net that rule would apply to, preferring one with copper
    /// near the pad (`against_nearby`).
    pub(crate) against_net: String,
    pub(crate) against_nearby: bool,
    /// Pad numbers (deduplicated: an exposed pad is often several pads with one
    /// number) and how many pads that is.
    pub(crate) pads: Vec<String>,
    pub(crate) pad_count: usize,
}

impl OverrideWarning {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "ref": self.reference,
            "source": self.source,
            "override_mm": self.override_mm,
            "rule": self.rule,
            "rule_mm": self.rule_mm,
            "against_net": self.against_net,
            "against_nearby": self.against_nearby,
            "pads": self.pads,
            "pad_count": self.pad_count,
        })
    }

    /// "U103: footprint clearance 0.200 mm overrides rule 'HV-GND outer'
    /// (2.500 mm, e.g. against GND) for 7 pads".
    pub(crate) fn one_line(&self) -> String {
        let pads = if self.source == "pad" {
            format!("pad {}", self.pads.join(", "))
        } else {
            format!("{} pad(s)", self.pad_count)
        };
        format!(
            "{}: {} clearance {:.3} mm overrides {} ({:.3} mm, e.g. against {}) for {pads} — \
             DRC and the router use the override",
            self.reference, self.source, self.override_mm, self.rule, self.rule_mm, self.against_net
        )
    }
}

/// How far past the rule distance another net's copper still counts as "near"
/// a pad for the override warning (2 mm).
const NEAR_MARGIN_IU: i32 = 2_000_000;

/// Does `net` have a pad centre or track within `dist` IU of `p`?
fn net_near(board: &Board, net: i32, p: Vector2I, dist: i32) -> bool {
    let d = dist as f64;
    let close = |q: Vector2I| ((q.x - p.x) as f64).hypot((q.y - p.y) as f64) <= d;
    board.footprints.iter().flat_map(|f| &f.pads).any(|q| q.connected.net_code == net && close(q.pos))
        || board.tracks.iter().any(|t| {
            if crate::route::track_net(t) != net {
                return false;
            }
            let (a, b) = match t {
                TrackItem::Track(x) => (x.start, x.end),
                TrackItem::Arc(x) => (x.track.start, x.track.end),
                TrackItem::Via(x) => (x.track.start, x.track.start),
            };
            kicad_math::seg::Seg::new(a, b).distance(p) as f64 <= d
        })
}

/// (footprint, pad net, layer, other net) — what an override check's rule
/// outcome depends on for the usual rule conditions.
type OverrideKey = (usize, i32, PcbLayerId, i32);

/// Every pad clearance override (the pad's own `(clearance …)`, else its
/// footprint's) that is smaller than the clearance the board's rules would
/// require between that pad and copper of some other net on the board.
/// KiCad's `EvalRules` lets the override win over every custom rule (only the
/// board minimum clamps it), which is the parity-correct behaviour and also how
/// a stock footprint's `(clearance 0.2)` silently relaxes a 2.5 mm HV rule.
pub(crate) fn override_warnings(board: &Board, project: Option<&Value>) -> Vec<OverrideWarning> {
    // Pads with an override, and the source of it.
    let mut overridden: Vec<(PadIdx, i32, &'static str)> = Vec::new();
    for (fi, fp) in board.footprints.iter().enumerate() {
        for (pi, pad) in fp.pads.iter().enumerate() {
            if let Some(v) = pad.local_clearance() {
                overridden.push((PadIdx::new(fi, pi), v, "pad"));
            } else if let Some(v) = fp.clearance {
                overridden.push((PadIdx::new(fi, pi), v, "footprint"));
            }
        }
    }
    if overridden.is_empty() {
        return Vec::new();
    }
    // One probe per (other net, layer). Nets are taken from the board's copper
    // (pads, tracks, zones), not just the net table, so the check is about nets
    // that actually exist on the board.
    let mut nets: BTreeMap<i32, Vector2I> = BTreeMap::new();
    for fp in &board.footprints {
        for pad in &fp.pads {
            if pad.connected.net_code > 0 {
                nets.entry(pad.connected.net_code).or_insert(pad.pos);
            }
        }
    }
    for t in &board.tracks {
        let code = crate::route::track_net(t);
        let at = match t {
            TrackItem::Track(x) => x.start,
            TrackItem::Arc(x) => x.track.start,
            TrackItem::Via(x) => x.track.start,
        };
        if code > 0 {
            nets.entry(code).or_insert(at);
        }
    }
    let layers = board.enabled_layers().cu_stack();
    let probes: Vec<(i32, PcbLayerId, Vector2I)> = nets
        .iter()
        .flat_map(|(&n, &at)| layers.iter().map(move |&l| (n, l, at)))
        .collect();
    let Some(probe) = RuleProbe::build(board, project, &probes, 0) else {
        return Vec::new();
    };
    let names = crate::netindex::NetIndex::build(board);
    let snap = probe.snapshot();
    // The board minimum that clamps an override, with the project's design
    // settings applied as the DRC applies them.
    let min_clearance = {
        let mut bds = board.design_settings.clone();
        if let Some(doc) = project {
            kicad_drc::board_adapter::apply_project_design_settings(&mut bds, doc);
        }
        bds.min_clearance
    };

    // The rule outcome only depends on the pad's net, layers and footprint for
    // the usual conditions, so cache by (footprint, pad net, layer, other net).
    let mut cache: HashMap<OverrideKey, Option<(i32, String)>> = HashMap::new();
    // (footprint, source) -> warning under construction.
    let mut by_fp: BTreeMap<(usize, &'static str, String), OverrideWarning> = BTreeMap::new();
    for (ix, value, source) in overridden {
        let fp = &board.footprints[ix.fp];
        let pad = &fp.pads[ix.pad];
        let Some(pid) = probe.item_id(&pad.item.uuid.as_string()) else { continue };
        let item = &snap.items[pid];
        let mut without = item.drc.clone();
        without.clearance_override = None;
        let effective = value.max(min_clearance);
        let pad_net = pad.connected.net_code;
        // (has copper near this pad, rule value, rule name, other net): a net
        // that is actually next to the pad is the one worth naming.
        let mut worst: Option<(bool, i32, String, i32)> = None;
        for layer in flashed_layers(board, item) {
            for &other in nets.keys() {
                if other == pad_net && pad_net > 0 {
                    continue;
                }
                let key = (ix.fp, pad_net, layer, other);
                let hit = cache
                    .entry(key)
                    .or_insert_with(|| {
                        let probe_id = *probe.probe_ids.get(&(other, layer))?;
                        let c = probe.prepared.engine.eval_rules(
                            DrcConstraintType::Clearance,
                            Some(&snap.items[probe_id].drc),
                            Some(&without),
                            layer,
                        );
                        if c.severity() == Severity::Ignore {
                            return None;
                        }
                        Some((c.value().min(), c.name()))
                    })
                    .clone();
                if let Some((v, name)) = hit {
                    if v > effective {
                        let near = net_near(board, other, pad.pos, v.saturating_add(NEAR_MARGIN_IU));
                        if worst.as_ref().map(|w| (near, v) > (w.0, w.1)).unwrap_or(true) {
                            worst = Some((near, v, name, other));
                        }
                    }
                }
            }
        }
        let Some((near, v, name, other)) = worst else { continue };
        // Group pad-level overrides per pad, footprint-level ones per footprint.
        let key_extra = if source == "pad" { pad.number.clone() } else { String::new() };
        let w = by_fp.entry((ix.fp, source, key_extra)).or_insert_with(|| OverrideWarning {
            reference: fp.reference().to_string(),
            source,
            override_mm: iu_mm(value),
            rule: name.clone(),
            rule_mm: iu_mm(v),
            against_net: net_label(&names, other),
            against_nearby: near,
            pads: Vec::new(),
            pad_count: 0,
        });
        if (near, iu_mm(v)) > (w.against_nearby, w.rule_mm) {
            w.rule = name;
            w.rule_mm = iu_mm(v);
            w.against_net = net_label(&names, other);
            w.against_nearby = near;
        }
        if !w.pads.contains(&pad.number) {
            w.pads.push(pad.number.clone());
        }
        w.pad_count += 1;
    }
    by_fp.into_values().collect()
}
