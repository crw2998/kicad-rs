//! Geometry conversions for gerber draw items.
//!
//! Ports: `gerbview/dcode.cpp` (`D_CODE::ConvertShapeToPolygon`),
//! `gerbview/gerber_draw_item.cpp` (`ConvertSegmentToPolygon`,
//! `GetBoundingBox`), `gerbview/gerber_to_polyset.cpp`
//! (`ConvertGerberToPolySet`), `gerbview/gerber_to_png.cpp`
//! (`CalculateGerberBoundingBox`) and `gerbview/gerber_diff.cpp`
//! (`CalculateAlignment`, `CalculateGerberDiff`, `FormatDiffResult{Text,Json}`).

use kicad_math::box2::Box2I;
use kicad_math::eda_angle::{EdaAngle, ANGLE_360};
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::trigo::rotate_point;
use kicad_math::util::kiround_i32 as kiround;
use kicad_math::vector2d::{Vector2I, Vector2L};
use kicad_plot::convert_shapes::{transform_circle_to_polygon, transform_oval_to_polygon};
use kicad_plot::convert_shapes::ErrorLoc;

use super::image::{
    ApertureT, DCode, GbrShape, GerberDrawItem, GerberFileImage, HoleType, GERB_IU_PER_MM,
};

/// `ARC_LOW_DEF_MM` (`base_units.h` family): 0.02 mm.
const ARC_LOW_DEF_MM: f64 = 0.02;

/// 5 µm arc-approximation error (`dcode.cpp:309`).
fn arc_to_seg_error() -> i32 {
    kiround(GERB_IU_PER_MM * 0.005)
}

/// `D_CODE::ConvertShapeToPolygon` (`dcode.cpp:297`) — flash polygon centred
/// at (0,0), cached in `DCode::polygon`.
pub fn convert_shape_to_polygon(dcode: &mut DCode) {
    let mut poly = ShapePolySet::new();

    match dcode.apert_type {
        ApertureT::Circle => {
            transform_circle_to_polygon(
                &mut poly,
                Vector2I::new(0, 0),
                dcode.size.x >> 1,
                arc_to_seg_error(),
                ErrorLoc::Inside,
                0,
            );
            add_hole_to_polygon(&mut poly, dcode.drill_shape, dcode.drill);
        }
        ApertureT::Rect => {
            poly.new_outline();
            let mut p = Vector2I::new(dcode.size.x / 2, dcode.size.y / 2);
            let initial = p;
            poly.append(p);
            p.x -= dcode.size.x;
            poly.append(p);
            p.y -= dcode.size.y;
            poly.append(p);
            p.x += dcode.size.x;
            poly.append(p);
            p.y += dcode.size.y;
            poly.append(p);
            poly.append(initial);
            add_hole_to_polygon(&mut poly, dcode.drill_shape, dcode.drill);
        }
        ApertureT::Oval => {
            poly.new_outline();
            const SEGS_CNT: i32 = 64;
            let (delta, radius) = if dcode.size.x > dcode.size.y {
                ((dcode.size.x - dcode.size.y) / 2, dcode.size.y / 2)
            } else {
                ((dcode.size.y - dcode.size.x) / 2, dcode.size.x / 2)
            };

            let initial = Vector2I::new(0, radius);
            poly.append(initial);

            for ii in 0..=(SEGS_CNT / 2) {
                let mut p = initial;
                rotate_point(&mut p, ANGLE_360 * (ii as f64) / (SEGS_CNT as f64));
                p.x += delta;
                poly.append(p);
            }
            for ii in (SEGS_CNT / 2)..=SEGS_CNT {
                let mut p = initial;
                rotate_point(&mut p, ANGLE_360 * (ii as f64) / (SEGS_CNT as f64));
                p.x -= delta;
                poly.append(p);
            }
            poly.append(initial);

            if dcode.size.y > dcode.size.x {
                poly.rotate(EdaAngle::from_degrees(90.0), Vector2I::new(0, 0));
            }
            add_hole_to_polygon(&mut poly, dcode.drill_shape, dcode.drill);
        }
        ApertureT::Polygon => {
            poly.new_outline();
            let initial = Vector2I::new(dcode.size.x >> 1, 0);
            let edges = dcode.edges_count.clamp(3, 12);
            for ii in 0..edges {
                let mut p = initial;
                rotate_point(&mut p, ANGLE_360 * (ii as f64) / (edges as f64));
                poly.append(p);
            }
            add_hole_to_polygon(&mut poly, dcode.drill_shape, dcode.drill);
            if dcode.rotation_deg != 0.0 {
                poly.rotate(-EdaAngle::from_degrees(dcode.rotation_deg), Vector2I::new(0, 0));
            }
        }
        ApertureT::Macro => {
            // The macro's flash polygon was evaluated from its `%ADD`
            // parameters when the aperture was defined (image.rs ->
            // aperture_macro.rs) and cached in `dcode.polygon`: keep it.
            return;
        }
    }

    dcode.polygon = poly;
}

/// `addHoleToPolygon` (`dcode.cpp:422`).
fn add_hole_to_polygon(poly: &mut ShapePolySet, hole_shape: HoleType, size: Vector2I) {
    let mut hole = ShapePolySet::new();
    match hole_shape {
        HoleType::Round => {
            transform_circle_to_polygon(
                &mut hole,
                Vector2I::new(0, 0),
                size.x / 2,
                arc_to_seg_error(),
                ErrorLoc::Inside,
                0,
            );
        }
        HoleType::Rect => {
            hole.new_outline();
            let mut p = Vector2I::new(size.x / 2, size.y / 2);
            hole.append(p);
            p.x -= size.x;
            hole.append(p);
            p.y -= size.y;
            hole.append(p);
            p.x += size.x;
            hole.append(p);
            p.y += size.y;
            hole.append(p);
        }
        HoleType::None => {}
    }
    poly.boolean_subtract(&hole);
    poly.fracture(false);
}

/// `GERBER_DRAW_ITEM::ConvertSegmentToPolygon` (`gerber_draw_item.cpp:565`).
pub fn convert_segment_to_polygon(item: &GerberDrawItem) -> ShapePolySet {
    let mut poly = ShapePolySet::new();
    poly.new_outline();

    let mut start = item.start;
    let mut end = item.end;
    if start.x > end.x {
        std::mem::swap(&mut start, &mut end);
    }
    let mut delta = end - start;
    let change = delta.y < 0;
    if change {
        delta.y = -delta.y;
    }

    let mut corner = Vector2I::new(0, 0);
    corner.x -= item.size.x / 2;
    corner.y -= item.size.y / 2;
    let close = corner;
    poly.append(corner);
    corner.y += item.size.y;
    poly.append(corner);
    if delta.x != 0 || delta.y != 0 {
        corner += delta;
        poly.append(corner);
    }
    corner.x += item.size.x;
    poly.append(corner);
    corner.y -= item.size.y;
    poly.append(corner);
    if delta.x != 0 || delta.y != 0 {
        corner -= delta;
        poly.append(corner);
    }
    poly.append(close);

    if change {
        poly.mirror(
            Vector2I::new(0, 0),
            kicad_math::FlipDirection::TopBottom,
        );
    }
    poly.move_by(start);
    poly
}

/// `GERBER_DRAW_ITEM::GetBoundingBox` (`gerber_draw_item.cpp:266`), in AB
/// (plot) coordinates.
pub fn item_bounding_box(item: &GerberDrawItem, image: &GerberFileImage) -> Box2I {
    let mut bbox = Box2I::new(item.start, Vector2L::new(1, 1));

    let code = image
        .dcode(item.dcode)
        .filter(|_| DCode::is_valid_dcode_value(item.dcode));

    match item.shape_type {
        GbrShape::Polygon => {
            let bb = item.shape_as_polygon.bbox(0);
            bbox.inflate_xy((bb.get_width() / 2) as i32, (bb.get_height() / 2) as i32);
            bbox.set_origin(bb.get_origin());
        }
        GbrShape::Circle => {
            let d = item.end - item.start;
            let radius = ((d.x as f64).powi(2) + (d.y as f64).powi(2)).sqrt() as i32;
            bbox.inflate_xy(radius, radius);
        }
        GbrShape::Arc => {
            // SHAPE_ARC bbox with line thickness — approximate via the
            // polygonized arc (sufficient for info/diff/png).
            let poly = arc_to_polygon(item);
            if poly.outline_count() > 0 {
                bbox = poly.bbox(0);
            }
        }
        GbrShape::SpotCircle => {
            if let Some(code) = code {
                let radius = code.size.x >> 1;
                bbox.inflate_xy(radius, radius);
            }
        }
        GbrShape::SpotRect | GbrShape::SpotOval => {
            if let Some(code) = code {
                bbox.inflate_xy(code.size.x / 2, code.size.y / 2);
            }
        }
        GbrShape::SpotMacro | GbrShape::SpotPoly => {
            if let Some(code) = code {
                let mut code = code.clone();
                if code.polygon.outline_count() == 0 {
                    convert_shape_to_polygon(&mut code);
                }
                if code.polygon.outline_count() > 0 {
                    let bb = code.polygon.bbox(0);
                    bbox.inflate_xy((bb.get_width() / 2) as i32, (bb.get_height() / 2) as i32);
                }
            }
        }
        GbrShape::Segment => {
            if code.map(|c| c.apert_type) == Some(ApertureT::Rect) {
                let poly = if item.shape_as_polygon.outline_count() == 0 {
                    convert_segment_to_polygon(item)
                } else {
                    item.shape_as_polygon.clone()
                };
                bbox = poly.bbox(0);
            } else {
                let radius = (item.size.x + 1) / 2;
                let ymax = item.start.y.max(item.end.y) + radius;
                let xmax = item.start.x.max(item.end.x) + radius;
                let ymin = item.start.y.min(item.end.y) - radius;
                let xmin = item.start.x.min(item.end.x) - radius;
                bbox = Box2I::new(
                    Vector2I::new(xmin, ymin),
                    Vector2L::new((xmax - xmin + 1) as i64, (ymax - ymin + 1) as i64),
                );
            }
        }
    }

    // Map through GetABPosition (rotation/mirroring), tracking corner extremes.
    bbox.normalize();
    let o = bbox.get_origin();
    let e = bbox.get_end();
    let corners = [
        o,
        Vector2I::new(e.x, o.y),
        e,
        Vector2I::new(o.x, e.y),
    ];

    let mut org = item.ab_position(image, o);
    let mut end = item.ab_position(image, e);
    for c in corners {
        let p = item.ab_position(image, c);
        org.x = org.x.min(p.x);
        org.y = org.y.min(p.y);
        end.x = end.x.max(p.x);
        end.y = end.y.max(p.y);
    }

    let mut out = Box2I::new(org, Vector2L::new(0, 0));
    out.set_end(end);
    out.normalize();
    out
}

/// `CalculateGerberBoundingBox` (`gerber_to_png.cpp:44`).
pub fn calculate_gerber_bounding_box(image: &GerberFileImage) -> Box2I {
    let mut bbox = Box2I::new(Vector2I::new(0, 0), Vector2L::new(0, 0));
    let mut first = true;
    for item in &image.items {
        let ib = item_bounding_box(item, image);
        if first {
            bbox = ib;
            first = false;
        } else {
            bbox.merge(&ib);
        }
    }
    bbox
}

/// Polygonize a GBR_ARC item (`RenderItem`'s arc branch,
/// `gerber_to_png.cpp:138`), in XY (item) coordinates.
pub fn arc_to_polygon(item: &GerberDrawItem) -> ShapePolySet {
    use kicad_zone_filler::convert_shapes::{transform_arc_to_polygon, transform_ring_to_polygon};

    let mut poly = ShapePolySet::new();
    let arc_error = kiround(GERB_IU_PER_MM * 0.005);

    if item.start == item.end {
        let d = item.start - item.arc_centre;
        let radius = kiround(((d.x as f64).powi(2) + (d.y as f64).powi(2)).sqrt());
        transform_ring_to_polygon(
            &mut poly,
            item.arc_centre,
            radius,
            item.size.x,
            arc_error,
            kicad_zone_filler::convert_shapes::ErrorLoc::Inside,
        );
    } else {
        let start_angle = ((item.start.y - item.arc_centre.y) as f64)
            .atan2((item.start.x - item.arc_centre.x) as f64);
        let mut end_angle = ((item.end.y - item.arc_centre.y) as f64)
            .atan2((item.end.x - item.arc_centre.x) as f64);
        if start_angle > end_angle {
            end_angle += 2.0 * std::f64::consts::PI;
        }
        let half = EdaAngle::from_radians((end_angle - start_angle) / 2.0);
        let mut mid = item.start;
        kicad_math::trigo::rotate_point_about(&mut mid, item.arc_centre, -half);
        transform_arc_to_polygon(
            &mut poly,
            item.start,
            mid,
            item.end,
            item.size.x,
            arc_error,
            kicad_zone_filler::convert_shapes::ErrorLoc::Inside,
        );
    }
    poly
}

/// The per-item polygon used by both `ConvertGerberToPolySet` and the PNG
/// `RenderItem` (identical logic): returns the polygon in XY coordinates plus
/// whether a flash offset by `item.start` is required.
pub fn item_polygon(item: &GerberDrawItem, image: &GerberFileImage) -> (ShapePolySet, bool) {
    if item.shape_as_polygon.outline_count() > 0 {
        return (item.shape_as_polygon.clone(), false);
    }

    match item.shape_type {
        GbrShape::Segment => {
            let dcode = image.dcode(item.dcode);
            if dcode.map(|d| d.apert_type) != Some(ApertureT::Rect) {
                let mut poly = ShapePolySet::new();
                let arc_error = kiround(GERB_IU_PER_MM * ARC_LOW_DEF_MM);
                transform_oval_to_polygon(
                    &mut poly,
                    item.start,
                    item.end,
                    item.size.x,
                    arc_error,
                    ErrorLoc::Inside,
                    0,
                );
                (poly, false)
            } else {
                (convert_segment_to_polygon(item), false)
            }
        }
        GbrShape::Arc => (arc_to_polygon(item), false),
        _ if item.flashed => {
            if let Some(dcode) = image.dcode(item.dcode) {
                let mut dcode = dcode.clone();
                convert_shape_to_polygon(&mut dcode);
                (dcode.polygon, true)
            } else {
                (ShapePolySet::new(), false)
            }
        }
        _ => (ShapePolySet::new(), false),
    }
}

/// `ConvertGerberToPolySet` (`gerber_to_polyset.cpp:27`).
pub fn convert_gerber_to_polyset(image: &GerberFileImage, tolerance: i32) -> ShapePolySet {
    let mut positive = ShapePolySet::new();
    let mut negative = ShapePolySet::new();

    for item in &image.items {
        let (item_poly, needs_flash_offset) = item_polygon(item, image);

        if item_poly.outline_count() == 0 {
            continue;
        }

        let offset = if needs_flash_offset { item.start } else { Vector2I::new(0, 0) };

        let dest = if item.layer_negative { &mut negative } else { &mut positive };

        for i in 0..item_poly.outline_count() {
            let outline = item_poly.outline(i);
            dest.new_outline();
            for j in 0..outline.point_count() {
                dest.append(item.ab_position(image, outline.cpoint(j) + offset));
            }
            for h in 0..item_poly.hole_count(i) {
                let hole = item_poly.hole(i, h);
                dest.new_hole(-1);
                for j in 0..hole.point_count() {
                    dest.append(item.ab_position(image, hole.cpoint(j) + offset));
                }
            }
        }

        if negative.outline_count() > 0 {
            positive.boolean_subtract(&negative);
            negative.remove_all_contours();
        }
    }

    positive.simplify();

    let mut merged = positive;
    if tolerance > 0 {
        merged.inflate(
            tolerance,
            kicad_math::shape_poly_set::CornerStrategy::RoundAllCorners,
            16,
            false,
        );
    }
    merged
}

/// `GERBER_DIFF_RESULT` (`gerber_diff.h`).
pub struct GerberDiffResult {
    pub overlap: ShapePolySet,
    pub additions: ShapePolySet,
    pub removals: ShapePolySet,
    pub reference_area: f64,
    pub comparison_area: f64,
    pub overlap_area: f64,
    pub additions_area: f64,
    pub removals_area: f64,
    pub additions_percent: f64,
    pub removals_percent: f64,
    pub net_change_percent: f64,
}

/// `CalculateAlignment` (`gerber_diff.cpp:28`).
pub fn calculate_alignment(reference: &ShapePolySet, comparison: &ShapePolySet) -> Vector2I {
    if reference.outline_count() == 0 || comparison.outline_count() == 0 {
        return Vector2I::new(0, 0);
    }
    reference.bbox(0).get_origin() - comparison.bbox(0).get_origin()
}

/// `CalculateGerberDiff` (`gerber_diff.cpp:41`).
pub fn calculate_gerber_diff(
    reference: &ShapePolySet,
    comparison: &ShapePolySet,
) -> GerberDiffResult {
    const IU2_TO_MM2: f64 = 1e-10;

    let mut overlap = reference.clone();
    overlap.boolean_intersection(comparison);

    let mut additions = comparison.clone();
    additions.boolean_subtract(reference);

    let mut removals = reference.clone();
    removals.boolean_subtract(comparison);

    let overlap_area = overlap.area() * IU2_TO_MM2;
    let additions_area = additions.area() * IU2_TO_MM2;
    let removals_area = removals.area() * IU2_TO_MM2;
    let reference_area = overlap_area + removals_area;
    let comparison_area = overlap_area + additions_area;

    let (mut additions_percent, mut removals_percent, mut net_change_percent) = (0.0, 0.0, 0.0);
    if reference_area > 0.0 {
        additions_percent = 100.0 * additions_area / reference_area;
        removals_percent = 100.0 * removals_area / reference_area;
        net_change_percent = additions_percent - removals_percent;
    }

    overlap.fracture(false);
    additions.fracture(false);
    removals.fracture(false);

    GerberDiffResult {
        overlap,
        additions,
        removals,
        reference_area,
        comparison_area,
        overlap_area,
        additions_area,
        removals_area,
        additions_percent,
        removals_percent,
        net_change_percent,
    }
}

/// `DIFF_UNITS`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiffUnits {
    Mm,
    Inch,
    Mils,
}

fn convert_area(mm2: f64, units: DiffUnits) -> f64 {
    match units {
        DiffUnits::Mm => mm2,
        DiffUnits::Inch => mm2 / (25.4 * 25.4),
        DiffUnits::Mils => mm2 / (0.0254 * 0.0254),
    }
}

fn unit_suffix(units: DiffUnits) -> &'static str {
    match units {
        DiffUnits::Mm => "mm",
        DiffUnits::Inch => "in",
        DiffUnits::Mils => "mils",
    }
}

/// `FormatDiffResultText` (`gerber_diff.cpp:118`).
pub fn format_diff_result_text(
    result: &GerberDiffResult,
    file1: &str,
    file2: &str,
    units: DiffUnits,
) -> String {
    let suffix = unit_suffix(units);
    let mut out = String::new();

    out.push_str(&format!("Comparing: {file1} vs {file2}\n\n"));
    out.push_str(&format!(
        "Reference area:    {:.2} {suffix}^2\n",
        convert_area(result.reference_area, units)
    ));
    out.push_str(&format!(
        "Comparison area:   {:.2} {suffix}^2\n",
        convert_area(result.comparison_area, units)
    ));
    out.push_str(&format!(
        "Overlap area:      {:.2} {suffix}^2\n\n",
        convert_area(result.overlap_area, units)
    ));

    let add_sign = if result.additions_percent >= 0.0 { "+" } else { "" };
    let rem_sign = if result.removals_percent > 0.0 { "-" } else { "" };
    let net_sign = if result.net_change_percent >= 0.0 { "+" } else { "" };

    out.push_str(&format!(
        "Additions:         {:.2} {suffix}^2 ({add_sign}{:.2}% of reference)\n",
        convert_area(result.additions_area, units),
        result.additions_percent
    ));
    out.push_str(&format!(
        "Removals:          {:.2} {suffix}^2 ({rem_sign}{:.2}% of reference)\n",
        convert_area(result.removals_area, units),
        result.removals_percent
    ));
    out.push_str(&format!(
        "Net change:        {net_sign}{:.2} {suffix}^2 ({net_sign}{:.2}%)\n",
        convert_area(result.additions_area - result.removals_area, units),
        result.net_change_percent
    ));

    out
}

/// `FormatDiffResultJson` (`gerber_diff.cpp:149`).
pub fn format_diff_result_json(
    result: &GerberDiffResult,
    file1: &str,
    file2: &str,
    units: DiffUnits,
    max_diff_percent: f64,
) -> serde_json::Value {
    let total_diff_percent = result.additions_percent + result.removals_percent;
    let within_threshold = if max_diff_percent <= 0.0 {
        total_diff_percent == 0.0
    } else {
        total_diff_percent <= max_diff_percent
    };

    serde_json::json!({
        "reference_file": file1,
        "comparison_file": file2,
        "units": unit_suffix(units),
        "reference": { "area": convert_area(result.reference_area, units) },
        "comparison": { "area": convert_area(result.comparison_area, units) },
        "overlap": { "area": convert_area(result.overlap_area, units) },
        "additions": {
            "area": convert_area(result.additions_area, units),
            "percent": result.additions_percent,
        },
        "removals": {
            "area": convert_area(result.removals_area, units),
            "percent": result.removals_percent,
        },
        "net_change": {
            "area": convert_area(result.additions_area - result.removals_area, units),
            "percent": result.net_change_percent,
        },
        "within_threshold": within_threshold,
        "max_diff_percent": max_diff_percent,
        "total_diff_percent": total_diff_percent,
    })
}

/// `GERBER_FILE_IMAGE::CalculateCopperArea` (`gerber_file_image.cpp:388`).
pub fn calculate_copper_area(image: &GerberFileImage) -> f64 {
    const IU2_TO_MM2: f64 = 1e-10;
    convert_gerber_to_polyset(image, 0).area() * IU2_TO_MM2
}
