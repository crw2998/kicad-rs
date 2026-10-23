//! Differential verification: drive the full board Session API over real corpus
//! files through a NativeFs/MemFs-backed `Session`, and assert each result is
//! byte/value-IDENTICAL to a direct crate-API call on the same input.
//!
//! Zero tolerance: any mismatch is a binding-layer bug. The corpus is a diverse
//! set of qa/data/pcbnew boards plus demos (incl. a big one).

use std::path::Path;

use kicad_drc::report::ResolvedViolation;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};
use kicad_pcb::board::Board;
use kicad_wasm::types::{FabOutput, PlotFormat};
use kicad_wasm::Session;

const PCBNEW: &str = "/root/workspace/kicad/qa/data/pcbnew";
const DEMOS: &str = "/root/workspace/kicad/demos";

/// (directory, file-stem). At least 10 diverse boards + demos incl. a big one.
fn boards() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = [
        "issue12609",
        "issue1358", // has .kicad_pro
        "issue14130",
        "issue14334",
        "issue15280",
        "issue16182",
        "fill_bad",
        "intersectingzones",
        "issue12831",
        "issue18142",
    ]
    .iter()
    .map(|s| (PCBNEW.to_string(), s.to_string()))
    .collect();

    // Demos (incl. larger boards).
    for (dir, file) in [
        ("ecc83", "ecc83-pp"),
        ("pic_programmer", "pic_programmer"),
        ("microwave", "microwave"),
        ("interf_u", "interf_u"),
    ] {
        let p = Path::new(DEMOS).join(dir).join(format!("{file}.kicad_pcb"));
        if p.exists() {
            v.push((Path::new(DEMOS).join(dir).to_string_lossy().into_owned(), file.to_string()));
        }
    }
    v
}

/// Replace ISO-8601 timestamps (`YYYY-MM-DDThh:mm:ss`) with a fixed token so
/// embedded wall-clock dates in plot output can't flake a byte comparison made
/// a second apart. (Not a binding concern; on wasm the clock is epoch-stubbed.)
fn strip_ts(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let digit = |c: u8| c.is_ascii_digit();
    while i < b.len() {
        if i + 19 <= b.len()
            && digit(b[i]) && digit(b[i + 1]) && digit(b[i + 2]) && digit(b[i + 3])
            && b[i + 4] == b'-' && b[i + 7] == b'-' && b[i + 10] == b'T'
            && b[i + 13] == b':' && b[i + 16] == b':'
            && digit(b[i + 17]) && digit(b[i + 18])
        {
            out.push_str("<TS>");
            i += 19;
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn parse(path: &Path) -> Board {
    let mut board = kicad_pcb::parse_board_bytes(&read(path), &path.to_string_lossy())
        .unwrap_or_else(|e| panic!("parse {}: {e:?}", path.display()));
    // Loaders set the runtime file name (kicad-cli does; the binding's
    // open_board does) — plot/fab default output names derive from its base,
    // so the direct reference must carry the same base as the Session side.
    board.file_name = path.to_string_lossy().into_owned();
    board
}

/// Open a board through a NativeFs-rooted Session (the full VFS path).
fn open_session(dir: &str, stem: &str) -> (Session, u32) {
    let sess = Session::native_rooted(dir).expect("native_rooted");
    let h = sess.open_board(&format!("{stem}.kicad_pcb")).expect("open_board");
    (sess, h)
}

#[test]
fn board_save_round_trips_and_matches_string() {
    // The binding-layer invariant: `saveBoard` writes through the VFS
    // atomic_write path *exactly* the bytes the direct writer
    // (`format_board_to_string`, exposed as `boardToString`) produces for the
    // same parsed board — the binding must not mutate, drop, or re-encode. We
    // compare `saveBoard` readback against `boardToString` of the *same* open
    // document (so it is anchored to one parse, sidestepping the parser's
    // per-parse uuid/track-order nondeterminism for items lacking a stored
    // uuid). Both sides flow through the binding, isolating its save plumbing.
    for (dir, stem) in boards() {
        let (sess, h) = open_session(&dir, &stem);

        let via_string = sess.board_to_string(h).expect("board_to_string");

        let out = format!("{stem}.out.kicad_pcb");
        sess.save_board(h, Some(out.clone())).expect("save_board");
        let saved = sess.vfs().read(&out).expect("read saved");
        assert_eq!(saved, via_string.as_bytes(), "saveBoard bytes != boardToString for {stem}");
        assert!(!saved.is_empty(), "saved board is empty for {stem}");
    }
}

#[test]
fn board_get_nets_equals_direct() {
    for (dir, stem) in boards() {
        let path = Path::new(&dir).join(format!("{stem}.kicad_pcb"));
        let direct = parse(&path);
        let expected: Vec<(i32, String)> =
            direct.net_info.iter().map(|n| (n.net_code, n.net_name.clone())).collect();

        let (sess, h) = open_session(&dir, &stem);
        let nets = sess.board_get_nets(h).expect("board_get_nets");
        let got: Vec<(i32, String)> = nets.iter().map(|n| (n.code, n.name.clone())).collect();
        assert_eq!(got, expected, "nets mismatch for {stem}");
    }
}

#[test]
fn board_get_items_and_by_net_are_self_consistent() {
    for (dir, stem) in boards() {
        let (sess, h) = open_session(&dir, &stem);

        // All items (empty filter): every connectable item's kiid is unique and
        // its net (when present) round-trips through items_by_net.
        let all = sess.board_get_items(h, vec![]).expect("board_get_items");
        assert!(!all.is_empty(), "expected some items for {stem}");

        // For each distinct net present on an item, items_by_net must return a
        // superset containing that item's kiid.
        use std::collections::BTreeSet;
        let mut nets: BTreeSet<i32> = BTreeSet::new();
        for it in &all {
            if let Some(n) = it.net {
                nets.insert(n);
            }
        }
        for &net in nets.iter().take(8) {
            let by_net = sess.board_items_by_net(h, net).expect("items_by_net");
            let kiids: BTreeSet<String> = by_net.iter().filter_map(|i| i.kiid.clone()).collect();
            for it in all.iter().filter(|i| i.net == Some(net)) {
                if let Some(k) = &it.kiid {
                    assert!(kiids.contains(k), "items_by_net({net}) missing {k} in {stem}");
                }
            }
        }
    }
}

#[test]
fn run_drc_equals_direct_run_all_drc() {
    for (dir, stem) in boards() {
        let path = Path::new(&dir).join(format!("{stem}.kicad_pcb"));
        let board = parse(&path);

        // Direct call: same inputs (project/dru companions if present), same
        // options the binding uses (mm units, default mask, no parity).
        let pro = path.with_extension("kicad_pro");
        let project: Option<serde_json::Value> = std::fs::read_to_string(&pro)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let dru = path.with_extension("kicad_dru");
        let dru_text = std::fs::read_to_string(&dru).ok();

        let options = DrcRunOptions {
            units: DrcUnits::Mm,
            report_all_track_errors: false,
            check_parity: false,
            board_path: None,
            severity_mask: kicad_drc::drc_rule::Severity::Error as u32
                | kicad_drc::drc_rule::Severity::Warning as u32,
            quick: false,
            zone_connections: None,
            providers: kicad_drc::run_all::DrcProviderSet::ALL,
        };
        let direct = run_all_drc(&board, project.as_ref(), dru_text.as_deref(), &options)
            .unwrap_or_else(|e| panic!("direct DRC {stem}: {e:?}"));

        let (sess, h) = open_session(&dir, &stem);
        let pro_arg = pro.exists().then(|| format!("{stem}.kicad_pro"));
        let dru_arg = dru.exists().then(|| format!("{stem}.kicad_dru"));
        let report = sess.run_drc(h, pro_arg, dru_arg).expect("run_drc");

        // Compare the three sections by (code, message, items) — the binding's
        // DTO mapping must reproduce the direct result exactly.
        assert_eq!(
            section(&direct.violations),
            report.violations.iter().map(|v| (v.code.clone(), v.message.clone(), v.items.clone())).collect::<Vec<_>>(),
            "DRC violations mismatch for {stem}"
        );
        assert_eq!(
            section(&direct.unconnected),
            report.unconnected.iter().map(|v| (v.code.clone(), v.message.clone(), v.items.clone())).collect::<Vec<_>>(),
            "DRC unconnected mismatch for {stem}"
        );
        assert_eq!(
            section(&direct.parity),
            report.parity.iter().map(|v| (v.code.clone(), v.message.clone(), v.items.clone())).collect::<Vec<_>>(),
            "DRC parity mismatch for {stem}"
        );
    }
}

fn section(v: &[ResolvedViolation]) -> Vec<(String, String, Vec<String>)> {
    v.iter()
        .map(|r| (r.item.settings_key().to_string(), r.item.error_message(), r.item.ids.clone()))
        .collect()
}

/// One zone's filled polygons, keyed by layer id: `[(layer, [outline-points])]`.
type ZoneFill = Vec<(i32, Vec<Vec<(i32, i32)>>)>;

/// Canonical, order-independent fingerprint of every zone's filled polygons
/// (per layer), so the fill RESULT can be compared without tripping over
/// parser uuid/track-order nondeterminism.
fn fill_fingerprint(board: &Board) -> Vec<ZoneFill> {
    let mut per_zone: Vec<ZoneFill> = Vec::new();
    for z in &board.zones {
        let mut layers: ZoneFill = Vec::new();
        for (layer, poly) in &z.filled_polys_list {
            let mut outlines: Vec<Vec<(i32, i32)>> = Vec::new();
            for oi in 0..poly.outline_count() {
                let chain = poly.outline(oi);
                outlines.push((0..chain.point_count()).map(|i| {
                    let p = chain.cpoint(i);
                    (p.x, p.y)
                }).collect());
            }
            outlines.sort();
            layers.push((*layer as i32, outlines));
        }
        layers.sort();
        per_zone.push(layers);
    }
    per_zone.sort();
    per_zone
}

#[test]
fn refill_zones_equals_direct_filler() {
    use kicad_drc::board_adapter::prepare_drc;
    use kicad_zone_filler::zone_filler::FillOptions;
    use kicad_zone_filler::ZoneFiller;
    for (dir, stem) in boards() {
        let path = Path::new(&dir).join(format!("{stem}.kicad_pcb"));

        // Direct refill (the kicad-zone-filler driver pattern).
        let mut direct = parse(&path);
        let prepared = prepare_drc(&direct, None, None, true)
            .unwrap_or_else(|e| panic!("prepare {stem}: {e:?}"));
        let zi: Vec<usize> = (0..direct.zones.len()).collect();
        {
            let mut filler = ZoneFiller::new(&mut direct, &prepared.engine, prepared.snapshot.clone(), FillOptions::default());
            filler.fill(&zi, false);
        }
        let expected = fill_fingerprint(&direct);

        // Session refill, then re-parse its serialized output and fingerprint.
        let (sess, h) = open_session(&dir, &stem);
        sess.refill_zones(h).expect("refill_zones");
        let serialized = sess.board_to_string(h).expect("board_to_string");
        let via = kicad_pcb::parse_board_bytes(serialized.as_bytes(), &stem).expect("re-parse refilled");
        let got = fill_fingerprint(&via);

        assert_eq!(got, expected, "zone-fill result mismatch for {stem}");
    }
}

#[test]
#[allow(clippy::field_reassign_with_default)]
fn plot_board_equals_direct_plotter() {
    use kicad_pcb_plot::pcb_plotter::PcbPlotter;
    // SVG single-file plot: Session output must equal a direct PcbPlotter run.
    for (dir, stem) in boards().into_iter().take(6) {
        let path = Path::new(&dir).join(format!("{stem}.kicad_pcb"));
        let board = parse(&path);

        let mut opts = kicad_pcb::pcb_plot_params::PcbPlotParams::default();
        opts.format = kicad_pcb::pcb_plot_params::PlotFormat::Svg;
        opts.scale = 1.0;
        opts.auto_scale = false;
        opts.svg_precision = 4;
        let layers = board.enabled_layers().seq_stackup_for_plotting();
        let mut plotter = PcbPlotter::new(&board, &opts);
        plotter.generator_version = "9.0.2".to_owned();
        // Single-mode output path `<base>.svg`, mirroring the binding (which
        // mirrors kicad-cli's single-mode default file name).
        let out_path = format!("{stem}.svg");
        let direct = plotter.plot(&out_path, &layers, &[], false, true, None, None, None).expect("direct plot");
        // Normalize the embedded wall-clock timestamp so a 1-second boundary
        // between the two runs can't flake the byte comparison.
        let expected: Vec<(String, String)> = direct
            .into_iter()
            .map(|o| (o.file_name, strip_ts(&String::from_utf8_lossy(&o.bytes))))
            .collect();

        let (sess, h) = open_session(&dir, &stem);
        let got = sess.plot_board(h, PlotFormat::Svg, None).expect("plot_board");
        let got_pairs: Vec<(String, String)> = got
            .into_iter()
            .map(|o| (o.file_name, strip_ts(&String::from_utf8_lossy(&o.bytes))))
            .collect();
        assert_eq!(got_pairs, expected, "SVG plot mismatch for {stem}");
    }
}

#[test]
fn export_fab_equals_direct_writers() {
    use kicad_fab::gendrill_excellon_writer::ExcellonWriter;
    use kicad_fab::gendrill_writer_base::ZerosFmt;
    for (dir, stem) in boards() {
        let path = Path::new(&dir).join(format!("{stem}.kicad_pcb"));
        let board = parse(&path);

        // Excellon drill, binding defaults: metric, decimal, absolute, combined.
        let mut w = ExcellonWriter::new(&board);
        w.set_format(true, ZerosFmt::Decimal, 3, 3);
        w.set_options(false, false, kicad_math::vector2d::Vector2I::new(0, 0), true);
        w.set_route_mode_for_oval_holes(false);
        // Normalize the embedded wall-clock timestamp (the Excellon header's
        // `; DRILL file {KiCad …} date <ISO-8601>` line) so a 1-second boundary
        // between the two runs can't flake the byte comparison — same reasoning
        // as the SVG plot test above, which has always used `strip_ts`.
        let expected: Vec<(String, String)> = w
            .create_drill_files()
            .into_iter()
            .map(|f| (f.filename, strip_ts(&f.contents)))
            .collect();

        let (sess, h) = open_session(&dir, &stem);
        let got = sess.export_fab(h, FabOutput::DrillExcellon).expect("export_fab");
        let got_pairs: Vec<(String, String)> = got
            .into_iter()
            .map(|o| (o.file_name, strip_ts(&String::from_utf8_lossy(&o.bytes))))
            .collect();
        assert_eq!(got_pairs, expected, "excellon drill mismatch for {stem}");
    }
}
