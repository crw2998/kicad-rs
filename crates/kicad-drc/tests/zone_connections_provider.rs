//! Integration tests for the `zone_connections` DRC provider
//! (`DRCE_STARVED_THERMAL`), ported from
//! `qa/tests/pcbnew/drc/test_drc_starved_thermal.cpp`.
//!
//! These tests wire up the full host pipeline the C++ `DRC_TOOL` /
//! `kicad-cli` performs before the provider runs: load the board, refill the
//! zones with `kicad-zone-filler` (`KI_TEST::FillZones`), then build the
//! [`ZoneConnectionsInput`] snapshot (resolve `ZONE_CONNECTION` /
//! `THERMAL_RELIEF_GAP` / `MIN_RESOLVED_SPOKES`, build pad thermal-relief
//! outlines, gather single-connection isolated islands and manual track/shape
//! spokes from connectivity) and run the provider.
//!
//! The build helper (`build_starved_thermal_input`) is the host wiring that a
//! production `board_adapter` would own; it lives here because it depends on
//! `kicad-zone-filler` (a dev-only dependency of this crate to avoid a normal
//! dependency cycle).

use std::path::{Path, PathBuf};

use kicad_connectivity::board_index::BoardItemRef;
use kicad_connectivity::{ConnectivityData, EXCLUDE_ZONES};
use kicad_drc::board_adapter::{prepare_drc, PreparedDrc};
use kicad_drc::drc_item::DrcCode;
use kicad_drc::drc_rule::{DrcConstraintType, Severity};
use kicad_drc::providers::zone_connections::{
    ShapeSpoke, ThermalCandidate, TrackSpoke, ZoneConnectionsInput, ZoneConnectionsProvider,
    ZoneLayerFill,
};
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};
use kicad_eda::eda_shape::ShapeT;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::padstack::PadShape;
use kicad_pcb::zones::ZoneConnection;
use kicad_zone_filler::item_transforms::pad_transform_shape_to_polygon;
use kicad_zone_filler::convert_shapes::ErrorLoc;
use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::ZoneFiller;

const QA_PCB: &str = "/root/workspace/kicad/qa/data/pcbnew";

/// `pad->TransformShapeToPolygon(.., ARC_LOW_DEF, ..)` — 0.02 mm.
const ARC_LOW_DEF: i32 = 20_000;

const DEMOS: &str = "/root/workspace/kicad/demos";

fn board_path(rel: &str) -> PathBuf {
    Path::new(QA_PCB).join(format!("{rel}.kicad_pcb"))
}

/// Resolve a board path in `qa/data/pcbnew` or, failing that, in `demos`.
fn board_path_any(rel: &str) -> String {
    let qa = board_path(rel);
    if qa.exists() {
        return qa.to_string_lossy().into_owned();
    }
    Path::new(DEMOS).join(format!("{rel}.kicad_pcb")).to_string_lossy().into_owned()
}

fn load_board(rel: &str) -> Board {
    let pcb = std::fs::read(board_path(rel)).expect("board file");
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, rel)
        .unwrap_or_else(|e| panic!("parse {rel}: {e:?}"))
}

fn load_board_any(rel: &str) -> Board {
    let pcb = std::fs::read(board_path_any(rel)).expect("board file");
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, rel)
        .unwrap_or_else(|e| panic!("parse {rel}: {e:?}"))
}

/// The directory holding the resolved board (qa or demos).
fn sidecar(rel: &str, ext: &str) -> Option<String> {
    for base in [QA_PCB, DEMOS] {
        let p = Path::new(base).join(format!("{rel}.{ext}"));
        if p.exists() {
            return std::fs::read_to_string(&p).ok();
        }
    }
    None
}

fn load_project(rel: &str) -> Option<serde_json::Value> {
    sidecar(rel, "kicad_pro").and_then(|t| serde_json::from_str(&t).ok())
}

fn load_dru(rel: &str) -> Option<String> {
    sidecar(rel, "kicad_dru")
}

fn prepare(board: &Board, rel: &str) -> PreparedDrc {
    prepare_drc(board, load_project(rel).as_ref(), load_dru(rel).as_deref(), true)
        .unwrap_or_else(|e| panic!("prepare {rel}: {e:?}"))
}

/// Connection points of a copper graphic shape (`PCB_SHAPE::GetConnectionPoints`,
/// the non-filled subset that appears in the corpus).
fn shape_connection_points(shape: &kicad_pcb::pcb_shape::PcbShape) -> Vec<Vector2I> {
    let s = &shape.shape;
    match s.shape {
        ShapeT::Segment | ShapeT::Bezier => vec![s.start, s.end],
        ShapeT::Arc => vec![s.get_arc_mid(), s.start, s.end],
        _ => Vec::new(),
    }
}

/// `KI_TEST::FillZones` + build the provider input on the refilled board.
///
/// Returns the `(ZoneConnectionsInput, PreparedDrc)` — the prepared engine is
/// needed to run the provider (MIN_RESOLVED_SPOKES resolution is rule-driven).
fn build_starved_thermal_input(board: &mut Board, rel: &str) -> (ZoneConnectionsInput, PreparedDrc) {
    let prepared = prepare(board, rel);

    // Refill every zone with the board's own settings (kicad-cli refills before
    // DRC; we mirror that so both sides use freshly-filled zones).
    let zone_idx: Vec<usize> = (0..board.zones.len()).collect();
    let mut filler = ZoneFiller::new(
        board,
        &prepared.engine,
        prepared.snapshot.clone(),
        FillOptions { iterative_refill: false },
    );
    filler.fill(&zone_idx, false);

    // Build the input while the filler is alive (it owns the resolution).
    let input = collect_input(&filler, &prepared);
    (input, prepared)
}

fn collect_input(filler: &ZoneFiller, prepared: &PreparedDrc) -> ZoneConnectionsInput {
    let board = filler.board();

    // Connectivity over the refilled board (for single-connection islands +
    // manual spokes).
    let mut conn = ConnectivityData::build(board);
    let islands = conn.fill_isolated_islands();

    let mut input = ZoneConnectionsInput::default();
    // Cache the (zone, layer) → fill index so candidates share one fill entry.
    let mut fill_index: std::collections::HashMap<(usize, i32), usize> =
        std::collections::HashMap::new();

    for (zi, zone) in board.zones.iter().enumerate() {
        // m_DRCCopperZones: copper zones, excluding rule areas and teardrops.
        if zone.is_rule_area || zone.is_teardrop_area() {
            continue;
        }
        if (zone.layer_set & kicad_pcb::lset::Lset::all_cu()).is_empty() {
            continue;
        }

        let zone_netcode = zone.connected.net_code;
        let zone_uuid = zone.item.uuid.as_string();

        let copper_layers: Vec<PcbLayerId> = zone
            .layer_set
            .iter()
            .filter(|l| kicad_pcb::lset::Lset::all_cu().test(*l))
            .collect();

        for layer in copper_layers {
            let Some(fill) = zone.filled_polys_list.get(&layer) else { continue };
            if fill.outline_count() == 0 {
                continue;
            }

            for (f, footprint) in board.footprints.iter().enumerate() {
                for (p, pad) in footprint.pads.iter().enumerate() {
                    // Quick "connected" tests. (The C++ pad/zone bbox-overlap
                    // pre-filter is a pure optimization — non-overlapping pads
                    // produce zero spokes and are skipped anyway — so it is
                    // omitted here.)
                    if pad.connected.net_code != zone_netcode || pad.connected.net_code <= 0 {
                        continue;
                    }
                    if !filler.pad_flashes_layer(f, p, layer) {
                        continue;
                    }

                    // Resolve ZONE_CONNECTION (must be THERMAL).
                    let conn_type = filler.eval_zone_connection_for(zi, f, p, layer);
                    if conn_type != ZoneConnection::Thermal {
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
                        manual_spokes(board, &mut conn, f, p, layer);

                    // Fill entry (shared per zone-layer).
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

    input
}

/// Connected tracks + copper graphics for a pad
/// (`connectivity->GetConnectedTracks(pad)` and
/// `GetConnectedItems(pad, EXCLUDE_ZONES)` filtered to `PCB_SHAPE` on layer).
fn manual_spokes(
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
            BoardItemRef::Shape(di) => {
                if let Some(BoardDrawingItem::Shape(s)) = board.drawings.get(di) {
                    if s.item.layer == layer {
                        let pts = shape_connection_points(s);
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

/// Run the provider on a built input; return the starved-thermal violations.
fn run_provider(input: ZoneConnectionsInput, prepared: &PreparedDrc) -> Vec<kicad_drc::drc_item::DrcItem> {
    let provider = ZoneConnectionsProvider::new(input);
    let mut sink = Vec::new();
    {
        let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
        provider.run(&mut ctx);
    }
    sink.into_iter().filter(|v| v.code == DrcCode::StarvedThermal).collect()
}

/// Multiset of `(zone_uuid, pad_uuid)` violation keys from my provider.
fn provider_keys(violations: &[kicad_drc::drc_item::DrcItem]) -> Vec<(String, String)> {
    let mut keys: Vec<(String, String)> = violations
        .iter()
        .map(|v| {
            (
                v.ids.first().cloned().unwrap_or_default(),
                v.ids.get(1).cloned().unwrap_or_default(),
            )
        })
        .collect();
    keys.sort();
    keys
}

// ---------------------------------------------------------------------------
// Ported C++ qa case: test_drc_starved_thermal.cpp::DRCStarvedThermal
// ---------------------------------------------------------------------------

/// `{ "test_starved_thermal", 2 }` — master expects 2 starved-thermal
/// violations after refilling. (KiCad 9.0.2 reports 3; the extra one is
/// suppressed on master because copper graphic shapes now count as thermal
/// connections — documented in COVERAGE.md / the oracle whitelist.)
#[test]
fn starved_thermal_fixture() {
    let rel = "test_starved_thermal";
    let mut board = load_board(rel);
    let (input, prepared) = build_starved_thermal_input(&mut board, rel);
    let violations = run_provider(input, &prepared);

    for v in &violations {
        eprintln!("starved_thermal: {}", v.error_message());
    }

    assert_eq!(
        violations.len(),
        2,
        "expected 2 starved-thermal violations on test_starved_thermal (master semantics)"
    );

    // Every violation carries the C++ message shape.
    for v in &violations {
        let msg = v.error_message();
        assert!(msg.starts_with("Thermal relief connection to zone incomplete"), "{msg}");
        assert!(
            msg.contains("min spoke count")
                || msg.contains("custom spoke count")
                || msg.contains("isolated island"),
            "{msg}"
        );
        assert!(msg.contains("layer F.Cu"), "{msg}");
        // Two affected items: zone + pad.
        assert_eq!(v.ids.len(), 2, "zone + pad item ids");
    }
}

/// `{ "issue19090/issue19090", 0 }` — copper graphic shapes count as thermal
/// connections, so master reports **0** starved-thermal violations.
#[test]
fn issue19090_copper_graphic_thermal() {
    let rel = "issue19090/issue19090";
    let mut board = load_board(rel);
    let (input, prepared) = build_starved_thermal_input(&mut board, rel);
    let violations = run_provider(input, &prepared);

    for v in &violations {
        eprintln!("issue19090 starved_thermal: {}", v.error_message());
    }

    assert_eq!(
        violations.len(),
        0,
        "issue19090: copper graphic shapes count as spokes → 0 violations (master)"
    );
}

// ---------------------------------------------------------------------------
// Oracle differential vs kicad-cli 9.0.2 (`#[ignore]`, requires kicad-cli).
// ---------------------------------------------------------------------------

/// Run the installed `kicad-cli pcb drc` and return the multiset of
/// `(zone_uuid, pad_uuid)` keys for `starved_thermal` violations.
fn oracle_keys(pcb_abspath: &str) -> Option<Vec<(String, String)>> {
    let tmp = format!("/tmp/drc_oracle_{}.json", std::process::id());
    let status = std::process::Command::new("kicad-cli")
        .args(["pcb", "drc", "--format", "json", "--severity-all", "-o", &tmp, pcb_abspath])
        .status()
        .ok()?;
    if !status.success() && !Path::new(&tmp).exists() {
        return None;
    }
    let text = std::fs::read_to_string(&tmp).ok()?;
    let _ = std::fs::remove_file(&tmp);
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;

    let mut keys: Vec<(String, String)> = Vec::new();
    if let Some(vs) = json.get("violations").and_then(|v| v.as_array()) {
        for v in vs {
            if v.get("type").and_then(|t| t.as_str()) != Some("starved_thermal") {
                continue;
            }
            let items = v.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
            let zone = items
                .first()
                .and_then(|i| i.get("uuid"))
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .to_string();
            let pad = items
                .get(1)
                .and_then(|i| i.get("uuid"))
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .to_string();
            keys.push((zone, pad));
        }
    }
    keys.sort();
    Some(keys)
}

/// Per-board oracle whitelist: counts of *explained* directional differences.
struct Whitelist {
    /// `oracle - provider`: violations the 9.0.2 oracle reports that the
    /// provider (master semantics) suppresses — the **copper-graphics gap**
    /// (`drc_test_provider_zone_connections.cpp:244-269`: master counts
    /// connected copper-graphic shapes as thermal spokes; 9.0.2 does not).
    copper_graphic: usize,
    /// `provider - oracle`: violations the provider reports that 9.0.2 does
    /// not — the **fill-algorithm gap**: `kicad-zone-filler` (i_overlay round
    /// joins) places thermal-spoke faces up to ~`max_error` differently from
    /// 9.0.2's Clipper2 fill, so a near-threshold pad can resolve one fewer
    /// spoke on our fill (documented in kicad-zone-filler/COVERAGE.md, the
    /// thermal-spoke-placement structural bucket).
    fill_gap: usize,
}

/// Compare my provider's `starved_thermal` violations against the 9.0.2 oracle
/// over ≥6 corpus boards carrying thermal-relief zones.
///
/// Both sides operate on freshly-refilled zones (kicad-cli refills before DRC;
/// the provider harness refills with `kicad-zone-filler`). The comparison keys
/// on the `(zone_uuid, pad_uuid)` item pair. Every difference is attributed to
/// one of the two documented whitelist categories (copper-graphics master gap,
/// fill-algorithm gap) — zero *unexplained* differences.
#[test]
#[ignore = "requires kicad-cli 9.0.2 oracle"]
fn oracle_starved_thermal_diff() {
    let boards: &[(&str, Whitelist)] = &[
        ("issue5830", Whitelist { copper_graphic: 0, fill_gap: 0 }),
        ("interf_u/interf_u", Whitelist { copper_graphic: 0, fill_gap: 0 }),
        // 1 copper-graphic-suppressed pad each (master 2/0 vs oracle 3/1).
        ("test_starved_thermal", Whitelist { copper_graphic: 1, fill_gap: 0 }),
        ("issue19090/issue19090", Whitelist { copper_graphic: 1, fill_gap: 0 }),
        ("net_tie_drc", Whitelist { copper_graphic: 0, fill_gap: 0 }),
        ("issue2528", Whitelist { copper_graphic: 0, fill_gap: 0 }),
        ("padstacks", Whitelist { copper_graphic: 0, fill_gap: 0 }),
        // 2 tiny 45°-rotated SMD GND pads (B1/A12 of a coincident pad pair)
        // resolve 1 spoke on our fill vs 2 on 9.0.2's — fill-placement gap.
        ("stonehenge", Whitelist { copper_graphic: 0, fill_gap: 2 }),
    ];

    let mut compared = 0usize;
    let mut clean_matches = 0usize;

    for (rel, wl) in boards {
        let pcb = board_path_any(rel);
        if !Path::new(&pcb).exists() {
            eprintln!("skip {rel}: not present");
            continue;
        }
        let Some(oracle) = oracle_keys(&pcb) else {
            eprintln!("skip {rel}: oracle unavailable");
            continue;
        };

        let mut board = load_board_any(rel);
        let (input, prepared) = build_starved_thermal_input(&mut board, rel);
        let mine = provider_keys(&run_provider(input, &prepared));

        compared += 1;

        // oracle - provider (copper-graphics gap) and provider - oracle
        // (fill-algorithm gap).
        let mut oracle_only = oracle.clone();
        let mut provider_only: Vec<(String, String)> = Vec::new();
        for key in &mine {
            if let Some(pos) = oracle_only.iter().position(|k| k == key) {
                oracle_only.remove(pos);
            } else {
                provider_only.push(key.clone());
            }
        }

        assert_eq!(
            oracle_only.len(),
            wl.copper_graphic,
            "{rel}: oracle-only (copper-graphics gap) = {oracle_only:?} \
             (expected {}); provider={mine:?} oracle={oracle:?}",
            wl.copper_graphic
        );
        assert_eq!(
            provider_only.len(),
            wl.fill_gap,
            "{rel}: provider-only (fill-algorithm gap) = {provider_only:?} \
             (expected {}); provider={mine:?} oracle={oracle:?}",
            wl.fill_gap
        );

        if wl.copper_graphic == 0 && wl.fill_gap == 0 {
            clean_matches += 1;
        }

        eprintln!(
            "{rel}: provider={} oracle={} (copper-graphics gap {}, fill gap {})",
            mine.len(),
            oracle.len(),
            wl.copper_graphic,
            wl.fill_gap
        );
    }

    assert!(compared >= 6, "compared {compared} boards, need >= 6");
    eprintln!("oracle diff: {compared} boards compared, {clean_matches} exact matches");
}

// ---------------------------------------------------------------------------
// Unit tests for the ported spoke-counting / decision logic (synthetic).
// ---------------------------------------------------------------------------

mod logic {
    use super::*;
    use kicad_math::shape_line_chain::ShapeLineChain;

    /// Build a square pad outline centred at `c` with half-extent `h`.
    fn square(c: Vector2I, h: i32) -> ShapeLineChain {
        let mut sl = ShapeLineChain::new();
        sl.append_xy(c.x - h, c.y - h);
        sl.append_xy(c.x + h, c.y - h);
        sl.append_xy(c.x + h, c.y + h);
        sl.append_xy(c.x - h, c.y + h);
        sl.set_closed(true);
        sl
    }

    fn poly_from_chain(ch: &ShapeLineChain) -> ShapePolySet {
        let mut ps = ShapePolySet::new();
        ps.add_outline(ch);
        ps
    }

    fn run(input: ZoneConnectionsInput) -> Vec<kicad_drc::drc_item::DrcItem> {
        // A minimal engine is enough — the provider does not call eval_rules.
        let prepared = prepare(&Board::default(), "__none__");
        let provider = ZoneConnectionsProvider::new(input);
        let mut sink = Vec::new();
        {
            let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
            provider.run(&mut ctx);
        }
        sink.into_iter().filter(|v| v.code == DrcCode::StarvedThermal).collect()
    }

    fn candidate(pad_outline: ShapeLineChain, min_count: i32) -> ThermalCandidate {
        ThermalCandidate {
            zone_uuid: "zone".into(),
            pad_uuid: "pad".into(),
            layer: PcbLayerId::FCu,
            layer_name: "F.Cu".into(),
            pad_pos: Vector2I::new(0, 0),
            min_count,
            constraint_name: "zone".into(),
            violating_rule: Some("board setup constraints zone fill strategy".into()),
            pad_outline,
            custom_spokes: 0,
            track_spokes: Vec::new(),
            shape_spokes: Vec::new(),
        }
    }

    /// A fill outline that crosses the pad outline through two points adds one
    /// spoke (n=2 unique intersections → 2/2 = 1 spoke). A pad needing 2 spokes
    /// with only 1 → violation.
    #[test]
    fn one_spoke_below_min_reports() {
        let pad = square(Vector2I::new(0, 0), 1_000_000);
        // A thin horizontal bar crossing the right edge of the pad: enters and
        // exits, giving 2 intersection points on one outline.
        let mut bar = ShapeLineChain::new();
        bar.append_xy(0, -100_000);
        bar.append_xy(5_000_000, -100_000);
        bar.append_xy(5_000_000, 100_000);
        bar.append_xy(0, 100_000);
        bar.set_closed(true);
        let fill = poly_from_chain(&bar);

        let mut input = ZoneConnectionsInput::default();
        input.fills.push(ZoneLayerFill { fill, single_connection_outlines: vec![] });
        input.candidates.push((candidate(pad, 2), 0));

        let v = run(input);
        assert_eq!(v.len(), 1, "1 spoke < min 2 → violation");
        let msg = v[0].error_message();
        assert!(msg.contains("min spoke count 2; actual 1"), "{msg}");
        assert_eq!(v[0].violating_rule.as_deref(), Some("board setup constraints zone fill strategy"));
    }

    /// Enough spokes → no violation.
    #[test]
    fn enough_spokes_passes() {
        let pad = square(Vector2I::new(0, 0), 1_000_000);
        // Two separate crossing bars → 2 spokes.
        let mut bar1 = ShapeLineChain::new();
        bar1.append_xy(0, -100_000);
        bar1.append_xy(5_000_000, -100_000);
        bar1.append_xy(5_000_000, 100_000);
        bar1.append_xy(0, 100_000);
        bar1.set_closed(true);
        let mut bar2 = ShapeLineChain::new();
        bar2.append_xy(-5_000_000, -100_000);
        bar2.append_xy(0, -100_000);
        bar2.append_xy(0, 100_000);
        bar2.append_xy(-5_000_000, 100_000);
        bar2.set_closed(true);
        let mut fill = poly_from_chain(&bar1);
        fill.add_outline(&bar2);

        let mut input = ZoneConnectionsInput::default();
        input.fills.push(ZoneLayerFill { fill, single_connection_outlines: vec![] });
        input.candidates.push((candidate(pad, 2), 0));

        assert_eq!(run(input).len(), 0, "2 spokes >= min 2 → ok");
    }

    /// Spokes to a single-connection isolated island are discounted. When a pad
    /// has *both* a real spoke and an island spoke but still falls short of the
    /// minimum, the C++ reports the isolated-island wording
    /// (`drc_test_provider_zone_connections.cpp:292-298`).
    #[test]
    fn isolated_island_spokes_discounted() {
        let pad = square(Vector2I::new(0, 0), 1_000_000);
        // Outline 0: an island bar crossing the right edge (ignored spoke).
        let mut island = ShapeLineChain::new();
        island.append_xy(0, -100_000);
        island.append_xy(5_000_000, -100_000);
        island.append_xy(5_000_000, 100_000);
        island.append_xy(0, 100_000);
        island.set_closed(true);
        // Outline 1: a real bar crossing the left edge (counted spoke).
        let mut real = ShapeLineChain::new();
        real.append_xy(-5_000_000, -100_000);
        real.append_xy(0, -100_000);
        real.append_xy(0, 100_000);
        real.append_xy(-5_000_000, 100_000);
        real.set_closed(true);
        let mut fill = poly_from_chain(&island);
        fill.add_outline(&real);

        let mut input = ZoneConnectionsInput::default();
        // Outline 0 is the single-connection island → its spoke is ignored.
        input.fills.push(ZoneLayerFill { fill, single_connection_outlines: vec![0] });
        // min 3: 1 real spoke + 1 ignored island spoke, still < 3 → reported.
        input.candidates.push((candidate(pad, 3), 0));

        let v = run(input);
        assert_eq!(v.len(), 1, "1 real + 1 ignored < min 3 → reported");
        let msg = v[0].error_message();
        assert!(msg.contains("spokes connected to isolated island"), "{msg}");
    }

    /// No intersections at all → not connected → skipped (no violation).
    #[test]
    fn no_connection_skipped() {
        let pad = square(Vector2I::new(0, 0), 1_000_000);
        // A far-away fill that doesn't touch the pad.
        let far = square(Vector2I::new(50_000_000, 50_000_000), 1_000_000);
        let fill = poly_from_chain(&far);

        let mut input = ZoneConnectionsInput::default();
        input.fills.push(ZoneLayerFill { fill, single_connection_outlines: vec![] });
        input.candidates.push((candidate(pad, 2), 0));

        assert_eq!(run(input).len(), 0, "no spokes at all → skipped, not reported");
    }

    /// A manual track spoke (one end inside the pad, the other in the fill)
    /// lifts the count to the minimum → no violation.
    #[test]
    fn manual_track_spoke_counts() {
        let pad = square(Vector2I::new(0, 0), 1_000_000);
        // A fill bar that gives one fill spoke.
        let mut bar = ShapeLineChain::new();
        bar.append_xy(0, -100_000);
        bar.append_xy(5_000_000, -100_000);
        bar.append_xy(5_000_000, 100_000);
        bar.append_xy(0, 100_000);
        bar.set_closed(true);
        let fill = poly_from_chain(&bar);

        let mut cand = candidate(pad, 2);
        // Track from inside the pad (0,0) to a point inside the fill bar.
        cand.track_spokes.push(TrackSpoke {
            start: Vector2I::new(0, 0),
            end: Vector2I::new(2_500_000, 0),
        });

        let mut input = ZoneConnectionsInput::default();
        input.fills.push(ZoneLayerFill { fill, single_connection_outlines: vec![] });
        input.candidates.push((cand, 0));

        assert_eq!(run(input).len(), 0, "1 fill spoke + 1 track spoke = 2 >= min 2 → ok");
    }
}

