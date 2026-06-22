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

use crate::load::{die, load};
use crate::route::write_board;

/// Refill every copper zone on the board in place (`prepare_drc` rule engine +
/// snapshot, then `ZoneFiller::fill` over all zones). Mirrors `kicad-wasm`'s
/// `refill_zones`. Returns the number of zones filled (0 if the board has no
/// zones). Shared so any future in-memory mutation path can refill without the
/// load/write wrapper.
///
/// `project` is the parsed sibling `.kicad_pro`: the pour knockouts must use the
/// SAME per-net-class clearances `drc`/`status` enforce, else a tighter class
/// clearance leaves a freshly-filled pour showing DRC violations. [review C6]
pub fn refill_zones(board: &mut Board, project: Option<&Value>) -> usize {
    let zone_count = board.zones.len();
    if zone_count == 0 {
        return 0;
    }
    let prepared = prepare_drc(board, project, None, true)
        .unwrap_or_else(|e| die(&format!("prepare_drc (fill): {e:?}")));
    let zone_idx: Vec<usize> = (0..zone_count).collect();
    let snapshot = prepared.snapshot.clone();
    let mut filler = ZoneFiller::new(board, &prepared.engine, snapshot, FillOptions::default());
    filler.fill(&zone_idx, false);
    zone_count
}

/// `fill --board B [--out FILE]` — refill all copper zones and persist.
pub fn fill(board_path: &str, out: Option<&str>, as_json: bool) {
    let mut board = load(board_path);
    // Thread the sibling project so pour knockouts honour per-net-class clearance,
    // matching drc/status (see refill_zones). [review C6]
    let project = crate::netclass::load_sibling_project(board_path);
    let filled = refill_zones(&mut board, project.as_ref());

    // `fill` does NOT snapshot: a re-pour is deterministic (re-derivable from the
    // tracks + zones), so there is nothing to "undo" about it — and snapshotting it
    // tangled `undo`, which would then restore the pre-FILL state (post-route)
    // instead of the pre-ROUTE state the agent actually wanted to revert. So `undo`
    // now targets the last STRUCTURAL change (route/rip/via), with fill transparent. [undo nit]
    let dest = out.unwrap_or(board_path);
    write_board(&board, dest);

    if as_json {
        let doc = json!({ "zones_filled": filled, "out": dest });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else if filled == 0 {
        println!("fill: board has no zones (nothing to fill); wrote {dest}");
    } else {
        println!("fill: refilled {filled} zone(s); wrote {dest}");
    }
}
