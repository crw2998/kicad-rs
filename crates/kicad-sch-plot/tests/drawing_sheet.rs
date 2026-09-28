//! `PlotDrawingSheet` (`common/plotters/common_plot_functions.cpp:53`) on the
//! schematic path.
//!
//! Before this landed, `kicad_sch_plot::drawing_sheet::plot_drawing_sheet` was
//! a documented no-op: `SchPlotOpts::plot_drawing_sheet` defaulted to `true`
//! and `kicad-cli-rs sch export svg` offered `--exclude-drawing-sheet`, yet
//! **no** frame or title block was ever drawn and `title_block.title/rev/date`
//! — faithfully written to the `.kicad_sch` — never appeared in a render.  Two
//! independent schematic-generator agents set those fields, saw nothing, hunted
//! for a missing option and ended up hand-drawing a title box out of
//! Notes-layer lines.
//!
//! These tests pin the drawn frame and the resolved title-block text, and that
//! `--exclude-drawing-sheet` (`plot_drawing_sheet = false`) still draws nothing.

use std::path::{Path, PathBuf};

use kicad_plot::types::PlotFormat;
use kicad_sch_plot::{SchPlotOpts, SchPlotter};

/// `LAYER_SCHEMATIC_DRAWINGSHEET` in the default theme (CSS 132,0,0).
const DRAWINGSHEET: &str = "#840000";

fn write_fixture(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

/// A one-sheet A4 schematic with a fully populated title block and a single
/// wire, so the body geometry is distinguishable from the frame.
fn titled_schematic() -> String {
    r#"(kicad_sch
	(version 20250114)
	(generator "eeschema")
	(generator_version "9.0")
	(uuid "5b9623a5-6d01-41fc-9865-e1bc779418c8")
	(paper "A4")
	(title_block
		(title "Mic Controller")
		(date "2026-09-01")
		(rev "C")
		(company "Field Test Labs")
		(comment 1 "first comment")
	)
	(lib_symbols)
	(wire (pts (xy 50 50) (xy 70 50)) (stroke (width 0) (type default)) (uuid "0e2a9f1a-0000-4000-8000-000000000001"))
	(sheet_instances (path "/" (page "1")))
)
"#
    .to_owned()
}

fn plot_svg(sch: &Path, opts: &SchPlotOpts) -> (String, Vec<String>) {
    let mut plotter = SchPlotter::load(sch).expect("load schematic");
    let outputs = plotter.plot(PlotFormat::Svg, opts).expect("plot");
    assert_eq!(outputs.len(), 1);
    (
        String::from_utf8(outputs[0].bytes.clone()).unwrap(),
        plotter.warnings().to_vec(),
    )
}

fn opts() -> SchPlotOpts {
    SchPlotOpts {
        use_background_color: false,
        plot_all: true,
        // Deterministic: the C++ resolves ${KICAD_VERSION} from GetBaseVersion().
        kicad_version: Some("9.9.9".to_owned()),
        ..SchPlotOpts::default()
    }
}

/// Every `<path>`/`<rect>` element's `style`, flattened with the `<g>` style it
/// inherits, so a drawing-sheet stroke can be told apart from a wire.
fn stroked_elements(svg: &str) -> Vec<(String, String)> {
    let parse = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(svg, parse).expect("well-formed SVG");
    let mut out = Vec::new();

    fn rec(node: roxmltree::Node, inherited: &str, out: &mut Vec<(String, String)>) {
        let own = node.attribute("style").unwrap_or("");
        let style = if own.is_empty() { inherited.to_owned() } else { own.to_owned() };

        if node.has_tag_name("path") || node.has_tag_name("rect") || node.has_tag_name("line") {
            out.push((node.tag_name().name().to_owned(), style.clone()));
        }

        for child in node.children().filter(|n| n.is_element()) {
            rec(child, &style, out);
        }
    }

    rec(doc.root_element(), "", &mut out);
    out
}

fn drawingsheet_stroke_count(svg: &str) -> usize {
    stroked_elements(svg)
        .iter()
        .filter(|(_, style)| style.contains(&format!("stroke:{DRAWINGSHEET}")))
        .count()
}

/// The default built-in sheet (`DS_DATA_MODEL::SetDefaultLayout`) is used when
/// the project has no `.kicad_wks`, so a schematic still gets the standard page
/// frame and title block.
///
/// Fails before the port: `drawingsheet_stroke_count` is 0.
#[test]
fn default_sheet_frame_is_plotted() {
    let tmp = tempfile::tempdir().unwrap();
    let sch = write_fixture(tmp.path(), "titled.kicad_sch", &titled_schematic());

    let (svg, warnings) = plot_svg(&sch, &opts());

    assert!(
        drawingsheet_stroke_count(&svg) > 40,
        "expected the default sheet's frame + ticks + title-block rules, got {} \
         drawing-sheet strokes",
        drawingsheet_stroke_count(&svg)
    );
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");

    // `(rect (start 0 0 ltcorner) (end 0 0) (repeat 2) (incrx 2) (incry 2))` —
    // the outer page frame at the 10 mm margin and the inner frame 2 mm in.
    // Traced as four MoveTo/LineTo segments (`common_plot_functions.cpp:124`),
    // not as an SVG <rect>, so the dash style would be honoured.
    assert!(svg.contains("M10.0000 10.0000"), "outer frame corner missing");
    assert!(svg.contains("M12.0000 12.0000"), "inner frame corner missing");
}

/// The title block's text variables resolve through
/// `DS_DRAW_ITEM_LIST::BuildFullText` (`ds_painter.cpp:116`) — this is the
/// exact gap both agents reported: fields written to the file but absent from
/// every render.
///
/// Fails before the port (no text at all).
#[test]
fn title_block_fields_are_rendered() {
    let tmp = tempfile::tempdir().unwrap();
    let sch = write_fixture(tmp.path(), "titled.kicad_sch", &titled_schematic());

    let (svg, _) = plot_svg(&sch, &opts());

    // The stroke font emits glyph outlines, not text nodes, so assert on the
    // *count* of drawing-sheet strokes instead — plus the one thing the SVG
    // does carry verbatim: nothing.  Compare against a title-block-free
    // schematic: the populated one must draw strictly more ink.
    let bare = titled_schematic().replace(
        "(title_block\n\t\t(title \"Mic Controller\")\n\t\t(date \"2026-09-01\")\n\t\t(rev \"C\")\n\t\t(company \"Field Test Labs\")\n\t\t(comment 1 \"first comment\")\n\t)",
        "(title_block)",
    );
    assert!(bare.contains("(title_block)"), "fixture rewrite failed");
    let bare_sch = write_fixture(tmp.path(), "bare.kicad_sch", &bare);
    let (bare_svg, _) = plot_svg(&bare_sch, &opts());

    let with = drawingsheet_stroke_count(&svg);
    let without = drawingsheet_stroke_count(&bare_svg);
    assert!(
        with > without,
        "title/rev/date/company/comment text added no ink ({with} vs {without})"
    );
}

/// `--exclude-drawing-sheet` still suppresses everything: the flag's promise in
/// both directions.
#[test]
fn exclude_drawing_sheet_draws_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let sch = write_fixture(tmp.path(), "titled.kicad_sch", &titled_schematic());

    let excluded = SchPlotOpts { plot_drawing_sheet: false, ..opts() };
    let (svg, warnings) = plot_svg(&sch, &excluded);

    assert_eq!(
        drawingsheet_stroke_count(&svg),
        0,
        "the drawing sheet must be absent with plot_drawing_sheet = false"
    );
    assert!(warnings.is_empty(), "no warnings when the sheet is excluded: {warnings:?}");
    // The schematic body is untouched: the wire is still there.
    assert!(svg.contains("#009600"), "wire missing");
}

/// A named `.kicad_wks` that cannot be read must not fail silently: KiCad falls
/// back to the default layout, and the reason reaches the caller so the CLI can
/// print it.  This is the "warn when the drawing sheet is not what you asked
/// for" half of the fix.
///
/// Fails before the port: `plot_drawing_sheet` ignored its inputs entirely and
/// `SchPlotter::warnings()` did not exist.
#[test]
fn unreadable_drawing_sheet_file_warns_and_falls_back() {
    let tmp = tempfile::tempdir().unwrap();
    let sch = write_fixture(tmp.path(), "titled.kicad_sch", &titled_schematic());

    let missing = tmp.path().join("no-such-sheet.kicad_wks");
    let with_file = SchPlotOpts {
        drawing_sheet_file: missing.to_string_lossy().into_owned(),
        ..opts()
    };
    let (svg, warnings) = plot_svg(&sch, &with_file);

    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("no-such-sheet.kicad_wks"), "{warnings:?}");
    assert!(warnings[0].contains("built-in default sheet"), "{warnings:?}");
    // Fell back to the default layout rather than plotting nothing.
    assert!(drawingsheet_stroke_count(&svg) > 40, "fallback sheet not plotted");
}

/// A custom `.kicad_wks` is honoured, including `${TITLE}` substitution and
/// repeated-item expansion — i.e. `SyncDrawItems` is really driving this.
#[test]
fn custom_drawing_sheet_is_used() {
    let tmp = tempfile::tempdir().unwrap();
    let sch = write_fixture(tmp.path(), "titled.kicad_sch", &titled_schematic());

    // One horizontal line repeated 3× at 20 mm pitch from the left-top corner.
    let wks = write_fixture(
        tmp.path(),
        "custom.kicad_wks",
        "(kicad_wks (version 20210606) (generator pl_editor)\n\
         (setup (textsize 1.5 1.5)(linewidth 0.15)(textlinewidth 0.15)\n\
         (left_margin 10)(right_margin 10)(top_margin 10)(bottom_margin 10))\n\
         (line (name \"l\") (start 0 20 ltcorner) (end 40 20 ltcorner) (repeat 3) (incry 20))\n\
         )\n",
    );

    let custom = SchPlotOpts {
        drawing_sheet_file: wks.to_string_lossy().into_owned(),
        ..opts()
    };
    let (svg, warnings) = plot_svg(&sch, &custom);

    assert!(warnings.is_empty(), "{warnings:?}");
    // Exactly the three repeated lines — none of the default sheet's ~80.
    assert_eq!(drawingsheet_stroke_count(&svg), 3, "custom sheet not honoured");
    // ltcorner + 10 mm margin: y = 30, 50, 70; x runs 10 → 50.
    for y in ["30.0000", "50.0000", "70.0000"] {
        assert!(svg.contains(&format!("M10.0000 {y}")), "missing repeat at y={y}");
    }
}

/// The corpus demo renders with its frame, and the schematic body is unchanged
/// by enabling the sheet (the regression the `oracle_drawing_sheet` suite
/// checks against the real `kicad-cli`, asserted here without the oracle).
///
/// NOTE: `#840000` is `LAYER_DEVICE`/`LAYER_SHEET`/`LAYER_GLOBLABEL` too, so on
/// a real schematic the colour alone cannot identify a sheet stroke; the frame
/// is identified by its geometry instead.
#[test]
fn corpus_body_unchanged_by_the_frame() {
    const CORPUS: &str =
        "/root/workspace/kicad/demos/complex_hierarchy/complex_hierarchy.kicad_sch";
    let sch = Path::new(CORPUS);
    if !sch.exists() {
        eprintln!("C++ tree not available; skipping");
        return;
    }

    let mut plotter = SchPlotter::load(sch).expect("load");
    let with = plotter.plot(PlotFormat::Svg, &opts()).expect("plot with sheet");
    assert!(plotter.warnings().is_empty(), "{:?}", plotter.warnings());

    let mut plotter = SchPlotter::load(sch).expect("load");
    let without = plotter
        .plot(
            PlotFormat::Svg,
            &SchPlotOpts { plot_drawing_sheet: false, ..opts() },
        )
        .expect("plot without sheet");

    assert_eq!(with.len(), without.len());

    for (a, b) in with.iter().zip(&without) {
        let a_svg = std::str::from_utf8(&a.bytes).unwrap();
        let b_svg = std::str::from_utf8(&b.bytes).unwrap();

        // The A4 page frame at the 10 mm margin: only the drawing sheet draws it.
        assert!(a_svg.contains("M10.0000 10.0000"), "{}: no page frame", a.path.display());
        assert!(!b_svg.contains("M10.0000 10.0000"), "{}: frame leaked", b.path.display());

        // Enabling the sheet only ever *adds* elements.
        let a_els = stroked_elements(a_svg);
        let b_els = stroked_elements(b_svg);
        assert!(
            a_els.len() > b_els.len() + 40,
            "{}: only {} extra elements from the sheet",
            a.path.display(),
            a_els.len() - b_els.len()
        );

        // Every body element survives verbatim: the sheet is plotted first, so
        // the body run is a suffix of the combined run.
        let tail = &a_els[a_els.len() - b_els.len()..];
        assert_eq!(tail, b_els.as_slice(), "{}: body changed", a.path.display());
    }
}
