//! `render` — a board view tuned for routing *judgment* (not fabrication):
//! pads, tracks, vias, outline in per-layer colour, plus the overlays an agent
//! routes from — a labelled mm grid, the ratsnest, net/connection highlight,
//! and a crop window. Emitted as SVG (mm user-units, Y-down like the board) and
//! rasterised to PNG via `cairosvg` when the output ends in `.png`.

use std::fmt::Write as _;

use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::padstack::{PadShape, ALL_LAYERS};
use kicad_pcb::PcbLayerId;
use kicad_eda::eda_shape::ShapeT;

use crate::connect::ratsnest;
use crate::geom::Rect;
use crate::load::{iu_mm, pad_pos};

#[derive(Default)]
pub struct RenderOpts {
    /// Copper layers to draw (by name, e.g. "F.Cu"); empty = F.Cu + B.Cu.
    pub layers: Vec<String>,
    pub ratsnest: bool,
    pub grid: bool,
    pub refs: bool,
    pub net: Option<i32>,
    pub connection: Option<((usize, usize), (usize, usize))>,
    /// Crop window (x0,y0,x1,y1) in mm.
    pub area: Option<Rect>,
    /// Suggested routing waypoints (mm) to overlay as a dashed corridor with
    /// circle markers (empty = none). Drawn on top of copper so the proposed
    /// path is eyeballable. See `suggest`.
    pub waypoints: Vec<(f64, f64)>,
}

/// Distinct colours per inner copper layer, so overlaid inner layers are
/// visually distinguishable. `In{n}.Cu` ids are 4,6,8,… (`(id-4)/2` = the
/// 0-based inner index); we cycle a fixed palette of well-separated hues by
/// that index. F.Cu/B.Cu keep their historic red/blue (handled in
/// `layer_color`), so 2-layer renders are unchanged.
fn inner_layer_color(layer: PcbLayerId) -> &'static str {
    // Greens/purples/teals/oranges — each clearly distinct from the F.Cu red
    // and B.Cu blue, and from each other, for the common 4-6 inner layers.
    const PALETTE: &[&str] = &[
        "#27ae60", // In1.Cu — green
        "#8e44ad", // In2.Cu — purple
        "#16a085", // In3.Cu — teal
        "#d35400", // In4.Cu — orange
        "#2980b9", // In5.Cu — azure
        "#c0392b", // In6.Cu — (wraps; kept distinct from neighbours)
    ];
    let idx = (((layer as i32) - (PcbLayerId::In1Cu as i32)) / 2).max(0) as usize;
    PALETTE[idx % PALETTE.len()]
}

fn layer_color(layer: PcbLayerId) -> &'static str {
    match layer {
        PcbLayerId::FCu => "#c0392b",
        PcbLayerId::BCu => "#2c6fb3",
        // Every other copper layer is an inner layer — give it a distinct hue.
        _ => inner_layer_color(layer),
    }
}

/// Map a layer NAME to its `PcbLayerId`, restricted to COPPER layers (F.Cu,
/// B.Cu, In1.Cu, …). Uses the canonical `Lset::name_to_layer` so any enabled
/// copper layer name resolves — so `--layers In1.Cu,In2.Cu` draws inner-layer
/// tracks, not just via dots. A non-copper name (or unknown name) yields `None`,
/// keeping the layer filter copper-only.
fn layer_from_name(name: &str) -> Option<PcbLayerId> {
    kicad_pcb::lset::Lset::name_to_layer(name).filter(|l| l.is_copper())
}

/// A pad's absolute rotation in DEGREES (`PAD::GetOrientation()`): the value
/// the `.kicad_pcb` stores on the pad, which already includes the footprint's
/// orientation. [H2.2]
fn pad_rotation_deg(pad: &kicad_pcb::pad::Pad) -> f64 {
    pad.padstack.orientation.as_degrees()
}

/// An SVG `transform="rotate(...)"` attribute that reproduces KiCad's rotation
/// of `deg` about `(cx,cy)`, or `""` when the angle is (near) zero.
///
/// KiCad's `RotatePoint` maps `(x,y) → (y·sinθ + x·cosθ, y·cosθ − x·sinθ)`
/// (`trigo.rs:163`) — a rotation by **−θ** in the SVG/screen convention, both
/// working in the same Y-DOWN space. So the SVG angle is the negated KiCad
/// angle: at θ=90 KiCad gives `(x,y)→(y,−x)`, and `rotate(-90)` gives
/// `(x·0 − y·(−1), x·(−1) + y·0) = (y,−x)`. [H2.2]
fn svg_rotate(deg: f64, cx: f64, cy: f64) -> String {
    if deg.abs() < 1e-9 {
        return String::new();
    }
    format!(r##" transform="rotate({:.4} {cx:.3} {cy:.3})""##, -deg)
}

fn pad_size_mm(board: &Board, f: usize, p: usize) -> (PadShape, f64, f64) {
    let props = board.footprints[f].pads[p].padstack.copper_layer(ALL_LAYERS);
    (props.shape.shape, iu_mm(props.shape.size.x), iu_mm(props.shape.size.y))
}

/// The board's draw extent (mm): the BOARD OUTLINE (Edge.Cuts) unioned with
/// every pad's full-size box and every track segment, falling back to a 10 mm
/// unit box for an empty board. (Render bounds pads by their FULL size — not
/// half-extent — so a pad never clips the view.) [review A1]
///
/// [H2.3] The outline used to be left out, so the default view cropped to the
/// PARTS: on a 50×35 board whose parts span y 6.3…34.5 the viewBox started at
/// y = 4.3 and the whole top edge fell outside the picture. Agents reported
/// "the 40×30 outline never appears" and "the top 6.7 mm is missing, including
/// the antenna keepout area" — and the tool's own placement workflow tells them
/// to LOOK at this picture. Edge.Cuts is drawn either way; now it is also
/// BOUNDED. `--area` still crops deliberately (it bypasses this entirely).
fn board_bbox(board: &Board) -> Rect {
    let mut b = Rect::empty();
    if let Some(edge) = Rect::from_edge_cuts(board) {
        b.union_point(edge.x0, edge.y0);
        b.union_point(edge.x1, edge.y1);
    }
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, _) in fp.pads.iter().enumerate() {
            let pos = pad_pos(board, f, p);
            let (_, w, h) = pad_size_mm(board, f, p);
            let (x, y) = (iu_mm(pos.x), iu_mm(pos.y));
            b.union_point(x - w, y - h);
            b.union_point(x + w, y + h);
        }
    }
    b.union_track_segments(board);
    if !b.valid() {
        b.union_point(0.0, 0.0);
        b.union_point(10.0, 10.0);
    }
    b
}

pub fn render_svg(board: &Board, opts: &RenderOpts) -> String {
    let want_layer = |l: PcbLayerId| {
        if opts.layers.is_empty() {
            matches!(l, PcbLayerId::FCu | PcbLayerId::BCu)
        } else {
            opts.layers.iter().any(|n| layer_from_name(n) == Some(l))
        }
    };

    // viewBox: crop window, or the board bbox + a margin.
    let (vx, vy, vw, vh) = match opts.area {
        Some(Rect { x0, y0, x1, y1 }) => {
            (x0, y0, (x1 - x0).abs().max(1.0), (y1 - y0).abs().max(1.0))
        }
        None => {
            let b = board_bbox(board);
            let m = 2.0;
            (b.x0 - m, b.y0 - m, (b.x1 - b.x0) + 2.0 * m, (b.y1 - b.y0) + 2.0 * m)
        }
    };

    // Size in px so a rasteriser produces a legible image: ~targeted longest
    // side, clamped to a sane px/mm range.
    let pxmm = (2600.0 / vw.max(vh)).clamp(8.0, 60.0);
    let (pw, ph) = (vw * pxmm, vh * pxmm);

    let mut s = String::new();
    let _ = write!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{pw:.0}" height="{ph:.0}" viewBox="{vx:.3} {vy:.3} {vw:.3} {vh:.3}" font-family="monospace">"##
    );
    let _ = write!(
        s,
        r##"<rect x="{vx:.3}" y="{vy:.3}" width="{vw:.3}" height="{vh:.3}" fill="#fbfbf8"/>"##
    );

    if opts.grid {
        draw_grid(&mut s, vx, vy, vw, vh);
    }

    // --- board outline (Edge.Cuts) ---
    for d in &board.drawings {
        if let BoardDrawingItem::Shape(sh) = d {
            if sh.item.layer == PcbLayerId::EdgeCuts {
                draw_outline(&mut s, sh);
            }
        }
    }

    let hl_net = opts.net;
    let hl_conn = opts.connection;

    // §10.1 — draw the filled zone copper (the pour) UNDER the tracks/pads, so a
    // GND pour is visible (render used to draw only traces+pads, making the pour
    // — and any GND island — invisible; agents fell back to raw filled_polygon
    // point-in-polygon tests). Drawn first = lowest layer, faint so copper reads.
    draw_zones(&mut s, board, &want_layer, hl_net);

    draw_tracks(&mut s, board, &want_layer, hl_net);
    draw_pads(&mut s, board, opts, &want_layer, hl_net, hl_conn);

    // --- ratsnest overlay ---
    if opts.ratsnest {
        for e in ratsnest(board) {
            let hot = hl_net == Some(e.net);
            let col = if hot { "#d35400" } else { "#9aa0a6" };
            let w = if hot { 0.12 } else { 0.07 };
            let _ = write!(
                s,
                r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke="{col}" stroke-width="{w}" stroke-dasharray="0.5,0.4"/>"##,
                e.a.x_mm, e.a.y_mm, e.b.x_mm, e.b.y_mm
            );
        }
    }

    // --- suggested-waypoint overlay (the `--suggest` corridor) ---
    if !opts.waypoints.is_empty() {
        draw_waypoints(&mut s, &opts.waypoints);
    }

    s.push_str("</svg>");
    s
}

/// Draw each copper zone's FILLED pour as one SVG `<polygon>` per filled island
/// (the post-fill `filled_polys_list`), per drawn copper layer. Filled faintly in
/// the layer colour so the pour is visible (§10.1) without hiding the
/// tracks/pads drawn on top. A pour on the focused net is tinted hotter so a
/// `--net GND` render highlights the GND pour.
///
/// Holes: a filled polygon is stored FRACTURED — KiCad's `filled_polygon` has no
/// separate hole list (the parser builds outline-only polygons and the filler
/// calls `fracture`), so every antipad/cutout is joined to the outer boundary by
/// a zero-width KEYHOLE slit traversed out and back along the same coordinates.
/// Filling that single outline (`polygon[0]`) already renders the holes as holes
/// (the slit encloses zero area). It must NOT be stroked: a stroke draws every
/// slit as a visible line — phantom full-board "traces" at the pad pitch
/// (notes.md F7). So the pour is fill-only; its edge reads from the fill contrast.
fn draw_zones(s: &mut String, board: &Board, want_layer: &impl Fn(PcbLayerId) -> bool, hl_net: Option<i32>) {
    for zone in &board.zones {
        let hot = hl_net == Some(zone.connected.net_code);
        for (&layer, filled) in &zone.filled_polys_list {
            if !want_layer(layer) {
                continue;
            }
            let col = if hot { "#e67e22" } else { layer_color(layer) };
            let opacity = if hot { 0.45 } else { 0.28 };
            for i in 0..filled.outline_count() {
                let poly = filled.polygon(i);
                if poly.is_empty() {
                    continue;
                }
                let pts: String = poly[0]
                    .cpoints()
                    .iter()
                    .map(|p| format!("{:.3},{:.3}", iu_mm(p.x), iu_mm(p.y)))
                    .collect::<Vec<_>>()
                    .join(" ");
                if pts.is_empty() {
                    continue;
                }
                let _ = write!(
                    s,
                    r##"<polygon points="{pts}" fill="{col}" fill-opacity="{opacity}"/>"##
                );
            }
        }
    }
}

/// Draw the copper tracks + vias: each drawn-layer track segment as a coloured
/// line (highlit if on the focused net), each via as a grey dot. Pulled out of
/// `render_svg` for symmetry with `draw_grid`/`draw_outline`/`draw_waypoints`.
/// [review render split]
fn draw_tracks(s: &mut String, board: &Board, want_layer: &impl Fn(PcbLayerId) -> bool, hl_net: Option<i32>) {
    for t in &board.tracks {
        match t {
            TrackItem::Track(tr) => {
                if !want_layer(tr.item.layer) {
                    continue;
                }
                let hot = hl_net == Some(tr.connected.net_code);
                let col = if hot { "#e67e22" } else { layer_color(tr.item.layer) };
                let w = iu_mm(tr.width).max(0.05);
                let _ = write!(
                    s,
                    r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke="{col}" stroke-width="{w:.3}" stroke-linecap="round" opacity="0.85"/>"##,
                    iu_mm(tr.start.x), iu_mm(tr.start.y), iu_mm(tr.end.x), iu_mm(tr.end.y)
                );
            }
            TrackItem::Via(v) => {
                // [H2.1] A via's drawn size is its PADSTACK diameter
                // (`PCB_VIA::GetWidth(layer)`), not the inherited PCB_TRACK
                // `width` — which is the routing track width (0.2 mm on a
                // typical board) and made every 0.6 mm via render "tiny". The
                // hole (`GetDrillValue`) is drawn as a lighter core so the
                // annular ring is visible at a glance.
                let (top, _bot) = v.layer_pair();
                let dia = iu_mm(v.width(top.unwrap_or(PcbLayerId::FCu)));
                let r = dia.max(0.1) / 2.0;
                let (x, y) = (iu_mm(v.track.start.x), iu_mm(v.track.start.y));
                let _ = write!(
                    s,
                    r##"<circle cx="{x:.3}" cy="{y:.3}" r="{r:.3}" fill="#7f8c8d" stroke="#333" stroke-width="0.04"/>"##
                );
                if let Some(drill) = v.drill_value() {
                    let dr = iu_mm(drill).max(0.0) / 2.0;
                    if dr > 0.0 && dr < r {
                        let _ = write!(
                            s,
                            r##"<circle cx="{x:.3}" cy="{y:.3}" r="{dr:.3}" fill="#fbfbf8" fill-opacity="0.9"/>"##
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

/// Draw the pads: each pad whose copper stack intersects a drawn layer as a
/// circle/rect in its front-layer colour (highlit if on the focused net or in
/// the focused connection), plus the footprint refdes on pad 0 when `--refs`.
/// Pulled out of `render_svg`. [review render split]
fn draw_pads(
    s: &mut String,
    board: &Board,
    opts: &RenderOpts,
    want_layer: &impl Fn(PcbLayerId) -> bool,
    hl_net: Option<i32>,
    hl_conn: Option<((usize, usize), (usize, usize))>,
) {
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, pad) in fp.pads.iter().enumerate() {
            // Compute the copper stack once (it was previously built twice). [review render split]
            let cu = pad.padstack.layer_set.cu_stack();
            let front = cu.first().copied().unwrap_or(PcbLayerId::FCu);
            if !cu.iter().any(|l| want_layer(*l)) {
                continue;
            }
            let pos = pad_pos(board, f, p);
            let (x, y) = (iu_mm(pos.x), iu_mm(pos.y));
            let (shape, w, h) = pad_size_mm(board, f, p);
            let hot = hl_net == Some(pad.connected.net_code)
                || hl_conn
                    .map(|(a, b)| (f, p) == a || (f, p) == b)
                    .unwrap_or(false);
            let col = if hot { "#e67e22" } else { layer_color(front) };
            // [H2.2] Honour the pad's ROTATION. `pad.padstack.orientation` is
            // the pad's ABSOLUTE angle on the board (the sexpr parser stores
            // the file's `(at x y ANGLE)` verbatim, and `place`'s
            // `rotate_footprint` bumps it with the part), so it already folds
            // the footprint orientation and any per-pad angle together.
            // Un-rotated axis-aligned rects drew a 270° USB-C connector as one
            // solid bar and a rotated SOIC as a shorted block — the board file
            // and the gerbers were right, only the picture lied.
            let rot = pad_rotation_deg(pad);
            match shape {
                // A circle is rotation-invariant.
                PadShape::Circle => {
                    let _ = write!(
                        s,
                        r##"<circle cx="{x:.3}" cy="{y:.3}" r="{:.3}" fill="{col}" opacity="0.9"/>"##,
                        (w / 2.0).max(0.1)
                    );
                }
                _ => {
                    // rect / roundrect / oval / trapezoid / chamfered / custom:
                    // drawn as the pad's size box (oval gets full end radii),
                    // rotated about the pad centre.
                    let rx = if matches!(shape, PadShape::Oval) {
                        w.min(h).max(0.1) / 2.0
                    } else {
                        0.1
                    };
                    let _ = write!(
                        s,
                        r##"<rect x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" rx="{rx:.3}" fill="{col}" opacity="0.9"{}/>"##,
                        x - w / 2.0, y - h / 2.0, w.max(0.1), h.max(0.1),
                        svg_rotate(rot, x, y)
                    );
                }
            }
            if opts.refs && p == 0 {
                // Clear the pad's ROTATED extent, not its unrotated height.
                let t = rot.to_radians();
                let half = (w * t.sin().abs() + h * t.cos().abs()) / 2.0;
                let _ = write!(
                    s,
                    r##"<text x="{:.3}" y="{:.3}" font-size="0.9" fill="#222" text-anchor="middle">{}</text>"##,
                    x, y - half - 0.3, esc(fp.reference())
                );
            }
        }
    }
}

/// Draw the suggested routing corridor: a magenta dashed polyline through the
/// waypoints with a small circle marker at each, clearly visible over copper.
/// The endpoints (pads) are not included here — only the proposed turning
/// points — so it reads as the hint it is.
fn draw_waypoints(s: &mut String, wps: &[(f64, f64)]) {
    // The connecting polyline (dashed, magenta).
    let pts: String = wps
        .iter()
        .map(|(x, y)| format!("{x:.3},{y:.3}"))
        .collect::<Vec<_>>()
        .join(" ");
    let _ = write!(
        s,
        r##"<polyline points="{pts}" fill="none" stroke="#c026d3" stroke-width="0.12" stroke-dasharray="0.6,0.3" opacity="0.9"/>"##
    );
    // A marker at each waypoint.
    for (i, (x, y)) in wps.iter().enumerate() {
        let _ = write!(
            s,
            r##"<circle cx="{x:.3}" cy="{y:.3}" r="0.35" fill="none" stroke="#c026d3" stroke-width="0.1"/>"##
        );
        let _ = write!(
            s,
            r##"<text x="{:.3}" y="{:.3}" font-size="0.7" fill="#c026d3">w{}</text>"##,
            x + 0.45,
            y - 0.45,
            i + 1
        );
    }
}

/// Draw the mm coordinate grid an agent picks via-coordinates off. Light MINOR
/// lines at the round `step` (≈5 mm on a typical board); slightly stronger MAJOR
/// lines on a coarser `coord_step` lattice (≈10 mm); the round axis labels along
/// the top/left edges (kept); and — the §coordinate-picking fix — small,
/// low-contrast `x,y` labels at EVERY major-lattice INTERSECTION across the whole
/// board, so any interior point is within one major cell of an exact labelled
/// coordinate (no tracing to a far edge). The grid is emitted UNDER the copper so
/// it stays subordinate (a trace crossing a label hides it; its neighbours
/// remain). Honours `--area` via the `(vx,vy,vw,vh)` crop window.
fn draw_grid(s: &mut String, vx: f64, vy: f64, vw: f64, vh: f64) {
    // Minor grid step: a round value giving ~8-20 lines across the wider axis.
    let span = vw.max(vh);
    let step = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0]
        .into_iter()
        .find(|&st| span / st <= 20.0)
        .unwrap_or(100.0);

    // Font size in mm (matches the existing edge-label formula).
    let fs = (step * 0.18_f64).clamp(0.8, 3.0);

    // Edge axis-label cadence (single-axis labels along top/left) — UNCHANGED.
    // A 3-4 char label is ~0.6*fs mm/char; space them so neighbours never touch.
    let min_label_spacing = 4.0 * 0.6 * fs * 1.8;
    let nice_mult = |target: f64, floor_mult: u32, allowed: &[u32]| -> f64 {
        let mult = ((target / step).ceil() as u32).max(floor_mult);
        let nice = allowed.iter().copied().find(|&n| n >= mult).unwrap_or(100);
        step * (nice as f64)
    };
    let label_step = nice_mult(min_label_spacing, 1, &[1, 2, 5, 10, 20, 50, 100]);

    // Coordinate-label lattice: the MAJOR lines + interior `x,y` intersection
    // labels. At least 2× the minor step (the "10 mm" major lines on a 5 mm minor
    // grid) AND wide enough that an "x,y" pair (~6 chars) never crowds its
    // neighbour — so ~7×7 labels on a 65 mm board, NOT one every 5 mm.
    let coord_min = (6.0 * 0.6 * fs * 1.5).max(2.0 * step);
    let coord_step = nice_mult(coord_min, 2, &[2, 5, 10, 20, 50, 100]);
    // Intersection labels are smaller + lower-contrast than the edge labels so
    // they stay subordinate to the copper.
    let cfs = (fs * 0.72).clamp(0.6, 1.8);

    let start_x = (vx / step).floor() * step;
    let start_y = (vy / step).floor() * step;
    let on_lattice = |v: f64, lat: f64| ((v / lat).round() * lat - v).abs() < step * 0.01;

    // --- MINOR lines (light) at every `step`, both axes ---
    let mut x = start_x;
    while x <= vx + vw + step * 0.5 {
        let _ = write!(
            s,
            r##"<line x1="{x:.3}" y1="{vy:.3}" x2="{x:.3}" y2="{:.3}" stroke="#e6e6e0" stroke-width="0.04"/>"##,
            vy + vh
        );
        x += step;
    }
    let mut y = start_y;
    while y <= vy + vh + step * 0.5 {
        let _ = write!(
            s,
            r##"<line x1="{vx:.3}" y1="{y:.3}" x2="{:.3}" y2="{y:.3}" stroke="#e6e6e0" stroke-width="0.04"/>"##,
            vx + vw
        );
        y += step;
    }

    // --- MAJOR lines (slightly stronger) on the coord lattice, both axes ---
    let mut x = start_x;
    while x <= vx + vw + step * 0.5 {
        if on_lattice(x, coord_step) {
            let _ = write!(
                s,
                r##"<line x1="{x:.3}" y1="{vy:.3}" x2="{x:.3}" y2="{:.3}" stroke="#d4d4ca" stroke-width="0.09"/>"##,
                vy + vh
            );
        }
        x += step;
    }
    let mut y = start_y;
    while y <= vy + vh + step * 0.5 {
        if on_lattice(y, coord_step) {
            let _ = write!(
                s,
                r##"<line x1="{vx:.3}" y1="{y:.3}" x2="{:.3}" y2="{y:.3}" stroke="#d4d4ca" stroke-width="0.09"/>"##,
                vx + vw
            );
        }
        y += step;
    }

    // --- interior `x,y` intersection labels on the coord lattice ---
    let cstart_x = (vx / coord_step).ceil() * coord_step;
    let cstart_y = (vy / coord_step).ceil() * coord_step;
    let mut gx = cstart_x;
    while gx <= vx + vw {
        let mut gy = cstart_y;
        while gy <= vy + vh {
            let _ = write!(
                s,
                r##"<text x="{:.3}" y="{:.3}" font-size="{cfs:.2}" fill="#b6b6ac" opacity="0.85" text-anchor="middle">{:.0},{:.0}</text>"##,
                gx, gy - cfs * 0.35, gx, gy
            );
            gy += coord_step;
        }
        gx += coord_step;
    }

    // --- edge axis labels along top (x) and left (y) — KEPT as before ---
    let mut x = start_x;
    while x <= vx + vw + step * 0.5 {
        if on_lattice(x, label_step) {
            let _ = write!(
                s,
                r##"<text x="{:.3}" y="{:.3}" font-size="{fs:.2}" fill="#b0b0a8">{:.0}</text>"##,
                x + 0.2, vy + 1.2, x
            );
        }
        x += step;
    }
    let mut y = start_y;
    while y <= vy + vh + step * 0.5 {
        if on_lattice(y, label_step) {
            let _ = write!(
                s,
                r##"<text x="{:.3}" y="{:.3}" font-size="{fs:.2}" fill="#b0b0a8">{:.0}</text>"##,
                vx + 0.2, y - 0.2, y
            );
        }
        y += step;
    }
}

fn draw_outline(s: &mut String, sh: &kicad_pcb::pcb_shape::PcbShape) {
    let st = sh.shape.start;
    let en = sh.shape.end;
    match sh.shape.shape {
        ShapeT::Segment => {
            let _ = write!(
                s,
                r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke="#444" stroke-width="0.15"/>"##,
                iu_mm(st.x), iu_mm(st.y), iu_mm(en.x), iu_mm(en.y)
            );
        }
        ShapeT::Circle => {
            let c = sh.shape.get_center();
            let _ = write!(
                s,
                r##"<circle cx="{:.3}" cy="{:.3}" r="{:.3}" fill="none" stroke="#444" stroke-width="0.15"/>"##,
                iu_mm(c.x), iu_mm(c.y), iu_mm(sh.shape.get_radius())
            );
        }
        ShapeT::Rectangle => {
            let _ = write!(
                s,
                r##"<rect x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" fill="none" stroke="#444" stroke-width="0.15"/>"##,
                iu_mm(st.x.min(en.x)), iu_mm(st.y.min(en.y)),
                iu_mm((en.x - st.x).abs()), iu_mm((en.y - st.y).abs())
            );
        }
        _ => {
            // arc / poly / bezier — approximate by the chord for the MVP
            let _ = write!(
                s,
                r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke="#444" stroke-width="0.15"/>"##,
                iu_mm(st.x), iu_mm(st.y), iu_mm(en.x), iu_mm(en.y)
            );
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
