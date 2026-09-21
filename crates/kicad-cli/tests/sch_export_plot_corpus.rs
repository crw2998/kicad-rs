//! `sch export {svg,pdf,ps,dxf}` end-to-end tests. The schematic plot bytes are
//! structural-parity-verified in `kicad-sch-plot`'s own oracle; here we prove
//! the CLI arg translation (format → SchPlotter, `--exclude-drawing-sheet`,
//! `--pages`, output file/dir), exit codes, and that a non-empty file results.
//!
//! SKIPS cleanly when the corpus schematic is unavailable.

use std::path::Path;

use kicad_cli_rs::run;

fn sch(rel: &str) -> Option<String> {
    let p = format!("/root/workspace/kicad/{rel}");
    Path::new(&p).is_file().then_some(p)
}

const SCHEMATICS: &[&str] = &[
    "qa/data/eeschema/complex_hierarchy.kicad_sch",
    "qa/data/eeschema/NoConnectOnPin.kicad_sch",
];

#[test]
fn svg_single_file_produced() {
    for rel in SCHEMATICS {
        let Some(s) = sch(rel) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let out = run(&[
            "sch".into(),
            "export".into(),
            "svg".into(),
            "--exclude-drawing-sheet".into(),
            "-o".into(),
            dir.path().to_string_lossy().into_owned(),
            s,
        ]);
        assert_eq!(out.code, 0, "{rel}: svg exit; {}", out.stderr);
        // At least one .svg produced and non-empty.
        let svgs: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().map(|x| x == "svg").unwrap_or(false))
            .collect();
        assert!(!svgs.is_empty(), "{rel}: no svg produced");
        for e in &svgs {
            assert!(std::fs::metadata(e.path()).unwrap().len() > 0);
        }
    }
}

#[test]
fn pdf_single_document_produced() {
    for rel in SCHEMATICS {
        let Some(s) = sch(rel) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let out_file = dir.path().join("out.pdf");
        let out = run(&[
            "sch".into(),
            "export".into(),
            "pdf".into(),
            "-o".into(),
            out_file.to_string_lossy().into_owned(),
            s,
        ]);
        assert_eq!(out.code, 0, "{rel}: pdf exit; {}", out.stderr);
        assert!(out_file.is_file(), "{rel}: pdf not produced");
        assert!(std::fs::metadata(&out_file).unwrap().len() > 0);
        // PDF magic header.
        let head = std::fs::read(&out_file).unwrap();
        assert!(head.starts_with(b"%PDF"), "{rel}: not a PDF");
    }
}

#[test]
fn missing_schematic_file() {
    let out = run(&[
        "sch".into(),
        "export".into(),
        "svg".into(),
        "/no/such/sheet.kicad_sch".into(),
    ]);
    assert_eq!(out.code, 3);
    assert_eq!(
        out.stderr,
        "Schematic file does not exist or is not accessible\n"
    );
}

// ---------------------------------------------------------------------------
// `--plot-dnp` (kicad-rs extension → `SchPlotOpts::plot_dnp_master`)
// ---------------------------------------------------------------------------

/// A self-contained one-symbol schematic whose only symbol is marked DNP.
/// Hermetic on purpose: the flag's whole point is that DNP symbols vanish, so
/// the test must not be able to skip.
const DNP_SCH: &str = r#"(kicad_sch
	(version 20250114)
	(generator "eeschema")
	(uuid "11111111-1111-1111-1111-111111111111")
	(paper "A4")
	(lib_symbols
		(symbol "Device:R"
			(pin_numbers hide)
			(pin_names (offset 0))
			(exclude_from_sim no)
			(in_bom yes)
			(on_board yes)
			(property "Reference" "R" (at 2.032 0 90) (effects (font (size 1.27 1.27))))
			(property "Value" "R" (at 0 0 90) (effects (font (size 1.27 1.27))))
			(symbol "R_0_1"
				(rectangle (start -1.016 -2.54) (end 1.016 2.54)
					(stroke (width 0.254) (type default))
					(fill (type none))
				)
			)
			(symbol "R_1_1"
				(pin passive line (at 0 3.81 270) (length 1.27)
					(name "~" (effects (font (size 1.27 1.27))))
					(number "1" (effects (font (size 1.27 1.27))))
				)
				(pin passive line (at 0 -3.81 90) (length 1.27)
					(name "~" (effects (font (size 1.27 1.27))))
					(number "2" (effects (font (size 1.27 1.27))))
				)
			)
		)
	)
	(symbol
		(lib_id "Device:R")
		(at 100 50 0)
		(unit 1)
		(exclude_from_sim no)
		(in_bom yes)
		(on_board yes)
		(dnp yes)
		(uuid "33333333-3333-3333-3333-333333333333")
		(property "Reference" "R1" (at 102.032 48.7 90) (effects (font (size 1.27 1.27))))
		(property "Value" "10k" (at 100 48.7 90) (effects (font (size 1.27 1.27))))
		(instances
			(project "min"
				(path "/11111111-1111-1111-1111-111111111111"
					(reference "R1")
					(unit 1)
				)
			)
		)
	)
	(sheet_instances
		(path "/" (page "1"))
	)
)
"#;

/// `LAYER_DEVICE` (symbol body / pins) and `LAYER_DNP_MARKER` stroke colours in
/// the default theme.
const DEVICE_COLOR: &str = "#840000";
const DNP_MARKER_COLOR: &str = "#DC090D";

fn export_dnp_svg(extra: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let sch = dir.path().join("dnp.kicad_sch");
    std::fs::write(&sch, DNP_SCH).unwrap();
    // `sch export svg` takes a DIRECTORY (`IO_TYPE::DIRECTORY`), and names the
    // file after the root sheet: `<out dir>/dnp.svg`.
    let out_dir = dir.path().join("plot");
    let svg = out_dir.join("dnp.svg");

    let mut argv: Vec<String> = vec![
        "sch".into(),
        "export".into(),
        "svg".into(),
        "--exclude-drawing-sheet".into(),
        "-o".into(),
        out_dir.to_string_lossy().into_owned(),
    ];
    argv.extend(extra.iter().map(|s| (*s).to_string()));
    argv.push(sch.to_string_lossy().into_owned());

    let out = run(&argv);
    assert_eq!(out.code, 0, "svg exit; {}", out.stderr);
    std::fs::read_to_string(&svg).unwrap()
}

/// Default (no flag) is `kicad-cli` 9.0.2 oracle parity: the DNP symbol is
/// omitted entirely.  **Behaviour pin** — this must not change.
#[test]
fn dnp_symbol_omitted_by_default() {
    let svg = export_dnp_svg(&[]);
    assert!(
        !svg.contains(DEVICE_COLOR),
        "DNP symbol body must not be plotted without --plot-dnp"
    );
    assert!(
        !svg.contains(DNP_MARKER_COLOR),
        "DNP cross-out must not be plotted without --plot-dnp"
    );
}

/// `--plot-dnp` reaches `SchPlotOpts::plot_dnp_master`: the body *and* the
/// cross-out marker are plotted (KiCad master behaviour).
#[test]
fn plot_dnp_flag_draws_body_and_crossout() {
    let svg = export_dnp_svg(&["--plot-dnp"]);
    assert!(
        svg.contains(DEVICE_COLOR),
        "--plot-dnp must plot the symbol body/pins"
    );
    assert!(
        svg.contains(DNP_MARKER_COLOR),
        "--plot-dnp must plot the DNP cross-out marker"
    );
}

/// The flag is registered on every schematic plot format that draws symbols,
/// not just SVG.
#[test]
fn plot_dnp_flag_accepted_by_every_plot_format() {
    for fmt in ["svg", "pdf", "ps", "dxf", "png"] {
        let dir = tempfile::tempdir().unwrap();
        let sch = dir.path().join("dnp.kicad_sch");
        std::fs::write(&sch, DNP_SCH).unwrap();
        let out = run(&[
            "sch".into(),
            "export".into(),
            fmt.into(),
            "--plot-dnp".into(),
            "-o".into(),
            dir.path().join(format!("out.{fmt}")).to_string_lossy().into_owned(),
            sch.to_string_lossy().into_owned(),
        ]);
        assert_eq!(out.code, 0, "{fmt}: --plot-dnp rejected; {}", out.stderr);
    }
}

// ---------------------------------------------------------------------------
// `-o` is file-vs-directory by FORMAT, never by path shape (round-5 K5 fix 2)
// ---------------------------------------------------------------------------

/// The 3-page hierarchy the oracle VM measured real `kicad-cli 9.0.2` against.
const HIER: &str =
    "qa/data/eeschema/netlists/top_level_hier_pins/top_level_hier_pins.kicad_sch";

fn hier_sch() -> Option<String> {
    sch(HIER)
}

fn plot_to(fmt: &str, out_arg: &std::path::Path, s: &str) -> kicad_cli_rs::handlers::Output {
    run(&[
        "sch".into(),
        "export".into(),
        fmt.into(),
        "-o".into(),
        out_arg.to_string_lossy().into_owned(),
        s.to_owned(),
    ])
}

fn files_in(dir: &Path, ext: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == ext).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// **Regression (round 5).** `-o <path>` used to be interpreted by path shape
/// (`ends_with('/') || is_dir()`), which has no counterpart in the real tool.
/// SVG / PS / DXF write ONE FILE PER SHEET, so a `-o out.svg` that looked like
/// a file made all three sheets of a hierarchy plot to the same path: exit 0,
/// three `Plotted to 'out.svg'.` lines, and only the last page on disk.
///
/// Real `kicad-cli 9.0.2`, measured on this very schematic: every one of
/// `out_a` (nonexistent), `out_b.svg` (nonexistent, `.svg` extension) and
/// `out_c/` (trailing slash) creates a DIRECTORY and writes 3 files.
#[test]
fn svg_ps_dxf_treat_output_as_a_directory_whatever_the_path_looks_like() {
    let Some(s) = hier_sch() else {
        eprintln!("skip: hierarchical corpus schematic missing");
        return;
    };

    for (fmt, ext) in [("svg", "svg"), ("ps", "ps"), ("dxf", "dxf")] {
        for shape in ["out_a", &format!("out_b.{ext}"), "out_c/"] {
            let tmp = tempfile::tempdir().unwrap();
            let arg = tmp.path().join(shape);
            let out = plot_to(fmt, &arg, &s);
            assert_eq!(out.code, 0, "{fmt} {shape}: exit; {}", out.stderr);

            let dir = arg.as_path();
            assert!(dir.is_dir(), "{fmt} {shape}: -o must become a directory");

            let names = files_in(dir, ext);
            assert_eq!(
                names.len(),
                3,
                "{fmt} {shape}: expected one file per sheet, got {names:?}"
            );
            assert_eq!(
                names,
                vec![
                    format!("top_level_hier_pins-Subsheet1-SubSubSheet.{ext}"),
                    format!("top_level_hier_pins-Subsheet1.{ext}"),
                    format!("top_level_hier_pins.{ext}"),
                ],
                "{fmt} {shape}: sheet filenames"
            );
            for n in &names {
                assert!(
                    std::fs::metadata(dir.join(n)).unwrap().len() > 0,
                    "{fmt} {shape}: {n} is empty"
                );
            }
        }
    }
}

/// The mirror image: PDF is `IO_TYPE::FILE`, so `-o` is a file even when it
/// has no extension and even when a directory of that name already exists
/// (the real tool then fails rather than writing into it).
#[test]
fn pdf_treats_output_as_a_file_whatever_the_path_looks_like() {
    let Some(s) = hier_sch() else {
        eprintln!("skip: hierarchical corpus schematic missing");
        return;
    };

    // No extension, nonexistent → one multi-page PDF at exactly that path.
    let tmp = tempfile::tempdir().unwrap();
    let arg = tmp.path().join("out_d");
    let out = plot_to("pdf", &arg, &s);
    assert_eq!(out.code, 0, "pdf exit; {}", out.stderr);
    assert!(arg.is_file(), "pdf -o must stay a file");
    assert!(std::fs::read(&arg).unwrap().starts_with(b"%PDF"));

    // Trailing slash → the real tool reports "Failed to create file 'pdir/'.";
    // we must not silently succeed by treating it as a directory.
    let tmp2 = tempfile::tempdir().unwrap();
    let dir_shaped = format!("{}/pdir/", tmp2.path().to_string_lossy());
    let out = run(&[
        "sch".into(),
        "export".into(),
        "pdf".into(),
        "-o".into(),
        dir_shaped.clone(),
        s.clone(),
    ]);
    assert_ne!(out.code, 0, "pdf -o with a trailing slash must not succeed");
    assert!(
        !Path::new(&dir_shaped).join("top_level_hier_pins.pdf").exists(),
        "pdf must never plot into a directory"
    );
}

/// Every page is reported and every page lands on disk: the silent-loss shape
/// was three identical `Plotted to '<same path>'.` lines.
#[test]
fn every_svg_page_is_reported_at_its_own_path() {
    let Some(s) = hier_sch() else {
        eprintln!("skip: hierarchical corpus schematic missing");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let arg = tmp.path().join("pages.svg"); // file-shaped on purpose
    let out = plot_to("svg", &arg, &s);
    assert_eq!(out.code, 0, "svg exit; {}", out.stderr);

    let reported: Vec<&str> = out
        .stdout
        .lines()
        .filter(|l| l.starts_with("Plotted to "))
        .collect();
    assert_eq!(reported.len(), 3, "one report line per page: {reported:?}");
    let unique: std::collections::BTreeSet<&&str> = reported.iter().collect();
    assert_eq!(unique.len(), 3, "every page must plot to its OWN path: {reported:?}");
}
