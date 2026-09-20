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
    let svg = dir.path().join("dnp.svg");

    let mut argv: Vec<String> = vec![
        "sch".into(),
        "export".into(),
        "svg".into(),
        "--exclude-drawing-sheet".into(),
        "-o".into(),
        svg.to_string_lossy().into_owned(),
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
