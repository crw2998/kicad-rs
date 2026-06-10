//! Gerber output tests: emission snapshots for primitives, aperture dedup,
//! X2 attributes, regions, arcs — and a syntactic re-parse of the whole
//! synthetic plot via `gerber_parser`.

use std::io::BufReader;

use kicad_math::{EdaAngle, ShapeArc, ShapeLineChain, ShapePolySet, Vector2D, Vector2I, ANGLE_0};
use kicad_plot::gbr_metadata::GbrApertureAttrib;
use kicad_plot::types::PlotData;
use kicad_plot::{ApertureType, FillType, GbrMetadata, GerberPlotter, Plotter, GBR_NETINFO_NET, GBR_NETINFO_PAD};

const MM: i32 = 1_000_000; // pcbnew IU (nm) per mm

fn new_plotter() -> GerberPlotter {
    let mut p = GerberPlotter::new();
    p.state_mut().creator = "kicad-rs".to_owned();
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.set_gerber_coordinates_format(6, false);
    p.start_plot("1");
    p
}

fn finish(mut p: GerberPlotter) -> String {
    p.end_plot();
    String::from_utf8(p.into_output()).expect("gerber output is ASCII")
}

#[test]
fn header_and_footer_conventions() {
    let p = new_plotter();
    let out = finish(p);

    // GERBER_plotter.cpp:276-307
    assert!(out.contains("%FSLAX46Y46*%\n"), "FS line missing:\n{}", out);
    assert!(out.contains("G04 Gerber Fmt 4.6, Leading zero omitted, Abs format (unit mm)*\n"));
    assert!(out.contains("%MOMM*%\n"));
    assert!(out.contains("%LPD*%\n"));
    assert!(out.contains("G01*\n"));
    assert!(out.contains("G04 APERTURE LIST*\n"));
    assert!(out.contains("G04 APERTURE END LIST*\n"));
    assert!(out.ends_with("M02*\n"));
}

#[test]
fn inch_header() {
    let mut p = GerberPlotter::new();
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.set_gerber_coordinates_format(6, true);
    p.start_plot("1");
    let out = finish(p);

    assert!(out.contains("%FSLAX36Y36*%\n"));
    assert!(out.contains("%MOIN*%\n"));
}

#[test]
fn flash_pad_circle_emission() {
    let mut p = new_plotter();
    p.flash_pad_circle(Vector2I::new(10 * MM, 20 * MM), 2 * MM, None);
    let out = finish(p);

    // Aperture definition: C with 6-decimal mm size (writeApertureList)
    assert!(out.contains("%ADD10C,2.000000*%\n"), "{}", out);
    // Tool select + flash
    assert!(out.contains("D10*\nX10000000Y-20000000D03*\n"), "{}", out);
}

#[test]
fn flash_pad_oval_cardinal_and_rotated() {
    let mut p = new_plotter();
    // Cardinal: basic O aperture; 90 degrees swaps x/y
    p.flash_pad_oval(
        Vector2I::new(MM, MM),
        Vector2I::new(2 * MM, MM),
        EdaAngle::from_degrees(90.0),
        None,
    );
    // Rotated: HorizOval aperture macro
    p.flash_pad_oval(
        Vector2I::new(3 * MM, MM),
        Vector2I::new(2 * MM, MM),
        EdaAngle::from_degrees(45.0),
        None,
    );
    let out = finish(p);

    assert!(out.contains("%ADD10O,1.000000X2.000000*%\n"), "{}", out);
    // The aperture macro list is spliced into the header
    assert!(out.contains("G04 Aperture macros list*\n"));
    assert!(out.contains("%AMHorizOval*\n"));
    assert!(out.contains("G04 Aperture macros list end*\n"));
    // Macro instantiation: width then start/end centers
    assert!(out.contains("HorizOval,1.000000X"), "{}", out);
}

#[test]
fn flash_pad_rect_emission() {
    let mut p = new_plotter();
    p.flash_pad_rect(Vector2I::new(MM, MM), Vector2I::new(2 * MM, MM), ANGLE_0, None);
    // 90 deg → swapped basic aperture, deduplicates to a new aperture
    p.flash_pad_rect(
        Vector2I::new(MM, 3 * MM),
        Vector2I::new(2 * MM, MM),
        EdaAngle::from_degrees(90.0),
        None,
    );
    // rotated → RotRect macro
    p.flash_pad_rect(
        Vector2I::new(MM, 5 * MM),
        Vector2I::new(2 * MM, MM),
        EdaAngle::from_degrees(30.0),
        None,
    );
    let out = finish(p);

    assert!(out.contains("%ADD10R,2.000000X1.000000*%\n"), "{}", out);
    assert!(out.contains("%ADD11R,1.000000X2.000000*%\n"), "{}", out);
    assert!(out.contains("%AMRotRect*\n"));
    assert!(out.contains("RotRect,2.000000X1.000000X30.000000*%\n"), "{}", out);
}

#[test]
fn flash_pad_round_rect_macro() {
    let mut p = new_plotter();
    p.flash_pad_round_rect(
        Vector2I::new(MM, MM),
        Vector2I::new(2 * MM, MM),
        MM / 4,
        ANGLE_0,
        None,
    );
    let out = finish(p);

    // gbr_plotter_aperture_macros.h RoundRect macro + parameters:
    // radius then 4 corner centers then 0
    assert!(out.contains("%AMRoundRect*\n"));
    assert!(
        out.contains("RoundRect,0.250000X-0.750000X-0.250000X0.750000X-0.250000X0.750000X0.250000X-0.750000X0.250000X0*%\n"),
        "{}",
        out
    );
}

#[test]
fn flash_pad_trapez_outline4p() {
    let mut p = new_plotter();
    let corners = [
        Vector2I::new(-MM, -MM / 2),
        Vector2I::new(MM, -MM),
        Vector2I::new(MM, MM),
        Vector2I::new(-MM, MM / 2),
    ];
    p.flash_pad_trapez(Vector2I::new(0, 0), &corners, ANGLE_0, None);
    let out = finish(p);

    assert!(out.contains("%AMOutline4P*\n"));
    // corners with negated Y, then rotation
    assert!(
        out.contains("Outline4P,-1.000000X0.500000X1.000000X1.000000X1.000000X-1.000000X-1.000000X-0.500000X0.000000*%\n"),
        "{}",
        out
    );
    assert!(out.contains("D03*\n"));
}

#[test]
fn flash_regular_polygon_aperture() {
    let mut p = new_plotter();
    p.flash_regular_polygon(Vector2I::new(0, 0), 2 * MM, 6, EdaAngle::from_degrees(15.0), None);
    let out = finish(p);

    // P,<diameter>X<corners>X<rotation>
    assert!(out.contains("%ADD10P,2.000000X6X15.000000*%\n"), "{}", out);
}

#[test]
fn flash_pad_custom_freepoly_macro() {
    let mut p = new_plotter();
    let mut poly = ShapePolySet::new();
    poly.new_outline();
    poly.append(Vector2I::new(-MM, -MM));
    poly.append(Vector2I::new(MM, -MM));
    poly.append(Vector2I::new(0, MM));
    p.flash_pad_custom(Vector2I::new(0, 0), Vector2I::new(2 * MM, 2 * MM), ANGLE_0, &poly, None);
    let out = finish(p);

    assert!(out.contains("%AMFreePoly0*\n"), "{}", out);
    // primitive 4 with 4 corners (closing point included)
    assert!(out.contains("4,1,4,"), "{}", out);
    assert!(out.contains("$1*%\n"));
    assert!(out.contains("FreePoly0,0.000000*%\n"), "{}", out);
}

#[test]
fn chamfered_rect_outline5p() {
    let mut p = new_plotter();
    p.flash_pad_chamfer_round_rect(
        Vector2I::new(0, 0),
        Vector2I::new(2 * MM, 2 * MM),
        0,
        0.25,
        kicad_plot::convert_shapes::RECT_CHAMFER_TOP_LEFT,
        ANGLE_0,
        None,
    );
    let out = finish(p);

    // one chamfered corner: 5 corners → Outline5P macro
    assert!(out.contains("%AMOutline5P*\n"), "{}", out);
    assert!(out.contains("Outline5P,"), "{}", out);
}

#[test]
fn aperture_dedup() {
    let mut p = new_plotter();
    p.flash_pad_circle(Vector2I::new(MM, MM), 2 * MM, None);
    p.flash_pad_circle(Vector2I::new(2 * MM, MM), 2 * MM, None);
    p.flash_pad_circle(Vector2I::new(3 * MM, MM), 3 * MM, None);
    // same size, but different attribute → different aperture
    let mut meta = GbrMetadata::new();
    meta.set_aperture_attrib(GbrApertureAttrib::ComponentPad);
    let data = PlotData::Gerber(&meta);
    p.flash_pad_circle(Vector2I::new(4 * MM, MM), 2 * MM, Some(&data));

    assert_eq!(p.apertures().len(), 3);
    assert_eq!(p.apertures()[0].dcode, 10);
    assert_eq!(p.apertures()[1].dcode, 11);
    assert_eq!(p.apertures()[2].dcode, 12);
    assert!(matches!(p.apertures()[0].aperture_type, ApertureType::Circle));

    let out = finish(p);

    // Only 3 apertures defined; the first D10 is reused without re-select
    assert_eq!(out.matches("%ADD").count(), 3);
    // Attribute is attached to the third definition and reset after
    assert!(out.contains("%TA.AperFunction,ComponentPad*%\n%ADD12C,2.000000*%\n%TD*%\n"), "{}", out);
}

#[test]
fn thick_segment_and_net_attributes() {
    let mut p = new_plotter();

    let mut meta = GbrMetadata::new();
    meta.set_aperture_attrib(GbrApertureAttrib::Conductor);
    meta.set_net_attrib_type(GBR_NETINFO_NET);
    meta.set_net_name("Net1");
    let data = PlotData::Gerber(&meta);

    p.thick_segment(
        Vector2I::new(0, 0),
        Vector2I::new(10 * MM, 0),
        MM / 4,
        Some(&data),
    );
    p.end_block(None);
    let out = finish(p);

    // The aperture function attribute precedes the plotting aperture
    assert!(out.contains("%TA.AperFunction,Conductor*%\n%ADD10C,0.250000*%\n%TD*%\n"), "{}", out);
    // Object net attribute, then draw
    assert!(out.contains("%TO.N,Net1*%\n"), "{}", out);
    assert!(out.contains("X0Y0D02*\nX10000000Y0D01*\n"), "{}", out);
    // EndBlock clears the dictionary
    assert!(out.contains("%TD*%\nM02*\n"), "{}", out);
}

#[test]
fn pad_attribute_to_p() {
    let mut p = new_plotter();

    let mut meta = GbrMetadata::new();
    meta.set_net_attrib_type(GBR_NETINFO_PAD | GBR_NETINFO_NET);
    meta.set_cmp_reference("R5");
    meta.set_pad_name("3", false, false);
    meta.set_net_name("Clk3");
    let data = PlotData::Gerber(&meta);

    p.flash_pad_circle(Vector2I::new(MM, MM), MM, Some(&data));
    let out = finish(p);

    assert!(out.contains("%TO.P,R5,3*%\n%TO.N,Clk3*%\nX1000000Y-1000000D03*\n"), "{}", out);
}

#[test]
fn filled_polygon_region() {
    let mut p = new_plotter();
    let corners = [
        Vector2I::new(0, 0),
        Vector2I::new(10 * MM, 0),
        Vector2I::new(10 * MM, 5 * MM),
        Vector2I::new(0, 5 * MM),
    ];
    p.plot_poly(&corners, FillType::FilledShape, 0, None);
    let out = finish(p);

    // G36/G37 region with linear interpolation; polygon closed back to start
    assert!(out.contains("G36*\nX0Y0D02*\nG01*\nX10000000Y0D01*\nX10000000Y-5000000D01*\nX0Y-5000000D01*\nX0Y0D01*\nG37*\n"), "{}", out);
}

#[test]
fn plot_gerber_region_with_aperture_attribute() {
    let mut p = new_plotter();
    let mut meta = GbrMetadata::new();
    meta.set_aperture_attrib(GbrApertureAttrib::Conductor);

    let corners = [
        Vector2I::new(0, 0),
        Vector2I::new(MM, 0),
        Vector2I::new(MM, MM),
        Vector2I::new(0, 0),
    ];
    p.plot_gerber_region(&corners, Some(&meta));
    let out = finish(p);

    assert!(out.contains("%TA.AperFunction,Conductor*%\n"), "{}", out);
    assert!(out.contains("G36*"));
    assert!(out.contains("%TD.AperFunction*%\n"), "{}", out);
}

#[test]
fn arc_quadrant_handling() {
    let mut p = new_plotter();
    // Radius 5mm, 90 degree arc: long enough for true G02/G03 arcs.
    p.arc(
        Vector2D::new(0.0, 0.0),
        ANGLE_0,
        EdaAngle::from_degrees(90.0),
        5.0 * MM as f64,
        FillType::NoFill,
        MM / 10,
    );
    let out = finish(p);

    // GERBER_plotter.cpp:944-975: multiquadrant mode, CW interpolation
    // (start < end), arc end + center offset, back to linear.
    assert!(out.contains("G75*\nG02*\nX0Y-5000000I-5000000J0D01*\nG01*\n"), "{}", out);

    // Negative direction → G03 (CCW)
    let mut p = new_plotter();
    p.arc(
        Vector2D::new(0.0, 0.0),
        EdaAngle::from_degrees(90.0),
        EdaAngle::from_degrees(-90.0),
        5.0 * MM as f64,
        FillType::NoFill,
        MM / 10,
    );
    let out = finish(p);
    assert!(out.contains("G75*\nG03*\n"), "{}", out);
}

#[test]
fn tiny_arc_falls_back_to_polyline() {
    let mut p = new_plotter();
    // arc length < 100 IU → polyArc fallback, no G75
    p.arc(
        Vector2D::new(0.0, 0.0),
        ANGLE_0,
        EdaAngle::from_degrees(90.0),
        50.0,
        FillType::NoFill,
        MM / 10,
    );
    let out = finish(p);
    assert!(!out.contains("G75*"), "{}", out);
}

#[test]
fn region_with_arcs_via_chain() {
    let mut p = new_plotter();

    let mut chain = ShapeLineChain::new();
    chain.append(Vector2I::new(0, 0));
    chain.append(Vector2I::new(10 * MM, 0));
    let arc = ShapeArc::from_three_points(
        Vector2I::new(10 * MM, 0),
        Vector2I::new(15 * MM, 5 * MM),
        Vector2I::new(10 * MM, 10 * MM),
        0,
    );
    chain.append_arc(&arc);
    chain.append(Vector2I::new(0, 10 * MM));
    chain.set_closed(true);

    p.plot_poly_chain(&chain, FillType::FilledShape, 0, None);
    let out = finish(p);

    assert!(out.contains("G36*"));
    assert!(out.contains("G75*"), "{}", out);
    assert!(out.contains("G37*"));
}

#[test]
fn layer_polarity() {
    let mut p = new_plotter();
    p.set_layer_polarity(false);
    p.set_layer_polarity(true);
    let out = finish(p);

    assert!(out.contains("%LPC*%\n%LPD*%\n"), "{}", out);
}

#[test]
fn reparse_synthetic_plot_with_gerber_parser() {
    // A plot exercising flashed pads of every shape, regions, arcs and X2
    // attributes, re-parsed with the gerber_parser dev-dependency.
    let mut p = new_plotter();

    let mut meta = GbrMetadata::new();
    meta.set_aperture_attrib(GbrApertureAttrib::SmdPadCuDef);
    meta.set_net_attrib_type(GBR_NETINFO_PAD | GBR_NETINFO_NET);
    meta.set_cmp_reference("U1");
    meta.set_pad_name("1", false, false);
    meta.set_net_name("VCC");
    let data = PlotData::Gerber(&meta);

    p.flash_pad_circle(Vector2I::new(MM, MM), MM, Some(&data));
    p.flash_pad_oval(Vector2I::new(3 * MM, MM), Vector2I::new(2 * MM, MM), ANGLE_0, Some(&data));
    p.flash_pad_oval(
        Vector2I::new(6 * MM, MM),
        Vector2I::new(2 * MM, MM),
        EdaAngle::from_degrees(30.0),
        Some(&data),
    );
    p.flash_pad_rect(Vector2I::new(9 * MM, MM), Vector2I::new(2 * MM, MM), ANGLE_0, Some(&data));
    p.flash_pad_rect(
        Vector2I::new(12 * MM, MM),
        Vector2I::new(2 * MM, MM),
        EdaAngle::from_degrees(30.0),
        Some(&data),
    );
    p.flash_pad_round_rect(
        Vector2I::new(15 * MM, MM),
        Vector2I::new(2 * MM, MM),
        MM / 4,
        ANGLE_0,
        Some(&data),
    );
    let corners = [
        Vector2I::new(-MM, -MM / 2),
        Vector2I::new(MM, -MM),
        Vector2I::new(MM, MM),
        Vector2I::new(-MM, MM / 2),
    ];
    p.flash_pad_trapez(Vector2I::new(18 * MM, MM), &corners, ANGLE_0, Some(&data));
    p.flash_regular_polygon(Vector2I::new(21 * MM, MM), 2 * MM, 6, ANGLE_0, Some(&data));

    let mut poly = ShapePolySet::new();
    poly.new_outline();
    poly.append(Vector2I::new(-MM, -MM));
    poly.append(Vector2I::new(MM, -MM));
    poly.append(Vector2I::new(0, MM));
    p.flash_pad_custom(
        Vector2I::new(24 * MM, MM),
        Vector2I::new(2 * MM, 2 * MM),
        ANGLE_0,
        &poly,
        Some(&data),
    );

    // Tracks, region, arc
    p.thick_segment(Vector2I::new(0, 5 * MM), Vector2I::new(10 * MM, 5 * MM), MM / 4, Some(&data));
    let region = [
        Vector2I::new(0, 10 * MM),
        Vector2I::new(10 * MM, 10 * MM),
        Vector2I::new(10 * MM, 15 * MM),
        Vector2I::new(0, 10 * MM),
    ];
    p.plot_gerber_region(&region, Some(&meta));
    p.arc(
        Vector2D::new(0.0, 20.0 * MM as f64),
        ANGLE_0,
        EdaAngle::from_degrees(90.0),
        5.0 * MM as f64,
        FillType::NoFill,
        MM / 10,
    );

    let aperture_count = p.apertures().len();
    let out = finish(p);

    let doc = gerber_parser::parse(BufReader::new(out.as_bytes()))
        .unwrap_or_else(|(_doc, e)| panic!("gerber parse failed: {e:?}\n{out}"));

    let errors: Vec<_> = doc.commands.iter().filter(|c| c.is_err()).collect();
    assert!(errors.is_empty(), "parse errors: {:?}", errors);

    // Units and coordinate format survived the round trip
    assert!(matches!(doc.units, Some(gerber_parser::gerber_types::Unit::Millimeters)));
    let fs = doc.format_specification.expect("FS present");
    assert_eq!(fs.integer, 4);
    assert_eq!(fs.decimal, 6);

    // The parser sees every %ADD definition we wrote
    assert_eq!(doc.apertures.len(), aperture_count);

    // Sanity: structure contains flashes, regions and arc commands
    assert!(out.matches("D03*").count() >= 9);
    assert!(out.contains("G36*") && out.contains("G37*"));
    assert!(out.contains("G75*"));
}

#[test]
fn gerber_snapshot_basic_primitives() {
    let mut p = new_plotter();
    p.flash_pad_circle(Vector2I::new(MM, MM), MM, None);
    p.thick_segment(Vector2I::new(0, 0), Vector2I::new(2 * MM, 0), MM / 2, None);
    p.plot_poly(
        &[
            Vector2I::new(0, 2 * MM),
            Vector2I::new(MM, 2 * MM),
            Vector2I::new(MM, 3 * MM),
        ],
        FillType::FilledShape,
        0,
        None,
    );
    let out = finish(p);

    // Scrub the creation-date comment line
    let scrubbed: String = out
        .lines()
        .map(|l| {
            if l.starts_with("G04 Created by KiCad") {
                "G04 Created by KiCad (scrubbed) date <date>*"
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    insta::assert_snapshot!(scrubbed);
}
