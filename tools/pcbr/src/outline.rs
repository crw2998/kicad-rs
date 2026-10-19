//! `outline` — change the board outline after `init`, and record the board-edge
//! decisions (`--allow-offboard`) every later command should see. [R3-12, R3-44]
//!
//! ## Why this exists
//!
//! `--outline WxH` used to exist only on `init`, and `init` rebuilds the board
//! from the netlist — so re-running it threw away placement, routing and pours.
//! One field-test agent shipped a 40x30 mm board around 26x12 mm of circuit
//! because shrinking it meant starting over; another survived only because it
//! had kept its whole placement in a JSON file.
//!
//! ## What it does (and deliberately does not)
//!
//! * **Rectangles only.** `--size WxH [--origin X,Y]`, `--rect x0,y0,x1,y1`, or
//!   `--fit [--margin M]` (the tightest rectangle around every footprint, all
//!   copper and every zone that is not simply drawn to the board edge, plus a
//!   margin, rounded OUTWARD to 0.1 mm). The new outline is four Edge.Cuts
//!   segments, exactly what `init` draws.
//! * **Refuses rather than strands.** A new outline that would leave any
//!   footprint (pads + graphics, the extent `place-check`'s `offboard` uses),
//!   track, arc, via or copper pad outside it — or put copper inside the
//!   board's `copper_edge_clearance` band — is REFUSED, naming every offending
//!   item, and nothing is written. The comparison is against the CURRENT
//!   outline: an item that already violates today is listed as `pre_existing`
//!   and does not block (the resize does not make it worse), so `drc` can never
//!   get worse through this command. Parts declared with `--allow-offboard`
//!   are exempt — hanging over the edge is their declared job.
//! * **An outline that is not a plain rectangle is not touched.** An Edge.Cuts
//!   item that touches the outline's bounding box without lying ON it (a rounded
//!   corner, a notch) means the outline is not rectangular; `outline` refuses
//!   rather than silently squaring it off. Interior cut-outs (Edge.Cuts shapes
//!   strictly inside) are kept and must stay inside the new outline.
//!
//! ## Zones (the decision, and why)
//!
//! Zone outlines are usually drawn to the board edge (`zone` defaults to the
//! Edge.Cuts rectangle), so a resize has to do something with them:
//!
//! * every zone outline is CLIPPED to the new rectangle (a polygon hanging off
//!   the board is harmless to KiCad's filler, but it is stale geometry that
//!   reads as "this pour covers 40x30" to anyone inspecting `zones`);
//! * a zone that reached ALL FOUR edges of the old outline — a board-wide pour —
//!   additionally GROWS into any area the new outline adds, so enlarging the
//!   board keeps the plane board-wide instead of leaving a bare strip;
//! * a zone with NOTHING left inside the new outline is an item stranded
//!   off-board: the resize is refused, naming it;
//! * every pour that was filled is REFILLED against the new edge (the old fill
//!   still hugs the old edge, and a stale fill is exactly what `drc` would
//!   flag). The refill uses `fill`'s engine and the sibling project's net
//!   classes. Keepout (rule-area) zones are clipped but never grown.
//!
//! ## `--allow-offboard` (R3-44)
//!
//! A deliberate board-edge part (an edge connector, a castellated module) used
//! to be declarable only as a `place-check` flag, so the decision was invisible
//! to `drc`/`status`/`score` and lost between commands. `outline --allow-offboard
//! J1 --reason "USB-C overhang"` RECORDS it in the board file itself, as the
//! board property `pcbr_allow_offboard` (a KiCad board text-variable, which
//! KiCad keeps on save; the value is a JSON object `{ref: reason}`). Every later
//! `place-check` honours it; `drc` ANNOTATES the edge violations on the declared
//! part (they are still counted — a documented decision annotates, it never
//! hides); `status` and `score` list the decision and how many DRC errors sit on
//! it. `--clear-offboard J1` (or `all`) removes it.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use kicad_drc::KicadT;
use kicad_eda::eda_shape::ShapeT;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::PcbLayerId;

use crate::geom::Rect;
use crate::load::{die, iu_mm, load};
use crate::route::{mm_to_iu, write_board};
use crate::state_tag;

/// The board property (KiCad board text-variable) the `--allow-offboard`
/// decisions live in. A single key whose value is a JSON object `{ref: reason}`,
/// so the board file gains one tidy line. No `:` or `.` in the name — KiCad's
/// `${REF:FIELD}` cross-reference syntax would read those.
pub(crate) const OFFBOARD_PROP: &str = "pcbr_allow_offboard";

/// Tolerance (mm) for "no worse than before" / "on the boundary" comparisons.
const TOL_MM: f64 = 0.0005;

/// The declared `--allow-offboard` parts: ref → reason (reason may be empty).
/// A malformed property is reported on stderr and treated as "none declared"
/// (it must never make a read-only command die).
pub(crate) fn declared_offboard(board: &Board) -> BTreeMap<String, String> {
    let Some(raw) = board.properties.get(OFFBOARD_PROP) else {
        return BTreeMap::new();
    };
    match serde_json::from_str::<BTreeMap<String, String>>(raw) {
        Ok(m) => m,
        Err(e) => {
            eprintln!(
                "pcbr: WARNING — board property {OFFBOARD_PROP} is not a JSON object of \
                 ref->reason ({e}); ignoring it. Re-declare with `pcbr outline --allow-offboard`."
            );
            BTreeMap::new()
        }
    }
}

fn store_declared_offboard(board: &mut Board, map: &BTreeMap<String, String>) {
    if map.is_empty() {
        board.properties.remove(OFFBOARD_PROP);
    } else {
        let text = serde_json::to_string(map).unwrap_or_else(|e| die(&format!("encode {OFFBOARD_PROP}: {e}")));
        board.properties.insert(OFFBOARD_PROP.to_string(), text);
    }
}

// ---------------------------------------------------------------------------
// R3-44: annotation of DRC violations on declared parts
// ---------------------------------------------------------------------------

/// uuid → footprint ref for every item a footprint owns (the footprint itself,
/// its pads, fields, graphics and keepout zones) — so a DRC affected item can be
/// traced to its part.
pub(crate) struct FootprintOwners {
    by_uuid: std::collections::HashMap<String, String>,
}

impl FootprintOwners {
    pub(crate) fn build(board: &Board) -> FootprintOwners {
        use kicad_pcb::footprint::FootprintGraphicItem;
        let mut by_uuid = std::collections::HashMap::new();
        for fp in &board.footprints {
            let r = fp.reference().to_string();
            by_uuid.insert(fp.item.uuid.as_string(), r.clone());
            for p in &fp.pads {
                by_uuid.insert(p.item.uuid.as_string(), r.clone());
            }
            for f in &fp.fields {
                by_uuid.insert(f.text.item.uuid.as_string(), r.clone());
            }
            for g in &fp.drawings {
                let id = match g {
                    FootprintGraphicItem::Shape(s) => s.item.uuid,
                    FootprintGraphicItem::Text(t) => t.item.uuid,
                    _ => continue,
                };
                by_uuid.insert(id.as_string(), r.clone());
            }
            for z in &fp.zones {
                by_uuid.insert(z.item.uuid.as_string(), r.clone());
            }
        }
        FootprintOwners { by_uuid }
    }
}

/// Is this DRC type one a deliberate board-edge overhang produces? Only these
/// are annotated: a declared edge connector's pad that SHORTS a neighbour is
/// still an ordinary, un-annotated error.
fn is_edge_type(settings_key: &str) -> bool {
    settings_key.contains("edge")
}

/// The declared-offboard part a violation is about, if any: an EDGE-type
/// violation with an affected item owned by a declared ref. Returns
/// `(ref, reason)`.
pub(crate) fn offboard_annotation(
    v: &kicad_drc::ResolvedViolation,
    owners: &FootprintOwners,
    declared: &BTreeMap<String, String>,
) -> Option<(String, String)> {
    if declared.is_empty() || !is_edge_type(v.item.settings_key()) {
        return None;
    }
    v.affected.iter().find_map(|a| {
        let r = owners.by_uuid.get(&a.uuid)?;
        declared.get(r).map(|reason| (r.clone(), reason.clone()))
    })
}

/// The `offboard_decisions` block `status`/`score` report: one row per declared
/// part with the number of DRC errors/warnings annotated on it. Those
/// violations are STILL in `drc_errors` — this only says which of them are the
/// consequence of a documented decision.
pub(crate) fn offboard_decisions_json(
    board: &Board,
    violations: &[kicad_drc::ResolvedViolation],
) -> (Vec<Value>, usize) {
    use kicad_drc::drc_rule::Severity;
    let declared = declared_offboard(board);
    if declared.is_empty() {
        return (Vec::new(), 0);
    }
    let owners = FootprintOwners::build(board);
    let mut errs: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for v in violations {
        if let Some((r, _)) = offboard_annotation(v, &owners, &declared) {
            let e = errs.entry(r).or_default();
            match v.severity {
                Severity::Error => e.0 += 1,
                Severity::Warning => e.1 += 1,
                _ => {}
            }
        }
    }
    let mut total_err = 0;
    let rows = declared
        .iter()
        .map(|(r, reason)| {
            let (e, w) = errs.get(r).copied().unwrap_or((0, 0));
            total_err += e;
            json!({
                "ref": r,
                "reason": reason,
                "on_board": board.footprints.iter().any(|f| f.reference() == r),
                "drc_errors": e,
                "drc_warnings": w,
            })
        })
        .collect();
    (rows, total_err)
}

/// One text line summarising the declared decisions for `status`/`score`, or
/// `None` when nothing is declared.
pub(crate) fn offboard_decisions_line(rows: &[Value]) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let parts: Vec<String> = rows
        .iter()
        .map(|r| {
            let reason = r["reason"].as_str().unwrap_or("");
            format!(
                "{}{} ({} DRC error(s) on it)",
                r["ref"].as_str().unwrap_or(""),
                if reason.is_empty() { String::new() } else { format!(" \"{reason}\"") },
                r["drc_errors"].as_u64().unwrap_or(0)
            )
        })
        .collect();
    Some(format!(
        "declared offboard (outline --allow-offboard): {} — these errors are STILL counted above",
        parts.join(", ")
    ))
}

// ---------------------------------------------------------------------------
// the outline command
// ---------------------------------------------------------------------------

/// The parsed `outline` request.
pub struct OutlineOpts<'a> {
    pub size: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub rect: Option<&'a str>,
    pub fit: bool,
    pub margin: Option<f64>,
    pub allow_offboard: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub clear_offboard: Option<&'a str>,
    pub dry_run: bool,
    pub out: Option<&'a str>,
    pub json: bool,
}

/// Default `--fit` margin (mm).
const DEFAULT_MARGIN_MM: f64 = 1.0;

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn rect_json(r: &Rect) -> Value {
    json!([round3(r.x0), round3(r.y0), round3(r.x1), round3(r.y1)])
}

fn box_rect(b: &kicad_math::box2::Box2I) -> Rect {
    Rect::new(iu_mm(b.get_left()), iu_mm(b.get_top()), iu_mm(b.get_right()), iu_mm(b.get_bottom()))
}

fn parse_pair(s: &str, sep: char, what: &str) -> (f64, f64) {
    let (a, b) = s
        .split_once(sep)
        .unwrap_or_else(|| die(&format!("{what} wants two numbers separated by '{sep}' (got {s:?})")));
    let p = |t: &str| {
        t.trim()
            .parse::<f64>()
            .unwrap_or_else(|_| die(&format!("bad number {t:?} in {what}")))
    };
    (p(a), p(b))
}

/// How the board's current Edge.Cuts break down.
struct EdgeCuts {
    /// Bounding rectangle of all board-level Edge.Cuts, if any.
    bbox: Option<Rect>,
    /// Indices into `board.drawings` of items lying ON the bbox boundary (the
    /// rectangular outline that gets replaced).
    boundary: Vec<usize>,
    /// Interior cut-outs (strictly inside), with their bboxes.
    interior: Vec<(usize, Rect)>,
    /// Items touching the boundary without lying on it — the outline is not a
    /// plain rectangle.
    irregular: Vec<String>,
}

fn classify_edge_cuts(board: &Board) -> EdgeCuts {
    let bbox = Rect::from_edge_cuts(board);
    let mut ec = EdgeCuts { bbox, boundary: Vec::new(), interior: Vec::new(), irregular: Vec::new() };
    let Some(ob) = bbox else { return ec };
    let on = |v: f64, edge: f64| (v - edge).abs() <= TOL_MM;
    for (i, d) in board.drawings.iter().enumerate() {
        let BoardDrawingItem::Shape(sh) = d else { continue };
        if sh.item.layer != PcbLayerId::EdgeCuts {
            continue;
        }
        let s = &sh.shape;
        let (sx, sy, ex, ey) = (iu_mm(s.start.x), iu_mm(s.start.y), iu_mm(s.end.x), iu_mm(s.end.y));
        let mut r = Rect::empty();
        r.add_shape(s);
        let on_boundary = match s.shape {
            ShapeT::Segment => {
                (on(sx, ob.x0) && on(ex, ob.x0))
                    || (on(sx, ob.x1) && on(ex, ob.x1))
                    || (on(sy, ob.y0) && on(ey, ob.y0))
                    || (on(sy, ob.y1) && on(ey, ob.y1))
            }
            ShapeT::Rectangle => {
                on(r.x0, ob.x0) && on(r.y0, ob.y0) && on(r.x1, ob.x1) && on(r.y1, ob.y1)
            }
            _ => false,
        };
        if on_boundary {
            ec.boundary.push(i);
            continue;
        }
        let touches = on(r.x0, ob.x0) || on(r.y0, ob.y0) || on(r.x1, ob.x1) || on(r.y1, ob.y1);
        if touches {
            ec.irregular.push(format!(
                "{:?} on Edge.Cuts at ({:.3},{:.3})-({:.3},{:.3})",
                s.shape, r.x0, r.y0, r.x1, r.y1
            ));
        } else {
            ec.interior.push((i, r));
        }
    }
    ec
}

/// One copper item's extent, for the edge-band check and `--fit`.
struct CopperExtent {
    what: String,
    bbox: Rect,
    /// Owning footprint ref (pads only).
    owner: Option<String>,
}

/// Every copper pad / track / arc / via with its exact effective-shape bbox, as
/// the DRC snapshot computes it (the same shapes `copper_edge_clearance` tests).
fn copper_extents(board: &Board, project: Option<&Value>) -> Vec<CopperExtent> {
    use kicad_drc::board_adapter::prepare_drc;
    let prepared = prepare_drc(board, project, crate::netclass::rules_text(project), true)
        .unwrap_or_else(|e| die(&format!("outline: prepare_drc: {}", e.join("; "))));
    let snap = &prepared.snapshot;
    let idx = crate::netindex::NetIndex::build(board);
    let net_name = |code: i32| if code > 0 { idx.code_name(code) } else { "<no net>".to_string() };

    // uuid → human label from the board model.
    let mut label: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for fp in &board.footprints {
        for p in &fp.pads {
            label.insert(
                p.item.uuid.as_string(),
                format!("pad {}.{} [{}]", fp.reference(), p.number, net_name(p.connected.net_code)),
            );
        }
    }
    for t in &board.tracks {
        let (uuid, text) = match t {
            TrackItem::Track(s) => (
                s.item.uuid.as_string(),
                format!(
                    "track {} {} ({:.3},{:.3})-({:.3},{:.3}) w={:.3}",
                    net_name(s.connected.net_code),
                    Lset::name(s.item.layer),
                    iu_mm(s.start.x),
                    iu_mm(s.start.y),
                    iu_mm(s.end.x),
                    iu_mm(s.end.y),
                    iu_mm(s.width)
                ),
            ),
            TrackItem::Arc(a) => (
                a.track.item.uuid.as_string(),
                format!(
                    "arc {} {} ({:.3},{:.3})-({:.3},{:.3})",
                    net_name(a.track.connected.net_code),
                    Lset::name(a.track.item.layer),
                    iu_mm(a.track.start.x),
                    iu_mm(a.track.start.y),
                    iu_mm(a.track.end.x),
                    iu_mm(a.track.end.y)
                ),
            ),
            TrackItem::Via(v) => (
                v.track.item.uuid.as_string(),
                format!(
                    "via {} at ({:.3},{:.3})",
                    net_name(v.track.connected.net_code),
                    iu_mm(v.track.start.x),
                    iu_mm(v.track.start.y)
                ),
            ),
        };
        label.insert(uuid, text);
    }

    let board_cu = snap.board_copper_layers;
    let mut out = Vec::new();
    for it in &snap.items {
        if !matches!(it.kind, KicadT::Pad | KicadT::Trace | KicadT::Arc | KicadT::Via) {
            continue;
        }
        // A pad with no copper (NPTH mounting hole, paste-only pad) is not
        // copper; its extent is covered by the footprint check.
        if (it.layer_set & board_cu).iter().next().is_none() {
            continue;
        }
        // NOTE(kicad parity): the edge-clearance provider skips castellated and
        // edge-connector (`connect`) pads — they sit on the edge by design — so
        // they neither block a resize nor drive `--fit` outward here either.
        if let Some(pad) = &it.pad {
            use kicad_pcb::padstack::{PadAttrib, PadProp};
            if pad.property == PadProp::Castellated || pad.attribute == PadAttrib::Conn {
                continue;
            }
        }
        let owner = it.parent_fp.map(|f| snap.footprints[f].reference.clone());
        out.push(CopperExtent {
            what: label.get(&it.uuid).cloned().unwrap_or_else(|| format!("{:?} {}", it.kind, it.uuid)),
            bbox: box_rect(&it.bbox),
            owner,
        });
    }
    out
}

/// Worst per-side shortfall of `r` against `edge_cl` inside `ob`: returns
/// `(deficit_mm, side, clearance_mm)` where `clearance_mm` is the distance
/// from `r` to that edge (negative = outside) and `deficit = edge_cl -
/// clearance` (positive = violates).
fn worst_side(r: &Rect, ob: &Rect, edge_cl: f64) -> (f64, &'static str, f64) {
    let mut worst = (f64::NEG_INFINITY, "left", 0.0);
    for (side, d) in [
        ("left", r.x0 - ob.x0),
        ("top", r.y0 - ob.y0),
        ("right", ob.x1 - r.x1),
        ("bottom", ob.y1 - r.y1),
    ] {
        let deficit = edge_cl - d;
        if deficit > worst.0 {
            worst = (deficit, side, d);
        }
    }
    worst
}

/// A rectangle as a one-outline `ShapePolySet` (IU).
fn rect_poly(r: &Rect) -> ShapePolySet {
    let mut p = ShapePolySet::new();
    p.new_outline();
    for (x, y) in [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)] {
        p.append(Vector2I::new(mm_to_iu(x), mm_to_iu(y)));
    }
    p
}

/// Is `z` a board-wide pour — does its outline reach all four edges of `ob`?
fn reaches_all_edges(z: &kicad_pcb::zone::Zone, ob: &Rect) -> bool {
    let zb = box_rect(&z.poly.bbox(0));
    zb.x0 <= ob.x0 + TOL_MM && zb.y0 <= ob.y0 + TOL_MM && zb.x1 >= ob.x1 - TOL_MM && zb.y1 >= ob.y1 - TOL_MM
}

fn zone_label(board: &Board, i: usize) -> String {
    let z = &board.zones[i];
    let idx = crate::netindex::NetIndex::build(board);
    let net = if z.connected.net_code > 0 { idx.code_name(z.connected.net_code) } else { String::new() };
    let layers: Vec<String> = z.layer_set.iter().map(Lset::name).collect();
    format!(
        "zone #{i}{} net={} layers={}",
        if z.is_rule_area { " (keepout)" } else { "" },
        if net.is_empty() { "-" } else { &net },
        layers.join(",")
    )
}

/// The `--fit` rectangle: the bbox of every (non-declared) footprint extent,
/// every interior cut-out and every zone that is not a board-wide pour, grown
/// by `margin`; united with every copper item grown by the copper-to-edge
/// clearance (so the fit is always DRC-legal for copper); rounded outward to
/// 0.1 mm. Also returns, per side (left, top, right, bottom), the item that
/// sets it — so an agent that wants it tighter knows what to move (a lone
/// stitching via is the usual answer).
fn fit_rect(
    board: &Board,
    copper: &[CopperExtent],
    ec: &EdgeCuts,
    declared: &BTreeMap<String, String>,
    margin: f64,
    edge_cl: f64,
) -> Option<(Rect, [String; 4])> {
    // (grown rect, label) candidates.
    let mut cands: Vec<(Rect, String)> = Vec::new();
    let grow = |r: &Rect, d: f64| Rect::new(r.x0 - d, r.y0 - d, r.x1 + d, r.y1 + d);
    for fp in &board.footprints {
        if declared.contains_key(fp.reference()) {
            continue;
        }
        let b = crate::place::footprint_bbox(fp);
        cands.push((grow(&b, margin), format!("footprint {} (pads + graphics)", fp.reference())));
    }
    for c in copper {
        if c.owner.as_ref().is_some_and(|o| declared.contains_key(o)) {
            continue;
        }
        cands.push((grow(&c.bbox, margin.max(edge_cl)), c.what.clone()));
    }
    for (_, r) in &ec.interior {
        cands.push((grow(r, margin), "interior Edge.Cuts cut-out".to_string()));
    }
    for (i, z) in board.zones.iter().enumerate() {
        if let Some(ob) = &ec.bbox {
            if reaches_all_edges(z, ob) {
                continue;
            }
        }
        cands.push((grow(&box_rect(&z.poly.bbox(0)), margin), zone_label(board, i)));
    }
    if cands.is_empty() {
        return None;
    }
    let mut fit = Rect::empty();
    let mut who: [String; 4] = Default::default();
    for (r, label) in &cands {
        if r.x0 < fit.x0 {
            who[0] = label.clone();
        }
        if r.y0 < fit.y0 {
            who[1] = label.clone();
        }
        if r.x1 > fit.x1 {
            who[2] = label.clone();
        }
        if r.y1 > fit.y1 {
            who[3] = label.clone();
        }
        fit.union_point(r.x0, r.y0);
        fit.union_point(r.x1, r.y1);
    }
    // Round OUTWARD to 0.1 mm (a fab-friendly dimension that can only grow).
    let down = |v: f64| ((v * 10.0) + 1e-9).floor() / 10.0;
    let up = |v: f64| ((v * 10.0) - 1e-9).ceil() / 10.0;
    Some((Rect::new(down(fit.x0), down(fit.y0), up(fit.x1), up(fit.y1)), who))
}

fn limits_json(who: &[String; 4]) -> Value {
    json!({ "left": who[0], "top": who[1], "right": who[2], "bottom": who[3] })
}

/// `pcbr outline --board B …` — see the module docs.
pub fn outline(board_path: &str, o: &OutlineOpts) {
    let mut board = load(board_path);
    let project = crate::netclass::load_sibling_project(board_path);
    let bds = crate::fab_profiles::effective_board_settings(&board, project.as_ref());
    let edge_cl = iu_mm(bds.copper_edge_clearance).max(0.0);

    // --- the board-edge decisions (R3-44) ---
    let before_decl = declared_offboard(&board);
    let mut declared = before_decl.clone();
    if let Some(list) = o.allow_offboard {
        for r in list.split(',').map(str::trim).filter(|r| !r.is_empty()) {
            if !board.footprints.iter().any(|f| f.reference() == r) {
                die(&format!("outline --allow-offboard: no footprint {r} on the board"));
            }
            declared.insert(r.to_string(), o.reason.unwrap_or("").to_string());
        }
    } else if o.reason.is_some() {
        die("outline --reason goes with --allow-offboard REF[,REF]");
    }
    if let Some(list) = o.clear_offboard {
        if list.trim() == "all" {
            declared.clear();
        } else {
            for r in list.split(',').map(str::trim).filter(|r| !r.is_empty()) {
                if declared.remove(r).is_none() {
                    eprintln!("pcbr: outline --clear-offboard: {r} was not declared (nothing to clear)");
                }
            }
        }
    }
    let decisions_changed = declared != before_decl;

    // --- the requested outline ---
    let ec = classify_edge_cuts(&board);
    let modes = [o.size.is_some(), o.rect.is_some(), o.fit].iter().filter(|&&b| b).count();
    if modes > 1 {
        die("outline: give ONE of --size WxH, --rect x0,y0,x1,y1 or --fit");
    }
    if o.origin.is_some() && o.size.is_none() {
        die("outline --origin X,Y goes with --size WxH");
    }
    if o.margin.is_some() && !o.fit {
        die("outline --margin M goes with --fit");
    }
    let copper = copper_extents(&board, project.as_ref());
    let margin = o.margin.unwrap_or(DEFAULT_MARGIN_MM);
    if margin < 0.0 {
        die("outline --margin must be >= 0");
    }
    let mut fit_limits: Option<[String; 4]> = None;
    let target: Option<Rect> = if let Some(s) = o.size {
        let (w, h) = parse_pair(&s.to_ascii_lowercase(), 'x', "--size WxH");
        if w <= 0.0 || h <= 0.0 {
            die("outline --size W and H must be positive");
        }
        let (x0, y0) = match o.origin {
            Some(org) => parse_pair(org, ',', "--origin X,Y"),
            None => ec.bbox.map(|b| (b.x0, b.y0)).unwrap_or((0.0, 0.0)),
        };
        Some(Rect::new(x0, y0, x0 + w, y0 + h))
    } else if let Some(r) = o.rect {
        let r = Rect::parse(r).normalized();
        if r.width() <= 0.0 || r.height() <= 0.0 {
            die("outline --rect must have positive width and height");
        }
        Some(r)
    } else if o.fit {
        let (r, who) = fit_rect(&board, &copper, &ec, &declared, margin, edge_cl)
            .unwrap_or_else(|| die("outline --fit: the board has no footprints, copper or zones to fit"));
        fit_limits = Some(who);
        Some(r)
    } else {
        None
    };

    // --- show mode: nothing to change ---
    if target.is_none() && !decisions_changed && o.allow_offboard.is_none() && o.clear_offboard.is_none() {
        let fit = fit_rect(&board, &copper, &ec, &declared, DEFAULT_MARGIN_MM, edge_cl);
        report_show(&ec, &declared, fit.as_ref(), edge_cl, o.json);
        return;
    }

    // --- validate the new outline ---
    let mut blocking: Vec<Value> = Vec::new();
    let mut pre_existing: Vec<Value> = Vec::new();
    let mut zone_actions: Vec<Value> = Vec::new();
    let mut new_zone_polys: Vec<(usize, ShapePolySet)> = Vec::new();
    if let Some(nr) = &target {
        if !ec.irregular.is_empty() {
            refuse(
                o.json,
                "the current outline is not a plain rectangle — `outline` only draws rectangles and \
                 will not square off a shaped board",
                &ec.irregular.iter().map(|s| json!({ "kind": "edge_cuts", "what": s })).collect::<Vec<_>>(),
                &[],
                nr,
                ec.bbox.as_ref(),
            );
        }
        let old = ec.bbox;
        // Footprints: pads + graphics extent (place-check's `offboard` metric).
        for fp in &board.footprints {
            let r = fp.reference();
            if declared.contains_key(r) {
                continue;
            }
            let b = crate::place::footprint_bbox(fp);
            let over = |ob: &Rect| worst_side(&b, ob, 0.0);
            let (new_over, side, _) = over(nr);
            if new_over <= TOL_MM {
                continue;
            }
            let old_over = old.map(|ob| over(&ob).0).unwrap_or(0.0).max(0.0);
            let row = json!({
                "kind": "footprint",
                "ref": r,
                "what": format!("footprint {r} (pads + graphics)"),
                "side": side,
                "overhang_mm": round3(new_over),
                "bbox_mm": rect_json(&b),
            });
            if new_over > old_over + TOL_MM {
                blocking.push(row);
            } else {
                pre_existing.push(row);
            }
        }
        // Copper: inside, and clear of the copper-to-edge band.
        for c in &copper {
            if c.owner.as_ref().is_some_and(|ow| declared.contains_key(ow)) {
                continue;
            }
            let (deficit, side, clearance) = worst_side(&c.bbox, nr, edge_cl);
            if deficit <= TOL_MM {
                continue;
            }
            let old_deficit = old.map(|ob| worst_side(&c.bbox, &ob, edge_cl).0).unwrap_or(0.0).max(0.0);
            let row = json!({
                "kind": if clearance < 0.0 { "copper_outside" } else { "copper_edge_clearance" },
                "what": c.what,
                "side": side,
                "clearance_mm": round3(clearance),
                "required_mm": round3(edge_cl),
                "bbox_mm": rect_json(&c.bbox),
            });
            if deficit > old_deficit + TOL_MM {
                blocking.push(row);
            } else {
                pre_existing.push(row);
            }
        }
        // Interior cut-outs must stay inside.
        for (_, r) in &ec.interior {
            if worst_side(r, nr, 0.0).0 > TOL_MM {
                blocking.push(json!({
                    "kind": "edge_cuts",
                    "what": format!("interior Edge.Cuts cut-out ({:.3},{:.3})-({:.3},{:.3})", r.x0, r.y0, r.x1, r.y1),
                    "bbox_mm": rect_json(r),
                }));
            }
        }
        // Zones: clip; board-wide pours also grow; empty = stranded.
        let new_poly = rect_poly(nr);
        for (i, z) in board.zones.iter().enumerate() {
            let mut p = z.poly.clone();
            p.boolean_intersection(&new_poly);
            let grows = !z.is_rule_area && old.as_ref().is_some_and(|ob| reaches_all_edges(z, ob));
            if grows {
                if let Some(ob) = &old {
                    let mut extra = new_poly.clone();
                    extra.boolean_subtract(&rect_poly(ob));
                    if !extra.is_empty() {
                        p.boolean_add(&extra);
                    }
                }
            }
            if p.is_empty() || p.area() <= 0.0 {
                blocking.push(json!({
                    "kind": "zone",
                    "what": zone_label(&board, i),
                    "zone_index": i,
                    "bbox_mm": rect_json(&box_rect(&z.poly.bbox(0))),
                }));
                continue;
            }
            let before = box_rect(&z.poly.bbox(0));
            let after = box_rect(&p.bbox(0));
            let same = (before.x0 - after.x0).abs() <= TOL_MM
                && (before.y0 - after.y0).abs() <= TOL_MM
                && (before.x1 - after.x1).abs() <= TOL_MM
                && (before.y1 - after.y1).abs() <= TOL_MM
                && (z.poly.area() - p.area()).abs() <= 1.0e6; // 1e-6 mm² (IU = nm)
            let action = if same {
                "unchanged"
            } else if grows {
                "fitted_to_new_edge"
            } else {
                "clipped"
            };
            zone_actions.push(json!({
                "zone": zone_label(&board, i),
                "index": i,
                "action": action,
                "outline_bbox_mm": rect_json(&after),
            }));
            if !same {
                new_zone_polys.push((i, p));
            }
        }
        if !blocking.is_empty() {
            refuse(
                o.json,
                "the new outline would strand items outside the board or inside its copper-to-edge band",
                &blocking,
                &pre_existing,
                nr,
                ec.bbox.as_ref(),
            );
        }
    }

    // --- apply ---
    if let Some(nr) = &target {
        // Replace the rectangular outline with four segments (what `init` draws;
        // the same derived uuids, so an `init`-drawn board keeps its ids).
        let mut drop: Vec<usize> = ec.boundary.clone();
        drop.sort_unstable();
        for i in drop.into_iter().rev() {
            board.drawings.remove(i);
        }
        let corners = [(nr.x0, nr.y0), (nr.x1, nr.y0), (nr.x1, nr.y1), (nr.x0, nr.y1)];
        let mut assign = crate::identity::Assigner::new();
        for i in 0..4 {
            let (sx, sy) = corners[i];
            let (ex, ey) = corners[(i + 1) % 4];
            let mut shape = PcbShape::new(ShapeT::Segment);
            shape.item.layer = PcbLayerId::EdgeCuts;
            shape.item.uuid = assign.issue(&format!("pcbr/v1\u{0}<outline>\u{0}edge\u{0}{i}"));
            shape.shape.start = Vector2I::new(mm_to_iu(sx), mm_to_iu(sy));
            shape.shape.end = Vector2I::new(mm_to_iu(ex), mm_to_iu(ey));
            board.drawings.push(BoardDrawingItem::Shape(shape));
        }
        for (i, p) in new_zone_polys {
            board.zones[i].poly = p;
        }
    }
    store_declared_offboard(&mut board, &declared);

    // Every pour hugs the board edge: a filled pour is re-poured against the new
    // one (a stale fill past the new edge is precisely what drc would flag).
    let mut refilled = 0usize;
    if target.is_some() && board.zones.iter().any(|z| z.is_filled && !z.is_rule_area) {
        refilled = crate::fill::refill_zones(&mut board, project.as_ref(), None);
    }

    let dest = o.out.unwrap_or(board_path);
    let in_place = o.out.is_none();
    let mut minted = None;
    if !o.dry_run {
        if in_place {
            state_tag::seed_baseline(board_path);
        }
        write_board(&board, dest);
        if in_place {
            let args = match &target {
                Some(r) => format!("{:.1}x{:.1} mm", r.width(), r.height()),
                None => "offboard decisions".to_string(),
            };
            minted = Some(state_tag::mint(board_path, "outline", &args));
        }
    }

    let decl_json: Value = declared.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>().into();
    if o.json {
        let mut doc = json!({
            "ok": true,
            "dry_run": o.dry_run,
            "old_mm": ec.bbox.as_ref().map(rect_json),
            "new_mm": target.as_ref().map(rect_json),
            "size_mm": target.as_ref().map(|r| json!([round3(r.width()), round3(r.height())])),
            "copper_edge_clearance_mm": round3(edge_cl),
            "zones": zone_actions,
            "refilled_zones": refilled,
            "pre_existing": pre_existing,
            "declared_offboard": decl_json,
            "out": if o.dry_run { Value::Null } else { json!(dest) },
        });
        if let Some(who) = &fit_limits {
            doc["margin_mm"] = json!(margin);
            doc["fit_limited_by"] = limits_json(who);
        }
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let verb = if o.dry_run { "would set" } else { "set" };
        if let Some(r) = &target {
            let old = ec
                .bbox
                .map(|b| format!("{:.3} x {:.3} mm at ({:.3},{:.3})", b.width(), b.height(), b.x0, b.y0))
                .unwrap_or_else(|| "none".to_string());
            println!(
                "outline: {verb} {:.3} x {:.3} mm rectangle ({:.3},{:.3})-({:.3},{:.3}); was {old}",
                r.width(),
                r.height(),
                r.x0,
                r.y0,
                r.x1,
                r.y1
            );
            if let Some(who) = &fit_limits {
                for (side, w) in ["left", "top", "right", "bottom"].iter().zip(who.iter()) {
                    println!("  {side} edge set by: {w}");
                }
            }
            for z in &zone_actions {
                if z["action"] != "unchanged" {
                    println!("  {}: {}", z["zone"].as_str().unwrap_or(""), z["action"].as_str().unwrap_or(""));
                }
            }
            if refilled > 0 {
                println!("  refilled {refilled} zone(s) against the new edge");
            }
            for p in &pre_existing {
                println!(
                    "  pre-existing (not made worse, not blocking): {}",
                    p["what"].as_str().unwrap_or("")
                );
            }
        }
        if decisions_changed || o.allow_offboard.is_some() || o.clear_offboard.is_some() {
            if declared.is_empty() {
                println!("outline: no parts declared offboard");
            } else {
                println!("outline: declared offboard (drc/status/score annotate, never hide):");
                for (r, why) in &declared {
                    println!("  {r}{}", if why.is_empty() { String::new() } else { format!(" — {why}") });
                }
            }
        }
        if o.dry_run {
            println!("  (dry run — nothing written)");
        } else if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        } else {
            println!("  wrote {dest}");
        }
    }
}

/// Print the refusal and exit 1 (nothing written).
fn refuse(as_json: bool, why: &str, blocking: &[Value], pre_existing: &[Value], new: &Rect, old: Option<&Rect>) -> ! {
    if as_json {
        let doc = json!({
            "ok": false,
            "refused": why,
            "new_mm": rect_json(new),
            "old_mm": old.map(rect_json),
            "blocking": blocking,
            "pre_existing": pre_existing,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        eprintln!(
            "outline: REFUSED ({:.3} x {:.3} mm at ({:.3},{:.3})): {why}. Nothing was written. {} item(s):",
            new.width(),
            new.height(),
            new.x0,
            new.y0,
            blocking.len()
        );
        for b in blocking.iter().take(40) {
            let extra = match (b["side"].as_str(), b["clearance_mm"].as_f64(), b["overhang_mm"].as_f64()) {
                (Some(side), Some(c), _) if c < 0.0 => format!(
                    " — {:.3} mm OUTSIDE the {side} edge (needs {:.3} mm inside)",
                    -c,
                    b["required_mm"].as_f64().unwrap_or(0.0)
                ),
                (Some(side), Some(c), _) if c < 0.0 => format!(" — {:.3} mm OUTSIDE the {side} edge", -c),
                (Some(side), Some(c), _) => format!(
                    " — {c:.3} mm from the {side} edge, needs {:.3} (copper_edge_clearance)",
                    b["required_mm"].as_f64().unwrap_or(0.0)
                ),
                (Some(side), None, Some(ov)) => format!(" — {ov:.3} mm past the {side} edge"),
                _ => String::new(),
            };
            eprintln!("  {}{extra}", b["what"].as_str().unwrap_or(""));
        }
        if blocking.len() > 40 {
            eprintln!("  … {} more (use --json for all)", blocking.len() - 40);
        }
        eprintln!(
            "  Move/rip those items, choose a larger outline, try `--fit`, or declare a deliberate \
             edge part with `outline --allow-offboard REF`."
        );
    }
    std::process::exit(1);
}

fn report_show(
    ec: &EdgeCuts,
    declared: &BTreeMap<String, String>,
    fit: Option<&(Rect, [String; 4])>,
    edge_cl: f64,
    as_json: bool,
) {
    if as_json {
        let decl: serde_json::Map<String, Value> = declared.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        let doc = json!({
            "outline_mm": ec.bbox.as_ref().map(rect_json),
            "size_mm": ec.bbox.as_ref().map(|b| json!([round3(b.width()), round3(b.height())])),
            "rectangular": ec.irregular.is_empty(),
            "interior_cutouts": ec.interior.len(),
            "copper_edge_clearance_mm": round3(edge_cl),
            "fit_mm": fit.map(|(r, _)| rect_json(r)),
            "fit_size_mm": fit.map(|(b, _)| json!([round3(b.width()), round3(b.height())])),
            "fit_limited_by": fit.map(|(_, who)| limits_json(who)),
            "fit_margin_mm": DEFAULT_MARGIN_MM,
            "declared_offboard": decl,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        return;
    }
    match &ec.bbox {
        Some(b) => println!(
            "outline: {:.3} x {:.3} mm ({:.3},{:.3})-({:.3},{:.3}){}{}",
            b.width(),
            b.height(),
            b.x0,
            b.y0,
            b.x1,
            b.y1,
            if ec.irregular.is_empty() { "" } else { " — NOT a plain rectangle" },
            if ec.interior.is_empty() { String::new() } else { format!(", {} interior cut-out(s)", ec.interior.len()) }
        ),
        None => println!("outline: the board has no Edge.Cuts outline"),
    }
    if let Some((f, who)) = fit {
        println!(
            "  --fit (margin {DEFAULT_MARGIN_MM} mm) would give {:.3} x {:.3} mm ({:.3},{:.3})-({:.3},{:.3})",
            f.width(),
            f.height(),
            f.x0,
            f.y0,
            f.x1,
            f.y1
        );
        for (side, w) in ["left", "top", "right", "bottom"].iter().zip(who.iter()) {
            println!("    {side} edge set by: {w}");
        }
    }
    if declared.is_empty() {
        println!("  no parts declared offboard");
    } else {
        for (r, why) in declared {
            println!("  declared offboard: {r}{}", if why.is_empty() { String::new() } else { format!(" — {why}") });
        }
    }
}
