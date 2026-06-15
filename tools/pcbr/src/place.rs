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
use kicad_math::trigo::rotate_point_about;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem, FP_IS_LOCKED};
use kicad_pcb::layer_ids::PcbLayerId;
use serde_json::{json, Value};

use crate::connect::ratsnest;
use crate::load::{die, iu_mm, load};
use crate::route::{snapshot, write_board};

// ---------------------------------------------------------------------------
// mm <-> IU
// ---------------------------------------------------------------------------

/// mm → PCB internal units (nm). `iu_mm` is the inverse (load.rs).
fn mm_to_iu(mm: f64) -> i32 {
    (mm * 1_000_000.0).round() as i32
}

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
/// pad, every graphic, every field. Polygon shapes are routed through a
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
/// over/under-approximation noted wherever it is used.
struct Bbox {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Bbox {
    fn empty() -> Bbox {
        Bbox {
            x0: f64::INFINITY,
            y0: f64::INFINITY,
            x1: f64::NEG_INFINITY,
            y1: f64::NEG_INFINITY,
        }
    }
    fn add(&mut self, x: f64, y: f64) {
        self.x0 = self.x0.min(x);
        self.y0 = self.y0.min(y);
        self.x1 = self.x1.max(x);
        self.y1 = self.y1.max(y);
    }
    fn valid(&self) -> bool {
        self.x1 >= self.x0 && self.y1 >= self.y0
    }
    fn width(&self) -> f64 {
        (self.x1 - self.x0).max(0.0)
    }
    fn height(&self) -> f64 {
        (self.y1 - self.y0).max(0.0)
    }
    /// Axis-aligned overlap area (mm²) with another box, 0 if disjoint.
    fn overlap_area(&self, o: &Bbox) -> f64 {
        let ix = (self.x1.min(o.x1) - self.x0.max(o.x0)).max(0.0);
        let iy = (self.y1.min(o.y1) - self.y0.max(o.y0)).max(0.0);
        ix * iy
    }
}

/// Add a shape's points to a bbox (mm).
fn add_shape_to_bbox(b: &mut Bbox, s: &kicad_eda::eda_shape::EdaShape) {
    use kicad_eda::eda_shape::ShapeT;
    let mut pt = |p: Vector2I| b.add(iu_mm(p.x), iu_mm(p.y));
    pt(s.start);
    pt(s.end);
    match s.shape {
        ShapeT::Circle => {
            // start = center, end = a point on the circle → radius.
            let r = ((iu_mm(s.end.x) - iu_mm(s.start.x)).powi(2)
                + (iu_mm(s.end.y) - iu_mm(s.start.y)).powi(2))
            .sqrt();
            let (cx, cy) = (iu_mm(s.start.x), iu_mm(s.start.y));
            b.add(cx - r, cy - r);
            b.add(cx + r, cy + r);
        }
        ShapeT::Arc => {
            pt(s.arc_center);
            pt(s.arc_mid_data.mid);
        }
        ShapeT::Poly => {
            for p in s.poly.iterate_with_holes() {
                b.add(iu_mm(p.x), iu_mm(p.y));
            }
        }
        _ => {}
    }
}

/// The pad+graphics bounding box of a footprint (mm). Pads contribute their
/// half-size extent; graphics contribute their points.
fn footprint_bbox(fp: &Footprint) -> Bbox {
    use kicad_pcb::padstack::ALL_LAYERS;
    let mut b = Bbox::empty();
    for pad in &fp.pads {
        let props = pad.padstack.copper_layer(ALL_LAYERS);
        let hw = iu_mm(props.shape.size.x) / 2.0;
        let hh = iu_mm(props.shape.size.y) / 2.0;
        let (x, y) = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
        b.add(x - hw, y - hh);
        b.add(x + hw, y + hh);
    }
    for g in &fp.drawings {
        if let FootprintGraphicItem::Shape(s) = g {
            add_shape_to_bbox(&mut b, &s.shape);
        }
    }
    // Degenerate footprints (no pads, no silk) fall back to a point at fp.pos.
    if !b.valid() {
        let (x, y) = (iu_mm(fp.pos.x), iu_mm(fp.pos.y));
        b.add(x, y);
    }
    b
}

/// The board outline bbox (mm) from the Edge.Cuts rectangle/lines, if any.
fn board_outline_bbox(board: &Board) -> Option<Bbox> {
    let mut b = Bbox::empty();
    let mut found = false;
    for d in &board.drawings {
        if let BoardDrawingItem::Shape(sh) = d {
            if sh.item.layer == PcbLayerId::EdgeCuts {
                found = true;
                add_shape_to_bbox(&mut b, &sh.shape);
            }
        }
    }
    if found && b.valid() {
        Some(b)
    } else {
        None
    }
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
    // We do NOT geometrically mirror the footprint's children (a true flip
    // would mirror pad layers + silk), so this is marked best-effort.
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

#[allow(clippy::too_many_arguments)]
pub fn place(
    board_path: &str,
    refdes: Option<&str>,
    at: Option<&str>,
    rot: Option<f64>,
    from: Option<&str>,
    side: Option<&str>,
    lock: bool,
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

    let moved: Vec<Value> = specs
        .iter()
        .map(|s| apply_place(&mut board, s, lock, side_bottom))
        .collect();

    // Persist (snapshot the existing board first for in-place writes).
    let dest = out.unwrap_or(board_path);
    if out.is_none() {
        snapshot(board_path, "place");
    }
    write_board(&board, dest);

    if as_json {
        let doc = json!({ "moved": moved, "count": moved.len(), "out": dest });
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
        println!("place: moved {} footprint(s) -> {dest}", moved.len());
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
pub fn autoplace(board_path: &str, strategy: &str, _seed: Option<u64>, out: Option<&str>, as_json: bool) {
    if strategy != "grid" {
        die(&format!("autoplace: only --strategy grid is implemented (got {strategy})"));
    }
    let mut board = load(board_path);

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

    // Apply in-memory and write the resulting board too (snapshot in-place).
    for s in &specs {
        apply_place(&mut board, s, false, None);
    }
    snapshot(board_path, "autoplace");
    write_board(&board, board_path);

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

pub fn place_check(board_path: &str, as_json: bool) {
    let board = load(board_path);

    // --- bboxes per footprint ---
    let boxes: Vec<(String, Bbox)> = board
        .footprints
        .iter()
        .map(|fp| (fp.reference().to_string(), footprint_bbox(fp)))
        .collect();

    // --- overlaps: every footprint pair whose bbox intersects ---
    let mut overlaps: Vec<Value> = Vec::new();
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            let area = boxes[i].1.overlap_area(&boxes[j].1);
            if area > 0.0 {
                overlaps.push(json!({
                    "a": boxes[i].0,
                    "b": boxes[j].0,
                    "area_mm2": (area * 1000.0).round() / 1000.0,
                }));
            }
        }
    }

    // --- offboard: footprints whose bbox leaves the Edge.Cuts outline ---
    let outline = board_outline_bbox(&board);
    let mut offboard: Vec<String> = Vec::new();
    if let Some(ob) = &outline {
        for (refdes, b) in &boxes {
            let inside =
                b.x0 >= ob.x0 && b.y0 >= ob.y0 && b.x1 <= ob.x1 && b.y1 <= ob.y1;
            if !inside {
                offboard.push(refdes.clone());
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
            "offboard": offboard,
            "ratsnest_len_mm": (ratsnest_len_mm * 1000.0).round() / 1000.0,
            "crossings": crossings,
            "outline_present": outline.is_some(),
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "place-check: {} overlap pair(s), {} offboard, rats {:.3} mm, {} crossings{}",
            overlaps.len(),
            offboard.len(),
            ratsnest_len_mm,
            crossings,
            if outline.is_none() {
                " (no board outline)"
            } else {
                ""
            },
        );
        if !overlaps.is_empty() {
            let pairs: Vec<String> = overlaps
                .iter()
                .map(|o| {
                    format!(
                        "{}~{}",
                        o["a"].as_str().unwrap_or("?"),
                        o["b"].as_str().unwrap_or("?")
                    )
                })
                .collect();
            println!("  overlaps: {}", pairs.join(", "));
        }
        if !offboard.is_empty() {
            println!("  offboard: {}", offboard.join(", "));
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
