//! SVG output tests: structure validation with roxmltree and numeric
//! precision format checks (`SVG_plotter.cpp`).

use kicad_font::FontMetrics;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign};
use kicad_math::{EdaAngle, Vector2D, Vector2I, ANGLE_0};
use kicad_plot::page_info::PageSizeType;
use kicad_plot::{Color4D, FillType, PageInfo, Plotter, SvgPlotter};

const MM: i32 = 1_000_000;

fn parse_svg(out: &str) -> roxmltree::Document<'_> {
    // KiCad's SVG header includes a DOCTYPE; roxmltree rejects DTDs unless
    // explicitly allowed.
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    roxmltree::Document::parse_with_options(out, opts).expect("SVG must be well-formed XML")
}

fn new_plotter() -> SvgPlotter {
    let mut p = SvgPlotter::new();
    p.state_mut().creator = "kicad-rs".to_owned();
    p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
    p.state_mut().render_settings.default_pen_width = MM / 10;
    p.set_color_mode_on();
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.start_plot("1");
    p
}

trait ColorModeExt {
    fn set_color_mode_on(&mut self);
}

impl ColorModeExt for SvgPlotter {
    fn set_color_mode_on(&mut self) {
        self.state_mut().color_mode = true;
    }
}

fn finish(mut p: SvgPlotter) -> String {
    p.end_plot();
    String::from_utf8(p.into_output()).expect("svg output is utf8")
}

#[test]
fn svg_structure_and_precision() {
    let mut p = new_plotter();

    p.set_color(Color4D::new(1.0, 0.0, 0.0, 1.0));
    p.circle(Vector2I::new(20 * MM, 30 * MM), 10 * MM, FillType::NoFill, MM / 4);
    p.rect(
        Vector2I::new(5 * MM, 5 * MM),
        Vector2I::new(15 * MM, 10 * MM),
        FillType::FilledShape,
        MM / 4,
        0,
    );
    p.plot_poly(
        &[
            Vector2I::new(0, 0),
            Vector2I::new(10 * MM, 0),
            Vector2I::new(10 * MM, 10 * MM),
            Vector2I::new(0, 0),
        ],
        FillType::FilledShape,
        0,
        None,
    );
    p.thick_segment(Vector2I::new(0, 50 * MM), Vector2I::new(20 * MM, 50 * MM), MM / 2, None);
    p.arc(
        Vector2D::new(50.0 * MM as f64, 50.0 * MM as f64),
        ANGLE_0,
        EdaAngle::from_degrees(90.0),
        10.0 * MM as f64,
        FillType::NoFill,
        MM / 4,
    );

    let out = finish(p);

    let doc = parse_svg(&out);
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "svg");

    // Header: width/height in mm with 4-digit mantissa (m_precision = 4)
    let width = root.attribute("width").expect("width");
    assert!(width.ends_with("mm"), "{}", width);
    assert_eq!(width, "297.0022mm"); // 11693 mils (KiROUND of 297mm) → 297.0022 mm back

    // viewBox uses mm device units
    let view_box = root.attribute("viewBox").expect("viewBox");
    assert_eq!(view_box, "0.0000 0.0000 297.0022 210.0072");

    // A <circle> exists with cx/cy in mm and 4 decimals
    let circle = doc.descendants().find(|n| n.has_tag_name("circle")).expect("circle");
    assert_eq!(circle.attribute("cx"), Some("20.0000"));
    assert_eq!(circle.attribute("cy"), Some("30.0000"));
    assert_eq!(circle.attribute("r"), Some("5.0000"));

    // A <rect> exists; rect numbers use the {:f} (6 decimals) format
    let rect = doc.descendants().find(|n| n.has_tag_name("rect")).expect("rect");
    assert_eq!(rect.attribute("x"), Some("5.000000"));
    assert_eq!(rect.attribute("width"), Some("10.000000"));

    // Paths exist (polygon, pen path and arc)
    let path_count = doc.descendants().filter(|n| n.has_tag_name("path")).count();
    assert!(path_count >= 3, "expected >= 3 paths, got {}:\n{}", path_count, out);

    // Arc path uses the A command with flags
    let arc_path = doc
        .descendants()
        .filter(|n| n.has_tag_name("path"))
        .filter_map(|n| n.attribute("d"))
        .find(|d| d.contains(" A"))
        .expect("arc path");
    assert!(arc_path.contains("A10.0000 10.0000 0.0 0 0"), "{}", arc_path);

    // Style: stroke color set through emitSetRGBColor as #RRGGBB
    assert!(out.contains("stroke:#FF0000;"), "{}", out);
    // stroke-width with 4-digit mantissa: 0.25 mm pen
    assert!(out.contains("stroke-width:0.2500;"), "{}", out);
    assert!(out.contains("stroke-linecap:round; stroke-linejoin:round;"));
    assert!(out.contains("fill-rule:evenodd;"));
}

#[test]
fn svg_precision_can_be_changed() {
    let mut p = new_plotter();
    p.set_svg_coordinates_format(6);
    p.circle(Vector2I::new(MM, MM), MM, FillType::NoFill, MM / 10);
    let out = finish(p);

    assert!(out.contains("cx=\"1.000000\""), "{}", out);
}

#[test]
fn svg_text_emits_hidden_text_and_strokes() {
    let mut p = new_plotter();
    p.text(
        Vector2I::new(10 * MM, 10 * MM),
        Color4D::BLACK,
        "ABC",
        ANGLE_0,
        Vector2I::new(2 * MM, 2 * MM),
        GrTextHAlign::Left,
        GrTextVAlign::Bottom,
        MM / 5,
        false,
        false,
        false,
        None,
        FontMetrics::default_metrics(),
        None,
    );
    let out = finish(p);

    let doc = parse_svg(&out);

    // Hidden searchable text node
    let text = doc.descendants().find(|n| n.has_tag_name("text")).expect("text node");
    assert_eq!(text.attribute("opacity"), Some("0"));
    assert_eq!(text.text(), Some("ABC"));

    // Stroked text group with <desc> (the first <desc> is the header one)
    assert!(
        doc.descendants()
            .filter(|n| n.has_tag_name("desc"))
            .any(|n| n.text() == Some("ABC")),
        "stroked-text desc missing"
    );

    // The stroke font produced pen paths
    assert!(doc.descendants().filter(|n| n.has_tag_name("path")).count() > 3);
}

#[test]
fn svg_xml_escaping() {
    let mut p = new_plotter();
    p.text(
        Vector2I::new(MM, MM),
        Color4D::BLACK,
        "a<b&c>",
        ANGLE_0,
        Vector2I::new(MM, MM),
        GrTextHAlign::Left,
        GrTextVAlign::Bottom,
        MM / 5,
        false,
        false,
        false,
        None,
        FontMetrics::default_metrics(),
        None,
    );
    let out = finish(p);

    assert!(out.contains("a&lt;b&amp;c&gt;"), "{}", out);
    parse_svg(&out);
}
