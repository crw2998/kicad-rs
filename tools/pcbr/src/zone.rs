//! `zone` — add a rectangular copper pour to the board.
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

/// `zone --board B --net NAME --layer <copper layer> (--full-board | --area …)
/// [--priority N]`.
#[allow(clippy::too_many_arguments)]
pub fn zone(
    board_path: &str,
    net_spec: &str,
    layer_name: &str,
    full_board: bool,
    area: Option<Rect>,
    priority: Option<u32>,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);
    // The shared net index: resolve `--net` and look up the name. [review A4]
    let index = crate::netindex::NetIndex::build(&board);
    let net_code = index.resolve(net_spec);
    let layer = copper_layer(&board, layer_name);

    let rect = match (full_board, area) {
        (true, _) => board_edge_bbox(&board),
        (false, Some(r)) => r,
        (false, None) => die("zone needs --full-board or --area x0,y0,x1,y1"),
    };

    let net_name = index.code_name(net_code);

    let (prio, prio_auto, clash) = choose_priority(&board, net_code, layer, &rect, priority);
    if !clash.is_empty() {
        eprintln!(
            "zone: WARNING — --priority {prio} equals the priority of {} same-net {layer_name} \
             zone(s) this area touches or overlaps; `drc` will report zones_intersect \
             (same-net touching zones must have distinct priorities). Pick a different --priority.",
            clash.len()
        );
    }

    let mut z = build_zone(&board, net_code, layer, &rect);
    z.priority = prio;
    board.zones.push(z);

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place
        .then(|| state_tag::mint(board_path, "zone", &format!("net={net_name} layer={layer_name}")));

    if as_json {
        let mut doc = json!({
            "net": net_code,
            "net_name": net_name,
            "layer": layer_name,
            "area_mm": [rect.x0, rect.y0, rect.x1, rect.y1],
            "priority": prio,
            "priority_auto": prio_auto,
            "zones_total": board.zones.len(),
            "out": dest,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "zone: added {layer_name} pour on net {net_code} [{net_name}] \
             over ({:.2},{:.2})-({:.2},{:.2}) mm, priority {prio}{}; run `pcbr fill` to pour copper. wrote {dest}",
            rect.x0, rect.y0, rect.x1, rect.y1,
            if prio_auto {
                " (auto: touches a same-net zone on this layer)"
            } else {
                ""
            },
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
            die(&format!(
                "zone --index {i}: the board has {} zone(s) (0..{}); `pcbr zones --board B` lists them",
                board.zones.len(),
                board.zones.len().saturating_sub(1)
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

/// `zone --remove` / `zone --set-priority N`: delete a zone, or change an
/// existing zone's fill priority, WITHOUT re-creating it. [H1.4]
pub fn zone_edit(
    board_path: &str,
    index: Option<usize>,
    net_spec: Option<&str>,
    layer_name: Option<&str>,
    remove: bool,
    set_priority: Option<u32>,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);
    if board.zones.is_empty() {
        die("zone: the board has no zones to edit");
    }
    let i = select_zone(&board, index, net_spec, layer_name);
    let label = zone_label(&board, i);
    let was_filled = board.zones[i].is_filled;

    let (verb, detail) = if remove {
        board.zones.remove(i);
        ("removed", String::new())
    } else {
        let p = set_priority.expect("zone_edit called with neither --remove nor --set-priority");
        let before = board.zones[i].priority;
        board.zones[i].priority = p;
        // A priority change invalidates the stored fill: what each zone owns
        // where they overlap is decided at FILL time.
        board.zones[i].is_filled = false;
        board.zones[i].filled_polys_list.clear();
        ("priority", format!(" {before} -> {p}"))
    };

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

    if as_json {
        let mut doc = json!({
            "action": if remove { "remove" } else { "set-priority" },
            "index": i,
            "zone": label,
            "priority": set_priority,
            "zones_total": board.zones.len(),
            "refill_needed": remove || was_filled,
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
// `drc_item_for_uuid`) are read-only and valid without filling.

use kicad_connectivity::board_index::BoardItemRef;
use kicad_connectivity::{ConnectivityData, EXCLUDE_ZONES};
use kicad_drc::board_adapter::prepare_drc;
use kicad_drc::drc_rule::{DrcConstraintType, Severity};
use kicad_drc::providers::zone_connections::{
    ShapeSpoke, ThermalCandidate, TrackSpoke, ZoneConnectionsInput, ZoneLayerFill,
};
use kicad_eda::eda_shape::ShapeT;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_pcb::board::{BoardDrawingItem, TrackItem};
use kicad_pcb::padstack::PadShape;
use kicad_pcb::zones::ZoneConnection;
use kicad_zone_filler::convert_shapes::ErrorLoc;
use kicad_zone_filler::item_transforms::pad_transform_shape_to_polygon;
use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::ZoneFiller;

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

    let prepared = prepare_drc(board, project, None, true).ok()?;
    // A `ZoneFiller` is required only for its four inheritance-aware read/resolve
    // methods (`pad_flashes_layer` / `eval_zone_connection_for` /
    // `eval_thermal_relief_gap_for` / `drc_item_for_uuid`). We do NOT call
    // `.fill(...)`; the fill geometry comes from the board's stored
    // `filled_polys_list`. The filler needs `&mut Board`, so it owns a clone;
    // we iterate the (identically-indexed) original `board` below.
    let mut board_for_filler = board.clone();
    let filler = ZoneFiller::new(
        &mut board_for_filler,
        &prepared.engine,
        prepared.snapshot.clone(),
        FillOptions { iterative_refill: false },
    );

    let mut conn = ConnectivityData::build(board);
    let islands = conn.fill_isolated_islands();

    let mut input = ZoneConnectionsInput::default();
    let mut fill_index: std::collections::HashMap<(usize, i32), usize> =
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
                    // Quick "connected" tests (net match + flash layer). The C++
                    // bbox-overlap pre-filter is a pure optimization (omitted).
                    if pad.connected.net_code != zone_netcode || pad.connected.net_code <= 0 {
                        continue;
                    }
                    if !filler.pad_flashes_layer(f, p, layer) {
                        continue;
                    }

                    // Resolve ZONE_CONNECTION (must be THERMAL).
                    if filler.eval_zone_connection_for(zi, f, p, layer) != ZoneConnection::Thermal {
                        continue;
                    }

                    // MIN_RESOLVED_SPOKES (rule-driven; engine resolution).
                    let pad_uuid = pad.item.uuid.as_string();
                    let pad_item = filler.drc_item_for_uuid(&pad_uuid).cloned();
                    let zone_item = filler.drc_item_for_uuid(&zone_uuid).cloned();
                    let min_constraint = prepared.engine.eval_rules(
                        DrcConstraintType::MinResolvedSpokes,
                        pad_item.as_ref(),
                        zone_item.as_ref(),
                        layer,
                    );
                    let min_count = min_constraint.value().min();
                    if min_constraint.severity() == Severity::Ignore || min_count <= 0 {
                        continue;
                    }

                    // THERMAL_RELIEF_GAP / 2 = mid_gap.
                    let mid_gap = filler.eval_thermal_relief_gap_for(zi, f, p, layer) / 2;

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

    Some(input)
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
