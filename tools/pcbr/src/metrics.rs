//! The metric surface an agent queries between routing moves: completion
//! status, the ratsnest as data, pad location lookups, and DRC. Every query
//! prints a one-line human summary by default and a JSON document with
//! `--json` (built with `serde_json`).

use serde_json::{json, Value};

use kicad_pcb::board::{Board, TrackItem};

use crate::autoroute::edge_in_region;
use crate::connect::{ratsnest, RatEdge};
use crate::geom::Rect;
use crate::load::{die, find_pad, iu_mm, pad_pos};

/// Total routed copper length (mm) — straight + arc segments. Delegates to the
/// canonical per-item `route::track_len_mm` so `status`/`score`/`route` never
/// disagree (this previously summed only `Track` and under-reported vs `score`,
/// which includes arcs). [review C2]
fn track_len_mm(board: &Board) -> f64 {
    board.tracks.iter().map(crate::route::track_len_mm).sum()
}

fn via_count(board: &Board) -> usize {
    board
        .tracks
        .iter()
        .filter(|t| matches!(t, TrackItem::Via(_)))
        .count()
}

/// R4-T4.1 — DRC warning types that CANNOT leave wrong copper on the finished
/// board: the silkscreen family (ink, not etch) plus the fab-documentation text
/// checks. Everything else — `via_dangling`, `track_dangling`, `courtyards_overlap`,
/// anything a future provider adds — is treated as a blocker for the `clean` gate.
///
/// The allowlist is deliberately the SMALL side of the split: an unrecognised
/// warning keeps `clean` false, so a new check can never silently widen what
/// "clean" means. (`drc_warnings` still counts every warning, silk included —
/// only the boolean gate applies this filter.)
const COSMETIC_WARNING_TYPES: &[&str] = &[
    "silk_overlap",
    "silk_over_copper",
    "silk_edge_clearance",
    "text_height",
    "text_thickness",
];

fn is_cosmetic_warning(key: &str) -> bool {
    COSMETIC_WARNING_TYPES.contains(&key)
}

/// `status` — completion + per-net breakdown. With `region` (x0,y0,x1,y1 mm)
/// set, the metric is scoped to the cluster agent's tile: only ratsnest edges
/// with BOTH endpoints in-rect count as unconnected, and only in-rect pads
/// feed the connection denominator + `by_net`. This is the cheap "is my tile
/// done?" self-check; with no region it is the full-board status.
#[allow(clippy::too_many_arguments)]
pub fn status(
    board: &Board,
    board_path: &str,
    region: Option<Rect>,
    fab: Option<&str>,
    project: Option<&Value>,
    as_json: bool,
) {
    // The still-needed connections, region-scoped to those fully inside the
    // tile (both endpoints in-rect) when a region is given. Uses the HONEST
    // physical ratsnest (cluster connectivity incl. filled-zone islands): a pad
    // tied into the net's filled cluster counts connected, but a pad the pour
    // does NOT physically reach (boxed/knocked-out island) is correctly reported
    // open — `status` must not mask a genuinely-floating pad (e.g. a stranded GND).
    let rats: Vec<RatEdge> = ratsnest(board)
        .into_iter()
        .filter(|e| region.map(|r| edge_in_region(e, r)).unwrap_or(true))
        .collect();
    let unconnected = rats.len();

    // Ratsnest edges per net (for the per-net "unconnected" column).
    use std::collections::BTreeMap;
    let mut rats_per_net: BTreeMap<i32, usize> = BTreeMap::new();
    for e in &rats {
        *rats_per_net.entry(e.net).or_default() += 1;
    }

    // The shared net index: pad counts (region-scoped) + code→name. [review A4]
    let index = crate::netindex::NetIndex::build(board);
    let counts = index.pad_counts(board, region);
    // Connections needed = Σ max(0, pads_on_net - 1).
    let connections: usize = counts
        .iter()
        .map(|&(_, n)| n.saturating_sub(1))
        .sum();
    let routed = connections.saturating_sub(unconnected);
    // Copper/DRC totals stay board-wide (a track's geometry is not cleanly
    // "in-rect"); only the connection/unconnected completion metric is scoped.
    let len = track_len_mm(board);
    let vias = via_count(board);
    // [R3-44] One DRC run feeds both the error count and the declared-offboard
    // annotation (which of those errors sit on a part the agent DECLARED an
    // edge part with `outline --allow-offboard`; they stay in `drc_errors`).
    //
    // R4-T4.1 — `drc_errors` MEANS what `drc` means by an error. It used to
    // count only the `violations` section (the geometry providers), so a board
    // `drc` called "7 error(s)" read `status.drc_errors: 0` because every one of
    // them was an `unconnected_items` error, which lives in the separate
    // `unconnected` section of the run result. Two surfaces disagreeing about
    // the same word — and about the same `drc_errors` key they BOTH write into
    // the tag sidecar — is exactly the number an agent cannot trust. The two
    // sections are now folded, the same way `drc` folds them for its own count,
    // so `status.drc_errors == drc.errors` on the same board.
    let drc_run = run_drc_result_with_project(board, fab, project, false);
    let drc_violations: Vec<kicad_drc::ResolvedViolation> = drc_run
        .violations
        .iter()
        .chain(drc_run.unconnected.iter())
        .cloned()
        .collect();
    let drc_errors = drc_violations
        .iter()
        .filter(|v| v.severity == kicad_drc::drc_rule::Severity::Error)
        .count();
    // R4-T4.1 — the sibling the name always implied. A `via_dangling` is a
    // WARNING and it is real copper a fab will etch, so a gate that only ever
    // saw `drc_errors` was told "fine" about a board with a floating via.
    let drc_warnings = drc_violations
        .iter()
        .filter(|v| v.severity == kicad_drc::drc_rule::Severity::Warning)
        .count();
    let mut drc_by_type: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for v in &drc_violations {
        *drc_by_type.entry(v.item.settings_key()).or_default() += 1;
    }
    let (offboard_rows, offboard_errors) =
        crate::outline::offboard_decisions_json(board, &drc_violations);

    // [R3-48] Per-net ELECTRICAL PIECES. `+5V 3/15 unconnected` read like
    // "three little links left" when the net was really three separate
    // islands — one of them the regulator output that never reached the MCU.
    // `clusters` is the piece count and `cluster_pads` which pads are in each
    // (largest first). Board-wide even under --region: a piece is a property of
    // the whole net. The `unconnected` count's meaning is unchanged.
    let clusters = crate::connect::net_clusters(board);

    // §6.4 — `by_net` is a JSON OBJECT keyed by net NAME (so `by_net["GND"]`
    // resolves without a list scan + code→name mapping), and each entry carries
    // per-net `total` (connections needed = pads−1) and `routed` (total minus
    // the net's still-open ratsnest edges) — the fields that were None before.
    // `net`/`pads`/`unconnected` stay for back-compat with existing consumers.
    let mut by_net = serde_json::Map::new();
    for &(net, pads) in &counts {
        let net_unconn = rats_per_net.get(&net).copied().unwrap_or(0);
        let net_total = pads.saturating_sub(1);
        let net_routed = net_total.saturating_sub(net_unconn);
        let pieces = clusters.get(&net);
        by_net.insert(
            index.code_name(net),
            json!({
                "net": net,
                "name": index.code_name(net),
                "pads": pads,
                "unconnected": net_unconn,
                "total": net_total,
                "routed": net_routed,
                "clusters": pieces.map(|c| c.len()).unwrap_or(1),
                "cluster_pads": pieces.cloned().unwrap_or_default(),
            }),
        );
    }
    let by_net = Value::Object(by_net);
    // The split nets, most pieces first (ties by name) — the text summary and
    // the `split_nets` JSON list.
    let mut split: Vec<(String, &Vec<Vec<String>>)> = clusters
        .iter()
        .filter(|(n, c)| c.len() > 1 && counts.iter().any(|&(code, _)| code == **n))
        .map(|(n, c)| (index.code_name(*n), c))
        .collect();
    split.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));

    // R4-T4.1 — THE gate field. `drc_errors == 0` was being read as "is this
    // board clean?" and it is not that question: it says nothing about the
    // still-open connections, and nothing about a `via_dangling` WARNING, which
    // is a piece of copper the fab will etch. `clean` answers the question the
    // name asks, and `clean_blockers` says exactly what is in the way, so a
    // failing gate is actionable rather than just false.
    use kicad_drc::drc_rule::Severity;
    let mut warn_by_type: std::collections::BTreeMap<&str, usize> =
        std::collections::BTreeMap::new();
    let mut err_types: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for v in &drc_violations {
        match v.severity {
            Severity::Warning => *warn_by_type.entry(v.item.settings_key()).or_default() += 1,
            Severity::Error => {
                err_types.insert(v.item.settings_key());
            }
            _ => {}
        }
    }
    let copper_warnings: Vec<(&str, usize)> = warn_by_type
        .iter()
        .filter(|(k, _)| !is_cosmetic_warning(k))
        .map(|(k, n)| (*k, *n))
        .collect();
    let copper_warning_count: usize = copper_warnings.iter().map(|(_, n)| *n).sum();
    let mut clean_blockers: Vec<Value> = Vec::new();
    if unconnected > 0 {
        clean_blockers.push(json!({
            "what": "unconnected",
            "count": unconnected,
            "detail": format!("{unconnected} connection(s) still open — see `ratsnest`"),
        }));
    }
    if drc_errors > 0 {
        let detail: Vec<String> = err_types.iter().map(|k| k.to_string()).collect();
        clean_blockers.push(json!({
            "what": "drc_errors",
            "count": drc_errors,
            "detail": format!("{} — see `drc`", detail.join(", ")),
        }));
    }
    if copper_warning_count > 0 {
        let detail: Vec<String> =
            copper_warnings.iter().map(|(k, n)| format!("{k} x{n}")).collect();
        clean_blockers.push(json!({
            "what": "copper_warnings",
            "count": copper_warning_count,
            "detail": format!(
                "{} — a WARNING that is still real copper on the finished board",
                detail.join(", ")
            ),
        }));
    }
    let clean = clean_blockers.is_empty();

    // §3.3 — a read-only check mints NO tag; it annotates the CURRENT (HEAD)
    // tag's sidecar with the metrics it measured, and reports that tag.
    // R3-51 (J4) — a `--region`-scoped count is not the board's: record nothing
    // then (the tag is still reported), so history never shows a tile's numbers
    // as the whole board's.
    let current = crate::state_tag::annotate(
        board_path,
        if region.is_some() {
            json!({})
        } else {
            json!({
                "routed": routed,
                "connections": connections,
                "unconnected": unconnected,
                "drc_errors": drc_errors,
                "drc_warnings": drc_warnings,
            })
        },
    );

    if as_json {
        let mut doc = json!({
            "connections": connections,
            "routed": routed,
            "unconnected": unconnected,
            "track_len_mm": len,
            "vias": vias,
            "drc_errors": drc_errors,
            // R4-T4.1 — the sibling `drc_errors` always implied, and the gate
            // field itself. `clean` is the ONLY field that answers "is this
            // board ready?": zero DRC errors (connectivity included), zero
            // still-open connections, and no warning that leaves real copper
            // behind (a `via_dangling` does). `clean_blockers` names what is in
            // the way. Under `--region` the connection part is tile-scoped while
            // the DRC part stays board-wide, exactly as `drc_errors` already was.
            "drc_warnings": drc_warnings,
            "drc_by_type": drc_by_type,
            "clean": clean,
            "clean_blockers": clean_blockers,
            "by_net": by_net,
        });
        // Surface the tile when scoped so the agent sees its self-check is local
        // (and that the copper/DRC totals above remain board-wide).
        if let Some(Rect { x0, y0, x1, y1 }) = region {
            doc["region"] = json!([x0, y0, x1, y1]);
        }
        doc["split_nets"] = json!(split
            .iter()
            .map(|(n, c)| json!({
                "net": n,
                "clusters": c.len(),
                "sizes": c.iter().map(|p| p.len()).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>());
        doc["offboard_decisions"] = json!(offboard_rows);
        doc["drc_errors_on_declared_offboard"] = json!(offboard_errors);
        if let Some(t) = &current {
            doc["tag"] = json!(t);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let scope = if region.is_some() { " (region)" } else { "" };
        println!(
            "status{scope}: {routed}/{connections} routed, {unconnected} unconnected, \
             {len:.2} mm track, {vias} vias, {drc_errors} DRC errors, \
             {drc_warnings} DRC warnings",
            len = len
        );
        // R4-T4.1 — one unambiguous verdict line, so the text form cannot be
        // read as "green" off a 0 that only ever counted part of the board.
        if clean {
            println!("clean: YES (0 DRC errors, 0 open connections, no copper warnings)");
        } else {
            let why: Vec<String> = clean_blockers
                .iter()
                .map(|b| {
                    format!(
                        "{} ({})",
                        b["what"].as_str().unwrap_or("?"),
                        b["detail"].as_str().unwrap_or("")
                    )
                })
                .collect();
            println!("clean: NO — {}", why.join("; "));
        }
        // [R3-48] One line naming the nets that are in several electrically
        // separate pieces, with each piece's pad count (largest first). The
        // pads of each piece are in `--json` `by_net[NET].cluster_pads`.
        if !split.is_empty() {
            const SHOW: usize = 8;
            let parts: Vec<String> = split
                .iter()
                .take(SHOW)
                .map(|(n, c)| {
                    let sizes: Vec<String> = c.iter().map(|p| p.len().to_string()).collect();
                    format!("{n} {} pieces ({} pads)", c.len(), sizes.join("+"))
                })
                .collect();
            println!(
                "split nets: {}{} — pads per piece: --json by_net[NET].cluster_pads",
                parts.join(", "),
                if split.len() > SHOW { format!(", … {} more", split.len() - SHOW) } else { String::new() }
            );
        }
        if let Some(line) = crate::outline::offboard_decisions_line(&offboard_rows) {
            println!("{line}");
        }
        if let Some(t) = &current {
            println!("current: {t}");
        }
    }
}

/// A ratsnest edge as a JSON value (`{net,name,a,b,len_mm}`).
fn edge_json(e: &RatEdge) -> Value {
    json!({
        "net": e.net,
        "name": e.net_name,
        "a": { "ref": e.a.refdes, "pad": e.a.pin, "x": e.a.x_mm, "y": e.a.y_mm },
        "b": { "ref": e.b.refdes, "pad": e.b.pin, "x": e.b.x_mm, "y": e.b.y_mm },
        "len_mm": e.len_mm,
    })
}

/// `ratsnest` — the still-needed connections, optionally filtered to one net.
pub fn ratsnest_json(board: &Board, net_filter: Option<i32>, as_json: bool) {
    let edges: Vec<RatEdge> = ratsnest(board)
        .into_iter()
        .filter(|e| net_filter.map(|n| e.net == n).unwrap_or(true))
        .collect();

    if as_json {
        let arr: Vec<Value> = edges.iter().map(edge_json).collect();
        println!("{}", serde_json::to_string_pretty(&Value::Array(arr)).unwrap());
    } else {
        println!("ratsnest: {} unconnected connection(s)", edges.len());
        for e in &edges {
            println!(
                "  {} [{}]  {}.{} ({:.2},{:.2}) -> {}.{} ({:.2},{:.2})  {:.2} mm",
                e.net,
                e.net_name,
                e.a.refdes,
                e.a.pin,
                e.a.x_mm,
                e.a.y_mm,
                e.b.refdes,
                e.b.pin,
                e.b.x_mm,
                e.b.y_mm,
                e.len_mm
            );
        }
    }
}

/// The net NAME a pad carries (`""` if unconnected), via the shared `NetIndex`.
fn pad_net_name(board: &Board, f: usize, p: usize) -> String {
    let code = board.footprints[f].pads[p].connected.net_code;
    if code <= 0 {
        return String::new();
    }
    crate::netindex::NetIndex::build(board).code_name(code)
}

/// The copper layers a pad is on, as a comma-joined NAME list (e.g. `"F.Cu"` or
/// `"F.Cu,B.Cu"` for a through pad). Reads the pad's `layer_set`, filtered to
/// copper, in stack order.
fn pad_copper_layers(board: &Board, f: usize, p: usize) -> Vec<String> {
    use kicad_pcb::lset::Lset;
    // notes.md E4 — only the board's ENABLED copper: a through-hole pad's layer
    // set is `LSET::AllCuMask()` (all 32 copper ids), which listed
    // F.Cu,In1.Cu,…,In30.Cu,B.Cu on a 2-layer board.
    let ls = board.footprints[f].pads[p].padstack.layer_set & board.enabled_layers();
    ls.cu_stack()
        .into_iter()
        .filter(|&l| ls.test(l))
        .map(Lset::name)
        .collect()
}

/// `locate --ref R.1` — resolve a ref.pin to its mm position. §7.5: also report
/// the pad's NET and LAYER, the two facts the agents next reached for.
pub fn locate_ref(board: &Board, refdes: &str, pin: &str, as_json: bool) {
    let (f, p) = find_pad(board, refdes, pin)
        .unwrap_or_else(|| die(&format!("no pad {refdes}.{pin}")));
    let pos = pad_pos(board, f, p);
    let (x, y) = (iu_mm(pos.x), iu_mm(pos.y));
    let net = pad_net_name(board, f, p);
    let layers = pad_copper_layers(board, f, p);
    let layer = layers.join(",");
    // H3.1 — the unique form of the pad this spec RESOLVED to, so a caller who
    // asked for the ambiguous `J1.S1` is told it got `J1.S1#1`.
    let pad_ref = crate::load::pad_ref_string(board, f, p);
    if as_json {
        let doc = json!({
            "ref": refdes, "pin": pin, "pad_ref": pad_ref, "x": x, "y": y,
            "net": net, "layer": layer, "layers": layers,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("{pad_ref} at ({x:.3}, {y:.3}) mm  net={net} layer={layer}");
    }
}

/// Every board layer a pad occupies (copper AND technical: paste, mask, silk),
/// restricted to the layers the board enables. [H2.6] The copper-only list left
/// a paste-only / NPTH pad's `layer` field EMPTY, which read as "unknown".
fn pad_all_layers(board: &Board, f: usize, p: usize) -> Vec<String> {
    use kicad_pcb::lset::Lset;
    let ls = board.footprints[f].pads[p].padstack.layer_set & board.enabled_layers();
    ls.iter().map(Lset::name).collect()
}

/// A pad's `PAD_ATTRIB` as the `.kicad_pcb` spells it. [H2.6]
fn pad_type_name(pad: &kicad_pcb::pad::Pad) -> &'static str {
    use kicad_pcb::padstack::PadAttrib;
    match pad.attribute {
        PadAttrib::Pth => "thru_hole",
        PadAttrib::Smd => "smd",
        PadAttrib::Conn => "connect",
        PadAttrib::Npth => "np_thru_hole",
    }
}

/// §7.6 — `locate --ref U4` (whole footprint, no `.pin`): the footprint's
/// PLACEMENT (origin, rotation, side, courtyard + overall extents) and its pads.
///
/// [H2.6] The placement block is new. `locate` used to report pads only, so an
/// agent planning a fan-out — which needs to know where the part's origin is,
/// which way it is turned, and how much room its courtyard claims — had to
/// parse the `.kicad_pcb` itself. The pad rows are also self-explanatory now:
/// every row carries its `type` (smd / thru_hole / np_thru_hole / connect) and
/// its FULL layer list, so a paste-only thermal pad or an NPTH mounting hole no
/// longer shows up as a row with an empty pin, net and layer.
pub fn locate_footprint(board: &Board, refdes: &str, as_json: bool) {
    let f = board
        .footprints
        .iter()
        .position(|fp| fp.reference() == refdes)
        .unwrap_or_else(|| die(&format!("no footprint {refdes}")));
    let fp = &board.footprints[f];

    let mut pads = Vec::new();
    for p in 0..fp.pads.len() {
        let pad = &fp.pads[p];
        let pos = pad_pos(board, f, p);
        let (x, y) = (iu_mm(pos.x), iu_mm(pos.y));
        let pin = pad.number.clone();
        let net = pad_net_name(board, f, p);
        let cu = pad_copper_layers(board, f, p);
        let all = pad_all_layers(board, f, p);
        pads.push(json!({
            "pin": pin,
            // H3.1 — the UNIQUE reference for this pad (`J1.S1#2` when the
            // footprint has four pads numbered `S1`): what `route --from/--to`
            // must be given to address THIS pad rather than the first match.
            "ref": crate::load::pad_ref_string(board, f, p),
            "x": x,
            "y": y,
            "net": net,
            // `layer` stays the COPPER list (§7.5's contract); `layers` is every
            // layer the pad occupies and `copper` says whether it carries any.
            "layer": cu.join(","),
            "layers": all,
            "copper": !cu.is_empty(),
            "type": pad_type_name(pad),
            "rotation": pad.padstack.orientation.as_degrees(),
        }));
    }

    // --- placement: origin, rotation, side, courtyard, overall extent ---
    let (ox, oy) = (iu_mm(fp.pos.x), iu_mm(fp.pos.y));
    let rot = fp.orientation.as_degrees();
    let side = if fp.is_flipped() { "back" } else { "front" };
    let bbox = crate::place::footprint_bbox(fp);
    let rect4 = |r: &crate::geom::Rect| {
        json!([
            (r.x0 * 1000.0).round() / 1000.0,
            (r.y0 * 1000.0).round() / 1000.0,
            (r.x1 * 1000.0).round() / 1000.0,
            (r.y1 * 1000.0).round() / 1000.0
        ])
    };
    let crtyd = crate::place::footprint_courtyard_rect(fp);
    let crtyd_json = crtyd.as_ref().map(rect4).unwrap_or(Value::Null);

    if as_json {
        let doc = json!({
            "ref": refdes,
            "footprint": fp.fpid.format(),
            "at": [ox, oy],
            "rotation": rot,
            "side": side,
            "courtyard_mm": crtyd_json,
            "bbox_mm": rect4(&bbox),
            "pads": pads,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "{refdes} {}: origin ({ox:.3}, {oy:.3}) mm  rot {rot:.1}°  side {side}  {} pad(s)",
            fp.fpid.format(),
            pads.len()
        );
        match &crtyd {
            Some(c) => println!(
                "  courtyard ({:.3}, {:.3})-({:.3}, {:.3}) mm  {:.3} x {:.3} mm",
                c.x0, c.y0, c.x1, c.y1, c.width(), c.height()
            ),
            None => println!("  courtyard: none drawn (drc reports missing_courtyard)"),
        }
        println!(
            "  extent    ({:.3}, {:.3})-({:.3}, {:.3}) mm  (pads + graphics)",
            bbox.x0, bbox.y0, bbox.x1, bbox.y1
        );
        for pad in &pads {
            let pin = pad["pin"].as_str().unwrap_or("");
            // H3.1 — print the UNIQUE form so a duplicated number (`S1` x4) reads
            // as `J1.S1#1` … `J1.S1#4` and can be pasted straight into `route`.
            let uniq = pad["ref"].as_str().unwrap_or("");
            let pin_txt = if pin.is_empty() {
                "(unnumbered)".to_string()
            } else {
                uniq.strip_prefix(refdes).unwrap_or(uniq).to_string()
            };
            let net = pad["net"].as_str().unwrap_or("");
            let net_txt = if net.is_empty() { "(none)" } else { net };
            let layers = pad["layers"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(","))
                .unwrap_or_default();
            let layers_txt = if layers.is_empty() { "(none)".to_string() } else { layers };
            println!(
                "  {}{} at ({:.3}, {:.3}) mm  type={} net={} layers={}{}",
                refdes,
                pin_txt,
                pad["x"].as_f64().unwrap_or(0.0),
                pad["y"].as_f64().unwrap_or(0.0),
                pad["type"].as_str().unwrap_or(""),
                net_txt,
                layers_txt,
                if pad["copper"].as_bool().unwrap_or(false) { "" } else { "  (no copper)" },
            );
        }
    }
}

/// `locate --at x,y` — what is at a mm coordinate. §12: a POINT QUERY, not just
/// the nearest pad. We report the copper OCCUPANT at the point (the via or trace
/// segment whose body covers it, with its net + layer) AND, as before, the
/// nearest pad — so an agent asking "what's on net X at (x,y)?" gets a structured
/// answer instead of hand-parsing the file. `items` lists every occupant; the
/// first occupant's `net` is surfaced at the top level for the common case.
pub fn locate_at(board: &Board, x: f64, y: f64, as_json: bool) {
    let occupants = items_at(board, x, y);

    // The nearest pad (the historic answer), kept for context.
    let mut best: Option<(usize, usize, f64)> = None;
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, _) in fp.pads.iter().enumerate() {
            let pos = pad_pos(board, f, p);
            let dx = iu_mm(pos.x) - x;
            let dy = iu_mm(pos.y) - y;
            let d = (dx * dx + dy * dy).sqrt();
            if best.map(|b| d < b.2).unwrap_or(true) {
                best = Some((f, p, d));
            }
        }
    }
    let (f, p, dist) = best.unwrap_or_else(|| die("board has no pads"));
    let refdes = board.footprints[f].reference().to_string();
    let pin = board.footprints[f].pads[p].number.clone();
    let pos = pad_pos(board, f, p);
    let (px, py) = (iu_mm(pos.x), iu_mm(pos.y));

    if as_json {
        let mut doc = json!({
            "at": [x, y],
            "ref": refdes, "pin": pin, "x": px, "y": py, "dist_mm": dist,
            "items": occupants,
        });
        // Surface the first occupant's net/kind at the top level (the common
        // "what net is this point on?" question).
        if let Some(first) = occupants.first() {
            doc["net"] = first["net"].clone();
            doc[first["kind"].as_str().unwrap_or("item")] = json!(true);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else if let Some(first) = occupants.first() {
        println!(
            "({x:.3}, {y:.3}) is on {} net={} layer={} ({} occupant(s)); nearest pad {refdes}.{pin}, {dist:.3} mm away",
            first["kind"].as_str().unwrap_or("item"),
            first["net"].as_str().unwrap_or(""),
            first["layer"].as_str().unwrap_or(""),
            occupants.len(),
        );
    } else {
        println!(
            "nearest pad to ({x:.3}, {y:.3}): {refdes}.{pin} at ({px:.3}, {py:.3}) mm, {dist:.3} mm away (no trace/via at point)"
        );
    }
}

/// Every copper item (via or trace/arc segment) whose body covers (x, y) mm.
/// A via covers the point when it lies within the via radius; a segment when the
/// point is within half its width of the segment line. Each occupant is a JSON
/// `{kind, net, layer}` (kind ∈ via|segment|arc). The nearest-first order lets
/// the caller surface the dominant occupant. Used by `locate --at` (§12).
fn items_at(board: &Board, x: f64, y: f64) -> Vec<Value> {
    let idx = crate::netindex::NetIndex::build(board);
    let mut out: Vec<(f64, Value)> = Vec::new();
    for t in board.tracks.iter() {
        // `via_geom` carries the via's real padstack geometry to the row below.
        let mut via_geom: Option<crate::query::ViaGeometry> = None;
        let (kind, net_code, layer, hit_dist) = match t {
            TrackItem::Via(v) => {
                // [H2.1] The via's REAL diameter and layer pair, through the one
                // shared `query::ViaGeometry` that `dump` uses. This used to take
                // the hit RADIUS from `track.width` (the ROUTING width, not the
                // padstack diameter — so a 0.6 mm via was probed as a 0.2 mm one
                // and a point on its annulus reported "no trace/via at point")
                // and report the layer as a hardcoded `F.Cu<->B.Cu`, which is
                // simply wrong for a blind/buried via on a 4-layer board.
                // `locate --at` and `dump` now report the same numbers for one via.
                let g = crate::query::ViaGeometry::of(v);
                let c = v.track.start;
                let d = ((iu_mm(c.x) - x).powi(2) + (iu_mm(c.y) - y).powi(2)).sqrt();
                let r = g.diameter_mm.max(0.0) / 2.0;
                if d > r {
                    continue;
                }
                let span = g.layer_span();
                via_geom = Some(g);
                ("via", v.track.connected.net_code, span, d)
            }
            TrackItem::Track(s) => {
                let d = point_to_seg_mm(s.start, s.end, x, y);
                let r = iu_mm(s.width).max(0.0) / 2.0;
                if d > r {
                    continue;
                }
                let layer = kicad_pcb::lset::Lset::name(s.item.layer);
                ("segment", s.connected.net_code, layer, d)
            }
            TrackItem::Arc(a) => {
                let d = point_to_seg_mm(a.track.start, a.track.end, x, y);
                let r = iu_mm(a.track.width).max(0.0) / 2.0;
                if d > r {
                    continue;
                }
                let layer = kicad_pcb::lset::Lset::name(a.track.item.layer);
                ("arc", a.track.connected.net_code, layer, d)
            }
        };
        let net = if net_code > 0 { idx.code_name(net_code) } else { String::new() };
        let mut row = json!({ "kind": kind, "net": net, "layer": layer });
        if let Some(g) = via_geom {
            // The same fields, with the same names and values, `dump --json`
            // gives for this via.
            row["diameter_mm"] = json!(g.diameter_mm);
            row["drill_mm"] = json!(g.drill_mm);
            row["layers"] = json!([g.top, g.bottom]);
        }
        out.push((hit_dist, row));
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    out.into_iter().map(|(_, v)| v).collect()
}

/// Perpendicular mm distance from point (x, y) to the segment a→b (IU endpoints),
/// clamped to the segment ends. Used by the point query to test trace coverage.
fn point_to_seg_mm(a: kicad_math::vector2d::Vector2I, b: kicad_math::vector2d::Vector2I, x: f64, y: f64) -> f64 {
    let (ax, ay) = (iu_mm(a.x), iu_mm(a.y));
    let (bx, by) = (iu_mm(b.x), iu_mm(b.y));
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    if len2 <= f64::EPSILON {
        return ((x - ax).powi(2) + (y - ay).powi(2)).sqrt();
    }
    let t = (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0);
    let (px, py) = (ax + t * dx, ay + t * dy);
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

/// Shared DRC invocation — returns the resolved (marker) violations. `conflicts`
/// reuses this so an inter-net copper collision is judged by the exact same DRC
/// the `drc`/`status` commands report.
///
/// `fab` (the `--fab` value, e.g. `"jlcpcb"`) gates DRC against a fabrication
/// profile: a CLONE of the board is made, its `design_settings` minimums are
/// overwritten from the `FabProfile`, and DRC runs on the clone — the caller's
/// board is never mutated. With `fab` = `None` this is exactly the board-default
/// DRC.
///
/// The `board`-path overload [`run_drc`] additionally loads the board's sibling
/// `.kicad_pro` and passes it through so per-net-class clearance rules
/// (`NET_SETTINGS`) bind. This bare-board entry keeps `None` project.
// Live only in the test suite (the fab-gate tests exercise this no-project
// path), but kept as the documented bare-board DRC entry; flagged dead only in
// the non-test build, hence the cfg-gated allow. [review A9]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn run_drc(board: &Board, fab: Option<&str>) -> Vec<kicad_drc::ResolvedViolation> {
    run_drc_with_project(board, fab, None, false)
}

/// `run_drc` plus an explicit project JSON (the parsed `.kicad_pro`). The
/// project carries the net classes the DRC engine resolves per-net clearance
/// from — so a track legal under the board default class can violate under a
/// tighter per-net class. The `fab` profile (B1) and the project compose: fab
/// overrides the board's design-settings minimums on the clone first; the
/// project's `net_settings` then supplies the per-class rules. A project that
/// ALSO carries `board.design_settings.rules` minimums (e.g. written by
/// `init --fab` / `rules --fab`) would be applied on top by `prepare_drc` and
/// clobber the fab mins, so the profile is written into a clone of the project's
/// rules too (notes.md E3/E6) — `--fab` always gates at the profile.
pub(crate) fn run_drc_with_project(
    board: &Board,
    fab: Option<&str>,
    project: Option<&Value>,
    quick: bool,
) -> Vec<kicad_drc::ResolvedViolation> {
    run_drc_result_with_project(board, fab, project, quick).violations
}

/// Like [`run_drc_with_project`] but returns the full [`DrcRunResult`] — the
/// `violations`, the `unconnected` (`UNCONNECTED_ITEMS`) and `parity` sections
/// kept separate (mirroring the C++ `PCB_MARKER` split). The `drc` command
/// folds `violations` + `unconnected` for its listing so a clean copper DRC
/// cannot hide missing connections (matching KiCad's DRC report), while
/// `conflicts`/`status` keep consuming just `violations`.
pub(crate) fn run_drc_result_with_project(
    board: &Board,
    fab: Option<&str>,
    project: Option<&Value>,
    quick: bool,
) -> kicad_drc::run_all::DrcRunResult {
    run_drc_result_selected(board, fab, project, quick, kicad_drc::run_all::DrcProviderSet::ALL)
}

/// [`run_drc_result_with_project`] running only the `providers` DRC providers
/// (`DrcRunOptions::providers`), and building only the host inputs they use:
/// the `zone_connections` input belongs to Tier B. With
/// `DrcProviderSet::ALL` this IS `run_drc_result_with_project`.
pub(crate) fn run_drc_result_selected(
    board: &Board,
    fab: Option<&str>,
    project: Option<&Value>,
    quick: bool,
    providers: kicad_drc::run_all::DrcProviderSet,
) -> kicad_drc::run_all::DrcRunResult {
    use kicad_drc::drc_rule::Severity;
    use kicad_drc::run_all::{run_all_drc, DrcProvider, DrcRunOptions, DrcUnits};
    let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
    // Apply a fab profile to a clone so the on-disk board keeps its own mins.
    let storage;
    let project_storage: Option<Value>;
    let (target, project): (&Board, Option<&Value>) = match fab {
        Some(name) => {
            let profile = crate::fab_profiles::FabProfile::from_name(name);
            let mut b = board.clone();
            profile.apply_to(&mut b.design_settings);
            storage = b;
            // The project's rules overlay the board settings in `prepare_drc`;
            // put the profile there as well so it is not silently overridden.
            project_storage =
                project.map(|p| crate::fab_profiles::project_with_profile(Some(p), &profile));
            (&storage, project_storage.as_ref())
        }
        None => (board, project),
    };
    // Tier B `zone_connections` (STARVED_THERMAL) needs the zone filler's
    // inheritance-aware resolution + fill geometry, which `kicad-drc` cannot
    // depend on (cycle). The host (here) builds the input against the board's
    // stored fills. Skipped under `quick`, and when Tier B is not selected.
    let zone_connections = if quick || !providers.contains(DrcProvider::TierB) {
        None
    } else {
        kicad_drc::run_all::trace("zone_connections input: start");
        let zc = crate::zone::build_zone_connections_input(target, project);
        kicad_drc::run_all::trace("zone_connections input built");
        zc
    };
    let options = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: None,
        severity_mask: mask,
        quick,
        zone_connections,
        providers,
    };
    // Use `die` for consistency with the rest of the tool (the bare `.expect`
    // panicked with a useless message). The engine reports its errors as a
    // `Vec<String>`. [review metrics .expect]
    run_all_drc(target, project, crate::netclass::rules_text(project), &options)
        .unwrap_or_else(|e| die(&format!("DRC failed: {}", e.join("; "))))
}

/// Does a resolved violation touch the region rect — does ANY of its affected
/// items sit inside the (normalized) `x0,y0,x1,y1` mm box? `ResolvedViolation`
/// carries `affected: Vec<AffectedItem{ pos: (f64,f64) }>` (mm marker
/// positions), so `drc --region` is genuinely position-filterable: a violation
/// with no affected item in-tile is another cluster's problem.
fn violation_in_region(v: &kicad_drc::ResolvedViolation, region: Rect) -> bool {
    v.affected.iter().any(|a| {
        let (x, y) = a.pos;
        region.contains(x, y)
    })
}

/// `drc` — run DRC and report the violations (top ~50). With `region`
/// (x0,y0,x1,y1 mm) set, only violations whose marker position falls inside the
/// tile are reported — the cluster agent's local DRC self-check. With `fab`
/// (`--fab jlcpcb`) the board's mins are overridden by the fabrication profile
/// (on a clone) before DRC, so the report reflects the fab gate.
/// The affected items of a violation as `[{what,x,y}]` (rounded to µm), the same
/// located-anchor shape `conflicts --json` exposes — so a `drc --json` item is
/// localizable (§5.3) and the text line can carry an `@ (x,y)` (§5.2). Empty
/// when the violation carries no positioned items.
fn drc_affected_json(v: &kicad_drc::ResolvedViolation, owners: &OwnerIndex) -> Vec<Value> {
    v.affected
        .iter()
        .map(|a| {
            json!({
                "what": owners.label(a),
                "x": (a.pos.0 * 1000.0).round() / 1000.0,
                "y": (a.pos.1 * 1000.0).round() / 1000.0,
                "uuid": a.uuid,
            })
        })
        .collect()
}

/// uuid → "which footprint owns this graphic/text", for the silk violations
/// whose only description the DRC engine can give is `Graphic on F.Silkscreen`
/// (`kicad_drc::run_all::board_item_description`, the KiCad
/// `GetItemDescription` port — left untouched, so its parity is untouched).
/// Agents had to identify an overlapping reference designator from its
/// COORDINATES; now the row says which part it belongs to, which is also the
/// `--ref` that `pcbr text` takes.
///
/// The suffix is bracketed (`… [R20 reference]`), NOT " of R20", so it can never
/// be confused with the engine's own `Pad 1 of JP1 …` phrasing.
#[derive(Default)]
pub(crate) struct OwnerIndex {
    by_uuid: std::collections::HashMap<String, String>,
}

impl OwnerIndex {
    pub(crate) fn build(board: &Board) -> OwnerIndex {
        use kicad_pcb::footprint::FootprintGraphicItem;
        let mut by_uuid = std::collections::HashMap::new();
        for fp in &board.footprints {
            let r = fp.reference();
            if r.is_empty() {
                continue;
            }
            for f in &fp.fields {
                let kind = if f.is_reference() {
                    "reference"
                } else if f.is_value() {
                    "value"
                } else {
                    "field"
                };
                by_uuid.insert(f.text.item.uuid.as_string(), format!("{r} {kind}"));
            }
            for g in &fp.drawings {
                let id = match g {
                    FootprintGraphicItem::Shape(s) => s.item.uuid,
                    FootprintGraphicItem::Text(t) => t.item.uuid,
                    _ => continue,
                };
                by_uuid.insert(id.as_string(), format!("{r} graphic"));
            }
        }
        OwnerIndex { by_uuid }
    }

    /// ` [R20 reference]` when this item belongs to a footprint and the
    /// engine's own description does not already name one; empty otherwise.
    fn owner_suffix(&self, a: &kicad_drc::report::AffectedItem) -> String {
        match self.by_uuid.get(&a.uuid) {
            Some(owner) if !a.description.contains(" of ") => format!(" [{owner}]"),
            _ => String::new(),
        }
    }

    /// The affected item's description, with its owning footprint appended when
    /// the engine's description does not already name one.
    pub(crate) fn label(&self, a: &kicad_drc::report::AffectedItem) -> String {
        format!("{}{}", a.description, self.owner_suffix(a))
    }
}

/// The `--limit` cap applied to the detail rows of `drc`/`conflicts` (§5.7):
/// `None` keeps the historic ~50-row cap, `Some(n)` shows at most `n`.
fn detail_cap(limit: Option<usize>) -> usize {
    limit.unwrap_or(50)
}

/// The severity rank the detail rows are ordered by BEFORE the `--limit` cap
/// (notes.md E10): Errors first, then Warnings, then anything else. The sort
/// using it is STABLE, so rows keep DRC-engine order within one severity. Without
/// this, 43 silk warnings emitted early could evict every `unconnected_items`
/// error from a capped listing while the scalars still counted them.
pub(crate) fn severity_rank(s: kicad_drc::drc_rule::Severity) -> u8 {
    use kicad_drc::drc_rule::Severity;
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        _ => 2,
    }
}

/// The explicit reporting SCOPE of a `drc`/`conflicts` count (§5.1): what the
/// `count` includes, so two surfaces that count different things say so in the
/// payload instead of leaving an agent to reconcile two numbers by hand. Both
/// commands emit the SAME shape:
///
/// * `counts` — a stable token: `all_violations` (drc) or
///   `inter_net_copper_collisions` (conflicts).
/// * `types` — the DRC type keys counted, or `null` for every type.
/// * `includes_unconnected` — whether `unconnected_items` rows are in `count`.
/// * `quick` / `region` — the check subset and tile the count was taken over.
///
/// So `conflicts.count == Σ drc.by_type[t] for t in conflicts.scope.types` on the
/// same board (plain `drc`, no `--quick`/`--region`/`--fab`).
pub(crate) fn scope_json(
    counts: &str,
    types: Option<&[&str]>,
    includes_unconnected: bool,
    quick: bool,
    region: Option<Rect>,
) -> Value {
    json!({
        "counts": counts,
        "types": types.map(|t| json!(t)).unwrap_or(Value::Null),
        "includes_unconnected": includes_unconnected,
        "quick": quick,
        "region": region.map(|Rect { x0, y0, x1, y1 }| json!([x0, y0, x1, y1])).unwrap_or(Value::Null),
    })
}

/// §5.3 — anchor each `unconnected_items` violation at its two ratsnest endpoints.
///
/// The DRC connectivity provider (`kicad-drc` `report_unconnected`) emits one
/// `unconnected_items` item per KiCad ratsnest edge but, lacking the node's parent
/// item, attaches NO affected items — so `drc --json` gave `"at": []`, the text line
/// had no `@ (x,y)`, and `--region` could never select one. The provider iterates
/// `ConnectivityData::ratsnest_for_net(net).rn_edges` for net `1..net_count`, in
/// order; we rebuild the same connectivity on the same board and walk the SAME
/// sequence, pairing the i-th edge with the i-th unconnected item. The pairing is
/// verified per item against the `(net NAME)` suffix of the item's message, and is
/// abandoned entirely (items left unlocated, never mislocated) if the edge and
/// item counts disagree. Each endpoint is described as the pad sitting at that
/// ratsnest node (`Pad N of REF [NET]`), else as a bare ratsnest anchor.
fn locate_unconnected(board: &Board, unconnected: &mut [kicad_drc::ResolvedViolation]) {
    use kicad_connectivity::ConnectivityData;
    if unconnected.is_empty() {
        return;
    }
    let data = ConnectivityData::build(board);
    let mut edges = Vec::new();
    for net in 1..data.net_count() as i32 {
        let Some(rn) = data.ratsnest_for_net(net) else { continue };
        let name = data.net_name_for_code(net).map(str::to_string);
        for e in &rn.rn_edges {
            edges.push((net, name.clone(), rn.nodes[e.source].pos, rn.nodes[e.target].pos));
        }
    }
    if edges.len() != unconnected.len() {
        return;
    }
    let describe = |net: i32, name: &Option<String>, pos: kicad_math::vector2d::Vector2I| {
        let net_label = name.clone().unwrap_or_default();
        for (f, fp) in board.footprints.iter().enumerate() {
            for (p, pad) in fp.pads.iter().enumerate() {
                if pad.connected.net_code != net {
                    continue;
                }
                let pp = pad_pos(board, f, p);
                if (pp.x - pos.x).abs() <= 1 && (pp.y - pos.y).abs() <= 1 {
                    return kicad_drc::report::AffectedItem {
                        uuid: pad.item.uuid.as_string(),
                        description: format!("Pad {} of {} [{net_label}]", pad.number, fp.reference()),
                        pos: (iu_mm(pos.x), iu_mm(pos.y)),
                    };
                }
            }
        }
        kicad_drc::report::AffectedItem {
            uuid: String::new(),
            description: format!("ratsnest anchor [{net_label}]"),
            pos: (iu_mm(pos.x), iu_mm(pos.y)),
        }
    };
    for (v, (net, name, a, b)) in unconnected.iter_mut().zip(&edges) {
        if !v.affected.is_empty() {
            continue;
        }
        if let Some(n) = name {
            if !v.item.error_message().ends_with(&format!("(net {n})")) {
                continue;
            }
        }
        v.affected = vec![describe(*net, name, *a), describe(*net, name, *b)];
    }
}

#[allow(clippy::too_many_arguments)]
pub fn drc(
    board: &Board,
    board_path: &str,
    region: Option<Rect>,
    fab: Option<&str>,
    project: Option<&Value>,
    limit: Option<usize>,
    as_json: bool,
    quick: bool,
    // `Some(width)` = `--floor` (with `--floor-width` when the inner is Some).
    floor: Option<Option<i32>>,
) {
    use kicad_drc::drc_rule::Severity;
    let mut result = run_drc_result_with_project(board, fab, project, quick);
    // Footprint/pad clearance overrides that silently replace a larger rule.
    let overrides = crate::rule_probe::override_warnings(board, project);
    // `--floor`: pads no routing can connect under the rules.
    let floor_rows = floor.map(|w| {
        let width = w.unwrap_or_else(|| {
            let mut bds = board.design_settings.clone();
            if let Some(doc) = project {
                kicad_drc::board_adapter::apply_project_design_settings(&mut bds, doc);
            }
            bds.track_min_width
        });
        (width, crate::rule_probe::package_floor(board, project, None, width))
    });
    // §5.3 — give each `unconnected_items` row its two ratsnest endpoints (the
    // engine emits them unlocated), BEFORE the region filter so `--region` can
    // select them too.
    locate_unconnected(board, &mut result.unconnected);
    // Fold the `unconnected` (UNCONNECTED_ITEMS) section into the listing so a
    // clean copper DRC cannot hide missing connections — KiCad's DRC report
    // surfaces both. `conflicts`/`status` keep consuming `violations` only.
    let all: Vec<&kicad_drc::ResolvedViolation> =
        result.violations.iter().chain(result.unconnected.iter()).collect();
    let mut violations: Vec<&kicad_drc::ResolvedViolation> = all
        .into_iter()
        .filter(|v| region.map(|r| violation_in_region(v, r)).unwrap_or(true))
        .collect();
    // notes.md E10 — Errors before Warnings BEFORE the cap (stable within a
    // severity), so a capped listing can never drop an error while showing a
    // warning.
    violations.sort_by_key(|v| severity_rank(v.severity));
    let count = violations.len();
    // §5.5 — split the headline into errors vs warnings so a board with only
    // Warnings does not read as "N violation(s)" (which hid the 0-errors fact).
    let errors = violations.iter().filter(|v| v.severity == Severity::Error).count();
    let warnings = violations.iter().filter(|v| v.severity == Severity::Warning).count();
    // §6.5 — a green DRC must not hide an INCOMPLETE board: carry the still-open
    // ratsnest (connection) count so "drc 0" can't pass for "board done". Uses the
    // same HONEST physical ratsnest `status` reports (so a floating GND pad is
    // surfaced here too, not masked).
    let unrouted = ratsnest(board).len();
    // notes.md E2 — vias with no annular ring are invisible to every clearance
    // check (and `--quick` skips the via-size check entirely), so the counts
    // above may be masking real violations. Surfaced independently of the rules.
    let degenerate = crate::vias::degenerate_vias(board);
    // notes.md E3 — a cheap value diff (no second DRC run): which board minimums
    // the fab profile loosens.
    let relaxed = fab
        .map(|name| {
            crate::fab_profiles::relaxations(&crate::fab_profiles::FabProfile::from_name(name), board, project)
        })
        .unwrap_or_default();
    // Which footprint owns each graphic/text item, so a silk violation names its
    // part instead of only a coordinate. [H1.5]
    let owners = OwnerIndex::build(board);
    // [R3-44] Parts declared deliberate board-edge parts (`outline
    // --allow-offboard`): their EDGE violations are annotated with the decision
    // — never removed, never un-counted.
    let declared = crate::outline::declared_offboard(board);
    let fp_owners = crate::outline::FootprintOwners::build(board);
    let accepted = |v: &kicad_drc::ResolvedViolation| {
        crate::outline::offboard_annotation(v, &fp_owners, &declared)
    };
    let accepted_errors = violations
        .iter()
        .filter(|v| v.severity == Severity::Error && accepted(v).is_some())
        .count();
    let accepted_warnings = violations
        .iter()
        .filter(|v| v.severity == Severity::Warning && accepted(v).is_some())
        .count();
    let cap = detail_cap(limit);
    let shown_n = count.min(cap);
    let truncated = shown_n < count;
    let shown = violations.iter().take(cap);
    // Per-type totals over the FULL (uncapped) set, so a consumer can restrict
    // the drc count to another surface's declared scope (§5.1) even when the
    // listing is capped.
    let mut by_type: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for v in &violations {
        *by_type.entry(v.item.settings_key()).or_default() += 1;
    }
    // Per-governing-rule totals (KiCad's "(<rule> clearance …)" message part),
    // the comparison key against a KiCad DRC report of the same rule file.
    let mut by_rule: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for v in &violations {
        if let Some(rule) = &v.item.violating_rule {
            *by_rule.entry(format!("{}: {rule}", v.item.settings_key())).or_default() += 1;
        }
    }

    // §3.3 — annotate the CURRENT (HEAD) tag with the measured DRC breakdown
    // (a check mints no tag); report that tag alongside the result.
    // R3-51 (J4) — `--region` filters and `--quick` skips checks: neither count
    // is the board's DRC, so record nothing on the tag (it is still reported).
    let current = crate::state_tag::annotate(
        board_path,
        if region.is_some() || quick {
            json!({})
        } else {
            json!({ "drc_errors": errors, "drc_warnings": warnings, "unrouted": unrouted })
        },
    );

    if as_json {
        let arr: Vec<Value> = shown
            .map(|v| {
                // `comment` is the spec'd field (the user's exclusion note,
                // empty for fresh violations); `type`/`message` carry the
                // actually-informative DRC text from the item; `at` localizes
                // it (the positions `conflicts --json` also surfaces).
                let mut row = json!({
                    "severity": format!("{:?}", v.severity),
                    "comment": v.comment,
                    "type": v.item.settings_key(),
                    "message": v.item.error_message(),
                    "at": drc_affected_json(v, &owners),
                });
                // The rule that set the violated constraint (a `.kicad_dru`
                // rule name, a netclass, or "board setup constraints").
                if let Some(rule) = &v.item.violating_rule {
                    row["rule"] = json!(rule);
                }
                if let Some((r, reason)) = accepted(v) {
                    row["declared_offboard"] = json!({ "ref": r, "reason": reason });
                }
                row
            })
            .collect();
        let mut doc = json!({
            "count": count,
            "errors": errors,
            "warnings": warnings,
            // §6.5 completeness signal: a clean (count:0) DRC still reports how
            // many connections remain unrouted, so the gate reflects done-ness.
            "unrouted": unrouted,
            "unconnected": unrouted,
            "complete": unrouted == 0,
            // notes.md E10 — the listing is capped at `limit` rows (errors first);
            // `shown` rows are in `violations`, `truncated` says whether any were
            // left out. `count`/`errors`/`warnings`/`by_type` are always totals.
            "shown": shown_n,
            "truncated": truncated,
            "limit": cap,
            "by_type": by_type,
            "by_rule": by_rule,
            // §11.1 — the rule sources in effect: the sibling project (net
            // classes, board-setup overrides) and the sibling `.kicad_dru`.
            "rules": {
                "project": Some(crate::netclass::project_path_for(board_path))
                    .filter(|p| p.exists())
                    .map(|p| p.to_string_lossy().into_owned()),
                "rule_file": crate::netclass::rules_file(project),
            },
            "scope": scope_json("all_violations", None, true, quick, region),
            "violations": arr,
        });
        if let Some(Rect { x0, y0, x1, y1 }) = region {
            doc["region"] = json!([x0, y0, x1, y1]);
        }
        if !declared.is_empty() {
            // Still inside `errors`/`warnings`; this says how many of them are
            // the documented consequence of a declared edge part.
            doc["declared_offboard"] = json!(declared);
            doc["declared_offboard_errors"] = json!(accepted_errors);
            doc["declared_offboard_warnings"] = json!(accepted_warnings);
        }
        if let Some(name) = fab {
            doc["fab"] = json!(name);
            // notes.md E3 — the profile REPLACES the board's minimums; list each
            // one it loosens (board value vs profile value) so `--fab`'s pass is
            // never mistaken for a plain `drc` pass. Empty = no relaxation.
            doc["fab_relaxes"] = json!(relaxed
                .iter()
                .map(|r| json!({ "constraint": r.key, "board_mm": r.board_mm, "profile_mm": r.profile_mm }))
                .collect::<Vec<_>>());
        }
        if !degenerate.is_empty() {
            doc["degenerate_vias"] = json!(degenerate.iter().map(|d| d.to_json()).collect::<Vec<_>>());
            doc["degenerate_vias_warning"] = json!(crate::vias::DEGENERATE_MASKING_NOTE);
        }
        doc["clearance_overrides"] =
            json!(overrides.iter().map(|o| o.to_json()).collect::<Vec<_>>());
        if let Some((width, rows)) = &floor_rows {
            let pads: std::collections::BTreeSet<&str> =
                rows.iter().map(|r| r.pad.as_str()).collect();
            doc["floor"] = json!({
                "width_mm": iu_mm(*width),
                "pads": pads.len(),
                "rows": rows.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
            });
        }
        if let Some(t) = &current {
            doc["tag"] = json!(t);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let scope = if region.is_some() { " (region)" } else { "" };
        let gate = fab.map(|f| format!(" [fab: {f}]")).unwrap_or_default();
        // §11.1 — name the rules source so the answer isn't silently dependent
        // on the sibling project: WARN when no `.kicad_pro` is present (so
        // board-default rules apply), else note the project is in effect.
        let has_pro = crate::netclass::project_path_for(board_path).exists();
        let rules = match (has_pro, crate::netclass::rules_file(project)) {
            (true, Some(f)) => format!(" (rules: sibling .kicad_pro net classes + {f})"),
            (false, Some(f)) => format!(" (rules: {f}; no .kicad_pro — default project)"),
            (true, None) => " (rules: sibling .kicad_pro net classes)".to_string(),
            (false, None) => {
                " (no .kicad_pro project — board-default netclass rules in effect)".to_string()
            }
        };
        println!("drc{scope}{gate}: {errors} error(s), {warnings} warning(s){rules}");
        // §5.1 — state what the count covers (conflicts counts a subset).
        println!(
            "  scope: {} DRC rule types{} + unconnected_items{} (conflicts counts only the \
             inter-net copper collision types)",
            if quick { "the --quick clearance/connectivity subset of" } else { "all" },
            if region.is_some() { " in region" } else { "" },
            if region.is_some() { " in region" } else { "" },
        );
        if let (Some(name), false) = (fab, relaxed.is_empty()) {
            let list: Vec<String> = relaxed
                .iter()
                .map(|r| format!("{} {} -> {} mm", r.key, r.board_mm, r.profile_mm))
                .collect();
            println!(
                "  NOTE: --fab {name} RELAXES the board's own minimums ({}); this gate is looser than \
                 plain `drc` for those, so passing it does not imply a plain `drc` pass. To make the \
                 profile the board's own rules: `pcbr rules --board B --fab {name}`.",
                list.join(", ")
            );
        }
        crate::vias::print_degenerate_warning(&degenerate);
        for o in &overrides {
            println!("  WARNING clearance override: {}", o.one_line());
        }
        if let Some((width, rows)) = &floor_rows {
            let parts: std::collections::BTreeSet<&str> =
                rows.iter().map(|r| r.pad.split('.').next().unwrap_or("")).collect();
            println!(
                "  package floor ({:.3} mm track): {} pad(s) in {} part(s) cannot be connected \
                 by any routing under these rules{}",
                iu_mm(*width),
                rows.len(),
                parts.len(),
                if rows.is_empty() { "" } else { ":" }
            );
            for r in rows {
                let value =
                    if r.part_value.is_empty() { String::new() } else { format!(" ({})", r.part_value) };
                println!("    {}{value}: {}", r.pad, r.one_line());
            }
        }
        if !declared.is_empty() {
            let list: Vec<String> = declared
                .iter()
                .map(|(r, why)| if why.is_empty() { r.clone() } else { format!("{r} \"{why}\"") })
                .collect();
            println!(
                "  declared offboard (outline --allow-offboard): {} — {accepted_errors} error(s) / \
                 {accepted_warnings} warning(s) above are on them (still counted, marked [declared offboard])",
                list.join(", ")
            );
        }
        for v in shown {
            let msg = if v.comment.is_empty() {
                v.item.error_message()
            } else {
                v.comment.clone()
            };
            // §5.2 — carry an `@ (x,y)` on each located line (the marker anchor),
            // so a violation like `tracks_crossing` is actionable from the text.
            let loc = v
                .affected
                .first()
                .map(|a| format!(" @ ({:.3}, {:.3})", a.pos.0, a.pos.1))
                .unwrap_or_default();
            // `[R20 reference]` on a silk violation, so the text line names the
            // part to fix (`pcbr text --ref R20 …`) and not only a coordinate.
            // Taken from whichever affected item HAS an owner: a
            // silk_edge_clearance pairs the Edge.Cuts graphic (no owner) with
            // the offending silk. [H1.5]
            let owner = v
                .affected
                .iter()
                .map(|a| owners.owner_suffix(a))
                .find(|s| !s.is_empty())
                .unwrap_or_default();
            let decl = accepted(v)
                .map(|(r, _)| format!(" [declared offboard: {r}]"))
                .unwrap_or_default();
            println!("  [{:?}] {} — {}{loc}{owner}{decl}", v.severity, v.item.settings_key(), msg);
        }
        if truncated {
            println!(
                "  … {} more not shown: listed {shown_n} of {count} (errors first; --limit N to change)",
                count - shown_n
            );
        }
        if let Some(t) = &current {
            println!("current: {t}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `close_nets.kicad_pcb`: two pads on different nets with a 0.1 mm gap —
    /// legal at the board default (clearance 0) but a JLCPCB-class clearance
    /// (0.127 mm) flags it. Exercises the full `run_drc(board, fab)` path.
    fn close_nets() -> Board {
        let path =
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/close_nets.kicad_pcb");
        let bytes = std::fs::read(path).expect("close_nets fixture");
        kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, path)
            .expect("parse close_nets")
    }

    fn clearance_count(v: &[kicad_drc::ResolvedViolation]) -> usize {
        v.iter().filter(|x| x.item.settings_key() == "clearance").count()
    }

    #[test]
    fn fab_gate_tightens_clearance() {
        let board = close_nets();

        // Board defaults: the 0.1 mm gap is legal.
        assert_eq!(
            clearance_count(&run_drc(&board, None)),
            0,
            "board-default DRC must pass the 0.1 mm two-net gap"
        );

        // --fab jlcpcb (clearance 0.127 mm): the gap now violates.
        assert_eq!(
            clearance_count(&run_drc(&board, Some("jlcpcb"))),
            1,
            "--fab jlcpcb must flag the 0.1 mm two-net gap"
        );

        // --fab standard equals the board defaults -> still clean.
        assert_eq!(
            clearance_count(&run_drc(&board, Some("standard"))),
            0,
            "--fab standard must match board defaults (no extra violations)"
        );
    }

    #[test]
    fn fab_gate_does_not_mutate_caller_board() {
        let board = close_nets();
        let before = board.design_settings.min_clearance;
        let _ = run_drc(&board, Some("jlcpcb"));
        assert_eq!(
            board.design_settings.min_clearance, before,
            "run_drc(--fab) must not mutate the caller's board (it clones)"
        );
    }

    /// A project JSON carrying a Power class (clearance 0.3 mm) assigned to N1
    /// and N2. Built via the same `kicad-settings::NetSettings` serializer that
    /// `netclass::netclass` writes to `.kicad_pro`, so this exercises the exact
    /// project format pcbr produces.
    fn power_project_json() -> Value {
        use kicad_settings::json_settings::{JsonSettings, SettingsLoc};
        use kicad_settings::net_settings::{NetClass, NetSettings};
        let mut parent = JsonSettings::new("proj", SettingsLoc::Project, 3);
        parent.load_from_string(r#"{"meta":{"version":3}}"#).unwrap();
        let mut ns = NetSettings::new("net_settings");
        ns.load_from_parent(&parent);
        let mut power = NetClass::new("Power");
        power.priority = 0;
        power.track_width = Some(0.4);
        power.clearance = Some(0.3);
        ns.netclasses.update(|m| {
            m.insert("Power".to_string(), power);
        });
        ns.netclass_label_assignments.update(|m| {
            m.entry("N1".to_string()).or_default().insert("Power".to_string());
            m.entry("N2".to_string()).or_default().insert("Power".to_string());
        });
        ns.save_to_parent(&mut parent, true);
        let text = parent.save_to_string(true).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// B2: a copper pair (N1/N2, 0.1 mm gap) that is LEGAL under the board
    /// default class VIOLATES once both nets are in a Power class with a 0.3 mm
    /// clearance — the project JSON binds in DRC via `run_all_drc(.., Some(..))`.
    #[test]
    fn netclass_clearance_binds_in_drc() {
        let board = close_nets();
        let project = power_project_json();

        // No project: the 0.1 mm gap is legal (board default clearance 0).
        assert_eq!(
            clearance_count(&run_drc_with_project(&board, None, None, false)),
            0,
            "board-default DRC must pass the 0.1 mm two-net gap"
        );

        // Power class (0.3 mm clearance) on N1+N2: the gap now violates.
        assert_eq!(
            clearance_count(&run_drc_with_project(&board, None, Some(&project), false)),
            1,
            "the Power-class 0.3 mm clearance must flag the 0.1 mm gap"
        );
    }

    /// B2 control: a net NOT in the tighter class stays clean. We assign only N1
    /// (not N2) to Power, so the pair-clearance between N1 and N2 is governed by
    /// the WORSE of the two nets' classes — which is still Power (0.3 mm), so it
    /// flags. To get a true negative control we use a project where the Power
    /// class exists but neither close net is assigned to it: the pair stays on
    /// the project's Default class (clearance 0.2 mm > 0.1 mm gap → still flags).
    /// So the meaningful "control" is the board-DEFAULT path (no project), which
    /// the test above already asserts stays clean. Here we additionally confirm
    /// the default class in a written project (0.2 mm) is itself enforced — i.e.
    /// the project path is not silently no-op'ing clearances.
    #[test]
    fn default_class_in_project_is_enforced() {
        use kicad_settings::json_settings::{JsonSettings, SettingsLoc};
        use kicad_settings::net_settings::NetSettings;
        let board = close_nets();
        // A project with ONLY the default class (0.2 mm) and no assignments.
        let mut parent = JsonSettings::new("proj", SettingsLoc::Project, 3);
        parent.load_from_string(r#"{"meta":{"version":3}}"#).unwrap();
        let mut ns = NetSettings::new("net_settings");
        ns.load_from_parent(&parent);
        ns.save_to_parent(&mut parent, true);
        let project: Value =
            serde_json::from_str(&parent.save_to_string(true).unwrap()).unwrap();

        // The default class clearance (0.2 mm) > the 0.1 mm gap → one violation.
        assert_eq!(
            clearance_count(&run_drc_with_project(&board, None, Some(&project), false)),
            1,
            "the project Default class (0.2 mm) must enforce its clearance"
        );
    }

    /// REGRESSION: `conflicts` (`count_conflicts`) MUST thread the sibling
    /// project's net classes, exactly like `drc`. The bug shipped a shorted board
    /// because `conflicts` ran the DRC with `None` and so missed every
    /// project-dependent inter-net copper collision — it reported 0 while `drc`,
    /// which threads the project, found the violation. Same close-nets fixture as
    /// the clearance tests: a 0.1 mm two-net gap, legal at the board default but
    /// flagged by the project's 0.3 mm Power-class clearance.
    #[test]
    fn conflicts_count_threads_project_netclasses() {
        let board = close_nets();
        let project = power_project_json();
        // OLD behaviour (no project): the project-dependent collision is INVISIBLE.
        assert_eq!(
            crate::conflicts::count_conflicts(&board, None),
            0,
            "no project: the 0.1 mm two-net gap is legal at the board default"
        );
        // FIXED: with the project threaded, the Power-class 0.3 mm clearance flags
        // it — `conflicts` now agrees with `drc`. (With the old `run_drc(_, None)`
        // this returns 0, the exact bug this test guards.)
        assert_eq!(
            crate::conflicts::count_conflicts(&board, Some(&project)),
            1,
            "conflicts MUST honor the project net classes (the bug: it passed None)"
        );
    }
}
