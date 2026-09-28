//! `sch export {svg,png,…}` and the drawing sheet.
//!
//! `--exclude-drawing-sheet` implies the default *includes* the sheet, but
//! `kicad_sch_plot::drawing_sheet::plot_drawing_sheet` used to be a no-op, so
//! the flag made no difference and `title_block` never reached a render.  These
//! tests pin the CLI end of the fix:
//!
//! * the default draws the frame and `--exclude-drawing-sheet` does not;
//! * `--drawing-sheet` (`COMMAND::addDrawingSheetArg`, `kicad/cli/command.cpp:204`)
//!   is accepted and honoured;
//! * a drawing sheet that cannot be used is **reported on stderr** instead of
//!   silently falling back (`EESCHEMA_JOBS_HANDLER::InitRenderSettings`
//!   reports "Error loading drawing sheet '%s'."), and the report is suppressed
//!   when the sheet is excluded.

use kicad_cli_rs::run;

/// A one-sheet A4 schematic with a populated title block and one wire.
const TITLED: &str = r#"(kicad_sch
	(version 20250114)
	(generator "eeschema")
	(generator_version "9.0")
	(uuid "5b9623a5-6d01-41fc-9865-e1bc779418c8")
	(paper "A4")
	(title_block
		(title "Mic Controller")
		(rev "C")
		(date "2026-09-01")
	)
	(lib_symbols)
	(wire (pts (xy 50 50) (xy 70 50)) (stroke (width 0) (type default)) (uuid "0e2a9f1a-0000-4000-8000-000000000001"))
	(sheet_instances (path "/" (page "1")))
)
"#;

fn svg_of(dir: &std::path::Path) -> String {
    let entry = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.path().extension().map(|x| x == "svg").unwrap_or(false))
        .expect("an svg was produced");
    std::fs::read_to_string(entry.path()).unwrap()
}

/// The A4 page frame corner: only the drawing sheet draws at the 10 mm margin.
fn has_page_frame(svg: &str) -> bool {
    svg.contains("M10.0000 10.0000")
}

fn export_svg(extra: &[&str], sch: &str, out_dir: &std::path::Path) -> kicad_cli_rs::handlers::Output {
    let mut argv: Vec<String> = ["sch", "export", "svg"].iter().map(|s| s.to_string()).collect();
    argv.extend(extra.iter().map(|s| s.to_string()));
    argv.push("-o".into());
    argv.push(out_dir.to_string_lossy().into_owned());
    argv.push(sch.to_owned());
    run(&argv)
}

/// Fails before the port: the frame is absent both with and without the flag,
/// so `--exclude-drawing-sheet` changes nothing.
#[test]
fn default_includes_the_sheet_and_the_flag_excludes_it() {
    let tmp = tempfile::tempdir().unwrap();
    let sch = tmp.path().join("titled.kicad_sch");
    std::fs::write(&sch, TITLED).unwrap();
    let sch = sch.to_string_lossy().into_owned();

    let with_dir = tmp.path().join("with");
    let out = export_svg(&[], &sch, &with_dir);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        has_page_frame(&svg_of(&with_dir)),
        "the default must plot the drawing sheet"
    );
    assert_eq!(out.stderr, "", "no warnings for the built-in sheet");

    let without_dir = tmp.path().join("without");
    let out = export_svg(&["--exclude-drawing-sheet"], &sch, &without_dir);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        !has_page_frame(&svg_of(&without_dir)),
        "--exclude-drawing-sheet must suppress the drawing sheet"
    );
}

/// A `--drawing-sheet` that cannot be read warns on stderr and falls back to
/// the built-in sheet; `--exclude-drawing-sheet` suppresses the warning because
/// nothing was going to be drawn anyway.
///
/// Fails before the port: stderr is empty in both runs.
#[test]
fn unusable_drawing_sheet_warns_on_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let sch = tmp.path().join("titled.kicad_sch");
    std::fs::write(&sch, TITLED).unwrap();
    let sch = sch.to_string_lossy().into_owned();

    let missing = tmp.path().join("no-such-sheet.kicad_wks");
    let missing = missing.to_string_lossy().into_owned();

    let dir = tmp.path().join("warned");
    let out = export_svg(&["--drawing-sheet", &missing], &sch, &dir);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        out.stderr.contains("no-such-sheet.kicad_wks")
            && out.stderr.contains("built-in default sheet"),
        "expected a drawing-sheet warning, got: {:?}",
        out.stderr
    );
    // Fell back rather than plotting nothing.
    assert!(has_page_frame(&svg_of(&dir)), "fallback sheet not plotted");

    let quiet_dir = tmp.path().join("quiet");
    let out = export_svg(
        &["--drawing-sheet", &missing, "--exclude-drawing-sheet"],
        &sch,
        &quiet_dir,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(
        out.stderr, "",
        "--exclude-drawing-sheet must suppress the warning too"
    );
}

/// A readable custom sheet replaces the built-in one.
#[test]
fn custom_drawing_sheet_is_honoured() {
    let tmp = tempfile::tempdir().unwrap();
    let sch = tmp.path().join("titled.kicad_sch");
    std::fs::write(&sch, TITLED).unwrap();
    let sch = sch.to_string_lossy().into_owned();

    let wks = tmp.path().join("custom.kicad_wks");
    std::fs::write(
        &wks,
        "(kicad_wks (version 20210606) (generator pl_editor)\n\
         (setup (textsize 1.5 1.5)(linewidth 0.15)(textlinewidth 0.15)\n\
         (left_margin 10)(right_margin 10)(top_margin 10)(bottom_margin 10))\n\
         (line (name \"l\") (start 0 20 ltcorner) (end 40 20 ltcorner))\n\
         )\n",
    )
    .unwrap();
    let wks = wks.to_string_lossy().into_owned();

    let dir = tmp.path().join("custom");
    let out = export_svg(&["--drawing-sheet", &wks], &sch, &dir);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(out.stderr, "");

    let svg = svg_of(&dir);
    assert!(!has_page_frame(&svg), "built-in frame should be gone");
    // ltcorner + 10 mm margin → the single line runs (10,30) → (50,30).
    assert!(svg.contains("M10.0000 30.0000"), "custom sheet line missing: {svg}");
}
