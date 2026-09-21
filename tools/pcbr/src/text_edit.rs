//! `text` — move / rotate / hide a footprint's reference or value text. [H1.5]
//!
//! Every one of the six delivered boards finished with silk warnings (3, 11, 12,
//! 15, 39 and 44 of them), all reference designators overlapping other silk or
//! copper, and NONE of them fixable: `pcbr` could move a part but not its
//! reference text, so the only remedies were to move the part (wrecking a good
//! placement) or hand-edit the `.kicad_pcb`.
//!
//! The three edits KiCad's Text Properties dialog offers for a field are all
//! here, and `--ref` globs so a whole board can be fixed in one call:
//!
//! ```text
//! pcbr text --board B --ref R1 --offset 0,-1.6      # 1.6 mm above the origin
//! pcbr text --board B --ref R1 --rot 90             # absolute text angle
//! pcbr text --board B --ref '*' --hide              # drop every refdes silk
//! ```
//!
//! Hiding is a real DRC fix, not cosmetics: the DRC board adapter's `push_text`
//! early-outs on an invisible text (`board_adapter.rs:1911`), so a hidden
//! reference stops producing `silk_over_copper` / `silk_overlap` items.
//!
//! Positions are stored ABSOLUTE on the board (the parser bakes the footprint
//! transform into every child, exactly as for pads and silk), and the writer
//! converts back to the footprint-relative `(at …)` the file format wants. So
//! `--at` is a board coordinate and `--offset` is a board-space delta from the
//! footprint ORIGIN — what you read off a `render --refs`.

use kicad_eda::eda_shape::{EdaShape, ShapeT};
use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::footprint::FootprintGraphicItem;
use kicad_pcb::pcb_field::PcbField;
use kicad_pcb::PcbLayerId;
use serde_json::{json, Value};

use kicad_pcb::board::Board;

use crate::load::{die, iu_mm, load};
use crate::pad_edit::glob_match;
use crate::route::{mm_to_iu, write_board};
use crate::state_tag;

/// Which field of the footprint the edit addresses.
#[derive(Clone, Copy, PartialEq)]
enum Which {
    Reference,
    Value,
    Both,
}

fn parse_field(spec: Option<&str>) -> Which {
    match spec.unwrap_or("reference") {
        "reference" | "ref" | "R" => Which::Reference,
        "value" | "val" => Which::Value,
        "both" | "all" => Which::Both,
        other => die(&format!(
            "--field must be reference|value|both (got {other})"
        )),
    }
}

fn selects(which: Which, f: &PcbField) -> bool {
    match which {
        Which::Reference => f.is_reference(),
        Which::Value => f.is_value(),
        Which::Both => f.is_reference() || f.is_value(),
    }
}

fn field_name(f: &PcbField) -> &'static str {
    if f.is_reference() {
        "reference"
    } else if f.is_value() {
        "value"
    } else {
        "field"
    }
}

/// `X,Y` (mm).
fn parse_xy(flag: &str, s: &str) -> (f64, f64) {
    let (x, y) = s
        .split_once(',')
        .unwrap_or_else(|| die(&format!("bad {flag} '{s}' (want X,Y in mm)")));
    let x = x
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad {flag} x in '{s}'")));
    let y = y
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad {flag} y in '{s}'")));
    (x, y)
}

/// One `text` invocation.
pub struct TextCmd<'a> {
    pub board_path: &'a str,
    /// Footprint selector: a refdes, a comma list, or a `*` glob (`R*`, `*`).
    pub refs: &'a str,
    pub field: Option<&'a str>,
    /// Absolute board position (mm) for the text.
    pub at: Option<&'a str>,
    /// Board-space delta (mm) from the footprint ORIGIN.
    pub offset: Option<&'a str>,
    /// Absolute text angle (degrees).
    pub rot: Option<f64>,
    pub hide: bool,
    pub show: bool,
    /// R4-T4.3 — compute the move and REPORT what it would do to the
    /// silkscreen, without writing the board or minting a tag.
    pub dry_run: bool,
    pub out: Option<&'a str>,
    pub as_json: bool,
}

/// R4-T4.3 — the SILKSCREEN findings of a full DRC run, each keyed so two runs
/// over the same board can be diffed.
///
/// Silk fixing was guess-and-recheck: rp2040 spent 18 `text --at` moves and 3
/// DRC iterations taking 22 warnings to 0, and two of those guesses parked a
/// refdes on top of one it had just moved — a fact the board only told it on the
/// NEXT `drc`. `--dry-run` runs the same check the agent would run afterwards,
/// on the moved board, before anything is written.
///
/// The key is `type | message | affected-item labels`: stable across a run that
/// did not touch the item, and different the moment the pair or the geometry
/// changes. Positions are NOT in the key — a row that merely moved with the text
/// it names is the same finding, not a resolved one plus a new one.
fn silk_findings(board: &Board, project: Option<&Value>) -> Vec<(String, Value)> {
    let owners = crate::metrics::OwnerIndex::build(board);
    let run = crate::metrics::run_drc_result_with_project(board, None, project, false);
    let mut out: Vec<(String, Value)> = Vec::new();
    for v in run.violations.iter().chain(run.unconnected.iter()) {
        let key_type = v.item.settings_key();
        // Only what a text/graphic move can move: the silkscreen family and the
        // fab text checks. A copper finding is not this command's business and
        // would only add noise to the diff.
        if !(key_type.starts_with("silk") || key_type.starts_with("text")) {
            continue;
        }
        let mut what: Vec<String> = v.affected.iter().map(|a| owners.label(a)).collect();
        what.sort();
        let key = format!("{key_type}|{}|{}", v.item.error_message(), what.join(" + "));
        out.push((
            key,
            json!({
                "type": key_type,
                "severity": format!("{:?}", v.severity),
                "message": v.item.error_message(),
                "what": what,
                "at": v.affected.iter().map(|a| json!({
                    "what": owners.label(a),
                    "x": (a.pos.0 * 1000.0).round() / 1000.0,
                    "y": (a.pos.1 * 1000.0).round() / 1000.0,
                })).collect::<Vec<_>>(),
            }),
        ));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// `{total, by_type}` for one side of the dry-run diff.
fn findings_summary(rows: &[(String, Value)]) -> Value {
    let mut by_type: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for (_, r) in rows {
        *by_type.entry(r["type"].as_str().unwrap_or("?").to_string()).or_default() += 1;
    }
    json!({ "total": rows.len(), "by_type": by_type })
}

/// R4-T4.3 — the shared tail of a `--dry-run`: diff the silk findings, merge the
/// result into `payload` and print it. In text mode the caller has already
/// listed the edits it would make; this adds the verdict and the diff.
fn print_dry_run(
    as_json: bool,
    mut payload: Value,
    before: &[(String, Value)],
    after: &[(String, Value)],
) {
    let before_keys: std::collections::BTreeSet<&str> =
        before.iter().map(|(k, _)| k.as_str()).collect();
    let after_keys: std::collections::BTreeSet<&str> =
        after.iter().map(|(k, _)| k.as_str()).collect();
    let introduced: Vec<Value> = after
        .iter()
        .filter(|(k, _)| !before_keys.contains(k.as_str()))
        .map(|(_, r)| r.clone())
        .collect();
    let resolved: Vec<Value> = before
        .iter()
        .filter(|(k, _)| !after_keys.contains(k.as_str()))
        .map(|(_, r)| r.clone())
        .collect();
    let delta = after.len() as i64 - before.len() as i64;

    if as_json {
        payload["dry_run"] = json!(true);
        payload["written"] = json!(false);
        payload["out"] = Value::Null;
        payload["silk"] = json!({
            "before": findings_summary(before),
            "after": findings_summary(after),
            "delta": delta,
            "introduced": introduced,
            "resolved": resolved,
        });
        payload["note"] = json!(
            "nothing was written and no tag was minted; re-run without --dry-run to apply"
        );
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        return;
    }

    let what = |r: &Value| {
        r["what"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" + "))
            .unwrap_or_default()
    };
    println!(
        "dry-run: silk/text DRC {} -> {} ({delta:+}), {} resolved, {} introduced — nothing written",
        before.len(),
        after.len(),
        resolved.len(),
        introduced.len()
    );
    for r in &introduced {
        println!(
            "  INTRODUCED {} | {} | {}",
            r["type"].as_str().unwrap_or("?"),
            r["message"].as_str().unwrap_or("?"),
            what(r),
        );
    }
    for r in &resolved {
        println!("  resolved   {} | {}", r["type"].as_str().unwrap_or("?"), what(r));
    }
}

pub fn text(cmd: TextCmd) {
    let mut board = load(cmd.board_path);
    let which = parse_field(cmd.field);

    if cmd.hide && cmd.show {
        die("text: --hide and --show contradict each other; pick one");
    }
    let nothing = cmd.at.is_none() && cmd.offset.is_none() && cmd.rot.is_none() && !cmd.hide && !cmd.show;
    if nothing {
        die("text: nothing to do — pass --at X,Y, --offset dx,dy, --rot DEG, --hide or --show");
    }
    if cmd.at.is_some() && cmd.offset.is_some() {
        die("text: --at (absolute) and --offset (from the footprint origin) contradict each other");
    }

    let patterns: Vec<&str> = cmd.refs.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if patterns.is_empty() {
        die("text: --ref wants a refdes, a comma list, or a glob (R*, *)");
    }
    let targets: Vec<usize> = (0..board.footprints.len())
        .filter(|&i| {
            let r = board.footprints[i].reference();
            patterns.iter().any(|p| glob_match(p, r))
        })
        .collect();
    if targets.is_empty() {
        die(&format!("text: no footprint matches --ref {}", cmd.refs));
    }
    // An ABSOLUTE position for many texts would stack them all in one place —
    // almost never what was meant, and impossible to undo by eye.
    if cmd.at.is_some() && targets.len() > 1 {
        die(&format!(
            "text --at is a single absolute position but --ref {} matches {} footprints; \
             use --offset dx,dy for a batch",
            cmd.refs,
            targets.len()
        ));
    }

    if cmd.dry_run && cmd.out.is_some() {
        die("text: --dry-run writes nothing, so --out has no meaning; drop one of them");
    }

    let at = cmd.at.map(|s| parse_xy("--at", s));
    let offset = cmd.offset.map(|s| parse_xy("--offset", s));

    // R4-T4.3 — measure the silkscreen BEFORE the edit is applied in memory, so
    // the diff below is a real before/after of this one move.
    let project = cmd.dry_run.then(|| crate::netclass::load_sibling_project(cmd.board_path)).flatten();
    let before_silk = cmd.dry_run.then(|| silk_findings(&board, project.as_ref()));

    let mut changed: Vec<Value> = Vec::new();
    for fi in targets {
        let origin = board.footprints[fi].pos;
        let refdes = board.footprints[fi].reference().to_string();
        for f in board.footprints[fi].fields.iter_mut() {
            if !selects(which, f) {
                continue;
            }
            let before = json!({
                "x": iu_mm(f.text.text.pos.x),
                "y": iu_mm(f.text.text.pos.y),
                "rot": f.text.text.attrs.angle.as_degrees(),
                "visible": f.text.text.visible,
            });
            if let Some((x, y)) = at {
                f.text.text.pos = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
            }
            if let Some((dx, dy)) = offset {
                f.text.text.pos = Vector2I::new(origin.x + mm_to_iu(dx), origin.y + mm_to_iu(dy));
            }
            if let Some(deg) = cmd.rot {
                f.text.text.attrs.angle = EdaAngle::new(deg, EdaAngleUnit::Degrees).normalize();
            }
            if cmd.hide {
                f.text.text.visible = false;
            }
            if cmd.show {
                f.text.text.visible = true;
            }
            changed.push(json!({
                "ref": refdes,
                "field": field_name(f),
                "from": before,
                "to": {
                    "x": iu_mm(f.text.text.pos.x),
                    "y": iu_mm(f.text.text.pos.y),
                    "rot": f.text.text.attrs.angle.as_degrees(),
                    "visible": f.text.text.visible,
                },
            }));
        }
    }

    if changed.is_empty() {
        die("text: the selected footprints carry no such field");
    }

    // ---- dry run: report the move + what it does to the silkscreen ----
    if let Some(before) = before_silk {
        let after = silk_findings(&board, project.as_ref());
        if !cmd.as_json {
            for c in &changed {
                println!(
                    "text (dry-run): {} {} -> ({:.3}, {:.3}) rot {:.1} {}",
                    c["ref"].as_str().unwrap_or("?"),
                    c["field"].as_str().unwrap_or("?"),
                    c["to"]["x"].as_f64().unwrap_or(0.0),
                    c["to"]["y"].as_f64().unwrap_or(0.0),
                    c["to"]["rot"].as_f64().unwrap_or(0.0),
                    if c["to"]["visible"].as_bool().unwrap_or(true) { "visible" } else { "hidden" },
                );
            }
        }
        print_dry_run(
            cmd.as_json,
            json!({ "changed": changed.len(), "fields": changed }),
            &before,
            &after,
        );
        return;
    }

    let dest = cmd.out.unwrap_or(cmd.board_path);
    let in_place = cmd.out.is_none();
    if in_place {
        state_tag::seed_baseline(cmd.board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| {
        state_tag::mint(
            cmd.board_path,
            "text",
            &format!("{} field(s)", changed.len()),
        )
    });

    if cmd.as_json {
        let mut doc = json!({ "changed": changed.len(), "fields": changed, "out": dest });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        for c in &changed {
            println!(
                "text: {} {} -> ({:.3}, {:.3}) rot {:.1} {}",
                c["ref"].as_str().unwrap_or("?"),
                c["field"].as_str().unwrap_or("?"),
                c["to"]["x"].as_f64().unwrap_or(0.0),
                c["to"]["y"].as_f64().unwrap_or(0.0),
                c["to"]["rot"].as_f64().unwrap_or(0.0),
                if c["to"]["visible"].as_bool().unwrap_or(true) { "visible" } else { "hidden" },
            );
        }
        println!("text: changed {} field(s) -> {dest}", changed.len());
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

// ---------------------------------------------------------------------------
// `silk` — list / move / re-layer / delete a footprint's own SILKSCREEN
// GRAPHICS and `fp_text`s. [R3-17]
//
// `text` moves FIELDS (the reference and value). A footprint also carries its
// own silk GRAPHICS — the body outline, the pin-1 marker, a polarity bar — and
// its own non-field `fp_text`s, and nothing in `pcbr` could touch those. So
// `W silk_edge_clearance | Graphic on Edge.Cuts / Graphic on F.Silkscreen
// [J1 graphic] x2` on an edge connector was UNFIXABLE: two round-3 boards
// shipped with permanent DRC warnings, because the only remedies were to move
// the connector inboard (making the port unusable, and ripping five routed
// nets) or to hand-edit the footprint.
//
// SCOPE — say it plainly, because it is the honest limit: this edits the
// footprint INSTANCE stored in this `.kicad_pcb`, which is what is plotted and
// what DRC reads. It does NOT edit the footprint LIBRARY, so re-importing or
// updating the footprint from its library would undo it (exactly as for a
// graphic edited in KiCad's board editor).
// ---------------------------------------------------------------------------

fn is_silk_layer(l: PcbLayerId) -> bool {
    matches!(l, PcbLayerId::FSilkS | PcbLayerId::BSilkS)
}

fn layer_name(l: PcbLayerId) -> String {
    kicad_pcb::lset::Lset::name(l)
}

fn shape_kind(s: &EdaShape) -> &'static str {
    match s.shape {
        ShapeT::Segment => "segment",
        ShapeT::Rectangle => "rect",
        ShapeT::Arc => "arc",
        ShapeT::Circle => "circle",
        ShapeT::Poly => "poly",
        ShapeT::Bezier => "bezier",
        _ => "shape",
    }
}

/// Every absolute geometry point of one footprint graphic, for a translate.
/// (A local twin of `place.rs`'s footprint-wide visitor: this moves ONE child,
/// not the whole part — the whole point of the command.)
fn translate_graphic(g: &mut FootprintGraphicItem, d: Vector2I) {
    let shape = |s: &mut EdaShape| {
        s.start += d;
        s.end += d;
        match s.shape {
            ShapeT::Arc => {
                s.arc_center += d;
                // Move the cached triplet with the live points so the
                // serializer's no-churn `get_arc_mid` fast path stays valid.
                s.arc_mid_data.mid += d;
                s.arc_mid_data.start += d;
                s.arc_mid_data.end += d;
                s.arc_mid_data.center += d;
            }
            ShapeT::Bezier => {
                s.bezier_c1 += d;
                s.bezier_c2 += d;
                for p in s.bezier_points.iter_mut() {
                    *p += d;
                }
            }
            ShapeT::Poly => s.poly.move_by(d),
            _ => {}
        }
    };
    match g {
        FootprintGraphicItem::Shape(s) => shape(&mut s.shape),
        FootprintGraphicItem::Text(t) => t.text.pos += d,
        FootprintGraphicItem::Textbox(tb) => {
            shape(&mut tb.shape.shape);
            tb.text.pos += d;
        }
        _ => {}
    }
}

/// The item's bounding box in mm (the number an agent compares against the
/// board outline when chasing `silk_edge_clearance`).
fn graphic_bbox_mm(g: &FootprintGraphicItem) -> Option<[f64; 4]> {
    let mut pts: Vec<Vector2I> = Vec::new();
    match g {
        FootprintGraphicItem::Shape(s) => {
            let e = &s.shape;
            match e.shape {
                ShapeT::Circle => {
                    let (c, r) = (e.get_center(), e.get_radius());
                    pts.push(Vector2I::new(c.x - r, c.y - r));
                    pts.push(Vector2I::new(c.x + r, c.y + r));
                }
                ShapeT::Arc => {
                    pts.extend([e.start, e.end, e.get_arc_mid()]);
                }
                ShapeT::Poly => {
                    for i in 0..e.poly.outline_count() {
                        pts.extend(e.poly.outline(i).cpoints().iter().copied());
                    }
                }
                _ => pts.extend([e.start, e.end]),
            }
        }
        FootprintGraphicItem::Text(t) => pts.push(t.text.pos),
        FootprintGraphicItem::Textbox(tb) => pts.extend([tb.shape.shape.start, tb.shape.shape.end]),
        _ => {}
    }
    if pts.is_empty() {
        return None;
    }
    let (mut x0, mut y0) = (f64::MAX, f64::MAX);
    let (mut x1, mut y1) = (f64::MIN, f64::MIN);
    for p in pts {
        let (x, y) = (iu_mm(p.x), iu_mm(p.y));
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    Some([x0, y0, x1, y1])
}

/// The item's UUID — the STABLE handle. The writer re-sorts a footprint's
/// graphics on save (by layer, then geometry, as KiCad does), so an item's
/// position in `fp.drawings` — the `index` — can change after ANY edit that is
/// written back (re-layering one moves it in the sort). An index from a listing
/// taken before a write can therefore name a DIFFERENT item afterwards; the
/// uuid cannot.
fn graphic_uuid(g: &FootprintGraphicItem) -> Option<String> {
    match g {
        FootprintGraphicItem::Shape(s) => Some(s.item.uuid.to_string()),
        FootprintGraphicItem::Text(t) => Some(t.item.uuid.to_string()),
        FootprintGraphicItem::Textbox(tb) => Some(tb.shape.item.uuid.to_string()),
        _ => None,
    }
}

fn graphic_layer(g: &FootprintGraphicItem) -> Option<PcbLayerId> {
    match g {
        FootprintGraphicItem::Shape(s) => Some(s.item.layer),
        FootprintGraphicItem::Text(t) => Some(t.item.layer),
        FootprintGraphicItem::Textbox(tb) => Some(tb.shape.item.layer),
        _ => None,
    }
}

fn set_graphic_layer(g: &mut FootprintGraphicItem, l: PcbLayerId) {
    match g {
        FootprintGraphicItem::Shape(s) => s.item.layer = l,
        FootprintGraphicItem::Text(t) => t.item.layer = l,
        FootprintGraphicItem::Textbox(tb) => tb.shape.item.layer = l,
        _ => {}
    }
}

fn describe_graphic(idx: usize, g: &FootprintGraphicItem) -> Value {
    let layer = graphic_layer(g).map(layer_name).unwrap_or_default();
    let mut v = json!({ "index": idx, "uuid": graphic_uuid(g), "layer": layer });
    match g {
        FootprintGraphicItem::Shape(s) => {
            v["kind"] = json!(shape_kind(&s.shape));
            v["width_mm"] = json!(iu_mm(s.shape.stroke.width));
            v["start"] = json!([iu_mm(s.shape.start.x), iu_mm(s.shape.start.y)]);
            v["end"] = json!([iu_mm(s.shape.end.x), iu_mm(s.shape.end.y)]);
        }
        FootprintGraphicItem::Text(t) => {
            v["kind"] = json!("text");
            v["text"] = json!(t.text.text);
            v["visible"] = json!(t.text.visible);
            v["at"] = json!([iu_mm(t.text.pos.x), iu_mm(t.text.pos.y)]);
        }
        FootprintGraphicItem::Textbox(_) => v["kind"] = json!("textbox"),
        _ => v["kind"] = json!("other"),
    }
    if let Some(b) = graphic_bbox_mm(g) {
        v["bbox_mm"] = json!(b);
    }
    v
}

/// One `silk` invocation.
pub struct SilkCmd<'a> {
    pub board_path: &'a str,
    /// Footprint selector: a refdes, a comma list, or a `*` glob.
    pub refs: &'a str,
    /// Comma list of item indices or uuids (as reported by the listing).
    /// Absent = every silk graphic of the matched footprints.
    pub index: Option<&'a str>,
    /// Board-space translation (mm).
    pub offset: Option<&'a str>,
    /// Move the item to another layer — `F.Fab` keeps the drawing as
    /// fabrication documentation while taking it off the silkscreen.
    pub to_layer: Option<&'a str>,
    pub delete: bool,
    pub hide: bool,
    pub show: bool,
    /// R4-T4.3 — same contract as `text --dry-run`: compute the edit and report
    /// what it would do to the silkscreen, writing nothing.
    pub dry_run: bool,
    pub out: Option<&'a str>,
    pub as_json: bool,
}

pub fn silk(cmd: SilkCmd) {
    let mut board = load(cmd.board_path);

    let actions = [
        cmd.offset.is_some(),
        cmd.to_layer.is_some(),
        cmd.delete,
        cmd.hide,
        cmd.show,
    ]
    .iter()
    .filter(|b| **b)
    .count();
    if cmd.delete && actions > 1 {
        die("silk: --delete cannot be combined with another action");
    }
    if cmd.hide && cmd.show {
        die("silk: --hide and --show contradict each other; pick one");
    }

    let patterns: Vec<&str> = cmd.refs.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if patterns.is_empty() {
        die("silk: --ref wants a refdes, a comma list, or a glob (J*, *)");
    }
    let targets: Vec<usize> = (0..board.footprints.len())
        .filter(|&i| {
            let r = board.footprints[i].reference();
            patterns.iter().any(|p| glob_match(p, r))
        })
        .collect();
    if targets.is_empty() {
        die(&format!("silk: no footprint matches --ref {}", cmd.refs));
    }

    // `--index` takes listing indices (`3`) or item uuids / uuid prefixes of
    // at least 8 hex chars (`f55be740`). Prefer the uuid for a multi-step edit:
    // it survives the re-sort every write performs; the index does not.
    enum Sel {
        Index(usize),
        Uuid(String),
    }
    let wanted: Option<Vec<Sel>> = cmd.index.map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| {
                // A token of 8+ chars is a uuid (prefix) even when it is all
                // digits (`20000000…` is a real uuid prefix); no footprint has
                // ten million graphics, so this never shadows an index.
                if t.len() >= 8 && t.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
                    Sel::Uuid(t.to_ascii_lowercase())
                } else if let Ok(i) = t.parse::<usize>() {
                    Sel::Index(i)
                } else {
                    die(&format!(
                        "silk: --index wants listing indices or item uuids (>= 8 hex chars); got '{t}'"
                    ))
                }
            })
            .collect()
    });
    let selected = |idx: usize, g: &FootprintGraphicItem| {
        wanted.as_ref().is_none_or(|w| {
            w.iter().any(|sel| match sel {
                Sel::Index(i) => *i == idx,
                Sel::Uuid(u) => graphic_uuid(g).is_some_and(|gu| gu.starts_with(u.as_str())),
            })
        })
    };

    // A uuid (prefix) must name exactly ONE silk graphic among the matched
    // footprints: an ambiguous prefix silently editing several items is the
    // very failure uuid addressing exists to prevent.
    if let Some(w) = &wanted {
        for sel in w {
            let Sel::Uuid(u) = sel else { continue };
            let hits: Vec<String> = targets
                .iter()
                .flat_map(|&fi| board.footprints[fi].drawings.iter())
                .filter(|g| graphic_layer(g).is_some_and(is_silk_layer))
                .filter_map(graphic_uuid)
                .filter(|gu| gu.starts_with(u.as_str()))
                .collect();
            match hits.len() {
                0 => die(&format!("silk: no silk graphic of --ref {} has uuid {u}", cmd.refs)),
                1 => {}
                _ => die(&format!(
                    "silk: uuid prefix {u} is ambiguous — it matches {} silk graphics ({}); \
                     give more characters",
                    hits.len(),
                    hits.join(", ")
                )),
            }
        }
    }

    if cmd.dry_run && cmd.out.is_some() {
        die("silk: --dry-run writes nothing, so --out has no meaning; drop one of them");
    }

    let to_layer = cmd.to_layer.map(|n| {
        crate::render::layer_from_name_any(n)
            .unwrap_or_else(|| die(&format!("silk: --to-layer: unknown layer name '{n}'")))
    });
    let offset = cmd.offset.map(|s| parse_xy("--offset", s));

    // ---- listing mode (no action): report what is there ----
    if actions == 0 {
        let mut fps: Vec<Value> = Vec::new();
        // R4-T4.2 — the FLAT row list, every row carrying its own `ref`. The
        // listing used to publish `items` twice with two different TYPES: a
        // COUNT at the top level and a LIST inside each `footprints` entry. A
        // reader written against the documented `{ref, items:[{index,uuid,…}]}`
        // died with `KeyError: 'ref'`, and one written against the top-level
        // `items` got an integer where it expected rows. `items` is now always
        // the row list, `count` is the count, and `ref` is at the top level
        // whenever exactly one footprint matched (the documented shape);
        // `footprints` keeps the per-part grouping for existing consumers.
        let mut all: Vec<Value> = Vec::new();
        for &fi in &targets {
            let fp = &board.footprints[fi];
            let refdes = fp.reference().to_string();
            let items: Vec<Value> = fp
                .drawings
                .iter()
                .enumerate()
                .filter(|(i, g)| selected(*i, g) && graphic_layer(g).is_some_and(is_silk_layer))
                .map(|(i, g)| {
                    let mut row = describe_graphic(i, g);
                    row["ref"] = json!(refdes);
                    row
                })
                .collect();
            all.extend(items.iter().cloned());
            fps.push(json!({ "ref": refdes, "items": items }));
        }
        let total = all.len();
        if cmd.as_json {
            let mut doc = json!({
                "ref": (targets.len() == 1)
                    .then(|| board.footprints[targets[0]].reference().to_string()),
                "refs": targets
                    .iter()
                    .map(|&fi| board.footprints[fi].reference().to_string())
                    .collect::<Vec<_>>(),
                "items": all,
                "count": total,
                "footprints": fps,
            });
            // Belt and braces for a reader that indexes `footprints[0]`: the
            // old key stays, the old *type* of `items` does not.
            doc["footprint_count"] = json!(targets.len());
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        } else {
            for f in &fps {
                println!("silk: {}", f["ref"].as_str().unwrap_or("?"));
                let empty = vec![];
                for it in f["items"].as_array().unwrap_or(&empty) {
                    println!(
                        "  [{}] uuid {} {} on {} bbox {}",
                        it["index"],
                        it["uuid"].as_str().map(|u| &u[..u.len().min(8)]).unwrap_or("?"),
                        it["kind"].as_str().unwrap_or("?"),
                        it["layer"].as_str().unwrap_or("?"),
                        it["bbox_mm"]
                    );
                }
            }
            println!(
                "silk: {total} silk graphic(s); act with --offset dx,dy | --to-layer F.Fab | \
                 --delete | --hide (fp_text), optionally --index N or --index <uuid>. \
                 Indices can change after any write (the file is re-sorted); uuids do not."
            );
        }
        return;
    }

    // ---- edit mode ----
    let project = cmd.dry_run.then(|| crate::netclass::load_sibling_project(cmd.board_path)).flatten();
    let before_silk = cmd.dry_run.then(|| silk_findings(&board, project.as_ref()));
    let mut changed: Vec<Value> = Vec::new();
    for &fi in &targets {
        let refdes = board.footprints[fi].reference().to_string();
        let n = board.footprints[fi].drawings.len();
        // Walk high-to-low so a --delete cannot shift the indices of items not
        // yet visited; the reported index stays the one the listing printed.
        for i in (0..n).rev() {
            let g = &board.footprints[fi].drawings[i];
            if !selected(i, g) || !graphic_layer(g).is_some_and(is_silk_layer) {
                continue;
            }
            let before = describe_graphic(i, g);
            if cmd.delete {
                board.footprints[fi].drawings.remove(i);
                changed.push(json!({ "ref": refdes, "action": "delete", "item": before }));
                continue;
            }
            let g = &mut board.footprints[fi].drawings[i];
            if let Some((dx, dy)) = offset {
                translate_graphic(g, Vector2I::new(mm_to_iu(dx), mm_to_iu(dy)));
            }
            if let Some(l) = to_layer {
                set_graphic_layer(g, l);
            }
            if cmd.hide || cmd.show {
                match g {
                    FootprintGraphicItem::Text(t) => t.text.visible = cmd.show,
                    // A shape has no visibility bit in the file format — the
                    // way to take it off the silkscreen is --to-layer or
                    // --delete. Say so instead of silently doing nothing.
                    _ => die(&format!(
                        "silk: {refdes} item {i} is a {} — a graphic has no visibility flag in the \
                         .kicad_pcb format. Use --to-layer F.Fab (keeps it as fab documentation, \
                         off the silkscreen) or --delete.",
                        before["kind"].as_str().unwrap_or("shape")
                    )),
                }
            }
            let after = describe_graphic(i, &board.footprints[fi].drawings[i]);
            changed.push(json!({ "ref": refdes, "action": "edit", "from": before, "to": after }));
        }
    }

    if changed.is_empty() {
        die(&format!(
            "silk: --ref {} matched {} footprint(s) but no silk graphic was selected \
             (run `silk --ref {}` with no action to list them)",
            cmd.refs, targets.len(), cmd.refs
        ));
    }
    changed.reverse();

    if let Some(before) = before_silk {
        let after = silk_findings(&board, project.as_ref());
        print_dry_run(
            cmd.as_json,
            json!({ "changed": changed.len(), "graphics": changed }),
            &before,
            &after,
        );
        return;
    }

    let dest = cmd.out.unwrap_or(cmd.board_path);
    let in_place = cmd.out.is_none();
    if in_place {
        state_tag::seed_baseline(cmd.board_path);
    }
    write_board(&board, dest);
    let minted = in_place
        .then(|| state_tag::mint(cmd.board_path, "silk", &format!("{} graphic(s)", changed.len())));

    if cmd.as_json {
        let mut doc = json!({
            "changed": changed.len(),
            "graphics": changed,
            "out": dest,
            "note": "`index` is the position BEFORE this write; saving re-sorts a footprint's \
                     graphics, so re-list before reusing an index — or address items by `uuid`, \
                     which is stable",
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        for c in &changed {
            println!(
                "silk: {} [{}] {}",
                c["ref"].as_str().unwrap_or("?"),
                c.get("item").unwrap_or(&c["to"])["index"],
                c["action"].as_str().unwrap_or("?"),
            );
        }
        println!("silk: changed {} graphic(s) -> {dest}", changed.len());
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}
