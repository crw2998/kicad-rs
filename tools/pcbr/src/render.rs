//! `render` — a board view tuned for routing *judgment* (not fabrication):
//! pads, tracks, vias, outline in per-layer colour, plus the overlays an agent
//! routes from — a labelled mm grid, the ratsnest, net/connection highlight,
//! and a crop window. Emitted as SVG (mm user-units, Y-down like the board) and
//! rasterised to PNG via `cairosvg` when the output ends in `.png`.

use std::fmt::Write as _;

use kicad_math::shape_collisions::OwnedShape;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::FootprintGraphicItem;
use kicad_pcb::padstack::{PadShape, ALL_LAYERS};
use kicad_pcb::pcb_text::PcbText;
use kicad_pcb::PcbLayerId;
use kicad_eda::eda_shape::ShapeT;

use crate::connect::ratsnest;
use crate::geom::Rect;
use crate::load::{iu_mm, pad_pos};

#[derive(Default)]
pub struct RenderOpts {
    /// Layers to draw (by name, e.g. "F.Cu", "F.SilkS"); empty = every
    /// ENABLED copper layer of the board (R3-45: on a 4-layer board the old
    /// F.Cu+B.Cu default silently hid the inner copper).
    pub layers: Vec<String>,
    /// Draw the real F.SilkS/B.SilkS silkscreen (shorthand for adding both
    /// silk layers to `layers`). [R3-25]
    pub silk: bool,
    pub ratsnest: bool,
    pub grid: bool,
    /// Draw each footprint's REAL reference field — its stored position, size,
    /// rotation, layer and visibility — as stroked newstroke glyphs. [R3-25]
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

pub(crate) fn layer_color(layer: PcbLayerId) -> &'static str {
    match layer {
        PcbLayerId::FCu => "#c0392b",
        PcbLayerId::BCu => "#2c6fb3",
        // Silk is white on the real board; on this cream background it reads
        // as brown — deliberately outside the copper palette (red / blue /
        // green / purple / teal / orange) so silk is never mistaken for copper.
        PcbLayerId::FSilkS => "#5b4636",
        PcbLayerId::BSilkS => "#a3805c",
        // Every other copper layer is an inner layer — give it a distinct hue.
        _ => inner_layer_color(layer),
    }
}

/// Map a layer NAME to a `PcbLayerId` this renderer can draw: any COPPER layer
/// (F.Cu, B.Cu, In1.Cu, …) or either SILKSCREEN layer. Uses the canonical
/// `Lset::name_to_layer`, so both the short form (`F.SilkS`) and the user name
/// (`F.Silkscreen`) resolve. Any other layer yields `None`.
pub fn layer_from_name(name: &str) -> Option<PcbLayerId> {
    layer_from_name_any(name).filter(|l| l.is_copper() || is_silk(*l))
}

/// Resolve ANY board layer name, tolerating the spellings an agent (or a
/// plotted gerber filename) actually carries.
///
/// `Lset::name_to_layer` only knows the canonical short names, but the board
/// file, `drc` messages and the gerbers all use the USER names
/// ("F.Silkscreen"), and the gerber filenames write `_` for `.`
/// (`rp2040-In1_Cu.g1`). Accept all of those. `fab::render-gerber` resolves
/// gerber filenames through this.
pub(crate) fn layer_from_name_any(name: &str) -> Option<PcbLayerId> {
    let n = name.trim().replace('_', ".");
    let canon = match n.as_str() {
        "F.Silkscreen" => "F.SilkS",
        "B.Silkscreen" => "B.SilkS",
        "F.Adhesive" => "F.Adhes",
        "B.Adhesive" => "B.Adhes",
        "F.Courtyard" => "F.CrtYd",
        "B.Courtyard" => "B.CrtYd",
        "User.Drawings" => "Dwgs.User",
        "User.Comments" => "Cmts.User",
        "User.Eco1" => "Eco1.User",
        "User.Eco2" => "Eco2.User",
        other => other,
    };
    kicad_pcb::lset::Lset::name_to_layer(canon)
}

fn is_silk(layer: PcbLayerId) -> bool {
    matches!(layer, PcbLayerId::FSilkS | PcbLayerId::BSilkS)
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
    // [R3-25] A refdes moved with `pcbr text --at` may land outside the pad
    // cloud (that is often the point — you are getting it off a neighbour).
    // Bound the visible silk text anchors too, so "I moved the label, where did
    // it go?" is always answerable from the default view. (Edge.Cuts normally
    // dominates, so on a normal board this changes nothing.)
    for fp in &board.footprints {
        for fld in &fp.fields {
            if fld.text.text.visible && is_silk(fld.text.item.layer) {
                b.union_point(iu_mm(fld.text.text.pos.x), iu_mm(fld.text.text.pos.y));
            }
        }
    }
    if !b.valid() {
        b.union_point(0.0, 0.0);
        b.union_point(10.0, 10.0);
    }
    b
}

/// The set of layers a render actually draws.
///
/// [R3-45] With no `--layers`, the default is EVERY ENABLED COPPER LAYER of the
/// board, not a hard-coded F.Cu+B.Cu. On a 2-layer board that is identical to
/// the old default; on the 4-layer boards agents actually ship it stops the
/// render from silently dropping In1.Cu/In2.Cu copper — the same class of lie
/// as `render-gerber`'s missing inner layers (R3-07).
///
/// [R3-25] `--silk` (or naming a silk layer) adds F.SilkS/B.SilkS.
fn selected_layers(board: &Board, opts: &RenderOpts) -> Vec<PcbLayerId> {
    let mut out: Vec<PcbLayerId> = if opts.layers.is_empty() {
        board.enabled_layers().cu_stack()
    } else {
        opts.layers.iter().filter_map(|n| layer_from_name(n)).collect()
    };
    if opts.silk {
        for l in [PcbLayerId::FSilkS, PcbLayerId::BSilkS] {
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    out
}

pub fn render_svg(board: &Board, opts: &RenderOpts) -> String {
    let selected = selected_layers(board, opts);
    let want_layer = |l: PcbLayerId| selected.contains(&l);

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
    draw_pads(&mut s, board, &want_layer, hl_net, hl_conn);

    // --- [R3-25] the REAL silkscreen, on top of the copper ---
    draw_silk(&mut s, board, &want_layer, opts.refs);
    if opts.refs {
        draw_refdes(&mut s, board);
    }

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
/// the focused connection). Pulled out of `render_svg`. [review render split]
///
/// [R3-25] The refdes is NO LONGER drawn here: it used to be synthesised above
/// pad 0 from `fp.reference()`, which ignored the field's real geometry. It is
/// now `draw_refdes`, from the stored field.
fn draw_pads(
    s: &mut String,
    board: &Board,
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

// ---------------------------------------------------------------------------
// [R3-25] The REAL silkscreen.
//
// `render --refs` used to synthesise a label from `fp.reference()` and park it
// above pad 0. It ignored the field's stored position, size, rotation, layer
// and visibility, so `pcbr text --ref U1 --at …` changed the BOARD FILE and the
// render did not move: an agent could not verify its own silk fix, and there
// was no silk layer to ask for either.
//
// The fix draws the stored geometry. Glyphs come from
// `kicad_drc::board_adapter::text_effective_shapes` — the SAME newstroke
// (`kicad-font`) stroking DRC uses for `silk_over_copper` / `silk_overlap` — so
// what you see is exactly what DRC collides. No glyph code is written here.
// ---------------------------------------------------------------------------

/// Emit one text item (a footprint field, an `fp_text`, or a board text) as the
/// stroked newstroke glyphs it really is, wrapped in a `<g>` carrying the
/// item's identity and board position so the SVG can be checked (and grepped)
/// without a rasteriser.
fn draw_text_item(s: &mut String, t: &PcbText, color: &str, opacity: f64, attrs: &str) {
    let shapes = kicad_drc::board_adapter::text_effective_shapes(t);
    if shapes.is_empty() {
        return;
    }
    let _ = write!(
        s,
        r##"<g{attrs} data-at="{:.3},{:.3}" data-text="{}" fill="none" stroke="{color}" stroke-opacity="{opacity:.2}" stroke-linecap="round" stroke-linejoin="round">"##,
        iu_mm(t.text.pos.x),
        iu_mm(t.text.pos.y),
        esc(&t.text.text),
    );
    for sh in &shapes {
        match sh {
            OwnedShape::Segment(seg) => {
                let (a, b) = (seg.get_seg().a, seg.get_seg().b);
                let w = iu_mm(seg.get_width()).max(0.02);
                let _ = write!(
                    s,
                    r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke-width="{w:.3}"/>"##,
                    iu_mm(a.x), iu_mm(a.y), iu_mm(b.x), iu_mm(b.y)
                );
            }
            OwnedShape::LineChain(ch) => {
                let pts: String = ch
                    .cpoints()
                    .iter()
                    .map(|p| format!("{:.3},{:.3}", iu_mm(p.x), iu_mm(p.y)))
                    .collect::<Vec<_>>()
                    .join(" ");
                if !pts.is_empty() {
                    let _ = write!(
                        s,
                        r##"<polygon points="{pts}" fill="{color}" fill-opacity="{opacity:.2}" stroke="none"/>"##
                    );
                }
            }
            // `text_effective_shapes` only ever emits Segment (stroke font) and
            // LineChain (outline font); nothing else can appear.
            _ => {}
        }
    }
    s.push_str("</g>");
}

/// Sample an arc into a polyline in SVG/board space (Y-down), going the way
/// round that passes through the stored MID point. Silk is full of arcs (every
/// polarity dot and pin-1 marker); the old chord approximation drew them as
/// straight lines.
fn arc_points(sh: &kicad_eda::eda_shape::EdaShape) -> Vec<(f64, f64)> {
    use std::f64::consts::TAU;
    let c = sh.get_center();
    let r = iu_mm(sh.get_radius());
    let (cx, cy) = (iu_mm(c.x), iu_mm(c.y));
    let ang = |p: kicad_math::Vector2I| {
        (iu_mm(p.y) - cy).atan2(iu_mm(p.x) - cx)
    };
    let a0 = ang(sh.start);
    let am = ang(sh.get_arc_mid());
    let a1 = ang(sh.end);
    let norm = |x: f64| {
        let v = x % TAU;
        if v < 0.0 { v + TAU } else { v }
    };
    let ccw_mid = norm(am - a0);
    let ccw_end = norm(a1 - a0);
    // Sweep counter-clockwise only if the mid point is reached first that way.
    let sweep = if ccw_mid <= ccw_end { ccw_end } else { ccw_end - TAU };
    let n = 32;
    (0..=n)
        .map(|i| {
            let a = a0 + sweep * (i as f64) / (n as f64);
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// Draw one silkscreen graphic (a footprint body outline, a pin-1 marker, a
/// board-level line). Unlike `draw_outline` (Edge.Cuts, chord-approximated)
/// this honours the shape's own stroke width and draws arcs and polygons.
fn draw_silk_shape(s: &mut String, sh: &kicad_pcb::pcb_shape::PcbShape, color: &str) {
    let e = &sh.shape;
    let w = iu_mm(e.stroke.width).max(0.05);
    // NOTE: no `fill` here — each arm sets it exactly once (a duplicate `fill`
    // attribute is a hard XML parse error in the rasteriser, not a warning).
    let open = format!(
        r##" stroke="{color}" stroke-width="{w:.3}" stroke-linecap="round" stroke-linejoin="round""##
    );
    let fill = if e.is_filled() { color } else { "none" };
    let (st, en) = (e.start, e.end);
    match e.shape {
        ShapeT::Segment => {
            let _ = write!(
                s,
                r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}"{open}/>"##,
                iu_mm(st.x), iu_mm(st.y), iu_mm(en.x), iu_mm(en.y)
            );
        }
        ShapeT::Circle => {
            let c = e.get_center();
            let _ = write!(
                s,
                r##"<circle cx="{:.3}" cy="{:.3}" r="{:.3}"{open} fill="{fill}"/>"##,
                iu_mm(c.x), iu_mm(c.y), iu_mm(e.get_radius())
            );
        }
        ShapeT::Rectangle => {
            let _ = write!(
                s,
                r##"<rect x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}"{open} fill="{fill}"/>"##,
                iu_mm(st.x.min(en.x)), iu_mm(st.y.min(en.y)),
                iu_mm((en.x - st.x).abs()), iu_mm((en.y - st.y).abs())
            );
        }
        ShapeT::Arc => {
            let pts: String = arc_points(e)
                .iter()
                .map(|(x, y)| format!("{x:.3},{y:.3}"))
                .collect::<Vec<_>>()
                .join(" ");
            let _ = write!(s, r##"<polyline points="{pts}"{open} fill="none"/>"##);
        }
        ShapeT::Poly => {
            for i in 0..e.poly.outline_count() {
                let pts: String = e
                    .poly
                    .outline(i)
                    .cpoints()
                    .iter()
                    .map(|p| format!("{:.3},{:.3}", iu_mm(p.x), iu_mm(p.y)))
                    .collect::<Vec<_>>()
                    .join(" ");
                if !pts.is_empty() {
                    let _ = write!(s, r##"<polygon points="{pts}"{open} fill="{fill}"/>"##);
                }
            }
        }
        ShapeT::Bezier => {
            // The parser flattens the curve into `bezier_points` when the file
            // carries one; fall back to the chord when it does not.
            if e.bezier_points.len() >= 2 {
                let pts: String = e
                    .bezier_points
                    .iter()
                    .map(|p| format!("{:.3},{:.3}", iu_mm(p.x), iu_mm(p.y)))
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = write!(s, r##"<polyline points="{pts}"{open} fill="none"/>"##);
            } else {
                let _ = write!(
                    s,
                    r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}"{open}/>"##,
                    iu_mm(st.x), iu_mm(st.y), iu_mm(en.x), iu_mm(en.y)
                );
            }
        }
        ShapeT::Undefined => {}
        // Ellipse / EllipseArc exist in the enum but not in the .kicad_pcb
        // footprint grammar; draw their chord rather than nothing.
        ShapeT::Ellipse | ShapeT::EllipseArc => {
            let _ = write!(
                s,
                r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}"{open}/>"##,
                iu_mm(st.x), iu_mm(st.y), iu_mm(en.x), iu_mm(en.y)
            );
        }
    }
}

/// Draw every silkscreen item on a SELECTED silk layer: board-level graphics
/// and texts, footprint graphics and `fp_text`s, and footprint FIELDS
/// (reference / value / user fields). Invisible text is skipped — exactly as
/// the gerber plotter and the DRC silk tests skip it — so `text --hide` shows
/// up here as the item disappearing.
fn draw_silk(
    s: &mut String,
    board: &Board,
    want_layer: &impl Fn(PcbLayerId) -> bool,
    skip_reference_fields: bool,
) {
    let drawn = |l: PcbLayerId| is_silk(l) && want_layer(l);
    if !(drawn(PcbLayerId::FSilkS) || drawn(PcbLayerId::BSilkS)) {
        return;
    }

    for d in &board.drawings {
        match d {
            BoardDrawingItem::Shape(sh) if drawn(sh.item.layer) => {
                draw_silk_shape(s, sh, layer_color(sh.item.layer));
            }
            BoardDrawingItem::Text(t) if drawn(t.item.layer) && t.text.visible => {
                draw_text_item(s, t, layer_color(t.item.layer), 0.95, r##" class="silk-text""##);
            }
            _ => {}
        }
    }

    for fp in &board.footprints {
        let refdes = esc(fp.reference());
        for g in &fp.drawings {
            match g {
                FootprintGraphicItem::Shape(sh) if drawn(sh.item.layer) => {
                    draw_silk_shape(s, sh, layer_color(sh.item.layer));
                }
                FootprintGraphicItem::Text(t) if drawn(t.item.layer) && t.text.visible => {
                    draw_text_item(
                        s,
                        t,
                        layer_color(t.item.layer),
                        0.95,
                        &format!(r##" class="silk-text" data-ref="{refdes}""##),
                    );
                }
                _ => {}
            }
        }
        for fld in &fp.fields {
            if !drawn(fld.text.item.layer) || !fld.text.text.visible {
                continue;
            }
            if skip_reference_fields && fld.is_reference() {
                continue; // already drawn by `--refs`
            }
            let name = if fld.is_reference() {
                "reference"
            } else if fld.is_value() {
                "value"
            } else {
                "field"
            };
            draw_text_item(
                s,
                &fld.text,
                layer_color(fld.text.item.layer),
                0.95,
                &format!(r##" class="silk-text" data-ref="{refdes}" data-field="{name}""##),
            );
        }
    }
}

/// `--refs`: the agent's part-identification overlay, drawn from each
/// footprint's REAL reference field — its stored position, size, rotation and
/// layer. This is what makes `pcbr text --ref R1 --at 32,27` visible: the
/// glyphs move because the field moved.
///
/// A HIDDEN reference is still drawn, ghosted (30% opacity): `--refs` is an
/// overlay for identifying parts, so hiding a refdes must not make the part
/// anonymous — but it must be obvious that it will not be on the real board.
/// (A silk LAYER render, `--silk`, omits it entirely, as the gerber does.)
fn draw_refdes(s: &mut String, board: &Board) {
    for fp in &board.footprints {
        let Some(fld) = fp.reference_field() else {
            continue;
        };
        let visible = fld.text.text.visible;
        let layer = fld.text.item.layer;
        let col = if is_silk(layer) { layer_color(layer) } else { "#222222" };
        let refdes = esc(fp.reference());
        draw_text_item(
            s,
            &fld.text,
            col,
            if visible { 1.0 } else { 0.30 },
            &format!(
                r##" class="refdes" data-ref="{refdes}" data-visible="{visible}" data-layer="{}""##,
                kicad_pcb::lset::Lset::name(layer)
            ),
        );
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
