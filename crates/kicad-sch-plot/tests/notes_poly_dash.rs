//! **Behaviour pin, not a fix.** Why a `LineStyle::Solid` Notes polyline can
//! come out dashed in the SVG.
//!
//! A schematic generator reported (round-10 friction log, mic-controller #52)
//! that a timing diagram drawn as `SCH_SHAPE` `POLY` items on
//! `LAYER_NOTES`, all with `LINE_STYLE::SOLID`, rendered solid for some
//! polylines and dashed for others.  The cause is **not** in `SCH_SHAPE::Plot`
//! (`eeschema/sch_shape.cpp:238`), which resolves and sets the dash per shape
//! and restores `SOLID` afterwards, and it is not closed-vs-open geometry.
//!
//! It is an SVG-output-model leak that this port reproduces **bug-for-bug**
//! from `common/plotters/SVG_plotter.cpp` @ `87de73b2`:
//!
//! * `SVG_PLOTTER::setSVGPlotStyle` emits `stroke-dasharray` only for
//!   `DASH`/`DOT`/`DASHDOT`/`DASHDOTDOT`; `LINE_STYLE::SOLID` falls into
//!   `//do nothing` (`SVG_plotter.cpp:284-289`) — it never writes
//!   `stroke-dasharray:none`.
//! * `PenTo`, `Rect`, `Circle`, `Arc`, … re-open the enclosing
//!   `</g><g style="…">` whenever `m_graphics_changed`, so the *group* carries
//!   the dash pattern of whatever was drawn when it opened.
//! * `SVG_PLOTTER::PlotPoly` (`SVG_plotter.cpp:622`) is the **only** geometry
//!   primitive that writes an inline `style="…"` on its `<path>` **without**
//!   re-opening the group (`setSVGPlotStyle( aWidth, false, … )`, line 638).
//!
//! So a solid `PlotPoly` emitted after any dashed rect/line inherits that
//! group's `stroke-dasharray` — its inline style overrides `stroke` and
//! `stroke-width` but says nothing about the dash.  The reporter's own
//! workaround title-box was a *dashed* `SCH_SHAPE` rectangle (friction log #43,
//! "`frame()` (dashed `SchShape` rectangle)"), which is exactly what opens the
//! poisoned group.
//!
//! Fixing it means writing `stroke-dasharray:none` in the SOLID arm of
//! `SVG_PLOTTER::setSVGPlotStyle`, i.e. in `kicad-plot`, and it would diverge
//! from `kicad-cli`'s byte output — a deliberate deviation, not a port fix.
//! These tests pin the current (upstream-faithful) behaviour so that change
//! cannot happen by accident.

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::stroke_params::LineStyle as EdaLineStyle;
use kicad_math::Vector2I;
use kicad_plot::page_info::{PageInfo, PageSizeType};
use kicad_plot::{Plotter, SvgPlotter};
use kicad_sch::layer_ids::SchLayerId;
use kicad_sch::sch_shape::SchShape;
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

/// A Notes-layer polyline with an explicit `LINE_STYLE::SOLID` stroke.
fn solid_poly(pts: &[(f64, f64)]) -> SchShape {
    let mut s = SchShape::new(ShapeT::Poly, SchLayerId::Notes, 0, FillT::NoFill);
    s.shape.stroke.line_style = EdaLineStyle::Solid;
    s.shape.poly.new_outline();
    for (x, y) in pts {
        s.shape.poly.append(Vector2I::new(mm(*x), mm(*y)));
    }
    s
}

fn dashed_rect() -> SchShape {
    let mut s = SchShape::new(ShapeT::Rectangle, SchLayerId::Notes, 0, FillT::NoFill);
    s.shape.stroke.line_style = EdaLineStyle::Dash;
    s.shape.start = Vector2I::new(mm(5.0), mm(5.0));
    s.shape.end = Vector2I::new(mm(60.0), mm(30.0));
    s
}

const CLOSED: &[(f64, f64)] =
    &[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0), (10.0, 10.0)];
const OPEN: &[(f64, f64)] = &[(30.0, 10.0), (40.0, 10.0), (40.0, 20.0), (50.0, 20.0)];

/// The reported symptom is **not** reproducible from the geometry: a closed
/// 5-point outline and an open run are emitted identically apart from the
/// trailing `Z`, and neither carries a dash.
#[test]
fn closed_and_open_polylines_do_not_differ_in_dash() {
    let mut p = new_svg();
    items::plot_shape(&mut p, false, &solid_poly(CLOSED), true, items::identity);
    items::plot_shape(&mut p, false, &solid_poly(OPEN), true, items::identity);
    let svg = finish(p);

    assert_eq!(
        svg.matches("stroke-dasharray").count(),
        0,
        "neither polyline should be dashed:\n{svg}"
    );
    // `SVG_PLOTTER::PlotPoly`: "If the corner list ends where it begins, then
    // close the poly" — the only difference between the two.
    assert_eq!(svg.matches("Z\" />").count(), 1, "{svg}");
    assert_eq!(svg.matches("<path").count(), 2, "{svg}");
}

/// The real trigger: a *dashed* non-poly primitive opens the `<g>`, and every
/// solid `PlotPoly` after it inherits the group's `stroke-dasharray` because
/// `PlotPoly`'s inline style never resets it.
///
/// Upstream-faithful (see the module docs for the `SVG_plotter.cpp` lines); a
/// change here is a deliberate deviation from `kicad-cli`'s byte output.
#[test]
fn a_dashed_shape_poisons_following_solid_polylines() {
    let mut p = new_svg();
    items::plot_shape(&mut p, false, &dashed_rect(), true, items::identity);
    items::plot_shape(&mut p, false, &solid_poly(CLOSED), true, items::identity);
    items::plot_shape(&mut p, false, &solid_poly(OPEN), true, items::identity);
    let svg = finish(p);

    // Exactly one `stroke-dasharray`, and it is on the GROUP the dashed rect
    // opened — not on either polyline's own style.
    assert_eq!(svg.matches("stroke-dasharray").count(), 1, "{svg}");
    let group = svg.find("<g style=\"fill:none").expect("dashed group opened");
    let first_path = svg.find("<path").expect("a polyline path");
    let dash = svg.find("stroke-dasharray").unwrap();
    assert!(group < dash && dash < first_path, "the dash is on the group:\n{svg}");

    // Both solid polylines live inside that group with no dash override of
    // their own — i.e. a viewer renders them dashed.  This is the reported bug.
    assert_eq!(svg.matches("<path").count(), 2, "{svg}");
    for path in svg.split("<path ").skip(1) {
        let style_end = path.find("d=\"").unwrap_or(path.len());
        assert!(
            !path[..style_end].contains("stroke-dasharray"),
            "PlotPoly never writes a dash property, so the group's wins:\n{svg}"
        );
    }
}

/// The order dependence, stated as a rule an author can use: drawing the solid
/// polylines *before* the dashed shape keeps them solid.
#[test]
fn polylines_drawn_before_the_dashed_shape_stay_solid() {
    let mut p = new_svg();
    items::plot_shape(&mut p, false, &solid_poly(CLOSED), true, items::identity);
    items::plot_shape(&mut p, false, &solid_poly(OPEN), true, items::identity);
    items::plot_shape(&mut p, false, &dashed_rect(), true, items::identity);
    let svg = finish(p);

    // The dashed group opens only after both paths are out.
    let last_path = svg.rfind("<path").expect("a polyline path");
    let dash = svg.find("stroke-dasharray").expect("the dashed rect");
    assert!(last_path < dash, "both polylines precede the dashed group:\n{svg}");
}
