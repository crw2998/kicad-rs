//! The PLACEMENT commands — moving footprints around the board so the agent can
//! lay parts out before routing. Three commands:
//!
//! - `place`: move one footprint (or a batch via `--from`) so its origin lands
//!   at an absolute (x,y) mm, with an optional absolute rotation.
//! - `autoplace`: a naive SEED placement that unstacks parts onto a grid so the
//!   agent has something un-overlapping to refine.
//! - `place-check`: a placement-quality surface — footprint overlaps, off-board
//!   parts, total ratsnest length, and ratsnest crossings.
//!
//! ## The footprint-move problem
//!
//! The board parser bakes the footprint transform into every child: each pad's
//! `pos`, every graphic shape's points, and every field/text's position are
//! stored ABSOLUTE on the board. There is no `Footprint::move`. So moving a
//! footprint is "transform every child", not "set `fp.pos`":
//!
//! - translate: add `delta` to `fp.pos` and to every child absolute point.
//! - rotate: rotate every child point about the footprint origin by the
//!   orientation delta, bump each pad's padstack orientation, set
//!   `fp.orientation`.
//!
//! `translate_footprint` is the rock-solid core (it must leave the footprint
//! internally intact — pads still coincident with their silk/courtyard). The
//! rotation path reuses the same point-visitor + `rotate_point_about`.

use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::trigo::rotate_point_about;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem, FP_IS_LOCKED};
use kicad_pcb::layer_ids::PcbLayerId;
use serde_json::{json, Value};

use crate::connect::ratsnest;
use crate::geom::Rect;
use crate::load::{die, iu_mm, load};
use crate::route::{mm_to_iu, write_board};
use crate::state_tag;

// ---------------------------------------------------------------------------
// The point visitor — the heart of a correct footprint move.
//
// `for_each_point` calls `f` with a `&mut Vector2I` for EVERY absolute point a
// footprint stores: each pad position, and every geometry point of every
// graphic child and field/text. Translate and rotate are both expressed as a
// single pass over this visitor, so the two operations can never disagree about
// which points belong to the footprint.
// ---------------------------------------------------------------------------

/// Visit every absolute point of one footprint child graphic.
fn visit_graphic_points(g: &mut FootprintGraphicItem, f: &mut impl FnMut(&mut Vector2I)) {
    match g {
        FootprintGraphicItem::Shape(s) => visit_shape_points(&mut s.shape, f),
        FootprintGraphicItem::Text(t) => f(&mut t.text.pos),
        FootprintGraphicItem::Textbox(tb) => {
            // A textbox is a rectangle shape plus its text origin.
            visit_shape_points(&mut tb.shape.shape, f);
            f(&mut tb.text.pos);
        }
        // The remaining child kinds (tables, dimensions, ref images, barcodes,
        // points) do not appear in the boards this harness handles; they carry
        // their own geometry we do not attempt to move. They are rare on real
        // footprints; `place-check` would still flag a gross mismatch.
        _ => {}
    }
}

/// Visit every absolute geometry point of an `EdaShape` (covers fp_line,
/// fp_circle, fp_arc, fp_poly, beziers). For arcs we move the cached
/// `arc_mid_data` triplet WITH the live points so the serializer's
/// no-churn fast-path (`get_arc_mid`) stays consistent after the move.
fn visit_shape_points(s: &mut kicad_eda::eda_shape::EdaShape, f: &mut impl FnMut(&mut Vector2I)) {
    use kicad_eda::eda_shape::ShapeT;

    f(&mut s.start);
    f(&mut s.end);
    match s.shape {
        ShapeT::Arc => {
            f(&mut s.arc_center);
            f(&mut s.arc_mid_data.mid);
            f(&mut s.arc_mid_data.start);
            f(&mut s.arc_mid_data.end);
            f(&mut s.arc_mid_data.center);
        }
        ShapeT::Bezier => {
            f(&mut s.bezier_c1);
            f(&mut s.bezier_c2);
            for p in s.bezier_points.iter_mut() {
                f(p);
            }
        }
        ShapeT::Poly => {
            // Polygons are mutated through the dedicated set transform below;
            // points are not individually addressable here.
        }
        _ => {}
    }
}

/// Apply `xform` (translate or rotate) to a whole footprint: `fp.pos`, every
/// pad, every graphic, every field, and every footprint-owned zone (keepout /
/// rule area). Polygon shapes are routed through a
/// matching `poly_xform` (move_by / rotate) because their points are not
/// `&mut`-addressable one at a time.
fn transform_footprint(
    fp: &mut Footprint,
    mut xform: impl FnMut(&mut Vector2I),
    mut poly_xform: impl FnMut(&mut kicad_math::shape_poly_set::ShapePolySet),
) {
    xform(&mut fp.pos);

    for pad in fp.pads.iter_mut() {
        xform(&mut pad.pos);
    }

    for g in fp.drawings.iter_mut() {
        visit_graphic_points(g, &mut xform);
        if let FootprintGraphicItem::Shape(s) = g {
            if matches!(s.shape.shape, kicad_eda::eda_shape::ShapeT::Poly) {
                poly_xform(&mut s.shape.poly);
            }
        }
    }

    for field in fp.fields.iter_mut() {
        xform(&mut field.text.text.pos);
    }

    // Footprint-owned zones (`m_zones`: rule areas / keepouts, and any copper
    // zone a library footprint carries). Their outlines are stored ABSOLUTE on
    // the board exactly like pads, so they must follow the part — the C++
    // `FOOTPRINT::Move`/`Rotate` move every `m_zones` child with the footprint
    // (UNVERIFIED against C++ source; the PNS port syncs `fp.zones` in board
    // coordinates, `pns_board_iface.rs:172`, and the DRC tests them where they
    // lie). Before this, a keepout stayed wherever the part was first seeded:
    // a phantom `items_not_allowed` near the origin, and NO protection at the
    // part's real location. [notes E5]
    for zone in fp.zones.iter_mut() {
        poly_xform(&mut zone.poly);
        for fill in zone.filled_polys_list.values_mut() {
            poly_xform(fill);
        }
    }
}

/// TRANSLATE a footprint by `delta` (IU). The rock-solid core: every absolute
/// point — `fp.pos`, pads, graphics, fields — shifts by the same vector, so the
/// footprint stays internally intact (pads remain coincident with silk and
/// courtyard).
pub(crate) fn translate_footprint(fp: &mut Footprint, delta: Vector2I) {
    transform_footprint(
        fp,
        |p| *p += delta,
        |poly| poly.move_by(delta),
    );
}

/// ROTATE a footprint about `center` (IU) by `angle`, and bump each pad's
/// padstack orientation + the footprint orientation by the same delta. Reuses
/// the same point visitor as translate, so silk/pads stay coincident.
fn rotate_footprint(fp: &mut Footprint, center: Vector2I, angle: EdaAngle) {
    transform_footprint(
        fp,
        |p| rotate_point_about(p, center, angle),
        |poly| poly.rotate(angle, center),
    );
    for pad in fp.pads.iter_mut() {
        pad.padstack.orientation = (pad.padstack.orientation + angle).normalize();
    }
    fp.orientation = (fp.orientation + angle).normalize();
}

// ---------------------------------------------------------------------------
// Footprint lookup + bbox
// ---------------------------------------------------------------------------

fn find_footprint(board: &Board, refdes: &str) -> Option<usize> {
    board.footprints.iter().position(|fp| fp.reference() == refdes)
}

/// A footprint's APPROXIMATE bounding box (mm): the union of its pad extents and
/// its graphic (silk/courtyard/etc.) points. KiCad caches no courtyard polygon
/// in this model, so this pad+graphics box is our courtyard stand-in — it is an
/// over/under-approximation noted wherever it is used. Pads contribute their
/// half-size extent; graphics (`add_shape`, which covers `Poly`) contribute
/// their points. [review A1]
pub(crate) fn footprint_bbox(fp: &Footprint) -> Rect {
    use kicad_pcb::padstack::ALL_LAYERS;
    let mut b = Rect::empty();
    for pad in &fp.pads {
        let props = pad.padstack.copper_layer(ALL_LAYERS);
        let hw = iu_mm(props.shape.size.x) / 2.0;
        let hh = iu_mm(props.shape.size.y) / 2.0;
        let (x, y) = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
        b.union_point(x - hw, y - hh);
        b.union_point(x + hw, y + hh);
    }
    for g in &fp.drawings {
        if let FootprintGraphicItem::Shape(s) = g {
            b.add_shape(&s.shape);
        }
    }
    // Degenerate footprints (no pads, no silk) fall back to a point at fp.pos.
    if !b.valid() {
        let (x, y) = (iu_mm(fp.pos.x), iu_mm(fp.pos.y));
        b.union_point(x, y);
    }
    b
}

/// The board outline bbox (mm) from the Edge.Cuts rectangle/lines, if any. Thin
/// wrapper over the shared `Rect::from_edge_cuts`. [review A1, A2]
fn board_outline_bbox(board: &Board) -> Option<Rect> {
    Rect::from_edge_cuts(board)
}

// ---------------------------------------------------------------------------
// place
// ---------------------------------------------------------------------------

/// One move spec: place footprint `refdes` so its origin lands at (x,y) mm,
/// optionally at absolute rotation `rot` degrees.
struct PlaceSpec {
    refdes: String,
    x: f64,
    y: f64,
    rot: Option<f64>,
}

/// Apply one move to the board. Translation first (to the target origin), then
/// (if `--rot`) rotation about the *new* origin by the orientation delta.
/// Returns the (old,new) origin and orientation for reporting.
fn apply_place(board: &mut Board, spec: &PlaceSpec, lock: bool, side_bottom: Option<bool>) -> Value {
    let fi = find_footprint(board, &spec.refdes)
        .unwrap_or_else(|| die(&format!("no footprint '{}'", spec.refdes)));

    let old_pos = board.footprints[fi].pos;
    let old_orient_deg = board.footprints[fi].orientation.as_degrees();
    let new_pos = Vector2I::new(mm_to_iu(spec.x), mm_to_iu(spec.y));

    // --- translation (the core) ---
    let delta = new_pos - old_pos;
    translate_footprint(&mut board.footprints[fi], delta);

    // --- rotation (secondary; about the new origin) ---
    if let Some(rot_deg) = spec.rot {
        let target = EdaAngle::new(rot_deg, EdaAngleUnit::Degrees);
        let cur = board.footprints[fi].orientation;
        let angle = target - cur;
        rotate_footprint(&mut board.footprints[fi], new_pos, angle);
    }

    if lock {
        board.footprints[fi].fp_status |= FP_IS_LOCKED;
    }
    // `--side bottom`: best-effort flag flip (sets the footprint board layer).
    // CAVEAT: we do NOT geometrically mirror the footprint's children (a true
    // flip would mirror pad layers F.Cu<->B.Cu + silk), so the part's pads stay
    // on F.Cu while its layer flag reads bottom — an electrically inconsistent
    // "bottom" footprint. Use only when the layer flag alone is what you need.
    // [review place --side bottom]
    if let Some(bottom) = side_bottom {
        board.footprints[fi].item.layer = if bottom {
            PcbLayerId::BCu
        } else {
            PcbLayerId::FCu
        };
    }

    json!({
        "ref": spec.refdes,
        "from": { "x": iu_mm(old_pos.x), "y": iu_mm(old_pos.y), "rot": old_orient_deg },
        "to": { "x": spec.x, "y": spec.y,
                "rot": board.footprints[fi].orientation.as_degrees() },
    })
}

/// Parse a `--from FILE.json` batch: `[{"ref":"U1","x":..,"y":..,"rot":..}]`.
fn parse_from_file(path: &str) -> Vec<PlaceSpec> {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| die(&format!("read {path}: {e}")));
    let doc: Value =
        serde_json::from_str(&text).unwrap_or_else(|e| die(&format!("parse {path}: {e}")));
    let arr = doc
        .as_array()
        .unwrap_or_else(|| die(&format!("{path}: expected a JSON array of placements")));
    arr.iter()
        .map(|v| {
            let refdes = v
                .get("ref")
                .and_then(|r| r.as_str())
                .unwrap_or_else(|| die(&format!("{path}: a placement is missing \"ref\"")))
                .to_string();
            let x = v
                .get("x")
                .and_then(|n| n.as_f64())
                .unwrap_or_else(|| die(&format!("{path}: {refdes} missing numeric \"x\"")));
            let y = v
                .get("y")
                .and_then(|n| n.as_f64())
                .unwrap_or_else(|| die(&format!("{path}: {refdes} missing numeric \"y\"")));
            let rot = v.get("rot").and_then(|n| n.as_f64());
            PlaceSpec { refdes, x, y, rot }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The copper contract [H1.2]
//
// `--help` promised "Re-placing AFTER routing rips the moved nets' copper" and
// `place` did nothing of the sort: an agent nudged C3 by 0.7 mm after routing,
// the track stayed where it was, ran across a GND pad and made a GND-VCC short
// — while `status` still reported the board routed. A mover that can silently
// short a board is worse than one that refuses, so:
//
//   * default        — REFUSE the move when the part carries copper (exit 2,
//                      nothing written), naming the nets and what to pass;
//   * --rip-copper   — the documented behaviour: rip the moved nets' track/arc
//                      copper first, then move (vias are kept, exactly as
//                      `rip --net` keeps them — E9);
//   * --keep-copper  — move anyway (the old behaviour), with a loud warning and
//                      a `copper_left` count in the report.
//
// "Carries copper" is decided per PAD, not per net: a track/arc END or a via
// CENTRE sitting on one of the footprint's pads. A part whose GND pad has no
// copper on it is not blocked just because GND is routed elsewhere.
// ---------------------------------------------------------------------------

/// Is `(x, y)` mm inside `pad`'s copper extent?
///
/// The point is taken into the pad's own frame (pads carry their own padstack
/// orientation) and tested against its size box. A rect pad is exact; a
/// round/oval pad is over-covered at the corners by at most the corner-to-edge
/// gap — far tighter than the circumscribed circle, which on a 0.95 x 2.1 mm
/// QFN pad reaches 0.1 mm past the pad's short edges and made copper that was
/// 6 µm OFF the pad read as landing on it.
pub(crate) fn pad_contains_mm(pad: &kicad_pcb::pad::Pad, x: f64, y: f64) -> bool {
    use kicad_pcb::padstack::ALL_LAYERS;
    let props = pad.padstack.copper_layer(ALL_LAYERS);
    let hw = (iu_mm(props.shape.size.x) / 2.0).max(1e-6);
    let hh = (iu_mm(props.shape.size.y) / 2.0).max(1e-6);
    let (cx, cy) = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
    let (dx, dy) = (x - cx, y - cy);
    let a = -pad.padstack.orientation.as_radians();
    let (lx, ly) = (dx * a.cos() - dy * a.sin(), dx * a.sin() + dy * a.cos());
    lx.abs() <= hw && ly.abs() <= hh
}

/// Copper attached to footprint `fi`: the indices of `board.tracks` items with
/// an endpoint (via: centre) landing on one of its pads, plus the net codes
/// involved.
fn copper_on_pads(board: &Board, fi: usize) -> (Vec<usize>, Vec<i32>) {
    use kicad_pcb::board::TrackItem;

    let on_pad = |p: kicad_math::vector2d::Vector2I| {
        let (x, y) = (iu_mm(p.x), iu_mm(p.y));
        board.footprints[fi]
            .pads
            .iter()
            .any(|pad| pad_contains_mm(pad, x, y))
    };

    let mut items = Vec::new();
    let mut nets = Vec::new();
    for (i, t) in board.tracks.iter().enumerate() {
        let (hit, net) = match t {
            TrackItem::Track(x) => (on_pad(x.start) || on_pad(x.end), x.connected.net_code),
            TrackItem::Arc(x) => (
                on_pad(x.track.start) || on_pad(x.track.end),
                x.track.connected.net_code,
            ),
            TrackItem::Via(x) => (on_pad(x.track.start), x.track.connected.net_code),
        };
        if hit {
            items.push(i);
            if net > 0 && !nets.contains(&net) {
                nets.push(net);
            }
        }
    }
    nets.sort_unstable();
    (items, nets)
}

/// What the about-to-move parts carry: per-ref attached-item counts and the
/// union of the nets involved.
struct CarriedCopper {
    /// `(refdes, attached item count)` for every moved part that carries copper.
    per_ref: Vec<(String, usize)>,
    /// Net codes of the attached copper, ascending.
    nets: Vec<i32>,
    /// Total attached items over all moved parts.
    total: usize,
}

fn carried_copper(board: &Board, refs: &[String]) -> CarriedCopper {
    let mut per_ref = Vec::new();
    let mut nets: Vec<i32> = Vec::new();
    let mut total = 0;
    for r in refs {
        let Some(fi) = find_footprint(board, r) else { continue };
        let (items, ns) = copper_on_pads(board, fi);
        if items.is_empty() {
            continue;
        }
        total += items.len();
        per_ref.push((r.clone(), items.len()));
        for n in ns {
            if !nets.contains(&n) {
                nets.push(n);
            }
        }
    }
    nets.sort_unstable();
    CarriedCopper { per_ref, nets, total }
}

/// Rip every track/arc on `nets` (vias are KEPT — `rip --net`'s E9 contract:
/// a net's vias are often hand-placed stitches). Returns
/// `(tracks_removed, vias_kept)`.
fn rip_nets(board: &mut Board, nets: &[i32]) -> (usize, usize) {
    use kicad_pcb::board::TrackItem;
    let (mut removed, mut kept) = (0usize, 0usize);
    board.tracks.retain(|t| {
        let (net, is_via) = match t {
            TrackItem::Track(x) => (x.connected.net_code, false),
            TrackItem::Arc(x) => (x.track.connected.net_code, false),
            TrackItem::Via(x) => (x.track.connected.net_code, true),
        };
        if !nets.contains(&net) {
            return true;
        }
        if is_via {
            kept += 1;
            true
        } else {
            removed += 1;
            false
        }
    });
    (removed, kept)
}

#[allow(clippy::too_many_arguments)]
pub fn place(
    board_path: &str,
    refdes: Option<&str>,
    at: Option<&str>,
    rot: Option<f64>,
    from: Option<&str>,
    side: Option<&str>,
    lock: bool,
    rip_copper: bool,
    keep_copper: bool,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);

    let specs: Vec<PlaceSpec> = match (from, refdes) {
        (Some(file), _) => parse_from_file(file),
        (None, Some(r)) => {
            let at = at.unwrap_or_else(|| die("place --ref needs --at X,Y"));
            let (x, y) = parse_xy(at);
            vec![PlaceSpec {
                refdes: r.to_string(),
                x,
                y,
                rot,
            }]
        }
        (None, None) => die("place needs --ref R --at X,Y (or --from FILE.json)"),
    };

    let side_bottom = match side {
        Some("bottom") => Some(true),
        Some("top") => Some(false),
        Some(other) => die(&format!("--side must be top|bottom (got {other})")),
        None => None,
    };

    // --- the copper contract [H1.2] ---
    if rip_copper && keep_copper {
        die("place: --rip-copper and --keep-copper contradict each other; pick one");
    }
    let refs: Vec<String> = specs.iter().map(|s| s.refdes.clone()).collect();
    let carried = carried_copper(&board, &refs);
    let index = crate::netindex::NetIndex::build(&board);
    let net_names: Vec<String> = carried.nets.iter().map(|&c| index.code_name(c)).collect();
    let mut ripped: Option<(usize, usize)> = None;
    if carried.total > 0 {
        if rip_copper {
            ripped = Some(rip_nets(&mut board, &carried.nets));
        } else if keep_copper {
            eprintln!(
                "place: WARNING — --keep-copper: {} copper item(s) on the moved pads ({}) are \
                 LEFT BEHIND on net(s) {}. The tracks stay where they are, so they may now cross \
                 another net's pad — run `pcbr conflicts --board <B>` before trusting `status`.",
                carried.total,
                carried
                    .per_ref
                    .iter()
                    .map(|(r, n)| format!("{r}: {n}"))
                    .collect::<Vec<_>>()
                    .join("; "),
                net_names.join(",")
            );
        } else {
            let detail = carried
                .per_ref
                .iter()
                .map(|(r, n)| format!("{r}: {n} item(s)"))
                .collect::<Vec<_>>()
                .join("; ");
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "status": "refused_carries_copper",
                        "moved": 0,
                        "carries_copper": carried.per_ref.iter()
                            .map(|(r, n)| json!({ "ref": r, "items": n }))
                            .collect::<Vec<_>>(),
                        "nets": net_names,
                        "copper_items": carried.total,
                        "hint": "re-run with --rip-copper (rips those nets' track copper first) \
                                 or --keep-copper (move anyway; the copper stays put)",
                    }))
                    .unwrap()
                );
                std::process::exit(2);
            }
            die(&format!(
                "place: refusing to move routed part(s) — {detail} (net(s) {}). Moving a part \
                 away from its copper leaves the tracks behind, which can cross another net's \
                 pad and SHORT the board while `status` still reads routed. Re-run with \
                 --rip-copper to rip those nets' track copper first (the documented behaviour), \
                 or --keep-copper to move anyway and fix the copper yourself. Nothing was written.",
                net_names.join(",")
            ));
        }
    }

    // What still sits on the moved pads once the rip (if any) has run — vias are
    // kept, so `--rip-copper` can legitimately leave some. Reported honestly
    // rather than assumed to be zero.
    let copper_left = if ripped.is_some() {
        carried_copper(&board, &refs).total
    } else {
        carried.total
    };

    let moved: Vec<Value> = specs
        .iter()
        .map(|s| apply_place(&mut board, s, lock, side_bottom))
        .collect();

    // Persist (seed a baseline first for in-place writes, then mint a tag).
    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| state_tag::mint(board_path, "place", &format!("{} fp(s)", moved.len())));

    if as_json {
        let mut doc = json!({
            "moved": moved,
            "count": moved.len(),
            "out": dest,
            "status": "moved",
            // The copper contract's outcome [H1.2].
            "copper_nets": net_names,
            "copper_ripped": ripped.map(|(t, _)| t).unwrap_or(0),
            "vias_kept": ripped.map(|(_, v)| v).unwrap_or(0),
            "copper_left": copper_left,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        for m in &moved {
            println!(
                "place: {} -> ({:.3}, {:.3}) rot {:.1}",
                m["ref"].as_str().unwrap_or("?"),
                m["to"]["x"].as_f64().unwrap_or(0.0),
                m["to"]["y"].as_f64().unwrap_or(0.0),
                m["to"]["rot"].as_f64().unwrap_or(0.0),
            );
        }
        if let Some((tracks, vias)) = ripped {
            println!(
                "place: ripped {tracks} track/arc segment(s) on net(s) {} before moving \
                 ({vias} via(s) kept — `rip --net N --include-vias` removes those too; \
                 {copper_left} item(s) still sit on the moved pads)",
                net_names.join(",")
            );
        }
        println!("place: moved {} footprint(s) -> {dest}", moved.len());
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

/// `X,Y` (mm).
fn parse_xy(s: &str) -> (f64, f64) {
    let (x, y) = s
        .split_once(',')
        .unwrap_or_else(|| die(&format!("bad --at '{s}' (want X,Y in mm)")));
    let x = x
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad --at x in '{s}'")));
    let y = y
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad --at y in '{s}'")));
    (x, y)
}

// ---------------------------------------------------------------------------
// autoplace
// ---------------------------------------------------------------------------

/// A naive SEED grid placement: sort footprints by refdes, lay them out
/// row-major within the board outline (if present) at a spacing derived from the
/// largest footprint bbox + a margin. This only UNSTACKS parts so the agent can
/// refine — it is explicitly NOT a finished placement.
///
/// `--out` is OVERLOADED here vs. every other mutating command: autoplace ALWAYS
/// rewrites `board_path` in place (snapshotting first); `out`, when given, is an
/// ADDITIONAL file the placement JSON (the `--from` format) is written to — it
/// does NOT redirect the board. [review autoplace --out]
///
/// `seed` is rejected (the grid strategy is deterministic). [review autoplace --seed]
pub fn autoplace(board_path: &str, strategy: &str, seed: Option<u64>, out: Option<&str>, as_json: bool) {
    if strategy != "grid" {
        die(&format!("autoplace: only --strategy grid is implemented (got {strategy})"));
    }
    // `--seed` is REJECTED rather than silently ignored. [review autoplace --seed]
    // The grid strategy is fully deterministic: parts are ordered by refdes for a
    // legible, reproducible layout, with no random component a seed could steer.
    // Accepting a seed and doing nothing with it would mislead the agent into
    // thinking it had requested a different placement. If a future strategy
    // introduces randomness, it can honor `--seed` then.
    if seed.is_some() {
        die("autoplace --strategy grid is deterministic and takes no --seed \
             (the layout is ordered by refdes, not randomized)");
    }
    let mut board = load(board_path);

    // The same copper contract `place` keeps [H1.2]: autoplace moves EVERY part,
    // so on a routed board it would strand all of the copper. It is a pre-route
    // seed, so this is almost always a mistake — refuse and say so, rather than
    // rewrite the board into a mess of shorts.
    let refs: Vec<String> = board.footprints.iter().map(|f| f.reference().to_string()).collect();
    let carried = carried_copper(&board, &refs);
    if carried.total > 0 {
        die(&format!(
            "autoplace: this board is routed — {} copper item(s) sit on the pads of {} part(s), \
             and autoplace moves EVERY part, which would leave all of that copper behind (a \
             silent short). autoplace is a PRE-route seed. Rip the copper first \
             (`pcbr rip --net N` per net) or move parts one at a time with \
             `pcbr place --ref R --at X,Y --rip-copper`. Nothing was written.",
            carried.total,
            carried.per_ref.len()
        ));
    }

    // Order by refdes for a stable, legible layout.
    let mut order: Vec<usize> = (0..board.footprints.len()).collect();
    order.sort_by(|&a, &b| {
        board.footprints[a]
            .reference()
            .cmp(board.footprints[b].reference())
    });

    // Spacing from a REPRESENTATIVE footprint size + margin. We use a high
    // percentile (75th) of per-footprint max-dimension rather than the strict
    // maximum: a single outsized part (e.g. a board-spanning logo/silk poly)
    // would otherwise blow the pitch up and collapse the grid to one column.
    // This is a seed, so a sane typical pitch (parts may still touch the rare
    // giant — `place-check` flags that) is more useful than a giant pitch.
    let mut dims: Vec<f64> = board
        .footprints
        .iter()
        .map(|fp| {
            let b = footprint_bbox(fp);
            b.width().max(b.height())
        })
        .collect();
    dims.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rep_dim = if dims.is_empty() {
        0.0
    } else {
        dims[(dims.len() * 3 / 4).min(dims.len() - 1)]
    };
    let margin = 2.0;
    let spacing = (rep_dim + margin).max(2.0);

    // Origin + columns: fit inside the board outline if we have one, else start
    // at (0,0) and pick a roughly square grid.
    let n = order.len();
    let outline = board_outline_bbox(&board);
    let (ox, oy, cols) = match &outline {
        Some(b) => {
            let usable_w = b.width().max(spacing);
            let cols = ((usable_w / spacing).floor() as usize).max(1);
            // Start half a cell in from the outline's top-left corner.
            (b.x0 + spacing / 2.0, b.y0 + spacing / 2.0, cols)
        }
        None => {
            let cols = (n as f64).sqrt().ceil() as usize;
            (spacing / 2.0, spacing / 2.0, cols.max(1))
        }
    };

    // Build the placement specs (row-major), preserving each footprint's
    // current rotation.
    let mut specs: Vec<PlaceSpec> = Vec::with_capacity(n);
    for (i, &fi) in order.iter().enumerate() {
        let col = i % cols;
        let row = i / cols;
        let x = ox + col as f64 * spacing;
        let y = oy + row as f64 * spacing;
        specs.push(PlaceSpec {
            refdes: board.footprints[fi].reference().to_string(),
            x,
            y,
            rot: None,
        });
    }

    // Emit the placement JSON (the `--from` format) so it can be applied/edited.
    let json_doc: Vec<Value> = specs
        .iter()
        .map(|s| json!({ "ref": s.refdes, "x": s.x, "y": s.y }))
        .collect();
    let json_text = serde_json::to_string_pretty(&json_doc).unwrap();

    // Apply in-memory and write the resulting board too (always in place; `out`
    // is the placement-JSON sidecar, never a board redirect). Seed + mint a tag.
    for s in &specs {
        apply_place(&mut board, s, false, None);
    }
    state_tag::seed_baseline(board_path);
    write_board(&board, board_path);
    let minted = state_tag::mint(board_path, "autoplace", &format!("{n} fp(s)"));

    if let Some(path) = out {
        std::fs::write(path, &json_text)
            .unwrap_or_else(|e| die(&format!("write {path}: {e}")));
    }

    if as_json {
        println!("{json_text}");
    } else {
        println!(
            "autoplace: grid {}x{} cols, spacing {:.2} mm, {} footprints{}",
            cols,
            n.div_ceil(cols.max(1)),
            spacing,
            n,
            out.map(|p| format!(" -> {p}")).unwrap_or_default(),
        );
        println!("autoplace: applied to {board_path}");
        println!("{}", state_tag::line(&minted));
    }
}

// ---------------------------------------------------------------------------
// place-check
// ---------------------------------------------------------------------------

/// Do two segments AB and CD properly cross? Uses orientation signs; collinear
/// overlap is treated as non-crossing (it is rare for ratsnest edges and not a
/// useful congestion signal).
fn segments_cross(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    fn orient(p: (f64, f64), q: (f64, f64), r: (f64, f64)) -> f64 {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    }
    let d1 = orient(c, d, a);
    let d2 = orient(c, d, b);
    let d3 = orient(a, b, c);
    let d4 = orient(a, b, d);
    // Strictly opposite signs on both tests ⇒ a proper crossing (shared
    // endpoints, which ratsnest edges often have at a common pad, do not count).
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// A footprint's courtyard POLYGONS (front, back) in board coordinates, built
/// by the DRC courtyard builder itself (`kicad_drc::board_adapter::
/// footprint_courtyard`, the shared `FOOTPRINT::BuildCourtyardCaches` outline
/// chaining) — so `place-check` tests exactly the polygon `drc`'s
/// `courtyard_clearance` provider tests. [H2.5]
fn footprint_courtyards(fp: &Footprint) -> (ShapePolySet, ShapePolySet) {
    (
        kicad_drc::board_adapter::footprint_courtyard(fp, true),
        kicad_drc::board_adapter::footprint_courtyard(fp, false),
    )
}

/// The bounding rectangle of a footprint's courtyard (either side), or `None`
/// when the footprint draws no courtyard at all. Reported by `locate` [H2.6]
/// and used for the off-board overhang measurement.
pub(crate) fn footprint_courtyard_rect(fp: &Footprint) -> Option<Rect> {
    let mut crtyd = Rect::empty();
    for g in &fp.drawings {
        if let FootprintGraphicItem::Shape(s) = g {
            if matches!(s.item.layer, PcbLayerId::FCrtYd | PcbLayerId::BCrtYd) {
                crtyd.add_shape(&s.shape);
            }
        }
    }
    crtyd.valid().then_some(crtyd)
}

/// Per-footprint extents used to CLASSIFY a `place-check` overlap: the whole
/// bbox (pads + all graphics), each pad's own box, the courtyard bbox, and —
/// the thing that actually decides a courtyard collision — the courtyard
/// POLYGONS. [notes C2, H2.5]
struct FpExtents {
    refdes: String,
    all: Rect,
    /// One box per pad (the same half-size extent `footprint_bbox` uses). Kept
    /// per pad, not unioned, so a small part sitting BETWEEN a connector's pad
    /// rows is not misreported as a pad collision.
    pads: Vec<Rect>,
    /// Pad numbers, parallel to `pads` (for the off-board detail).
    pad_names: Vec<String>,
    courtyard: Option<Rect>,
    /// (F.CrtYd, B.CrtYd) outlines; empty polysets when the side draws none.
    crtyd_poly: (ShapePolySet, ShapePolySet),
}

fn footprint_extents(fp: &Footprint) -> FpExtents {
    use kicad_pcb::padstack::ALL_LAYERS;
    let mut pads = Vec::with_capacity(fp.pads.len());
    let mut pad_names = Vec::with_capacity(fp.pads.len());
    for pad in &fp.pads {
        let props = pad.padstack.copper_layer(ALL_LAYERS);
        let hw = iu_mm(props.shape.size.x) / 2.0;
        let hh = iu_mm(props.shape.size.y) / 2.0;
        let (x, y) = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
        pads.push(Rect::new(x - hw, y - hh, x + hw, y + hh));
        pad_names.push(if pad.number.is_empty() {
            "(unnumbered)".to_string()
        } else {
            pad.number.clone()
        });
    }
    FpExtents {
        refdes: fp.reference().to_string(),
        all: footprint_bbox(fp),
        pads,
        pad_names,
        courtyard: footprint_courtyard_rect(fp),
        crtyd_poly: footprint_courtyards(fp),
    }
}

/// Do two footprints' courtyards REALLY overlap, and by how much?
///
/// `drc`'s `courtyard_clearance` provider tests front-vs-front and
/// back-vs-back courtyard POLYGONS with a poly-vs-poly collision
/// (`board_adapter::build_courtyard_inputs` → `polysets_collide`), so this uses
/// the very same pair of functions. Returns `(penetration_mm, area_mm2)` of the
/// intersection, or `None` when the courtyards do not collide.
///
/// [H2.5] `place-check` used to compare the courtyards' BOUNDING BOXES, which
/// reported overlaps `drc` never saw: an ESP32-C3 module's courtyard is T-shaped
/// (narrow at the antenna end), so parts placed in the notch — legally, and
/// silently accepted by `drc` — were flagged "U1 vs R3 (1.46 mm)" forever. The
/// depth is the smaller span of the ACTUAL intersection region, which for two
/// rectangular courtyards is exactly the old bbox penetration depth.
fn courtyard_overlap(a: &FpExtents, b: &FpExtents) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64)> = None;
    for (pa, pb) in [
        (&a.crtyd_poly.0, &b.crtyd_poly.0),
        (&a.crtyd_poly.1, &b.crtyd_poly.1),
    ] {
        if pa.outline_count() == 0 || pb.outline_count() == 0 {
            continue;
        }
        if kicad_drc::board_adapter::polysets_collide(pa, pb).is_none() {
            continue;
        }
        let mut hit = ShapePolySet::new();
        hit.boolean_intersection_of(pa, pb);
        let (depth, area) = if hit.outline_count() == 0 {
            // Touching/grazing only: collide says yes, the boolean yields no
            // area. Report a zero-depth contact rather than dropping it.
            (0.0, 0.0)
        } else {
            let bb = hit.bbox(0);
            let (w, h) = (iu_mm(bb.get_width() as i32), iu_mm(bb.get_height() as i32));
            (w.min(h), hit.area() / 1.0e12)
        };
        best = Some(match best {
            Some((d, ar)) if d >= depth => (d, ar),
            _ => (depth, area),
        });
    }
    best
}

/// Penetration depth (mm) of two rects: the SMALLER of the x/y overlap spans,
/// i.e. how far one part must move (along the better axis) to clear the other.
/// `None` when they do not overlap with positive area.
fn overlap_depth(a: &Rect, b: &Rect) -> Option<f64> {
    let ix = a.x1.min(b.x1) - a.x0.max(b.x0);
    let iy = a.y1.min(b.y1) - a.y0.max(b.y0);
    (ix > 0.0 && iy > 0.0).then(|| ix.min(iy))
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Gap (mm) between two rects; 0 when they touch or overlap.
fn rect_gap(a: &Rect, b: &Rect) -> f64 {
    let dx = (a.x0 - b.x1).max(b.x0 - a.x1).max(0.0);
    let dy = (a.y0 - b.y1).max(b.y0 - a.y1).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

fn poly_rect(poly: &kicad_math::shape_poly_set::ShapePolySet) -> Rect {
    let bb = poly.bbox(0);
    Rect::new(
        iu_mm(bb.get_x()),
        iu_mm(bb.get_y()),
        iu_mm(bb.get_right()),
        iu_mm(bb.get_bottom()),
    )
}

/// Footprint-owned zones (keepouts / rule areas) STRANDED by a pre-fix `pcbr`.
///
/// Before footprint zones were transformed with their part, `init` left every
/// footprint zone at its LIBRARY-LOCAL coordinates and `place` never moved it,
/// so on such a board the zone still sits where it would be if the part were at
/// (0,0), rotation 0. That gives a precise test that needs no library lookup:
/// a zone is stranded when it lies OUTSIDE its footprint's pad+graphics bbox
/// AND re-reading its outline as library-local (rotate by the footprint's
/// orientation, translate by its position — exactly the transform it missed)
/// brings it at least `STRANDED_GAIN_MM` closer to the footprint.
///
/// A plain "outside the footprint bbox" test is not enough: scanning the 210
/// stock KiCad footprints that carry zones (447 zones), correctly placed by
/// `init`, 4 zones legitimately lie just outside their part's bbox (e.g. an
/// antenna keepout beyond the module outline); none of them gets closer when
/// re-transformed, so the gain test rejects them. A footprint at the origin with
/// no rotation cannot be told apart — but there the stranded and correct
/// positions coincide, so nothing is wrong. Stranded keepouts raise phantom
/// `items_not_allowed` DRC errors where they lie and protect nothing where the
/// part is. [notes E5]
pub(crate) fn stranded_keepouts(board: &Board) -> Vec<Value> {
    const STRANDED_GAIN_MM: f64 = 1.0;
    let mut out = Vec::new();
    for fp in &board.footprints {
        if fp.zones.is_empty() {
            continue;
        }
        let fb = footprint_bbox(fp);
        for (zi, z) in fp.zones.iter().enumerate() {
            if z.poly.outline_count() == 0 {
                continue;
            }
            let zr = poly_rect(&z.poly);
            let gap_now = rect_gap(&zr, &fb);
            if gap_now <= 0.0 {
                continue;
            }
            let mut as_local = z.poly.clone();
            as_local.rotate(fp.orientation, Vector2I::new(0, 0));
            as_local.move_by(fp.pos);
            let lr = poly_rect(&as_local);
            let gap_local = rect_gap(&lr, &fb);
            if gap_local + STRANDED_GAIN_MM < gap_now {
                out.push(json!({
                    "ref": fp.reference(),
                    "zone_index": zi,
                    "rule_area": z.is_rule_area,
                    "zone_bbox_mm": [round3(zr.x0), round3(zr.y0), round3(zr.x1), round3(zr.y1)],
                    "footprint_bbox_mm": [round3(fb.x0), round3(fb.y0), round3(fb.x1), round3(fb.y1)],
                    "expected_bbox_mm": [round3(lr.x0), round3(lr.y0), round3(lr.x1), round3(lr.y1)],
                }));
            }
        }
    }
    out
}

/// `place-check` options. [H2.5]
#[derive(Default)]
pub struct PlaceCheckOpts {
    /// `--allow-overhang MM`: a part whose worst overhang past the board edge is
    /// at most this is reported as ACCEPTED, not offboard (default 0 — nothing
    /// is accepted, the historical behaviour).
    pub allow_overhang_mm: f64,
    /// `--allow-offboard R1,J1`: these refs may hang off the edge by any amount
    /// (a deliberate board-edge connector).
    pub allow_offboard: Vec<String>,
}

/// Which of a footprint's items leave the board outline, and by how much.
/// One row per offending item, deepest first: `what` names the pad / courtyard /
/// graphics extent, `side` the board edge it crosses, `overhang_mm` the distance
/// past it. [H2.5]
fn offboard_detail(e: &FpExtents, ob: &Rect) -> Vec<Value> {
    // How far `r` pokes past `ob`, per side; empty when fully inside.
    let sides = |r: &Rect| -> Vec<(&'static str, f64)> {
        [
            ("left", ob.x0 - r.x0),
            ("top", ob.y0 - r.y0),
            ("right", r.x1 - ob.x1),
            ("bottom", r.y1 - ob.y1),
        ]
        .into_iter()
        .filter(|&(_, d)| d > 0.0)
        .collect()
    };

    let mut rows: Vec<Value> = Vec::new();
    let push = |rows: &mut Vec<Value>, what: String, r: &Rect| {
        for (side, d) in sides(r) {
            rows.push(json!({
                "what": what,
                "side": side,
                "overhang_mm": round3(d),
                "bbox_mm": [round3(r.x0), round3(r.y0), round3(r.x1), round3(r.y1)],
            }));
        }
    };

    for (n, pr) in e.pads.iter().enumerate() {
        push(&mut rows, format!("pad {}.{}", e.refdes, e.pad_names[n]), pr);
    }
    if let Some(c) = &e.courtyard {
        push(&mut rows, "courtyard".to_string(), c);
    }
    // The pad+graphics extent also covers silk/fab. Report it for any board
    // edge no pad and no courtyard already explains, so nothing that leaves the
    // outline goes unmentioned — and nothing is listed twice.
    let covered: Vec<String> = rows
        .iter()
        .filter_map(|r| r["side"].as_str().map(str::to_string))
        .collect();
    let mut extent: Vec<Value> = Vec::new();
    push(&mut extent, "graphics".to_string(), &e.all);
    rows.extend(
        extent
            .into_iter()
            .filter(|r| !covered.iter().any(|c| c == r["side"].as_str().unwrap_or(""))),
    );

    rows.sort_by(|a, b| {
        b["overhang_mm"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&a["overhang_mm"].as_f64().unwrap_or(0.0))
    });
    rows
}

pub fn place_check(board_path: &str, opts: &PlaceCheckOpts, as_json: bool) {
    let board = load(board_path);

    // --- extents per footprint ---
    let ext: Vec<FpExtents> = board.footprints.iter().map(footprint_extents).collect();

    // --- overlaps: every footprint pair that REALLY collides ---
    //
    // Each pair names WHAT collides, most severe first —
    //   "pads"      a pad box of one part overlaps a pad box of the other
    //               (copper very likely collides);
    //   "courtyard" the courtyard POLYGONS overlap (exactly what `drc` reports
    //               as courtyards_overlap) but the pad extents do not;
    //   "bbox"      one of the two draws NO courtyard, so there is nothing to
    //               test but the pad+graphics boxes, and those overlap (`drc`
    //               reports missing_courtyard for such a part).
    // plus `overlap_mm`, the penetration depth of that collision (move a part
    // by this much along the better axis to clear it). [notes C2, H2.5]
    //
    // [H2.5] A silk/fab-only bbox overlap is NOT reported here any more: it is
    // not a placement error (`drc` files it as a silk warning, if at all), and
    // counting it meant `overlaps` could never reach the zero the workflow asks
    // for. Those pairs move to `graphic_overlaps`, which is informational.
    let mut overlaps: Vec<Value> = Vec::new();
    let mut graphic_overlaps: Vec<Value> = Vec::new();
    for i in 0..ext.len() {
        for j in (i + 1)..ext.len() {
            let (a, b) = (&ext[i], &ext[j]);
            let area = a.all.overlap_area(&b.all);
            if area <= 0.0 {
                // Bounding boxes disjoint ⇒ nothing inside them can collide.
                continue;
            }
            // Deepest pad-box vs pad-box overlap between the two parts.
            let pads = a
                .pads
                .iter()
                .flat_map(|pa| b.pads.iter().filter_map(move |pb| overlap_depth(pa, pb)))
                .fold(None, |m: Option<f64>, d| Some(m.map_or(d, |m| m.max(d))));
            let crtyd = courtyard_overlap(a, b);
            let has_crtyd = a.courtyard.is_some() && b.courtyard.is_some();
            let all = overlap_depth(&a.all, &b.all).unwrap_or(0.0);

            let (kind, depth) = match (pads, crtyd) {
                (Some(d), _) => ("pads", d),
                (None, Some((d, _))) => ("courtyard", d),
                // Neither pads nor courtyards collide. If a courtyard is
                // MISSING we cannot rule the pair out; otherwise it is
                // silk/fab only.
                (None, None) if !has_crtyd => ("bbox", all),
                (None, None) => {
                    graphic_overlaps.push(json!({
                        "a": a.refdes,
                        "b": b.refdes,
                        "kind": "graphics",
                        "overlap_mm": round3(all),
                        "area_mm2": round3(area),
                    }));
                    continue;
                }
            };
            overlaps.push(json!({
                "a": a.refdes,
                "b": b.refdes,
                "kind": kind,
                "overlap_mm": round3(depth),
                "courtyard_overlap_mm": crtyd.map(|(d, _)| round3(d)),
                "courtyard_overlap_area_mm2": crtyd.map(|(_, ar)| round3(ar)),
                "pads_overlap_mm": pads.map(round3),
                "area_mm2": round3(area),
            }));
        }
    }

    // --- stranded footprint keepouts (see `stranded_keepouts`) ---
    let stranded = stranded_keepouts(&board);

    // --- offboard: footprints whose geometry leaves the Edge.Cuts outline ---
    //
    // [H2.5] `offboard: ["U1"]` named the part and nothing else, so an agent had
    // to bisect test placements on a scratch copy to find the limit — when the
    // real cause was a courtyard poking 0.15 mm past one edge. Every offending
    // ITEM is now measured: which pad / courtyard / graphic crosses which board
    // edge, and by how many mm.
    let outline = board_outline_bbox(&board);
    let mut offboard: Vec<String> = Vec::new();
    let mut offboard_items: Vec<Value> = Vec::new();
    let mut offboard_allowed: Vec<Value> = Vec::new();
    if let Some(ob) = &outline {
        for e in &ext {
            let items = offboard_detail(e, ob);
            if items.is_empty() {
                continue;
            }
            let worst = items
                .iter()
                .map(|i| i["overhang_mm"].as_f64().unwrap_or(0.0))
                .fold(0.0_f64, f64::max);
            let row = json!({
                "ref": e.refdes,
                "overhang_mm": round3(worst),
                "what": items[0]["what"].clone(),
                "side": items[0]["side"].clone(),
                "items": items,
            });
            // An INTENTIONAL overhang (a board-edge connector, a castellated
            // module) can be accepted: by ref (`--allow-offboard J1`) or by
            // amount (`--allow-overhang 0.2`). Accepted parts are reported
            // separately so the decision stays visible, and `offboard` — the
            // number the placement loop drives to zero — can actually reach 0.
            if opts.allow_offboard.iter().any(|r| r == &e.refdes)
                || worst <= opts.allow_overhang_mm + 1e-9
            {
                offboard_allowed.push(row);
            } else {
                offboard.push(e.refdes.clone());
                offboard_items.push(row);
            }
        }
    }

    // --- ratsnest length + crossings ---
    let rats = ratsnest(&board);
    let ratsnest_len_mm: f64 = rats.iter().map(|e| e.len_mm).sum();
    let segs: Vec<((f64, f64), (f64, f64))> = rats
        .iter()
        .map(|e| ((e.a.x_mm, e.a.y_mm), (e.b.x_mm, e.b.y_mm)))
        .collect();
    let mut crossings = 0usize;
    for i in 0..segs.len() {
        for j in (i + 1)..segs.len() {
            if segments_cross(segs[i].0, segs[i].1, segs[j].0, segs[j].1) {
                crossings += 1;
            }
        }
    }

    if as_json {
        let doc = json!({
            "overlaps": overlaps,
            "graphic_overlaps": graphic_overlaps,
            "offboard": offboard,
            "offboard_items": offboard_items,
            "offboard_allowed": offboard_allowed,
            "ratsnest_len_mm": (ratsnest_len_mm * 1000.0).round() / 1000.0,
            "crossings": crossings,
            "outline_present": outline.is_some(),
            "stranded_keepouts": stranded,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "place-check: {} overlap pair(s), {} offboard, rats {:.3} mm, {} crossings{}{}",
            overlaps.len(),
            offboard.len(),
            ratsnest_len_mm,
            crossings,
            if outline.is_none() {
                " (no board outline)"
            } else {
                ""
            },
            if stranded.is_empty() {
                String::new()
            } else {
                format!(", {} STRANDED keepout(s)", stranded.len())
            },
        );
        if !overlaps.is_empty() {
            let pairs: Vec<String> = overlaps
                .iter()
                .map(|o| {
                    format!(
                        "{}~{} ({} overlap {:.3} mm)",
                        o["a"].as_str().unwrap_or("?"),
                        o["b"].as_str().unwrap_or("?"),
                        o["kind"].as_str().unwrap_or("?"),
                        o["overlap_mm"].as_f64().unwrap_or(0.0),
                    )
                })
                .collect();
            println!("  overlaps: {}", pairs.join(", "));
        }
        if !graphic_overlaps.is_empty() {
            let pairs: Vec<String> = graphic_overlaps
                .iter()
                .map(|o| {
                    format!("{}~{}", o["a"].as_str().unwrap_or("?"), o["b"].as_str().unwrap_or("?"))
                })
                .collect();
            println!(
                "  silk/fab graphics touch (NOT a placement error, not counted): {}",
                pairs.join(", ")
            );
        }
        // [H2.5] Say WHICH item is off the board and by how much, so the agent
        // can move the part by exactly that much instead of bisecting.
        for row in &offboard_items {
            println!(
                "  offboard: {} — {} is {:.3} mm past the {} board edge",
                row["ref"].as_str().unwrap_or("?"),
                row["what"].as_str().unwrap_or("?"),
                row["overhang_mm"].as_f64().unwrap_or(0.0),
                row["side"].as_str().unwrap_or("?"),
            );
            for it in row["items"].as_array().into_iter().flatten().skip(1) {
                println!(
                    "            also {} {:.3} mm past the {} edge",
                    it["what"].as_str().unwrap_or("?"),
                    it["overhang_mm"].as_f64().unwrap_or(0.0),
                    it["side"].as_str().unwrap_or("?"),
                );
            }
        }
        for row in &offboard_allowed {
            println!(
                "  offboard ACCEPTED: {} — {} is {:.3} mm past the {} board edge",
                row["ref"].as_str().unwrap_or("?"),
                row["what"].as_str().unwrap_or("?"),
                row["overhang_mm"].as_f64().unwrap_or(0.0),
                row["side"].as_str().unwrap_or("?"),
            );
        }
        for z in &stranded {
            let zb: Vec<f64> = z["zone_bbox_mm"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_f64()).collect())
                .unwrap_or_default();
            println!(
                "  STRANDED keepout: {}'s {} lies outside {} at ({:.2},{:.2})-({:.2},{:.2}) mm, \
                 still at library-local coordinates (left behind by an older pcbr placement); \
                 it raises phantom DRC errors there and does NOT protect the part's real region",
                z["ref"].as_str().unwrap_or("?"),
                if z["rule_area"].as_bool().unwrap_or(false) { "rule area" } else { "zone" },
                z["ref"].as_str().unwrap_or("?"),
                zb.first().copied().unwrap_or(0.0),
                zb.get(1).copied().unwrap_or(0.0),
                zb.get(2).copied().unwrap_or(0.0),
                zb.get(3).copied().unwrap_or(0.0),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_connectivity::{BoardItemRef, ConnectivityData};

    const REAL_BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/issue16182.kicad_pcb";

    /// Translating a footprint keeps it internally intact: every pad keeps its
    /// position RELATIVE to the footprint origin (so pads stay coincident with
    /// silk), and the origin lands exactly where asked.
    #[test]
    fn translate_keeps_footprint_intact() {
        let mut board = load(REAL_BOARD);
        let fi = find_footprint(&board, "R401").unwrap();

        // Snapshot pad offsets relative to the origin before the move.
        let before_origin = board.footprints[fi].pos;
        let before_offsets: Vec<Vector2I> = board.footprints[fi]
            .pads
            .iter()
            .map(|p| p.pos - before_origin)
            .collect();

        let new_pos = Vector2I::new(mm_to_iu(120.0), mm_to_iu(123.0));
        let delta = new_pos - before_origin;
        translate_footprint(&mut board.footprints[fi], delta);

        // Origin landed exactly.
        assert_eq!(board.footprints[fi].pos, new_pos);
        // Every pad kept its offset (footprint stayed rigid).
        for (pad, off) in board.footprints[fi].pads.iter().zip(&before_offsets) {
            assert_eq!(pad.pos - new_pos, *off, "pad drifted relative to origin");
        }
    }

    /// Rotating a footprint by 90° preserves the distance of every pad from the
    /// origin (a rigid rotation) and advances the footprint orientation.
    #[test]
    fn rotate_preserves_pad_radii() {
        let mut board = load(REAL_BOARD);
        let fi = find_footprint(&board, "U401").unwrap();
        let center = board.footprints[fi].pos;
        let before_orient = board.footprints[fi].orientation.as_degrees();

        let radii_before: Vec<f64> = board.footprints[fi]
            .pads
            .iter()
            .map(|p| {
                let d = p.pos - center;
                ((d.x as f64).powi(2) + (d.y as f64).powi(2)).sqrt()
            })
            .collect();

        rotate_footprint(
            &mut board.footprints[fi],
            center,
            EdaAngle::new(90.0, EdaAngleUnit::Degrees),
        );

        let radii_after: Vec<f64> = board.footprints[fi]
            .pads
            .iter()
            .map(|p| {
                let d = p.pos - center;
                ((d.x as f64).powi(2) + (d.y as f64).powi(2)).sqrt()
            })
            .collect();

        for (a, b) in radii_before.iter().zip(&radii_after) {
            assert!((a - b).abs() < 1.0, "pad radius changed under rotation");
        }
        let after_orient = board.footprints[fi].orientation.as_degrees();
        assert!(((after_orient - before_orient).rem_euclid(360.0) - 90.0).abs() < 1e-6);
    }

    /// Moving a footprint does NOT change which pads are electrically connected
    /// (placement is geometry, not netlist): the connectivity clusters are
    /// unaffected by a translate.
    #[test]
    fn move_preserves_netlist_membership() {
        let mut board = load(REAL_BOARD);
        let fi = find_footprint(&board, "R405").unwrap();
        let net_before = board.footprints[fi].pads[0].connected.net_code;
        translate_footprint(
            &mut board.footprints[fi],
            Vector2I::new(mm_to_iu(-30.0), mm_to_iu(10.0)),
        );
        assert_eq!(board.footprints[fi].pads[0].connected.net_code, net_before);

        // And connectivity still builds.
        let mut data = ConnectivityData::build(&board);
        let _ = data.connected_items(BoardItemRef::Pad(fi, 0), 0);
    }

    #[test]
    fn segments_cross_basic() {
        // An X crosses.
        assert!(segments_cross((0.0, 0.0), (2.0, 2.0), (0.0, 2.0), (2.0, 0.0)));
        // Parallel lines do not.
        assert!(!segments_cross((0.0, 0.0), (2.0, 0.0), (0.0, 1.0), (2.0, 1.0)));
        // Shared endpoint does not count as a crossing.
        assert!(!segments_cross((0.0, 0.0), (2.0, 2.0), (0.0, 0.0), (2.0, 0.0)));
    }
}
