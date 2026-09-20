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

use std::path::PathBuf;

use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_pcb::footprint::Footprint;
use kicad_pcb::lset::Lset;
use kicad_pcb::padstack::{PadShape, ALL_LAYERS};
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_footprint_bytes;
use serde_json::{json, Value};

use crate::geom::Rect;
use crate::load::{die, iu_mm};
use crate::place::{footprint_bbox, footprint_courtyard_rect, pad_box, rotate_footprint};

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

/// `pcbr footprint --lib-id LIB:NAME [--rot DEG] [--fp-dir DIR] [--json]`.
pub fn footprint_info(lib_id: &str, fp_dir: Option<&str>, rot: Option<f64>, as_json: bool) {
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
    let rot_deg = rot.unwrap_or_else(|| fp.orientation.as_degrees());
    if let Some(r) = rot {
        let target = EdaAngle::new(r, EdaAngleUnit::Degrees);
        let delta = target - fp.orientation;
        rotate_footprint(&mut fp, origin, delta);
    }

    let (ox, oy) = (iu_mm(origin.x), iu_mm(origin.y));
    // Report everything RELATIVE to the footprint origin: that is the point
    // `place --at` positions, so `pad.x + at_x` is the board coordinate.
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
            "min_pad_pitch_mm": pitch.map(round3),
            "min_pad_gap_mm": gap.map(round3),
            "note": "coordinates are RELATIVE to the footprint origin — the point \
                     `place --ref R --at X,Y` positions. Add (X,Y) for board coordinates.",
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "{lib_id}  rot {rot_deg:.1}°  {} pad(s)   [{}]",
            fp.pads.len(),
            path.display()
        );
        println!(
            "  extent    ({:.3}, {:.3})-({:.3}, {:.3}) mm  {:.3} x {:.3} mm  (pads + graphics)",
            bbox.x0, bbox.y0, bbox.x1, bbox.y1, bbox.width(), bbox.height()
        );
        match &crtyd {
            Some(c) => println!(
                "  courtyard ({:.3}, {:.3})-({:.3}, {:.3}) mm  {:.3} x {:.3} mm",
                c.x0, c.y0, c.x1, c.y1, c.width(), c.height()
            ),
            None => println!("  courtyard: none drawn (drc reports missing_courtyard)"),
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
        println!(
            "  (coordinates are RELATIVE to the footprint origin — add the `place --at X,Y` \
             you intend to use for board coordinates.)"
        );
    }
}
