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

use crate::load::{die, iu_mm, load};
use crate::netindex::NetIndex;
use crate::route::track_len_mm;

/// `list` (§7.8) — enumerate the board's refs (footprints) and nets so an agent
/// can DISCOVER what to operate on. Refs report their pad count; nets report
/// their pad count too (the routing-relevant size).
pub fn list(board_path: &str, as_json: bool) {
    let board = load(board_path);
    let idx = NetIndex::build(&board);

    // [R3-01] `list --json` used to give `{ref, pads}` and nothing else — "no
    // footprint-info command, and `pcbr list --json` gives only {ref, pads}" —
    // so an agent sizing a floorplan had to `locate --ref` every part one
    // process launch at a time, or grep the library. Each row now carries the
    // part's SIZE: `bbox_mm` (pads + graphics, the same extent `locate --ref`
    // reports) and `courtyard_mm` (the polygon `drc` and `place-check` test,
    // null when the part draws none), plus `footprint`, the lib-id to hand to
    // `pcbr footprint --lib-id` for the pad-level geometry.
    let rect4 = |r: &crate::geom::Rect| {
        json!([
            (r.x0 * 1000.0).round() / 1000.0,
            (r.y0 * 1000.0).round() / 1000.0,
            (r.x1 * 1000.0).round() / 1000.0,
            (r.y1 * 1000.0).round() / 1000.0
        ])
    };
    let mut refs: Vec<Value> = board
        .footprints
        .iter()
        .map(|fp| {
            let bbox = crate::place::footprint_bbox(fp);
            json!({
                "ref": fp.reference(),
                "pads": fp.pads.len(),
                "footprint": fp.fpid.format(),
                "at": [iu_mm(fp.pos.x), iu_mm(fp.pos.y)],
                "rotation": fp.orientation.as_degrees(),
                "bbox_mm": rect4(&bbox),
                "size_mm": [
                    (bbox.width() * 1000.0).round() / 1000.0,
                    (bbox.height() * 1000.0).round() / 1000.0,
                ],
                "courtyard_mm": crate::place::footprint_courtyard_rect(fp)
                    .as_ref()
                    .map(rect4),
            })
        })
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

/// A via's REAL geometry, in one place. [H2.1]
///
/// A via's copper diameter is its PADSTACK size, not `track.width` — `PCB_VIA`
/// inherits `PCB_TRACK` but keeps its diameter in the padstack
/// (`PCB_VIA::GetWidth( layer )`) and its hole in `padstack.drill`
/// (`GetDrillValue`), and the layers it spans are `layer_pair()` (the drill
/// start/end), NOT an assumed F.Cu/B.Cu. `dump` used to print `track.width`
/// (0.200 for a 0.6/0.3 via) and `locate --at` used `track.width` as the via's
/// RADIUS for its hit test AND hardcoded the layer string `"F.Cu<->B.Cu"`, so
/// the two commands disagreed about the same via and a blind/buried via on a
/// 4-layer board read as through-hole. Both now go through this.
pub(crate) struct ViaGeometry {
    pub diameter_mm: f64,
    pub drill_mm: Option<f64>,
    pub top: String,
    pub bottom: String,
}

impl ViaGeometry {
    pub(crate) fn of(v: &kicad_pcb::pcb_track::PcbVia) -> ViaGeometry {
        let (top, bot) = v.layer_pair();
        ViaGeometry {
            diameter_mm: iu_mm(v.width(top.unwrap_or(PcbLayerId::FCu))),
            drill_mm: v.drill_value().map(iu_mm),
            top: top.map(Lset::name).unwrap_or_default(),
            bottom: bot.map(Lset::name).unwrap_or_default(),
        }
    }

    /// The `layer` string a point query reports for a via: `F.Cu<->B.Cu`,
    /// `F.Cu<->In1.Cu`, … — the pair it actually spans.
    pub(crate) fn layer_span(&self) -> String {
        format!("{}<->{}", self.top, self.bottom)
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
    let mut total_len = 0.0f64;
    let mut segs = 0usize;
    let mut arcs = 0usize;
    let mut vias = 0usize;
    for t in board.tracks.iter() {
        if track_net(t) != code {
            continue;
        }
        total_len += track_len_mm(t);
        match t {
            TrackItem::Track(s) => {
                segs += 1;
                items.push(json!({
                    "kind": "segment",
                    "start": [iu_mm(s.start.x), iu_mm(s.start.y)],
                    "end": [iu_mm(s.end.x), iu_mm(s.end.y)],
                    "width_mm": iu_mm(s.width),
                    "layer": Lset::name(s.item.layer),
                    // R4 tier-4 — the per-item length only the TEXT form used to
                    // carry, so `--json` no longer forces hand-summing the
                    // geometry to answer "how much copper is on this net?".
                    "length_mm": track_len_mm(t),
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
                    // R4 tier-4 — the arc's true (curved) length, the one
                    // `status`/`score`/`route` all sum.
                    "length_mm": track_len_mm(t),
                }));
            }
            TrackItem::Via(v) => {
                vias += 1;
                let g = ViaGeometry::of(v);
                items.push(json!({
                    "kind": "via",
                    "at": [iu_mm(v.track.start.x), iu_mm(v.track.start.y)],
                    "diameter_mm": g.diameter_mm,
                    "drill_mm": g.drill_mm,
                    "layers": [g.top.clone(), g.bottom.clone()],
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
            // R4 tier-4 — the net's TOTAL copper length (mm), the same number
            // `route` reports as `net_length_mm` and `status` counts, so an
            // agent never has to sum the items by hand again.
            "length_mm": total_len,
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

/// Every zone the BOARD carries, in the order `zones` / `zone --index` number
/// them: the board's own zones first (indices 0..board.zones.len()), then every
/// FOOTPRINT-owned zone, tagged with its owner's refdes.
///
/// [R4-05] `zones` used to walk `board.zones` only, so a keep-out that ships
/// inside a footprint was invisible: `RF_Module:ESP32-WROOM-32` carries a rule
/// area on all four copper layers covering 48 x 21 mm — 21 % of a real board —
/// and `pcbr zones` reported `count: 0`. The zone filler, the router and the
/// DRC all honour it (they read `fp.zones` too, see
/// `kicad-drc/src/board_adapter.rs`); only the read-only commands were blind.
pub(crate) fn all_zones(board: &kicad_pcb::board::Board) -> Vec<(Option<String>, &kicad_pcb::zone::Zone)> {
    let mut v: Vec<(Option<String>, &kicad_pcb::zone::Zone)> =
        board.zones.iter().map(|z| (None, z)).collect();
    for fp in board.footprints.iter() {
        for z in fp.zones.iter() {
            v.push((Some(fp.reference().to_string()), z));
        }
    }
    v
}

/// `zones` (§12) — enumerate the board's zones / filled pours: each zone's net,
/// layer set, fill state and per-layer filled-polygon islands (outline + point
/// counts). The read-only counterpart of the `zone` command (which adds a pour).
/// Rule areas (keepouts) are listed too, including ones owned by a footprint.
///
/// [R5] `net_filter` (`zones --net NAME|CODE`) keeps only that net's pours. The
/// flag was ACCEPTED and ignored before, so `zones --net GND` answered with
/// every zone on the board — a silent wrong answer, the one failure mode an
/// LLM-driven CLI cannot afford. An unknown net name is a hard error
/// (`NetIndex::resolve` dies), and a rule area has no net, so a filtered
/// listing never contains one. `index` stays the BOARD-WIDE index the
/// unfiltered listing prints, because it is the handle `zone --index N` takes —
/// renumbering it per filter would hand the caller a wrong edit target.
pub fn zones(board_path: &str, net_filter: Option<&str>, as_json: bool) {
    let board = load(board_path);
    let idx = NetIndex::build(&board);
    let want_net = net_filter.map(|spec| idx.resolve(spec));

    let mut out: Vec<Value> = Vec::new();
    let mut keepouts = 0usize;
    let mut total = 0usize;
    for (i, (owner, z)) in all_zones(&board).into_iter().enumerate() {
        total += 1;
        let net_code = z.connected.net_code;
        if want_net.is_some_and(|w| w != net_code) {
            continue;
        }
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
        // [R4-05] a rule area's whole content is its outline + what it forbids;
        // it has no net and is never filled, so those fields would read as an
        // empty pour without these two.
        let mut row = json!({
            // `index` + `priority` are the handles `zone --index N --remove /
            // --set-priority P` takes [H1.4]; `rule_area` says whether the row
            // is a pour or a keepout, and `owner` names the footprint a
            // footprint-borne keepout travels with (null = a board zone, the
            // only kind `zone --index` can edit).
            "index": i,
            "owner": owner,
            "net": net,
            "name": z.zone_name,
            "layers": layers,
            "priority": z.priority,
            "rule_area": z.is_rule_area,
            "filled": z.is_filled,
            // NOT electrical islands — see the comment above and `islands --net`.
            "filled_polygons": poly_total,
            "fills": fills,
        });
        if z.is_rule_area {
            keepouts += 1;
            row["forbids"] = json!(crate::zone::Forbids::of(z).names());
            if z.poly.outline_count() > 0 {
                let bb = z.poly.bbox(0);
                row["outline_bbox_mm"] = json!([
                    r3(iu_mm(bb.get_left())),
                    r3(iu_mm(bb.get_top())),
                    r3(iu_mm(bb.get_right())),
                    r3(iu_mm(bb.get_bottom())),
                ]);
            }
        }
        out.push(row);
    }

    // `count` is what the listing SHOWS; `total_zones` is the board's whole
    // population, so a filtered call still says how much it filtered out.
    if as_json {
        let mut doc = json!({ "count": out.len(), "keepouts": keepouts, "zones": out });
        if let Some(spec) = net_filter {
            doc["net_filter"] = json!(spec);
            doc["total_zones"] = json!(total);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else if out.is_empty() {
        match net_filter {
            Some(spec) => println!(
                "zones: no zone on net {spec} ({total} zone(s) on the board; \
                 drop --net to list them)"
            ),
            None => println!("zones: board has no zones"),
        }
    } else {
        let scope = net_filter
            .map(|spec| format!(" on net {spec} (of {total} on the board)"))
            .unwrap_or_default();
        println!("{} zone(s){scope}, {keepouts} of them keepouts / rule areas:", out.len());
        for z in &out {
            let layers = z["layers"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(",")).unwrap_or_default();
            let owner = z["owner"].as_str().map(|o| format!(" owner={o}")).unwrap_or_default();
            if z["rule_area"].as_bool().unwrap_or(false) {
                let bb = z["outline_bbox_mm"].as_array().map(|a| {
                    let f = |k: usize| a.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                    format!(" bbox=({:.3},{:.3})-({:.3},{:.3})", f(0), f(1), f(2), f(3))
                }).unwrap_or_default();
                let nm = z["name"].as_str().filter(|s| !s.is_empty()).map(|s| format!(" name={s:?}")).unwrap_or_default();
                println!(
                    "  #{} KEEPOUT (rule area){nm}{owner} layers={layers} forbids={}{bb}",
                    z["index"].as_u64().unwrap_or(0),
                    z["forbids"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(",")).unwrap_or_default(),
                );
                continue;
            }
            println!(
                "  #{} net={} layers={layers}{owner} priority={} filled={} filled_polygons={}",
                z["index"].as_u64().unwrap_or(0),
                z["net"].as_str().unwrap_or(""),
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
        if keepouts > 0 {
            println!(
                "  (a KEEPOUT carries no net and is never filled; `owner=REF` means it ships \
                 inside that footprint and moves with it — `zone --index` cannot edit those. \
                 `pcbr locate --region x0,y0,x1,y1 --grid P` maps its cells as `K`.)"
            );
        }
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

// ---------------------------------------------------------------------------
// R3-06: `locate --region` (what copper is here?) and `--grid` (where may a
// via / a track of width W legally go?)
// ---------------------------------------------------------------------------

/// Default cap on `locate --region` item rows (`--limit N` changes it).
const REGION_DEFAULT_LIMIT: usize = 100;
/// The largest `--grid` a single call will print (columns x rows). Bigger
/// requests are REFUSED with the pitch that would fit, so a whole-board grid
/// can never flood an agent's context by accident.
const GRID_MAX_COLS: usize = 80;
const GRID_MAX_ROWS: usize = 60;
/// How many free candidate points `--grid` lists (nearest the region centre).
const GRID_FREE_POINTS: usize = 20;

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn rects_touch(a: &crate::geom::Rect, b: &crate::geom::Rect) -> bool {
    a.x0 <= b.x1 && a.x1 >= b.x0 && a.y0 <= b.y1 && a.y1 >= b.y0
}

/// `locate --region x0,y0,x1,y1` — every COPPER item whose extent touches the
/// region: pads, tracks, arcs, vias, zone fills (per zone and layer) and keepout
/// areas, each with net, layer(s), kind and geometry. Capped at `limit` rows
/// (default 100; `total`/`by_kind` always count everything) so a big region
/// cannot flood the caller.
pub fn locate_region(board_path: &str, region: crate::geom::Rect, limit: Option<usize>, as_json: bool) {
    use crate::geom::Rect;
    let board = load(board_path);
    let idx = NetIndex::build(&board);
    let reg = region.normalized();
    let net_of = |code: i32| if code > 0 { idx.code_name(code) } else { String::new() };
    let enabled = board.enabled_layers();
    let cu_names = |ls: Lset| -> Vec<String> {
        let ls = ls & enabled;
        ls.cu_stack().into_iter().filter(|&l| ls.test(l)).map(Lset::name).collect()
    };

    // (sort key: kind rank, then distance of the item's anchor to the region centre)
    let (cx, cy) = ((reg.x0 + reg.x1) / 2.0, (reg.y0 + reg.y1) / 2.0);
    let mut rows: Vec<(u8, f64, Value)> = Vec::new();
    let dist = |x: f64, y: f64| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();

    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, pad) in fp.pads.iter().enumerate() {
            let layers = cu_names(pad.padstack.layer_set);
            if layers.is_empty() {
                continue;
            }
            let bb = crate::place::pad_box(pad);
            if !rects_touch(&bb, &reg) {
                continue;
            }
            let props = pad.padstack.copper_layer(kicad_pcb::padstack::ALL_LAYERS);
            let (x, y) = (iu_mm(pad.pos.x), iu_mm(pad.pos.y));
            rows.push((
                0,
                dist(x, y),
                json!({
                    "kind": "pad",
                    "ref": crate::load::pad_ref_string(&board, f, p),
                    "net": net_of(pad.connected.net_code),
                    "layers": layers,
                    "at": [r3(x), r3(y)],
                    "size_mm": [r3(iu_mm(props.shape.size.x)), r3(iu_mm(props.shape.size.y))],
                    "rotation": pad.padstack.orientation.as_degrees(),
                    "bbox_mm": [r3(bb.x0), r3(bb.y0), r3(bb.x1), r3(bb.y1)],
                }),
            ));
        }
    }
    for t in board.tracks.iter() {
        match t {
            TrackItem::Track(s) => {
                let hw = iu_mm(s.width) / 2.0;
                let (ax, ay, bx, by) = (iu_mm(s.start.x), iu_mm(s.start.y), iu_mm(s.end.x), iu_mm(s.end.y));
                let bb = Rect::new(ax.min(bx) - hw, ay.min(by) - hw, ax.max(bx) + hw, ay.max(by) + hw);
                // The bbox is a coarse pre-filter; a diagonal track's bbox can
                // touch a region its copper misses — test the real distance.
                if !rects_touch(&bb, &reg) || seg_rect_dist(ax, ay, bx, by, &reg) > hw {
                    continue;
                }
                rows.push((
                    2,
                    dist((ax + bx) / 2.0, (ay + by) / 2.0),
                    json!({
                        "kind": "segment",
                        "net": net_of(s.connected.net_code),
                        "layer": Lset::name(s.item.layer),
                        "start": [r3(ax), r3(ay)],
                        "end": [r3(bx), r3(by)],
                        "width_mm": r3(iu_mm(s.width)),
                    }),
                ));
            }
            TrackItem::Arc(a) => {
                let hw = iu_mm(a.track.width) / 2.0;
                let pts = [a.track.start, a.mid, a.track.end];
                let mut bb = Rect::empty();
                for p in pts {
                    bb.union_point(iu_mm(p.x), iu_mm(p.y));
                }
                let bb = Rect::new(bb.x0 - hw, bb.y0 - hw, bb.x1 + hw, bb.y1 + hw);
                if !rects_touch(&bb, &reg) {
                    continue;
                }
                rows.push((
                    2,
                    dist(iu_mm(a.mid.x), iu_mm(a.mid.y)),
                    json!({
                        "kind": "arc",
                        "net": net_of(a.track.connected.net_code),
                        "layer": Lset::name(a.track.item.layer),
                        "start": [r3(iu_mm(a.track.start.x)), r3(iu_mm(a.track.start.y))],
                        "mid": [r3(iu_mm(a.mid.x)), r3(iu_mm(a.mid.y))],
                        "end": [r3(iu_mm(a.track.end.x)), r3(iu_mm(a.track.end.y))],
                        "width_mm": r3(iu_mm(a.track.width)),
                    }),
                ));
            }
            TrackItem::Via(v) => {
                let g = ViaGeometry::of(v);
                let dia = g.diameter_mm;
                let (x, y) = (iu_mm(v.track.start.x), iu_mm(v.track.start.y));
                let bb = Rect::new(x - dia / 2.0, y - dia / 2.0, x + dia / 2.0, y + dia / 2.0);
                if !rects_touch(&bb, &reg) {
                    continue;
                }
                rows.push((
                    1,
                    dist(x, y),
                    json!({
                        "kind": "via",
                        "net": net_of(v.track.connected.net_code),
                        "layers": [g.top, g.bottom],
                        "at": [r3(x), r3(y)],
                        "diameter_mm": r3(dia),
                        "drill_mm": g.drill_mm.map(r3),
                    }),
                ));
            }
        }
    }
    // [R4-05] FOOTPRINT-owned zones are enumerated too (`all_zones`): the
    // ESP32-WROOM-32's antenna keep-out lives inside the footprint, and
    // `--region`'s own help promised to list keepouts while walking
    // `board.zones` only — so the single largest obstacle on a real 4-layer
    // board never appeared in the answer.
    for (i, (owner, z)) in all_zones(&board).into_iter().enumerate() {
        if z.is_rule_area {
            if z.poly.outline_count() == 0 {
                continue;
            }
            let ob = z.poly.bbox(0);
            let bb = Rect::new(iu_mm(ob.get_left()), iu_mm(ob.get_top()), iu_mm(ob.get_right()), iu_mm(ob.get_bottom()));
            if rects_touch(&bb, &reg) {
                let forbids = crate::zone::Forbids::of(z).names();
                rows.push((
                    4,
                    dist((bb.x0 + bb.x1) / 2.0, (bb.y0 + bb.y1) / 2.0),
                    json!({
                        "kind": "keepout",
                        "zone_index": i,
                        "owner": owner,
                        "layers": cu_names(z.layer_set),
                        "forbids": forbids,
                        "outline_bbox_mm": [r3(bb.x0), r3(bb.y0), r3(bb.x1), r3(bb.y1)],
                    }),
                ));
            }
            continue;
        }
        for (layer, polys) in z.filled_polys_list.iter() {
            // The fill's extent INSIDE the region: clip a copy to the region
            // rectangle, so "is there pour here?" has a direct answer.
            let mut clip = kicad_math::shape_poly_set::ShapePolySet::new();
            clip.new_outline();
            for (x, y) in [(reg.x0, reg.y0), (reg.x1, reg.y0), (reg.x1, reg.y1), (reg.x0, reg.y1)] {
                clip.append(kicad_math::vector2d::Vector2I::new(
                    crate::route::mm_to_iu(x),
                    crate::route::mm_to_iu(y),
                ));
            }
            let mut inside = polys.clone();
            inside.boolean_intersection(&clip);
            if inside.is_empty() || inside.area() <= 0.0 {
                continue;
            }
            let ib = inside.bbox(0);
            let region_area = reg.width() * reg.height();
            let fill_area = inside.area() / 1.0e12; // IU² (nm²) → mm²
            rows.push((
                3,
                0.0,
                json!({
                    "kind": "zone_fill",
                    "zone_index": i,
                    "net": net_of(z.connected.net_code),
                    "layer": Lset::name(*layer),
                    "fill_in_region_bbox_mm": [
                        r3(iu_mm(ib.get_left())), r3(iu_mm(ib.get_top())),
                        r3(iu_mm(ib.get_right())), r3(iu_mm(ib.get_bottom())),
                    ],
                    "fill_in_region_mm2": r3(fill_area),
                    "region_coverage_pct": if region_area > 0.0 {
                        (fill_area / region_area * 1000.0).round() / 10.0
                    } else { 0.0 },
                }),
            ));
        }
    }

    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let total = rows.len();
    let mut by_kind: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for (_, _, v) in &rows {
        *by_kind.entry(v["kind"].as_str().unwrap_or("").to_string()).or_default() += 1;
    }
    let cap = limit.unwrap_or(REGION_DEFAULT_LIMIT);
    let shown: Vec<Value> = rows.into_iter().take(cap).map(|(_, _, v)| v).collect();
    let truncated = shown.len() < total;

    if as_json {
        let doc = json!({
            "region": [reg.x0, reg.y0, reg.x1, reg.y1],
            "total": total,
            "shown": shown.len(),
            "truncated": truncated,
            "limit": cap,
            "by_kind": by_kind,
            "items": shown,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        return;
    }
    let kinds: Vec<String> = by_kind.iter().map(|(k, n)| format!("{n} {k}")).collect();
    println!(
        "region ({:.3},{:.3})-({:.3},{:.3}): {total} copper item(s){}",
        reg.x0,
        reg.y0,
        reg.x1,
        reg.y1,
        if kinds.is_empty() { String::new() } else { format!(" — {}", kinds.join(", ")) }
    );
    for v in &shown {
        println!("  {}", region_item_line(v));
    }
    if truncated {
        println!("  … {} more not shown (--limit N to change; --json for the full schema)", total - shown.len());
    }
}

fn region_item_line(v: &Value) -> String {
    let f = |x: &Value| x.as_f64().unwrap_or(0.0);
    let pt = |x: &Value| format!("({:.3},{:.3})", f(&x[0]), f(&x[1]));
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    let list = |x: &Value| {
        x.as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(","))
            .unwrap_or_default()
    };
    let net = |x: &Value| {
        let n = s(x);
        if n.is_empty() { "-".to_string() } else { n }
    };
    match v["kind"].as_str().unwrap_or("") {
        "pad" => format!(
            "pad {} net={} {} at {} size {:.3}x{:.3} rot {}",
            s(&v["ref"]),
            net(&v["net"]),
            list(&v["layers"]),
            pt(&v["at"]),
            f(&v["size_mm"][0]),
            f(&v["size_mm"][1]),
            f(&v["rotation"])
        ),
        "via" => format!(
            "via net={} {} at {} d={:.3}",
            net(&v["net"]),
            list(&v["layers"]),
            pt(&v["at"]),
            f(&v["diameter_mm"])
        ),
        "segment" => format!(
            "segment net={} {} {} -> {} w={:.3}",
            net(&v["net"]),
            s(&v["layer"]),
            pt(&v["start"]),
            pt(&v["end"]),
            f(&v["width_mm"])
        ),
        "arc" => format!(
            "arc net={} {} {} ~{} -> {} w={:.3}",
            net(&v["net"]),
            s(&v["layer"]),
            pt(&v["start"]),
            pt(&v["mid"]),
            pt(&v["end"]),
            f(&v["width_mm"])
        ),
        "zone_fill" => format!(
            "zone_fill #{} net={} {} covers {:.1}% of the region, bbox ({:.3},{:.3})-({:.3},{:.3})",
            v["zone_index"],
            net(&v["net"]),
            s(&v["layer"]),
            f(&v["region_coverage_pct"]),
            f(&v["fill_in_region_bbox_mm"][0]),
            f(&v["fill_in_region_bbox_mm"][1]),
            f(&v["fill_in_region_bbox_mm"][2]),
            f(&v["fill_in_region_bbox_mm"][3])
        ),
        "keepout" => format!(
            "keepout #{}{} {} forbids {} bbox ({:.3},{:.3})-({:.3},{:.3})",
            v["zone_index"],
            v["owner"].as_str().map(|o| format!(" (owned by {o})")).unwrap_or_default(),
            list(&v["layers"]),
            list(&v["forbids"]),
            f(&v["outline_bbox_mm"][0]),
            f(&v["outline_bbox_mm"][1]),
            f(&v["outline_bbox_mm"][2]),
            f(&v["outline_bbox_mm"][3])
        ),
        _ => v.to_string(),
    }
}

/// Distance (mm) from segment a→b to the (normalized) rectangle; 0 when they
/// intersect.
fn seg_rect_dist(ax: f64, ay: f64, bx: f64, by: f64, r: &crate::geom::Rect) -> f64 {
    let inside = |x: f64, y: f64| x >= r.x0 && x <= r.x1 && y >= r.y0 && y <= r.y1;
    if inside(ax, ay) || inside(bx, by) {
        return 0.0;
    }
    let edges = [
        (r.x0, r.y0, r.x1, r.y0),
        (r.x1, r.y0, r.x1, r.y1),
        (r.x1, r.y1, r.x0, r.y1),
        (r.x0, r.y1, r.x0, r.y0),
    ];
    edges
        .iter()
        .map(|&(cx, cy, dx, dy)| seg_seg_dist((ax, ay), (bx, by), (cx, cy), (dx, dy)))
        .fold(f64::INFINITY, f64::min)
}

fn seg_seg_dist(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> f64 {
    fn orient(p: (f64, f64), q: (f64, f64), r: (f64, f64)) -> f64 {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    }
    let (o1, o2, o3, o4) = (orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b));
    if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
        return 0.0;
    }
    fn pt_seg(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l2 = dx * dx + dy * dy;
        let t = if l2 <= f64::EPSILON { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
        ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
    }
    pt_seg(a, c, d).min(pt_seg(b, c, d)).min(pt_seg(c, a, b)).min(pt_seg(d, a, b))
}

/// What `--grid` probes: a through via of the net's class size, or a track of
/// width W on one layer.
pub struct GridProbe<'a> {
    pub pitch_mm: f64,
    pub net: Option<&'a str>,
    /// `Some(w)` = a track of width `w` mm on `layer`; `None` = a via.
    pub track_width_mm: Option<f64>,
    pub layer: Option<&'a str>,
}

/// `locate --region R --grid P` — a coarse legality map of the region: for every
/// cell CENTRE, could the probe (a via of the net's class size, or a track of
/// `--width W` on `--layer L`) be centred there without breaking a clearance
/// rule? The rules are the DRC engine's own: the board is snapshotted WITH a
/// probe item on the net (so its net class binds), and for each cell the probe's
/// shape is tested against every nearby copper item with the constraint
/// `drc` would resolve for that pair (`clearance`, `hole_clearance`,
/// `hole_to_hole`, `edge_clearance`) plus keepout areas that forbid the probe.
/// ZONE POURS ARE NOT OBSTACLES: a refill knocks a pour out around new copper
/// (run `fill` afterwards). A cell only says the probe's CENTRE may go there;
/// a track also needs its whole path clear.
pub fn locate_grid(board_path: &str, region: crate::geom::Rect, probe: &GridProbe, as_json: bool) {
    use kicad_drc::board_adapter::{collide_shape_lists, collide_shapes_with_polyset, prepare_drc};
    use kicad_drc::drc_rule::{DrcConstraintType, Severity};
    use kicad_drc::KicadT;
    use kicad_math::shape_circle::ShapeCircle;
    use kicad_math::shape_collisions::OwnedShape;
    use kicad_math::shape_segment::ShapeSegment;
    use kicad_math::vector2d::Vector2I;

    let board = load(board_path);
    let project = crate::netclass::load_sibling_project(board_path);
    let idx = NetIndex::build(&board);
    let reg = region.normalized();
    let pitch = probe.pitch_mm;
    if pitch.is_nan() || pitch <= 0.0 {
        die("locate --grid wants a positive pitch in mm, e.g. --grid 0.25");
    }
    let cols = ((reg.width() / pitch).floor() as usize).max(1);
    let rows = ((reg.height() / pitch).floor() as usize).max(1);
    if cols > GRID_MAX_COLS || rows > GRID_MAX_ROWS {
        let need = (reg.width() / GRID_MAX_COLS as f64).max(reg.height() / GRID_MAX_ROWS as f64);
        let need = (need * 100.0).ceil() / 100.0;
        die(&format!(
            "locate --grid {pitch}: that is {cols} x {rows} cells; the limit is {GRID_MAX_COLS} x \
             {GRID_MAX_ROWS} so one answer cannot flood your context. Use --grid {need} or larger, \
             or a smaller --region."
        ));
    }
    let net_code = match probe.net {
        Some(n) => idx.resolve(n),
        None => 0,
    };
    let net_name = if net_code > 0 { idx.code_name(net_code) } else { String::new() };

    // --- the probe item, placed at the region centre on a scratch clone ---
    let (cx, cy) = ((reg.x0 + reg.x1) / 2.0, (reg.y0 + reg.y1) / 2.0);
    let mut scratch = board.clone();
    let probe_uuid;
    let probe_layers: Vec<PcbLayerId>;
    let (probe_radius, probe_drill): (i32, Option<i32>);
    let what: String;
    match probe.track_width_mm {
        None => {
            let (dia, drill) = crate::route::resolve_via_size(&board, project.as_ref(), net_code, None, None);
            let via = crate::route::through_via(net_code, cx, cy, dia, drill);
            probe_uuid = via.track.item.uuid.as_string();
            scratch.tracks.push(TrackItem::Via(Box::new(via)));
            let en = board.enabled_layers();
            probe_layers = en.cu_stack().into_iter().filter(|&l| en.test(l)).collect();
            probe_radius = dia / 2;
            probe_drill = Some(drill);
            what = format!("through via d={:.3} drill={:.3}", iu_mm(dia), iu_mm(drill));
        }
        Some(w) => {
            if w.is_nan() || w <= 0.0 {
                die("locate --width wants a positive track width in mm");
            }
            let layer_name = probe.layer.unwrap_or("F.Cu");
            let layer = Lset::name_to_layer(layer_name.trim()).filter(|l| l.is_copper())
                .unwrap_or_else(|| die(&format!("locate --layer: unknown copper layer {layer_name:?}")));
            if !board.enabled_layers().test(layer) {
                die(&format!("locate --layer {layer_name}: not a copper layer of this board"));
            }
            let mut t = kicad_pcb::pcb_track::PcbTrack::default();
            let c = Vector2I::new(crate::route::mm_to_iu(cx), crate::route::mm_to_iu(cy));
            t.start = c;
            t.end = c;
            t.width = crate::route::mm_to_iu(w);
            t.item.layer = layer;
            t.item.uuid = kicad_core::kiid::Kiid::new();
            t.connected.net_code = net_code;
            probe_uuid = t.item.uuid.as_string();
            scratch.tracks.push(TrackItem::Track(t));
            probe_layers = vec![layer];
            probe_radius = crate::route::mm_to_iu(w) / 2;
            probe_drill = None;
            what = format!("track w={w:.3} on {}", Lset::name(layer));
        }
    }
    let prepared = prepare_drc(&scratch, project.as_ref(), crate::netclass::rules_text(project.as_ref()), true)
        .unwrap_or_else(|e| die(&format!("locate --grid: prepare_drc: {}", e.join("; "))));
    let snap = &prepared.snapshot;
    let engine = &prepared.engine;
    let probe_id = *snap
        .item_by_uuid
        .get(&probe_uuid)
        .unwrap_or_else(|| die("locate --grid: probe item missing from the DRC snapshot"));
    let probe_drc = &snap.items[probe_id].drc;
    let eps = snap.drc_epsilon;
    let max_cl = snap.drc_max_clearance.max(0);

    // Edge.Cuts primitives, stroke forced to 0 like the edge-clearance provider.
    let mut edges: Vec<(usize, OwnedShape)> = Vec::new();
    for it in &snap.items {
        if it.kind != KicadT::Shape || !it.layer_set.test(PcbLayerId::EdgeCuts) {
            continue;
        }
        for s in it.default_shapes.iter() {
            match s {
                OwnedShape::Segment(seg) => edges.push((
                    it.id,
                    OwnedShape::Segment(ShapeSegment::new(seg.get_seg().a, seg.get_seg().b, 0)),
                )),
                OwnedShape::Simple(simple) => {
                    let ch = simple.vertices();
                    for i in 0..ch.segment_count() {
                        let sg = ch.segment(i);
                        edges.push((it.id, OwnedShape::Segment(ShapeSegment::new(sg.a, sg.b, 0))));
                    }
                }
                other => edges.push((it.id, other.clone())),
            }
        }
    }
    let outline = crate::geom::Rect::from_edge_cuts(&board);
    let keepouts: Vec<&kicad_drc::board_adapter::ZoneMeta> = snap
        .zones
        .iter()
        .filter(|z| {
            z.is_rule_area
                && if probe_drill.is_some() { z.do_not_allow_vias } else { z.do_not_allow_tracks }
        })
        .collect();

    // Per (other item, layer) clearance, resolved once.
    let mut cl_cache: std::collections::HashMap<(usize, i32, u8), (i32, bool)> =
        std::collections::HashMap::new();
    let mut constraint = |other: usize, layer: PcbLayerId, kind: u8| -> (i32, bool) {
        *cl_cache.entry((other, layer as i32, kind)).or_insert_with(|| {
            let ct = match kind {
                0 => DrcConstraintType::Clearance,
                1 => DrcConstraintType::HoleClearance,
                2 => DrcConstraintType::HoleToHole,
                _ => DrcConstraintType::EdgeClearance,
            };
            let c = engine.eval_rules(ct, Some(probe_drc), Some(&snap.items[other].drc), layer);
            (c.value().min(), c.severity() != Severity::Ignore)
        })
    };

    // '.' free, 'o' free and touching own-net copper, '#' other-net copper
    // clearance, 'h' hole clearance / hole-to-hole, 'E' board edge / outside,
    // 'K' keepout.
    let mut grid: Vec<String> = Vec::with_capacity(rows);
    let mut counts: std::collections::BTreeMap<char, usize> = std::collections::BTreeMap::new();
    let mut free_pts: Vec<(f64, f64, f64)> = Vec::new();
    for r in 0..rows {
        let y = reg.y0 + (r as f64 + 0.5) * pitch;
        let mut line = String::with_capacity(cols);
        for c in 0..cols {
            let x = reg.x0 + (c as f64 + 0.5) * pitch;
            let pc = Vector2I::new(crate::route::mm_to_iu(x), crate::route::mm_to_iu(y));
            let body = [OwnedShape::Circle(ShapeCircle::new(pc, probe_radius))];
            let hole = probe_drill.map(|d| [OwnedShape::Circle(ShapeCircle::new(pc, d / 2))]);
            let bb = kicad_math::box2::Box2I::by_corners(
                Vector2I::new(pc.x - probe_radius, pc.y - probe_radius),
                Vector2I::new(pc.x + probe_radius, pc.y + probe_radius),
            );
            let mut cell = '.';
            // Outside the outline / inside the edge band.
            if let Some(ob) = &outline {
                if !ob.contains(x, y) {
                    cell = 'E';
                }
            }
            if cell == '.' {
                for (eid, es) in &edges {
                    let (cl, on) = constraint(*eid, probe_layers[0], 3);
                    if on && collide_shape_lists(&body, std::slice::from_ref(es), (cl - eps).max(0)).is_some() {
                        cell = 'E';
                        break;
                    }
                }
            }
            if cell == '.' {
                for z in &keepouts {
                    if probe_layers.iter().any(|l| z.layer_set.test(*l))
                        && collide_shapes_with_polyset(&body, &z.outline, 0).is_some()
                    {
                        cell = 'K';
                        break;
                    }
                }
            }
            let mut own = false;
            if cell == '.' {
                'layers: for &layer in &probe_layers {
                    for oid in snap.copper_tree.query(layer, &bb, max_cl) {
                        if oid == probe_id {
                            continue;
                        }
                        let other = &snap.items[oid];
                        let same_net = net_code > 0 && other.is_connected && other.net_code == net_code;
                        let flashed = other.flash_layer(layer) && other.layer_set.test(layer);
                        if flashed {
                            let shapes = other.shape(layer);
                            if same_net {
                                if collide_shape_lists(&body, shapes, 0).is_some() {
                                    own = true;
                                }
                            } else {
                                let (cl, on) = constraint(oid, layer, 0);
                                if on && collide_shape_lists(&body, shapes, (cl - eps).max(0)).is_some() {
                                    cell = '#';
                                    break 'layers;
                                }
                            }
                        }
                        if let (true, Some(oh)) = (other.has_hole, &other.hole) {
                            let oh = [OwnedShape::Segment(oh.clone())];
                            // Other-net hole vs the probe's copper.
                            if !same_net {
                                let (cl, on) = constraint(oid, layer, 1);
                                if on && collide_shape_lists(&body, &oh, (cl - eps).max(0)).is_some() {
                                    cell = 'h';
                                    break 'layers;
                                }
                            }
                            // The via's own hole vs any other hole (any net).
                            if let Some(ph) = &hole {
                                let (cl, on) = constraint(oid, layer, 2);
                                if on && collide_shape_lists(ph, &oh, (cl - eps).max(0)).is_some() {
                                    cell = 'h';
                                    break 'layers;
                                }
                            }
                        }
                    }
                }
            }
            if cell == '.' && own {
                cell = 'o';
            }
            if cell == '.' || cell == 'o' {
                free_pts.push((x, y, ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()));
            }
            *counts.entry(cell).or_default() += 1;
            line.push(cell);
        }
        grid.push(line);
    }
    free_pts.sort_by(|a, b| a.2.total_cmp(&b.2));
    let free_total = free_pts.len();
    let nearest: Vec<Value> = free_pts
        .iter()
        .take(GRID_FREE_POINTS)
        .map(|&(x, y, _)| json!([r3(x), r3(y)]))
        .collect();
    let legend = json!({
        ".": "free — the probe may be centred here",
        "o": "free, and the probe would touch its OWN net's copper there (connects)",
        "#": "blocked: clearance to another net's copper",
        "h": "blocked: hole clearance / hole-to-hole",
        "E": "blocked: outside the board or inside the copper-to-edge band",
        "K": "blocked: keepout area forbids this probe",
    });
    let counts_json: serde_json::Map<String, Value> =
        counts.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    // [R4-06 / Tier-4] The JSON `grid` is a bare list of strings, so turning a
    // cell back into a coordinate meant re-deriving it from `origin_cell_centre`
    // + `pitch_mm` by hand — the TEXT form prints each row's y. Ship the labels:
    // `grid_rows` is one object per row ({row, y_mm, cells}) and `col_x_mm` the
    // column centres, so `--json` is at least as rich as the text.
    let grid_rows: Vec<Value> = grid
        .iter()
        .enumerate()
        .map(|(r, cells)| {
            json!({ "row": r, "y_mm": r3(reg.y0 + (r as f64 + 0.5) * pitch), "cells": cells })
        })
        .collect();
    let col_x: Vec<Value> = (0..cols).map(|c| json!(r3(reg.x0 + (c as f64 + 0.5) * pitch))).collect();
    // [R4-05] name the rule areas this probe was tested against, so `K` (or its
    // absence) is checkable rather than a claim.
    let enabled = board.enabled_layers();
    let keepouts_json: Vec<Value> = keepouts
        .iter()
        .map(|z| {
            let bb = z.bbox;
            let ls = z.layer_set & enabled;
            json!({
                "layers": ls.cu_stack().into_iter().filter(|&l| ls.test(l)).map(Lset::name).collect::<Vec<_>>(),
                "forbids_probe": true,
                "outline_bbox_mm": [
                    r3(iu_mm(bb.get_left())), r3(iu_mm(bb.get_top())),
                    r3(iu_mm(bb.get_right())), r3(iu_mm(bb.get_bottom())),
                ],
            })
        })
        .collect();
    let net_note = if net_code > 0 {
        format!("net {net_name}")
    } else {
        "no net — EVERY copper item counts as an obstacle (pass --net to let own-net copper through)".to_string()
    };

    if as_json {
        let doc = json!({
            "region": [reg.x0, reg.y0, reg.x1, reg.y1],
            "probe": what,
            "net": net_name,
            "pitch_mm": pitch,
            "cols": cols,
            "rows": rows,
            "origin_cell_centre": [r3(reg.x0 + pitch / 2.0), r3(reg.y0 + pitch / 2.0)],
            "grid": grid,
            "grid_rows": grid_rows,
            "col_x_mm": col_x,
            "keepouts_tested": keepouts_json,
            "legend": legend,
            "counts": counts_json,
            "free_cells": free_total,
            "free_points_nearest_centre": nearest,
            "zones_are_obstacles": false,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
        return;
    }
    println!(
        "grid {cols}x{rows} @ {pitch} mm over ({:.3},{:.3})-({:.3},{:.3}); probe: {what}, {net_note}",
        reg.x0, reg.y0, reg.x1, reg.y1
    );
    println!(
        "  row 0 / col 0 = cell centre ({:.3},{:.3}); x grows right, y grows DOWN (board coordinates)",
        reg.x0 + pitch / 2.0,
        reg.y0 + pitch / 2.0
    );
    for (r, line) in grid.iter().enumerate() {
        println!("  {:>7.3} |{line}|", reg.y0 + (r as f64 + 0.5) * pitch);
    }
    println!(
        "  legend: . free  o free (touches own net)  # other-net clearance  h hole  E edge/outside  K keepout; \
         zone pours are NOT obstacles (refill after)"
    );
    // [R4-05] `K` was in the legend with nothing saying whether any rule area
    // was even in range — name the ones this probe was tested against.
    if keepouts_json.is_empty() {
        println!("  no keepout / rule area forbids this probe anywhere on the board (so no cell can be K)");
    } else {
        let list: Vec<String> = keepouts_json
            .iter()
            .map(|k| {
                let b = &k["outline_bbox_mm"];
                let f = |i: usize| b[i].as_f64().unwrap_or(0.0);
                format!(
                    "[{}] ({:.3},{:.3})-({:.3},{:.3})",
                    k["layers"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(",")).unwrap_or_default(),
                    f(0), f(1), f(2), f(3)
                )
            })
            .collect();
        println!("  {} keepout(s) forbid this probe: {}", list.len(), list.join(" "));
    }
    let near: Vec<String> = free_pts
        .iter()
        .take(8)
        .map(|&(x, y, _)| format!("({x:.3},{y:.3})"))
        .collect();
    println!(
        "  {free_total} free cell(s); nearest the centre: {}",
        if near.is_empty() { "none".to_string() } else { near.join(" ") }
    );
}
