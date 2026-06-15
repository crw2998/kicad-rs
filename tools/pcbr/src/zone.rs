//! `zone` — add a rectangular copper pour to the board.
//!
//! Constructs a `kicad_pcb::zone::Zone` carrying the named net's code on the
//! requested copper layer, with a rectangular outline (the board's Edge.Cuts
//! bbox for `--full-board`, or the `--area x0,y0,x1,y1` rectangle), and pushes
//! it onto `board.zones`. The pour starts UNFILLED — `fill` (the zone-filler)
//! then pours copper into it. Clearance / min-width default to the board's
//! design settings (falling back to 0.2 mm / 0.25 mm, KiCad's zone defaults).
//!
//! Like the other mutating commands it snapshots before an in-place write and
//! honours `--out`.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem};
use kicad_pcb::lset::Lset;
use kicad_pcb::zone::Zone;
use kicad_pcb::PcbLayerId;
use kicad_eda::eda_shape::ShapeT;

use serde_json::json;

use crate::load::{die, iu_mm, load, pad_pos};
use crate::route::{snapshot, write_board};

/// Default zone clearance / min-width when the board carries none (KiCad's zone
/// defaults: 0.2 mm clearance, 0.25 mm min thickness — distinct from the
/// `Zone::default()` 0.5 mm/0.254 mm so the pour hugs neighbours sensibly).
fn mm_to_iu(mm: f64) -> i32 {
    PCB_IU_SCALE.mm_to_iu(mm)
}

/// F.Cu / B.Cu name → layer id (the only outer copper layers we pour on).
fn copper_layer(name: &str) -> PcbLayerId {
    match name {
        "F.Cu" => PcbLayerId::FCu,
        "B.Cu" => PcbLayerId::BCu,
        other => die(&format!("--layer {other} not supported (use F.Cu or B.Cu)")),
    }
}

/// Resolve `--net NAME|CODE` to a net code (numeric = code, else name lookup).
fn resolve_net(board: &Board, spec: &str) -> i32 {
    if let Ok(code) = spec.parse::<i32>() {
        return code;
    }
    board
        .net_info
        .iter()
        .find(|n| n.net_name == spec)
        .map(|n| n.net_code)
        .unwrap_or_else(|| die(&format!("no net named '{spec}'")))
}

/// A simple mm rectangle.
struct Rect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

/// The board's Edge.Cuts bounding box (mm), falling back to the pad extents
/// when the board has no outline drawings.
fn board_edge_bbox(board: &Board) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) =
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let add = |x: f64, y: f64, x0: &mut f64, y0: &mut f64, x1: &mut f64, y1: &mut f64| {
        *x0 = x0.min(x);
        *y0 = y0.min(y);
        *x1 = x1.max(x);
        *y1 = y1.max(y);
    };

    for d in &board.drawings {
        if let BoardDrawingItem::Shape(sh) = d {
            if sh.item.layer != PcbLayerId::EdgeCuts {
                continue;
            }
            let st = sh.shape.start;
            let en = sh.shape.end;
            match sh.shape.shape {
                ShapeT::Circle => {
                    let c = sh.shape.get_center();
                    let r = sh.shape.get_radius();
                    add(iu_mm(c.x - r), iu_mm(c.y - r), &mut x0, &mut y0, &mut x1, &mut y1);
                    add(iu_mm(c.x + r), iu_mm(c.y + r), &mut x0, &mut y0, &mut x1, &mut y1);
                }
                _ => {
                    // Segment / rect / arc / poly — the start+end endpoints
                    // bound the common cases (a closed Edge.Cuts loop visits
                    // every corner).
                    add(iu_mm(st.x), iu_mm(st.y), &mut x0, &mut y0, &mut x1, &mut y1);
                    add(iu_mm(en.x), iu_mm(en.y), &mut x0, &mut y0, &mut x1, &mut y1);
                }
            }
        }
    }

    if x1 < x0 {
        // No Edge.Cuts: bound the pads instead so `--full-board` still works.
        for (f, fp) in board.footprints.iter().enumerate() {
            for (p, _) in fp.pads.iter().enumerate() {
                let pos = pad_pos(board, f, p);
                add(iu_mm(pos.x), iu_mm(pos.y), &mut x0, &mut y0, &mut x1, &mut y1);
            }
        }
    }
    if x1 < x0 {
        die("board has no Edge.Cuts outline and no pads; cannot size a full-board zone");
    }
    Rect { x0, y0, x1, y1 }
}

/// Build a rectangular copper pour `Zone` on `layer` carrying `net_code`,
/// outline = the mm `rect`. Defaults clearance / min-thickness from the board
/// design settings (else KiCad's 0.2 / 0.25 mm).
fn build_zone(board: &Board, net_code: i32, layer: PcbLayerId, rect: &Rect) -> Zone {
    let mut z = Zone::default();
    z.connected.net_code = net_code;
    z.item.layer = layer;
    z.layer_set = Lset::from_layers(&[layer]);

    // Clearance / min-width: board design settings, with a sane non-zero floor.
    let ds = &board.design_settings;
    let clearance = if ds.min_clearance > 0 {
        ds.min_clearance
    } else {
        mm_to_iu(0.2)
    };
    let min_thickness = if ds.track_min_width > 0 {
        ds.track_min_width
    } else {
        mm_to_iu(0.25)
    };
    z.zone_clearance = clearance;
    z.zone_min_thickness = min_thickness;

    // Rectangular outline (clockwise). add_outline closes the chain.
    let mut chain = ShapeLineChain::new();
    let (x0, y0) = (mm_to_iu(rect.x0.min(rect.x1)), mm_to_iu(rect.y0.min(rect.y1)));
    let (x1, y1) = (mm_to_iu(rect.x0.max(rect.x1)), mm_to_iu(rect.y0.max(rect.y1)));
    chain.append(Vector2I::new(x0, y0));
    chain.append(Vector2I::new(x1, y0));
    chain.append(Vector2I::new(x1, y1));
    chain.append(Vector2I::new(x0, y1));
    chain.set_closed(true);
    z.poly.add_outline(&chain);

    z
}

/// `zone --board B --net NAME --layer F.Cu|B.Cu (--full-board | --area …)`.
#[allow(clippy::too_many_arguments)]
pub fn zone(
    board_path: &str,
    net_spec: &str,
    layer_name: &str,
    full_board: bool,
    area: Option<(f64, f64, f64, f64)>,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);
    let net_code = resolve_net(&board, net_spec);
    let layer = copper_layer(layer_name);

    let rect = match (full_board, area) {
        (true, _) => board_edge_bbox(&board),
        (false, Some((x0, y0, x1, y1))) => Rect { x0, y0, x1, y1 },
        (false, None) => die("zone needs --full-board or --area x0,y0,x1,y1"),
    };

    let net_name = board
        .net_info
        .iter()
        .find(|n| n.net_code == net_code)
        .map(|n| n.net_name.clone())
        .unwrap_or_default();

    let z = build_zone(&board, net_code, layer, &rect);
    board.zones.push(z);

    let dest = out.unwrap_or(board_path);
    if out.is_none() {
        snapshot(board_path, "zone");
    }
    write_board(&board, dest);

    if as_json {
        let doc = json!({
            "net": net_code,
            "net_name": net_name,
            "layer": layer_name,
            "area_mm": [rect.x0, rect.y0, rect.x1, rect.y1],
            "zones_total": board.zones.len(),
            "out": dest,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "zone: added {layer_name} pour on net {net_code} [{net_name}] \
             over ({:.2},{:.2})-({:.2},{:.2}) mm; run `pcbr fill` to pour copper. wrote {dest}",
            rect.x0, rect.y0, rect.x1, rect.y1
        );
    }
}
