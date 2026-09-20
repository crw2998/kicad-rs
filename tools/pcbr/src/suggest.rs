//! `--suggest` — a cheap grid pathfinder that proposes routing WAYPOINTS (a
//! HINT, not a router). PNS does the real, DRC-correct routing; for a congested
//! connection it routes better when steered through an open corridor. This
//! module computes those waypoints with a bounded coarse-grid A* that avoids
//! existing copper, then hands the turning points back to `route()` as
//! waypoints. It is ONLY a hint: PNS may adjust it, and if no path is found the
//! caller degrades to a direct route.
//!
//! ## Why a grid (and why bounded)
//!
//! At fan-out scale a cheap-model agent mostly *accepts a suggested hint and
//! verifies* rather than reasoning a path from scratch, so the suggestion has to
//! be both genuinely competent and CHEAP. A coarse grid (default 0.25 mm cells,
//! capped at ~500×500) keeps the A* expansion bounded regardless of board size:
//! on a large board the cell size COARSENS so the grid still fits the cap. The
//! obstacle map is a deliberately cheap rasterisation (sample-and-inflate, not
//! exact geometry) — good enough to steer, never authoritative.
//!
//! ## Single-layer
//!
//! The grid is built for ONE routing layer. A cross-layer (via) route still
//! gets a single-layer hint on the source layer; PNS handles the via. This is a
//! hint, not a guarantee.

use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::PcbLayerId;

use crate::geom::Rect;
use crate::load::{find_pad, iu_mm, pad_pos};

// ---------------------------------------------------------------------------
// Tunables (all in mm except the cell cap). Bounded + cheap by construction.
// ---------------------------------------------------------------------------

/// Default grid cell size (mm). Coarsened upward on big boards (see `GRID_CAP`).
const CELL_MM: f64 = 0.25;
/// Hard cap on grid dimension per axis. The grid is at most CAP×CAP cells, so
/// the A* frontier is bounded no matter the board size.
const GRID_CAP: usize = 500;
/// Margin (mm) added around the board bbox so the search has room at the edges.
const MARGIN_MM: f64 = 1.0;
/// Default clearance (mm) baked into obstacle inflation — a hint-grade stand-in
/// for the real DRC clearance (PNS enforces the true rule).
const CLEARANCE_MM: f64 = 0.2;
/// The width (mm) we assume for our own track when inflating obstacles.
const OUR_WIDTH_MM: f64 = 0.25;

// ---------------------------------------------------------------------------
// Grid
// ---------------------------------------------------------------------------

/// A coarse occupancy grid over a board region. `(0,0)` is the cell whose
/// lower-left corner is `(origin_x, origin_y)` mm; cell centres are the points
/// we emit as waypoints. `blocked[y*w + x]` is true where copper (inflated by
/// clearance) forbids our track.
struct Grid {
    origin_x: f64,
    origin_y: f64,
    cell: f64,
    w: usize,
    h: usize,
    blocked: Vec<bool>,
}

impl Grid {
    /// Cell index of a point (mm), clamped into the grid.
    fn cell_of(&self, x: f64, y: f64) -> (usize, usize) {
        let cx = ((x - self.origin_x) / self.cell).floor() as isize;
        let cy = ((y - self.origin_y) / self.cell).floor() as isize;
        (
            cx.clamp(0, self.w as isize - 1) as usize,
            cy.clamp(0, self.h as isize - 1) as usize,
        )
    }

    /// Centre point (mm) of a cell.
    fn center_of(&self, cx: usize, cy: usize) -> (f64, f64) {
        (
            self.origin_x + (cx as f64 + 0.5) * self.cell,
            self.origin_y + (cy as f64 + 0.5) * self.cell,
        )
    }

    fn idx(&self, cx: usize, cy: usize) -> usize {
        cy * self.w + cx
    }

    fn is_blocked(&self, cx: usize, cy: usize) -> bool {
        self.blocked[self.idx(cx, cy)]
    }

    /// Block every cell whose centre is within `r` mm of the segment p0→p1.
    /// Cheap rasterisation: walk the segment at ~half-cell steps and stamp a
    /// disc of radius `r` at each sample. Not exact — it is a hint.
    fn block_segment(&mut self, p0: (f64, f64), p1: (f64, f64), r: f64) {
        let dx = p1.0 - p0.0;
        let dy = p1.1 - p0.1;
        let len = (dx * dx + dy * dy).sqrt();
        let steps = ((len / (self.cell * 0.5)).ceil() as usize).max(1);
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let px = p0.0 + dx * t;
            let py = p0.1 + dy * t;
            self.block_disc(px, py, r);
        }
    }

    /// Block every cell whose centre lies within `r` mm of `(px,py)`.
    fn block_disc(&mut self, px: f64, py: f64, r: f64) {
        let (lo_x, lo_y) = self.cell_of(px - r, py - r);
        let (hi_x, hi_y) = self.cell_of(px + r, py + r);
        let r2 = r * r;
        for cy in lo_y..=hi_y {
            for cx in lo_x..=hi_x {
                let (mx, my) = self.center_of(cx, cy);
                let d2 = (mx - px) * (mx - px) + (my - py) * (my - py);
                if d2 <= r2 {
                    let i = self.idx(cx, cy);
                    self.blocked[i] = true;
                }
            }
        }
    }

    /// Block the axis-aligned box `[x0,x1]×[y0,y1]` mm (inflated separately by
    /// the caller). Used for pad copper.
    fn block_box(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        let (lo_x, lo_y) = self.cell_of(x0, y0);
        let (hi_x, hi_y) = self.cell_of(x1, y1);
        for cy in lo_y..=hi_y {
            for cx in lo_x..=hi_x {
                let i = self.idx(cx, cy);
                self.blocked[i] = true;
            }
        }
    }

    /// Force a cell walkable (start/goal sit on/next to their own pads, which we
    /// must never treat as blocked).
    fn clear_cell(&mut self, cx: usize, cy: usize) {
        let i = self.idx(cx, cy);
        self.blocked[i] = false;
    }
}

// ---------------------------------------------------------------------------
// Search region (mm) — the shared `geom::Rect` (Edge.Cuts, else pad+track).
// ---------------------------------------------------------------------------

/// The search region (mm): the Edge.Cuts outline if present, else the pad+track
/// extent. A small margin is always added. The shared `Rect::from_edge_cuts`
/// supplies the outline (handling every Edge.Cuts shape, including `Poly`); the
/// pad+track fallback below keeps the half-extent pad bound the search wants.
/// [review A1, A2]
fn region_bbox(board: &Board) -> Rect {
    let mut b = Rect::from_edge_cuts(board).unwrap_or_else(|| {
        // Fall back to the pad + track extent.
        let mut pe = Rect::empty();
        for (f, fp) in board.footprints.iter().enumerate() {
            for (p, _) in fp.pads.iter().enumerate() {
                let pos = pad_pos(board, f, p);
                let (hw, hh) = pad_half_extent(board, f, p);
                let (x, y) = (iu_mm(pos.x), iu_mm(pos.y));
                pe.union_point(x - hw, y - hh);
                pe.union_point(x + hw, y + hh);
            }
        }
        pe.union_track_segments(board);
        pe
    });
    if !b.valid() {
        b.union_point(0.0, 0.0);
        b.union_point(10.0, 10.0);
    }
    b.x0 -= MARGIN_MM;
    b.y0 -= MARGIN_MM;
    b.x1 += MARGIN_MM;
    b.y1 += MARGIN_MM;
    b
}

/// A pad's half width/height (mm) from its all-layer copper shape size.
fn pad_half_extent(board: &Board, f: usize, p: usize) -> (f64, f64) {
    use kicad_pcb::padstack::ALL_LAYERS;
    let props = board.footprints[f].pads[p].padstack.copper_layer(ALL_LAYERS);
    (iu_mm(props.shape.size.x) / 2.0, iu_mm(props.shape.size.y) / 2.0)
}

// ---------------------------------------------------------------------------
// Grid construction + obstacle map
// ---------------------------------------------------------------------------

/// Build the occupancy grid for `layer`, blocking foreign copper (net !=
/// `net_code`) inflated by clearance. Pads/tracks on `net_code` (our net) are
/// left walkable so the path may hug its own copper.
fn build_grid(board: &Board, layer: PcbLayerId, net_code: i32) -> Grid {
    let b = region_bbox(board);

    // Coarsen the cell so the grid fits the cap on a big board (keeps cost
    // bounded): cell = max(CELL_MM, span / GRID_CAP) per axis, take the larger.
    let span_x = b.x1 - b.x0;
    let span_y = b.y1 - b.y0;
    let cell = CELL_MM
        .max(span_x / GRID_CAP as f64)
        .max(span_y / GRID_CAP as f64);

    let w = ((span_x / cell).ceil() as usize + 1).min(GRID_CAP);
    let h = ((span_y / cell).ceil() as usize + 1).min(GRID_CAP);

    let mut g = Grid {
        origin_x: b.x0,
        origin_y: b.y0,
        cell,
        w,
        h,
        blocked: vec![false; w * h],
    };

    // --- foreign tracks on this layer: rasterise inflated by clearance ---
    for t in &board.tracks {
        let TrackItem::Track(tr) = t else { continue };
        if tr.item.layer != layer {
            continue;
        }
        if tr.connected.net_code == net_code {
            continue; // our net — do not block against ourselves
        }
        let r = iu_mm(tr.width) / 2.0 + CLEARANCE_MM + OUR_WIDTH_MM / 2.0;
        let p0 = (iu_mm(tr.start.x), iu_mm(tr.start.y));
        let p1 = (iu_mm(tr.end.x), iu_mm(tr.end.y));
        g.block_segment(p0, p1, r);
    }

    // --- foreign pads exposing this layer: block bbox inflated by clearance ---
    let infl = CLEARANCE_MM + OUR_WIDTH_MM / 2.0;
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, pad) in fp.pads.iter().enumerate() {
            if pad.connected.net_code == net_code {
                continue; // our net
            }
            if !pad.padstack.layer_set.test(layer) {
                continue; // not on this layer
            }
            let pos = pad_pos(board, f, p);
            let (hw, hh) = pad_half_extent(board, f, p);
            let (x, y) = (iu_mm(pos.x), iu_mm(pos.y));
            g.block_box(x - hw - infl, y - hh - infl, x + hw + infl, y + hh + infl);
        }
    }

    g
}

// ---------------------------------------------------------------------------
// A* over the 8-connected grid
// ---------------------------------------------------------------------------

/// Octile distance heuristic (admissible for 8-connected unit/√2 moves).
fn octile(a: (usize, usize), b: (usize, usize)) -> f64 {
    let dx = (a.0 as f64 - b.0 as f64).abs();
    let dy = (a.1 as f64 - b.1 as f64).abs();
    let (lo, hi) = if dx < dy { (dx, dy) } else { (dy, dx) };
    (hi - lo) + std::f64::consts::SQRT_2 * lo
}

/// 8-connected A* from `start` to `goal` over walkable cells. Returns the raw
/// cell path (inclusive of both ends), or `None` if unreachable. The capped
/// grid bounds the frontier, so no extra expansion budget is needed.
fn astar(g: &Grid, start: (usize, usize), goal: (usize, usize)) -> Option<Vec<(usize, usize)>> {
    use std::cmp::Ordering;
    use std::collections::BinaryHeap;

    // f-score ordering in a max-heap → negate to pop the smallest f first.
    #[derive(PartialEq)]
    struct Node {
        f: f64,
        idx: usize,
    }
    impl Eq for Node {}
    impl Ord for Node {
        fn cmp(&self, o: &Self) -> Ordering {
            // Reverse so BinaryHeap (max) yields the LOWEST f.
            o.f.partial_cmp(&self.f).unwrap_or(Ordering::Equal)
        }
    }
    impl PartialOrd for Node {
        fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
            Some(self.cmp(o))
        }
    }

    let n = g.w * g.h;
    let s = g.idx(start.0, start.1);
    let t = g.idx(goal.0, goal.1);

    let mut gscore = vec![f64::INFINITY; n];
    let mut came: Vec<usize> = vec![usize::MAX; n];
    let mut closed = vec![false; n];

    gscore[s] = 0.0;
    let mut open = BinaryHeap::new();
    open.push(Node {
        f: octile(start, goal),
        idx: s,
    });

    // 8 neighbours with step costs (orthogonal 1, diagonal √2).
    const STEPS: [(isize, isize, f64); 8] = [
        (1, 0, 1.0),
        (-1, 0, 1.0),
        (0, 1, 1.0),
        (0, -1, 1.0),
        (1, 1, std::f64::consts::SQRT_2),
        (1, -1, std::f64::consts::SQRT_2),
        (-1, 1, std::f64::consts::SQRT_2),
        (-1, -1, std::f64::consts::SQRT_2),
    ];

    while let Some(Node { idx, .. }) = open.pop() {
        if idx == t {
            // Reconstruct the cell path.
            let mut path = Vec::new();
            let mut cur = t;
            while cur != usize::MAX {
                path.push((cur % g.w, cur / g.w));
                if cur == s {
                    break;
                }
                cur = came[cur];
            }
            path.reverse();
            return Some(path);
        }
        if closed[idx] {
            continue;
        }
        closed[idx] = true;
        let cx = idx % g.w;
        let cy = idx / g.w;
        for &(ddx, ddy, cost) in &STEPS {
            let nx = cx as isize + ddx;
            let ny = cy as isize + ddy;
            if nx < 0 || ny < 0 || nx >= g.w as isize || ny >= g.h as isize {
                continue;
            }
            let (nx, ny) = (nx as usize, ny as usize);
            if g.is_blocked(nx, ny) {
                continue;
            }
            // Forbid diagonal moves that cut a blocked corner (keeps the hint
            // from grazing copper between two obstacles).
            if ddx != 0 && ddy != 0
                && (g.is_blocked((cx as isize + ddx) as usize, cy)
                    || g.is_blocked(cx, (cy as isize + ddy) as usize))
            {
                continue;
            }
            let ni = g.idx(nx, ny);
            if closed[ni] {
                continue;
            }
            let tentative = gscore[idx] + cost;
            if tentative < gscore[ni] {
                gscore[ni] = tentative;
                came[ni] = idx;
                open.push(Node {
                    f: tentative + octile((nx, ny), goal),
                    idx: ni,
                });
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Line of sight + path simplification
// ---------------------------------------------------------------------------

/// Is the straight cell-to-cell segment a→b free of blocked cells? A
/// supercover-style Bresenham walk: every cell the line touches must be
/// walkable. Used both for the "already clear → no detour" check and for
/// string-pulling.
fn line_of_sight(g: &Grid, a: (usize, usize), b: (usize, usize)) -> bool {
    let mut x0 = a.0 as isize;
    let mut y0 = a.1 as isize;
    let x1 = b.0 as isize;
    let y1 = b.1 as isize;
    let dx = (x1 - x0).abs();
    let dy = (y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx - dy;
    loop {
        if g.is_blocked(x0 as usize, y0 as usize) {
            return false;
        }
        if x0 == x1 && y0 == y1 {
            return true;
        }
        let e2 = 2 * err;
        // On a near-diagonal step (both thresholds crossed) also test the two
        // orthogonally-adjacent cells, so the line never slips through a
        // blocked corner unseen.
        if e2 > -dy && e2 < dx {
            if g.is_blocked((x0 + sx) as usize, y0 as usize)
                && g.is_blocked(x0 as usize, (y0 + sy) as usize)
            {
                return false;
            }
            x0 += sx;
            y0 += sy;
            err += dx - dy;
        } else if e2 > -dy {
            err -= dy;
            x0 += sx;
        } else {
            err += dx;
            y0 += sy;
        }
    }
}

/// String-pulling: greedily drop intermediate cells while the kept anchor still
/// has line of sight to the candidate's successor. Collapses the staircase A*
/// path into a few long straight runs.
fn string_pull(g: &Grid, path: &[(usize, usize)]) -> Vec<(usize, usize)> {
    if path.len() <= 2 {
        return path.to_vec();
    }
    let mut out = vec![path[0]];
    let mut anchor = 0;
    let mut i = 1;
    while i < path.len() - 1 {
        // If the anchor can see path[i+1] directly, path[i] is redundant.
        if line_of_sight(g, path[anchor], path[i + 1]) {
            i += 1;
        } else {
            out.push(path[i]);
            anchor = i;
            i += 1;
        }
    }
    out.push(path[path.len() - 1]);
    out
}

/// Drop a middle point that is collinear with its neighbours (removes any
/// residual on-line vertices string-pulling left behind).
fn drop_collinear(pts: &[(usize, usize)]) -> Vec<(usize, usize)> {
    if pts.len() <= 2 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for i in 1..pts.len() - 1 {
        let a = pts[i - 1];
        let b = pts[i];
        let c = pts[i + 1];
        // Cross product of (b-a)×(c-a); zero ⇒ collinear.
        let cross = (b.0 as isize - a.0 as isize) * (c.1 as isize - a.1 as isize)
            - (b.1 as isize - a.1 as isize) * (c.0 as isize - a.0 as isize);
        if cross != 0 {
            out.push(b);
        }
    }
    out.push(pts[pts.len() - 1]);
    out
}

// ---------------------------------------------------------------------------
// Public entry
// ---------------------------------------------------------------------------

/// R3-04 — WHY the hint list came back the way it did.
///
/// `--suggest` used to answer an empty `suggested_waypoints` list to two
/// opposite questions — "the direct shot is clear, you need no hint" and "there
/// is no corridor at all, I have nothing to offer" — and three round-3 agents
/// independently called that out: the hint mechanism was silent in exactly the
/// case it exists for. Every outcome now carries its own token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestStatus {
    /// A corridor was found and is proposed as waypoints.
    Corridor,
    /// A straight line between the pads is clear on the grid — no hint needed.
    Direct,
    /// The grid search found NO free path between the pads on this layer: the
    /// obstacle map has no corridor. This is the case an empty list used to hide.
    NoCorridor,
    /// The pads are in the same grid cell (nothing to steer).
    SameCell,
    /// The hint grid does not cover this layer (it is built for one outer
    /// copper layer), or a pad did not resolve — no hint was computed at all.
    NotComputed,
}

impl SuggestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SuggestStatus::Corridor => "corridor",
            SuggestStatus::Direct => "direct",
            SuggestStatus::NoCorridor => "no_corridor",
            SuggestStatus::SameCell => "same_cell",
            SuggestStatus::NotComputed => "not_computed",
        }
    }
}

/// The full answer of one `--suggest` run: the proposed waypoints AND why there
/// are (or are not) any.
#[derive(Clone, Debug)]
pub struct Suggestion {
    pub status: SuggestStatus,
    pub waypoints: Vec<(f64, f64)>,
    /// The layer the corridor was searched on.
    pub layer: String,
    /// One actionable line for the agent.
    pub reason: String,
}

/// Propose interior waypoints (mm) steering a route from `from` to `to` on
/// `layer` around existing obstacles, via a coarse-grid A*. A HINT: returns the
/// turning points only (not the pads), simplified; empty if start==goal is
/// clear or no path is found (caller then routes direct). Bounded + cheap.
#[cfg_attr(not(test), allow(dead_code))]
pub fn suggest_waypoints(
    board: &Board,
    from: (&str, &str),
    to: (&str, &str),
    layer: &str,
    net_code: i32,
) -> Vec<(f64, f64)> {
    suggest(board, from, to, layer, net_code).waypoints
}

/// [`suggest_waypoints`] with the OUTCOME attached (R3-04).
pub fn suggest(
    board: &Board,
    from: (&str, &str),
    to: (&str, &str),
    layer: &str,
    net_code: i32,
) -> Suggestion {
    let out = |status: SuggestStatus, waypoints: Vec<(f64, f64)>, reason: String| Suggestion {
        status,
        waypoints,
        layer: layer.to_string(),
        reason,
    };
    let Some(pl) = layer_id(layer) else {
        return out(
            SuggestStatus::NotComputed,
            Vec::new(),
            format!(
                "no corridor search was run: the hint grid covers the outer copper layers \
                 (F.Cu / B.Cu) and this route resolves to '{layer}'. Route it and read the \
                 `blockers` list, or hint it by hand with --waypoints."
            ),
        );
    };
    let Some((ff, fp)) = find_pad(board, from.0, from.1) else {
        return out(
            SuggestStatus::NotComputed,
            Vec::new(),
            format!("no corridor search was run: pad {}.{} does not resolve.", from.0, from.1),
        );
    };
    let Some((tf, tp)) = find_pad(board, to.0, to.1) else {
        return out(
            SuggestStatus::NotComputed,
            Vec::new(),
            format!("no corridor search was run: pad {}.{} does not resolve.", to.0, to.1),
        );
    };

    let g = build_grid(board, pl, net_code);

    let fpos = pad_pos(board, ff, fp);
    let tpos = pad_pos(board, tf, tp);
    let start = g.cell_of(iu_mm(fpos.x), iu_mm(fpos.y));
    let goal = g.cell_of(iu_mm(tpos.x), iu_mm(tpos.y));

    if start == goal {
        // Same cell — nothing to steer.
        return out(
            SuggestStatus::SameCell,
            Vec::new(),
            "the two pads fall in the same grid cell: there is nothing to steer around."
                .to_string(),
        );
    }

    // The pads sit on their own copper; force their cells walkable so A* can
    // leave the start / reach the goal even when inflation grazed them.
    let mut g = g;
    g.clear_cell(start.0, start.1);
    g.clear_cell(goal.0, goal.1);

    // Already a clear straight shot? No detour needed — route direct.
    if line_of_sight(&g, start, goal) {
        return out(
            SuggestStatus::Direct,
            Vec::new(),
            format!(
                "the straight line between the pads is clear of other copper on {layer} (hint \
                 grid, {CELL_MM:.2} mm cells + {CLEARANCE_MM:.2} mm inflation) — no waypoints \
                 needed. If the route still misses, the obstruction is finer than the grid: \
                 read the `blockers` list."
            ),
        );
    }

    let Some(raw) = astar(&g, start, goal) else {
        // R3-04 — the case an empty list used to hide: there is NO corridor.
        return out(
            SuggestStatus::NoCorridor,
            Vec::new(),
            format!(
                "NO corridor exists on {layer}: the grid search found no free path between the \
                 pads at all (not 'the direct shot is clear'). Rip one of the nets named in \
                 `blockers`, route this pair on another --layer (a via dip), route a different \
                 pad pair on the same net, or move a part."
            ),
        );
    };

    // Simplify: string-pull to long runs, then drop collinear residue.
    let pulled = string_pull(&g, &raw);
    let simplified = drop_collinear(&pulled);

    // Emit the INTERIOR turning points (exclude the two endpoints = the pads),
    // at cell centres, in mm.
    if simplified.len() <= 2 {
        return out(
            SuggestStatus::Direct,
            Vec::new(),
            format!(
                "a path exists on {layer} and it needs no turning points — route it direct."
            ),
        );
    }
    let waypoints: Vec<(f64, f64)> = simplified[1..simplified.len() - 1]
        .iter()
        .map(|&(cx, cy)| g.center_of(cx, cy))
        .collect();
    let reason = format!(
        "a corridor exists on {layer}: {} waypoint(s) proposed (a HINT — the router may \
         adjust or abandon them; `waypoints_dropped` says which).",
        waypoints.len()
    );
    out(SuggestStatus::Corridor, waypoints, reason)
}

/// Map a copper-layer name to its id (only the outer layers the harness routes).
fn layer_id(name: &str) -> Option<PcbLayerId> {
    match name {
        "F.Cu" => Some(PcbLayerId::FCu),
        "B.Cu" => Some(PcbLayerId::BCu),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Tests — deterministic + bounded. The grid/A*/simplify pieces are exercised
// directly on hand-built obstacle maps for full control; one end-to-end test
// runs against the real board.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_pcb::board::BoardDrawingItem;

    const REAL_BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/issue16182.kicad_pcb";

    /// A clear N×N grid with no obstacles, origin at 0, 1 mm cells.
    fn open_grid(n: usize) -> Grid {
        Grid {
            origin_x: 0.0,
            origin_y: 0.0,
            cell: 1.0,
            w: n,
            h: n,
            blocked: vec![false; n * n],
        }
    }

    /// TEST 1 — detour around an obstacle. A vertical wall blocks the straight
    /// line between start and goal; A* must route AROUND it, and every cell on
    /// the simplified path (and the segments between consecutive points) must be
    /// walkable.
    #[test]
    fn detours_around_obstacle() {
        let mut g = open_grid(11);
        // A wall at column 5, leaving a gap at the very top (row 0) so the path
        // has to climb over it.
        for y in 1..11 {
            let i = g.idx(5, y);
            g.blocked[i] = true;
        }
        let start = (0usize, 5usize);
        let goal = (10usize, 5usize);

        // The straight shot is NOT clear (it crosses the wall).
        assert!(!line_of_sight(&g, start, goal), "wall must block the straight line");

        let raw = astar(&g, start, goal).expect("A* must find a way around the wall");
        // Endpoints are correct.
        assert_eq!(raw.first().copied(), Some(start));
        assert_eq!(raw.last().copied(), Some(goal));
        // The whole raw path is on walkable cells.
        for &(cx, cy) in &raw {
            assert!(!g.is_blocked(cx, cy), "raw path stepped on a blocked cell ({cx},{cy})");
        }

        // Simplify and check the kept turning points + their connecting segments
        // stay clear (a genuine detour, not a graze through the wall).
        let pulled = string_pull(&g, &raw);
        let simplified = drop_collinear(&pulled);
        assert!(simplified.len() >= 3, "a real detour needs >=1 interior turn");
        for w in simplified.windows(2) {
            assert!(
                line_of_sight(&g, w[0], w[1]),
                "simplified segment {:?}->{:?} must stay on walkable cells",
                w[0],
                w[1]
            );
        }
        for &(cx, cy) in &simplified {
            assert!(!g.is_blocked(cx, cy), "simplified point on a blocked cell");
        }
    }

    /// TEST 2 — clear shot → no waypoints. Over empty space the straight line is
    /// visible, so `suggest`'s simplify path collapses to the two endpoints and
    /// yields ZERO interior waypoints (no needless detour).
    #[test]
    fn clear_shot_no_waypoints() {
        let g = open_grid(11);
        let start = (0usize, 0usize);
        let goal = (10usize, 10usize);
        assert!(line_of_sight(&g, start, goal), "open space must have line of sight");

        // Even if we run the full pipeline, simplification leaves only the ends.
        let raw = astar(&g, start, goal).expect("trivially reachable");
        let simplified = drop_collinear(&string_pull(&g, &raw));
        assert_eq!(simplified.len(), 2, "a clear shot keeps only the two endpoints");
        // → zero interior waypoints.
        let interior = &simplified[1..simplified.len() - 1];
        assert!(interior.is_empty(), "a clear shot proposes no waypoints");
    }

    /// TEST 3 — bounded grid. On a board far larger than CAP×CELL the cell size
    /// coarsens so the grid never exceeds the cap on either axis (keeps the A*
    /// frontier bounded).
    #[test]
    fn grid_stays_bounded() {
        // A synthetic board with a huge Edge.Cuts rectangle (~1 m square).
        let mut board = Board::default();
        let big = 1000.0_f64; // mm
        let pts = [(0.0, 0.0), (big, 0.0), (big, big), (0.0, big), (0.0, 0.0)];
        for w in pts.windows(2) {
            board
                .drawings
                .push(edge_segment(w[0].0, w[0].1, w[1].0, w[1].1));
        }
        let g = build_grid(&board, PcbLayerId::FCu, -1);
        assert!(g.w <= GRID_CAP, "grid width {} exceeds cap {GRID_CAP}", g.w);
        assert!(g.h <= GRID_CAP, "grid height {} exceeds cap {GRID_CAP}", g.h);
        // And the cell coarsened above the default to make that fit.
        assert!(
            g.cell > CELL_MM,
            "cell should have coarsened above {CELL_MM} (got {})",
            g.cell
        );
    }

    /// End-to-end on the real board: `suggest_waypoints` must not panic and must
    /// return a sane result for a real same-layer connection (possibly empty —
    /// it is a hint, and the geometry may already be a clear shot). Every
    /// returned waypoint lies inside the search region.
    #[test]
    fn real_board_suggest_is_sane() {
        let board = load_real();
        let net = {
            let (f, p) = super::find_pad(&board, "C401", "2").unwrap();
            board.footprints[f].pads[p].connected.net_code
        };
        let wps = suggest_waypoints(&board, ("C401", "2"), ("R405", "2"), "F.Cu", net);
        // Bounded: a hint is a handful of points, never a per-cell dump.
        assert!(wps.len() <= 32, "a hint must be small, got {}", wps.len());
        let b = region_bbox(&board);
        for (x, y) in &wps {
            assert!(
                *x >= b.x0 && *x <= b.x1 && *y >= b.y0 && *y <= b.y1,
                "waypoint ({x},{y}) escaped the search region"
            );
        }
    }

    // --- helpers ---

    fn load_real() -> Board {
        crate::load::load(REAL_BOARD)
    }

    /// A board Edge.Cuts segment from (x0,y0) to (x1,y1) mm, for synthetic
    /// region tests.
    fn edge_segment(x0: f64, y0: f64, x1: f64, y1: f64) -> BoardDrawingItem {
        use kicad_pcb::pcb_shape::PcbShape;
        let mut sh = PcbShape::default();
        sh.item.layer = PcbLayerId::EdgeCuts;
        sh.shape.shape = kicad_eda::eda_shape::ShapeT::Segment;
        sh.shape.start = mm_pt(x0, y0);
        sh.shape.end = mm_pt(x1, y1);
        BoardDrawingItem::Shape(sh)
    }

    fn mm_pt(x: f64, y: f64) -> kicad_math::vector2d::Vector2I {
        kicad_math::vector2d::Vector2I::new(
            (x * 1_000_000.0) as i32,
            (y * 1_000_000.0) as i32,
        )
    }
}
