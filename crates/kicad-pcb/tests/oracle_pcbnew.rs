//! Oracle test: ground truth extracted with the pcbnew 9.0.2 Python module
//! (`tests/data/oracle_pcbnew_9_0_2.json`, see the generation script in the
//! header comment there / the crate COVERAGE notes) must match this parser.
//!
//! Boards used (all file versions readable by 9.0.2):
//! - qa/data/cli/artwork_generation_regressions/ZoneFill-4.0.7.kicad_pcb (v4)
//! - qa/data/pcbnew/issue4257.kicad_pcb (20200119)
//! - qa/data/pcbnew/issue8003.kicad_pcb (20210722)
//! - qa/data/pcbnew/issue12109.kicad_pcb (20211014)
//! - qa/data/pcbnew/issue3812.kicad_pcb (20220308, 4-layer stackup)
//! - qa/data/pcbnew/issue18142.kicad_pcb (20240225, 6-layer)
//! - demos/complex_hierarchy/complex_hierarchy.kicad_pcb (20241229)
//! - demos/kit-dev-coldfire-xilinx_5213/... (20241229)
//! - demos/video/video.kicad_pcb (20241229)

use serde_json::Value;

use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::pcb_io_kicad_sexpr_parser::{ParsedItem, PcbIoKicadSexprParser};

const KICAD_ROOT: &str = "/root/workspace/kicad";

fn parse_board(rel: &str) -> Board {
    let path = format!("{KICAD_ROOT}/{rel}");
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut parser = PcbIoKicadSexprParser::new(&data, path.clone());
    match parser.parse() {
        Ok(ParsedItem::Board(board)) => *board,
        other => panic!("{path}: expected a board, got {other:?}"),
    }
}

fn as_i64(v: &Value) -> i64 {
    v.as_i64().expect("integer")
}

#[test]
fn boards_match_pcbnew_oracle() {
    let json = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/oracle_pcbnew_9_0_2.json"
    ))
    .expect("oracle json");
    let oracle: Value = serde_json::from_str(&json).expect("valid json");
    let oracle = oracle.as_object().expect("object");

    assert!(oracle.len() >= 8, "expected at least 8 oracle boards");

    for (rel, expected) in oracle {
        if !std::path::Path::new(&format!("{KICAD_ROOT}/{rel}")).exists() {
            eprintln!("{rel}: not present; skipping");
            continue;
        }

        let board = parse_board(rel);
        let ctx = |what: &str| format!("{rel}: {what}");

        assert_eq!(
            board.file_format_version_at_load as i64,
            as_i64(&expected["version"]),
            "{}",
            ctx("version")
        );

        // --- nets --------------------------------------------------------
        let mut codes: Vec<i32> = board.net_info.iter().map(|n| n.net_code).collect();
        codes.sort_unstable();

        assert_eq!(
            codes.len() as i64,
            as_i64(&expected["net_count"]),
            "{}",
            ctx("net count")
        );
        assert_eq!(
            codes[0] as i64,
            as_i64(&expected["net_codes_min"]),
            "{}",
            ctx("min net code")
        );
        assert_eq!(
            *codes.last().unwrap() as i64,
            as_i64(&expected["net_codes_max"]),
            "{}",
            ctx("max net code")
        );

        if codes.len() > 1 {
            let first = board.net_info.net_by_code(codes[1]).unwrap();
            assert_eq!(
                first.net_name,
                expected["first_net_name"].as_str().unwrap(),
                "{}",
                ctx("first net name")
            );
        }

        let last = board.net_info.net_by_code(*codes.last().unwrap()).unwrap();
        assert_eq!(
            last.net_name,
            expected["last_net_name"].as_str().unwrap(),
            "{}",
            ctx("last net name")
        );

        // --- footprints ----------------------------------------------------
        assert_eq!(
            board.footprints.len() as i64,
            as_i64(&expected["footprint_count"]),
            "{}",
            ctx("footprint count")
        );

        let mut refs: Vec<String> = board
            .footprints
            .iter()
            .map(|fp| fp.reference().to_string())
            .collect();
        refs.sort();

        let expected_refs: Vec<&str> = expected["references"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(refs, expected_refs, "{}", ctx("references"));

        let pad_count: usize = board.footprints.iter().map(|fp| fp.pads.len()).sum();
        assert_eq!(
            pad_count as i64,
            as_i64(&expected["pad_count"]),
            "{}",
            ctx("pad count")
        );

        // --- tracks / vias / zones / drawings ------------------------------
        let mut track_count = 0i64;
        let mut via_count = 0i64;
        let mut arc_count = 0i64;
        for t in &board.tracks {
            match t {
                TrackItem::Track(_) => track_count += 1,
                TrackItem::Via(_) => via_count += 1,
                TrackItem::Arc(_) => arc_count += 1,
            }
        }

        assert_eq!(track_count, as_i64(&expected["track_count"]), "{}", ctx("tracks"));
        assert_eq!(via_count, as_i64(&expected["via_count"]), "{}", ctx("vias"));
        assert_eq!(arc_count, as_i64(&expected["arc_count"]), "{}", ctx("arcs"));
        assert_eq!(
            board.zones.len() as i64,
            as_i64(&expected["zone_count"]),
            "{}",
            ctx("zones")
        );
        assert_eq!(
            board.drawings.len() as i64,
            as_i64(&expected["drawing_count"]),
            "{}",
            ctx("drawings")
        );

        // --- board setup ----------------------------------------------------
        assert_eq!(
            board.design_settings.board_thickness as i64,
            as_i64(&expected["board_thickness"]),
            "{}",
            ctx("board thickness")
        );
        assert_eq!(
            board.copper_layer_count() as i64,
            as_i64(&expected["copper_layer_count"]),
            "{}",
            ctx("copper layer count")
        );

        let mut enabled: Vec<i64> = board
            .enabled_layers()
            .iter()
            .map(|l| l as i64)
            .collect();
        enabled.sort_unstable();

        let expected_enabled: Vec<i64> = expected["enabled_layer_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(as_i64)
            .collect();
        assert_eq!(enabled, expected_enabled, "{}", ctx("enabled layers"));

        for (id_str, name) in expected["layer_names"].as_object().unwrap() {
            let id = id_str.parse::<i32>().unwrap();
            let layer = kicad_pcb::PcbLayerId::from_i32(id).unwrap();
            assert_eq!(
                board.layer_name(layer),
                name.as_str().unwrap(),
                "{}",
                ctx(&format!("layer {id} name"))
            );
        }

        // --- exact coordinates ----------------------------------------------
        if let Some(pos) = expected.get("first_fp_pos") {
            let fp = &board.footprints[0];
            assert_eq!(
                fp.reference(),
                expected["first_fp_ref"].as_str().unwrap(),
                "{}",
                ctx("first fp ref")
            );
            assert_eq!(fp.pos.x as i64, as_i64(&pos[0]), "{}", ctx("first fp x"));
            assert_eq!(fp.pos.y as i64, as_i64(&pos[1]), "{}", ctx("first fp y"));

            let expected_deg = expected["first_fp_orient_deg"].as_f64().unwrap();
            assert!(
                (fp.orientation.as_degrees() - expected_deg).abs() < 1e-9,
                "{}: orientation {} vs {expected_deg}",
                rel,
                fp.orientation.as_degrees()
            );

            if let Some(pad_pos) = expected.get("first_pad_pos") {
                let pad = &fp.pads[0];
                assert_eq!(
                    pad.number,
                    expected["first_pad_number"].as_str().unwrap(),
                    "{}",
                    ctx("first pad number")
                );
                assert_eq!(pad.pos.x as i64, as_i64(&pad_pos[0]), "{}", ctx("first pad x"));
                assert_eq!(pad.pos.y as i64, as_i64(&pad_pos[1]), "{}", ctx("first pad y"));

                if let Some(sz) = expected.get("first_pad_size") {
                    let size = pad.padstack.size(kicad_pcb::padstack::ALL_LAYERS);
                    assert_eq!(size.x as i64, as_i64(&sz[0]), "{}", ctx("first pad w"));
                    assert_eq!(size.y as i64, as_i64(&sz[1]), "{}", ctx("first pad h"));
                }
            }
        }

        if let Some(t) = expected.get("first_track") {
            let first = board.tracks.iter().find_map(|item| match item {
                TrackItem::Track(track) => Some(track),
                _ => None,
            });
            let track = first.expect("first track");
            assert_eq!(track.start.x as i64, as_i64(&t[0]), "{}", ctx("track sx"));
            assert_eq!(track.start.y as i64, as_i64(&t[1]), "{}", ctx("track sy"));
            assert_eq!(track.end.x as i64, as_i64(&t[2]), "{}", ctx("track ex"));
            assert_eq!(track.end.y as i64, as_i64(&t[3]), "{}", ctx("track ey"));
            assert_eq!(track.width as i64, as_i64(&t[4]), "{}", ctx("track width"));
            assert_eq!(track.item.layer as i64, as_i64(&t[5]), "{}", ctx("track layer"));
            assert_eq!(
                track.connected.net_code as i64,
                as_i64(&t[6]),
                "{}",
                ctx("track net")
            );
        }

        if let Some(v) = expected.get("first_via") {
            let first = board.tracks.iter().find_map(|item| match item {
                TrackItem::Via(via) => Some(via),
                _ => None,
            });
            let via = first.expect("first via");
            assert_eq!(via.track.start.x as i64, as_i64(&v[0]), "{}", ctx("via x"));
            assert_eq!(via.track.start.y as i64, as_i64(&v[1]), "{}", ctx("via y"));
            assert_eq!(
                via.width(kicad_pcb::padstack::ALL_LAYERS) as i64,
                as_i64(&v[2]),
                "{}",
                ctx("via width")
            );
            assert_eq!(
                via.track.connected.net_code as i64,
                as_i64(&v[3]),
                "{}",
                ctx("via net")
            );
        }

        if let Some(z) = expected.get("first_zone") {
            let zone = &board.zones[0];
            assert_eq!(
                zone.connected.net_code as i64,
                as_i64(&z["net_code"]),
                "{}",
                ctx("zone net")
            );
            assert_eq!(
                zone.poly.full_point_count() as i64,
                as_i64(&z["num_corners"]),
                "{}",
                ctx("zone corners")
            );
            assert_eq!(
                zone.zone_min_thickness as i64,
                as_i64(&z["min_thickness"]),
                "{}",
                ctx("zone min thickness")
            );

            let mut layers: Vec<i64> = zone.layer_set.iter().map(|l| l as i64).collect();
            layers.sort_unstable();
            let expected_layers: Vec<i64> =
                z["layers"].as_array().unwrap().iter().map(as_i64).collect();
            assert_eq!(layers, expected_layers, "{}", ctx("zone layers"));
        }

        // --- whole-board coordinate sums (catches any transform error) -----
        if let Some(sum) = expected.get("pad_pos_sum") {
            let (mut sx, mut sy) = (0i64, 0i64);
            for fp in &board.footprints {
                for pad in &fp.pads {
                    sx += pad.pos.x as i64;
                    sy += pad.pos.y as i64;
                }
            }
            assert_eq!(sx, as_i64(&sum[0]), "{}", ctx("pad x sum"));
            assert_eq!(sy, as_i64(&sum[1]), "{}", ctx("pad y sum"));
        }

        if let Some(sum) = expected.get("track_start_sum") {
            let (mut sx, mut sy) = (0i64, 0i64);
            for t in &board.tracks {
                let start = match t {
                    TrackItem::Track(t) => t.start,
                    TrackItem::Arc(a) => a.track.start,
                    TrackItem::Via(v) => v.track.start,
                };
                sx += start.x as i64;
                sy += start.y as i64;
            }
            assert_eq!(sx, as_i64(&sum[0]), "{}", ctx("track x sum"));
            assert_eq!(sy, as_i64(&sum[1]), "{}", ctx("track y sum"));
        }

        if let Some(rot) = expected.get("rotated_fp_count") {
            let count = board
                .footprints
                .iter()
                .filter(|fp| fp.orientation.as_degrees().abs() > 0.01)
                .count() as i64;
            assert_eq!(count, as_i64(rot), "{}", ctx("rotated footprint count"));
        }

        // ensure the drawings enum stays exhaustive in this test
        for d in board.drawings.iter().take(1) {
            let _ = matches!(d, BoardDrawingItem::Shape(_));
        }

        println!("{rel}: OK");
    }
}
