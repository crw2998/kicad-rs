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

use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::lset::Lset;
use kicad_pcb::zone::Zone;
use kicad_pcb::PcbLayerId;

use serde_json::json;

use crate::geom::Rect;
use crate::load::{die, load};
use crate::route::{mm_to_iu, snapshot, write_board};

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

/// The board's Edge.Cuts bounding box (mm), falling back to the pad extents
/// when the board has no outline drawings. Uses the shared `Rect::from_edge_cuts`
/// (which handles every Edge.Cuts shape, including circles via their radius and
/// `Poly` vertices); only the `die`-on-empty fallback is `zone`-specific.
/// [review A1, A2]
fn board_edge_bbox(board: &Board) -> Rect {
    if let Some(b) = Rect::from_edge_cuts(board) {
        return b;
    }
    // No Edge.Cuts: bound the pad centers so `--full-board` still works.
    let mut b = Rect::empty();
    b.union_pad_centers(board);
    if !b.valid() {
        die("board has no Edge.Cuts outline and no pads; cannot size a full-board zone");
    }
    b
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
    area: Option<Rect>,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);
    let net_code = resolve_net(&board, net_spec);
    let layer = copper_layer(layer_name);

    let rect = match (full_board, area) {
        (true, _) => board_edge_bbox(&board),
        (false, Some(r)) => r,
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
