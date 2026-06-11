//! Dimension drawn shapes (`PCB_DIMENSION_BASE::GetShapes()`): the
//! `updateGeometry` implementations of the five dimension types, ported
//! from `pcbnew/pcb_dimension.cpp` (master).
//!
//! This mirrors the (private) implementation in
//! `kicad-zone-filler/src/item_transforms.rs` — that crate exposes only the
//! polygon transform, while the plotter needs the raw segments/circles
//! (`BRDITEMS_PLOTTER::PlotDimension` iterates `GetShapes()`).

use kicad_core::kiround;
use kicad_eda::eda_text::EdaText;
use kicad_font::stroke_font::StrokeFont;
use kicad_font::Font;
use kicad_font::{FontMetrics, GrTextHAlign, GrTextVAlign};
use kicad_math::circle::Circle;
use kicad_math::seg::Seg;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::trigo::rotate_point;
use kicad_math::{Box2I, EdaAngle, Vector2I, ANGLE_90, ANGLE_180};
use kicad_pcb::pcb_dimension::{
    arrow_angle, DimArrowDirection, DimTextBorder, OrthogonalDir, PcbDimAligned, PcbDimCenter,
    PcbDimLeader, PcbDimOrthogonal, PcbDimRadial, PcbDimensionBase,
};

/// `INWARD_ARROW_LENGTH_TO_HEAD_RATIO` (`pcb_dimension.cpp:52`).
const INWARD_ARROW_LENGTH_TO_HEAD_RATIO: i32 = 2;

/// One drawn dimension shape (`PCB_DIMENSION_BASE::m_shapes`: SHAPE_SEGMENT
/// or SHAPE_CIRCLE).
#[derive(Debug, Clone, Copy)]
pub enum DimShape {
    Segment(Seg),
    Circle(Vector2I, i32),
}

/// `EDA_TEXT::GetTextBox( nullptr, aLine = -1 )` (`eda_text.cpp:775`),
/// with `aShownText` substituted for the cached shown text (the plotter
/// resolves text variables first).
pub fn eda_text_get_text_box(text: &EdaText, shown_override: Option<&str>) -> Box2I {
    let draw_pos = text.pos;

    let mut bbox = Box2I::default();
    let mut shown = match shown_override {
        Some(s) => s.to_owned(),
        None => text.text.clone(),
    };
    let thickness = text.get_effective_text_pen_width(0);

    let mut strings: Vec<String> = Vec::new();

    if text.attrs.multiline {
        strings = kicad_font::font::wx_string_split(&shown, '\n');

        if !strings.is_empty() {
            shown = strings[0].clone();
        }
    }

    let Some(font) = StrokeFont::load_font("") else {
        return bbox;
    };

    let metrics = FontMetrics::default_metrics();
    let font_size = text.attrs.size;
    let bold = text.attrs.bold;
    let italic = text.attrs.italic;
    let mut extents =
        font.string_boundary_limits(&shown, font_size, thickness, bold, italic, metrics);
    let mut overbar_offset = 0;

    let mut textsize = extents;
    let pos = draw_pos;
    let fudge_factor = kiround(extents.y as f64 * 0.17);

    // (stroke font)
    textsize.y += fudge_factor;

    if shown.contains("~{") {
        overbar_offset = extents.y / 6;
    }

    bbox.set_origin(pos);

    // for multiline texts, merge all rectangles
    if text.attrs.multiline && strings.len() > 1 {
        for line in strings.iter().skip(1) {
            extents = font.string_boundary_limits(line, font_size, thickness, bold, italic, metrics);
            textsize.x = textsize.x.max(extents.x);
        }

        textsize.y +=
            kiround((strings.len() - 1) as f64 * font.get_interline(font_size.y as f64, metrics));
    }

    textsize.y += overbar_offset;

    bbox.set_size(textsize.x as i64, textsize.y as i64);

    let italic_offset = if text.attrs.italic {
        kiround(font_size.y as f64 * kicad_font::ITALIC_TILT)
    } else {
        0
    };

    match text.attrs.halign {
        GrTextHAlign::Left => {
            if text.attrs.mirrored {
                bbox.set_x(bbox.get_x() - (bbox.get_width() as i32 - italic_offset));
            }
        }
        GrTextHAlign::Center => {
            bbox.set_x(bbox.get_x() - (bbox.get_width() as i32 - italic_offset) / 2);
        }
        GrTextHAlign::Right => {
            if !text.attrs.mirrored {
                bbox.set_x(bbox.get_x() - (bbox.get_width() as i32 - italic_offset));
            }
        }
        GrTextHAlign::Indeterminate => {}
    }

    match text.attrs.valign {
        GrTextVAlign::Top => {
            bbox.offset(Vector2I::new(0, -fudge_factor));
        }
        GrTextVAlign::Center => {
            bbox.set_y(bbox.get_y() - bbox.get_height() as i32 / 2);
        }
        GrTextVAlign::Bottom => {
            bbox.set_y(bbox.get_y() - bbox.get_height() as i32);
            bbox.offset(Vector2I::new(0, fudge_factor));
        }
        GrTextVAlign::Indeterminate => {}
    }

    bbox.normalize();
    bbox
}

/// `segPolyIntersection` (`pcb_dimension.cpp:65`).
fn seg_poly_intersection(poly: &ShapePolySet, seg: &Seg, from_start: bool) -> Option<Vector2I> {
    let start = if from_start { seg.a } else { seg.b };
    let mut endpoint = if from_start { seg.b } else { seg.a };

    if poly.contains(start, -1, 0, false) {
        return None;
    }

    let mut it = poly.iterate_segments_with_holes();

    while let Some((pseg, _idx)) = it.next_seg() {
        if let Some(intersection) = pseg.intersect(seg, false, false) {
            if (intersection - start).squared_euclidean_norm()
                < (endpoint - start).squared_euclidean_norm()
            {
                endpoint = intersection;
            }
        }
    }

    if start == endpoint {
        return None;
    }

    Some(endpoint)
}

/// `segCircleIntersection` (`pcb_dimension.cpp:91`).
fn seg_circle_intersection(circle: &Circle, seg: &Seg, from_start: bool) -> Option<Vector2I> {
    let start = if from_start { seg.a } else { seg.b };
    let mut endpoint = if from_start { seg.b } else { seg.a };

    if circle.contains(start) {
        return None;
    }

    for intersection in circle.intersect_seg(seg) {
        if (intersection - start).squared_euclidean_norm()
            < (endpoint - start).squared_euclidean_norm()
        {
            endpoint = intersection;
        }
    }

    if start == endpoint {
        return None;
    }

    Some(endpoint)
}

/// `CollectKnockedOutSegments` (`pcb_dimension.cpp:119`).
fn collect_knocked_out_segments(poly: &ShapePolySet, seg: Seg, shapes: &mut Vec<DimShape>) {
    let endpoint_a = seg_poly_intersection(poly, &seg, true);
    let endpoint_b = seg_poly_intersection(poly, &seg, false);

    if let Some(a) = endpoint_a {
        shapes.push(DimShape::Segment(Seg::new(seg.a, a)));
    }

    if let Some(b) = endpoint_b {
        let mut can_add = true;

        if let Some(a) = endpoint_a {
            if (b == seg.a && a == seg.b) || (a == b && seg.a == seg.b) {
                can_add = false;
            }
        }

        if can_add {
            shapes.push(DimShape::Segment(Seg::new(b, seg.b)));
        }
    }

    let contains_a = poly.contains(seg.a, -1, 0, false);
    let contains_b = poly.contains(seg.b, -1, 0, false);

    if !contains_a && !contains_b && endpoint_a.is_none() && endpoint_b.is_none() {
        shapes.push(DimShape::Segment(seg));
    }
}

/// `PCB_DIMENSION_BASE::drawAnArrow` (`pcb_dimension.cpp:357`).
fn draw_an_arrow(
    shapes: &mut Vec<DimShape>,
    start_point: Vector2I,
    angle: EdaAngle,
    length: i32,
    arrow_length: i32,
) {
    if length != 0 {
        let mut tail_end = Vector2I::new(length, 0);
        rotate_point(&mut tail_end, -angle);
        shapes.push(DimShape::Segment(Seg::new(start_point, start_point + tail_end)));
    }

    let mut arrow_end_pos = Vector2I::new(arrow_length, 0);
    let mut arrow_end_neg = Vector2I::new(arrow_length, 0);

    rotate_point(&mut arrow_end_pos, -angle + arrow_angle());
    rotate_point(&mut arrow_end_neg, -angle - arrow_angle());

    shapes.push(DimShape::Segment(Seg::new(start_point, start_point + arrow_end_pos)));
    shapes.push(DimShape::Segment(Seg::new(start_point, start_point + arrow_end_neg)));
}

/// Build the text-collision polygon used by the `updateGeometry`
/// implementations.
fn dim_text_poly_box(dim: &PcbDimensionBase, dx: i32, dy: i32) -> ShapePolySet {
    let mut text_box = eda_text_get_text_box(&dim.text.text, None);
    text_box.inflate_xy(dx, dy);

    let mut poly_box = ShapePolySet::new();
    poly_box.new_outline();
    poly_box.append(text_box.get_origin());
    poly_box.append(Vector2I::new(text_box.get_origin().x, text_box.get_end().y));
    poly_box.append(text_box.get_end());
    poly_box.append(Vector2I::new(text_box.get_end().x, text_box.get_origin().y));
    poly_box.rotate(dim.text.text.attrs.angle, text_box.get_center());

    poly_box
}

fn sign_i(v: i32) -> i32 {
    match v.cmp(&0) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// `PCB_DIM_ALIGNED::updateGeometry` (`pcb_dimension.cpp:951`), shapes only.
pub fn dim_aligned_shapes(d: &PcbDimAligned) -> Vec<DimShape> {
    let mut shapes = Vec::new();
    let dim = &d.dim;
    let dimension = dim.end - dim.start;

    let extension = if d.height > 0 {
        Vector2I::new(-dimension.y, dimension.x)
    } else {
        Vector2I::new(dimension.y, -dimension.x)
    };

    // Add extension lines
    let extension_height = d.height.abs() - dim.extension_offset + d.extension_height;

    let mut ext_start = dim.start;
    ext_start += extension.resize(dim.extension_offset);
    shapes.push(DimShape::Segment(Seg::new(
        ext_start,
        ext_start + extension.resize(extension_height),
    )));

    let mut ext_start = dim.end;
    ext_start += extension.resize(dim.extension_offset);
    shapes.push(DimShape::Segment(Seg::new(
        ext_start,
        ext_start + extension.resize(extension_height),
    )));

    // Add crossbar
    let cross_bar_distance = extension.resize(d.height) * sign_i(d.height);
    let cross_bar_start = dim.start + cross_bar_distance;
    let cross_bar_end = dim.end + cross_bar_distance;

    let poly_box = dim_text_poly_box(
        dim,
        dim.text.text.attrs.size.x / 2,
        -dim.text.text.get_effective_text_pen_width(0),
    );

    let crossbar = Seg::new(cross_bar_start, cross_bar_end);
    collect_knocked_out_segments(&poly_box, crossbar, &mut shapes);

    let dim_angle = EdaAngle::from_vector(dimension);

    if dim.arrow_direction == DimArrowDirection::Inward {
        draw_an_arrow(
            &mut shapes,
            cross_bar_start,
            dim_angle + ANGLE_180,
            dim.arrow_length * INWARD_ARROW_LENGTH_TO_HEAD_RATIO,
            dim.arrow_length,
        );
        draw_an_arrow(
            &mut shapes,
            cross_bar_end,
            dim_angle,
            dim.arrow_length * INWARD_ARROW_LENGTH_TO_HEAD_RATIO,
            dim.arrow_length,
        );
    } else {
        draw_an_arrow(&mut shapes, cross_bar_start, dim_angle, 0, dim.arrow_length);
        draw_an_arrow(&mut shapes, cross_bar_end, dim_angle + ANGLE_180, 0, dim.arrow_length);
    }

    shapes
}

/// `PCB_DIM_ORTHOGONAL::updateGeometry` (`pcb_dimension.cpp:1182`).
pub fn dim_orthogonal_shapes(d: &PcbDimOrthogonal) -> Vec<DimShape> {
    let mut shapes = Vec::new();
    let dim = &d.aligned.dim;
    let height = d.aligned.height;

    let mut extension = if d.orientation == OrthogonalDir::Horizontal {
        Vector2I::new(0, height)
    } else {
        Vector2I::new(height, 0)
    };

    // Add first extension line
    let mut extension_height = height.abs() - dim.extension_offset + d.aligned.extension_height;

    let mut ext_start = dim.start;
    ext_start += extension.resize(dim.extension_offset);
    shapes.push(DimShape::Segment(Seg::new(
        ext_start,
        ext_start + extension.resize(extension_height),
    )));

    // Add crossbar
    let cross_bar_distance = extension.resize(height) * sign_i(height);
    let cross_bar_start = dim.start + cross_bar_distance;
    let cross_bar_end = if d.orientation == OrthogonalDir::Horizontal {
        Vector2I::new(dim.end.x, cross_bar_start.y)
    } else {
        Vector2I::new(cross_bar_start.x, dim.end.y)
    };

    // Add second extension line (m_end to crossbar end)
    extension = if d.orientation == OrthogonalDir::Horizontal {
        Vector2I::new(0, dim.end.y - cross_bar_end.y)
    } else {
        Vector2I::new(dim.end.x - cross_bar_end.x, 0)
    };

    extension_height =
        (extension.euclidean_norm() as i64) as i32 - dim.extension_offset + d.aligned.extension_height;

    let mut ext_start = cross_bar_end;
    ext_start -= extension.resize(d.aligned.extension_height);
    shapes.push(DimShape::Segment(Seg::new(
        ext_start,
        ext_start + extension.resize(extension_height),
    )));

    let poly_box = dim_text_poly_box(
        dim,
        dim.text.text.attrs.size.x / 2,
        dim.text.text.get_effective_text_pen_width(0),
    );

    let crossbar = Seg::new(cross_bar_start, cross_bar_end);
    collect_knocked_out_segments(&poly_box, crossbar, &mut shapes);

    let cross_bar_angle = EdaAngle::from_vector(cross_bar_end - cross_bar_start);

    if dim.arrow_direction == DimArrowDirection::Inward {
        draw_an_arrow(
            &mut shapes,
            cross_bar_start,
            cross_bar_angle + ANGLE_180,
            dim.arrow_length * INWARD_ARROW_LENGTH_TO_HEAD_RATIO,
            dim.arrow_length,
        );
        draw_an_arrow(
            &mut shapes,
            cross_bar_end,
            cross_bar_angle,
            dim.arrow_length * INWARD_ARROW_LENGTH_TO_HEAD_RATIO,
            dim.arrow_length,
        );
    } else {
        draw_an_arrow(&mut shapes, cross_bar_start, cross_bar_angle, 0, dim.arrow_length);
        draw_an_arrow(&mut shapes, cross_bar_end, cross_bar_angle + ANGLE_180, 0, dim.arrow_length);
    }

    shapes
}

/// `PCB_DIM_RADIAL::updateGeometry` (`pcb_dimension.cpp:1661`).
pub fn dim_radial_shapes(d: &PcbDimRadial) -> Vec<DimShape> {
    let mut shapes = Vec::new();
    let dim = &d.dim;

    let center = dim.start;
    let mut center_arm = Vector2I::new(0, dim.arrow_length);

    shapes.push(DimShape::Segment(Seg::new(center - center_arm, center + center_arm)));

    rotate_point(&mut center_arm, -ANGLE_90);

    shapes.push(DimShape::Segment(Seg::new(center - center_arm, center + center_arm)));

    let poly_box = dim_text_poly_box(
        dim,
        dim.text.text.attrs.size.x / 2,
        dim.text.text.get_effective_text_pen_width(0),
    );

    let mut radial = dim.end - dim.start;
    radial = radial.resize(d.leader_length);

    let arrow_seg = Seg::new(dim.end, dim.end + radial);
    let text_seg = Seg::new(arrow_seg.b, dim.text.text.pos);

    collect_knocked_out_segments(&poly_box, arrow_seg, &mut shapes);
    collect_knocked_out_segments(&poly_box, text_seg, &mut shapes);

    draw_an_arrow(&mut shapes, dim.end, EdaAngle::from_vector(radial), 0, dim.arrow_length);

    shapes
}

/// `PCB_DIM_LEADER::updateGeometry` (`pcb_dimension.cpp:1446`).
pub fn dim_leader_shapes(d: &PcbDimLeader) -> Vec<DimShape> {
    let mut shapes = Vec::new();
    let dim = &d.dim;

    let mut text_box = eda_text_get_text_box(&dim.text.text, None);
    text_box.inflate_xy(
        dim.text.text.attrs.size.x / 2,
        dim.text.text.get_effective_text_pen_width(0) * 2,
    );

    let mut poly_box = ShapePolySet::new();
    poly_box.new_outline();
    poly_box.append(text_box.get_origin());
    poly_box.append(Vector2I::new(text_box.get_origin().x, text_box.get_end().y));
    poly_box.append(text_box.get_end());
    poly_box.append(Vector2I::new(text_box.get_end().x, text_box.get_origin().y));
    poly_box.rotate(dim.text.text.attrs.angle, text_box.get_center());

    let first_line = dim.end - dim.start;
    let mut start = dim.start;
    start += first_line.resize(dim.extension_offset);

    let arrow_seg = Seg::new(dim.start, dim.end);
    let text_seg = Seg::new(dim.end, dim.text.text.pos);

    let (mut arrow_seg_end, text_seg_end);

    if d.text_border == DimTextBorder::Circle {
        let pen_width = dim.text.text.get_effective_text_pen_width(0) as f64 / 2.0;
        let radius = (text_box.get_width() as f64 / 2.0) - pen_width;
        let circle = Circle::new(text_box.get_center(), radius as i32);

        arrow_seg_end = seg_circle_intersection(&circle, &arrow_seg, true);
        text_seg_end = seg_circle_intersection(&circle, &text_seg, true);
    } else {
        arrow_seg_end = seg_poly_intersection(&poly_box, &arrow_seg, true);
        text_seg_end = seg_poly_intersection(&poly_box, &text_seg, true);
    }

    if arrow_seg_end.is_none() {
        arrow_seg_end = Some(dim.end);
    }

    let arrow_seg_end_pt = arrow_seg_end.unwrap_or(dim.end);

    shapes.push(DimShape::Segment(Seg::new(start, arrow_seg_end_pt)));

    draw_an_arrow(&mut shapes, start, EdaAngle::from_vector(first_line), 0, dim.arrow_length);

    if !dim.text.text.text.is_empty() {
        match d.text_border {
            DimTextBorder::Rectangle => {
                let mut it = poly_box.iterate_segments_with_holes();
                while let Some((seg, _)) = it.next_seg() {
                    shapes.push(DimShape::Segment(seg));
                }
            }
            DimTextBorder::Circle => {
                let pen_width = dim.text.text.get_effective_text_pen_width(0) as f64 / 2.0;
                let radius = (text_box.get_width() as f64 / 2.0) - pen_width;
                shapes.push(DimShape::Circle(text_box.get_center(), radius as i32));
            }
            _ => {}
        }
    }

    if let Some(text_seg_end) = text_seg_end {
        if arrow_seg_end_pt == dim.end {
            shapes.push(DimShape::Segment(Seg::new(dim.end, text_seg_end)));
        }
    }

    shapes
}

/// `PCB_DIM_CENTER::updateGeometry` (`pcb_dimension.cpp:1830`).
pub fn dim_center_shapes(d: &PcbDimCenter) -> Vec<DimShape> {
    let mut shapes = Vec::new();
    let dim = &d.dim;

    let center = dim.start;
    let mut arm = dim.end - dim.start;

    shapes.push(DimShape::Segment(Seg::new(center - arm, center + arm)));

    rotate_point(&mut arm, -ANGLE_90);

    shapes.push(DimShape::Segment(Seg::new(center - arm, center + arm)));

    shapes
}
