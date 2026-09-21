//! `islands` — surface the connectivity-island detection the filler already runs
//! (`kicad-connectivity`'s cluster search, the same engine `fill_isolated_islands`
//! uses for island REMOVAL) as a READ-ONLY report, so a routing agent can SEE a
//! fragmented copper pour instead of flying blind.
//!
//! A copper POUR net (GND is the case that matters) should be ONE contiguous
//! plane. After routing, tracks/vias can sever the pour into disconnected
//! filled-copper REGIONS — and pads can end up STRANDED in a fragment that no
//! longer bonds to the main plane. This command clusters the net's filled-zone
//! sub-polygons together with its pads/tracks/vias (via the existing
//! `ConnectivityAlgo::search_clusters` — the very clustering KiCad's
//! `CN_CONNECTIVITY_ALGO::FillIsolatedIslandsMap` is built on) and reports, per
//! pour net:
//!   * the distinct filled-copper regions (area / centroid / bbox / pad count),
//!     classified MAIN-pour vs island, and — mirroring KiCad's
//!     `CN_CLUSTER::IsOrphaned` (`connectivity_algo.cpp:741`) — island regions
//!     as `orphaned` (no same-net pad: floating copper) vs `single-connection`
//!     (carries same-net pad(s), severed from the main plane);
//!   * the STRANDED pads — net pads NOT in the main pour's cluster — the
//!     actionable list the agent stitches (drop a `via` on the pad, then `fill`).
//!
//! Read against the board's CURRENT fill state (no refill); JSON-first since the
//! agent parses it. A one-line summary is also appended to `fill`'s output.

use std::collections::{BTreeSet, HashSet};

use kicad_connectivity::{
    BoardItemRef, ClusterSearchMode, ConnectivityAlgo, ItemKind,
};
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_pcb::board::Board;
use kicad_pcb::lset::Lset;
use kicad_pcb::PcbLayerId;

use serde_json::{json, Value};

use crate::geom::Rect;
use crate::load::{die, iu_mm, pad_pos};
use crate::netindex::NetIndex;

/// nm² → mm² (1 mm = 1e6 IU, so 1 mm² = 1e12 IU²).
fn area_iu2_mm2(area_iu: f64) -> f64 {
    area_iu / 1.0e12
}

/// A distinct filled-copper region of a net = one connectivity cluster that
/// contains at least one filled-zone sub-polygon.
struct Region {
    /// Index into the cluster list (used to match pads to their region).
    cluster_idx: usize,
    is_main: bool,
    /// `main` | `orphaned` | `single-connection` (see module doc).
    kind: &'static str,
    /// Copper layers this region's fill occupies (under `--layer`, only the
    /// filtered one).
    layers: Vec<PcbLayerId>,
    /// Every copper layer this region's fill occupies, IGNORING `--layer`. The
    /// via-fixability verdict must not change because the agent narrowed the
    /// VIEW: an island is bridgeable or not as a property of the board. [R4-T4.6]
    all_layers: Vec<PcbLayerId>,
    /// Σ outline area of the region's sub-polygons (mm²), mirroring KiCad's
    /// island area at `zone_filler.cpp:988` (`outline.Area( true )`).
    area_mm2: f64,
    /// Area-weighted centroid of the region's fill (mm).
    centroid: (f64, f64),
    /// Bounding box of the region's fill (mm).
    bbox: Rect,
    /// Net pads electrically in this region's cluster.
    pads: usize,
    /// Filled-zone sub-polygons in this region.
    subpolys: usize,
    /// R4-T4.6 — can a STITCH VIA bond this island to the main pour at all?
    ///
    /// A via is a vertical barrel: dropped inside this island it joins the
    /// island to whatever copper sits at that (x,y) on the OTHER layers. If the
    /// island already carries copper on every layer the main pour is on, every
    /// layer the barrel touches is *this same island* — the via bridges the
    /// island to itself and the pour stays severed. atmega328p spent three
    /// routing attempts on exactly that: a 482 mm² `single-connection` region
    /// carrying BOTH F.Cu and B.Cu copper, which needed a TRACK out, not a via.
    ///
    /// `true` (the main pour reaches a layer this island does not) means a via
    /// is worth trying; it is still a geometry question whether the main pour's
    /// copper is under that particular pad. `false` is definite: no via can help.
    via_fixable: bool,
}

struct StrandedPad {
    refdes: String,
    pad: String,
    x: f64,
    y: f64,
    layer: String,
    /// Reported region id this pad sits in, or `None` when it has no copper
    /// around it at all (a bare singleton cluster — fully unbonded).
    region: Option<usize>,
    /// The connectivity cluster this pad belongs to (`None` if the pad has no
    /// connectivity item at all). Pads sharing a cluster are ALREADY joined to
    /// each other, so one stitch reconnects all of them. [R3-47]
    cluster: Option<usize>,
    /// Index into `NetReport::groups`.
    group: usize,
    /// R4-T4.6 — can a stitch VIA on THIS pad reach the main pour? Only a layer
    /// that the main pour is on and that neither the pad nor its island already
    /// occupies can carry new copper down the barrel: anywhere else the via
    /// lands on copper that is already part of this same severed cluster.
    via_fixable: bool,
}

/// A set of stranded pads that are already electrically joined to each other
/// (one connectivity cluster, e.g. one pour island plus the pads it touches).
/// Stitching ANY ONE of them into the main pour reconnects the whole group —
/// the unit an agent actually has to act on. [R3-47]
struct StitchGroup {
    /// Reported island region the group sits in, if any.
    region: Option<usize>,
    /// Indices into `NetReport::stranded`, in the stranded list's order.
    pads: Vec<usize>,
    /// R4-T4.6 — `true` when a stitch via can reach the main pour from here
    /// (see [`Region::via_fixable`]); `false` when only a track can.
    via_fixable: bool,
}

struct NetReport {
    net_code: i32,
    net_name: String,
    /// Regions sorted MAIN-first then by area desc; the slice index is the
    /// reported region `id`.
    regions: Vec<Region>,
    stranded: Vec<StrandedPad>,
    /// `stranded` grouped per connectivity cluster; ordered by first pad.
    groups: Vec<StitchGroup>,
    /// Copper layers the MAIN pour occupies (empty when there is no main pour).
    main_layers: Vec<PcbLayerId>,
    /// A net pad that IS in the main pour — the `route --to` target when a
    /// group has to be joined with a track instead of a via. [R4-T4.6]
    main_pad: Option<String>,
}

impl NetReport {
    fn island_count(&self) -> usize {
        self.regions.iter().filter(|r| !r.is_main).count()
    }
}

/// Area-weighted polygon centroid (shoelace) of an outline, in mm. Falls back to
/// the vertex average for a degenerate (zero-area / <3-point) chain.
fn outline_centroid_mm(chain: &ShapeLineChain) -> (f64, f64) {
    let pts = chain.cpoints();
    let n = pts.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    let avg = || {
        let (mut sx, mut sy) = (0.0, 0.0);
        for p in pts {
            sx += iu_mm(p.x);
            sy += iu_mm(p.y);
        }
        (sx / n as f64, sy / n as f64)
    };
    if n < 3 {
        return avg();
    }
    let (mut a, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let j = (i + 1) % n;
        let (xi, yi) = (iu_mm(pts[i].x), iu_mm(pts[i].y));
        let (xj, yj) = (iu_mm(pts[j].x), iu_mm(pts[j].y));
        let cross = xi * yj - xj * yi;
        a += cross;
        cx += (xi + xj) * cross;
        cy += (yi + yj) * cross;
    }
    a *= 0.5;
    if a.abs() < 1e-12 {
        return avg();
    }
    (cx / (6.0 * a), cy / (6.0 * a))
}

/// Grow a running bbox (or seed it) to include `r`.
fn union_bbox(acc: &mut Option<Rect>, r: Rect) {
    match acc {
        None => *acc = Some(r),
        Some(b) => {
            b.x0 = b.x0.min(r.x0);
            b.y0 = b.y0.min(r.y0);
            b.x1 = b.x1.max(r.x1);
            b.y1 = b.y1.max(r.y1);
        }
    }
}

/// The set of copper-pour net codes (a copper zone with a non-empty filled-poly
/// list), in ascending code order.
fn pour_nets(board: &Board) -> Vec<i32> {
    let mut seen: HashSet<i32> = HashSet::new();
    let mut out: Vec<i32> = Vec::new();
    for zone in &board.zones {
        if !zone.is_on_copper_layer() || zone.filled_polys_list.is_empty() {
            continue;
        }
        let nc = zone.connected.net_code;
        if nc > 0 && seen.insert(nc) {
            out.push(nc);
        }
    }
    out.sort_unstable();
    out
}

/// Build the per-net island reports against the board's current fill state.
/// `net_filter` scopes to one net code (else every pour net); `layer_filter`
/// restricts the reported regions' fill geometry to one copper layer.
fn build_reports(
    board: &Board,
    net_index: &NetIndex,
    net_filter: Option<i32>,
    layer_filter: Option<PcbLayerId>,
) -> Vec<NetReport> {
    let targets: Vec<i32> = match net_filter {
        Some(code) => vec![code],
        None => pour_nets(board),
    };
    if targets.is_empty() {
        return Vec::new();
    }

    // ONE cluster search over the whole board (the same `search_clusters` path
    // `FillIsolatedIslandsMap` uses): single-net clusters, zones INCLUDED. No
    // net propagation is run, so a cluster's `origin_net` == the board net.
    let mut algo = ConnectivityAlgo::build(board);
    let clusters = algo.search_clusters(ClusterSearchMode::ConnectivityCheck, false, -1);
    let mut cluster_of = vec![usize::MAX; algo.list.items.len()];
    for (ci, c) in clusters.iter().enumerate() {
        for &id in &c.items {
            cluster_of[id] = ci;
        }
    }

    let mut reports = Vec::new();
    for &net in &targets {
        // --- regions: clusters of this net carrying filled copper -----------
        let mut regions: Vec<Region> = Vec::new();
        for (ci, c) in clusters.iter().enumerate() {
            if c.origin_net != net {
                continue;
            }
            let mut area = 0.0;
            let (mut wcx, mut wcy) = (0.0, 0.0);
            let mut bbox: Option<Rect> = None;
            let mut layers: BTreeSet<PcbLayerId> = BTreeSet::new();
            let mut all_layers: BTreeSet<PcbLayerId> = BTreeSet::new();
            let mut subpolys = 0usize;
            let mut pads = 0usize;
            for &id in &c.items {
                let it = &algo.list.items[id];
                if it.kind == ItemKind::Pad {
                    pads += 1;
                }
                let Some(z) = &it.zone else { continue };
                all_layers.insert(z.layer);
                if layer_filter.is_some_and(|lf| z.layer != lf) {
                    continue;
                }
                let a = area_iu2_mm2(z.area_iu());
                let (cxm, cym) = outline_centroid_mm(&z.outline);
                area += a;
                wcx += cxm * a;
                wcy += cym * a;
                let bb = z.outline.bbox(0);
                union_bbox(
                    &mut bbox,
                    Rect::new(
                        iu_mm(bb.get_left()),
                        iu_mm(bb.get_top()),
                        iu_mm(bb.get_right()),
                        iu_mm(bb.get_bottom()),
                    ),
                );
                layers.insert(z.layer);
                subpolys += 1;
            }
            // A region must carry filled copper (under the layer filter); a
            // cluster of only pads/tracks is loose connectivity, not a pour.
            if subpolys == 0 {
                continue;
            }
            let bbox = bbox.unwrap_or_else(|| Rect::new(0.0, 0.0, 0.0, 0.0));
            let centroid = if area > 1e-12 {
                (wcx / area, wcy / area)
            } else {
                ((bbox.x0 + bbox.x1) / 2.0, (bbox.y0 + bbox.y1) / 2.0)
            };
            let kind = if c.is_orphaned() {
                // No same-net pad in the cluster — floating copper. KiCad's
                // `CN_CLUSTER::IsOrphaned` → isolated island.
                "orphaned"
            } else {
                // Carries same-net pad(s) but is severed from the main plane.
                "single-connection"
            };
            regions.push(Region {
                cluster_idx: ci,
                is_main: false,
                kind,
                layers: layers.into_iter().collect(),
                all_layers: all_layers.into_iter().collect(),
                area_mm2: area,
                centroid,
                bbox,
                pads,
                subpolys,
                // Filled in below, once the main pour is known.
                via_fixable: true,
            });
        }

        // Main pour = the region with the most pads (tie: largest area). That
        // cluster is the plane; pads outside it are stranded.
        let main_idx = regions
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                a.pads
                    .cmp(&b.pads)
                    .then(a.area_mm2.partial_cmp(&b.area_mm2).unwrap_or(std::cmp::Ordering::Equal))
            })
            .map(|(i, _)| i);
        let main_cluster = main_idx.map(|i| {
            regions[i].is_main = true;
            regions[i].kind = "main";
            regions[i].cluster_idx
        });

        // R4-T4.6 — with the main pour identified, decide per island whether a
        // stitch via can bond it: only a layer the MAIN pour is on and this
        // island is NOT can carry new copper down the barrel.
        let main_layers: Vec<PcbLayerId> = main_idx
            .map(|i| regions[i].all_layers.clone())
            .unwrap_or_default();
        for r in regions.iter_mut() {
            r.via_fixable =
                r.is_main || main_layers.iter().any(|l| !r.all_layers.contains(l));
        }

        // Sort MAIN-first, then by area desc; remember each cluster's region id.
        regions.sort_by(|a, b| {
            b.is_main
                .cmp(&a.is_main)
                .then(b.area_mm2.partial_cmp(&a.area_mm2).unwrap_or(std::cmp::Ordering::Equal))
        });
        let region_id_of = |cluster_idx: usize| -> Option<usize> {
            regions.iter().position(|r| r.cluster_idx == cluster_idx)
        };

        // --- stranded pads: net pads NOT in the main pour's cluster ----------
        let mut stranded: Vec<StrandedPad> = Vec::new();
        let mut main_pad: Option<String> = None;
        if let Some(main_cluster) = main_cluster {
            if let Some(pads) = net_index.pads_by_net().get(&net) {
                for &(f, p) in pads {
                    let pad = &board.footprints[f].pads[p];
                    let cn = algo
                        .item_map
                        .get(&BoardItemRef::Pad(f, p))
                        .and_then(|v| v.first())
                        .copied();
                    let in_main = cn.map(|id| cluster_of[id]) == Some(main_cluster);
                    if in_main {
                        // R4-T4.6 — remember one, as the `route --to` target for
                        // a group no via can reach.
                        if main_pad.is_none() {
                            main_pad = Some(crate::load::pad_ref_string(board, f, p));
                        }
                        continue;
                    }
                    let pos = pad_pos(board, f, p);
                    let cu = pad.padstack.layer_set.cu_stack();
                    let layer = if cu.is_empty() {
                        "?".to_string()
                    } else {
                        cu.iter().map(|l| Lset::name(*l)).collect::<Vec<_>>().join(",")
                    };
                    let cluster = cn.map(|id| cluster_of[id]).filter(|&c| c != usize::MAX);
                    let region = cluster.and_then(region_id_of);
                    let cu_layers: Vec<PcbLayerId> = cu.to_vec();
                    let island_layers: &[PcbLayerId] = region
                        .and_then(|rid| regions.get(rid))
                        .map(|r| r.all_layers.as_slice())
                        .unwrap_or(&[]);
                    let via_fixable = main_layers
                        .iter()
                        .any(|l| !island_layers.contains(l) && !cu_layers.contains(l));
                    stranded.push(StrandedPad {
                        refdes: board.footprints[f].reference().to_string(),
                        pad: pad.number.clone(),
                        x: iu_mm(pos.x),
                        y: iu_mm(pos.y),
                        layer,
                        region,
                        cluster,
                        group: usize::MAX,
                        via_fixable,
                    });
                }
            }
        }
        stranded.sort_by(|a, b| a.refdes.cmp(&b.refdes).then(a.pad.cmp(&b.pad)));

        // --- stitch groups: stranded pads sharing a connectivity cluster ------
        let mut groups: Vec<StitchGroup> = Vec::new();
        let mut group_of_cluster: std::collections::HashMap<usize, usize> =
            std::collections::HashMap::new();
        for (si, s) in stranded.iter_mut().enumerate() {
            let via_fixable = s.via_fixable;
            let gi = match s.cluster {
                Some(c) => *group_of_cluster.entry(c).or_insert_with(|| {
                    groups.push(StitchGroup { region: s.region, pads: Vec::new(), via_fixable: false });
                    groups.len() - 1
                }),
                None => {
                    groups.push(StitchGroup { region: s.region, pads: Vec::new(), via_fixable: false });
                    groups.len() - 1
                }
            };
            groups[gi].pads.push(si);
            // A group is via-fixable if ANY of its (already mutually joined)
            // pads is: one stitch anywhere reconnects all of them. [R4-T4.6]
            groups[gi].via_fixable |= via_fixable;
            s.group = gi;
        }

        reports.push(NetReport {
            net_code: net,
            net_name: net_index.code_to_name_or(net, &net.to_string()),
            regions,
            stranded,
            groups,
            main_layers,
            main_pad,
        });
    }
    reports
}

/// Per-pour-net island summary for `fill`'s one-line tail: `(name, regions,
/// stranded, stitch_groups)`. Built from the same clustering path, no layer
/// filter, every pour net. Cheap enough to run once after a fill.
pub fn fill_summary(board: &Board) -> Vec<(String, usize, usize, usize)> {
    let net_index = NetIndex::build(board);
    build_reports(board, &net_index, None, None)
        .iter()
        .map(|r| (r.net_name.clone(), r.regions.len(), r.stranded.len(), r.groups.len()))
        .collect()
}

/// Format the `fill` island tail lines (one per fragmented pour net, else a
/// single all-clear line). Returns an empty Vec only when the board has no pour
/// nets at all.
pub fn fill_summary_lines(board: &Board) -> Vec<String> {
    let sums = fill_summary(board);
    if sums.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = sums
        .iter()
        .filter(|(_, regions, stranded, _)| *regions > 1 || *stranded > 0)
        .map(|(name, regions, stranded, groups)| {
            if *stranded > 0 {
                format!(
                    "islands: {name} {regions} region(s), {stranded} pad(s) stranded from main pour \
                     in {groups} stitch group(s) — one stitch per group; \
                     `pcbr islands --net {name}` names a pad for each"
                )
            } else {
                format!("islands: {name} {regions} region(s), {stranded} pad(s) stranded from main pour")
            }
        })
        .collect();
    if lines.is_empty() {
        lines.push(format!(
            "islands: all {} copper pour(s) contiguous (0 pads stranded)",
            sums.len()
        ));
    }
    lines
}

/// Round to µm (3 decimals) — every coordinate `islands` emits is a JSON NUMBER.
fn um(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// JSON value for `fill`'s output `islands` field: one entry per pour net.
pub fn fill_summary_json(board: &Board) -> Value {
    Value::Array(
        fill_summary(board)
            .into_iter()
            .map(|(net, regions, stranded, groups)| {
                json!({
                    "net": net,
                    "regions": regions,
                    "stranded_pads": stranded,
                    "stitch_groups": groups,
                })
            })
            .collect(),
    )
}

/// R4-T4.6 — why no stitch via can bond this group, phrased for what it is: an
/// island that already spans the main pour's layers, or a bare pad with nothing
/// on the other layers to reach.
fn no_via_reason(r: &NetReport, in_island: bool) -> String {
    let layers = r.main_layers.iter().map(|l| Lset::name(*l)).collect::<Vec<_>>().join(",");
    if in_island {
        format!(
            "this island already carries copper on every layer the main pour is on ({layers}), \
             so a stitch via would only bridge the island to ITSELF \u{2014} it needs a track out"
        )
    } else {
        format!(
            "the main pour is only on {layers} and this pad already reaches those layer(s), so a \
             via would put copper on layers the pour does not occupy, reaching nothing \u{2014} \
             it needs a track out"
        )
    }
}

fn report_json(r: &NetReport, board_path: &str) -> Value {
    let regions: Vec<Value> = r
        .regions
        .iter()
        .enumerate()
        .map(|(id, reg)| {
            let layers: Vec<String> = reg.layers.iter().map(|l| Lset::name(*l)).collect();
            json!({
                "id": id,
                "is_main": reg.is_main,
                "kind": reg.kind,
                "layer": layers.join(","),
                "layers": layers,
                "area_mm2": (reg.area_mm2 * 1000.0).round() / 1000.0,
                // `centroid`/`bbox` are OBJECTS ({x,y} / {x0,y0,x1,y1}) — iterating
                // one yields its KEYS, which is how a consumer's `round()` met a
                // string (R3-09). Kept for compatibility; `centroid_mm` /
                // `bbox_mm` carry the same numbers as plain arrays, the
                // `[x0,y0,x1,y1]` shape `list`/`place-check` use for `bbox_mm`.
                "centroid": { "x": um(reg.centroid.0), "y": um(reg.centroid.1) },
                "centroid_mm": [um(reg.centroid.0), um(reg.centroid.1)],
                "bbox": { "x0": um(reg.bbox.x0), "y0": um(reg.bbox.y0),
                          "x1": um(reg.bbox.x1), "y1": um(reg.bbox.y1) },
                "bbox_mm": [um(reg.bbox.x0), um(reg.bbox.y0), um(reg.bbox.x1), um(reg.bbox.y1)],
                "pads": reg.pads,
                "zone_subpolys": reg.subpolys,
                // R4-T4.6 — whether a stitch VIA can bond this island to the
                // main pour, and what to do when it cannot.
                "via_fixable": reg.via_fixable,
                "fix": if reg.is_main { "none" } else if reg.via_fixable { "via" } else { "track" },
            })
        })
        .collect();
    let stranded: Vec<Value> = r
        .stranded
        .iter()
        .map(|s| {
            json!({
                "ref": s.refdes,
                "pad": s.pad,
                "x": um(s.x),
                "y": um(s.y),
                "layer": s.layer,
                "region": s.region,
                "group": s.group,
                // R4-T4.6 — can a via ON THIS PAD reach the main pour?
                "via_fixable": s.via_fixable,
            })
        })
        .collect();
    let via_cmd = |x: f64, y: f64| {
        format!(
            "pcbr via --board {board_path} --at {:.3},{:.3} --net {}",
            x, y, r.net_name
        )
    };
    let groups: Vec<Value> = r
        .groups
        .iter()
        .enumerate()
        .map(|(gi, g)| {
            let names: Vec<String> =
                g.pads.iter().map(|&i| format!("{}.{}", r.stranded[i].refdes, r.stranded[i].pad)).collect();
            // R4-T4.6 — the representative is a pad a via can actually reach the
            // main pour from, when the group has one.
            let rep_i = g
                .pads
                .iter()
                .copied()
                .find(|&i| r.stranded[i].via_fixable)
                .unwrap_or(g.pads[0]);
            let rep = &r.stranded[rep_i];
            // R4-T4.6 (second half) — SAY that the other pads of the group are
            // interchangeable. On a 0.4 mm-pitch QFN the representative's via is
            // often un-placeable (the smallest fab-legal via lands 0.075 mm from
            // the neighbouring pad) and the group mechanism already has the
            // answer — "stitch a different pad of this group" — but only the
            // text form said so, in prose. Here it is as data.
            let alternatives: Vec<Value> = g
                .pads
                .iter()
                .copied()
                .filter(|&i| i != rep_i)
                .map(|i| {
                    let s = &r.stranded[i];
                    json!({
                        "pad": format!("{}.{}", s.refdes, s.pad),
                        "at": [um(s.x), um(s.y)],
                        "layer": s.layer,
                        "via_fixable": s.via_fixable,
                        "command": via_cmd(s.x, s.y),
                    })
                })
                .collect();
            let track_target = r.main_pad.clone();
            let (fix, why, command) = if g.via_fixable {
                (
                    "via",
                    format!(
                        "the main pour reaches {} — a via here can bond to it",
                        r.main_layers
                            .iter()
                            .map(|l| Lset::name(*l))
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                    via_cmd(rep.x, rep.y),
                )
                } else {
                    (
                        "track",
                        no_via_reason(r, g.region.is_some()),
                        match &track_target {
                            Some(t) => format!(
                                "pcbr route --board {board_path} --from {}.{} --to {t}",
                                rep.refdes, rep.pad
                            ),
                            None => format!(
                                "pcbr route --board {board_path} --from {}.{} --to \
                                 <a {} pad in the main pour>",
                                rep.refdes, rep.pad, r.net_name
                            ),
                        },
                    )
                };
            json!({
                "group": gi,
                "region": g.region,
                "pads": names,
                "pad_count": g.pads.len(),
                "representative": format!("{}.{}", rep.refdes, rep.pad),
                "at": [um(rep.x), um(rep.y)],
                "layer": rep.layer,
                "via_fixable": g.via_fixable,
                "fix": fix,
                "why": why,
                "command": command,
                // Every other pad of the group, each with a runnable via command:
                // one stitch anywhere in the group reconnects all of it, so a
                // refused via at `representative` is not a dead end.
                "alternatives": alternatives,
                "if_refused": if g.pads.len() > 1 {
                    "every pad in this group is already joined to the others — if the via at \
                     `representative` is refused (too close to a neighbouring pad on a fine-pitch \
                     part), run one of `alternatives` instead; any ONE of them reconnects the group"
                } else {
                    "this group has a single pad, so there is no alternative stitch point — if \
                     the via is refused, route a track out (`fix`/`command` say where)"
                },
            })
        })
        .collect();
    json!({
        "net": r.net_name,
        "net_code": r.net_code,
        "fill_state": "current",
        // R4-T4.6 — the layers the MAIN pour occupies; an island already on all
        // of them cannot be reached by a via (see `stitch_groups[].via_fixable`).
        "main_pour_layers": r.main_layers.iter().map(|l| Lset::name(*l)).collect::<Vec<_>>(),
        "main_pour_pad": r.main_pad,
        "summary": {
            "net": r.net_name,
            "regions": r.regions.len(),
            "islands": r.island_count(),
            "stranded_pads": r.stranded.len(),
            "stitch_groups": r.groups.len(),
        },
        "regions": regions,
        "stranded_pads": stranded,
        // One entry per group of stranded pads that are already joined to each
        // other: stitching ANY ONE pad of a group reconnects the whole group,
        // so `stitch_groups.len()` is the number of stitches needed, not
        // `stranded_pads.len()`. `representative` is a suggestion; if a via
        // there is refused, any other pad in `pads` does the same job. [R3-47]
        "stitch_groups": groups,
    })
}

fn print_text(reports: &[NetReport], board_path: &str) {
    if reports.is_empty() {
        println!("islands: no copper-pour nets on this board");
        return;
    }
    for r in reports {
        if r.regions.is_empty() {
            println!(
                "islands: net {} (code {}) — no filled copper (not a pour, or unfilled)",
                r.net_name, r.net_code
            );
            continue;
        }
        println!(
            "islands: net {} (code {}) — {} region(s), {} island(s), {} pad(s) stranded ({} stitch group(s))",
            r.net_name,
            r.net_code,
            r.regions.len(),
            r.island_count(),
            r.stranded.len(),
            r.groups.len()
        );
        for (id, reg) in r.regions.iter().enumerate() {
            let layers: Vec<String> = reg.layers.iter().map(|l| Lset::name(*l)).collect();
            let tag = if reg.is_main { "MAIN  " } else { "island" };
            // R4-T4.6 — say which islands a stitch via cannot reach at all.
            let fix = if reg.is_main {
                String::new()
            } else if reg.via_fixable {
                " via-fixable".to_string()
            } else {
                format!(
                    " NOT via-fixable (already on {} — a via would bridge it to itself; \
                     needs a track out)",
                    layers.join(",")
                )
            };
            println!(
                "  region {id:<2} {tag} {:<11} area {:>9.3} mm²  pads {:>3}  centroid ({:.3},{:.3})  [{}]{fix}",
                layers.join(","),
                reg.area_mm2,
                reg.pads,
                reg.centroid.0,
                reg.centroid.1,
                reg.kind,
            );
        }
        if r.stranded.is_empty() {
            println!("  stranded pads: none (every net pad is in the main pour)");
        } else {
            println!(
                "  stranded pads ({}) in {} stitch group(s) — pads in one group are already \
                 joined, so stitching ANY ONE of them (a `via` on it, then `fill`) reconnects the group:",
                r.stranded.len(),
                r.groups.len()
            );
            for (gi, g) in r.groups.iter().enumerate() {
                // `region` is the reported island this group sits in; `None`
                // means no reported region — bare floating copper, or (under
                // `--layer`) an island filtered out by the layer scope.
                let where_ = match g.region {
                    Some(rid) => format!("island region {rid}"),
                    None => "unbonded".to_string(),
                };
                let rep_i = g
                    .pads
                    .iter()
                    .copied()
                    .find(|&i| r.stranded[i].via_fixable)
                    .unwrap_or(g.pads[0]);
                let rep = &r.stranded[rep_i];
                if g.via_fixable {
                    println!(
                        "    group {gi:<2} [{where_}] {} pad(s); e.g. `pcbr via --board {board_path} --at {:.3},{:.3} --net {}` ({}.{})",
                        g.pads.len(),
                        rep.x,
                        rep.y,
                        r.net_name,
                        rep.refdes,
                        rep.pad
                    );
                } else {
                    // R4-T4.6 — a via cannot help here; do not suggest one.
                    let target = r
                        .main_pad
                        .clone()
                        .unwrap_or_else(|| format!("<a {} pad in the main pour>", r.net_name));
                    println!(
                        "    group {gi:<2} [{where_}] {} pad(s); NO STITCH VIA CAN FIX THIS: \
                         {}. Fix: \
                         `pcbr route --board {board_path} --from {}.{} --to {target}`",
                        g.pads.len(),
                        no_via_reason(r, g.region.is_some()),
                        rep.refdes,
                        rep.pad,
                    );
                }
                if g.pads.len() > 1 && g.via_fixable {
                    // R4-T4.6 — atmega328p's 0.4 mm-pitch QFN: the suggested via
                    // was un-placeable (the smallest fab-legal via came 0.075 mm
                    // from the neighbouring pad) and the way out — another pad of
                    // the SAME group — was already computed but never spelled out.
                    println!(
                        "      (any ONE pad of this group does the job — if the via above is \
                         REFUSED for clearance on a fine-pitch part, stitch one of the other \
                         pad(s) listed below instead; they are already joined to it)"
                    );
                }
                for &i in &g.pads {
                    let s = &r.stranded[i];
                    let id = format!("{}.{}", s.refdes, s.pad);
                    println!(
                        "      {id:<9} @ ({:.3}, {:.3})  {:<11} [{where_}]",
                        s.x, s.y, s.layer
                    );
                }
            }
        }
    }
}

/// `islands [--net NAME|CODE] [--layer L] --board B [--json]` — report a pour
/// net's filled-copper regions + the pads stranded out of the main plane.
pub fn islands(board_path: &str, net: Option<&str>, layer: Option<&str>, as_json: bool) {
    let board = crate::load::load(board_path);
    let net_index = NetIndex::build(&board);
    let net_filter = net.map(|spec| net_index.resolve(spec));
    let layer_filter = layer.map(|name| {
        Lset::name_to_layer(name)
            .filter(|l| l.is_copper())
            .unwrap_or_else(|| die(&format!("--layer '{name}' is not a copper layer")))
    });

    let reports = build_reports(&board, &net_index, net_filter, layer_filter);

    if as_json {
        let doc = json!({
            "nets": reports.iter().map(|r| report_json(r, board_path)).collect::<Vec<_>>()
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        print_text(&reports, board_path);
    }
}
