//! `SCH_SHEET::Plot` (`eeschema/sch_sheet.cpp:1512`) — hierarchical sheet
//! bodies.
//!
//! Before this was ported, `SchItem::Sheet` plotted its *pins* only: the body
//! rectangle, the border and the `Sheetname` / `Sheetfile` fields were never
//! emitted, so a hierarchical root page rendered as floating sheet pins with
//! nothing to attach them to.  These tests pin the drawn body, not merely the
//! absence of a crash.
//!
//! Reference geometry comes straight out of the corpus file
//! (`demos/complex_hierarchy/complex_hierarchy.kicad_sch`):
//!
//! ```text
//! (sheet (at 71.12 111.76) (size 50.8 36.83) … (stroke (width 0) …)
//!   (property "Sheetname" "ampli_ht_vertical"  (at 71.12 110.9975 0) …)
//!   (property "Sheetfile"  "ampli_ht.kicad_sch" (at 71.12 149.2001 0) …))
//! ```

use std::path::{Path, PathBuf};

use kicad_plot::types::PlotFormat;
use kicad_sch_plot::{PlotOutput, SchPlotOpts, SchPlotter};

const CORPUS: &str = "/root/workspace/kicad/demos/complex_hierarchy/complex_hierarchy.kicad_sch";

fn opts() -> SchPlotOpts {
    SchPlotOpts {
        plot_drawing_sheet: false,
        use_background_color: false,
        plot_all: true,
        ..SchPlotOpts::default()
    }
}

fn plot_corpus() -> Option<Vec<PlotOutput>> {
    let sch = Path::new(CORPUS);
    if !sch.exists() {
        eprintln!("C++ tree not available; skipping");
        return None;
    }

    let mut plotter = SchPlotter::load(sch).expect("load complex_hierarchy");
    Some(plotter.plot(PlotFormat::Svg, &opts()).expect("plot"))
}

/// One `<rect>` / `<path>` bearing element together with the stroke colour and
/// width inherited from its nearest styled ancestor.
#[derive(Debug, Clone, PartialEq)]
struct Stroked {
    tag: String,
    color: String,
    width: String,
    /// `x,y,w,h` for a rect; the `d` attribute for a path.
    geom: String,
}

fn style_prop(style: &str, key: &str) -> Option<String> {
    style.split(';').find_map(|p| {
        let p = p.trim();
        p.strip_prefix(key).map(|v| v.trim().to_string())
    })
}

/// Collect every stroked shape with its inherited colour/width, plus every
/// `stroked-text` run's `<desc>` string paired with the same inherited colour.
fn collect(svg: &str) -> (Vec<Stroked>, Vec<(String, String)>) {
    let parse = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(svg, parse).expect("well-formed SVG");
    let mut shapes = Vec::new();
    let mut texts = Vec::new();

    fn rec(
        node: roxmltree::Node,
        color: Option<String>,
        width: Option<String>,
        shapes: &mut Vec<Stroked>,
        texts: &mut Vec<(String, String)>,
    ) {
        let style = node.attribute("style").unwrap_or("");
        let color = style_prop(style, "stroke:").or(color);
        let width = style_prop(style, "stroke-width:").or(width);

        if node.has_tag_name("rect") {
            let get = |a: &str| node.attribute(a).unwrap_or("").to_string();
            shapes.push(Stroked {
                tag: "rect".into(),
                color: color.clone().unwrap_or_default(),
                width: width.clone().unwrap_or_default(),
                geom: format!("{},{},{},{}", get("x"), get("y"), get("width"), get("height")),
            });
        } else if node.has_tag_name("path") {
            shapes.push(Stroked {
                tag: "path".into(),
                color: color.clone().unwrap_or_default(),
                width: width.clone().unwrap_or_default(),
                geom: node.attribute("d").unwrap_or("").to_string(),
            });
        } else if node.has_tag_name("desc") {
            // `<g class="stroked-text"><desc>…</desc>` — the plotted string.
            if node.parent().map(|p| p.attribute("class") == Some("stroked-text")) == Some(true) {
                texts.push((
                    color.clone().unwrap_or_default(),
                    node.text().unwrap_or("").to_string(),
                ));
            }
        }

        for child in node.children().filter(|n| n.is_element()) {
            rec(child, color.clone(), width.clone(), shapes, texts);
        }
    }

    rec(doc.root_element(), None, None, &mut shapes, &mut texts);
    (shapes, texts)
}

/// The sheet **border** is stroked, at the file's own `(at)` / `(size)`, in the
/// `LAYER_SHEET` colour and at the schematic default pen width.
///
/// * colour — `sch_sheet.cpp:1531-1532`: an UNSPECIFIED border colour resolves
///   to `GetLayerColor( LAYER_SHEET )`, CSS 132,0,0 = `#840000`.
/// * width — `sch_sheet.cpp:1559` `GetEffectivePenWidth()`; the file's
///   `(stroke (width 0))` means "default", so `SCH_SHEET::GetPenWidth`
///   (`sch_sheet.cpp:889`) yields `MilsToIU( DEFAULT_LINE_WIDTH_MILS )` =
///   6 mils = 0.1524 mm.
#[test]
fn sheet_border_is_plotted_at_the_file_geometry() {
    let Some(outputs) = plot_corpus() else { return };
    let root = String::from_utf8(outputs[0].bytes.clone()).unwrap();
    let (shapes, _) = collect(&root);

    let borders: Vec<&Stroked> = shapes
        .iter()
        .filter(|s| s.tag == "rect" && s.color == "#840000")
        .collect();

    // Both sheets of the demo: 71.12/111.76 and 154.94/111.76, 50.8 x 36.83.
    for (x, y) in [("71.120000", "111.760000"), ("154.940000", "111.760000")] {
        let want = format!("{x},{y},50.800000,36.830000");
        let hits: Vec<&&Stroked> = borders.iter().filter(|s| s.geom == want).collect();
        assert!(
            !hits.is_empty(),
            "no #840000 sheet border at {want}; got {:?}",
            borders.iter().map(|s| &s.geom).collect::<Vec<_>>()
        );
        assert_eq!(
            hits[0].width, "0.1524",
            "sheet border pen width must be the 6-mil schematic default"
        );

        // NOTE(kicad parity): `SCH_SCREEN::Plot` (`sch_screen.cpp:983-997`)
        // calls `SCH_SHEET::Plot` in *both* passes, and `sch_sheet.cpp:1550`
        // only takes the fill branch when the resolved background colour is
        // opaque.  The default theme's `LAYER_SHEET_BACKGROUND` is fully
        // transparent, so both passes stroke the border: two identical rects
        // per sheet, exactly as KiCad emits them.
        assert_eq!(hits.len(), 2, "border stroked once per pass at {want}");
    }
}

/// The sheet **background fill** is *not* emitted with the default theme:
/// `LAYER_SHEET_BACKGROUND` is CSS 255,255,255,**0.0**
/// (`common/settings/builtin_color_themes.h`), and `sch_sheet.cpp:1550` guards
/// the fill with `backgroundColor.a > 0.0`.
#[test]
fn transparent_sheet_background_emits_no_fill() {
    let Some(outputs) = plot_corpus() else { return };
    let root = String::from_utf8(outputs[0].bytes.clone()).unwrap();

    assert!(
        !root.contains("#FFFFFF"),
        "an opaque white sheet fill was emitted; LAYER_SHEET_BACKGROUND has alpha 0"
    );
}

/// The two mandatory sheet fields are plotted, on their own layers, with the
/// `File: ` prefix `SCH_FIELD::GetShownText` adds to `SHEET_FILENAME`
/// (`sch_field.cpp:288-289`).
///
/// Colours: `LAYER_SHEETNAME` CSS 0,100,100 = `#006464`; `LAYER_SHEETFILENAME`
/// CSS 114,86,0 = `#725600` (`sch_field.cpp:474-475` + the default theme).
#[test]
fn sheet_name_and_file_fields_are_plotted() {
    let Some(outputs) = plot_corpus() else { return };
    let root = String::from_utf8(outputs[0].bytes.clone()).unwrap();
    let (_, texts) = collect(&root);

    let has = |color: &str, s: &str| texts.iter().any(|(c, t)| c == color && t == s);

    assert!(
        has("#006464", "ampli_ht_vertical"),
        "Sheetname not plotted on LAYER_SHEETNAME; got {texts:?}"
    );
    assert!(
        has("#006464", "ampli_ht_horizontal"),
        "Sheetname not plotted on LAYER_SHEETNAME; got {texts:?}"
    );
    assert!(
        has("#725600", "File: ampli_ht.kicad_sch"),
        "Sheetfile not plotted with the `File: ` prefix on LAYER_SHEETFILENAME; got {texts:?}"
    );

    // A bare filename (no prefix) would be wrong.
    assert!(
        !has("#725600", "ampli_ht.kicad_sch"),
        "Sheetfile plotted without the `File: ` prefix"
    );
}

/// The field glyphs land where the file puts them: `Sheetname` is
/// left/**bottom** justified at y = 110.9975 (just above the body top edge at
/// 111.76) and `Sheetfile` left/**top** at y = 149.2001 (just below the body
/// bottom edge at 148.59), both left-anchored on the body's left edge
/// x = 71.12.  `SCH_FIELD::Plot` (`sch_field.cpp:1379-1436`) uses the field's
/// own position and justification verbatim for a non-symbol parent.
#[test]
fn sheet_field_glyphs_sit_above_and_below_the_body() {
    let Some(outputs) = plot_corpus() else { return };
    let root = String::from_utf8(outputs[0].bytes.clone()).unwrap();

    // The invisible `<text>` element the SVG plotter emits alongside the
    // stroked glyphs carries the anchor point.
    let anchor = |s: &str| -> (f64, f64) {
        let i = root.find(&format!(r#">{s}</text>"#)).unwrap_or_else(|| panic!("no <text> {s}"));
        let open = root[..i].rfind("<text ").expect("open tag");
        let tag = &root[open..i];
        let get = |a: &str| -> f64 {
            let k = format!("{a}=\"");
            let j = tag.find(&k).expect("attr") + k.len();
            tag[j..].split('"').next().unwrap().parse().unwrap()
        };
        (get("x"), get("y"))
    };

    let (nx, ny) = anchor("ampli_ht_vertical");
    assert!((nx - 71.12).abs() < 1e-3, "Sheetname x {nx}");
    assert!(ny < 111.76, "Sheetname must sit above the body top edge, got y {ny}");

    let (fx, fy) = anchor("File: ampli_ht.kicad_sch");
    assert!((fx - 71.12).abs() < 1e-3, "Sheetfile x {fx}");
    assert!(fy > 148.59, "Sheetfile must sit below the body bottom edge, got y {fy}");
}

/// `SCHEMATIC::GetUniqueFilenameForCurrentSheet` (`eeschema/schematic.cpp:1114`):
///
/// > Filename is rootSheetName-sheetName-...-sheetName
///
/// i.e. the root *file* stem joined to each sheet name with `-`.  We used to
/// emit the `/`-joined human-readable sheet path with the separators mapped to
/// `_`, which produced `_ampli_ht_vertical.svg` instead of
/// `complex_hierarchy-ampli_ht_vertical.svg`.
#[test]
fn child_sheet_files_are_named_project_dash_sheetname() {
    let Some(outputs) = plot_corpus() else { return };

    let names: Vec<String> = outputs
        .iter()
        .map(|o| o.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();

    assert_eq!(
        names,
        vec![
            "complex_hierarchy.svg".to_string(),
            "complex_hierarchy-ampli_ht_vertical.svg".to_string(),
            "complex_hierarchy-ampli_ht_horizontal.svg".to_string(),
        ],
        "child-sheet output naming"
    );

    // And no two sheets collide on one path.
    let unique: std::collections::BTreeSet<&PathBuf> = outputs.iter().map(|o| &o.path).collect();
    assert_eq!(unique.len(), outputs.len());
}

/// `SCH_FIELD::GetShownText` prefixes for sheet fields (`sch_field.cpp:277-296`).
///
/// There is **no** unconditional `Sheet: ` prefix: the `"<name>: "` form only
/// appears when the field is flagged to show its name, and `GetShownName()`
/// resolves a mandatory field to its *canonical* name (`sch_field.cpp:1220`) —
/// `Sheetname`, not `Sheet`.  Only `File: ` is unconditional.
#[test]
fn sheet_field_shown_text_prefixes() {
    use kicad_sch::sch_field::{FieldParentKind, SchField};
    use kicad_sch::FieldT;
    use kicad_sch_plot::text::sheet_field_shown_text;

    let mut name = SchField::new(FieldParentKind::Sheet, FieldT::SheetName, "");
    name.text.text = "divider".into();
    assert_eq!(sheet_field_shown_text(&name), "divider");

    name.show_name = true;
    assert_eq!(sheet_field_shown_text(&name), "Sheetname: divider");

    let mut file = SchField::new(FieldParentKind::Sheet, FieldT::SheetFilename, "");
    file.text.text = "divider.kicad_sch".into();
    assert_eq!(sheet_field_shown_text(&file), "File: divider.kicad_sch");

    // With the name shown the `File: ` prefix is suppressed (`sch_field.cpp:288`).
    file.show_name = true;
    assert_eq!(sheet_field_shown_text(&file), "Sheetfile: divider.kicad_sch");
}
