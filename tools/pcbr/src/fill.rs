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
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_pcb::board::Board;
use kicad_pcb::lset::Lset;
use kicad_pcb::PcbLayerId;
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
    let prepared = prepare_drc(board, project, crate::netclass::rules_text(project), true)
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

    // Surface the post-fill island state (the same cheap clustering `islands`
    // runs) so a fill that severs the GND plane is visible without a second
    // command — the one-line "N pads stranded from main pour" cue. [feature 1]
    // R3-42 — a fill is what starves a thermal relief, so say so HERE, with
    // the reason (which sides got spokes, what copper crowds the others,
    // co-located pads) instead of leaving it to a later bare `drc` line. Runs
    // the unchanged KiCad-parity `zone_connections` check on the new fill.
    let starved = crate::zone::starved_thermal_diagnoses(&board, project.as_ref());

    if as_json {
        let mut doc = json!({
            "zones_filled": filled,
            "out": dest,
            "islands": crate::islands::fill_summary_json(&board),
            "starved_thermal": starved.iter().map(|d| d.to_json(board_path)).collect::<Vec<_>>(),
        });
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
        for line in crate::islands::fill_summary_lines(&board) {
            println!("{line}");
        }
        if !starved.is_empty() {
            println!(
                "starved_thermal: {} pad(s) got fewer thermal spokes than required (`drc` reports \
                 them as errors):",
                starved.len()
            );
            for d in &starved {
                println!("  {}", d.explain(board_path));
            }
        }
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

// ---------------------------------------------------------------------------
// unfill — the first-class inverse of `fill`
// ---------------------------------------------------------------------------

/// What an `unfill` pass changed: the number of zones that had copper dropped and
/// the total number of `filled_polygon` islands removed.
pub struct UnfillOutcome {
    pub zones_changed: usize,
    pub islands_dropped: usize,
}

/// Drop the `filled_polygon` copper from the board's copper zones — the exact
/// inverse of `fill` — while KEEPING the zone outlines (so a later `fill`
/// restores the pour). Mirrors KiCad's `ZONE::UnFill` / `unFillLocked`
/// (`zone.cpp:499`): for each affected layer, clear the filled polys and the
/// insulated-island indices; then drop `is_filled` and reset `fill_flags`.
///
/// Optionally scoped: `net` (a board net code) restricts the pass to that net's
/// pours; `layer` (a copper layer id) restricts it to a single layer, so a
/// multi-layer pour keeps its other layer's copper (and stays `is_filled`).
/// Un-scoped (both `None`) it strips every copper pour — the whole-board unfill.
/// Returns the zones actually changed + the islands dropped, so the command can
/// report what it did. Routing never mutates zones, so `unfill` is a pure zone
/// edit; run `fill` again after routing to re-pour.
pub fn unfill_zones(
    board: &mut Board,
    net: Option<i32>,
    layer: Option<PcbLayerId>,
) -> UnfillOutcome {
    let mut zones_changed = 0usize;
    let mut islands_dropped = 0usize;

    for zone in board.zones.iter_mut() {
        // Only copper pours carry `filled_polygon` copper; a non-copper / rule-area
        // outline has nothing to strip.
        if !zone.is_on_copper_layer() {
            continue;
        }
        if let Some(code) = net {
            if zone.connected.net_code != code {
                continue;
            }
        }

        // The filled layers this call targets: every filled layer, or only the
        // scoped one when `--layer` is given.
        let target_layers: Vec<PcbLayerId> = zone
            .filled_polys_list
            .keys()
            .copied()
            .filter(|l| layer.map(|want| *l == want).unwrap_or(true))
            .collect();

        let mut this_zone_changed = false;
        for l in target_layers {
            if let Some(polys) = zone.filled_polys_list.get_mut(&l) {
                let n = polys.outline_count();
                if n > 0 {
                    islands_dropped += n as usize;
                    this_zone_changed = true;
                    // KiCad replaces the filled poly set with a fresh empty one
                    // (keeping the layer key); an empty set serializes to ZERO
                    // `filled_polygon` blocks, so the outline stays and the copper
                    // is gone.
                    *polys = ShapePolySet::new();
                }
            }
            zone.insulated_islands.remove(&l);
            zone.fill_flags.reset(l);
        }

        // Drop the `is_filled` flag only when NO copper remains on ANY layer — a
        // `--layer`-scoped unfill of a multi-layer pour leaves the zone filled on
        // its other layer(s).
        let any_filled = zone
            .filled_polys_list
            .values()
            .any(|p| p.outline_count() > 0);
        if !any_filled {
            zone.is_filled = false;
            zone.fill_flags.reset_all();
        }

        if this_zone_changed {
            zones_changed += 1;
        }
    }

    UnfillOutcome { zones_changed, islands_dropped }
}

/// `unfill --board B [--net N] [--layer L] [--out FILE] [--json]` — drop the
/// zones' `filled_polygon` copper (keep the outlines) and persist. The
/// first-class inverse of `fill`, so agents never hand-strip `filled_polygon`
/// blocks out of the board file again.
///
/// ROUTE-ALL → FILL-LAST workflow: a filled pour is a static obstacle to the
/// router (it boxes a surrounded pad in and blocks any different-net track from
/// crossing it), so the reliable order is: route every signal FIRST, then
/// `zone` + `fill` the pours LAST. If you filled early to check DRC and a later
/// net is now boxed in, `unfill` (optionally `--net GND --layer B.Cu` to scope
/// it), route the blocked net, then `fill` again. Integrates with state-tagging
/// exactly like `fill` (seed a baseline, mint a result tag).
pub fn unfill(
    board_path: &str,
    net_spec: Option<&str>,
    layer_name: Option<&str>,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);

    // Resolve the optional net + layer scope up front (one net-index build).
    let index = crate::netindex::NetIndex::build(&board);
    let net = net_spec.map(|s| index.resolve(s));
    let net_name = net.map(|code| index.code_to_name_or(code, net_spec.unwrap_or("")));
    let layer = layer_name.map(|name| {
        Lset::name_to_layer(name)
            .filter(|l| l.is_copper())
            .unwrap_or_else(|| die(&format!("unfill: --layer {name} is not a copper layer")))
    });

    let zones_total = board.zones.len();
    let outcome = unfill_zones(&mut board, net, layer);

    // Like `fill`, mint a result tag on the in-place write so a restore reproduces
    // the exact bytes (an unfilled board is a distinct, addressable state).
    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let scope = format!(
        "net={} layer={}",
        net_name.as_deref().unwrap_or("*"),
        layer_name.unwrap_or("*")
    );
    let minted = in_place.then(|| state_tag::mint(board_path, "unfill", &scope));

    if as_json {
        let mut doc = json!({
            "zones_total": zones_total,
            "zones_unfilled": outcome.zones_changed,
            "islands_dropped": outcome.islands_dropped,
            "net": net_name,
            "layer": layer_name,
            "out": dest,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        if zones_total == 0 {
            println!("unfill: board has no zones (nothing to unfill); wrote {dest}");
        } else if outcome.zones_changed == 0 {
            println!(
                "unfill: no filled copper matched the scope ({scope}); {zones_total} zone(s) left as-is; wrote {dest}"
            );
        } else {
            println!(
                "unfill: dropped {} filled_polygon island(s) from {} of {zones_total} zone(s) (outlines kept); \
                 route the blocked net, then `pcbr fill` to re-pour. wrote {dest}",
                outcome.islands_dropped, outcome.zones_changed
            );
        }
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}
