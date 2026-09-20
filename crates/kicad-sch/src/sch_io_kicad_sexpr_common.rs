//! Write-side helpers shared by the schematic and symbol-library writers —
//! port of `eeschema/sch_io/kicad_sexpr/sch_io_kicad_sexpr_common.cpp`
//! (`formatFill`, the `formatArc`/`formatCircle`/… shape formatters and the
//! `formatIU` helpers).  The token tables (`getPinElectricalTypeToken`,
//! `getPinShapeToken`, `getSheetPinShapeToken`, `getTextTypeToken`,
//! `getPinAngle`, `getSheetPinAngle`) were already ported with the data
//! model (`pin_type.rs`, `sch_label.rs`, `sch_sheet_pin.rs`).

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiid::Kiid;
use kicad_core::kiround;
use kicad_eda::eda_shape::{EdaShape, FillT};
use kicad_eda::kicad_io_utils::format_bool;
use kicad_eda::units_fmt::{format_angle, format_internal_units};
use kicad_eda::{Color4d, StrokeParams};
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::format_double_2_str;
use kicad_sexpr::richio::OutputFormatter;

use crate::sch_shape::fill_mode_token;

/// `formatIU( const int& )` (`sch_io_kicad_sexpr_common.cpp:215`).
pub fn format_iu(value: i32) -> String {
    format_internal_units(&SCH_IU_SCALE, value)
}

/// `formatIU( const VECTOR2I&, bool aInvertY )`
/// (`sch_io_kicad_sexpr_common.cpp:221`).
pub fn format_iu_pt(pt: Vector2I, invert_y: bool) -> String {
    let y = if invert_y { -pt.y } else { pt.y };
    format!("{} {}", format_iu(pt.x), format_iu(y))
}

/// `(color R G B A)` body used by fills, junctions and sheets.
pub fn format_rgba(color: &Color4d) -> String {
    format!(
        "{} {} {} {}",
        kiround(color.r * 255.0),
        kiround(color.g * 255.0),
        kiround(color.b * 255.0),
        format_double_2_str(color.a)
    )
}

/// `formatFill( OUTPUTFORMATTER*, FILL_T, const COLOR4D& )`
/// (`sch_io_kicad_sexpr_common.cpp:33`).
pub fn format_fill(out: &mut dyn OutputFormatter, fill_mode: FillT, fill_color: &Color4d) {
    let fill_type = fill_mode_token(fill_mode);

    if matches!(
        fill_mode,
        FillT::FilledWithColor | FillT::Hatch | FillT::ReverseHatch | FillT::CrossHatch
    ) {
        out.write_str(&format!(
            "(fill (type {}) (color {}))",
            fill_type,
            format_rgba(fill_color)
        ));
    } else {
        out.write_str(&format!("(fill (type {fill_type}))"));
    }
}

/// The trailing `stroke`/`fill`/`uuid`/`locked` block shared by every shape
/// formatter.
fn format_shape_tail(
    out: &mut dyn OutputFormatter,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    stroke.format(out, &SCH_IU_SCALE);
    format_fill(out, fill_mode, fill_color);

    // C++: `if( aUuid != niluuid )`.
    if let Some(uuid) = uuid {
        if *uuid != Kiid::nil() {
            let q = out.quotes(&uuid.as_string());
            out.write_str(&format!("(uuid {q})"));
        }
    }

    if locked {
        format_bool(out, "locked", true);
    }

    out.write_str(")");
}

/// The leading `(token [private]` fragment.  The C++ prints
/// `"(arc %s ..."` with `aIsPrivate ? "private" : ""`; the prettify pass
/// collapses the double space of the empty case, so a conditional single
/// token is byte-equivalent.
fn shape_head(token: &str, is_private: bool) -> String {
    if is_private {
        format!("({token} private")
    } else {
        format!("({token}")
    }
}

/// `formatArc(...)` (`sch_io_kicad_sexpr_common.cpp:228`).
#[allow(clippy::too_many_arguments)]
pub fn format_arc(
    out: &mut dyn OutputFormatter,
    arc: &EdaShape,
    is_private: bool,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    invert_y: bool,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    out.write_str(&format!(
        "{} (start {}) (mid {}) (end {})",
        shape_head("arc", is_private),
        format_iu_pt(arc.start, invert_y),
        format_iu_pt(arc.get_arc_mid(), invert_y),
        format_iu_pt(arc.end, invert_y),
    ));

    format_shape_tail(out, stroke, fill_mode, fill_color, uuid, locked);
}

/// `formatCircle(...)` (`sch_io_kicad_sexpr_common.cpp:251`).
#[allow(clippy::too_many_arguments)]
pub fn format_circle(
    out: &mut dyn OutputFormatter,
    circle: &EdaShape,
    is_private: bool,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    invert_y: bool,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    out.write_str(&format!(
        "{} (center {}) (radius {})",
        shape_head("circle", is_private),
        format_iu_pt(circle.start, invert_y),
        format_iu(circle.get_radius()),
    ));

    format_shape_tail(out, stroke, fill_mode, fill_color, uuid, locked);
}

/// `formatRect(...)` (`sch_io_kicad_sexpr_common.cpp:273`).
#[allow(clippy::too_many_arguments)]
pub fn format_rect(
    out: &mut dyn OutputFormatter,
    rect: &EdaShape,
    is_private: bool,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    invert_y: bool,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    out.write_str(&format!(
        "{} (start {}) (end {})",
        shape_head("rectangle", is_private),
        format_iu_pt(rect.start, invert_y),
        format_iu_pt(rect.end, invert_y),
    ));

    if rect.corner_radius > 0 {
        out.write_str(&format!("(radius {})", format_iu(rect.corner_radius)));
    }

    format_shape_tail(out, stroke, fill_mode, fill_color, uuid, locked);
}

/// `formatBezier(...)` (`sch_io_kicad_sexpr_common.cpp:297`).
#[allow(clippy::too_many_arguments)]
pub fn format_bezier(
    out: &mut dyn OutputFormatter,
    bezier: &EdaShape,
    is_private: bool,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    invert_y: bool,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    out.write_str(&format!("{} (pts ", shape_head("bezier", is_private)));

    for pt in [bezier.start, bezier.bezier_c1, bezier.bezier_c2, bezier.end] {
        out.write_str(&format!("(xy {})", format_iu_pt(pt, invert_y)));
    }

    out.write_str(")"); // Closes pts token.

    format_shape_tail(out, stroke, fill_mode, fill_color, uuid, locked);
}

/// `formatPoly(...)` (`sch_io_kicad_sexpr_common.cpp:325`).
#[allow(clippy::too_many_arguments)]
pub fn format_poly(
    out: &mut dyn OutputFormatter,
    poly_line: &EdaShape,
    is_private: bool,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    invert_y: bool,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    out.write_str(&format!("{} (pts ", shape_head("polyline", is_private)));

    // C++: a polyline with no outlines only trips a wxFAIL.
    if poly_line.poly.outline_count() > 0 {
        for pt in poly_line.poly.outline(0).cpoints() {
            out.write_str(&format!("(xy {})", format_iu_pt(*pt, invert_y)));
        }
    }

    out.write_str(")"); // Closes pts token.

    format_shape_tail(out, stroke, fill_mode, fill_color, uuid, locked);
}

/// Writes a `SHAPE_T::SEGMENT` as the two-point `(polyline …)` the
/// schematic/symbol s-expression formats use for straight graphic lines.
///
/// NOTE(kicad parity / deviation): **verified against the C++** at the pinned
/// corpus commit `87de73b20bb971b71dcf7f67d54867249acbeb98` (an earlier note
/// here reasoned this out without the source; it was right, and the citations
/// below replace the inference).
///
/// `SHAPE_T::SEGMENT` falls into the `default:` arm of both writers —
/// `SCH_IO_KICAD_SEXPR::saveShape` (`eeschema/sch_io/kicad_sexpr/
/// sch_io_kicad_sexpr.cpp:1484-1486`) and
/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::saveSymbolDrawItem`
/// (`…_lib_cache.cpp:654-655`).  Both arms consist of nothing but
/// `UNIMPLEMENTED_FOR( shape->SHAPE_T_asString() )`, which is
/// `wxFAIL_MSG( … )` (`include/macros.h:96-97`) — a diagnostic, not a write.
/// Whatever the build's assertion level, **no formatter call is reached and
/// nothing is emitted**; the shape is dropped.
///
/// The reason upstream can get away with that is also confirmed: the eeschema
/// parser never produces a `SHAPE_T::SEGMENT`.  `(polyline …)` becomes
/// `SHAPE_T::POLY` in a symbol (`sch_io_kicad_sexpr_parser.cpp:1882`,
/// `parseSymbolPolyLine`) and on a sheet (`:4300`, `parseSchPolyLine`), so a
/// SEGMENT cannot survive a file load.  (`SHAPE_T::SEGMENT` is nonetheless a
/// legal `SCH_SHAPE` state upstream — `sch_shape.cpp:209`, `:488` handle it.)
///
/// That reasoning does not hold for a *programmatic* author:
/// `SchShape::new(ShapeT::Segment, …)` is a perfectly ordinary public-API
/// construction and the plotter already draws it
/// (`kicad-sch-plot/src/items.rs`, `plot_shape_geometry`), so silently writing
/// nothing is geometry loss through a public API.
///
/// A segment is exactly a two-point open polyline, so emitting
/// `(polyline (pts (xy start) (xy end)) …)` is the file the parser would
/// have produced for the same geometry.  In a **library symbol** it reads
/// back as a two-point `SHAPE_T::POLY` with the identical endpoints,
/// stroke and fill.  On a **sheet** it reads back as a `SCH_LINE`:
/// `sch_io_kicad_sexpr_parser.cpp:3002-3027` parses the `(polyline …)` into a
/// `SCH_SHAPE` and then, "For SCH_SHAPE having only 2 points, this is a 'old'
/// SCH_LINE entity", rebuilds it as a `SCH_LINE` carrying the start/end,
/// stroke, locked flag and KIID (the fill is dropped — a segment has none).
/// That is already what a two-point `SHAPE_T::POLY` written by `save_shape()`
/// does, so this introduces no new asymmetry.
#[allow(clippy::too_many_arguments)]
pub fn format_segment_as_poly(
    out: &mut dyn OutputFormatter,
    segment: &EdaShape,
    is_private: bool,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    invert_y: bool,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    out.write_str(&format!("{} (pts ", shape_head("polyline", is_private)));

    for pt in [segment.start, segment.end] {
        out.write_str(&format!("(xy {})", format_iu_pt(pt, invert_y)));
    }

    out.write_str(")"); // Closes pts token.

    format_shape_tail(out, stroke, fill_mode, fill_color, uuid, locked);
}

/// `formatEllipse(...)` (`sch_io_kicad_sexpr_common.cpp:361`).
///
/// NOTE(kicad parity): the data model does not retain the ellipse payload
/// (see the parser deviation — `(ellipse …)` never occurs in released
/// files), so the geometry tokens are written with their zero defaults.
#[allow(clippy::too_many_arguments)]
pub fn format_ellipse(
    out: &mut dyn OutputFormatter,
    _ellipse: &EdaShape,
    is_private: bool,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    invert_y: bool,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    out.write_str(&format!(
        "{} (center {}) (major_radius {}) (minor_radius {}) (rotation_angle {})",
        shape_head("ellipse", is_private),
        format_iu_pt(Vector2I::new(0, 0), invert_y),
        format_iu(0),
        format_iu(0),
        format_angle(kicad_math::eda_angle::ANGLE_0),
    ));

    format_shape_tail(out, stroke, fill_mode, fill_color, uuid, locked);
}

/// `formatEllipseArc(...)` (`sch_io_kicad_sexpr_common.cpp:384`).  Same
/// geometry caveat as [`format_ellipse`].
#[allow(clippy::too_many_arguments)]
pub fn format_ellipse_arc(
    out: &mut dyn OutputFormatter,
    _ellipse_arc: &EdaShape,
    is_private: bool,
    stroke: &StrokeParams,
    fill_mode: FillT,
    fill_color: &Color4d,
    invert_y: bool,
    uuid: Option<&Kiid>,
    locked: bool,
) {
    out.write_str(&format!(
        "{} (center {}) (major_radius {}) (minor_radius {}) (rotation_angle {}) \
         (start_angle {}) (end_angle {})",
        shape_head("ellipse_arc", is_private),
        format_iu_pt(Vector2I::new(0, 0), invert_y),
        format_iu(0),
        format_iu(0),
        format_angle(kicad_math::eda_angle::ANGLE_0),
        format_angle(kicad_math::eda_angle::ANGLE_0),
        format_angle(kicad_math::eda_angle::ANGLE_0),
    ));

    format_shape_tail(out, stroke, fill_mode, fill_color, uuid, locked);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_eda::eda_shape::ShapeT;
    use kicad_eda::{LineStyle, COLOR4D_UNSPECIFIED};
    use kicad_sexpr::StringFormatter;

    #[test]
    fn fill_tokens() {
        // sch_io_kicad_sexpr_common.cpp:33-66
        let mut out = StringFormatter::new();
        format_fill(&mut out, FillT::NoFill, &COLOR4D_UNSPECIFIED);
        assert_eq!(out.get_string(), "(fill (type none))");

        let mut out = StringFormatter::new();
        let color = Color4d { r: 1.0, g: 0.5, b: 0.0, a: 0.8 };
        format_fill(&mut out, FillT::FilledWithColor, &color);
        assert_eq!(out.get_string(), "(fill (type color) (color 255 128 0 0.8))");

        // Hatched fills carry the color too.
        let mut out = StringFormatter::new();
        format_fill(&mut out, FillT::CrossHatch, &color);
        assert_eq!(out.get_string(), "(fill (type cross_hatch) (color 255 128 0 0.8))");

        // outline/background do not.
        let mut out = StringFormatter::new();
        format_fill(&mut out, FillT::FilledWithBgBodycolor, &COLOR4D_UNSPECIFIED);
        assert_eq!(out.get_string(), "(fill (type background))");
    }

    #[test]
    fn circle_format_with_invert() {
        // Schematic IU is 100 nm (1e4 IU per mm).
        let mut shape = EdaShape::new(ShapeT::Circle, 0, FillT::NoFill);
        shape.start = Vector2I::new(25_400, 25_400); // 2.54 mm
        shape.end = Vector2I::new(25_400, 50_800); // radius 2.54 mm

        let stroke = StrokeParams::new(0, LineStyle::Default, COLOR4D_UNSPECIFIED);
        let mut out = StringFormatter::new();
        format_circle(
            &mut out,
            &shape,
            false,
            &stroke,
            FillT::NoFill,
            &COLOR4D_UNSPECIFIED,
            true,
            None,
            false,
        );
        assert_eq!(
            out.get_string(),
            "(circle (center 2.54 -2.54) (radius 2.54)\
             (stroke (width 0) (type default))(fill (type none)))"
        );
    }
}
