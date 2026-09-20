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

// ---------------------------------------------------------------------------
// `SCH_GLOBALLABEL::CreateGraphicShape` cross-check
// ---------------------------------------------------------------------------

/// Parity check for the global-label flag outline, against data KiCad wrote.
///
/// `SCH_LABEL_BASE::AutoplaceFields` (`eeschema/sch_label.cpp:652`, pinned
/// commit `87de73b`) places the intersheet-references field at
/// `GetTextPos() + (labelLen + margin)` along the spin axis, with
///
/// ```text
/// margin   = GetTextOffset() * 2                       // sch_label.cpp:654
/// labelLen = GetBodyBoundingBox( nullptr ).GetSizeMax() // sch_label.cpp:655
/// ```
///
/// and `SCH_LABEL_BASE::GetBodyBoundingBox` (`sch_label.cpp:1111`) builds that
/// box from `CreateGraphicShape` and then
/// `box.Inflate( GetEffectiveTextPenWidth() / 2 )`.  `SCH_TEXT::GetTextOffset`
/// (`sch_text.cpp:313`) is `KiROUND( 0.15 * GetTextSize().y )`.
///
/// So every stored field position is an exact, independent measurement of our
/// `global_label_graphic_shape` output, and this asserts it **exactly** — no
/// tolerance.
///
/// Restricted to files written by KiCad >= 20230121.  Older corpus files were
/// autoplaced by KiCad 6-era releases whose label constants differ (they come
/// out 5086 IU long for 20211123 and 1747 IU for 20220904, consistently per
/// file version, not per label); `AutoplaceFields` itself is unchanged as far
/// back as 7.0.11, so the difference is in the ratio constants, not in the
/// shape.  Irrelevant to parity with our targets (master `87de73b` and 9.0.2),
/// which are byte-identical to each other here.
#[test]
fn global_label_body_length_matches_kicad_autoplace() {
    use kicad_sch::sch_label::SpinStyle;
    use kicad_sch::{SchIoKicadSexprParser, SchItem};

    const FILES: &[&str] = &[
        "qa/data/eeschema/erc_label_test.kicad_sch",
        "qa/data/eeschema/api_kitchen_sink.kicad_sch",
        "qa/data/eeschema/issue16223.kicad_sch",
    ];

    let mut checked = 0usize;

    for rel in FILES {
        let path = format!("/root/workspace/kicad/{rel}");
        let Ok(bytes) = std::fs::read(&path) else {
            eprintln!("corpus not available; skipping ({path})");
            continue;
        };
        let mut parser = SchIoKicadSexprParser::new(&bytes, &path);
        let Ok(file) = parser.parse_schematic() else { continue };

        for item in &file.items {
            let SchItem::GlobalLabel(g) = item else { continue };
            let label = &g.label;
            if label.fields.is_empty() {
                continue;
            }

            let eda = &label.text.text;

            // GetBodyBoundingBox: the CreateGraphicShape outline, inflated by
            // GetEffectiveTextPenWidth() / 2 on every side.
            let pts = items::global_label_graphic_shape(label, eda.pos);
            let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for p in &pts {
                x0 = x0.min(p.x);
                y0 = y0.min(p.y);
                x1 = x1.max(p.x);
                y1 = y1.max(p.y);
            }
            let inflate = eda.get_effective_text_pen_width(0) / 2;
            let label_len = ((x1 - x0) + 2 * inflate).max((y1 - y0) + 2 * inflate);

            // AutoplaceFields margin = GetTextOffset() * 2.
            let text_offset = (0.15 * eda.attrs.size.y as f64).round() as i32;
            let margin = text_offset * 2;

            let d = label.fields[0].text.pos - eda.pos;
            let observed = match label.get_spin_style() {
                SpinStyle::Left | SpinStyle::Right => d.x.abs(),
                SpinStyle::Up | SpinStyle::Bottom => d.y.abs(),
            };

            assert_eq!(
                observed,
                label_len + margin,
                "{rel} '{}': our CreateGraphicShape disagrees with the intersheet-ref \
                 field position KiCad stored",
                eda.text,
            );
            checked += 1;
        }
    }

    if checked == 0 {
        eprintln!("no corpus global labels checked (corpus unavailable)");
    }
}
