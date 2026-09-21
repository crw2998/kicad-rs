//! `footprint` — read a LIBRARY footprint's geometry BEFORE it is on a board.
//!
//! [R3-01] The most-reported friction of round 3 (4 of 6 agents). `locate`
//! answers "where is this part's pad 3, and what net is on it" — but only for a
//! part that is already placed, and it never reported a pad's SIZE. So every
//! agent that had to decide a placement, a track width or a pour rectangle
//! before routing fell back to grepping the library:
//!
//! ```text
//! grep -A6 '(pad "A6"' .../USB_C_Receptacle_HRO_TYPE-C-31-M-12.kicad_mod
//!   -> (size 0.3 1.45)
//! ```
//!
//! That cost 10-20 minutes per session "and several arithmetic slips", and one
//! agent derived a WRONG rotation assumption from it (it assumed the USB-C pads
//! faced the other way). This command answers the question directly, for a
//! footprint that is not on any board, at any rotation:
//!
//! ```text
//! pcbr footprint --lib-id Resistor_SMD:R_0603_1608Metric --rot 270 --json
//! ```
//!
//! It parses the `.kicad_mod` with the same parser `init` uses, applies the
//! rotation with the same `place::rotate_footprint` a real `place --rot` would,
//! and measures with the same `place::footprint_bbox` / `pad_box` /
//! `footprint_courtyard_rect` that `place-check` and `locate` measure with — so
//! the numbers it prints are the numbers the placement checker will use, not a
//! second implementation that can disagree.
//!
//! Coordinates are relative to the footprint ORIGIN (which is where
//! `place --ref R --at X,Y` puts the part), so `x + at_x` is the board
//! coordinate of a pad once placed.
//!
//! ## Round 4 added two things [R4-03, R4-04]
//!
//! **`--at X,Y`** does that `x + at_x` addition. Four of six round-4 agents
//! asked for it independently, having done it by hand for dozens of pads
//! ("~20 min of hand arithmetic", "the largest single block of my time"). With
//! `--at` every coordinate is ABSOLUTE BOARD mm for the hypothetical placement,
//! produced by the same `translate_footprint` `place` uses — so it equals what
//! `locate --ref` reports once the part is really there, which
//! `tests/section_32_placement_queries.rs` asserts directly rather than
//! assuming.
//!
//! **The courtyard's real outline and per-layer graphics extents.** A bounding
//! box is not a shape: an ESP32 module's 48 x 41 mm `courtyard_mm` is a T, and
//! whether a decoupling cap may sit beside the antenna depends entirely on
//! which. And "which way does this USB-C opening face" is only answerable from
//! the F.Fab body drawing. Both are now reported.

use std::path::PathBuf;

use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::shape_arc::FlipDirection;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::lset::Lset;
use kicad_pcb::padstack::{PadShape, ALL_LAYERS};
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_footprint_bytes;
use serde_json::{json, Value};

use crate::geom::Rect;
use crate::load::{die, iu_mm};
use crate::place::{
    flip_blockers, flip_footprint, footprint_bbox, footprint_courtyard_rect, pad_box, parse_xy,
    rotate_footprint, translate_footprint,
};
use crate::route::mm_to_iu;

/// Where `init` looks for footprints when `--fp-dir` is not given.
const DEFAULT_FP_DIR: &str = "/usr/share/kicad/footprints";

/// Resolve a footprint id to its on-disk `.kicad_mod` path under `fp_dir`.
///
/// Same two-step resolution `init::fp_path` performs — `<LIB>.pretty/<NAME>`
/// first, then a sorted scan of every `*.pretty` for `<NAME>.kicad_mod` — so a
/// lib-id that `init` accepts is a lib-id this command accepts. Kept here rather
/// than reaching into `init` because the failure path differs: this command has
/// to SUGGEST names when the lookup misses (an agent typing a lib-id from memory
/// is the expected caller).
fn resolve(fp_dir: &str, lib_id: &str) -> Result<PathBuf, String> {
    let name = lib_id
        .rsplit(':')
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("malformed --lib-id '{lib_id}' (want LIB:NAME or NAME)"))?;

    if let Some((lib, n)) = lib_id.split_once(':') {
        if !lib.is_empty() && !n.is_empty() {
            let p = PathBuf::from(fp_dir)
                .join(format!("{lib}.pretty"))
                .join(format!("{n}.kicad_mod"));
            if p.exists() {
                return Ok(p);
            }
        }
    }

    let file = format!("{name}.kicad_mod");
    let mut libs: Vec<PathBuf> = std::fs::read_dir(fp_dir)
        .map_err(|e| format!("read --fp-dir {fp_dir}: {e}"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "pretty").unwrap_or(false))
        .collect();
    libs.sort();
    if let Some(hit) = libs.iter().map(|lib| lib.join(&file)).find(|c| c.exists()) {
        return Ok(hit);
    }

    // Miss: name the nearest candidates rather than just "not found". An agent
    // that mistypes a lib-id otherwise has to go and list the directory itself.
    let needle = name.to_lowercase();
    let mut near: Vec<String> = Vec::new();
    for lib in &libs {
        let nick = lib
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for e in std::fs::read_dir(lib).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().map(|x| x != "kicad_mod").unwrap_or(true) {
                continue;
            }
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let low = stem.to_lowercase();
            if low.contains(&needle) || needle.contains(&low) {
                near.push(format!("{nick}:{stem}"));
            }
        }
    }
    near.sort();
    near.truncate(10);
    Err(format!(
        "no footprint '{lib_id}' under {fp_dir} ({} librar(y/ies) scanned){}",
        libs.len(),
        if near.is_empty() {
            String::new()
        } else {
            format!("\n  did you mean: {}", near.join(", "))
        }
    ))
}

fn pad_shape_name(s: PadShape) -> &'static str {
    match s {
        PadShape::Circle => "circle",
        PadShape::Rectangle => "rect",
        PadShape::Oval => "oval",
        PadShape::Trapezoid => "trapezoid",
        PadShape::Roundrect => "roundrect",
        PadShape::ChamferedRect => "chamfered_rect",
        PadShape::Custom => "custom",
    }
}

fn pad_type_name(pad: &kicad_pcb::pad::Pad) -> &'static str {
    use kicad_pcb::padstack::PadAttrib;
    match pad.attribute {
        PadAttrib::Pth => "thru_hole",
        PadAttrib::Smd => "smd",
        PadAttrib::Conn => "connect",
        PadAttrib::Npth => "np_thru_hole",
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn rect4(r: &Rect) -> Value {
    json!([round3(r.x0), round3(r.y0), round3(r.x1), round3(r.y1)])
}

/// The minimum centre-to-centre distance between any two pads (mm) — the number
/// an agent reaches for next after the pad size ("can a 0.2 mm track fit between
/// these?"). `None` for a one-pad footprint.
fn min_pad_pitch(fp: &Footprint) -> Option<f64> {
    let mut best: Option<f64> = None;
    for i in 0..fp.pads.len() {
        for j in (i + 1)..fp.pads.len() {
            let (a, b) = (&fp.pads[i], &fp.pads[j]);
            let d = (((a.pos.x - b.pos.x) as f64).powi(2) + ((a.pos.y - b.pos.y) as f64).powi(2))
                .sqrt();
            let d = iu_mm(d.round() as i32);
            if d > 0.0 && best.map(|m| d < m).unwrap_or(true) {
                best = Some(d);
            }
        }
    }
    best
}

/// A pad's layer list, collapsed: a through-hole pad's layer set is every copper
/// layer in the stack (32 of them), which printed in full buries the line an
/// agent is reading. `*.Cu` stands for "the whole copper stack".
fn pad_layer_names(pad: &kicad_pcb::pad::Pad) -> Vec<String> {
    let ls = pad.padstack.layer_set;
    let cu = ls.cu_stack();
    let all_cu = cu.len() > 2 && cu.iter().all(|&l| ls.test(l));
    let mut out: Vec<String> = Vec::new();
    if all_cu {
        out.push("*.Cu".to_string());
    }
    for l in ls.iter() {
        let name = Lset::name(l);
        if all_cu && name.ends_with(".Cu") {
            continue;
        }
        out.push(name);
    }
    out
}

/// Does this pad carry copper at all? (An NPTH mounting hole and a paste-only
/// thermal do not, so they are not part of the "what can a track fit through"
/// arithmetic.)
fn pad_has_copper(pad: &kicad_pcb::pad::Pad) -> bool {
    // NOTE(kicad parity): a KiCad NPTH pad still declares the whole copper stack
    // in its layer set (the library files do), so the attribute — not the layer
    // set — is what says "this is a bare milled hole".
    if matches!(pad.attribute, kicad_pcb::padstack::PadAttrib::Npth) {
        return false;
    }
    let ls = pad.padstack.layer_set;
    ls.cu_stack().iter().any(|&l| ls.test(l))
}

/// The smallest EDGE-to-edge gap between two pads' (rotated) copper boxes, mm —
/// the clearance an escape track has to fit through. Negative would mean the
/// boxes overlap, which real libraries do not do.
fn min_pad_gap(boxes: &[Rect]) -> Option<f64> {
    let mut best: Option<f64> = None;
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            let (a, b) = (&boxes[i], &boxes[j]);
            // Pads that OVERLAP are stacked/shared copper (a USB-C receptacle
            // puts A1 and B12 at the same place), not a corridor a track could
            // run down — they would otherwise report a 0.000 mm gap on a
            // perfectly routable connector.
            if a.overlap_area(b) > 0.0 {
                continue;
            }
            let dx = (a.x0 - b.x1).max(b.x0 - a.x1).max(0.0);
            let dy = (a.y0 - b.y1).max(b.y0 - a.y1).max(0.0);
            // Axis gap, not diagonal distance: a track runs along an axis.
            let d = dx.max(dy);
            if best.map(|m| d < m).unwrap_or(true) {
                best = Some(d);
            }
        }
    }
    best
}

// ---------------------------------------------------------------------------
// [R4-04] Real outlines — a bounding box is not a shape.
//
// `courtyard_mm` was the courtyard's BOUNDING BOX and nothing else. For an
// ESP32-WROOM module that box is 48 x 41 mm; the courtyard itself is a T (the
// antenna end is the full width, the body end is 19.5 mm wide), so 40 % of that
// box is free space a decoupling cap may legally sit in. Nothing in the CLI
// said which it was, so the only way to find out was to `place` a probe part in
// the notch and see whether `place-check` complained — three throwaway writes.
//
// Two numbers answer it outright (`courtyard_is_bbox`, `courtyard_fill_pct`)
// and the polygon itself answers everything else. The polygon comes from the
// SAME builder `place-check`'s overlap test and `drc`'s courtyard_clearance
// provider use (`kicad_drc::board_adapter::footprint_courtyard`, the port of
// FOOTPRINT::BuildCourtyardCaches' outline chaining), so the shape printed here
// is the shape those two will test — not a second reading of the same lines.
// ---------------------------------------------------------------------------

/// A vertex budget for the printed courtyard. Real courtyards are 4–12
/// vertices; a circular one polygonises to ~32, and `ARC_LOW_DEF` chaining can
/// push an arc-cornered outline higher. 256 keeps a pathological part from
/// burying the rest of the report while never truncating a real one.
const MAX_CRTYD_POINTS: usize = 256;

/// A footprint's courtyard as the POLYGON it really is. Prefers the front
/// courtyard; falls back to the back one (a bottom-side-only library part).
/// `None` when the footprint draws no courtyard at all — the same condition
/// `footprint_courtyard_rect` reports as `null` and `drc` as
/// `missing_courtyard`.
fn courtyard_poly(fp: &Footprint) -> Option<(&'static str, ShapePolySet)> {
    for (side, front) in [("front", true), ("back", false)] {
        let poly = kicad_drc::board_adapter::footprint_courtyard(fp, front);
        if poly.outline_count() > 0 {
            return Some((side, poly));
        }
    }
    None
}

/// One outline's vertices as `[[x,y], …]` mm, offset by `(-ox,-oy)`, capped at
/// `MAX_CRTYD_POINTS`. Returns `(points, truncated)`.
fn outline_points(poly: &ShapePolySet, index: i32, ox: f64, oy: f64) -> (Vec<Value>, bool) {
    let chain = poly.outline(index);
    let n = chain.point_count().max(0) as usize;
    let take = n.min(MAX_CRTYD_POINTS);
    let pts = (0..take)
        .map(|i| {
            let p = chain.cpoint(i as i32);
            json!([round3(iu_mm(p.x) - ox), round3(iu_mm(p.y) - oy)])
        })
        .collect();
    (pts, n > take)
}

/// The per-layer graphics summary. [R4-04, pdtrigger]
///
/// "Which way does this USB-C connector's opening face?" is only answerable
/// from the F.Fab BODY drawing, and `footprint` reported one bbox over every
/// layer at once — so the agent read the `.kicad_mod` directly, which the
/// command's own help tells it not to do. When a tool's help forbids the only
/// route to an answer, that is the tool's problem.
///
/// One row per layer the footprint actually draws on (≈3–6 for a real part), so
/// the output stays bounded whatever the part: a module with 200 silk segments
/// still costs one row. The individual segments are available on demand through
/// `--graphics LAYER`, which is where an unbounded dump belongs.
fn graphics_by_layer(fp: &Footprint, rel: impl Fn(&Rect) -> Rect) -> Value {
    let mut rows: Vec<(String, usize, Rect)> = Vec::new();
    for g in &fp.drawings {
        let FootprintGraphicItem::Shape(s) = g else { continue };
        let name = Lset::name(s.item.layer);
        let slot = match rows.iter().position(|(n, _, _)| n == &name) {
            Some(i) => i,
            None => {
                rows.push((name, 0, Rect::empty()));
                rows.len() - 1
            }
        };
        rows[slot].1 += 1;
        rows[slot].2.add_shape(&s.shape);
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = serde_json::Map::new();
    for (name, count, bb) in rows {
        if !bb.valid() {
            continue;
        }
        let r = rel(&bb);
        out.insert(
            name,
            json!({
                "shapes": count,
                "bbox_mm": rect4(&r),
                "size_mm": [round3(r.width()), round3(r.height())],
            }),
        );
    }
    Value::Object(out)
}

/// `--graphics F.Fab` (or `all`): the individual shapes on the named layers —
/// the opt-in, unbounded view. Off by default precisely because a large module
/// has hundreds of segments and an agent's context is finite.
fn graphics_detail(fp: &Footprint, want: &str, rel: impl Fn(&Rect) -> Rect) -> Value {
    use kicad_eda::eda_shape::ShapeT;
    /// Enough to draw any real footprint body; a truncation is announced.
    const MAX_ROWS: usize = 400;

    let all = want.eq_ignore_ascii_case("all");
    let wanted: Vec<&str> = want.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let mut rows: Vec<Value> = Vec::new();
    let mut truncated = 0usize;
    for g in &fp.drawings {
        let FootprintGraphicItem::Shape(s) = g else { continue };
        let name = Lset::name(s.item.layer);
        if !all && !wanted.iter().any(|w| w.eq_ignore_ascii_case(&name)) {
            continue;
        }
        if rows.len() >= MAX_ROWS {
            truncated += 1;
            continue;
        }
        let mut bb = Rect::empty();
        bb.add_shape(&s.shape);
        let bb = rel(&bb);
        let kind = match s.shape.shape {
            ShapeT::Segment => "segment",
            ShapeT::Rectangle => "rect",
            ShapeT::Arc => "arc",
            ShapeT::Circle => "circle",
            ShapeT::Poly => "poly",
            ShapeT::Bezier => "bezier",
            _ => "shape",
        };
        // A bare point, carried through the same `rel` offset as every rect.
        let at = |x: i32, y: i32| {
            let r = rel(&Rect::new(iu_mm(x), iu_mm(y), iu_mm(x), iu_mm(y)));
            json!([round3(r.x0), round3(r.y0)])
        };
        let mut row = json!({
            "layer": name,
            "kind": kind,
            "bbox_mm": rect4(&bb),
            "width_mm": round3(iu_mm(s.shape.stroke.width)),
        });
        match s.shape.shape {
            ShapeT::Poly => {
                let mut pts: Vec<Value> = Vec::new();
                for p in s.shape.poly.iterate_with_holes() {
                    if pts.len() >= MAX_CRTYD_POINTS {
                        break;
                    }
                    pts.push(at(p.x, p.y));
                }
                row["points_mm"] = Value::Array(pts);
            }
            _ => {
                row["start_mm"] = at(s.shape.start.x, s.shape.start.y);
                row["end_mm"] = at(s.shape.end.x, s.shape.end.y);
            }
        }
        rows.push(row);
    }
    json!({ "shapes": rows, "omitted": truncated })
}

/// Everything `footprint` was asked for in one place, so the call site does not
/// grow a seventh positional argument every round.
pub struct FootprintQuery<'a> {
    pub lib_id: &'a str,
    pub fp_dir: Option<&'a str>,
    /// `--rot DEG`, ABSOLUTE, exactly as `place --rot` means it.
    pub rot: Option<f64>,
    /// [R4-03] `--at X,Y`: report BOARD coordinates for a hypothetical
    /// placement instead of footprint-relative ones.
    pub at: Option<&'a str>,
    /// `--side top|bottom`, as `place --side` means it.
    pub side: Option<&'a str>,
    /// `--graphics F.Fab[,F.SilkS]` or `all`: list the individual graphics.
    pub graphics: Option<&'a str>,
    pub as_json: bool,
}

/// `pcbr footprint --lib-id LIB:NAME [--rot DEG] [--at X,Y] [--fp-dir DIR] [--json]`.
pub fn footprint_info(q: &FootprintQuery) {
    let (lib_id, fp_dir, rot, as_json) = (q.lib_id, q.fp_dir, q.rot, q.as_json);
    let dir = fp_dir.unwrap_or(DEFAULT_FP_DIR);
    let path = resolve(dir, lib_id).unwrap_or_else(|e| die(&e));
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|e| die(&format!("read {}: {e}", path.display())));
    let mut fp = parse_footprint_bytes(&bytes, &path.to_string_lossy())
        .unwrap_or_else(|e| die(&format!("parse {}: {e:?}", path.display())));

    // A freshly parsed library footprint sits at its own origin with whatever
    // orientation the file declares (0 for every stock library part). `--rot` is
    // ABSOLUTE, exactly like `place --rot`, and is applied with the very same
    // `rotate_footprint` — so what this prints is what `place --ref R --at X,Y
    // --rot DEG` will produce, not an independent model of rotation.
    let origin = fp.pos;

    // --- [R4-03] `--at X,Y`: answer in BOARD coordinates ---
    //
    // Four of six round-4 agents asked for exactly this. `--rot` gave
    // footprint-relative pad coordinates and `place --help` gave the rotation
    // formula, so every one of them added the origin to every pad BY HAND —
    // "~20 min of hand arithmetic" for 40 pads, "the largest single block of my
    // time" for 30 parts. The tool already knew the answer.
    //
    // The transform is not a second model of placement: this replays `place`'s
    // own pipeline, in `place`'s own ORDER, with `place`'s own functions —
    // translate to the target origin, then (for `--side bottom`) flip about it,
    // then rotate to the absolute `--rot`. Anything else and the prediction
    // would drift from the mover, which is the one thing this command must
    // never do.
    let at_mm: Option<(f64, f64)> = q.at.map(parse_xy);
    if let Some((ax, ay)) = at_mm {
        let delta = Vector2I::new(mm_to_iu(ax), mm_to_iu(ay)) - fp.pos;
        translate_footprint(&mut fp, delta);
    }

    // `--side top|bottom`, accepted and validated exactly as `place --side` is.
    //
    // [round 6] This used to be a no-op with a `side_note` explaining that
    // `place --side bottom` set the LAYER FLAG only and mirrored nothing.
    // `place` now performs a real `FOOTPRINT::Flip`, so the prediction performs
    // the same one — through the very same `flip_footprint` — and the mirrored
    // coordinates, pad LAYER SETS and courtyard side below are what `place`
    // will actually produce. A part `place` would refuse to flip
    // (`flip_blockers`) is refused here too, with the same reasons, so the
    // prediction never promises a placement the mover will reject.
    let side = match q.side {
        Some("bottom") => "bottom",
        Some("top") | None => "top",
        Some(other) => die(&format!("--side must be top|bottom (got {other})")),
    };
    if side == "bottom" && !fp.is_flipped() {
        let blockers = flip_blockers(&fp);
        if !blockers.is_empty() {
            die(&format!(
                "footprint --side bottom: {lib_id} cannot be mirrored faithfully ({}). \
                 `place --side bottom` refuses it for the same reason, so there is no \
                 placement to predict.",
                blockers.join("; ")
            ));
        }
        // The board this part would land on is unknown here, so the copper
        // count is the 2 of a plain two-layer board: the front/back tech and
        // copper mapping `flipped()` applies is identical for any stackup, and
        // only INNER-layer pads (which a library footprint essentially never
        // has) would re-key differently on a 4+-layer board.
        let pivot = fp.pos;
        flip_footprint(&mut fp, pivot, FlipDirection::LeftRight, 2);
    }

    // `--rot` is ABSOLUTE and applied LAST, exactly as `place` applies it
    // (after any flip), with the very same `rotate_footprint`.
    let rot_deg = rot.unwrap_or_else(|| fp.orientation.as_degrees());
    if let Some(r) = rot {
        let target = EdaAngle::new(r, EdaAngleUnit::Degrees);
        let delta = target - fp.orientation;
        let pivot = fp.pos;
        rotate_footprint(&mut fp, pivot, delta);
    }

    // `locate --ref` reads the board FILE, and the writer saves a footprint's
    // pads in `FOOTPRINT::cmp_pads` order (`pcbnew/footprint.cpp:4534`): pad
    // NUMBER first, then the pad's FOOTPRINT-RELATIVE position. A rotation
    // leaves those relative positions alone, so until round 6 the library's own
    // order and the saved order always coincided and this array could be
    // compared to `locate`'s index for index. A FLIP mirrors them, which
    // genuinely reorders same-numbered pads (the 30 unnumbered paste pads of an
    // ESP32 module, say). Sorting here keeps the promise the command is built
    // on — `pads[i]` is the pad `locate --ref` will report as `pads[i]`.
    fp.pads = kicad_pcb::pcb_io_kicad_sexpr::cmp::sorted_pads(&fp)
        .into_iter()
        .cloned()
        .collect();

    // Frame: relative to the footprint origin by default (`x + at_x` is the
    // board coordinate), ABSOLUTE board mm once `--at` names the placement.
    let (ox, oy) = match at_mm {
        Some(_) => (0.0, 0.0),
        None => (iu_mm(origin.x), iu_mm(origin.y)),
    };
    let rel = |r: &Rect| Rect::new(r.x0 - ox, r.y0 - oy, r.x1 - ox, r.y1 - oy);

    let boxes: Vec<Rect> = fp.pads.iter().map(pad_box).collect();
    // The escape-gap arithmetic is about COPPER; NPTH holes and paste-only pads
    // are not in it.
    let cu_boxes: Vec<Rect> = fp
        .pads
        .iter()
        .zip(&boxes)
        .filter(|(p, _)| pad_has_copper(p))
        .map(|(_, b)| *b)
        .collect();
    let mut pads: Vec<Value> = Vec::with_capacity(fp.pads.len());
    let mut pads_bbox = Rect::empty();
    for (i, pad) in fp.pads.iter().enumerate() {
        let props = pad.padstack.copper_layer(ALL_LAYERS);
        let b = rel(&boxes[i]);
        pads_bbox.union_point(b.x0, b.y0);
        pads_bbox.union_point(b.x1, b.y1);
        let layers = pad_layer_names(pad);
        let drill = pad.padstack.drill.size;
        pads.push(json!({
            "pin": if pad.number.is_empty() { "(unnumbered)" } else { pad.number.as_str() },
            "at": [round3(iu_mm(pad.pos.x) - ox), round3(iu_mm(pad.pos.y) - oy)],
            // The PADSTACK size (unrotated, as the .kicad_mod spells it) …
            "size_mm": [round3(iu_mm(props.shape.size.x)), round3(iu_mm(props.shape.size.y))],
            // … and the axis-aligned copper EXTENT once the rotation is applied,
            // which is what actually has to fit. They differ at 90°/270°.
            "bbox_mm": rect4(&b),
            "shape": pad_shape_name(props.shape.shape),
            "rotation": round3(pad.padstack.orientation.as_degrees()),
            "type": pad_type_name(pad),
            "layers": layers,
            "drill_mm": (drill.x > 0).then(|| {
                if drill.y > 0 && drill.y != drill.x {
                    json!([round3(iu_mm(drill.x)), round3(iu_mm(drill.y))])
                } else {
                    json!(round3(iu_mm(drill.x)))
                }
            }),
        }));
    }

    let bbox = rel(&footprint_bbox(&fp));
    let crtyd = footprint_courtyard_rect(&fp).map(|c| rel(&c));
    let pitch = min_pad_pitch(&fp);
    let gap = min_pad_gap(&cu_boxes);

    // --- [R4-04] the courtyard's real SHAPE, not just its box ---
    let cpoly = courtyard_poly(&fp);
    let mut crtyd_side: Option<&'static str> = None;
    let mut crtyd_points: Option<Value> = None;
    let mut crtyd_outlines: Option<Value> = None;
    let mut crtyd_outline_count = 0i32;
    let mut crtyd_holes = 0i32;
    let mut crtyd_area: Option<f64> = None;
    let mut crtyd_fill_pct: Option<f64> = None;
    let mut crtyd_is_bbox: Option<bool> = None;
    let mut crtyd_truncated = false;
    if let Some((cside, poly)) = &cpoly {
        crtyd_side = Some(cside);
        crtyd_outline_count = poly.outline_count();
        crtyd_holes = (0..crtyd_outline_count).map(|i| poly.hole_count(i)).sum();
        let (p0, trunc) = outline_points(poly, 0, ox, oy);
        crtyd_truncated = trunc;
        crtyd_points = Some(Value::Array(p0));
        if crtyd_outline_count > 1 {
            let mut all: Vec<Value> = Vec::new();
            for i in 0..crtyd_outline_count {
                let (p, t) = outline_points(poly, i, ox, oy);
                crtyd_truncated |= t;
                all.push(Value::Array(p));
            }
            crtyd_outlines = Some(Value::Array(all));
        }
        // `area()` is IU² (nm²); 1 mm² = 1e12 nm².
        let a = poly.area() / 1.0e12;
        crtyd_area = Some(round3(a));
        // Measure the fill against the POLYGON's own bounding box, not against
        // `courtyard_mm`.
        //
        // NOTE(kicad parity): `chain_courtyard_shapes` ends with
        // `Inflate(-maxError, …)`, the verbatim port of
        // `FOOTPRINT::BuildCourtyardCaches` (`pcbnew/footprint.cpp:3765`) —
        // KiCad shrinks the cached courtyard by 5 µm so that *touching*
        // courtyards stay legal despite arc polygonisation deviating outwards.
        // So the polygon sits 5 µm inside the drawn centreline that
        // `courtyard_mm` bounds. Dividing by `courtyard_mm`'s area would charge
        // that 5 µm to the shape and report a plain 1.5 x 0.9 mm 0603 courtyard
        // as 98 % filled — i.e. "not a rectangle", which is exactly the wrong
        // answer. Against its own box a rectangle is 100.000 %.
        let bb = poly.bbox(0);
        let box_area = iu_mm(bb.get_width() as i32) * iu_mm(bb.get_height() as i32);
        if box_area > 0.0 {
            let frac = a / box_area;
            crtyd_fill_pct = Some(round3(frac * 100.0));
            // A rectangular courtyard chains to a polygon with EXACTLY its box
            // area, so this is a tight test; the 0.1 % slack only absorbs the
            // chamfer the shrink leaves at an arc-polygonised corner.
            crtyd_is_bbox = Some(frac >= 0.999);
        }
    }
    let gfx_layers = graphics_by_layer(&fp, rel);
    let gfx_detail = q.graphics.map(|w| graphics_detail(&fp, w, rel));
    let frame = if at_mm.is_some() { "board" } else { "footprint" };

    if as_json {
        let doc = json!({
            "lib_id": lib_id,
            "path": path.to_string_lossy(),
            "fp_dir": dir,
            "rot": round3(rot_deg),
            "pad_count": fp.pads.len(),
            "pads": pads,
            // Pads only — the copper extent.
            "pads_bbox_mm": pads_bbox.valid().then(|| rect4(&pads_bbox)),
            // Pads + every graphic (silk, fab, courtyard): the same measure
            // `locate --ref` calls `bbox_mm` and `place-check` calls the
            // pad+graphics extent.
            "bbox_mm": rect4(&bbox),
            "size_mm": [round3(bbox.width()), round3(bbox.height())],
            // The polygon `drc`'s courtyard_clearance and `place-check`'s
            // courtyard overlaps test, as a rectangle. null = none drawn
            // (`drc` reports missing_courtyard for such a part).
            "courtyard_mm": crtyd.as_ref().map(rect4),
            "courtyard_size_mm": crtyd
                .as_ref()
                .map(|c| json!([round3(c.width()), round3(c.height())])),
            // [R4-04] …and the courtyard's ACTUAL OUTLINE, because a module's
            // is routinely a T or an L and the box says nothing about the
            // 40 % of it that is free space. Built by the same
            // `footprint_courtyard` chaining `place-check` and `drc` test.
            "courtyard_side": crtyd_side,
            "courtyard_is_bbox": crtyd_is_bbox,
            "courtyard_points_mm": crtyd_points,
            "courtyard_outlines": (crtyd_outline_count > 0).then_some(crtyd_outline_count),
            "courtyard_outlines_mm": crtyd_outlines,
            "courtyard_holes": (crtyd_holes > 0).then_some(crtyd_holes),
            "courtyard_area_mm2": crtyd_area,
            "courtyard_fill_pct": crtyd_fill_pct,
            "courtyard_points_truncated": crtyd_truncated.then_some(true),
            "courtyard_points_note": crtyd_points.is_some().then_some(
                "the polygon sits 5 µm (COURTYARD_MAX_ERROR) inside the drawn courtyard \
                 centreline that courtyard_mm bounds — KiCad's own \
                 FOOTPRINT::BuildCourtyardCaches Inflate(-maxError), which is what keeps \
                 TOUCHING courtyards legal. It is the polygon place-check and drc test, so \
                 use it, not courtyard_mm, to decide whether a part fits in a notch.",
            ),
            // [R4-04] Per-LAYER graphics extents. The F.Fab body drawing is
            // what says which way a connector's opening faces; one bbox over
            // every layer at once cannot. One row per layer keeps it bounded —
            // `--graphics F.Fab` lists the individual segments.
            "graphics_by_layer": gfx_layers,
            "graphics": gfx_detail,
            "min_pad_pitch_mm": pitch.map(round3),
            "min_pad_gap_mm": gap.map(round3),
            // [R4-03] Which frame the numbers above are in, and where the part
            // was assumed to be.
            "frame": frame,
            "at_mm": at_mm.map(|(x, y)| json!([round3(x), round3(y)])),
            "side": side,
            "side_note": (side == "bottom").then_some(
                "MIRRORED: `place --side bottom` performs a real flip (KiCad's \
                 FOOTPRINT::Flip about the part origin), so these coordinates are the \
                 LEFT-RIGHT MIRROR of the --side top ones about x = at_mm[0], the pad \
                 `layers` read B.Cu/B.Paste/B.Mask, and `rot` is the post-flip orientation \
                 (180 - the top-side one) unless --rot named one. That is what `place` \
                 will produce.",
            ),
            "note": match frame {
                "board" => "coordinates are ABSOLUTE BOARD mm for a part placed at `at_mm` \
                     with `rot` — the numbers `locate --ref` will report once you run the \
                     `place` command below. Nothing has been written.",
                _ => "coordinates are RELATIVE to the footprint origin — the point \
                     `place --ref R --at X,Y` positions. Add (X,Y) for board coordinates, \
                     or pass --at X,Y to have that done here.",
            },
            "place_command": at_mm.map(|(x, y)| format!(
                "pcbr place --board <B> --ref <R> --at {x:.3},{y:.3} --rot {rot_deg:.1}{}",
                if side == "bottom" { " --side bottom" } else { "" }
            )),
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "{lib_id}  rot {rot_deg:.1}°{}  {} pad(s)   [{}]",
            match at_mm {
                Some((x, y)) => format!("  at ({x:.3}, {y:.3}) BOARD mm"),
                None => String::new(),
            },
            fp.pads.len(),
            path.display()
        );
        println!(
            "  extent    ({:.3}, {:.3})-({:.3}, {:.3}) mm  {:.3} x {:.3} mm  (pads + graphics)",
            bbox.x0, bbox.y0, bbox.x1, bbox.y1, bbox.width(), bbox.height()
        );
        match &crtyd {
            Some(c) => {
                println!(
                    "  courtyard ({:.3}, {:.3})-({:.3}, {:.3}) mm  {:.3} x {:.3} mm",
                    c.x0, c.y0, c.x1, c.y1, c.width(), c.height()
                );
                // [R4-04] Is that box the SHAPE, or only its bound?
                match (crtyd_is_bbox, crtyd_fill_pct) {
                    (Some(true), _) => println!(
                        "            outline: a plain RECTANGLE ({} vertices on {} side)",
                        crtyd_points.as_ref().and_then(|p| p.as_array()).map_or(0, |a| a.len()),
                        crtyd_side.unwrap_or("front"),
                    ),
                    (Some(false), Some(pct)) => println!(
                        "            outline: NOT a rectangle — {} vertices filling {:.1}% of \
                         that box ({} side). Points: {}",
                        crtyd_points.as_ref().and_then(|p| p.as_array()).map_or(0, |a| a.len()),
                        pct,
                        crtyd_side.unwrap_or("front"),
                        crtyd_points.as_ref().map(|p| p.to_string()).unwrap_or_default(),
                    ),
                    _ => {}
                }
            }
            None => println!("  courtyard: none drawn (drc reports missing_courtyard)"),
        }
        // [R4-04] Per-layer graphics extents — the F.Fab body drawing is what
        // says which way a connector faces.
        if let Some(obj) = gfx_layers.as_object() {
            for (layer, row) in obj {
                let b = &row["bbox_mm"];
                println!(
                    "  graphics  {:<9} {:>2} shape(s)  ({:.3}, {:.3})-({:.3}, {:.3}) mm  \
                     {:.3} x {:.3} mm",
                    layer,
                    row["shapes"].as_u64().unwrap_or(0),
                    b[0].as_f64().unwrap_or(0.0),
                    b[1].as_f64().unwrap_or(0.0),
                    b[2].as_f64().unwrap_or(0.0),
                    b[3].as_f64().unwrap_or(0.0),
                    row["size_mm"][0].as_f64().unwrap_or(0.0),
                    row["size_mm"][1].as_f64().unwrap_or(0.0),
                );
            }
        }
        if let Some(d) = &gfx_detail {
            for s in d["shapes"].as_array().into_iter().flatten() {
                println!(
                    "    {} {} {} {}",
                    s["layer"].as_str().unwrap_or("?"),
                    s["kind"].as_str().unwrap_or("?"),
                    s.get("start_mm").map(|v| v.to_string()).unwrap_or_default(),
                    s.get("end_mm")
                        .or_else(|| s.get("points_mm"))
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                );
            }
            if d["omitted"].as_u64().unwrap_or(0) > 0 {
                println!("    ({} more shape(s) omitted)", d["omitted"]);
            }
        }
        if let (Some(p), Some(g)) = (pitch, gap) {
            println!("  closest pads: pitch {p:.3} mm, copper gap {g:.3} mm");
        }
        for p in &pads {
            let bb = &p["bbox_mm"];
            println!(
                "  pad {:<6} at ({:>8.3}, {:>8.3})  size {:.3} x {:.3} {}  rot {:.1}°  \
                 extent ({:.3}, {:.3})-({:.3}, {:.3})  {}  {}",
                p["pin"].as_str().unwrap_or("(unnumbered)"),
                p["at"][0].as_f64().unwrap_or(0.0),
                p["at"][1].as_f64().unwrap_or(0.0),
                p["size_mm"][0].as_f64().unwrap_or(0.0),
                p["size_mm"][1].as_f64().unwrap_or(0.0),
                p["shape"].as_str().unwrap_or(""),
                p["rotation"].as_f64().unwrap_or(0.0),
                bb[0].as_f64().unwrap_or(0.0),
                bb[1].as_f64().unwrap_or(0.0),
                bb[2].as_f64().unwrap_or(0.0),
                bb[3].as_f64().unwrap_or(0.0),
                p["type"].as_str().unwrap_or(""),
                p["layers"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(","))
                    .unwrap_or_default(),
            );
        }
        match at_mm {
            Some((x, y)) => println!(
                "  (coordinates are ABSOLUTE BOARD mm for this hypothetical placement — what \
                 `locate --ref` will report after `pcbr place --board <B> --ref <R> \
                 --at {x:.3},{y:.3} --rot {rot_deg:.1}`. Nothing was written.)"
            ),
            None => println!(
                "  (coordinates are RELATIVE to the footprint origin — add the `place --at X,Y` \
                 you intend to use for board coordinates, or pass --at X,Y to have it done here.)"
            ),
        }
        if side == "bottom" {
            println!(
                "  NOTE: --side bottom MIRRORS the part (KiCad's FOOTPRINT::Flip about the \
                 origin): every x above is the left-right mirror of the top-side one, the pad \
                 layers are the B.* set, and rot is the post-flip orientation. \
                 `place --side bottom` does exactly this."
            );
        }
    }
}
