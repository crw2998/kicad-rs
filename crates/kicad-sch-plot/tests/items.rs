//! Unit tests for the individual item renderers (no oracle dependency).
//!
//! Each plots a single item into a fresh SVG plotter configured exactly like
//! `SCH_PLOTTER` (schematic IU, 25.4 ius-per-decimil, colour mode on) and
//! asserts the emitted geometry/colour.

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_math::Vector2I;
use kicad_plot::page_info::{PageInfo, PageSizeType};
use kicad_plot::{Plotter, SvgPlotter};
use kicad_sch::layer_ids::SchLayerId;
use kicad_sch::sch_bus_entry::{BusEntryKind, SchBusEntry};
use kicad_sch::sch_junction::SchJunction;
use kicad_sch::sch_line::SchLine;
use kicad_sch::sch_no_connect::SchNoConnect;
use kicad_sch_plot::items;

fn mm(v: f64) -> i32 {
    (v * SCH_IU_SCALE.iu_per_mm) as i32
}

fn new_svg() -> SvgPlotter {
    let mut p = SvgPlotter::new();
    p.state_mut().color_mode = true;
    p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
    p.state_mut().render_settings.default_pen_width = SCH_IU_SCALE.mils_to_iu(6);
    p.set_viewport(Vector2I::new(0, 0), SCH_IU_SCALE.iu_per_mils / 10.0, 1.0, false);
    p.start_plot("1");
    p
}

fn finish(mut p: SvgPlotter) -> String {
    p.end_plot();
    String::from_utf8(p.into_output()).unwrap()
}

#[test]
fn wire_is_green_hairline() {
    let mut p = new_svg();
    let mut line = SchLine::new(Vector2I::new(mm(10.0), mm(10.0)), SchLayerId::Wire);
    line.end = Vector2I::new(mm(20.0), mm(10.0));
    items::plot_line(&mut p, false, &line, true);
    let svg = finish(p);

    assert!(svg.contains("#009600"), "wire colour");
    assert!(svg.contains("stroke-width:0.1524"), "6 mil default wire width: {svg}");
    assert!(svg.contains("M10.0000 10.0000"), "{svg}");
    assert!(svg.contains("L20.0000 10.0000"), "{svg}");
}

#[test]
fn bus_is_blue_and_thicker() {
    let mut p = new_svg();
    let mut line = SchLine::new(Vector2I::new(mm(5.0), mm(5.0)), SchLayerId::Bus);
    line.end = Vector2I::new(mm(5.0), mm(25.0));
    items::plot_line(&mut p, false, &line, true);
    let svg = finish(p);

    assert!(svg.contains("#000084"), "bus colour 0,0,132: {svg}");
    assert!(svg.contains("stroke-width:0.3048"), "12 mil default bus width: {svg}");
}

#[test]
fn no_connect_draws_an_x() {
    let mut p = new_svg();
    let nc = SchNoConnect::new(Vector2I::new(mm(30.0), mm(30.0)));
    items::plot_no_connect(&mut p, false, &nc);
    let svg = finish(p);

    // No-connect colour is LAYER_NOCONNECT (0,0,132 → #000084).
    assert!(svg.contains("#000084"), "{svg}");
    // Two diagonal segments → two <path> elements.
    let paths = svg.matches("<path").count();
    assert_eq!(paths, 2, "an X is two segments: {svg}");
}

#[test]
fn bus_entry_draws_a_segment() {
    let mut p = new_svg();
    let entry = SchBusEntry::new(BusEntryKind::WireToBus, Vector2I::new(mm(10.0), mm(10.0)), false);
    items::plot_bus_entry(&mut p, false, &entry, true);
    let svg = finish(p);

    assert!(svg.contains("<path"), "{svg}");
    // Default bus-entry runs 100 mils on both axes (2.54 mm).
    assert!(svg.contains("M10.0000 10.0000"), "{svg}");
}

#[test]
fn junction_is_a_filled_dot() {
    let mut p = new_svg();
    let junction =
        SchJunction::new(Vector2I::new(mm(15.0), mm(15.0)), 0, SchLayerId::Junction);
    let diam = SCH_IU_SCALE.mils_to_iu(36);
    items::plot_junction(&mut p, false, &junction, true, diam);
    let svg = finish(p);

    assert!(svg.contains("<circle"), "{svg}");
    // 36 mil diameter → 0.4572 mm radius.
    assert!(svg.contains("r=\"0.4572\""), "{svg}");
    assert!(svg.contains("#009600"), "junction colour: {svg}");
}

#[test]
fn background_pass_skips_foreground_items() {
    // Lines / junctions / no-connects render nothing on the background pass.
    let mut p = new_svg();
    let mut line = SchLine::new(Vector2I::new(0, 0), SchLayerId::Wire);
    line.end = Vector2I::new(mm(10.0), 0);
    items::plot_line(&mut p, true, &line, true);
    let svg = finish(p);
    assert!(!svg.contains("<path"), "background pass must not draw the wire: {svg}");
}
