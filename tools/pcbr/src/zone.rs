//! `zone` — add a copper pour (rectangle or polygon) to the board.
//!
//! Constructs a `kicad_pcb::zone::Zone` carrying the named net's code on the
//! requested copper layer (any copper layer enabled on the board, inner layers
//! included), with a rectangular outline (the board's Edge.Cuts
//! bbox for `--full-board`, or the `--area x0,y0,x1,y1` rectangle), and pushes
//! it onto `board.zones`. The pour starts UNFILLED — `fill` (the zone-filler)
//! then pours copper into it. Clearance / min-width default to the board's
//! design settings (falling back to 0.2 mm / 0.25 mm, KiCad's zone defaults).
//!
//! Like the other mutating commands it snapshots before an in-place write and
//! honours `--out`.

use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::lset::Lset;
use kicad_pcb::zone::Zone;
use kicad_pcb::PcbLayerId;

use serde_json::json;

use crate::geom::Rect;
use crate::load::{die, load};
use crate::route::{mm_to_iu, write_board};
use crate::state_tag;

/// Resolve `--layer` to a copper layer that is ENABLED on this board: F.Cu, B.Cu
/// or any inner layer (In1.Cu …) the board's copper stack actually has. The
/// canonical name (`Lset::name_to_layer`) is accepted, as is a board-specific
/// user layer name. `build_zone` is already layer-generic
/// (`Lset::from_layers(&[layer])`), so this was the only thing stopping an inner
/// plane; it used to accept only F.Cu/B.Cu. Errors (exit 2) distinguish an
/// unknown name, a non-copper layer, and a copper layer this board doesn't have
/// (e.g. In1.Cu on a 2-layer board), each listing the valid choices. [notes E8]
fn copper_layer(board: &Board, name: &str) -> PcbLayerId {
    let enabled_cu = board.enabled_layers().cu_stack();
    let choices = enabled_cu
        .iter()
        .map(|l| board.layer_name(*l))
        .collect::<Vec<_>>()
        .join(", ");
    // `name_to_layer` maps an unrecognised name to the UNDEFINED sentinel (-1),
    // not `None`; treat any negative id as unknown.
    let layer = Lset::name_to_layer(name).filter(|l| l.as_i32() >= 0).or_else(|| {
        enabled_cu
            .iter()
            .copied()
            .find(|l| board.layer_name(*l) == name)
    });
    let Some(layer) = layer else {
        die(&format!("--layer {name}: unknown layer (copper layers on this board: {choices})"))
    };
    if !layer.is_copper() {
        die(&format!(
            "--layer {name} is not a copper layer; a zone pours copper \
             (copper layers on this board: {choices})"
        ));
    }
    if !enabled_cu.contains(&layer) {
        die(&format!(
            "--layer {name} does not exist on this {}-copper-layer board \
             (copper layers: {choices}); add inner layers with `pcbr relayer --layers N`",
            board.copper_layer_count()
        ));
    }
    layer
}

/// Inclusive mm-bbox test: do the rects overlap OR merely touch? Touching
/// counts because the DRC's `test_zones_to_zones` collides outlines at
/// clearance 0 (`crates/kicad-drc/src/providers/copper_clearance.rs`), so two
/// same-net, equal-priority tiles that only share an edge still report
/// `zones_intersect`.
fn rects_touch(a: &Rect, b: &Rect) -> bool {
    let (a, b) = (a.normalized(), b.normalized());
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// The outline bbox (mm) of an existing zone.
fn zone_rect(z: &Zone) -> Option<Rect> {
    if z.poly.outline_count() == 0 {
        return None;
    }
    let bb = z.poly.bbox(0);
    Some(Rect::new(
        crate::load::iu_mm(bb.get_x()),
        crate::load::iu_mm(bb.get_y()),
        crate::load::iu_mm(bb.get_right()),
        crate::load::iu_mm(bb.get_bottom()),
    ))
}

/// Existing board copper zones (not rule areas) on `net_code` + `layer` whose
/// outline bbox touches/overlaps `rect`: `(index, priority)`.
fn same_net_touching(board: &Board, net_code: i32, layer: PcbLayerId, rect: &Rect) -> Vec<(usize, u32)> {
    board
        .zones
        .iter()
        .enumerate()
        .filter(|(_, z)| !z.is_rule_area && z.connected.net_code == net_code && z.layer_set.test(layer))
        .filter(|(_, z)| zone_rect(z).map(|r| rects_touch(&r, rect)).unwrap_or(false))
        .map(|(i, z)| (i, z.priority))
        .collect()
}

/// Choose the new zone's priority. [notes E7]
///
/// The DRC (a faithful port of KiCad's) reports `zones_intersect` for two
/// SAME-net zones on a layer whose outlines touch or overlap AND whose
/// priorities are EQUAL; same-net zones of DIFFERENT priority are skipped
/// (`copper_clearance.rs` `test_zones_to_zones`: `if same_net &&
/// zone_a.priority != zone_b.priority { continue; }`). So a pour tiled from
/// abutting `--area` rectangles at the default priority 0 can never pass.
///
/// - `--priority N` given: use it verbatim (a warning is printed if it still
///   collides with a same-net zone at the same priority).
/// - not given: priority 0, UNLESS the new rect touches/overlaps a same-net zone
///   on this layer at priority 0 — then 1 + the highest priority of any same-net
///   zone on this layer, so the new tile is distinct from every tile it could
///   touch. This changes no copper for a tile that only abuts: the filler gives a
///   same-net higher-priority zone control of its OWN outline
///   (`zone_filler.rs` `subtract_higher_priority_zones`, knocking only that
///   outline out of the lower zone's fill), and where tiles overlap the higher
///   one's fill covers the knocked-out area with identical zone settings.
///   A zone that touches nothing keeps priority 0, so the common single-pour
///   board file is byte-identical to before.
fn choose_priority(
    board: &Board,
    net_code: i32,
    layer: PcbLayerId,
    rect: &Rect,
    explicit: Option<u32>,
) -> (u32, bool, Vec<usize>) {
    let touching = same_net_touching(board, net_code, layer, rect);
    match explicit {
        Some(p) => {
            let clash: Vec<usize> =
                touching.iter().filter(|(_, zp)| *zp == p).map(|(i, _)| *i).collect();
            (p, false, clash)
        }
        None => {
            if touching.iter().any(|(_, zp)| *zp == 0) {
                let max = board
                    .zones
                    .iter()
                    .filter(|z| !z.is_rule_area && z.connected.net_code == net_code && z.layer_set.test(layer))
                    .map(|z| z.priority)
                    .max()
                    .unwrap_or(0);
                (max + 1, true, Vec::new())
            } else {
                (0, false, Vec::new())
            }
        }
    }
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

/// Build a copper pour `Zone` on `layer` carrying `net_code` whose outline is
/// the closed polygon `outline_iu` (IU vertices, already validated). Defaults
/// clearance / min-thickness from the board design settings (else KiCad's
/// 0.2 / 0.25 mm).
fn build_zone(board: &Board, net_code: i32, layer: PcbLayerId, outline_iu: &[Vector2I]) -> Zone {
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

    // add_outline closes the chain.
    let mut chain = ShapeLineChain::new();
    for p in outline_iu {
        chain.append(*p);
    }
    chain.set_closed(true);
    z.poly.add_outline(&chain);

    z
}

/// The rectangle's four corners (IU), clockwise in board (y-down) space.
fn rect_outline_iu(rect: &Rect) -> Vec<Vector2I> {
    let (x0, y0) = (mm_to_iu(rect.x0.min(rect.x1)), mm_to_iu(rect.y0.min(rect.y1)));
    let (x1, y1) = (mm_to_iu(rect.x0.max(rect.x1)), mm_to_iu(rect.y0.max(rect.y1)));
    vec![
        Vector2I::new(x0, y0),
        Vector2I::new(x1, y0),
        Vector2I::new(x1, y1),
        Vector2I::new(x0, y1),
    ]
}

// ---------------------------------------------------------------------------
// `--points` polygon outlines  [R3-40]
// ---------------------------------------------------------------------------

/// Parse `--points "x,y;x,y;..."` (mm) into vertices. Whitespace is ignored; a
/// trailing `;` is allowed.
pub(crate) fn parse_points(spec: &str) -> Result<Vec<(f64, f64)>, String> {
    let mut pts = Vec::new();
    for (i, term) in spec.split(';').map(str::trim).enumerate() {
        if term.is_empty() {
            continue;
        }
        let xy: Vec<&str> = term.split(',').map(str::trim).collect();
        let parsed = match xy.as_slice() {
            [x, y] => x.parse::<f64>().ok().zip(y.parse::<f64>().ok()),
            _ => None,
        };
        match parsed {
            Some((x, y)) if x.is_finite() && y.is_finite() => pts.push((x, y)),
            _ => {
                return Err(format!(
                    "--points vertex {} ('{term}') is not `x,y` in mm; \
                     the form is --points \"x,y;x,y;x,y;...\"",
                    i + 1
                ))
            }
        }
    }
    Ok(pts)
}

/// Orientation of `c` relative to the directed line `a→b` (sign of the cross
/// product), exact in i128.
fn orient(a: Vector2I, b: Vector2I, c: Vector2I) -> i128 {
    let (ax, ay) = (a.x as i128, a.y as i128);
    ((b.x as i128 - ax) * (c.y as i128 - ay)) - ((b.y as i128 - ay) * (c.x as i128 - ax))
}

/// Is `p` (collinear with `a`,`b`) within the segment's bounding box?
fn on_seg(a: Vector2I, b: Vector2I, p: Vector2I) -> bool {
    p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y)
}

/// Do closed segments `a1a2` and `b1b2` share at least one point (touching and
/// collinear overlap included)? Exact integer test.
fn segs_intersect(a1: Vector2I, a2: Vector2I, b1: Vector2I, b2: Vector2I) -> bool {
    let d1 = orient(b1, b2, a1);
    let d2 = orient(b1, b2, a2);
    let d3 = orient(a1, a2, b1);
    let d4 = orient(a1, a2, b2);
    if ((d1 > 0 && d2 < 0) || (d1 < 0 && d2 > 0)) && ((d3 > 0 && d4 < 0) || (d3 < 0 && d4 > 0)) {
        return true;
    }
    (d1 == 0 && on_seg(b1, b2, a1))
        || (d2 == 0 && on_seg(b1, b2, a2))
        || (d3 == 0 && on_seg(a1, a2, b1))
        || (d4 == 0 && on_seg(a1, a2, b2))
}

/// Validate a `--points` outline and convert it to IU. Rejects, with a message
/// naming the offending vertices/edges, anything that would write a broken
/// zone: fewer than 3 distinct vertices, zero area (all collinear), an edge that
/// folds back on the previous one (a spike), or two edges that cross or touch
/// (a bow-tie, or a vertex resting on another edge). A repeated closing vertex
/// (last == first) and consecutive duplicates are dropped silently — both are
/// common ways of writing a closed polygon and change no geometry.
pub(crate) fn validate_polygon(pts_mm: &[(f64, f64)]) -> Result<Vec<Vector2I>, String> {
    let mut v: Vec<Vector2I> = Vec::new();
    for &(x, y) in pts_mm {
        let p = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
        if v.last() != Some(&p) {
            v.push(p);
        }
    }
    if v.len() > 1 && v.first() == v.last() {
        v.pop();
    }
    let n = v.len();
    if n < 3 {
        return Err(format!(
            "--points needs at least 3 distinct vertices for a polygon (got {n}); \
             e.g. --points \"0,0;10,0;10,5;0,5\""
        ));
    }
    let mm = |p: Vector2I| format!("({},{})", crate::load::iu_mm(p.x), crate::load::iu_mm(p.y));
    // An edge that doubles back along its predecessor (collinear, reversed).
    for i in 0..n {
        let (a, b, c) = (v[i], v[(i + 1) % n], v[(i + 2) % n]);
        let dot = (b.x as i128 - a.x as i128) * (c.x as i128 - b.x as i128)
            + (b.y as i128 - a.y as i128) * (c.y as i128 - b.y as i128);
        if orient(a, b, c) == 0 && dot < 0 {
            return Err(format!(
                "--points polygon is degenerate: the edge {} -> {} folds back over {} -> {} \
                 (a zero-width spike)",
                mm(b),
                mm(c),
                mm(a),
                mm(b)
            ));
        }
    }
    // Non-adjacent edges must not meet at all.
    for i in 0..n {
        for j in (i + 1)..n {
            let adjacent = j == i + 1 || (i == 0 && j == n - 1);
            if adjacent {
                continue;
            }
            let (a1, a2) = (v[i], v[(i + 1) % n]);
            let (b1, b2) = (v[j], v[(j + 1) % n]);
            if segs_intersect(a1, a2, b1, b2) {
                return Err(format!(
                    "--points polygon is self-intersecting: edge {} -> {} (vertices {}-{}) meets \
                     edge {} -> {} (vertices {}-{}). List the vertices in order around the \
                     outline, without crossing (a bow-tie is two polygons: use two `zone` calls)",
                    mm(a1),
                    mm(a2),
                    i + 1,
                    (i + 1) % n + 1,
                    mm(b1),
                    mm(b2),
                    j + 1,
                    (j + 1) % n + 1
                ));
            }
        }
    }
    // Twice the signed area (shoelace), exact.
    let mut area2: i128 = 0;
    for i in 0..n {
        let (a, b) = (v[i], v[(i + 1) % n]);
        area2 += a.x as i128 * b.y as i128 - b.x as i128 * a.y as i128;
    }
    if area2 == 0 {
        return Err("--points polygon is degenerate: zero area (its vertices are collinear)".into());
    }
    Ok(v)
}

/// A closed-outline `ShapePolySet` from IU vertices.
fn poly_of(outline_iu: &[Vector2I]) -> ShapePolySet {
    let mut chain = ShapeLineChain::new();
    for p in outline_iu {
        chain.append(*p);
    }
    chain.set_closed(true);
    let mut ps = ShapePolySet::new();
    ps.add_outline(&chain);
    ps
}

/// mm bbox of IU vertices.
fn outline_rect(outline_iu: &[Vector2I]) -> Rect {
    let mut r = Rect::empty();
    for p in outline_iu {
        r.union_point(crate::load::iu_mm(p.x), crate::load::iu_mm(p.y));
    }
    r
}

// ---------------------------------------------------------------------------
// Different-net priority ties  [R3-41]
// ---------------------------------------------------------------------------
//
// OBSERVED (round 4, `blinky` 50x40 board; GND `--full-board` + VCC `--area
// 30,0,50,20`, both F.Cu priority 0, filled): VCC got NO copper at all and GND
// covered the VCC area. Swapping ONLY the two zones' UUIDs in the file and
// refilling gave VCC 370 mm² and stranded a GND pad instead. `drc` reported
// nothing in either case. The reason is the filler's `higher_priority`
// (`kicad-zone-filler/src/smoothed_poly.rs`, a port of `ZONE::HigherPriority`):
// teardrop type, then `priority`, then — on a tie — `uuid` comparison. So an
// equal-priority, different-net overlap is decided by the zones' random UUIDs:
// a coin flip at creation time that DRC never mentions.

/// An existing copper zone the new outline overlaps on the same layer, on a
/// DIFFERENT net, at the SAME priority — the case the filler breaks by UUID.
struct PriorityTie {
    uuid: kicad_core::kiid::Kiid,
    net_name: String,
    priority: u32,
    area_mm2: f64,
    /// Does the NEW zone win the UUID tie-break (as things stand)?
    new_wins: bool,
}

/// Area (mm²) of the overlap of two outlines, exact polygon boolean.
fn overlap_mm2(a: &ShapePolySet, b: &ShapePolySet) -> f64 {
    let mut i = a.clone();
    i.boolean_intersection(b);
    i.area() / 1.0e12
}

/// Every existing non-rule-area copper zone on `layer` of a different net whose
/// outline overlaps `new_poly` with positive area: `(index, priority, area_mm2)`.
fn other_net_overlaps(
    board: &Board,
    net_code: i32,
    layer: PcbLayerId,
    new_poly: &ShapePolySet,
) -> Vec<(usize, u32, f64)> {
    board
        .zones
        .iter()
        .enumerate()
        .filter(|(_, z)| !z.is_rule_area && z.connected.net_code != net_code && z.layer_set.test(layer))
        .filter(|(_, z)| z.poly.outline_count() > 0 && overlap_mm2(new_poly, &z.poly) > 1e-6)
        .map(|(i, z)| (i, z.priority, z.poly.area() / 1.0e12))
        .collect()
}

// ---------------------------------------------------------------------------
// Rule areas / keepouts  [R4-05]
// ---------------------------------------------------------------------------
//
// `zone` could only pour copper (`--net` mandatory), so there was NO way to
// create a rule area from the CLI — even though the DRC engine, the router, the
// filler, `via`'s rule guard and `locate --grid`'s `K` cell all understand one.
// A board whose module needs an antenna keep-out therefore carried an
// UNENFORCED keep-out: the next `autoroute` would route straight through it.
//
// A rule area is the same `ZONE` object with `m_isRuleArea` set (`zone.h:49`),
// no net, and the five keepout flags; the writer already emits
// `(keepout (tracks …) (vias …) (pads …) (copperpour …) (footprints …))`
// (`pcb_io_kicad_sexpr.rs` `format_zone`). That spelling is byte-identical in
// KiCad 9.0.2 (`pcb_io_kicad_sexpr.cpp:2544`) and at the pinned master commit
// (`:3107`) — only the accessor name differs (`GetDoNotAllowCopperPour` ->
// `GetDoNotAllowZoneFills`); 9.0.2 additionally prefixes `(net 0) (net_name "")`
// for a rule area, which the writer's `old_net_format()` branch already emits.
// Verified too against the stock library footprints `RF_Module:ESP32-WROOM-32` /
// `ESP32-C3-WROOM-02`, which carry exactly that block.

/// What a rule area forbids — KiCad's five `ZONE` keepout flags
/// (`m_doNotAllowTracks` … `m_doNotAllowFootprints`, `zone.h`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Forbids {
    pub tracks: bool,
    pub vias: bool,
    pub pads: bool,
    /// `m_doNotAllowZoneFills`, spelled `copperpour` in the file format.
    pub copperpour: bool,
    pub footprints: bool,
}

impl Forbids {
    /// The `pcbr` default for a new rule area: everything that would put COPPER
    /// inside the area (tracks, vias, pads and zone fills), leaving footprint
    /// PLACEMENT allowed.
    ///
    /// NOTE(kicad parity): KiCad's own `ZONE_SETTINGS::ZONE_SETTINGS()`
    /// (`zone_settings.cpp:95-100` at the pinned master commit; identical at
    /// `9.0.2:78-84`, only the accessor is spelled `SetDoNotAllowCopperPour`)
    /// defaults a rule area to
    /// tracks/vias/pads = not allowed but `SetDoNotAllowZoneFills( false )`, so
    /// the dialog's default lets a ground pour flood the area. We deliberately
    /// add `copperpour` because the caller here is an agent that cannot see the
    /// board: an antenna keep-out that a `--full-board` GND pour floods is the
    /// exact failure this command exists to prevent, and every stock KiCad
    /// library footprint that ships an antenna keep-out
    /// (`RF_Module:ESP32-WROOM-32`, `ESP32-C3-WROOM-02`) sets all five flags.
    /// `--forbid tracks,vias,pads` reproduces KiCad's dialog default exactly.
    fn default_set() -> Forbids {
        Forbids { tracks: true, vias: true, pads: true, copperpour: true, footprints: false }
    }

    fn any(&self) -> bool {
        self.tracks || self.vias || self.pads || self.copperpour || self.footprints
    }

    /// The flags that are set, in file order — the `forbids` list `zones` and
    /// `locate --region` print.
    pub fn names(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        for (on, n) in [
            (self.tracks, "tracks"),
            (self.vias, "vias"),
            (self.pads, "pads"),
            (self.copperpour, "copperpour"),
            (self.footprints, "footprints"),
        ] {
            if on {
                v.push(n);
            }
        }
        v
    }

    /// The flags of an existing zone (board- or footprint-owned).
    pub fn of(z: &Zone) -> Forbids {
        Forbids {
            tracks: z.do_not_allow_tracks,
            vias: z.do_not_allow_vias,
            pads: z.do_not_allow_pads,
            copperpour: z.do_not_allow_zone_fills,
            footprints: z.do_not_allow_footprints,
        }
    }
}

const FORBID_CHOICES: &str = "tracks, vias, pads, copperpour, footprints, all";

/// Parse `--forbid tracks,vias,...`. `all` sets every flag. `copperpour` is
/// also accepted as `zone_fills` / `pours` / `copper_pour` (the file format
/// spells it `copperpour`; the KiCad dialog says "Keep out copper pours").
pub(crate) fn parse_forbid(spec: &str) -> Result<Forbids, String> {
    let mut f = Forbids::default();
    for term in spec.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        match term.to_ascii_lowercase().replace('-', "_").as_str() {
            "all" => {
                f = Forbids { tracks: true, vias: true, pads: true, copperpour: true, footprints: true }
            }
            "tracks" | "track" | "traces" => f.tracks = true,
            "vias" | "via" => f.vias = true,
            "pads" | "pad" => f.pads = true,
            "copperpour" | "copper_pour" | "copperpours" | "zone_fills" | "zones" | "pours"
            | "pour" | "fill" | "fills" => f.copperpour = true,
            "footprints" | "footprint" | "parts" => f.footprints = true,
            other => {
                return Err(format!(
                    "--forbid {other:?}: unknown keepout class (choose from {FORBID_CHOICES})"
                ))
            }
        }
    }
    if !f.any() {
        return Err(format!(
            "--forbid lists nothing; a rule area that forbids nothing has no effect \
             (choose from {FORBID_CHOICES})"
        ));
    }
    Ok(f)
}

/// Resolve `--layer` for a rule area: a COMMA LIST of copper layers, or `all`
/// (every copper layer the board enables). A keepout is normally wanted on the
/// whole stack — the stock `RF_Module:ESP32-WROOM-32` antenna keep-out is on
/// all four copper layers of a 4-layer board — so a single-layer-only `--layer`
/// would have been the wrong primitive.
fn keepout_layers(board: &Board, spec: &str) -> Vec<PcbLayerId> {
    let enabled = board.enabled_layers().cu_stack();
    let s = spec.trim();
    if s.eq_ignore_ascii_case("all") || s == "*" {
        return enabled;
    }
    let mut out: Vec<PcbLayerId> = Vec::new();
    for name in s.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let l = copper_layer(board, name);
        if !out.contains(&l) {
            out.push(l);
        }
    }
    if out.is_empty() {
        die("zone --keepout: --layer wants one or more copper layers, or `all`");
    }
    out
}

/// The outline the three shape flags describe, shared by the pour and keepout
/// paths. Returns `(vertices IU, is_polygon)`.
fn resolve_outline(
    board: &Board,
    what: &str,
    full_board: bool,
    area: Option<Rect>,
    points: Option<&str>,
) -> (Vec<Vector2I>, bool) {
    let given = [full_board, area.is_some(), points.is_some()].iter().filter(|b| **b).count();
    if given > 1 {
        die(&format!(
            "{what}: give exactly ONE of --full-board, --area x0,y0,x1,y1 or --points \"x,y;x,y;...\""
        ));
    }
    match (full_board, area, points) {
        (true, _, _) => (rect_outline_iu(&board_edge_bbox(board)), false),
        (false, Some(r), _) => {
            let r = r.normalized();
            if r.width() <= 0.0 || r.height() <= 0.0 {
                die(&format!(
                    "{what}: --area {},{},{},{} has zero width or height",
                    r.x0, r.y0, r.x1, r.y1
                ));
            }
            (rect_outline_iu(&r), false)
        }
        (false, None, Some(spec)) => {
            let pts = parse_points(spec).unwrap_or_else(|e| die(&format!("{what}: {e}")));
            (validate_polygon(&pts).unwrap_or_else(|e| die(&format!("{what}: {e}"))), true)
        }
        (false, None, None) => {
            die(&format!("{what} needs --full-board, --area x0,y0,x1,y1 or --points \"x,y;x,y;...\""))
        }
    }
}

// ---------------------------------------------------------------------------
// Zone indices move when the file is re-sorted  [R4 tier-4]
// ---------------------------------------------------------------------------
//
// The index `zones` prints (and `zone --index` takes) is the zone's position in
// the FILE, and the writer sorts board zones by layer set then UUID
// (`cmp::sorted_board_zones`). So adding or removing one zone can RENUMBER the
// others: two `zone --full-board` adds (B.Cu then F.Cu) both reported
// `index: 0`, correctly, and `zones` then listed them as 0 and 1 — a stored
// index from the first add silently named the wrong zone. `silk --index`
// already warns about the same hazard; `zone` did not.

/// File-order position of every zone, keyed by UUID.
fn file_indices(zones: &[Zone]) -> std::collections::HashMap<kicad_core::kiid::Kiid, usize> {
    kicad_pcb::pcb_io_kicad_sexpr::cmp::sorted_board_zones(zones)
        .iter()
        .enumerate()
        .map(|(i, z)| (z.item.uuid, i))
        .collect()
}

/// A short label for a zone that is not (or no longer) in a board slot.
fn zone_brief(board: &Board, z: &Zone) -> String {
    let layers: Vec<String> =
        z.layer_set.cu_stack().into_iter().filter(|&l| z.layer_set.test(l)).map(Lset::name).collect();
    let net = if z.is_rule_area {
        "keepout".to_string()
    } else if z.connected.net_code > 0 {
        format!("net={}", crate::netindex::NetIndex::build(board).code_name(z.connected.net_code))
    } else {
        "net=<none>".to_string()
    };
    format!("{net} layers={}", layers.join(","))
}

/// Existing zones whose FILE index moved because of this write, as
/// `(label, old_index, new_index)`.
fn index_shifts(board: &Board, before: &[Zone], after: &[Zone]) -> Vec<(String, usize, usize)> {
    let (b, a) = (file_indices(before), file_indices(after));
    let mut out: Vec<(String, usize, usize)> = Vec::new();
    for z in before {
        if let (Some(&ob), Some(&na)) = (b.get(&z.item.uuid), a.get(&z.item.uuid)) {
            if ob != na {
                out.push((zone_brief(board, z), ob, na));
            }
        }
    }
    out.sort_by_key(|s| s.1);
    out
}

/// stderr NOTE + JSON rows for the zones this write renumbered.
fn report_index_shifts(shifts: &[(String, usize, usize)], board_path: &str) -> Vec<serde_json::Value> {
    if !shifts.is_empty() {
        let moved: Vec<String> =
            shifts.iter().map(|(l, o, n)| format!("#{o} ({l}) is now #{n}")).collect();
        eprintln!(
            "zone: NOTE — a zone's index is its position in the RE-SORTED file, so this write \
             renumbered {} existing zone(s): {}. An index you stored earlier may now name a \
             DIFFERENT zone — re-run `pcbr zones --board {board_path}` before any \
             `zone --index N --remove/--set-priority`.",
            shifts.len(),
            moved.join("; ")
        );
    }
    shifts
        .iter()
        .map(|(l, o, n)| json!({ "zone": l, "was_index": o, "now_index": n }))
        .collect()
}

/// Arguments of `zone --keepout` (create a rule area).
pub struct ZoneKeepout<'a> {
    pub board_path: &'a str,
    /// Comma list of copper layers, or `all`.
    pub layer_spec: &'a str,
    pub full_board: bool,
    pub area: Option<Rect>,
    pub points: Option<&'a str>,
    /// Raw `--forbid a,b,c`; `None` = the `Forbids::default_set()` default.
    pub forbid: Option<&'a str>,
    pub name: Option<&'a str>,
    pub out: Option<&'a str>,
    pub as_json: bool,
}

/// `zone --board B --keepout --layer L[,L…]|all (--full-board | --area … |
/// --points …) [--forbid tracks,vias,pads,copperpour,footprints] [--name S]`
///
/// Adds a RULE AREA (KiCad's keepout): no net, no fill, and the DRC engine
/// refuses copper of the forbidden classes inside it. `via` refuses outright
/// (`refused_rules` / `items_not_allowed`), the PNS router routes around it,
/// the zone filler keeps pours out of it when `copperpour` is forbidden, and
/// `locate --region … --grid P` marks its cells `K`. [R4-05]
pub fn zone_keepout(cmd: ZoneKeepout) {
    let ZoneKeepout { board_path, layer_spec, full_board, area, points, forbid, name, out, as_json } =
        cmd;
    let mut board = load(board_path);
    let layers = keepout_layers(&board, layer_spec);
    let forbids = match forbid {
        Some(s) => parse_forbid(s).unwrap_or_else(|e| die(&format!("zone --keepout: {e}"))),
        None => Forbids::default_set(),
    };
    let (outline_iu, is_polygon) = resolve_outline(&board, "zone --keepout", full_board, area, points);
    let rect = outline_rect(&outline_iu);
    let new_poly = poly_of(&outline_iu);
    let new_area = new_poly.area() / 1.0e12;

    let before = board.zones.clone();

    let mut z = Zone {
        is_rule_area: true,
        layer_set: Lset::from_layers(&layers),
        do_not_allow_tracks: forbids.tracks,
        do_not_allow_vias: forbids.vias,
        do_not_allow_pads: forbids.pads,
        do_not_allow_zone_fills: forbids.copperpour,
        do_not_allow_footprints: forbids.footprints,
        zone_name: name.unwrap_or_default().to_string(),
        ..Zone::default()
    };
    // A rule area carries no net (`format_zone` writes net 0 / "" for one).
    z.connected.net_code = 0;
    z.item.layer = layers[0];
    let mut chain = ShapeLineChain::new();
    for p in &outline_iu {
        chain.append(*p);
    }
    chain.set_closed(true);
    z.poly.add_outline(&chain);
    let new_uuid = z.item.uuid;
    board.zones.push(z);

    let shifts = index_shifts(&board, &before, &board.zones);

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| {
        state_tag::mint(board_path, "keepout", &format!("layers={} forbids={}", layers.len(), forbids.names().join("+")))
    });

    let file_order = kicad_pcb::pcb_io_kicad_sexpr::cmp::sorted_board_zones(&board.zones);
    let new_index =
        file_order.iter().position(|z| z.item.uuid == new_uuid).unwrap_or(usize::MAX);
    let shift_rows = report_index_shifts(&shifts, board_path);

    let layer_names: Vec<String> = layers.iter().map(|l| board.layer_name(*l)).collect();
    let forbid_names = forbids.names();

    if as_json {
        let mut doc = json!({
            "kind": "keepout",
            "rule_area": true,
            "index": new_index,
            "name": name.unwrap_or_default(),
            "layers": layer_names,
            "forbids": forbid_names,
            "outline": if is_polygon { "polygon" } else { "rect" },
            "area_mm": [rect.x0, rect.y0, rect.x1, rect.y1],
            "outline_area_mm2": (new_area * 1000.0).round() / 1000.0,
            "zones_total": board.zones.len(),
            "index_shifts": shift_rows,
            "out": dest,
        });
        if is_polygon {
            doc["points_mm"] = json!(outline_iu
                .iter()
                .map(|p| [crate::load::iu_mm(p.x), crate::load::iu_mm(p.y)])
                .collect::<Vec<_>>());
        }
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let shape = if is_polygon {
            format!("a {}-vertex polygon (bbox ({:.2},{:.2})-({:.2},{:.2}) mm)", outline_iu.len(), rect.x0, rect.y0, rect.x1, rect.y1)
        } else {
            format!("({:.2},{:.2})-({:.2},{:.2}) mm", rect.x0, rect.y0, rect.x1, rect.y1)
        };
        println!(
            "zone: added KEEPOUT (rule area) #{new_index} on {} over {shape}, \
             forbidding {}. It carries no net and is never filled; `route`/`autoroute` \
             route around it, `via` refuses inside it, `drc` reports items_not_allowed for \
             copper that gets in, and `pcbr locate --region … --grid P` marks its cells `K`. \
             {}wrote {dest}",
            layer_names.join(","),
            forbid_names.join(", "),
            if forbids.copperpour { "Run `pcbr fill` to re-pour around it. " } else { "" },
        );
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

/// Arguments of the ADD form of `zone`.
pub struct ZoneAdd<'a> {
    pub board_path: &'a str,
    pub net_spec: &'a str,
    pub layer_name: &'a str,
    pub full_board: bool,
    pub area: Option<Rect>,
    /// Raw `--points "x,y;x,y;..."` (mm).
    pub points: Option<&'a str>,
    pub priority: Option<u32>,
    pub out: Option<&'a str>,
    pub as_json: bool,
}

/// `zone --board B --net NAME --layer <copper layer> (--full-board | --area …
/// | --points …) [--priority N]`.
pub fn zone(cmd: ZoneAdd) {
    let ZoneAdd { board_path, net_spec, layer_name, full_board, area, points, priority, out, as_json } = cmd;
    let mut board = load(board_path);
    // The shared net index: resolve `--net` and look up the name. [review A4]
    let index = crate::netindex::NetIndex::build(&board);
    let net_code = index.resolve(net_spec);
    let layer = copper_layer(&board, layer_name);

    let given = [full_board, area.is_some(), points.is_some()].iter().filter(|b| **b).count();
    if given > 1 {
        die("zone: give exactly ONE of --full-board, --area x0,y0,x1,y1 or --points \"x,y;x,y;...\"");
    }
    let (outline_iu, is_polygon) = match (full_board, area, points) {
        (true, _, _) => (rect_outline_iu(&board_edge_bbox(&board)), false),
        (false, Some(r), _) => {
            let r = r.normalized();
            if r.width() <= 0.0 || r.height() <= 0.0 {
                die(&format!(
                    "zone: --area {},{},{},{} has zero width or height",
                    r.x0, r.y0, r.x1, r.y1
                ));
            }
            (rect_outline_iu(&r), false)
        }
        (false, None, Some(spec)) => {
            let pts = parse_points(spec).unwrap_or_else(|e| die(&format!("zone: {e}")));
            (validate_polygon(&pts).unwrap_or_else(|e| die(&format!("zone: {e}"))), true)
        }
        (false, None, None) => {
            die("zone needs --full-board, --area x0,y0,x1,y1 or --points \"x,y;x,y;...\"")
        }
    };
    let rect = outline_rect(&outline_iu);
    let new_poly = poly_of(&outline_iu);
    let new_area = new_poly.area() / 1.0e12;

    let net_name = index.code_name(net_code);

    let (mut prio, mut prio_auto, clash) = choose_priority(&board, net_code, layer, &rect, priority);
    if !clash.is_empty() {
        eprintln!(
            "zone: WARNING — --priority {prio} equals the priority of {} same-net {layer_name} \
             zone(s) this area touches or overlaps; `drc` will report zones_intersect \
             (same-net touching zones must have distinct priorities). Pick a different --priority.",
            clash.len()
        );
    }

    // R3-41: a different-net zone this outline overlaps at the SAME priority is
    // a UUID coin flip at fill time. Without --priority, resolve it when the
    // intent is unambiguous: the new zone is SMALLER than every zone it ties
    // with (an island drawn inside a larger pour — letting the pour win would
    // erase it entirely), so it is raised above them. Otherwise (an explicit
    // --priority, or a new pour LARGER than the zone it ties with) nothing is
    // changed and the tie is reported with the exact command that settles it.
    let others = other_net_overlaps(&board, net_code, layer, &new_poly);
    let mut prio_reason: Option<String> = prio_auto.then(|| "touches a same-net zone on this layer".to_string());
    let ties_at = |p: u32| -> Vec<&(usize, u32, f64)> { others.iter().filter(|o| o.1 == p).collect() };
    let first_ties = ties_at(prio);
    if priority.is_none() && !first_ties.is_empty() && first_ties.iter().all(|o| new_area < o.2) {
        let tied: Vec<String> = first_ties
            .iter()
            .map(|o| format!("#{} {}", o.0, index.code_name(board.zones[o.0].connected.net_code)))
            .collect();
        let same_net_prios: Vec<u32> = board
            .zones
            .iter()
            .filter(|z| !z.is_rule_area && z.connected.net_code == net_code && z.layer_set.test(layer))
            .filter(|z| zone_rect(z).map(|r| rects_touch(&r, &rect)).unwrap_or(false))
            .map(|z| z.priority)
            .collect();
        // Lowest priority above the tie that collides with nothing it touches.
        let mut p = prio + 1;
        while others.iter().any(|o| o.1 == p) || same_net_prios.contains(&p) {
            p += 1;
        }
        prio = p;
        prio_auto = true;
        prio_reason = Some(format!(
            "raised above the larger different-net zone(s) it overlaps at priority {} ({}), \
             so this smaller pour owns its outline instead of losing it to a UUID tie-break",
            first_ties[0].1,
            tied.join(", ")
        ));
    }

    let mut z = build_zone(&board, net_code, layer, &outline_iu);
    z.priority = prio;
    let new_uuid = z.item.uuid;

    // Any tie left after the choice above is reported, naming today's winner.
    let ties: Vec<PriorityTie> = ties_at(prio)
        .into_iter()
        .map(|o| {
            let other = &board.zones[o.0];
            PriorityTie {
                uuid: other.item.uuid,
                net_name: index.code_name(other.connected.net_code),
                priority: o.1,
                area_mm2: o.2,
                new_wins: new_uuid > other.item.uuid,
            }
        })
        .collect();
    // [R4 tier-4] the file order BEFORE this add, so a renumbering can be named.
    let before = board.zones.clone();
    board.zones.push(z);
    let shifts = index_shifts(&board, &before, &board.zones);

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place
        .then(|| state_tag::mint(board_path, "zone", &format!("net={net_name} layer={layer_name}")));

    // Zone indices as `pcbr zones` / `zone --index` see them: the FILE order,
    // which the writer sorts (`sorted_board_zones`: layer set, then UUID), not
    // the in-memory push order.
    let file_order = kicad_pcb::pcb_io_kicad_sexpr::cmp::sorted_board_zones(&board.zones);
    let file_index = |u: kicad_core::kiid::Kiid| file_order.iter().position(|z| z.item.uuid == u).unwrap_or(usize::MAX);
    let new_index = file_index(new_uuid);
    let shift_rows = report_index_shifts(&shifts, board_path);

    // Any tie left after the priority choice is reported, naming today's winner.
    for t in &ties {
        let ti = file_index(t.uuid);
        let (winner, loser) = if t.new_wins {
            (format!("the new {net_name} zone #{new_index}"), format!("{} zone #{ti}", t.net_name))
        } else {
            (format!("{} zone #{ti}", t.net_name), format!("the new {net_name} zone #{new_index}"))
        };
        eprintln!(
            "zone: WARNING — this {net_name} {layer_name} pour overlaps {} zone #{ti} at the SAME \
             priority {}. Where two different-net pours overlap at equal priority the filler \
             decides by comparing their random UUIDs: today {winner} takes the overlap and \
             {loser} loses it (DRC does not flag this). Settle it explicitly by giving the pour \
             that must win a higher priority: \
             `pcbr zone --board {board_path} --index {new_index} --set-priority {}` for the new \
             {net_name} pour, or `--index {ti} --set-priority {}` for {}.",
            t.net_name,
            t.priority,
            t.priority + 1,
            t.priority + 1,
            t.net_name,
        );
    }

    if as_json {
        let mut doc = json!({
            "net": net_code,
            "net_name": net_name,
            "layer": layer_name,
            "index": new_index,
            "outline": if is_polygon { "polygon" } else { "rect" },
            "area_mm": [rect.x0, rect.y0, rect.x1, rect.y1],
            "outline_area_mm2": (new_area * 1000.0).round() / 1000.0,
            "priority": prio,
            "priority_auto": prio_auto,
            "priority_reason": prio_reason,
            "priority_ties": ties.iter().map(|t| json!({
                "index": file_index(t.uuid),
                "net": t.net_name,
                "priority": t.priority,
                "area_mm2": (t.area_mm2 * 1000.0).round() / 1000.0,
                "winner_by_uuid": if t.new_wins { "new" } else { "existing" },
            })).collect::<Vec<_>>(),
            "zones_total": board.zones.len(),
            "index_shifts": shift_rows,
            "out": dest,
        });
        if is_polygon {
            doc["points_mm"] = json!(outline_iu
                .iter()
                .map(|p| [crate::load::iu_mm(p.x), crate::load::iu_mm(p.y)])
                .collect::<Vec<_>>());
        }
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let shape = if is_polygon {
            format!("a {}-vertex polygon (bbox ({:.2},{:.2})-({:.2},{:.2}) mm)", outline_iu.len(), rect.x0, rect.y0, rect.x1, rect.y1)
        } else {
            format!("({:.2},{:.2})-({:.2},{:.2}) mm", rect.x0, rect.y0, rect.x1, rect.y1)
        };
        println!(
            "zone: added {layer_name} pour #{new_index} on net {net_code} [{net_name}] \
             over {shape}, priority {prio}{}; run `pcbr fill` to pour copper — once filled, the pour \
             itself connects the {net_name} pads it reaches (status/ratsnest count them routed). wrote {dest}",
            prio_reason.as_deref().map(|r| format!(" (auto: {r})")).unwrap_or_default(),
        );
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

// ---------------------------------------------------------------------------
// zone --remove / --set-priority  [H1.4]
//
// `zone` could only ADD. An agent whose obsolete +5V zone sat at priority 0 and
// lost its outline to the GND pour had no way to delete it (it stayed in the
// file as dead data, filling empty) and no way to raise its priority, so they
// added a priority-6 DUPLICATE instead. Both are now edits, selected either by
// `--index N` (the index `zones` prints) or, when it is unambiguous, by
// `--net`/`--layer`.
// ---------------------------------------------------------------------------

/// A human label for one zone, for the selector's error messages.
fn zone_label(board: &Board, i: usize) -> String {
    let z = &board.zones[i];
    let idx = crate::netindex::NetIndex::build(board);
    let net = if z.connected.net_code > 0 {
        idx.code_name(z.connected.net_code)
    } else {
        "<no net>".to_string()
    };
    let layers: Vec<String> = z
        .layer_set
        .cu_stack()
        .into_iter()
        .filter(|&l| z.layer_set.test(l))
        .map(Lset::name)
        .collect();
    format!(
        "#{i} net={net} layers={} priority={}",
        layers.join(","),
        z.priority
    )
}

/// Resolve the zone an edit names: `--index N`, else the unique zone matching
/// `--net` and/or `--layer`. Ambiguity is an error naming every candidate — a
/// delete must never guess.
fn select_zone(
    board: &Board,
    index: Option<usize>,
    net_spec: Option<&str>,
    layer_name: Option<&str>,
) -> usize {
    if let Some(i) = index {
        if i >= board.zones.len() {
            // [R4-05] `zones` also lists FOOTPRINT-owned zones (an antenna
            // keep-out that ships inside the module's footprint), numbered after
            // the board's own. Those are part of the footprint, not the board, so
            // `zone --index` cannot edit them — say which one was named instead
            // of only quoting the board range.
            let fp_zones: Vec<(usize, String)> = board
                .footprints
                .iter()
                .flat_map(|fp| fp.zones.iter().map(|_| fp.reference().to_string()))
                .enumerate()
                .map(|(k, r)| (board.zones.len() + k, r))
                .collect();
            if let Some((_, owner)) = fp_zones.iter().find(|(k, _)| *k == i) {
                die(&format!(
                    "zone --index {i} is a zone OWNED BY FOOTPRINT {owner}, not a board zone: it \
                     travels with the part and cannot be edited or removed with `zone --index` \
                     (move or swap the footprint instead). The board's own zones are 0..{}.",
                    board.zones.len().saturating_sub(1)
                ));
            }
            die(&format!(
                "zone --index {i}: the board has {} own zone(s) (0..{}){}; \
                 `pcbr zones --board B` lists them",
                board.zones.len(),
                board.zones.len().saturating_sub(1),
                if fp_zones.is_empty() {
                    String::new()
                } else {
                    format!(
                        " plus {} footprint-owned zone(s) ({}..{}) that `zone` cannot edit",
                        fp_zones.len(),
                        board.zones.len(),
                        board.zones.len() + fp_zones.len() - 1
                    )
                }
            ));
        }
        return i;
    }
    if net_spec.is_none() && layer_name.is_none() {
        die("zone --remove / --set-priority needs --index N (see `pcbr zones`) or --net/--layer");
    }
    let want_code = net_spec.map(|n| crate::netindex::NetIndex::build(board).resolve(n));
    let want_layer = layer_name.map(|n| copper_layer(board, n));
    let hits: Vec<usize> = (0..board.zones.len())
        .filter(|&i| {
            let z = &board.zones[i];
            want_code.map(|c| z.connected.net_code == c).unwrap_or(true)
                && want_layer.map(|l| z.layer_set.test(l)).unwrap_or(true)
        })
        .collect();
    match hits.len() {
        0 => die("zone: no zone matches that --net/--layer selector (`pcbr zones --board B` lists them)"),
        1 => hits[0],
        _ => die(&format!(
            "zone: that --net/--layer selector matches {} zones — name one with --index:\n  {}",
            hits.len(),
            hits.iter()
                .map(|&i| zone_label(board, i))
                .collect::<Vec<_>>()
                .join("\n  ")
        )),
    }
}

/// Arguments of the EDIT forms of `zone` (`--remove` / `--set-priority`).
pub struct ZoneEdit<'a> {
    pub board_path: &'a str,
    pub index: Option<usize>,
    pub net_spec: Option<&'a str>,
    pub layer_name: Option<&'a str>,
    pub remove: bool,
    pub set_priority: Option<u32>,
    pub out: Option<&'a str>,
    pub as_json: bool,
}

/// `zone --remove` / `zone --set-priority N`: delete a zone, or change an
/// existing zone's fill priority, WITHOUT re-creating it. [H1.4]
pub fn zone_edit(cmd: ZoneEdit) {
    let ZoneEdit { board_path, index, net_spec, layer_name, remove, set_priority, out, as_json } = cmd;
    let mut board = load(board_path);
    if board.zones.is_empty() {
        // [R4-05] `zones` lists footprint-owned zones too, so "no zones" would
        // contradict what the caller just read. Say which kind is missing.
        let fp_zones: usize = board.footprints.iter().map(|fp| fp.zones.len()).sum();
        if fp_zones > 0 {
            die(&format!(
                "zone: the board has no zones of its OWN to edit — the {fp_zones} zone(s) \
                 `pcbr zones` lists are owned by footprints (`owner: REF`) and travel with \
                 those parts; `zone` cannot edit or remove one"
            ));
        }
        die("zone: the board has no zones to edit");
    }
    let i = select_zone(&board, index, net_spec, layer_name);
    let label = zone_label(&board, i);
    let was_filled = board.zones[i].is_filled;
    // [R4 tier-4] a removal renumbers every zone after it in the file.
    let before = board.zones.clone();

    let (verb, detail) = if remove {
        board.zones.remove(i);
        ("removed", String::new())
    } else {
        let p = set_priority.expect("zone_edit called with neither --remove nor --set-priority");
        let was = board.zones[i].priority;
        board.zones[i].priority = p;
        // A priority change invalidates the stored fill: what each zone owns
        // where they overlap is decided at FILL time.
        board.zones[i].is_filled = false;
        board.zones[i].filled_polys_list.clear();
        ("priority", format!(" {was} -> {p}"))
    };
    let shifts = index_shifts(&board, &before, &board.zones);

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| {
        state_tag::mint(
            board_path,
            if remove { "zone-remove" } else { "zone-priority" },
            &format!("zone={label}"),
        )
    });
    let shift_rows = report_index_shifts(&shifts, board_path);

    if as_json {
        let mut doc = json!({
            "action": if remove { "remove" } else { "set-priority" },
            "index": i,
            "zone": label,
            "priority": set_priority,
            "zones_total": board.zones.len(),
            "refill_needed": remove || was_filled,
            "index_shifts": shift_rows,
            "out": dest,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        if remove {
            println!("zone: {verb} zone {label}; {} zone(s) left. Run `pcbr fill` to re-pour. wrote {dest}", board.zones.len());
        } else {
            println!("zone: {verb}{detail} on zone {label} (fill cleared). Run `pcbr fill` to re-pour. wrote {dest}");
        }
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

// ---------------------------------------------------------------------------
// Zone-connections DRC input builder (host side of the Tier B
// `zone_connections` / STARVED_THERMAL provider)
// ---------------------------------------------------------------------------
//
// `kicad-drc` cannot depend on `kicad-zone-filler` (it would form a cycle), so
// the host (here) builds the provider's `ZoneConnectionsInput`. This mirrors
// the `kicad-drc` test harness `collect_input`, but reads the board's STORED
// fills (no refill) — `run_all_drc` runs against stored fills (matching
// `kicad-cli pcb drc` without `--refill-zones`). The four resolver methods
// (`pad_flashes_layer`, `eval_zone_connection_for`, `eval_thermal_relief_gap_for`,
// `drc_item_for_uuid`) are read-only and valid without filling, so they come
// from a `ZoneRuleResolver` borrowing the board (the never-filled filler's
// resolution) rather than a `ZoneFiller`, which would need a mutable copy.

use kicad_connectivity::board_index::BoardItemRef;
use kicad_connectivity::{ConnectivityData, EXCLUDE_ZONES};
use kicad_drc::board_adapter::{prepare_drc, PreparedDrc};
use kicad_drc::drc_rule::{DrcConstraintType, Severity};
use kicad_drc::engine::DrcEngine;
use kicad_drc::providers::zone_connections::{
    ShapeSpoke, ThermalCandidate, TrackSpoke, ZoneConnectionsInput, ZoneLayerFill,
};
use kicad_eda::eda_shape::ShapeT;
use kicad_pcb::board::{BoardDrawingItem, TrackItem};
use kicad_pcb::padstack::PadShape;
use kicad_pcb::zones::ZoneConnection;
use kicad_zone_filler::convert_shapes::ErrorLoc;
use kicad_zone_filler::item_transforms::pad_transform_shape_to_polygon;
use kicad_zone_filler::ZoneRuleResolver;

/// `ARC_LOW_DEF` (0.02 mm) — the pad thermal-relief outline accuracy.
const ARC_LOW_DEF: i32 = 20_000;

/// Build the `ZoneConnectionsInput` for the board's STORED fills (no refill).
/// Returns `None` when there are no zones to test.
pub(crate) fn build_zone_connections_input(
    board: &Board,
    project: Option<&serde_json::Value>,
) -> Option<ZoneConnectionsInput> {
    if board.zones.is_empty() {
        return None;
    }

    let prepared = prepare_drc(board, project, crate::netclass::rules_text(project), true).ok()?;
    zone_connections_input_prepared(board, &prepared).map(|(input, _)| input)
}

/// Approximation slack of the thermal prefilter (IU). The pad's copper box and
/// its thermal outline come from the same `pad_transform_shape_to_polygon`
/// (`ERROR_OUTSIDE`, `ARC_LOW_DEF` = 0.02 mm), at clearance 0 and mid-gap: the
/// outline lies within mid-gap + one approximation error of the copper, so
/// 0.1 mm (five times that error) keeps the box test conservative.
const THERMAL_PREFILTER_SLACK: i64 = 100_000;

/// The largest `THERMAL_RELIEF_GAP` minimum any rule of `engine` carries —
/// together with the zone's own gap and the pad's local override it bounds
/// every gap `ZoneRuleResolver::eval_thermal_relief_gap_for` can resolve (pad
/// override, else the winning rule's min, else the zone default).
fn rule_thermal_gap_bound(engine: &DrcEngine) -> i64 {
    engine
        .rules()
        .iter()
        .flat_map(|rule| rule.constraints.iter())
        .filter(|c| c.constraint_type == DrcConstraintType::ThermalReliefGap)
        .map(|c| i64::from(c.value.min()))
        .max()
        .unwrap_or(0)
        .max(0)
}

/// An inclusive `(x0, y0, x1, y1)` box in IU, widened to i64.
type IBox = (i64, i64, i64, i64);

/// Inclusive `(x0, y0, x1, y1)` of a normalized box, widened to i64.
fn box_i64(b: &kicad_math::box2::Box2I) -> IBox {
    let mut b = *b;
    b.normalize();
    let (p, e) = (b.get_position(), b.get_end());
    (i64::from(p.x), i64::from(p.y), i64::from(e.x), i64::from(e.y))
}

/// The smallest box holding `a` and `b`.
fn box_union(a: IBox, b: IBox) -> IBox {
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}

/// The box of `pad`'s copper over all its copper layers, from the same
/// `pad_transform_shape_to_polygon` its thermal outline is built with (at
/// clearance 0). `None` (= do not prefilter the pad) when any layer yields no
/// polygon.
fn pad_copper_box(pad: &kicad_pcb::pad::Pad) -> Option<IBox> {
    let mut out: Option<IBox> = None;
    for layer in (pad.padstack.layer_set & Lset::all_cu()).iter() {
        let mut poly = ShapePolySet::new();
        pad_transform_shape_to_polygon(pad, layer, &mut poly, 0, ARC_LOW_DEF, ErrorLoc::Outside);
        if poly.outline_count() == 0 {
            return None;
        }
        let b = box_i64(&poly.bbox(0));
        out = Some(out.map_or(b, |o| box_union(o, b)));
    }
    out
}

/// [`build_zone_connections_input`] against an already-prepared DRC of the
/// same board and project (`prepare_drc(board, project, rules, true)`), with
/// the `(board zone index, layer)` each `input.fills` entry was copied from.
fn zone_connections_input_prepared(
    board: &Board,
    prepared: &PreparedDrc,
) -> Option<(ZoneConnectionsInput, Vec<(usize, PcbLayerId)>)> {
    if board.zones.is_empty() {
        return None;
    }

    // The filler's inheritance-aware read/resolve methods (`pad_flashes_layer` /
    // `eval_zone_connection_for` / `eval_thermal_relief_gap_for` /
    // `drc_item_for_uuid`), borrowed: the fill geometry comes from the board's
    // stored `filled_polys_list`, nothing is refilled.
    let rules = ZoneRuleResolver::new(board, &prepared.engine, &prepared.snapshot);
    let rule_gap_bound = rule_thermal_gap_bound(&prepared.engine);

    let mut conn = ConnectivityData::build(board);
    let islands = conn.fill_isolated_islands();
    kicad_drc::run_all::trace("zone_connections input: connectivity + isolated islands");

    let mut input = ZoneConnectionsInput::default();
    let mut fill_sources: Vec<(usize, PcbLayerId)> = Vec::new();
    let mut fill_index: std::collections::HashMap<(usize, i32), usize> =
        std::collections::HashMap::new();
    // Per-pad copper boxes for the bbox prefilter, built on first use.
    let mut prefiltered = 0usize;
    let mut pad_boxes: std::collections::HashMap<(usize, usize), Option<IBox>> =
        std::collections::HashMap::new();

    for (zi, zone) in board.zones.iter().enumerate() {
        // m_DRCCopperZones: copper zones, excluding rule areas and teardrops.
        if zone.is_rule_area || zone.is_teardrop_area() {
            continue;
        }
        if (zone.layer_set & Lset::all_cu()).is_empty() {
            continue;
        }

        let zone_netcode = zone.connected.net_code;
        let zone_uuid = zone.item.uuid.as_string();
        let zone_gap_bound = rule_gap_bound.max(i64::from(zone.thermal_relief_gap));
        // The zone's box for the bbox prefilter below: its outline box
        // (`ZONE::GetBoundingBox`) merged with every layer's fill box, which is
        // what the spoke count actually intersects. Layer-independent (as is
        // the pad box), so a pad is kept or dropped for ALL layers of a zone
        // together and the surviving candidates keep their relative order.
        let zone_box = zone
            .filled_polys_list
            .values()
            .filter(|fill| fill.outline_count() > 0)
            .fold(box_i64(&zone.poly.bbox(0)), |acc, fill| box_union(acc, box_i64(&fill.bbox(0))));

        let copper_layers: Vec<PcbLayerId> = zone
            .layer_set
            .iter()
            .filter(|l| Lset::all_cu().test(*l))
            .collect();

        for layer in copper_layers {
            let Some(fill) = zone.filled_polys_list.get(&layer) else { continue };
            if fill.outline_count() == 0 {
                continue;
            }

            for (f, footprint) in board.footprints.iter().enumerate() {
                for (p, pad) in footprint.pads.iter().enumerate() {
                    // Quick "connected" tests (net match + flash layer + bbox).
                    if pad.connected.net_code != zone_netcode || pad.connected.net_code <= 0 {
                        continue;
                    }
                    if !rules.pad_flashes_layer(f, p, layer) {
                        continue;
                    }

                    // NOTE(kicad parity): `testZoneLayer` skips a pad whose
                    // `GetBoundingBox()` misses `aZone->GetBoundingBox()` before
                    // any rule is evaluated. The port keeps that prefilter in a
                    // CONSERVATIVE form that only drops pads which can never be
                    // reported: spokes are counted only where the pad's thermal
                    // outline (its copper on `layer` grown by mid-gap = gap / 2,
                    // the polygon built below) crosses a fill outline, and a pad
                    // with no crossing is never reported. So the pad's copper box
                    // is grown by half the largest gap any resolution can give
                    // (pad override / rule / zone default) plus the approximation
                    // slack, and the pad is skipped only when that misses the
                    // zone + fill box. Unlike KiCad's bare box test this keeps a
                    // pad just outside the zone box whose thermal ring still
                    // reaches the fill, so the reported violations are exactly
                    // those of the unfiltered scan. (Net match and `FlashLayer`
                    // run first here: all three are rule-free, so their order
                    // does not matter.)
                    if let Some((px0, py0, px1, py1)) =
                        *pad_boxes.entry((f, p)).or_insert_with(|| pad_copper_box(pad))
                    {
                        let (zx0, zy0, zx1, zy1) = zone_box;
                        let pad_gap = pad
                            .padstack
                            .copper_layer(kicad_pcb::padstack::ALL_LAYERS)
                            .thermal_gap
                            .map_or(0, i64::from);
                        let reach = zone_gap_bound.max(pad_gap) / 2 + 1 + THERMAL_PREFILTER_SLACK;
                        if px0 - reach > zx1 || zx0 > px1 + reach || py0 - reach > zy1 || zy0 > py1 + reach {
                            prefiltered += 1;
                            continue;
                        }
                    }

                    // Resolve ZONE_CONNECTION (must be THERMAL).
                    if rules.eval_zone_connection_for(zi, f, p, layer) != ZoneConnection::Thermal {
                        continue;
                    }

                    // MIN_RESOLVED_SPOKES (rule-driven; engine resolution).
                    let pad_uuid = pad.item.uuid.as_string();
                    let pad_item = rules.drc_item_for_uuid(&pad_uuid);
                    let zone_item = rules.drc_item_for_uuid(&zone_uuid);
                    let min_constraint = prepared.engine.eval_rules(
                        DrcConstraintType::MinResolvedSpokes,
                        pad_item,
                        zone_item,
                        layer,
                    );
                    let min_count = min_constraint.value().min();
                    if min_constraint.severity() == Severity::Ignore || min_count <= 0 {
                        continue;
                    }

                    // THERMAL_RELIEF_GAP / 2 = mid_gap.
                    let mid_gap = rules.eval_thermal_relief_gap_for(zi, f, p, layer) / 2;

                    // Pad thermal-relief outline.
                    let mut pad_poly = ShapePolySet::new();
                    pad_transform_shape_to_polygon(
                        pad,
                        layer,
                        &mut pad_poly,
                        mid_gap,
                        ARC_LOW_DEF,
                        ErrorLoc::Outside,
                    );
                    if pad_poly.outline_count() == 0 {
                        continue;
                    }
                    let pad_outline = pad_poly.outline(0).clone();

                    // Custom-pad proxy spokes.
                    let mut custom_spokes = 0;
                    if pad.padstack.shape(layer) == PadShape::Custom {
                        for prim in &pad.padstack.copper_layer(layer).custom_shapes {
                            if prim.shape.proxy_item && prim.shape.shape == ShapeT::Segment {
                                custom_spokes += 1;
                            }
                        }
                    }

                    // Manual spokes from connected tracks / copper graphics.
                    let (track_spokes, shape_spokes) =
                        zc_manual_spokes(board, &mut conn, f, p, layer);

                    let fill_idx = *fill_index.entry((zi, layer.as_i32())).or_insert_with(|| {
                        let single = islands
                            .get(&(zi, layer))
                            .map(|i| i.single_connection_outlines.clone())
                            .unwrap_or_default();
                        input.fills.push(ZoneLayerFill {
                            fill: fill.clone(),
                            single_connection_outlines: single,
                        });
                        fill_sources.push((zi, layer));
                        input.fills.len() - 1
                    });

                    let violating_rule = if min_constraint.parent_rule.is_some() {
                        Some(min_constraint.parent_rule_name.clone())
                    } else {
                        None
                    };

                    input.candidates.push((
                        ThermalCandidate {
                            zone_uuid: zone_uuid.clone(),
                            pad_uuid,
                            layer,
                            layer_name: board.layer_name(layer),
                            pad_pos: pad.pos,
                            min_count,
                            constraint_name: min_constraint.name(),
                            violating_rule,
                            pad_outline,
                            custom_spokes,
                            track_spokes,
                            shape_spokes,
                        },
                        fill_idx,
                    ));
                }
            }
        }
    }

    kicad_drc::run_all::trace(&format!(
        "zone_connections input: {} candidate(s), {prefiltered} same-net pad/layer pair(s) skipped by the bbox prefilter",
        input.candidates.len()
    ));
    Some((input, fill_sources))
}

/// Manual spokes from connected tracks / copper graphics
/// (`connectivity->GetConnectedItems(pad, EXCLUDE_ZONES)`).
fn zc_manual_spokes(
    board: &Board,
    conn: &mut ConnectivityData,
    f: usize,
    p: usize,
    layer: PcbLayerId,
) -> (Vec<TrackSpoke>, Vec<ShapeSpoke>) {
    let pad_ref = BoardItemRef::Pad(f, p);
    let connected = conn.connected_items(pad_ref, EXCLUDE_ZONES);

    let mut tracks = Vec::new();
    let mut shapes = Vec::new();

    for item in connected {
        match item {
            BoardItemRef::Track(ti) | BoardItemRef::Arc(ti) => {
                if let Some(TrackItem::Track(t)) = board.tracks.get(ti) {
                    if t.item.layer == layer {
                        tracks.push(TrackSpoke { start: t.start, end: t.end });
                    }
                } else if let Some(TrackItem::Arc(a)) = board.tracks.get(ti) {
                    if a.track.item.layer == layer {
                        tracks.push(TrackSpoke { start: a.track.start, end: a.track.end });
                    }
                }
            }
            BoardItemRef::Via(ti) => {
                // KiCad's `GetConnectedTracks(pad)` returns vias too
                // (`PCB_VIA : public PCB_TRACK`, and the C++ connectivity walk
                // explicitly includes `PCB_VIA_T`), so the manual-spoke loop in
                // `testZoneLayer` counts a via at the pad centre as a thermal
                // spoke (its centre is inside the pad outline AND collides the
                // fill). A via has `start == end == centre`; gate it on the via
                // actually spanning the layer under test. Without this, board-
                // edge SMD GND pads whose ground stitch is a centred via (rather
                // than a zero-length F.Cu track, as in the 9.0 export) are
                // under-counted by one spoke and wrongly flagged starved_thermal.
                if let Some(TrackItem::Via(v)) = board.tracks.get(ti) {
                    if via_spans_layer(v, layer) {
                        tracks.push(TrackSpoke {
                            start: v.track.start,
                            end: v.track.end,
                        });
                    }
                }
            }
            BoardItemRef::Shape(di) => {
                if let Some(BoardDrawingItem::Shape(s)) = board.drawings.get(di) {
                    if s.item.layer == layer {
                        let pts = zc_shape_connection_points(s);
                        if !pts.is_empty() {
                            shapes.push(ShapeSpoke { connection_pts: pts });
                        }
                    }
                }
            }
            _ => {}
        }
    }

    (tracks, shapes)
}

/// Does a via's copper span include `layer`? Mirrors `PCB_VIA::GetLayerSet`
/// membership: a through via (F.Cu..B.Cu) spans every copper layer; a
/// blind/buried via spans the inclusive copper sub-range between its top and
/// bottom layers. Used to gate the via→thermal-spoke contribution to the layer
/// actually under test.
fn via_spans_layer(v: &kicad_pcb::pcb_track::PcbVia, layer: PcbLayerId) -> bool {
    let (top, bot) = v.layer_pair();
    let top = top.unwrap_or(PcbLayerId::FCu);
    let bot = bot.unwrap_or(PcbLayerId::BCu);

    // Through via: spans all copper.
    if top == PcbLayerId::FCu && bot == PcbLayerId::BCu {
        return Lset::all_cu().test(layer);
    }

    // Copper layer ordinal: F.Cu first, inner layers by id, B.Cu last.
    let ord = |l: PcbLayerId| -> i64 {
        if l == PcbLayerId::FCu {
            -1
        } else if l == PcbLayerId::BCu {
            i64::MAX
        } else {
            l.as_i32() as i64
        }
    };
    let (a, b) = (ord(top), ord(bot));
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let li = ord(layer);
    Lset::all_cu().test(layer) && li >= lo && li <= hi
}

/// Connection points of a copper graphic (`GetConnectionPoints`).
fn zc_shape_connection_points(shape: &kicad_pcb::pcb_shape::PcbShape) -> Vec<Vector2I> {
    let s = &shape.shape;
    match s.shape {
        ShapeT::Segment | ShapeT::Bezier => vec![s.start, s.end],
        ShapeT::Arc => vec![s.get_arc_mid(), s.start, s.end],
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// starved_thermal explanations  [R3-42]
// ---------------------------------------------------------------------------
//
// The `starved_thermal` DRC rule itself is the KiCad-parity provider in
// `kicad-drc` (`zone_connections.rs`) and is NOT changed here. This is a pcbr
// layer on top: re-run that same provider against the same host-built input,
// and for each violating pad explain WHICH sides got a spoke, what copper sits
// on the other sides (the usual reason a spoke could not be formed there), and
// which other pads share the exact same location (each pad carries its own
// zone-connection override, so each needs setting — `set-zone-connect` takes a
// comma list). The spoke sides / blockers are measured geometry, not the
// filler's own reasoning: they describe what is there, they don't replay why
// the filler removed a particular spoke.

/// Search radius (mm) around the pad outline for "what is in the way".
const BLOCKER_RADIUS_MM: f64 = 1.0;

/// One piece of copper (or edge) near a starved pad.
pub(crate) struct ThermalBlocker {
    pub what: String,
    pub net: String,
    pub gap_mm: f64,
    pub side: &'static str,
}

/// A `starved_thermal` violation with its pcbr-layer explanation.
pub(crate) struct ThermalDiag {
    pub pad: String,
    pub net: String,
    pub layer: String,
    pub x: f64,
    pub y: f64,
    /// The provider's own message (KiCad wording), unchanged.
    pub message: String,
    /// Sides of the pad where the fill reaches the pad (a spoke), measured.
    pub spoke_sides: Vec<&'static str>,
    /// Principal sides without a spoke.
    pub starved_sides: Vec<&'static str>,
    /// Different-net copper / board edge / pour edge near the pad, nearest first.
    pub blockers: Vec<ThermalBlocker>,
    /// Other pads at exactly this position (e.g. a USB-C A1/B12 pair).
    pub colocated: Vec<String>,
}

impl ThermalDiag {
    /// The pads the fix command should name: this pad + its co-located twins.
    pub fn fix_refs(&self) -> Vec<String> {
        let mut v = vec![self.pad.clone()];
        v.extend(self.colocated.iter().cloned());
        v
    }

    /// One-paragraph plain-text explanation (no leading indent).
    pub fn explain(&self, board_path: &str) -> String {
        let mut s = format!(
            "{} ({} on {} @ {:.3},{:.3}): spokes formed on side(s) [{}], none on [{}].",
            self.pad,
            self.net,
            self.layer,
            self.x,
            self.y,
            self.spoke_sides.join(", "),
            self.starved_sides.join(", ")
        );
        if self.blockers.is_empty() {
            s.push_str(&format!(
                " No other-net copper, board edge or pour edge within {BLOCKER_RADIUS_MM} mm — \
                 the spoke is likely lost to the zone's min width / thermal gap around a small pad."
            ));
        } else {
            let b: Vec<String> = self
                .blockers
                .iter()
                .map(|b| {
                    if b.net.is_empty() {
                        format!("{} {:.2} mm {}", b.what, b.gap_mm, b.side)
                    } else {
                        format!("{} [{}] {:.2} mm {}", b.what, b.net, b.gap_mm, b.side)
                    }
                })
                .collect();
            s.push_str(&format!(
                " Nearby (edge-to-edge): {} — the pour must keep its clearance from these, which \
                 leaves no room for a spoke on those sides.",
                b.join("; ")
            ));
        }
        if !self.colocated.is_empty() {
            s.push_str(&format!(
                " Pad(s) {} sit at the SAME location; each pad has its own zone-connection \
                 setting, so fix them together.",
                self.colocated.join(", ")
            ));
        }
        s.push_str(&format!(
            " Fix: `pcbr set-zone-connect --board {board_path} --ref {} --mode solid` then `pcbr fill`.",
            self.fix_refs().join(",")
        ));
        s
    }

    pub fn to_json(&self, board_path: &str) -> serde_json::Value {
        json!({
            "pad": self.pad,
            "net": self.net,
            "layer": self.layer,
            "at": [(self.x * 1000.0).round() / 1000.0, (self.y * 1000.0).round() / 1000.0],
            "message": self.message,
            "spoke_sides": self.spoke_sides,
            "starved_sides": self.starved_sides,
            "nearby": self.blockers.iter().map(|b| json!({
                "what": b.what,
                "net": b.net,
                "gap_mm": (b.gap_mm * 1000.0).round() / 1000.0,
                "side": b.side,
            })).collect::<Vec<_>>(),
            "colocated_pads": self.colocated,
            "fix": format!(
                "pcbr set-zone-connect --board {board_path} --ref {} --mode solid",
                self.fix_refs().join(",")
            ),
            "explanation": self.explain(board_path),
        })
    }
}

/// Board-frame side of direction `(dx, dy)` (y grows DOWN on a board).
fn side_of(dx: f64, dy: f64) -> &'static str {
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 { "right (+x)" } else { "left (-x)" }
    } else if dy >= 0.0 {
        "below (+y)"
    } else {
        "above (-y)"
    }
}

const SIDES: [&str; 4] = ["right (+x)", "below (+y)", "left (-x)", "above (-y)"];

/// Segments of a closed chain.
fn chain_segs(c: &ShapeLineChain) -> Vec<kicad_math::seg::Seg> {
    let pts = c.cpoints();
    let n = pts.len();
    (0..n).map(|i| kicad_math::seg::Seg::new(pts[i], pts[(i + 1) % n])).collect()
}

/// Nearest distance (IU) between two sets of segments, and the gap direction:
/// from the nearest point on `a` to the nearest point on `b` (perpendicular to
/// two parallel edges, which the direction to a corner would not be). Falls
/// back to `center -> b` when the shapes touch (zero-length gap vector).
fn segs_distance(
    a: &[kicad_math::seg::Seg],
    b: &[kicad_math::seg::Seg],
    center: Vector2I,
) -> (i64, (f64, f64)) {
    let mut best = (i64::MAX, (0.0, 0.0));
    for sa in a {
        for sb in b {
            let (pa, pb, d2) = sa.nearest_points(sb);
            let d = (d2 as f64).sqrt() as i64;
            if d < best.0 {
                let mut dir = ((pb.x - pa.x) as f64, (pb.y - pa.y) as f64);
                if dir == (0.0, 0.0) {
                    dir = ((pb.x - center.x) as f64, (pb.y - center.y) as f64);
                }
                best = (d, dir);
            }
        }
    }
    best
}

/// The spoke sides: walk the thermal-gap mid-line (`pad_outline`, the pad grown
/// by half the relief gap — exactly the chain the provider intersects with the
/// fill) and collect the runs of it that lie inside the fill.
fn spoke_sides(center: Vector2I, pad_outline: &ShapeLineChain, fill: &ShapePolySet) -> Vec<&'static str> {
    const STEP: f64 = 20_000.0; // 0.02 mm
    let pts = pad_outline.cpoints();
    let n = pts.len();
    let mut samples: Vec<(Vector2I, bool)> = Vec::new();
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let len = (((b.x - a.x) as f64).powi(2) + ((b.y - a.y) as f64).powi(2)).sqrt();
        let k = (len / STEP).ceil().max(1.0) as i32;
        for j in 0..k {
            let t = j as f64 / k as f64;
            let p = Vector2I::new(
                a.x + ((b.x - a.x) as f64 * t) as i32,
                a.y + ((b.y - a.y) as f64 * t) as i32,
            );
            samples.push((p, fill.collide_point(p, 0, None, None)));
        }
    }
    if samples.is_empty() || samples.iter().all(|s| s.1) {
        return Vec::new();
    }
    // Rotate so we start on an outside sample, then collect inside runs.
    let start = samples.iter().position(|s| !s.1).unwrap_or(0);
    samples.rotate_left(start);
    let mut sides: Vec<&'static str> = Vec::new();
    let mut run: Vec<Vector2I> = Vec::new();
    for (p, inside) in samples.iter().chain(std::iter::once(&(Vector2I::new(0, 0), false))) {
        if *inside {
            run.push(*p);
        } else if !run.is_empty() {
            let m = run[run.len() / 2];
            let side = side_of((m.x - center.x) as f64, (m.y - center.y) as f64);
            if !sides.contains(&side) {
                sides.push(side);
            }
            run.clear();
        }
    }
    sides
}

/// Run the (unchanged) `zone_connections` provider on the board's stored fills
/// and explain every `starved_thermal` it reports. Empty when there are no
/// zones, the check is set to ignore, or nothing is starved.
pub(crate) fn starved_thermal_diagnoses(
    board: &Board,
    project: Option<&serde_json::Value>,
) -> Vec<ThermalDiag> {
    use kicad_drc::drc_item::DrcCode;
    use kicad_drc::providers::zone_connections::ZoneConnectionsProvider;
    use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};

    // One preparation serves both the input build and the provider run (the
    // input build only reads the engine / snapshot; the run state is untouched).
    if board.zones.is_empty() {
        return Vec::new();
    }
    let Ok(prepared) = prepare_drc(board, project, crate::netclass::rules_text(project), true) else {
        return Vec::new();
    };
    let Some((input, fill_sources)) = zone_connections_input_prepared(board, &prepared) else {
        return Vec::new();
    };
    if prepared.state.borrow().resolve_severity(DrcCode::StarvedThermal, Severity::Undefined)
        == Severity::Ignore
    {
        return Vec::new();
    }
    let candidates = input.candidates.clone();
    // Each input fill is a copy of a board zone's stored fill; borrow those
    // instead of copying every fill a second time.
    let fills: Vec<&ShapePolySet> =
        fill_sources.iter().map(|(zi, layer)| &board.zones[*zi].filled_polys_list[layer]).collect();
    let mut sink = Vec::new();
    {
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
        ZoneConnectionsProvider::new(input).run(&mut ctx);
    }

    let index = crate::netindex::NetIndex::build(board);
    let net_name = |c: i32| if c > 0 { index.code_name(c) } else { "<no net>".to_string() };
    let pad_by_uuid: std::collections::HashMap<String, (usize, usize)> = board
        .footprints
        .iter()
        .enumerate()
        .flat_map(|(f, fp)| fp.pads.iter().enumerate().map(move |(p, pd)| (pd.item.uuid.as_string(), (f, p))))
        .collect();
    let edge = crate::geom::Rect::from_edge_cuts(board);
    let radius = mm_to_iu(BLOCKER_RADIUS_MM) as i64;

    let mut out = Vec::new();
    for item in sink.iter().filter(|i| i.code == DrcCode::StarvedThermal) {
        let (Some(zone_uuid), Some(pad_uuid)) = (item.ids.first(), item.ids.get(1)) else { continue };
        let Some(&(f, p)) = pad_by_uuid.get(pad_uuid) else { continue };
        let Some((cand, fi)) = candidates
            .iter()
            .find(|(c, _)| &c.pad_uuid == pad_uuid && &c.zone_uuid == zone_uuid)
        else {
            continue;
        };
        let layer = cand.layer;
        let fill = fills[*fi];
        let pad = &board.footprints[f].pads[p];
        let center = pad.pos;

        let sides = spoke_sides(center, &cand.pad_outline, fill);
        let starved: Vec<&'static str> = SIDES.iter().copied().filter(|s| !sides.contains(s)).collect();

        // The bare pad outline (no gap), for edge-to-edge gaps.
        let mut bare = ShapePolySet::new();
        pad_transform_shape_to_polygon(pad, layer, &mut bare, 0, ARC_LOW_DEF, ErrorLoc::Outside);
        if bare.outline_count() == 0 {
            continue;
        }
        let pad_segs = chain_segs(bare.outline(0));
        let mut blockers: Vec<ThermalBlocker> = Vec::new();
        let mut push = |what: String, net: String, d: i64, dir: (f64, f64)| {
            if d <= radius {
                blockers.push(ThermalBlocker {
                    what,
                    net,
                    gap_mm: d.max(0) as f64 / 1.0e6,
                    side: side_of(dir.0, dir.1),
                });
            }
        };
        let pad_name = |fp: &kicad_pcb::footprint::Footprint, num: &str| {
            if num.is_empty() {
                format!("{}.(unnumbered)", fp.reference())
            } else {
                format!("{}.{num}", fp.reference())
            }
        };
        // Other-net pads on this layer.
        for (f2, fp2) in board.footprints.iter().enumerate() {
            for (p2, pd2) in fp2.pads.iter().enumerate() {
                if (f2, p2) == (f, p)
                    || pd2.connected.net_code == pad.connected.net_code
                    || !pd2.padstack.layer_set.test(layer)
                {
                    continue;
                }
                let dx = (pd2.pos.x as i64 - center.x as i64).abs();
                let dy = (pd2.pos.y as i64 - center.y as i64).abs();
                if dx > 10 * radius || dy > 10 * radius {
                    continue;
                }
                let mut ps = ShapePolySet::new();
                pad_transform_shape_to_polygon(pd2, layer, &mut ps, 0, ARC_LOW_DEF, ErrorLoc::Outside);
                if ps.outline_count() == 0 {
                    continue;
                }
                let (d, at) = segs_distance(&pad_segs, &chain_segs(ps.outline(0)), center);
                push(
                    format!("pad {}", pad_name(fp2, &pd2.number)),
                    net_name(pd2.connected.net_code),
                    d,
                    at,
                );
            }
        }
        // Other-net tracks on this layer, vias spanning it.
        for t in &board.tracks {
            match t {
                TrackItem::Track(tr) if tr.item.layer == layer && tr.connected.net_code != pad.connected.net_code => {
                    let s = kicad_math::seg::Seg::new(tr.start, tr.end);
                    let (d, at) = segs_distance(&pad_segs, std::slice::from_ref(&s), center);
                    push("track".into(), net_name(tr.connected.net_code), d - tr.width as i64 / 2, at);
                }
                TrackItem::Via(v)
                    if v.track.connected.net_code != pad.connected.net_code && via_spans_layer(v, layer) =>
                {
                    let s = kicad_math::seg::Seg::new(v.track.start, v.track.start);
                    let (d, at) = segs_distance(&pad_segs, std::slice::from_ref(&s), center);
                    push("via".into(), net_name(v.track.connected.net_code), d - v.width(layer) as i64 / 2, at);
                }
                _ => {}
            }
        }
        // Board edge (Edge.Cuts bbox — approximate for a non-rectangular outline).
        if let Some(e) = edge {
            let bb = bare.bbox(0);
            let cands = [
                (mm_to_iu(e.x1) as i64 - bb.get_right() as i64, (1.0, 0.0)),
                (bb.get_left() as i64 - mm_to_iu(e.x0) as i64, (-1.0, 0.0)),
                (mm_to_iu(e.y1) as i64 - bb.get_bottom() as i64, (0.0, 1.0)),
                (bb.get_top() as i64 - mm_to_iu(e.y0) as i64, (0.0, -1.0)),
            ];
            for (d, at) in cands {
                push("board edge".into(), String::new(), d, at);
            }
        }
        // The pour's own outline.
        if let Some(z) = board.zones.iter().find(|z| &z.item.uuid.as_string() == zone_uuid) {
            if z.poly.outline_count() > 0 {
                let (d, at) = segs_distance(&pad_segs, &chain_segs(z.poly.outline(0)), center);
                push("pour outline edge".into(), String::new(), d, at);
            }
        }
        blockers.sort_by(|a, b| a.gap_mm.partial_cmp(&b.gap_mm).unwrap_or(std::cmp::Ordering::Equal));
        blockers.truncate(5);

        // Pads at exactly the same position (any net), e.g. USB-C A1/B12.
        let colocated: Vec<String> = board
            .footprints
            .iter()
            .enumerate()
            .flat_map(|(f2, fp2)| {
                fp2.pads
                    .iter()
                    .enumerate()
                    .filter(move |(p2, pd2)| {
                        (f2, *p2) != (f, p)
                            && (pd2.pos.x - center.x).abs() <= 1
                            && (pd2.pos.y - center.y).abs() <= 1
                    })
                    .map(move |(_, pd2)| pad_name(fp2, &pd2.number))
            })
            .collect();

        out.push(ThermalDiag {
            pad: pad_name(&board.footprints[f], &pad.number),
            net: net_name(pad.connected.net_code),
            layer: cand.layer_name.clone(),
            x: crate::load::iu_mm(center.x),
            y: crate::load::iu_mm(center.y),
            message: item.error_message.clone(),
            spoke_sides: sides,
            starved_sides: starved,
            blockers,
            colocated,
        });
    }
    out
}
