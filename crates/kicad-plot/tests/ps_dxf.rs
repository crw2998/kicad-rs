//! PS and DXF golden snapshot tests (insta).

use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign};
use kicad_font::FontMetrics;
use kicad_math::{EdaAngle, Vector2D, Vector2I, ANGLE_0};
use kicad_plot::dxf_plotter::DxfUnits;
use kicad_plot::page_info::PageSizeType;
use kicad_plot::types::{DxfOutlineMode, PlotData};
use kicad_plot::{Color4D, DxfPlotter, FillType, LineStyle, PageInfo, Plotter, PlotTextMode, PsPlotter};

const MM: i32 = 1_000_000;

#[test]
fn ps_snapshot() {
    let mut p = PsPlotter::new();
    p.state_mut().creator = "kicad-rs".to_owned();
    p.state_mut().title = "ps test".to_owned();
    p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
    p.state_mut().render_settings.default_pen_width = MM / 10;
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.start_plot("1");

    p.set_color(Color4D::BLACK);
    p.set_dash(MM / 10, LineStyle::Dash);
    p.thick_segment(Vector2I::new(0, 0), Vector2I::new(20 * MM, 0), MM / 2, None);
    p.set_dash(MM / 10, LineStyle::Solid);
    p.rect(
        Vector2I::new(10 * MM, 10 * MM),
        Vector2I::new(30 * MM, 20 * MM),
        FillType::NoFill,
        MM / 4,
        0,
    );
    p.circle(Vector2I::new(50 * MM, 50 * MM), 20 * MM, FillType::FilledShape, 0);
    p.arc(
        Vector2D::new(70.0 * MM as f64, 70.0 * MM as f64),
        ANGLE_0,
        EdaAngle::from_degrees(90.0),
        10.0 * MM as f64,
        FillType::NoFill,
        MM / 4,
    );
    p.plot_poly(
        &[
            Vector2I::new(0, 40 * MM),
            Vector2I::new(10 * MM, 40 * MM),
            Vector2I::new(10 * MM, 50 * MM),
            Vector2I::new(0, 40 * MM),
        ],
        FillType::FilledShape,
        0,
        None,
    );
    p.flash_pad_circle(Vector2I::new(80 * MM, 10 * MM), 2 * MM, None);
    p.flash_pad_rect(
        Vector2I::new(85 * MM, 10 * MM),
        Vector2I::new(2 * MM, MM),
        EdaAngle::from_degrees(45.0),
        None,
    );
    p.flash_pad_oval(
        Vector2I::new(90 * MM, 10 * MM),
        Vector2I::new(2 * MM, MM),
        ANGLE_0,
        None,
    );
    p.marker(Vector2I::new(95 * MM, 10 * MM), 2 * MM, 2); // "+" marker

    p.end_plot();
    let out = String::from_utf8(p.into_output()).expect("ps output is text");

    // %%CreationDate is the only nondeterministic line; scrub it.
    let scrubbed: String = out
        .lines()
        .map(|l| if l.starts_with("%%CreationDate:") { "%%CreationDate: <date>" } else { l })
        .collect::<Vec<_>>()
        .join("\n");

    insta::assert_snapshot!("ps_plot", scrubbed);
}

#[test]
fn dxf_snapshot() {
    let mut p = DxfPlotter::new();
    p.set_units(DxfUnits::Mm);
    p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.start_plot("1");

    let sketch = PlotData::Dxf(DxfOutlineMode::Sketch);

    p.set_color(Color4D::BLACK);
    p.thick_segment(Vector2I::new(0, 0), Vector2I::new(20 * MM, 0), MM / 2, None);
    p.circle(Vector2I::new(40 * MM, 40 * MM), 20 * MM, FillType::NoFill, MM / 4);
    p.filled_circle(Vector2I::new(60 * MM, 40 * MM), 5 * MM, None);
    p.arc(
        Vector2D::new(70.0 * MM as f64, 70.0 * MM as f64),
        ANGLE_0,
        EdaAngle::from_degrees(90.0),
        10.0 * MM as f64,
        FillType::NoFill,
        MM / 4,
    );
    p.rect(
        Vector2I::new(10 * MM, 10 * MM),
        Vector2I::new(30 * MM, 20 * MM),
        FillType::NoFill,
        MM / 4,
        0,
    );
    p.thick_rect(
        Vector2I::new(10 * MM, 25 * MM),
        Vector2I::new(30 * MM, 35 * MM),
        MM / 2,
        Some(&sketch),
    );

    // Native one-line TEXT entity (R12-style emission)
    p.set_text_mode(PlotTextMode::Native);
    p.text(
        Vector2I::new(50 * MM, 80 * MM),
        Color4D::BLACK,
        "KiCad ~{OB} text",
        EdaAngle::from_degrees(45.0),
        Vector2I::new(2 * MM, 2 * MM),
        GrTextHAlign::Center,
        GrTextVAlign::Center,
        MM / 5,
        true,  // italic
        false, // bold
        false,
        None,
        FontMetrics::default_metrics(),
        None,
    );

    p.end_plot();
    let out = String::from_utf8(p.into_output()).expect("dxf output is text");

    insta::assert_snapshot!("dxf_plot", out);
}

#[test]
fn dxf_native_text_entity_format() {
    let mut p = DxfPlotter::new();
    p.set_units(DxfUnits::Mm);
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.start_plot("1");
    p.set_text_mode(PlotTextMode::Native);
    p.text(
        Vector2I::new(10 * MM, 10 * MM),
        Color4D::BLACK,
        "HELLO",
        ANGLE_0,
        Vector2I::new(2 * MM, 2 * MM),
        GrTextHAlign::Left,
        GrTextVAlign::Bottom,
        MM / 5,
        false,
        true, // bold
        false,
        None,
        FontMetrics::default_metrics(),
        None,
    );
    p.end_plot();
    let out = String::from_utf8(p.into_output()).expect("text");

    // TEXT entity with two AcDbText subclass markers, the KICADB style and
    // group 73 under the second marker (DXF_plotter.cpp:2135-2239)
    assert!(out.contains("  0\nTEXT\n"), "{}", out);
    assert!(out.contains("100\nAcDbText\n"), "{}", out);
    assert!(out.contains("  1\nHELLO\n"), "{}", out);
    assert!(out.contains("  7\nKICADB\n"), "{}", out);
    assert!(out.contains(" 73\n1\n"), "{}", out);
    // height group 40: 2 mm
    assert!(out.contains(" 40\n2.\n"), "{}", out);
}

#[test]
fn dxf_stroked_text_when_non_ascii() {
    let mut p = DxfPlotter::new();
    p.set_units(DxfUnits::Mm);
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.start_plot("1");
    p.set_text_mode(PlotTextMode::Native);
    // Non-latin1 text falls back to stroked lines even in native mode
    p.text(
        Vector2I::new(10 * MM, 10 * MM),
        Color4D::BLACK,
        "你好",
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
    p.end_plot();
    let out = String::from_utf8(p.into_output()).expect("text");

    assert!(!out.contains("  0\nTEXT\n"), "should not emit a TEXT entity");
    assert!(out.contains("  0\nLINE\n"), "stroked glyphs are LINE entities");
}

#[test]
fn ps_pen_model() {
    let mut p = PsPlotter::new();
    p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
    p.state_mut().render_settings.default_pen_width = MM / 10;
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.start_plot("1");

    p.set_current_line_width(MM / 2, None);
    p.move_to(Vector2I::new(0, 0));
    p.line_to(Vector2I::new(10 * MM, 0));
    p.finish_to(Vector2I::new(10 * MM, 10 * MM));

    p.end_plot();
    let out = String::from_utf8(p.into_output()).expect("text");

    // PS_plotter.cpp:695: newpath/moveto/lineto/stroke sequence.
    // A4 paper is 11693x8268 mils → 82680 decimils height; y = 82680 - y.
    assert!(
        out.contains("newpath\n0 82680 moveto\n3937.01 82680 lineto\n3937.01 78743 lineto\nstroke\n"),
        "{}",
        out
    );
}
