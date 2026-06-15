//! `partition` — a read-only query that suggests how to split a board's
//! ratsnest into spatial clusters for parallel routing.
//!
//! The fan-out flow routes a large board by carving the still-needed
//! connections into a grid of spatial tiles, routing each tile in its own
//! parallel subagent (on a board copy), then `merge`-ing the results. This
//! command does the carving SUGGESTION only — it never mutates the board. It
//! tiles the board bbox into N columns × M rows, assigns each ratsnest edge to
//! the tile its MIDPOINT falls in, and sets aside any edge whose two endpoints
//! straddle different tiles (`inter_cluster`, deferred to a reconcile pass).
//! High-fanout "spine" nets (GND/power) are excluded from clustering — a per
//! tile fan-out would freeze them globally — and the top nets by pad count are
//! always reported as a `suggested_spine` for the orchestrator to choose from.

use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::PcbLayerId;

use serde_json::{json, Value};

use crate::connect::{ratsnest, RatEdge};
use crate::load::{die, iu_mm, load, pad_pos};

/// How many top-fanout nets to surface as the suggested spine.
const SUGGESTED_SPINE_N: usize = 5;

// ---------------------------------------------------------------------------
// Bbox (mm) — mirrors the suggest/place idiom (Edge.Cuts, else pad+track extent).
// ---------------------------------------------------------------------------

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
}

/// Add an Edge.Cuts shape's extent to a bbox (coarse chord/center approximation
/// is fine — this only sizes the tiling region). Mirrors `suggest.rs`.
fn add_shape_to_bbox(b: &mut Bbox, s: &kicad_eda::eda_shape::EdaShape) {
    use kicad_eda::eda_shape::ShapeT;
    b.add(iu_mm(s.start.x), iu_mm(s.start.y));
    b.add(iu_mm(s.end.x), iu_mm(s.end.y));
    match s.shape {
        ShapeT::Circle => {
            let r = ((iu_mm(s.end.x) - iu_mm(s.start.x)).powi(2)
                + (iu_mm(s.end.y) - iu_mm(s.start.y)).powi(2))
            .sqrt();
            let (cx, cy) = (iu_mm(s.start.x), iu_mm(s.start.y));
            b.add(cx - r, cy - r);
            b.add(cx + r, cy + r);
        }
        ShapeT::Arc => {
            b.add(iu_mm(s.arc_center.x), iu_mm(s.arc_center.y));
            b.add(iu_mm(s.arc_mid_data.mid.x), iu_mm(s.arc_mid_data.mid.y));
        }
        _ => {}
    }
}

/// The board bbox (mm): the Edge.Cuts outline if present, else the pad + track
/// extent. Mirrors `suggest::region_bbox` but without the search margin (the
/// tiles must cover exactly the board, so a midpoint never falls outside).
fn board_bbox(board: &Board) -> Bbox {
    let mut edge = Bbox::empty();
    let mut have_edge = false;
    for d in &board.drawings {
        if let BoardDrawingItem::Shape(sh) = d {
            if sh.item.layer == PcbLayerId::EdgeCuts {
                have_edge = true;
                add_shape_to_bbox(&mut edge, &sh.shape);
            }
        }
    }
    let mut b = if have_edge && edge.valid() {
        edge
    } else {
        let mut pe = Bbox::empty();
        for (f, fp) in board.footprints.iter().enumerate() {
            for (p, _) in fp.pads.iter().enumerate() {
                let pos = pad_pos(board, f, p);
                pe.add(iu_mm(pos.x), iu_mm(pos.y));
            }
        }
        for t in &board.tracks {
            if let TrackItem::Track(tr) = t {
                pe.add(iu_mm(tr.start.x), iu_mm(tr.start.y));
                pe.add(iu_mm(tr.end.x), iu_mm(tr.end.y));
            }
        }
        pe
    };
    if !b.valid() {
        b.add(0.0, 0.0);
        b.add(10.0, 10.0);
    }
    b
}

// ---------------------------------------------------------------------------
// Spine (high-fanout nets) detection
// ---------------------------------------------------------------------------

/// Pad counts per real net (net_code > 0), as `(name, pads)`, sorted by pad
/// count descending then name (deterministic ties).
fn pad_counts_by_name(board: &Board) -> Vec<(String, usize)> {
    use std::collections::HashMap;
    let mut counts: HashMap<i32, usize> = HashMap::new();
    for fp in &board.footprints {
        for pad in &fp.pads {
            if pad.connected.net_code > 0 {
                *counts.entry(pad.connected.net_code).or_default() += 1;
            }
        }
    }
    let mut out: Vec<(String, usize)> = counts
        .into_iter()
        .map(|(code, n)| {
            let name = board
                .net_info
                .iter()
                .find(|x| x.net_code == code)
                .map(|x| x.net_name.clone())
                .unwrap_or_default();
            (name, n)
        })
        .filter(|(name, _)| !name.is_empty())
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

// ---------------------------------------------------------------------------
// Grid tiling
// ---------------------------------------------------------------------------

/// `--grid NxM` → (cols, rows). Either dimension must be ≥ 1.
fn parse_grid(s: &str) -> (usize, usize) {
    let (n, m) = s
        .split_once(['x', 'X'])
        .unwrap_or_else(|| die(&format!("bad --grid '{s}' (want NxM, e.g. 3x2)")));
    let n = n
        .trim()
        .parse::<usize>()
        .unwrap_or_else(|_| die(&format!("bad --grid columns in '{s}'")));
    let m = m
        .trim()
        .parse::<usize>()
        .unwrap_or_else(|_| die(&format!("bad --grid rows in '{s}'")));
    if n == 0 || m == 0 {
        die(&format!("--grid '{s}': both dimensions must be >= 1"));
    }
    (n, m)
}

/// Auto-pick an N×M from the connection count and bbox aspect ratio (the
/// `--by-cluster` default). Deterministic: N ≈ ceil(sqrt(k·aspect)), then
/// M ≈ ceil(k / N), where k is the connection count and aspect = width/height.
/// Clamped so a tiny board gets a 1×1 (no needless splitting).
fn auto_grid(k: usize, aspect: f64) -> (usize, usize) {
    if k <= 1 {
        return (1, 1);
    }
    let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
    let n = ((k as f64 * aspect).sqrt().ceil() as usize).max(1);
    let m = (k.div_ceil(n)).max(1);
    (n, m)
}

/// The tile (col, row) a point (mm) falls in, for an `cols`×`rows` grid over the
/// bbox. Points on/beyond the high edge clamp into the last tile.
fn tile_of(b: &Bbox, cols: usize, rows: usize, x: f64, y: f64) -> (usize, usize) {
    let span_x = (b.x1 - b.x0).max(f64::MIN_POSITIVE);
    let span_y = (b.y1 - b.y0).max(f64::MIN_POSITIVE);
    let cx = (((x - b.x0) / span_x) * cols as f64).floor() as isize;
    let cy = (((y - b.y0) / span_y) * rows as f64).floor() as isize;
    (
        cx.clamp(0, cols as isize - 1) as usize,
        cy.clamp(0, rows as isize - 1) as usize,
    )
}

/// The mm rectangle `[x0,y0,x1,y1]` of tile (col, row).
fn tile_region(b: &Bbox, cols: usize, rows: usize, col: usize, row: usize) -> [f64; 4] {
    let w = (b.x1 - b.x0) / cols as f64;
    let h = (b.y1 - b.y0) / rows as f64;
    [
        b.x0 + col as f64 * w,
        b.y0 + row as f64 * h,
        b.x0 + (col + 1) as f64 * w,
        b.y0 + (row + 1) as f64 * h,
    ]
}

/// A connection string `"<a.ref>.<a.pin>-<b.ref>.<b.pin>"` (matches autoroute's
/// `Record::connection` format, so the orchestrator can pass it straight to
/// `route`/`rip`).
fn connection_str(e: &RatEdge) -> String {
    format!("{}.{}-{}.{}", e.a.refdes, e.a.pin, e.b.refdes, e.b.pin)
}

/// One spatial cluster: a tile id, its mm region, and the connection strings
/// assigned to it.
struct Cluster {
    id: usize,
    region: [f64; 4],
    connections: Vec<String>,
}

/// The partition result for output.
struct Plan {
    spine: Vec<String>,
    suggested_spine: Vec<(String, usize)>,
    clusters: Vec<Cluster>,
    inter_cluster: Vec<String>,
    cols: usize,
    rows: usize,
}

/// Carve `edges` into the grid: assign each edge to the tile its midpoint falls
/// in, unless its two endpoints land in different tiles (then it is inter
/// cluster). Empty clusters are omitted. Cluster ids are row-major
/// (`row * cols + col`).
fn carve(b: &Bbox, cols: usize, rows: usize, edges: &[RatEdge]) -> (Vec<Cluster>, Vec<String>) {
    // Per-tile connection lists, indexed row-major; built lazily then compacted.
    let mut tiles: Vec<Vec<String>> = vec![Vec::new(); cols * rows];
    let mut inter_cluster: Vec<String> = Vec::new();

    for e in edges {
        let ta = tile_of(b, cols, rows, e.a.x_mm, e.a.y_mm);
        let tb = tile_of(b, cols, rows, e.b.x_mm, e.b.y_mm);
        if ta != tb {
            // Endpoints straddle a tile boundary — defer to reconcile.
            inter_cluster.push(connection_str(e));
            continue;
        }
        // Both endpoints in the same tile — assign by the midpoint (identical
        // tile here, but mirrors the spec's "by midpoint" rule).
        let mx = (e.a.x_mm + e.b.x_mm) / 2.0;
        let my = (e.a.y_mm + e.b.y_mm) / 2.0;
        let (col, row) = tile_of(b, cols, rows, mx, my);
        tiles[row * cols + col].push(connection_str(e));
    }

    // Compact to non-empty clusters, preserving row-major ids.
    let mut clusters = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            let id = row * cols + col;
            let conns = std::mem::take(&mut tiles[id]);
            if conns.is_empty() {
                continue;
            }
            clusters.push(Cluster {
                id,
                region: tile_region(b, cols, rows, col, row),
                connections: conns,
            });
        }
    }
    (clusters, inter_cluster)
}

/// `partition` — suggest a clustering of the board's ratsnest into a grid of
/// spatial tiles for parallel routing. Read-only: computes and reports a plan,
/// never mutates the board.
pub fn partition(
    board_path: &str,
    grid: Option<&str>,
    by_cluster: bool,
    spine_nets: Option<&str>,
    out: Option<&str>,
    as_json: bool,
) {
    let board = load(board_path);
    let bbox = board_bbox(&board);

    // The explicit spine (excluded from clustering) and the always-suggested
    // top-fanout nets for the orchestrator to choose from.
    let spine: Vec<String> = spine_nets
        .map(|s| s.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect())
        .unwrap_or_default();
    let pad_counts = pad_counts_by_name(&board);
    let suggested_spine: Vec<(String, usize)> =
        pad_counts.iter().take(SUGGESTED_SPINE_N).cloned().collect();

    // The connections to cluster: the ratsnest minus the spine nets.
    let edges: Vec<RatEdge> = ratsnest(&board)
        .into_iter()
        .filter(|e| !spine.iter().any(|s| s == &e.net_name))
        .collect();

    // Choose the grid. Explicit `--grid` wins; otherwise (`--by-cluster`, the
    // default) auto-pick from connection count + bbox aspect.
    let (cols, rows) = match grid {
        Some(g) => parse_grid(g),
        None => {
            let _ = by_cluster; // `--by-cluster` is also the default — same path.
            let aspect = if bbox.y1 > bbox.y0 {
                (bbox.x1 - bbox.x0) / (bbox.y1 - bbox.y0)
            } else {
                1.0
            };
            auto_grid(edges.len(), aspect)
        }
    };

    let (clusters, inter_cluster) = carve(&bbox, cols, rows, &edges);
    let intra: usize = clusters.iter().map(|c| c.connections.len()).sum();

    let plan = Plan {
        spine,
        suggested_spine,
        clusters,
        inter_cluster,
        cols,
        rows,
    };

    // `--out plan.json` writes the JSON document; `--json` prints it; default is
    // a one-line human summary.
    if let Some(path) = out {
        std::fs::write(path, plan_json_string(&plan))
            .unwrap_or_else(|e| die(&format!("write {path}: {e}")));
        println!("wrote {path}");
    } else if as_json {
        println!("{}", plan_json_string(&plan));
    } else {
        println!(
            "partition: {} clusters ({}x{}), {intra} intra, {} inter-cluster, spine=[{}]",
            plan.clusters.len(),
            plan.cols,
            plan.rows,
            plan.inter_cluster.len(),
            plan.spine.join(","),
        );
    }
}

/// The plan as a pretty JSON string (the `--out`/`--json` document).
fn plan_json_string(plan: &Plan) -> String {
    let clusters: Vec<Value> = plan
        .clusters
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "region": c.region,
                "connections": c.connections,
            })
        })
        .collect();
    let suggested: Vec<Value> = plan
        .suggested_spine
        .iter()
        .map(|(name, pads)| json!({ "net": name, "pads": pads }))
        .collect();
    let doc = json!({
        "spine": plan.spine,
        "suggested_spine": suggested,
        "clusters": clusters,
        "inter_cluster": plan.inter_cluster,
    });
    serde_json::to_string_pretty(&doc).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connect::PadEnd;

    /// One endpoint of a synthetic edge: `(refdes, pin, x_mm, y_mm)`.
    type End<'a> = (&'a str, &'a str, f64, f64);

    /// A synthetic ratsnest edge between two endpoints on a named net. Only the
    /// endpoint coordinates + ref.pin matter for the tiling tests.
    fn edge(net_name: &str, a: End, b: End) -> RatEdge {
        let mk = |e: End| PadEnd {
            refdes: e.0.to_string(),
            pin: e.1.to_string(),
            f: 0,
            p: 0,
            x_mm: e.2,
            y_mm: e.3,
        };
        RatEdge {
            net: 1,
            net_name: net_name.to_string(),
            a: mk(a),
            b: mk(b),
            len_mm: ((a.2 - b.2).powi(2) + (a.3 - b.3).powi(2)).sqrt(),
        }
    }

    /// A 0..10 × 0..10 mm bbox tiled 2×2 → four 5 mm tiles. An edge wholly inside
    /// one tile lands in that tile's cluster; an edge whose endpoints straddle
    /// two tiles is inter-cluster (NOT placed in a tile). This is the core
    /// deterministic carve.
    #[test]
    fn grid_assignment_and_inter_cluster() {
        let b = Bbox { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        let edges = vec![
            // Both endpoints in the lower-left tile (col0,row0) → cluster id 0.
            edge("N", ("A", "1", 1.0, 1.0), ("B", "1", 2.0, 2.0)),
            // Both endpoints in the upper-right tile (col1,row1) → cluster id 3.
            edge("N", ("C", "1", 7.0, 7.0), ("D", "1", 9.0, 9.0)),
            // Straddles lower-left → upper-right → inter-cluster.
            edge("N", ("E", "1", 1.0, 1.0), ("F", "1", 9.0, 9.0)),
        ];

        let (clusters, inter) = carve(&b, 2, 2, &edges);

        // One inter-cluster edge.
        assert_eq!(inter, vec!["E.1-F.1".to_string()]);

        // Two non-empty clusters: ids 0 (LL) and 3 (UR).
        let ids: Vec<usize> = clusters.iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![0, 3], "row-major ids of the two occupied tiles");

        let ll = clusters.iter().find(|c| c.id == 0).unwrap();
        assert_eq!(ll.connections, vec!["A.1-B.1".to_string()]);
        assert_eq!(ll.region, [0.0, 0.0, 5.0, 5.0], "tile 0 region");

        let ur = clusters.iter().find(|c| c.id == 3).unwrap();
        assert_eq!(ur.connections, vec!["C.1-D.1".to_string()]);
        assert_eq!(ur.region, [5.0, 5.0, 10.0, 10.0], "tile 3 region");
    }

    /// `tile_of` clamps a point on/beyond the high edge into the last tile (so a
    /// midpoint exactly on the bbox boundary never escapes the grid).
    #[test]
    fn tile_of_clamps_high_edge() {
        let b = Bbox { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        assert_eq!(tile_of(&b, 2, 2, 0.0, 0.0), (0, 0));
        assert_eq!(tile_of(&b, 2, 2, 10.0, 10.0), (1, 1), "high corner clamps in");
        assert_eq!(tile_of(&b, 2, 2, 4.9, 5.1), (0, 1));
    }

    /// `parse_grid` reads `NxM` (and `NxM` upper-case X); auto_grid is
    /// deterministic and ≥1×1.
    #[test]
    fn grid_parse_and_auto() {
        assert_eq!(parse_grid("3x2"), (3, 2));
        assert_eq!(parse_grid("4X1"), (4, 1));
        assert_eq!(auto_grid(0, 2.0), (1, 1), "no connections → 1x1");
        assert_eq!(auto_grid(1, 2.0), (1, 1), "one connection → 1x1");
        // 16 connections on a square board → a balanced grid covering them.
        let (n, m) = auto_grid(16, 1.0);
        assert!(n * m >= 16, "grid must cover all {} connections (got {n}x{m})", 16);
        assert!(n >= 1 && m >= 1);
    }
}
