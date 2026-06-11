//! Diagnostic (not part of the QA port): for the boards whose refill produced
//! clearance violations, run the same kicad-drc clearance check on
//! (a) the stored fills and (b) pcbnew-9.0.2-refilled fills, to separate
//! zone-filler bugs from DRC-engine or stored-fill artifacts.

use std::process::Command;

use kicad_drc::drc_item::DrcCode;
use kicad_drc::providers::copper_clearance::CopperClearanceProvider;
use kicad_drc::test_provider::{DrcTestContext, DrcTestProvider};
use kicad_pcb::board::Board;

const QA: &str = "/root/workspace/kicad/qa/data/pcbnew";

fn parse(path: &str) -> Board {
    let pcb = std::fs::read(path).expect("board file");
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, path)
        .unwrap_or_else(|e| panic!("parse {path}: {e:?}"))
}

fn clearance_violations(board: &Board, src: &str) -> usize {
    let pro = src.replace(".kicad_pcb", ".kicad_pro");
    let project: Option<serde_json::Value> =
        std::fs::read_to_string(pro).ok().and_then(|t| serde_json::from_str(&t).ok());
    let dru = std::fs::read_to_string(src.replace(".kicad_pcb", ".kicad_dru")).ok();

    let prepared =
        kicad_drc::board_adapter::prepare_drc(board, project.as_ref(), dru.as_deref(), true)
            .expect("prepare");

    let provider =
        CopperClearanceProvider::new(prepared.snapshot.clone(), prepared.state.clone());
    let mut sink = Vec::new();
    let mut ctx = DrcTestContext::new(&prepared.engine, &mut sink);
    provider.run(&mut ctx);

    let v = prepared.state.borrow().violations.clone();
    let viol: Vec<_> = v.iter().filter(|r| r.item.code == DrcCode::Clearance).collect();
    for r in &viol {
        println!("    {:?} at {:?} layer {:?}", r.item.ids, r.position, r.layer);
    }
    viol.len()
}

fn our_refill_opt(path: &str, iterative: bool) -> Board {
    let mut board = parse(path);
    let pro = path.replace(".kicad_pcb", ".kicad_pro");
    let project: Option<serde_json::Value> =
        std::fs::read_to_string(pro).ok().and_then(|t| serde_json::from_str(&t).ok());
    let dru = std::fs::read_to_string(path.replace(".kicad_pcb", ".kicad_dru")).ok();
    let prepared =
        kicad_drc::board_adapter::prepare_drc(&board, project.as_ref(), dru.as_deref(), true)
            .expect("prepare");
    let zone_idx: Vec<usize> = (0..board.zones.len()).collect();
    let mut filler = kicad_zone_filler::ZoneFiller::new(
        &mut board,
        &prepared.engine,
        prepared.snapshot.clone(),
        kicad_zone_filler::zone_filler::FillOptions { iterative_refill: iterative },
    );
    filler.fill(&zone_idx, false);
    drop(filler);
    board
}

fn our_refill(path: &str) -> Board {
    our_refill_opt(path, true)
}

#[test]
#[ignore]
fn drc_on_our_fills_non_iterative() {
    for rel in ["issue7086", "issue5102", "issue6039"] {
        let path = format!("{QA}/{rel}.kicad_pcb");
        let ours = our_refill_opt(&path, false);
        println!("{rel}: OUR fills (non-iterative):");
        let n = clearance_violations(&ours, &path);
        println!("{rel}: ours-noniter={n}");
    }
}

#[test]
#[ignore]
fn drc_on_our_fills_with_positions() {
    for rel in ["issue7086", "issue5102", "issue5830", "issue6039"] {
        let path = format!("{QA}/{rel}.kicad_pcb");
        let ours = our_refill(&path);
        println!("{rel}: OUR fills:");
        let n = clearance_violations(&ours, &path);
        println!("{rel}: ours={n}");
    }
}

#[test]
#[ignore]
fn drc_on_stored_and_oracle_fills() {
    for rel in ["issue7086", "issue5102", "issue5830", "issue6039"] {
        let path = format!("{QA}/{rel}.kicad_pcb");

        // (a) stored fills
        let stored = parse(&path);
        println!("{rel}: STORED fills:");
        let stored_v = clearance_violations(&stored, &path);
        drop(stored);

        // (b) 9.0.2 oracle refill
        let tmp = format!("/tmp/dbg_{rel}.kicad_pcb");
        let script = format!(
            "import pcbnew\nb = pcbnew.LoadBoard({path:?})\npcbnew.ZONE_FILLER(b).Fill(b.Zones())\npcbnew.SaveBoard({tmp:?}, b)\n"
        );
        let out = Command::new("python3").arg("-c").arg(&script).output().expect("python");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

        let oracle = parse(&tmp);
        println!("{rel}: ORACLE-refilled fills:");
        let oracle_v = clearance_violations(&oracle, &path);
        let _ = std::fs::remove_file(&tmp);

        println!("{rel}: stored={stored_v} oracle={oracle_v}");
    }
}

#[test]
#[ignore]
fn debug_zone_layer_rules_eval() {
    use kicad_drc::drc_rule::DrcConstraintType;
    use kicad_pcb::layer_ids::PcbLayerId;

    let path = format!("{QA}/issue23339_zone_layer_rules.kicad_pcb");
    let board = parse(&path);
    let project: Option<serde_json::Value> = std::fs::read_to_string(
        path.replace(".kicad_pcb", ".kicad_pro"),
    )
    .ok()
    .and_then(|t| serde_json::from_str(&t).ok());
    let dru = std::fs::read_to_string(path.replace(".kicad_pcb", ".kicad_dru")).ok();
    println!("dru loaded: {}", dru.is_some());

    let prepared =
        kicad_drc::board_adapter::prepare_drc(&board, project.as_ref(), dru.as_deref(), true)
            .expect("prepare");

    let mut hv = None;
    let mut lv = None;
    for zone in &board.zones {
        let net = board
            .net_info
            .net_by_code(zone.connected.net_code)
            .map(|n| n.net_name.clone())
            .unwrap_or_default();
        println!("zone net {} uuid {}", net, zone.item.uuid.as_string());
        if net == "HV_NET" {
            hv = Some(zone.item.uuid.as_string());
        } else if net == "LV_NET" {
            lv = Some(zone.item.uuid.as_string());
        }
    }

    let item = |uuid: &str| {
        prepared
            .snapshot
            .item_by_uuid
            .get(uuid)
            .map(|&id| prepared.snapshot.items[id].drc.clone())
            .expect("zone in snapshot")
    };
    let hv = item(&hv.unwrap());
    let lv = item(&lv.unwrap());
    println!("hv netclass: {:?} nets {:?}", hv.netclass_names, hv.net_name);
    println!("lv netclass: {:?} nets {:?}", lv.netclass_names, lv.net_name);

    for layer in [PcbLayerId::FCu, PcbLayerId::In1Cu] {
        let c = prepared.engine.eval_rules(
            DrcConstraintType::Clearance,
            Some(&hv),
            Some(&lv),
            layer,
        );
        println!("{layer:?}: min={} rule={:?}", c.value.min(), c.parent_rule);
    }
}

#[test]
#[ignore]
fn debug_issue7086_geometry() {
    use kicad_math::vector2d::Vector2I;

    let path = format!("{QA}/issue7086.kicad_pcb");
    let center = Vector2I::new(135651037, 86114313);
    let win = 3_000_000;

    let dump = |board: &Board, label: &str| {
        for zone in &board.zones {
            let uuid = zone.item.uuid.as_string();
            let short = &uuid[..8];
            if let Some(fill) = zone.filled_polys_list.get(&kicad_pcb::layer_ids::PcbLayerId::FCu)
            {
                for oi in 0..fill.outline_count() {
                    let chain = fill.outline(oi);
                    let pts: Vec<_> = (0..chain.point_count())
                        .map(|i| chain.cpoint(i))
                        .filter(|p| {
                            (p.x - center.x).abs() < win && (p.y - center.y).abs() < win
                        })
                        .collect();
                    if !pts.is_empty() {
                        println!("{label} zone {short} outline {oi}: {pts:?}");
                    }
                }
            }
        }
    };

    let ours = our_refill_opt(&path, false);
    dump(&ours, "OURS ");
    drop(ours);

    let tmp = "/tmp/dbg7086.kicad_pcb";
    let script = format!(
        "import pcbnew\nb = pcbnew.LoadBoard({path:?})\npcbnew.ZONE_FILLER(b).Fill(b.Zones())\npcbnew.SaveBoard({tmp:?}, b)\n"
    );
    let out = std::process::Command::new("python3").arg("-c").arg(&script).output().unwrap();
    assert!(out.status.success());
    let oracle = parse(tmp);
    let _ = std::fs::remove_file(tmp);
    dump(&oracle, "ORACL");
}

#[test]
#[ignore]
fn debug_issue7086_distance() {
    use kicad_drc::drc_rule::DrcConstraintType;
    use kicad_math::vector2d::Vector2I;
    use kicad_pcb::layer_ids::PcbLayerId;

    let path = format!("{QA}/issue7086.kicad_pcb");
    let board0 = parse(&path);
    let prepared = kicad_drc::board_adapter::prepare_drc(&board0, None, None, true).unwrap();
    let item = |uuid: &str| {
        prepared
            .snapshot
            .item_by_uuid
            .get(uuid)
            .map(|&id| prepared.snapshot.items[id].drc.clone())
            .unwrap()
    };
    let a = item("b02bdf94-121b-4c0b-a3bd-0ba2ae3939a1");
    let b = item("e7ecb53d-fd7c-49db-a8d2-c65b406b5f83");
    let c = prepared.engine.eval_rules(
        DrcConstraintType::Clearance,
        Some(&a),
        Some(&b),
        PcbLayerId::FCu,
    );
    println!("DRC clearance min = {} rule={:?}", c.value.min(), c.parent_rule);
    drop(board0);

    let ours = our_refill_opt(&path, false);
    let fa = ours
        .zones
        .iter()
        .find(|z| z.item.uuid.as_string().starts_with("b02bdf94"))
        .unwrap()
        .filled_polys_list
        .get(&PcbLayerId::FCu)
        .unwrap();
    let fb = ours
        .zones
        .iter()
        .find(|z| z.item.uuid.as_string().starts_with("e7ecb53d"))
        .unwrap()
        .filled_polys_list
        .get(&PcbLayerId::FCu)
        .unwrap();

    let center = Vector2I::new(135651037, 86114313);
    let win = 4_000_000i32;
    let segs = |poly: &kicad_math::shape_poly_set::ShapePolySet| {
        let mut out = Vec::new();
        let mut it = poly.iterate_segments_with_holes();
        while let Some((s, _)) = it.next_seg() {
            if (s.a.x - center.x).abs() < win && (s.a.y - center.y).abs() < win {
                out.push(s);
            }
        }
        out
    };

    let sa = segs(fa);
    let sb = segs(fb);
    let mut best = i32::MAX;
    let mut best_pair = None;
    for x in &sa {
        for y in &sb {
            let d = x.distance_seg(y);
            if d < best {
                best = d;
                best_pair = Some((*x, *y));
            }
        }
    }
    println!("min fill-fill distance near corner: {best} ({best_pair:?})");
}

#[test]
#[ignore]
fn debug_issue7086_knockout_consistency() {
    use kicad_math::shape_poly_set::CornerStrategy;
    use kicad_pcb::layer_ids::PcbLayerId;

    let path = format!("{QA}/issue7086.kicad_pcb");
    let ours = our_refill_opt(&path, false);
    let fa = ours
        .zones
        .iter()
        .find(|z| z.item.uuid.as_string().starts_with("b02bdf94"))
        .unwrap()
        .filled_polys_list
        .get(&PcbLayerId::FCu)
        .unwrap();
    let fb = ours
        .zones
        .iter()
        .find(|z| z.item.uuid.as_string().starts_with("e7ecb53d"))
        .unwrap()
        .filled_polys_list
        .get(&PcbLayerId::FCu)
        .unwrap();

    // Rebuild the knockout exactly like knockout_zone_clearance would:
    let mut ko = fb.clone_drop_triangulation();
    ko.inflate_with_linked_holes(508000 + 5000, CornerStrategy::RoundAllCorners, 5000);

    let mut overlap = fa.clone_drop_triangulation();
    overlap.boolean_intersection(&ko);
    println!(
        "b02 fill ∩ (e7e fill + gap) outlines={} area={:.1}",
        overlap.outline_count(),
        overlap.area()
    );
    if overlap.outline_count() > 0 {
        let bb = overlap.bbox(0);
        println!("overlap bbox {:?}", bb);
    }
}

#[test]
#[ignore]
fn debug_inflate_dip() {
    use kicad_math::shape_poly_set::CornerStrategy;
    use kicad_math::vector2d::Vector2I;
    use kicad_pcb::layer_ids::PcbLayerId;

    let path = format!("{QA}/issue7086.kicad_pcb");
    let ours = our_refill_opt(&path, false);
    let fb = ours
        .zones
        .iter()
        .find(|z| z.item.uuid.as_string().starts_with("e7ecb53d"))
        .unwrap()
        .filled_polys_list
        .get(&PcbLayerId::FCu)
        .unwrap();

    let mut ko = fb.clone_drop_triangulation();
    ko.inflate_with_linked_holes(513000, CornerStrategy::RoundAllCorners, 5000);

    let center = Vector2I::new(135600000, 85590000);
    let win = 2_000_000i32;
    let segs = |poly: &kicad_math::shape_poly_set::ShapePolySet| {
        let mut out = Vec::new();
        let mut it = poly.iterate_segments_with_holes();
        while let Some((s, _)) = it.next_seg() {
            if (s.a.x - center.x).abs() < win && (s.a.y - center.y).abs() < win {
                out.push(s);
            }
        }
        out
    };

    let mut best = i32::MAX;
    for x in &segs(&ko) {
        for y in &segs(fb) {
            best = best.min(x.distance_seg(y));
        }
    }
    println!("knockout-to-fill min distance near corner: {best} (radius 513000)");

    // Also synthetic: inflate a sharp 90-degree corner square and measure dip.
    let mut sq = kicad_math::shape_poly_set::ShapePolySet::new();
    sq.new_outline();
    sq.append(Vector2I::new(0, 0));
    sq.append(Vector2I::new(10_000_000, 0));
    sq.append(Vector2I::new(10_000_000, 10_000_000));
    sq.append(Vector2I::new(0, 10_000_000));
    let mut infl = sq.clone_drop_triangulation();
    infl.inflate(513000, CornerStrategy::RoundAllCorners, 5000, false);

    // min distance from corner (0,0) to inflated boundary
    let corner = Vector2I::new(0, 0);
    let mut best2 = i64::MAX;
    let mut it = infl.iterate_segments_with_holes();
    while let Some((s, _)) = it.next_seg() {
        let d = s.distance(corner) as i64;
        best2 = best2.min(d);
    }
    println!("synthetic square corner: min dist = {best2} (radius 513000, maxerr 5000)");
}

#[test]
#[ignore]
fn debug_hatch_thermal_diff() {
    use kicad_pcb::layer_ids::PcbLayerId;

    let path = format!("{QA}/hatch_thermal_connectivity/hatch_thermal_connectivity.kicad_pcb");
    let stored = parse(&path);
    for (zi, z) in stored.zones.iter().enumerate() {
        for (layer, fill) in &z.filled_polys_list {
            println!(
                "STORED zone {zi} ({}) {:?}: outlines={} area={:.3e}",
                z.zone_name,
                layer,
                fill.outline_count(),
                fill.area()
            );
            for oi in 0..fill.outline_count() {
                println!("   outline {oi}: area {:.3e} bbox {:?}", fill.outline(oi).area(true), fill.outline(oi).bbox(0));
            }
        }
    }
    drop(stored);

    let ours = our_refill_opt(&path, true);
    for (zi, z) in ours.zones.iter().enumerate() {
        for (layer, fill) in &z.filled_polys_list {
            println!(
                "OURS   zone {zi} ({}) {:?}: outlines={} area={:.3e}",
                z.zone_name,
                layer,
                fill.outline_count(),
                fill.area()
            );
            for oi in 0..fill.outline_count() {
                println!("   outline {oi}: area {:.3e} bbox {:?}", fill.outline(oi).area(true), fill.outline(oi).bbox(0));
            }
        }
    }
    let _ = PcbLayerId::FCu;
}

#[test]
#[ignore]
fn debug_hatch_thermal_holes() {
    use kicad_pcb::layer_ids::PcbLayerId;

    let path = format!("{QA}/hatch_thermal_connectivity/hatch_thermal_connectivity.kicad_pcb");
    let stored = parse(&path);
    let dump_holes = |fill: &kicad_math::shape_poly_set::ShapePolySet, label: &str| {
        for oi in 0..fill.outline_count() {
            println!(
                "{label}: outline {oi} pts={} holes={}",
                fill.outline(oi).point_count(),
                fill.hole_count(oi)
            );
            for hi in 0..fill.hole_count(oi) {
                let h = fill.hole(oi, hi);
                println!(
                    "{label}:   hole {hi} area {:.3e} bbox {:?}",
                    h.area(true),
                    h.bbox(0)
                );
            }
        }
    };
    if let Some(f) = stored.zones[0].filled_polys_list.get(&PcbLayerId::FCu) {
        dump_holes(f, "STORED");
    }
    drop(stored);
    let ours = our_refill_opt(&path, true);
    if let Some(f) = ours.zones[0].filled_polys_list.get(&PcbLayerId::FCu) {
        dump_holes(f, "OURS");
    }
}

/// Regression coverage for the i_overlay 7.0.0 `find_contour` unbounded-growth
/// defect: filling issue7325 zone 3 on B.Cu used to hang/OOM (a single ~2 GB
/// contour Vec) inside `ShapePolySet::boolean_subtract` (fill minus clearance
/// knockouts). Fixed in the vendored `third_party/i_overlay` (workspace
/// `[patch.crates-io]`); the kicad-math-level minimal repro lives in
/// `crates/kicad-math/tests/test_boolean_issue7325_regression.rs`.
///
/// The board's file version (20250926) postdates pcbnew 9.0.2, so a 9.0.2
/// python-refill oracle comparison is not possible; the stored-fill
/// differential (`stored_fill_differential_issue7325`) classifies the refill
/// against the board's stored fills instead.
#[test]
fn issue7325_zone3_bcu_fill_completes_and_is_sane() {
    use kicad_pcb::layer_ids::PcbLayerId;

    let path = format!("{QA}/issue7325.kicad_pcb");
    let mut board = parse(&path);
    let prepared =
        kicad_drc::board_adapter::prepare_drc(&board, None, None, true).expect("prepare");

    let mut board_outline = kicad_math::shape_poly_set::ShapePolySet::new();
    let outline_valid = kicad_zone_filler::board_outline::board_polygon_outlines(
        &board,
        &mut board_outline,
    );
    assert!(outline_valid, "issue7325 board outline must be valid");
    let zone_outline = board.zones[3].poly.clone();

    // Full fill pipeline (including island removal — `fill_single_zone` alone
    // returns the pre-island-removal polys, which legitimately stick out of
    // the board outline until unconnected islands are dropped).
    let mut filler = kicad_zone_filler::ZoneFiller::new(
        &mut board,
        &prepared.engine,
        prepared.snapshot.clone(),
        kicad_zone_filler::zone_filler::FillOptions { iterative_refill: false },
    );
    filler.fill(&[3], false);
    drop(filler);
    let fill = board.zones[3]
        .filled_polys_list
        .get(&PcbLayerId::BCu)
        .expect("zone 3 B.Cu fill must exist")
        .clone();

    assert!(fill.outline_count() > 0, "zone 3 B.Cu fill must be non-empty");
    assert!(fill.area() > 0.0);

    // fill ⊆ board outline (same tolerance as the differential invariants:
    // integer-rounded boundary clipping can leave sub-µm² slivers).
    let mut outside_board = fill.clone_drop_triangulation();
    outside_board.boolean_subtract(&board_outline);
    assert!(
        outside_board.area().abs() < 1e6,
        "fill extends {} nm² outside the board outline",
        outside_board.area()
    );

    // fill ⊆ zone outline.
    let mut outside_zone = fill.clone_drop_triangulation();
    outside_zone.boolean_subtract(&zone_outline);
    assert!(
        outside_zone.area().abs() < 1e6,
        "fill extends {} nm² outside the zone outline",
        outside_zone.area()
    );
}
