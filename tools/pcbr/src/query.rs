//! Read-only board-GEOMETRY queries — the structured discovery surface the
//! routing agents kept hand-rolling in Python against the raw `.kicad_pcb`.
//!
//! - `list`  (§7.8) — an inventory of the board's refs and nets, so an agent can
//!   discover what to route/locate without grepping the file.
//! - `dump`  (§12)  — a net's LAID geometry (every segment/arc/via on it), the
//!   intended-vs-actual copper path agents extracted by hand ~15×/run. (Distinct
//!   from `ratsnest --net X`, which lists only the UNCONNECTED edges.)
//! - `zones` (§12)  — enumerate the board's zones / filled pours (net, layer, and
//!   each layer's FILL POLYGON count), for the GND-island point-in-polygon
//!   checks agents ran by hand. (Distinct from the `zone` command, which ADDS a
//!   pour; this only READS — and from `islands`, which counts ELECTRICAL
//!   islands; see the `filled_polygons` comment in `zones`.)
//!
//! All three are non-mutating: they load, report, and never write the board.

use serde_json::{json, Value};

use kicad_pcb::board::TrackItem;
use kicad_pcb::lset::Lset;
use kicad_pcb::PcbLayerId;

use crate::load::{iu_mm, load};
use crate::netindex::NetIndex;

/// `list` (§7.8) — enumerate the board's refs (footprints) and nets so an agent
/// can DISCOVER what to operate on. Refs report their pad count; nets report
/// their pad count too (the routing-relevant size).
pub fn list(board_path: &str, as_json: bool) {
    let board = load(board_path);
    let idx = NetIndex::build(&board);

    let mut refs: Vec<Value> = board
        .footprints
        .iter()
        .map(|fp| json!({ "ref": fp.reference(), "pads": fp.pads.len() }))
        .collect();
    refs.sort_by(|a, b| a["ref"].as_str().cmp(&b["ref"].as_str()));

    let nets: Vec<Value> = idx
        .pad_counts_by_name()
        .into_iter()
        .map(|(name, pads)| json!({ "net": name, "pads": pads }))
        .collect();

    if as_json {
        let doc = json!({
            "refs": refs,
            "nets": nets,
            "ref_count": refs.len(),
            "net_count": nets.len(),
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        // [H2.8] The text form carries the PAD COUNTS the `--help` promises —
        // it used to print bare names, so an agent that did not pass `--json`
        // silently lost the one number the command exists to give. Each entry
        // is `NAME(pads)`.
        println!("{} ref(s), {} net(s)", refs.len(), nets.len());
        print!("refs:");
        for r in &refs {
            print!(" {}({})", r["ref"].as_str().unwrap_or(""), r["pads"].as_u64().unwrap_or(0));
        }
        println!();
        print!("nets:");
        for n in &nets {
            print!(" {}({})", n["net"].as_str().unwrap_or(""), n["pads"].as_u64().unwrap_or(0));
        }
        println!();
    }
}

/// `dump --net N` (§12) — enumerate the net's LAID copper geometry: every
/// segment, arc and via carrying the net, with mm endpoints / centre, width and
/// layer. The structured form of what agents regex'd out of the file.
pub fn dump(board_path: &str, net: &str, as_json: bool) {
    let board = load(board_path);
    let idx = NetIndex::build(&board);
    let code = idx.resolve(net);
    let name = idx.code_to_name_or(code, net);

    let mut items: Vec<Value> = Vec::new();
    let mut segs = 0usize;
    let mut arcs = 0usize;
    let mut vias = 0usize;
    for t in board.tracks.iter() {
        if track_net(t) != code {
            continue;
        }
        match t {
            TrackItem::Track(s) => {
                segs += 1;
                items.push(json!({
                    "kind": "segment",
                    "start": [iu_mm(s.start.x), iu_mm(s.start.y)],
                    "end": [iu_mm(s.end.x), iu_mm(s.end.y)],
                    "width_mm": iu_mm(s.width),
                    "layer": Lset::name(s.item.layer),
                }));
            }
            TrackItem::Arc(a) => {
                arcs += 1;
                items.push(json!({
                    "kind": "arc",
                    "start": [iu_mm(a.track.start.x), iu_mm(a.track.start.y)],
                    "mid": [iu_mm(a.mid.x), iu_mm(a.mid.y)],
                    "end": [iu_mm(a.track.end.x), iu_mm(a.track.end.y)],
                    "width_mm": iu_mm(a.track.width),
                    "layer": Lset::name(a.track.item.layer),
                }));
            }
            TrackItem::Via(v) => {
                vias += 1;
                let (top, bot) = v.layer_pair();
                // [H2.1] A via's diameter is its PADSTACK size, not
                // `track.width` — `PCB_VIA` inherits `PCB_TRACK` but keeps its
                // copper diameter in the padstack (`PCB_VIA::GetWidth(layer)`)
                // and its hole in `padstack.drill` (`GetDrillValue`). `dump`
                // used to print `track.width` (the routing track width, e.g.
                // 0.200) for every via, so a 0.6/0.3 via reported `d=0.200` and
                // agents re-read the board file to check their vias were real.
                let dia = v.width(top.unwrap_or(PcbLayerId::FCu));
                items.push(json!({
                    "kind": "via",
                    "at": [iu_mm(v.track.start.x), iu_mm(v.track.start.y)],
                    "diameter_mm": iu_mm(dia),
                    "drill_mm": v.drill_value().map(iu_mm),
                    "layers": [
                        top.map(Lset::name).unwrap_or_default(),
                        bot.map(Lset::name).unwrap_or_default(),
                    ],
                }));
            }
        }
    }

    if as_json {
        let doc = json!({
            "net": name,
            "code": code,
            "segments": segs,
            "arcs": arcs,
            "vias": vias,
            "items": items,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "dump net {name} [{code}]: {segs} segment(s), {arcs} arc(s), {vias} via(s)"
        );
        // notes.md F4 — the text form lists the geometry too (it used to print only
        // the count line), one item per line in board order, mm to µm.
        for it in &items {
            println!("  {}", dump_item_line(it));
        }
    }
}

/// One `dump` geometry item (the `--json` `items` entry) as a text line:
/// `segment F.Cu w=0.250 (x,y) -> (x,y) len=L`, `arc F.Cu w=.. (x,y) ~(x,y) -> (x,y)`,
/// `via (x,y) d=.. F.Cu-B.Cu`.
fn dump_item_line(it: &Value) -> String {
    let pt = |k: &str| {
        let a = &it[k];
        format!("({:.3}, {:.3})", a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0))
    };
    let layer = it["layer"].as_str().unwrap_or("");
    match it["kind"].as_str().unwrap_or("") {
        "segment" => {
            let (s, e) = (&it["start"], &it["end"]);
            let len = ((e[0].as_f64().unwrap_or(0.0) - s[0].as_f64().unwrap_or(0.0)).powi(2)
                + (e[1].as_f64().unwrap_or(0.0) - s[1].as_f64().unwrap_or(0.0)).powi(2))
            .sqrt();
            format!(
                "segment {layer} w={:.3} {} -> {} len={len:.3}",
                it["width_mm"].as_f64().unwrap_or(0.0),
                pt("start"),
                pt("end")
            )
        }
        "arc" => format!(
            "arc {layer} w={:.3} {} ~{} -> {}",
            it["width_mm"].as_f64().unwrap_or(0.0),
            pt("start"),
            pt("mid"),
            pt("end")
        ),
        "via" => format!(
            "via {} d={:.3} drill={} {}-{}",
            pt("at"),
            it["diameter_mm"].as_f64().unwrap_or(0.0),
            it["drill_mm"]
                .as_f64()
                .map(|d| format!("{d:.3}"))
                .unwrap_or_else(|| "netclass".to_string()),
            it["layers"][0].as_str().unwrap_or(""),
            it["layers"][1].as_str().unwrap_or("")
        ),
        other => format!("{other} {it}"),
    }
}

/// `zones` (§12) — enumerate the board's zones / filled pours: each zone's net,
/// layer set, fill state and per-layer filled-polygon islands (outline + point
/// counts). The read-only counterpart of the `zone` command (which adds a pour).
pub fn zones(board_path: &str, as_json: bool) {
    let board = load(board_path);
    let idx = NetIndex::build(&board);

    let mut out: Vec<Value> = Vec::new();
    for (i, z) in board.zones.iter().enumerate() {
        let net_code = z.connected.net_code;
        let net = if net_code > 0 { idx.code_name(net_code) } else { String::new() };
        let layers: Vec<String> = z.layer_set.cu_stack().into_iter().filter(|&l| z.layer_set.test(l)).map(Lset::name).collect();
        // Per-layer filled polygons: each layer maps to a ShapePolySet whose
        // outlines are the zone's FILL POLYGONS. Report each one's point count
        // (enough for "how big is the pour on this layer" without dumping every
        // vertex).
        //
        // [H2.4] This count used to be called `islands`, which reads as the
        // ELECTRICAL island count `islands --net N` reports — and it is not.
        // KiCad stores a zone's fill FRACTURED (`ShapePolySet::fracture`): one
        // contiguous pour is split into as many simple polygons as it takes to
        // express its holes, so a perfectly healthy GND plane routinely shows
        // 3, 6 or 25 of them. `islands --net N` instead CLUSTERS those polygons
        // with the net's pads/tracks/vias through kicad-connectivity and counts
        // the electrically separate regions — the number that means "the pour
        // is shattered". The two disagreed on every real board (pdtrigger:
        // zones 4 fill polygons, islands 1 region / 0 islands), so the field is
        // named `filled_polygons` and the per-layer list `polygons`.
        let mut fills: Vec<Value> = Vec::new();
        let mut poly_total = 0usize;
        for (layer, polys) in z.filled_polys_list.iter() {
            let n = polys.outline_count();
            let polygons: Vec<Value> = (0..n)
                .map(|i| json!({ "points": polys.outline(i).point_count() }))
                .collect();
            poly_total += n as usize;
            fills.push(json!({
                "layer": Lset::name(*layer),
                "polygons": polygons,
            }));
        }
        out.push(json!({
            // `index` + `priority` are the handles `zone --index N --remove /
            // --set-priority P` takes [H1.4]; `rule_area` says whether the row
            // is a pour or a footprint keepout.
            "index": i,
            "net": net,
            "name": z.zone_name,
            "layers": layers,
            "priority": z.priority,
            "rule_area": z.is_rule_area,
            "filled": z.is_filled,
            // NOT electrical islands — see the comment above and `islands --net`.
            "filled_polygons": poly_total,
            "fills": fills,
        }));
    }

    if as_json {
        let doc = json!({ "count": out.len(), "zones": out });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else if out.is_empty() {
        println!("zones: board has no zones");
    } else {
        println!("{} zone(s):", out.len());
        for z in &out {
            println!(
                "  #{} net={} layers={} priority={} filled={} filled_polygons={}",
                z["index"].as_u64().unwrap_or(0),
                z["net"].as_str().unwrap_or(""),
                z["layers"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(",")).unwrap_or_default(),
                z["priority"].as_u64().unwrap_or(0),
                z["filled"].as_bool().unwrap_or(false),
                z["filled_polygons"].as_u64().unwrap_or(0),
            );
        }
        println!(
            "  (filled_polygons = FRACTURED fill polygons, a geometry count — one \
             contiguous pour is normally several. For the ELECTRICAL island count \
             run `pcbr islands --net NAME`.)"
        );
    }
}

/// Net code of a track item (mirrors `route::track_net`, kept local so `query`
/// doesn't reach across modules for a one-liner).
fn track_net(t: &TrackItem) -> i32 {
    match t {
        TrackItem::Track(x) => x.connected.net_code,
        TrackItem::Arc(x) => x.track.connected.net_code,
        TrackItem::Via(x) => x.track.connected.net_code,
    }
}
