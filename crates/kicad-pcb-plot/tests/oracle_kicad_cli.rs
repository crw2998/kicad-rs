//! Byte-parity verification against C++ `kicad-cli` 9.0.2.
//!
//! For each corpus board, `kicad-cli pcb export gerbers` is run into a temp
//! directory, the same export is produced with the Rust pipeline, and every
//! produced file is byte-compared after normalizing ONLY:
//!
//! * N-1: `%TF.CreationDate` / `TF.GenerationSoftware` version /
//!   `G04 Created by KiCad (...) date ...` (volatile date + version stamps).
//! * WL-1: `%TO...%` net-attribute lines emitted before the `Dnn*` aperture
//!   select. 9.0.2 `GERBER_PLOTTER::ThickSegment/ThickArc` selected the
//!   aperture first and then emitted the attributes; master (the ported
//!   source of truth) emits the attribute first — same Gerber semantics.
//! * WL-2: `%AMFreePolyN*` macro vertex cycles are rotated to a canonical
//!   start vertex (with duplicate/collinear vertices dropped): the boolean
//!   engine (i_overlay vs Clipper2) starts the output cycle at a different
//!   vertex of the *same* polygon.
//! * WL-3: G36/G37 region vertex cycles, same canonicalization as WL-2.
//! * WL-4: closed stroked polylines (D02 + D01… returning to the start):
//!   canonical cyclic rotation + direction. 9.0.2 stroked the *fractured*
//!   outline of filled polys, master strokes the unfractured one
//!   (issue #24143); both draw the identical closed contour.
//!
//! Files whose remaining diffs come from boolean-engine fracture bridges or
//! the master-only roundrect mask-radius fix (issue #24327) are listed in
//! `SEMANTIC_FALLBACK` and compared by polygon coverage (XOR area) instead.
//!
//! SVG and PDF are compared structurally (see `svg_structural_eq` /
//! `pdf_paths_eq`); DXF vs 9.0.2 is a documented whitelisted divergence
//! (master rewrote the DXF backend to AC1018 — see COVERAGE.md).

#![allow(clippy::field_reassign_with_default)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_plot_params::{DrillMarks, PcbPlotParams, PlotFormat};
use kicad_pcb_plot::pcb_plotter::{
    apply_gerber_job_to_plot_opts, plot_gerbers_job, PcbPlotter,
};
use kicad_pcb_plot::ColorSettings;

const KICAD: &str = "/root/workspace/kicad";

fn board_path(rel: &str) -> String {
    format!("{KICAD}/{rel}")
}

fn load_board(path: &str) -> kicad_pcb::board::Board {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let mut board =
        kicad_pcb::parse_board_bytes(&data, path).unwrap_or_else(|e| panic!("parse {path}: {e}"));
    board.file_name = path.to_owned();
    board
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kicad_pcb_plot_oracle_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn run_kicad_cli(args: &[&str]) -> bool {
    Command::new("kicad-cli")
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Gerber normalization (the whitelists described in the module docs)
// ---------------------------------------------------------------------------

/// Remove duplicate and collinear vertices from a closed cycle, then rotate
/// the cycle to start at the lexicographically smallest vertex.
fn canon_cycle(mut pts: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    let n = pts.len();

    if n >= 3 {
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let p = pts[(i + n - 1) % n];
            let c = pts[i];
            let q = pts[(i + 1) % n];

            if c == p {
                continue;
            }

            let cross = (c.0 - p.0) * (q.1 - p.1) - (c.1 - p.1) * (q.0 - p.0);
            let dot = (q.0 - p.0) * (c.0 - p.0) + (q.1 - p.1) * (c.1 - p.1);

            if cross == 0 && dot >= 0 {
                continue;
            }

            out.push(c);
        }
        if out.len() >= 3 {
            pts = out;
        }
    }

    if pts.is_empty() {
        return pts;
    }

    let m = (0..pts.len()).min_by_key(|&i| pts[i]).unwrap_or(0);
    pts.rotate_left(m);
    pts
}

fn parse_xy(line: &str) -> Option<(i64, i64, u8)> {
    let line = line.trim();
    let rest = line.strip_prefix('X')?;
    let ypos = rest.find('Y')?;
    let x: i64 = rest[..ypos].parse().ok()?;
    let rest = &rest[ypos + 1..];
    let dpos = rest.find('D')?;
    let y: i64 = rest[..dpos].parse().ok()?;
    let code: u8 = rest[dpos + 1..].trim_end_matches('*').parse().ok()?;
    Some((x, y, code))
}

fn is_dselect(line: &str) -> bool {
    let t = line.trim();
    t.len() > 2
        && t.starts_with('D')
        && t.ends_with('*')
        && t[1..t.len() - 1].chars().all(|c| c.is_ascii_digit())
}

/// `4,1,N,x,y,...,$1*%` FreePoly macro body canonicalization (WL-2).
fn canon_freepoly(line: &str) -> String {
    let t = line.trim();

    let Some(rest) = t.strip_prefix("4,1,") else { return line.to_owned() };
    let Some(body) = rest.strip_suffix(",$1*%") else { return line.to_owned() };
    let Some(comma) = body.find(',') else { return line.to_owned() };

    let coords: Vec<&str> = body[comma + 1..].split(',').collect();

    if !coords.len().is_multiple_of(2) {
        return line.to_owned();
    }

    let mut pts: Vec<(i64, i64)> = Vec::new();

    for pair in coords.chunks(2) {
        let to_i = |s: &str| -> Option<i64> {
            let v: f64 = s.parse().ok()?;
            Some((v * 1e6).round() as i64)
        };
        match (to_i(pair[0]), to_i(pair[1])) {
            (Some(x), Some(y)) => pts.push((x, y)),
            _ => return line.to_owned(),
        }
    }

    while pts.len() > 1 && pts.last() == pts.first() {
        pts.pop();
    }

    let cyc = canon_cycle(pts);
    let body: Vec<String> = cyc.iter().map(|(x, y)| format!("{x},{y}")).collect();
    format!("FREEPOLY:{}", body.join(";"))
}

/// Normalize one gerber file into comparable lines.
fn normalize_gerber(content: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();

    for line in content.lines() {
        let mut l = line.to_owned();

        if l.starts_with("%TF.CreationDate") {
            l = "%TF.CreationDate*%".to_owned();
        }

        if l.starts_with("%TF.GenerationSoftware,KiCad,Pcbnew,") {
            l = "%TF.GenerationSoftware*%".to_owned();
        }

        if l.starts_with("G04 Created by KiCad (PCBNEW ") {
            l = "G04 Created by KiCad*".to_owned();
        }

        if l.starts_with("4,1,") {
            l = canon_freepoly(&l);
        }

        lines.push(l);
    }

    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        // WL-1: canonicalize "%TO...% then Dnn*" as "Dnn* then %TO...%".
        if lines[i].starts_with("%TO") {
            let mut j = i;
            while j < lines.len() && lines[j].starts_with("%TO") {
                j += 1;
            }
            if j < lines.len() && is_dselect(&lines[j]) {
                out.push(lines[j].clone());
                out.extend(lines[i..j].iter().cloned());
                i = j + 1;
                continue;
            }
        }

        // WL-3: G36 region cycle canonicalization.
        if lines[i].trim() == "G36*" {
            let mut j = i + 1;
            let mut pts: Vec<(i64, i64)> = Vec::new();
            let mut ok = true;

            while j < lines.len() && lines[j].trim() != "G37*" {
                let t = lines[j].trim();
                if let Some((x, y, code)) = parse_xy(t) {
                    if code == 1 || code == 2 {
                        pts.push((x, y));
                    } else {
                        ok = false;
                        break;
                    }
                } else if t != "G01*" {
                    ok = false;
                    break;
                }
                j += 1;
            }

            if ok && j < lines.len() && pts.len() >= 3 && pts.first() == pts.last() {
                pts.pop();
                let cyc = canon_cycle(pts);
                out.push("G36*".to_owned());
                out.push(format!(
                    "REGION:{}",
                    cyc.iter().map(|(x, y)| format!("{x},{y}")).collect::<Vec<_>>().join(";")
                ));
                out.push("G37*".to_owned());
                i = j + 1;
                continue;
            }
        }

        // WL-4: closed stroked polyline cycle canonicalization (rotation +
        // direction — a closed pen path draws the same image either way).
        if let Some((x, y, 2)) = parse_xy(&lines[i]) {
            let mut pts = vec![(x, y)];
            let mut j = i + 1;

            while j < lines.len() {
                match parse_xy(&lines[j]) {
                    Some((x, y, 1)) => {
                        pts.push((x, y));
                        j += 1;
                    }
                    _ => break,
                }
            }

            if pts.len() >= 4 && pts.first() == pts.last() {
                pts.pop();
                let mut cyc = canon_cycle(pts);

                if cyc.len() > 2 {
                    let mut rev = vec![cyc[0]];
                    rev.extend(cyc[1..].iter().rev().copied());
                    if rev < cyc {
                        cyc = rev;
                    }
                }

                out.push(format!(
                    "PATH:{}",
                    cyc.iter().map(|(x, y)| format!("{x},{y}")).collect::<Vec<_>>().join(";")
                ));
                i = j;
                continue;
            }
        }

        out.push(lines[i].clone());
        i += 1;
    }

    out
}

/// Collect the filled coverage (REGION + PATH polygons) of a normalized
/// gerber for the semantic XOR fallback.
fn coverage_polys(norm: &[String]) -> ShapePolySet {
    let mut set = ShapePolySet::new();

    for line in norm {
        let body = line
            .strip_prefix("REGION:")
            .or_else(|| line.strip_prefix("PATH:"));

        let Some(body) = body else { continue };

        let pts: Vec<Vector2I> = body
            .split(';')
            .filter_map(|p| {
                let (x, y) = p.split_once(',')?;
                Some(Vector2I::new(x.parse().ok()?, y.parse().ok()?))
            })
            .collect();

        if pts.len() >= 3 {
            set.new_outline();
            for p in &pts {
                set.append(*p);
            }
        }
    }

    set.simplify();
    set
}

/// XOR area between the two coverages, in mm² (gerber units are nm here).
fn xor_area_mm2(a: &ShapePolySet, b: &ShapePolySet) -> f64 {
    let mut d1 = a.clone();
    d1.boolean_subtract(b);
    let mut d2 = b.clone();
    d2.boolean_subtract(a);
    (d1.area() + d2.area()) / 1e12
}

struct GerberCase {
    board: &'static str,
    /// (file-name suffix, max XOR area in mm², one-line justification).
    semantic_fallback: &'static [(&'static str, f64, &'static str)],
}

const GERBER_CASES: &[GerberCase] = &[
    GerberCase { board: "qa/data/pcbnew/footprints_load_save.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/custom_pads.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/graphics_load_save_v20240108.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/groups_load_save.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/intersectingzones.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/issue12109.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/connection_width_rules.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/incorrect_text_mirroring_drc.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/issue12831.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/issue10906.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/issue6945.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/issue4139.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/issue6260.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/issue12609.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "qa/data/pcbnew/complex_hierarchy.kicad_pcb", semantic_fallback: &[] },
    GerberCase {
        board: "qa/data/pcbnew/issue5990.kicad_pcb",
        // Knockout silkscreen text: the fracture bridges connecting holes to
        // the outline are boolean-engine specific (i_overlay vs Clipper2);
        // the filled coverage is identical.
        semantic_fallback: &[("-F_Silkscreen.gto", 1e-6, "fracture bridge placement")],
    },
    GerberCase {
        board: "qa/data/pcbnew/notched_zones.kicad_pcb",
        // issue #24327: master grows the roundrect corner radius by the mask
        // clearance (Minkowski-correct); 9.0.2 preserved the radius ratio.
        // The mask openings legitimately differ at the corners by <0.02 mm².
        semantic_fallback: &[("-F_Mask.gts", 0.02, "issue 24327 roundrect mask radius (master fix)")],
    },
    GerberCase { board: "demos/video/video.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "demos/interf_u/interf_u.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "demos/kit-dev-coldfire-xilinx_5213/kit-dev-coldfire-xilinx_5213.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "demos/complex_hierarchy/complex_hierarchy.kicad_pcb", semantic_fallback: &[] },
    GerberCase { board: "demos/sonde xilinx/sonde xilinx.kicad_pcb", semantic_fallback: &[] },
];

fn gerber_cli_opts() -> PcbPlotParams {
    let mut opts = PcbPlotParams::default();
    // PCB_PLOTTER::PlotJobToPlotOpts for JOB_EXPORT_PCB_GERBERS, with the
    // kicad-cli 9.0.2 defaults (x2 on, netlist attributes on, protel ext on,
    // precision 6).
    apply_gerber_job_to_plot_opts(&mut opts, false, true, true, true, true, 6);
    opts.plot_drawing_sheet = false;
    opts.sketch_dnp_fps_on_fab_layers = true;
    opts.crossout_dnp_fps_on_fab_layers = true;
    opts
}

#[test]
fn gerbers_byte_parity_vs_kicad_cli() {
    let mut total_files = 0usize;
    let mut exact_files = 0usize;
    let mut semantic_files = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for case in GERBER_CASES {
        let board_file = board_path(case.board);
        let oracle_dir = temp_dir("gbr_oracle");

        assert!(
            run_kicad_cli(&[
                "pcb",
                "export",
                "gerbers",
                "-o",
                &format!("{}/", oracle_dir.display()),
                &board_file
            ]),
            "kicad-cli failed for {board_file}"
        );

        let board = load_board(&board_file);
        let opts = gerber_cli_opts();
        let layers = board.enabled_layers().seq_stackup_for_plotting();
        let colors = ColorSettings::default_theme();

        let outputs =
            plot_gerbers_job(&board, &opts, &layers, &[], "", &colors, "9.0.2").expect("plot");

        let mine: BTreeMap<String, &[u8]> = outputs
            .iter()
            .map(|o| (o.file_name.clone(), o.bytes.as_slice()))
            .collect();

        for entry in std::fs::read_dir(&oracle_dir).expect("read oracle dir") {
            let entry = entry.expect("dir entry");
            let name = entry.file_name().to_string_lossy().to_string();

            if name.ends_with(".gbrjob") {
                // Gerber job file: not produced by this crate (documented).
                continue;
            }

            total_files += 1;

            let Some(my_bytes) = mine.get(&name) else {
                failures.push(format!("{}: {} missing in Rust output", case.board, name));
                continue;
            };

            let oracle_content = std::fs::read_to_string(entry.path()).expect("read oracle file");
            let my_content = String::from_utf8_lossy(my_bytes).to_string();

            let no = normalize_gerber(&oracle_content);
            let nm = normalize_gerber(&my_content);

            if no == nm {
                exact_files += 1;
                continue;
            }

            // Per-file semantic fallback (whitelisted classes).
            if let Some((_, tol, _why)) = case
                .semantic_fallback
                .iter()
                .find(|(suffix, _, _)| name.ends_with(suffix))
            {
                // Everything outside REGION:/PATH: lines must still match.
                let strip = |v: &[String]| -> Vec<String> {
                    v.iter()
                        .filter(|l| !l.starts_with("REGION:") && !l.starts_with("PATH:"))
                        .cloned()
                        .collect()
                };

                let area = xor_area_mm2(&coverage_polys(&no), &coverage_polys(&nm));

                if strip(&no) == strip(&nm) && area <= *tol {
                    semantic_files += 1;
                    continue;
                }

                failures.push(format!(
                    "{}: {} semantic fallback failed (xor area {:.6} mm², tol {})",
                    case.board, name, area, tol
                ));
                continue;
            }

            // Report the first few differing lines for diagnosis.
            let mut diffs = Vec::new();
            for (i, (a, b)) in no.iter().zip(nm.iter()).enumerate() {
                if a != b {
                    diffs.push(format!("  line {}: oracle `{}` vs mine `{}`", i, a, b));
                    if diffs.len() >= 3 {
                        break;
                    }
                }
            }
            if no.len() != nm.len() {
                diffs.push(format!("  line counts {} vs {}", no.len(), nm.len()));
            }
            failures.push(format!("{}: {} differs:\n{}", case.board, name, diffs.join("\n")));
        }

        std::fs::remove_dir_all(&oracle_dir).ok();
    }

    eprintln!(
        "gerber parity: {} files, {} byte-exact (normalized), {} semantic-whitelisted",
        total_files, exact_files, semantic_files
    );

    assert!(failures.is_empty(), "gerber parity failures:\n{}", failures.join("\n"));
    assert!(total_files >= 200, "expected a substantial corpus, got {total_files}");
}

// ---------------------------------------------------------------------------
// SVG structural comparison
// ---------------------------------------------------------------------------

/// Flatten an SVG into (tag, attrs, inherited-context) tuples, ignoring the
/// `<g>` grouping itself. WL-SVG: 9.0.2 opens a new `<g>` per object block
/// (its `StartBlock` marked the style dirty); master coalesces identical
/// consecutive groups — flattening makes both equal.
fn svg_flatten(doc: &str) -> Vec<String> {
    let parsed = roxmltree::Document::parse_with_options(
        doc,
        roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() },
    )
    .expect("svg parse");

    let mut out = Vec::new();

    fn ctx_of(node: roxmltree::Node) -> String {
        let mut parts = Vec::new();
        let mut n = Some(node);
        while let Some(cur) = n {
            if cur.tag_name().name() == "g" {
                let style = cur.attribute("style").unwrap_or("").replace(['\n', '\r'], " ");
                let transform = cur.attribute("transform").unwrap_or("");
                let class = cur.attribute("class").unwrap_or("");
                parts.push(format!("g[{}|{}|{}]", style.trim(), transform, class));
            }
            n = cur.parent_element();
        }
        parts.reverse();
        parts.join(">")
    }

    for node in parsed.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();

        match tag {
            "path" | "circle" | "rect" | "polyline" | "polygon" | "text" => {
                let mut attrs: Vec<String> = node
                    .attributes()
                    .map(|a| format!("{}={}", a.name(), a.value().replace(['\n', '\r'], " ")))
                    .collect();
                attrs.sort();
                let text = node.text().unwrap_or("");
                out.push(format!("{tag}|{}|{}|{}", attrs.join(";"), text, ctx_of(node)));
            }
            _ => {}
        }
    }

    out
}

const STRUCTURAL_BOARDS: &[&str] = &[
    "demos/interf_u/interf_u.kicad_pcb",
    "qa/data/pcbnew/footprints_load_save.kicad_pcb",
    "qa/data/pcbnew/intersectingzones.kicad_pcb",
    "demos/complex_hierarchy/complex_hierarchy.kicad_pcb",
];

fn single_plot_opts(format: PlotFormat) -> PcbPlotParams {
    let mut opts = PcbPlotParams::default();
    opts.format = format;
    opts.scale = 1.0;
    opts.auto_scale = false;
    opts.drill_marks = DrillMarks::FullDrillShape;
    opts.plot_drawing_sheet = false;
    opts.black_and_white = false;
    opts.svg_precision = 4;
    opts.svg_fit_page_to_board = false;
    opts.pdf_single = false;
    opts
}

fn plot_single(board_file: &str, format: PlotFormat, layer: PcbLayerId, out_name: &str) -> Vec<u8> {
    let board = load_board(board_file);
    let opts = single_plot_opts(format);

    let mut plotter = PcbPlotter::new(&board, &opts);
    plotter.generator_version = "9.0.2".to_owned();

    let outputs = plotter
        .plot(out_name, &[layer], &[], false, true, None, None, None)
        .expect("plot");

    assert_eq!(outputs.len(), 1);
    outputs.into_iter().next().map(|o| o.bytes).unwrap_or_default()
}

#[test]
fn svg_structural_parity_vs_kicad_cli() {
    let mut compared = 0usize;

    for board_rel in STRUCTURAL_BOARDS {
        let board_file = board_path(board_rel);
        let dir = temp_dir("svg_oracle");
        let oracle_path = dir.join("o.svg");

        assert!(
            run_kicad_cli(&[
                "pcb",
                "export",
                "svg",
                "--exclude-drawing-sheet",
                "--mode-single",
                "-l",
                "F.Cu",
                "-o",
                oracle_path.to_str().unwrap_or("o.svg"),
                &board_file
            ]),
            "kicad-cli svg failed for {board_file}"
        );

        let oracle = std::fs::read_to_string(&oracle_path).expect("read oracle svg");
        let mine_bytes = plot_single(&board_file, PlotFormat::Svg, PcbLayerId::FCu, "m.svg");
        let mine = String::from_utf8(mine_bytes).expect("utf8 svg");

        let fo = svg_flatten(&oracle);
        let fm = svg_flatten(&mine);

        if fo != fm {
            let mut msg = format!("{board_rel}: svg structural diff ({} vs {} elements)", fo.len(), fm.len());
            for (i, (a, b)) in fo.iter().zip(fm.iter()).enumerate() {
                if a != b {
                    msg.push_str(&format!("\n  elem {}:\n   o: {}\n   m: {}", i, a, b));
                    break;
                }
            }
            std::fs::remove_dir_all(&dir).ok();
            panic!("{msg}");
        }

        compared += 1;
        std::fs::remove_dir_all(&dir).ok();
    }

    assert_eq!(compared, STRUCTURAL_BOARDS.len());
}

// ---------------------------------------------------------------------------
// PDF path-geometry comparison
// ---------------------------------------------------------------------------

/// Extract the path-construction geometry (numbers feeding `m`/`l`/`c`/`re`
/// operators) from every content stream.
///
/// WL-PDF: 9.0.2 also emits invisible "phantom" searchable text
/// (`BT … 3 Tr … ET` inside `q…Q`) and uses different painting-operator
/// formatting (`b` vs `h f`, pen-width reorders); master's PDF backend
/// (kicad-plot, the ported source of truth) draws text as strokes only.
/// The construction geometry must be identical.
fn pdf_path_geometry(pdf: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut pos = 0usize;

    while let Some(idx) = find_sub(&pdf[pos..], b"stream") {
        let start0 = pos + idx + b"stream".len();
        let mut start = start0;
        while start < pdf.len() && (pdf[start] == b'\r' || pdf[start] == b'\n') {
            start += 1;
        }
        let Some(end_rel) = find_sub(&pdf[start..], b"endstream") else { break };
        let end = start + end_rel;

        let raw = &pdf[start..end];
        let mut decoded = Vec::new();

        {
            use std::io::Read;
            let mut dec = flate2::read::ZlibDecoder::new(raw);
            if dec.read_to_end(&mut decoded).is_err() {
                decoded.clear();
            }
        }

        if !decoded.is_empty() {
            let text = String::from_utf8_lossy(&decoded);
            let mut nums: Vec<&str> = Vec::new();
            let mut in_text = false;

            for tok in text.split_whitespace() {
                match tok {
                    "BT" => in_text = true,
                    "ET" => in_text = false,
                    _ if in_text => {}
                    "m" | "l" | "c" | "re" | "v" | "y" => {
                        let op = format!("{} {}", nums.join(" "), tok);

                        // WL-PDF-3: master's PlotPoly(SHAPE_LINE_CHAIN)
                        // emits both segment endpoints (duplicating interior
                        // vertices) and rounds to 6 significant digits;
                        // 9.0.2's corner-list path did neither. Drop `l` ops
                        // whose point is within 1 device unit (~3.5 µm) of
                        // the previous point, on both sides.
                        let mut dup = false;

                        if tok == "l" && nums.len() >= 2 {
                            if let Some(prev) = out.last() {
                                let pv: Vec<f64> = prev
                                    .split_whitespace()
                                    .filter_map(|t| t.parse().ok())
                                    .collect();
                                let cv: Vec<f64> =
                                    nums.iter().filter_map(|t| t.parse().ok()).collect();

                                if pv.len() >= 2 && cv.len() >= 2 {
                                    let dx = pv[pv.len() - 2] - cv[cv.len() - 2];
                                    let dy = pv[pv.len() - 1] - cv[cv.len() - 1];
                                    dup = dx.abs() <= 1.0 && dy.abs() <= 1.0;
                                }
                            }
                        }

                        if !dup {
                            out.push(op);
                        }

                        nums.clear();
                    }
                    _ if tok.parse::<f64>().is_ok() => {
                        nums.push(tok);
                        if nums.len() > 6 {
                            nums.remove(0);
                        }
                    }
                    _ => nums.clear(),
                }
            }
        }

        pos = end + b"endstream".len();
    }

    out
}

fn find_sub(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Compare two path ops numerically: same operator, each coordinate within
/// the precision of a 6-significant-digit representation.
fn pdf_ops_approx_eq(a: &str, b: &str) -> bool {
    let ta: Vec<&str> = a.split_whitespace().collect();
    let tb: Vec<&str> = b.split_whitespace().collect();

    if ta.len() != tb.len() || ta.last() != tb.last() {
        return false;
    }

    for (x, y) in ta.iter().zip(tb.iter()).take(ta.len().saturating_sub(1)) {
        let (Ok(fx), Ok(fy)) = (x.parse::<f64>(), y.parse::<f64>()) else {
            return false;
        };

        // half ULP of a 6-significant-decimal-digit representation
        let mag = fx.abs().max(fy.abs()).max(1.0);
        let tol = 0.55 * 10f64.powf(mag.log10().floor() - 5.0);

        if (fx - fy).abs() > tol.max(1e-6) {
            return false;
        }
    }

    true
}

#[test]
fn pdf_path_geometry_parity_vs_kicad_cli() {
    let mut compared = 0usize;

    for board_rel in STRUCTURAL_BOARDS {
        let board_file = board_path(board_rel);
        let dir = temp_dir("pdf_oracle");
        let oracle_path = dir.join("o.pdf");

        assert!(
            run_kicad_cli(&[
                "pcb",
                "export",
                "pdf",
                "--mode-single",
                "-l",
                "F.Cu",
                "-o",
                oracle_path.to_str().unwrap_or("o.pdf"),
                &board_file
            ]),
            "kicad-cli pdf failed for {board_file}"
        );

        let oracle = std::fs::read(&oracle_path).expect("read oracle pdf");
        let mine = plot_single(&board_file, PlotFormat::Pdf, PcbLayerId::FCu, "m.pdf");

        let go = pdf_path_geometry(&oracle);
        let gm = pdf_path_geometry(&mine);

        // WL-PDF-2: master encodes polygon coordinates with
        // encodeDoubleForPlotter (6 significant digits); 9.0.2 used %f.
        // Compare numerically with a half-ULP-of-6-significant-digits
        // tolerance.
        let ops_eq = go.len() == gm.len()
            && go.iter().zip(gm.iter()).all(|(a, b)| pdf_ops_approx_eq(a, b));

        if !ops_eq {
            let mut msg = format!("{board_rel}: pdf path geometry diff ({} vs {} ops)", go.len(), gm.len());
            for (i, (a, b)) in go.iter().zip(gm.iter()).enumerate() {
                if !pdf_ops_approx_eq(a, b) {
                    msg.push_str(&format!("\n  op {}:\n   o: {}\n   m: {}", i, a, b));
                    break;
                }
            }
            std::fs::remove_dir_all(&dir).ok();
            panic!("{msg}");
        }

        compared += 1;
        std::fs::remove_dir_all(&dir).ok();
    }

    assert_eq!(compared, STRUCTURAL_BOARDS.len());
}

// ---------------------------------------------------------------------------
// DXF / PS smoke (oracle comparison whitelisted — see COVERAGE.md)
// ---------------------------------------------------------------------------

#[test]
fn dxf_and_ps_smoke() {
    let board_file = board_path("demos/interf_u/interf_u.kicad_pcb");

    let dxf = plot_single(&board_file, PlotFormat::Dxf, PcbLayerId::FCu, "m.dxf");
    let dxf_text = String::from_utf8_lossy(&dxf);
    assert!(dxf_text.contains("ENTITIES"));
    assert!(dxf_text.contains("EOF"));
    assert!(dxf_text.matches("AcDbLine").count() > 100, "DXF should contain line entities");

    // PS: kicad-cli 9.0.2 has no `pcb export ps`; rely on the DSC structure
    // and kicad-plot's primitive-level PS verification.
    let ps = plot_single(&board_file, PlotFormat::Post, PcbLayerId::FCu, "m.ps");
    let ps_text = String::from_utf8_lossy(&ps);
    assert!(ps_text.starts_with("%!PS-Adobe-3.0"));
    assert!(ps_text.contains("%%EOF"));
    assert!(ps_text.matches("lineto").count() > 10 || ps_text.matches(" L ").count() > 100);

    // Edge.Cuts in standard (non-polygon) DXF mode must contain the board
    // outline segments without drill-mark flashes for pads not on the layer
    // (issue #24416, master behaviour).
    let board = load_board(&board_file);
    let mut opts = single_plot_opts(PlotFormat::Dxf);
    opts.dxf_polygon_mode = false;
    let mut plotter = PcbPlotter::new(&board, &opts);
    let outputs = plotter
        .plot("e.dxf", &[PcbLayerId::EdgeCuts], &[], false, true, None, None, None)
        .expect("plot");
    let edge = String::from_utf8_lossy(&outputs[0].bytes).to_string();
    assert!(edge.matches("AcDbLine").count() > 5);
}

// ---------------------------------------------------------------------------
// Helper reused by the ported QA tests (see tests/qa_ports.rs)
// ---------------------------------------------------------------------------

#[test]
fn protel_extension_layer_names_match_cli_output_names() {
    // The oracle uses GetGerberProtelExtension + layer-name suffixes; spot
    // check our file naming against a real run (already covered above, this
    // is a fast self-contained check).
    let board = load_board(&board_path("qa/data/pcbnew/footprints_load_save.kicad_pcb"));
    let opts = gerber_cli_opts();
    let layers: Vec<PcbLayerId> =
        (Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::FSilkS]) & board.enabled_layers())
            .seq_stackup_for_plotting();
    let colors = ColorSettings::default_theme();

    let outputs = plot_gerbers_job(&board, &opts, &layers, &[], "", &colors, "9.0.2").expect("plot");
    let names: Vec<&str> = outputs.iter().map(|o| o.file_name.as_str()).collect();

    assert!(names.contains(&"footprints_load_save-F_Cu.gtl"));
    assert!(names.contains(&"footprints_load_save-F_Silkscreen.gto"));
}
