//! `fill` — refill every copper zone on the board (the zone-filler step).
//!
//! Routing (`route`) lays copper ONLY; it never mutates zones, so after a
//! route the board's copper pours are stale (they don't know about the new
//! tracks/vias and read as zone-clearance violations). `fill` is the explicit
//! refill: it runs the same engine KiCad's `Tools → Fill All Zones` /
//! `kicad-cli pcb drc --refill-zones` use — `prepare_drc` to build the rule
//! engine + a board snapshot, then `kicad_zone_filler::ZoneFiller::fill` over
//! every zone index. The filled polygons knock copper out around pads, vias and
//! tracks, so a `route` → `fill` → `drc` sequence comes back clean.
//!
//! Like `route`/`rip`, the on-disk write snapshots the board first (into
//! `<board>.history/`) so `undo` can restore, and `--out` redirects to a fresh
//! file (no snapshot).

use kicad_drc::board_adapter::prepare_drc;
use kicad_pcb::board::Board;
use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::ZoneFiller;

use serde_json::{json, Value};

use crate::geom::Rect;
use crate::load::{die, iu_mm, load};
use crate::route::write_board;
use crate::state_tag;

/// Refill every copper zone on the board in place (`prepare_drc` rule engine +
/// snapshot, then `ZoneFiller::fill` over all zones). Mirrors `kicad-wasm`'s
/// `refill_zones`. Returns the number of zones filled (0 if the board has no
/// zones). Shared so any future in-memory mutation path can refill without the
/// load/write wrapper.
///
/// `project` is the parsed sibling `.kicad_pro`: the pour knockouts must use the
/// SAME per-net-class clearances `drc`/`status` enforce, else a tighter class
/// clearance leaves a freshly-filled pour showing DRC violations. [review C6]
/// Optionally scoped to a region (§9.2): with `region` set, only zones whose
/// outline bounding box OVERLAPS the rect (mm) are re-poured, so a local edit
/// doesn't force a whole-board re-pour; `region == None` refills every zone (the
/// historic behaviour).
pub fn refill_zones(
    board: &mut Board,
    project: Option<&Value>,
    region: Option<Rect>,
) -> usize {
    let zone_count = board.zones.len();
    if zone_count == 0 {
        return 0;
    }
    // Select the zones to fill: all of them, or only those overlapping the tile.
    let zone_idx: Vec<usize> = match region {
        None => (0..zone_count).collect(),
        Some(r) => (0..zone_count)
            .filter(|&i| zone_overlaps(&board.zones[i], r))
            .collect(),
    };
    if zone_idx.is_empty() {
        return 0;
    }
    let prepared = prepare_drc(board, project, None, true)
        .unwrap_or_else(|e| die(&format!("prepare_drc (fill): {e:?}")));
    let snapshot = prepared.snapshot.clone();
    let mut filler = ZoneFiller::new(board, &prepared.engine, snapshot, FillOptions::default());
    filler.fill(&zone_idx, false);
    zone_idx.len()
}

/// Does a zone's outline bbox overlap the (corner-normalized) region rect (mm)?
fn zone_overlaps(zone: &kicad_pcb::zone::Zone, region: Rect) -> bool {
    let bb = zone.poly.bbox(0);
    let (zx0, zy0) = (iu_mm(bb.get_left()), iu_mm(bb.get_top()));
    let (zx1, zy1) = (iu_mm(bb.get_right()), iu_mm(bb.get_bottom()));
    let Rect { x0, y0, x1, y1 } = region;
    let (rx0, rx1) = (x0.min(x1), x0.max(x1));
    let (ry0, ry1) = (y0.min(y1), y0.max(y1));
    zx0 <= rx1 && zx1 >= rx0 && zy0 <= ry1 && zy1 >= ry0
}

/// `fill --board B [--region x0,y0,x1,y1] [--out FILE]` — refill copper zones
/// and persist. `--region` re-pours only the overlapping zones (§9.2).
pub fn fill(board_path: &str, region: Option<Rect>, out: Option<&str>, as_json: bool) {
    let mut board = load(board_path);
    // Thread the sibling project so pour knockouts honour per-net-class clearance,
    // matching drc/status (see refill_zones). [review C6]
    let project = crate::netclass::load_sibling_project(board_path);
    let filled = refill_zones(&mut board, project.as_ref(), region);

    // `fill` now mints a result tag like any other write (the old §8.1 "fill
    // doesn't snapshot" special case is retired): each tag captures EXACT bytes,
    // so a restored fill reproduces its measured numbers deterministically — no
    // re-fill needed, no ±320 KB pour oscillation across snapshots. [STATE_TAGGING_PLAN §3.5]
    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| state_tag::mint(board_path, "fill", &format!("{filled} zone(s)")));

    if as_json {
        let mut doc = json!({ "zones_filled": filled, "out": dest });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        if filled == 0 {
            println!("fill: board has no zones (nothing to fill); wrote {dest}");
        } else {
            println!("fill: refilled {filled} zone(s); wrote {dest}");
        }
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}
