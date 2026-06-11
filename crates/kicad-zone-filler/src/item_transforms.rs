//! `<ITEM>::TransformShapeToPolygon` / `TransformTextToPolySet` and the
//! bounding boxes used by the zone filler's knockout machinery.
//!
//! Ported from (KiCad master, per-item sources):
//! * `pcbnew/pad.cpp` — `PAD::TransformShapeToPolygon` (`:2613`),
//!   `PAD::TransformHoleToPolygon` (`:2596`),
//!   `PAD::MergePrimitivesAsPolygon` (`:3279`),
//!   `PAD::BuildEffectivePolygon` (`:1302`).
//! * `pcbnew/pcb_track.cpp` — `PCB_TRACK::TransformShapeToPolygon` (`:2838`).
//! * `pcbnew/pcb_text.cpp` — `PCB_TEXT::TransformTextToPolySet` (`:615`),
//!   `PCB_TEXT::TransformShapeToPolygon` (`:679`), `buildBoundingHull`
//!   (`:587`), `GetBoundingBox` (`:395`), `GetDrawRotation` (`:204`).
//! * `common/eda_text.cpp` — `EDA_TEXT::GetTextBox` (`:775`).
//! * `common/font/font.cpp` — `FONT::Draw` / `drawSingleLineText`.
//! * `common/callback_gal.cpp` — `CALLBACK_GAL::DrawGlyph` (stroke glyphs).
//! * `common/eda_shape.cpp` — `EDA_SHAPE::TransformShapeToPolygon` (`:2936`),
//!   `getBoundingBox` (`:1541`), `computeArcBBox`, `GetRectCorners`.
//! * `pcbnew/pcb_textbox.cpp` — `PCB_TEXTBOX::TransformShapeToPolygon`
//!   (`:716`).
//! * `pcbnew/pcb_table.cpp` — `PCB_TABLE::TransformShapeToPolygon` (`:572`),
//!   `GetBoundingBox` (`:459`).
//! * `pcbnew/pcb_target.cpp` — `PCB_TARGET::TransformShapeToPolygon`
//!   (`:164`), `GetBoundingBox` (`:107`).
//! * `pcbnew/pcb_dimension.cpp` — `PCB_DIMENSION_BASE::TransformShapeToPolygon`
//!   (`:818`), `GetBoundingBox` (`:766`), the `updateGeometry`
//!   implementations of all five dimension types, `segPolyIntersection`,
//!   `segCircleIntersection`, `CollectKnockedOutSegments` and `drawAnArrow`.
//!
//! NOTE(kicad parity): text-variable expansion (`${VAR}`) is not performed —
//! the raw stored text is rendered (`GetShownText` resolver needs
//! board/footprint context that these free functions do not carry).  Texts
//! using an outline (TTF) font are rendered with the stroke font.

use kicad_core::math_util::kiround;
use kicad_eda::eda_shape::{EdaShape, FillT, ShapeT};
use kicad_eda::eda_text::EdaText;
use kicad_font::font::{text_style, Font, TextStyleFlags};
use kicad_font::font_metrics::FontMetrics;
use kicad_font::glyph::Glyph;
use kicad_font::gr_text::get_knockout_text_margin;
use kicad_font::stroke_font::StrokeFont;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_math::box2::Box2I;
use kicad_math::circle::Circle;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0, ANGLE_180, ANGLE_270, ANGLE_90};
use kicad_math::seg::Seg;
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::trigo::{rotate_point, rotate_point_about};
use kicad_math::vector2d::{Vector2D, Vector2I};
use kicad_pcb::board::BoardDrawingItem;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::PadShape;
use kicad_pcb::pcb_dimension::{
    arrow_angle, OrthogonalDir, PcbDimAligned, PcbDimCenter, PcbDimLeader, PcbDimOrthogonal,
    PcbDimRadial, PcbDimensionBase,
};
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::pcb_table::PcbTable;
use kicad_pcb::pcb_target::PcbTarget;
use kicad_pcb::pcb_text::PcbText;
use kicad_pcb::pcb_textbox::PcbTextbox;
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia};

use crate::board_outline::bezier;
use crate::convert_shapes::{
    transform_arc_to_polygon, transform_circle_to_polygon, transform_oval_to_polygon,
    transform_ring_to_polygon, transform_round_chamfered_rect_to_polygon,
    transform_trapezoid_to_polygon, ErrorLoc,
};

// ---------------------------------------------------------------------------
// Pads
// ---------------------------------------------------------------------------

/// Minimal segment count to approximate a circle for polygonal pad shapes
/// (`pad.cpp:2622`).
const PAD_MIN_SEG_PER_CIRCLE_COUNT: i32 = 16;

/// `PAD::ShapePos( aLayer )`: pad position adjusted by the per-layer shape
/// offset rotated into board coordinates.
fn pad_shape_pos(pad: &Pad, layer: PcbLayerId) -> Vector2I {
    let offset = pad.padstack.copper_layer(layer).shape.offset;

    if offset.x == 0 && offset.y == 0 {
        return pad.pos;
    }

    let mut loc_offset = offset;
    rotate_point(&mut loc_offset, pad.padstack.orientation);
    pad.pos + loc_offset
}

/// `PADSTACK::RoundRectRadius` via `PAD::GetRoundRectCornerRadius`.
fn pad_round_rect_corner_radius(pad: &Pad, layer: PcbLayerId) -> i32 {
    let size = pad.padstack.size(layer);
    let ratio = pad.padstack.copper_layer(layer).shape.round_rect_radius_ratio;
    kiround(size.x.min(size.y) as f64 * ratio)
}

/// `PAD::MergePrimitivesAsPolygon( aLayer, aMergedPolygon, aErrorLoc )`
/// (`pad.cpp:3279`).
fn pad_merge_primitives_as_polygon(
    pad: &Pad,
    layer: PcbLayerId,
    merged: &mut ShapePolySet,
    error_loc: ErrorLoc,
    max_error: i32,
) {
    merged.remove_all_contours();

    // Add the anchor pad shape; the anchor pad is always at 0,0.
    let pad_size = pad.padstack.size(layer);

    match pad.padstack.copper_layer(layer).shape.anchor_shape {
        PadShape::Rectangle => {
            let oi = merged.new_outline();
            let _ = oi;
            merged.append(Vector2I::new(-pad_size.x / 2, -pad_size.y / 2));
            merged.append(Vector2I::new(pad_size.x / 2, -pad_size.y / 2));
            merged.append(Vector2I::new(pad_size.x / 2, pad_size.y / 2));
            merged.append(Vector2I::new(-pad_size.x / 2, pad_size.y / 2));
        }
        _ => {
            transform_circle_to_polygon(
                merged,
                Vector2I::new(0, 0),
                pad_size.x / 2,
                max_error,
                error_loc,
                0,
            );
        }
    }

    let mut polyset = ShapePolySet::new();

    for primitive in &pad.padstack.copper_layer(layer).custom_shapes {
        if !primitive.shape.proxy_item {
            eda_shape_transform_shape_to_polygon(
                &primitive.shape,
                &mut polyset,
                0,
                max_error,
                error_loc,
                false,
                false,
            );
        }
    }

    polyset.simplify();

    // Merge all polygons with the initial pad anchor shape
    if polyset.outline_count() > 0 {
        merged.boolean_add(&polyset);
        merged.fracture(true);
    }
}

/// `PAD::TransformShapeToPolygon( aBuffer, aLayer, aClearance, aMaxError,
/// aErrorLoc, ignoreLineWidth=false )` (`pad.cpp:2613`).
pub fn pad_transform_shape_to_polygon(
    pad: &Pad,
    layer: PcbLayerId,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    let size = pad.padstack.size(layer);
    let dx = size.x / 2;
    let dy = size.y / 2;

    let pad_shape_pos = pad_shape_pos(pad, layer);
    let orientation = pad.padstack.orientation;
    let shape = pad.padstack.shape(layer);

    match shape {
        PadShape::Circle | PadShape::Oval => {
            // Note: dx == dy is not guaranteed for circle pads in legacy boards
            if dx == dy || shape == PadShape::Circle {
                transform_circle_to_polygon(
                    buffer,
                    pad_shape_pos,
                    dx + clearance,
                    max_error,
                    error_loc,
                    PAD_MIN_SEG_PER_CIRCLE_COUNT,
                );
            } else {
                let half_width = dx.min(dy);
                let mut delta = Vector2I::new(dx - half_width, dy - half_width);
                rotate_point(&mut delta, orientation);

                transform_oval_to_polygon(
                    buffer,
                    pad_shape_pos - delta,
                    pad_shape_pos + delta,
                    (half_width + clearance) * 2,
                    max_error,
                    error_loc,
                    PAD_MIN_SEG_PER_CIRCLE_COUNT,
                );
            }
        }
        PadShape::Trapezoid | PadShape::Rectangle => {
            let trap_delta = pad.padstack.copper_layer(layer).shape.trapezoid_delta_size;
            let ddx = if shape == PadShape::Trapezoid { trap_delta.x / 2 } else { 0 };
            let ddy = if shape == PadShape::Trapezoid { trap_delta.y / 2 } else { 0 };

            let mut outline = ShapePolySet::new();
            transform_trapezoid_to_polygon(
                &mut outline,
                pad_shape_pos,
                size,
                orientation,
                ddx,
                ddy,
                clearance,
                max_error,
                error_loc,
            );
            buffer.append_set(&outline);
        }
        PadShape::ChamferedRect | PadShape::Roundrect => {
            let do_chamfer = shape == PadShape::ChamferedRect;
            let props = &pad.padstack.copper_layer(layer).shape;

            let mut outline = ShapePolySet::new();
            transform_round_chamfered_rect_to_polygon(
                &mut outline,
                pad_shape_pos,
                size,
                orientation,
                pad_round_rect_corner_radius(pad, layer),
                if do_chamfer { props.chamfered_rect_ratio } else { 0.0 },
                if do_chamfer { props.chamfered_rect_positions } else { 0 },
                clearance,
                max_error,
                error_loc,
            );
            buffer.append_set(&outline);
        }
        PadShape::Custom => {
            let mut outline = ShapePolySet::new();
            pad_merge_primitives_as_polygon(pad, layer, &mut outline, error_loc, max_error);
            outline.rotate(orientation, Vector2I::new(0, 0));
            outline.move_by(pad_shape_pos);

            let mut clearance = clearance;

            if clearance > 0 || error_loc == ErrorLoc::Outside {
                if error_loc == ErrorLoc::Outside {
                    clearance += max_error;
                }

                outline.inflate(clearance, CornerStrategy::RoundAllCorners, max_error, false);
                outline.fracture(true);
            } else if clearance < 0 {
                // Negative clearances are primarily for drawing solder paste
                // layers; aClearance is negative so this is actually a deflate.
                outline.inflate(clearance, CornerStrategy::AllowAcuteCorners, max_error, false);
                outline.fracture(true);
            }

            buffer.append_set(&outline);
        }
    }
}

/// `PAD::TransformHoleToPolygon( aBuffer, aClearance, aError, aErrorLoc )`
/// (`pad.cpp:2596`).
pub fn pad_transform_hole_to_polygon(
    pad: &Pad,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) -> bool {
    let drill_size = pad.padstack.drill.size;

    if drill_size.x == 0 || drill_size.y == 0 {
        return false;
    }

    let slot = kicad_drc::board_adapter::pad_hole_shape(pad);

    transform_oval_to_polygon(
        buffer,
        slot.get_seg().a,
        slot.get_seg().b,
        slot.get_width() + clearance * 2,
        max_error,
        error_loc,
        0,
    );

    true
}

/// `PAD::GetEffectivePolygon( aLayer, aErrorLoc )` (`pad.cpp:1280` /
/// `BuildEffectivePolygon` `:1302`): the pad shape polygon with zero
/// clearance.
pub fn pad_effective_polygon(
    pad: &Pad,
    layer: PcbLayerId,
    error_loc: ErrorLoc,
    max_error: i32,
) -> ShapePolySet {
    let mut poly = ShapePolySet::new();
    pad_transform_shape_to_polygon(pad, layer, &mut poly, 0, max_error, error_loc);
    poly
}

// ---------------------------------------------------------------------------
// Tracks / arcs / vias
// ---------------------------------------------------------------------------

/// `PCB_TRACK::TransformShapeToPolygon` (`pcb_track.cpp:2838`), `PCB_VIA_T`
/// branch.
pub fn via_transform_shape_to_polygon(
    via: &PcbVia,
    layer: PcbLayerId,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    let radius = via.width(layer) / 2 + clearance;
    transform_circle_to_polygon(buffer, via.track.start, radius, max_error, error_loc, 0);
}

/// `PCB_TRACK::TransformShapeToPolygon` (`pcb_track.cpp:2838`), default
/// (track segment) branch.  Copper layers only (no solder-mask expansion).
pub fn track_transform_shape_to_polygon(
    track: &PcbTrack,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    let width = track.width + 2 * clearance;
    transform_oval_to_polygon(buffer, track.start, track.end, width, max_error, error_loc, 0);
}

/// `PCB_TRACK::TransformShapeToPolygon` (`pcb_track.cpp:2838`), `PCB_ARC_T`
/// branch.  Copper layers only (no solder-mask expansion).
pub fn arc_transform_shape_to_polygon(
    arc: &PcbArc,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    let width = arc.track.width + 2 * clearance;
    transform_arc_to_polygon(
        buffer,
        arc.track.start,
        arc.mid,
        arc.track.end,
        width,
        max_error,
        error_loc,
    );
}

// ---------------------------------------------------------------------------
// Text: stroke-font rendering (FONT::Draw via CALLBACK_GAL)
// ---------------------------------------------------------------------------

/// `EDA_TEXT::GetShownText( true )`.
///
/// NOTE(kicad parity): no `${VAR}` expansion (needs board/footprint context).
fn shown_text(text: &EdaText) -> String {
    text.text.clone()
}

/// `FONT::Draw( CALLBACK_GAL, aText, aPosition, aAttrs, aFontMetrics )` with a
/// stroke callback (`font.cpp` + `callback_gal.cpp`): renders every stroke
/// segment of the laid-out text through `stroke_cb`.
///
/// Glyph stroke points are `double`; the C++ converts them to `VECTOR2I` by
/// `static_cast` truncation, mirrored here with `as i32`.
fn font_draw_strokes(
    text: &str,
    position: Vector2I,
    attrs: &TextAttributes,
    metrics: &FontMetrics,
    stroke_cb: &mut dyn FnMut(Vector2I, Vector2I),
) {
    if text.is_empty() {
        return;
    }

    let Some(font) = StrokeFont::load_font("") else {
        return;
    };

    let line_positions = font.get_line_positions(text, position, attrs, metrics);

    let mut style: TextStyleFlags = 0;

    if attrs.italic {
        style |= text_style::ITALIC;
    }

    if attrs.underlined {
        style |= text_style::UNDERLINE;
    }

    for (i, line) in line_positions.lines.iter().enumerate() {
        // FONT::drawSingleLineText
        let mut glyphs: Vec<Glyph> = Vec::new();

        font.draw_markup(
            None,
            Some(&mut glyphs),
            line,
            line_positions.positions[i],
            attrs.size,
            attrs.angle,
            attrs.mirrored,
            position,
            style,
            metrics,
        );

        // CALLBACK_GAL::DrawGlyph for stroke glyphs.
        for glyph in &glyphs {
            if let Glyph::Stroke(stroke_glyph) = glyph {
                for point_list in stroke_glyph.strokes() {
                    for w in point_list.windows(2) {
                        stroke_cb(vector2d_to_i(w[0]), vector2d_to_i(w[1]));
                    }
                }
            }
        }
    }
}

/// `VECTOR2I( VECTOR2D )`: `static_cast<int>` with clamping (vector2d.h:96).
fn vector2d_to_i(p: Vector2D) -> Vector2I {
    let min = i32::MIN as f64;
    let max = i32::MAX as f64;
    Vector2I::new(p.x.clamp(min, max) as i32, p.y.clamp(min, max) as i32)
}

/// `PCB_TEXT::GetDrawRotation` (`pcb_text.cpp:204`).
///
/// NOTE(kicad parity): the C++ applies keep-upright only for footprint texts
/// (`GetParentFootprint()`); board texts never have the flag set, so testing
/// the flag alone is equivalent for parsed boards.
fn text_draw_rotation(text: &PcbText) -> EdaAngle {
    let mut rotation = text.text.attrs.angle;

    if text.text.attrs.keep_upright {
        // Keep angle between ]-90..90] deg
        while rotation > ANGLE_90 {
            rotation -= ANGLE_180;
        }

        while rotation <= -ANGLE_90 {
            rotation += ANGLE_180;
        }
    } else {
        rotation = rotation.normalize();
    }

    rotation
}

/// `EDA_TEXT::GetTextBox( nullptr, aLine = -1 )` (`eda_text.cpp:775`).
fn eda_text_get_text_box(text: &EdaText) -> Box2I {
    let draw_pos = text.pos;

    let mut bbox = Box2I::default();
    let mut shown = shown_text(text);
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

    // Creates bounding box (rectangle) for horizontal, left and top justified
    // text. The bounding box will be moved later according to the actual text
    // options.
    let mut textsize = extents;
    let pos = draw_pos;
    let fudge_factor = kiround(extents.y as f64 * 0.17);

    // (stroke font)
    textsize.y += fudge_factor;

    if shown.contains("~{") {
        overbar_offset = extents.y / 6;
    }

    bbox.set_origin(pos);

    // for multiline texts and aLine < 0, merge all rectangles
    if text.attrs.multiline && strings.len() > 1 {
        for line in strings.iter().skip(1) {
            extents =
                font.string_boundary_limits(line, font_size, thickness, bold, italic, metrics);
            textsize.x = textsize.x.max(extents.x);
        }

        // interline spacing is only *between* lines, so total height is the
        // height of the first line plus the interline distance (with
        // interline spacing) for all subsequent lines.
        textsize.y += kiround(
            (strings.len() - 1) as f64 * font.get_interline(font_size.y as f64, metrics),
        );
    }

    textsize.y += overbar_offset;

    bbox.set_size(textsize.x as i64, textsize.y as i64);

    let italic_offset = if text.attrs.italic {
        kiround(font_size.y as f64 * kicad_font::font::ITALIC_TILT)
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

/// `PCB_TEXT::getKnockoutMargin` (`pcb_text.cpp:349`).
fn text_knockout_margin(text: &PcbText) -> i32 {
    get_knockout_text_margin(
        text.text.attrs.size,
        text.text.get_effective_text_pen_width(0),
    )
}

/// `PCB_TEXT::GetBoundingBox` (`pcb_text.cpp:395`).
pub fn text_bounding_box(text: &PcbText) -> Box2I {
    let angle = text_draw_rotation(text);
    let mut rect = eda_text_get_text_box(&text.text);

    if text.item.is_knockout {
        rect.inflate(text_knockout_margin(text));
    }

    if !angle.is_zero() {
        rect = rect.get_bounding_box_rotated(text.text.pos, angle);
    }

    rect
}

/// `PCB_TEXT::buildBoundingHull( aBuffer, aRenderedText, aClearance )`
/// (`pcb_text.cpp:587`).
fn text_build_bounding_hull(
    buffer: &mut ShapePolySet,
    rendered_text: &ShapePolySet,
    clearance: i32,
    draw_pos: Vector2I,
    draw_rotation: EdaAngle,
) {
    let mut poly = rendered_text.clone();

    poly.rotate(-draw_rotation, draw_pos);

    let rect = poly.bbox(clearance);
    let mut corners = [
        Vector2I::new(rect.get_origin().x, rect.get_origin().y),
        Vector2I::new(rect.get_origin().x, rect.get_end().y),
        Vector2I::new(rect.get_end().x, rect.get_end().y),
        Vector2I::new(rect.get_end().x, rect.get_origin().y),
    ];

    // C++ fills corners in the order origin, (right, origin.y), end,
    // (origin.x, bottom) — i.e. clockwise starting at the origin.
    corners[1] = Vector2I::new(rect.get_right(), rect.get_origin().y);
    corners[2] = Vector2I::new(rect.get_right(), rect.get_bottom());
    corners[3] = Vector2I::new(rect.get_origin().x, rect.get_bottom());

    buffer.new_outline();

    for corner in corners.iter_mut() {
        rotate_point_about(corner, draw_pos, draw_rotation);
        buffer.append(*corner);
    }
}

/// Core of `PCB_TEXT::TransformTextToPolySet` (`pcb_text.cpp:615`), with the
/// knockout flag passed explicitly so `ZONE_FILLER::addKnockout`'s
/// `textCopy.SetIsKnockout( false )` trick can be mirrored.
fn text_transform_text_to_polyset_impl(
    text: &PcbText,
    treat_as_knockout: bool,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    buffer: &mut ShapePolySet,
) {
    let pen_width = text.text.get_effective_text_pen_width(0);
    let mut attrs = text.text.attrs.clone();
    let shown = shown_text(&text.text);

    attrs.angle = text_draw_rotation(text);

    let mut text_shape = ShapePolySet::new();

    {
        let mut stroke_cb = |p1: Vector2I, p2: Vector2I| {
            transform_oval_to_polygon(
                &mut text_shape,
                p1,
                p2,
                pen_width,
                max_error,
                error_loc,
                0,
            );
        };

        font_draw_strokes(
            &shown,
            text.text.pos,
            &attrs,
            FontMetrics::default_metrics(),
            &mut stroke_cb,
        );
    }

    text_shape.simplify();

    if treat_as_knockout {
        let mut final_poly = ShapePolySet::new();
        let margin = get_knockout_text_margin(attrs.size, pen_width);

        text_build_bounding_hull(
            &mut final_poly,
            &text_shape,
            margin + clearance,
            text.text.pos,
            attrs.angle,
        );
        final_poly.boolean_subtract(&text_shape);

        buffer.append_set(&final_poly);
    } else {
        let mut clearance = clearance;

        if clearance > 0 || error_loc == ErrorLoc::Outside {
            if error_loc == ErrorLoc::Outside {
                clearance += max_error;
            }

            text_shape.inflate(clearance, CornerStrategy::RoundAllCorners, max_error, false);
        }

        buffer.append_set(&text_shape);
    }
}

/// `PCB_TEXT::TransformTextToPolySet` (`pcb_text.cpp:615`).
pub fn text_transform_text_to_polyset(
    text: &PcbText,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    buffer: &mut ShapePolySet,
) {
    text_transform_text_to_polyset_impl(
        text,
        text.item.is_knockout,
        clearance,
        max_error,
        error_loc,
        buffer,
    );
}

/// `ZONE_FILLER::addKnockout`'s knockout-text special case
/// (`zone_filler.cpp:1636`): a copy of the text with `IsKnockout()` cleared.
pub fn text_transform_text_to_polyset_ignore_knockout(
    text: &PcbText,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    buffer: &mut ShapePolySet,
) {
    text_transform_text_to_polyset_impl(text, false, clearance, max_error, error_loc, buffer);
}

/// `PCB_TEXT::TransformShapeToPolygon` (`pcb_text.cpp:679`): the text's
/// rotated bounding hull.
pub fn text_transform_shape_to_polygon(
    text: &PcbText,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    let mut poly = ShapePolySet::new();

    text_transform_text_to_polyset(text, 0, max_error, error_loc, &mut poly);

    text_build_bounding_hull(
        buffer,
        &poly,
        clearance,
        text.text.pos,
        text_draw_rotation(text),
    );
}

// ---------------------------------------------------------------------------
// EDA_SHAPE / PCB_SHAPE
// ---------------------------------------------------------------------------

/// `EDA_SHAPE::IsSolidFill` (`eda_shape.h:137`).
fn is_solid_fill(es: &EdaShape) -> bool {
    matches!(
        es.fill,
        FillT::FilledShape | FillT::FilledWithColor | FillT::FilledWithBgBodycolor
    )
}

/// `EDA_SHAPE::IsHatchedFill` (`eda_shape.h:144`).
fn is_hatched_fill(es: &EdaShape) -> bool {
    matches!(es.fill, FillT::Hatch | FillT::ReverseHatch | FillT::CrossHatch)
}

/// `EDA_SHAPE::GetRectCorners` (`eda_shape.cpp:2011`).
fn rect_corners(start: Vector2I, end: Vector2I) -> [Vector2I; 4] {
    [
        start,
        Vector2I::new(end.x, start.y),
        end,
        Vector2I::new(start.x, end.y),
    ]
}

/// `EDA_SHAPE::TransformShapeToPolygon( aBuffer, aClearance, aError,
/// aErrorLoc, ignoreLineWidth, includeFill )` (`eda_shape.cpp:2936`).
///
/// NOTE(kicad parity): `ELLIPSE` / `ELLIPSE_ARC` shapes are not produced by
/// the board file parser (they are saved as beziers) and are skipped here.
#[allow(clippy::too_many_arguments)]
pub fn eda_shape_transform_shape_to_polygon(
    es: &EdaShape,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    ignore_line_width: bool,
    include_fill: bool,
) {
    let solid_fill = is_solid_fill(es) || (is_hatched_fill(es) && !include_fill) || es.proxy_item;
    let mut width = if ignore_line_width { 0 } else { es.stroke.width };

    width += 2 * clearance;

    match es.shape {
        ShapeT::Circle => {
            let r = es.get_radius();

            if solid_fill {
                transform_circle_to_polygon(
                    buffer,
                    es.get_center(),
                    r + width / 2,
                    max_error,
                    error_loc,
                    0,
                );
            } else {
                transform_ring_to_polygon(buffer, es.get_center(), r, width, max_error, error_loc);
            }
        }
        ShapeT::Rectangle => {
            if es.corner_radius > 0 {
                let size = Vector2I::new(
                    (es.end.x - es.start.x).abs(),
                    (es.end.y - es.start.y).abs(),
                );
                let bbox = eda_shape_bounding_box_impl(es);
                let position = bbox.get_center();

                if solid_fill {
                    transform_round_chamfered_rect_to_polygon(
                        buffer,
                        position,
                        size,
                        ANGLE_0,
                        es.corner_radius,
                        0.0,
                        0,
                        width / 2,
                        max_error,
                        error_loc,
                    );
                } else {
                    // The C++ strokes the ROUNDRECT outline: four corner arcs
                    // and four straight segments, each as arc/oval polygons.
                    stroke_rounded_rect_outline(es, buffer, width, max_error, error_loc);
                }
            } else {
                let pts = rect_corners(es.start, es.end);

                if solid_fill {
                    buffer.new_outline();

                    for pt in pts {
                        buffer.append(pt);
                    }
                }

                if width > 0 || !solid_fill {
                    // Add in segments
                    transform_oval_to_polygon(buffer, pts[0], pts[1], width, max_error, error_loc, 0);
                    transform_oval_to_polygon(buffer, pts[1], pts[2], width, max_error, error_loc, 0);
                    transform_oval_to_polygon(buffer, pts[2], pts[3], width, max_error, error_loc, 0);
                    transform_oval_to_polygon(buffer, pts[3], pts[0], width, max_error, error_loc, 0);
                }
            }
        }
        ShapeT::Arc => {
            transform_arc_to_polygon(
                buffer,
                es.start,
                es.get_arc_mid(),
                es.end,
                width,
                max_error,
                error_loc,
            );
        }
        ShapeT::Segment => {
            transform_oval_to_polygon(buffer, es.start, es.end, width, max_error, error_loc, 0);
        }
        ShapeT::Poly => {
            // IsPolyShapeValid(): at least 3 points in outline 0.
            if es.poly.outline_count() == 0 || es.poly.outline(0).point_count() < 3 {
                return;
            }

            if solid_fill {
                for ii in 0..es.poly.outline_count() {
                    let poly = es.poly.outline(ii);
                    let mut tmp = ShapePolySet::new();
                    tmp.new_outline();

                    for jj in 0..poly.point_count() {
                        tmp.append(poly.cpoint(jj));
                    }

                    if width > 0 {
                        let mut inflate = width / 2;

                        if error_loc == ErrorLoc::Outside {
                            inflate += max_error;
                        }

                        tmp.inflate(inflate, CornerStrategy::RoundAllCorners, max_error, false);
                    }

                    buffer.append_set(&tmp);
                }
            } else {
                for ii in 0..es.poly.outline_count() {
                    let poly = es.poly.outline(ii);

                    for jj in 0..poly.segment_count() {
                        let seg = poly.csegment(jj);
                        transform_oval_to_polygon(
                            buffer, seg.a, seg.b, width, max_error, error_loc, 0,
                        );
                    }
                }
            }
        }
        ShapeT::Bezier => {
            let poly = bezier::build_bezier_to_segments_points_list(
                es.start,
                es.bezier_c1,
                es.bezier_c2,
                es.end,
                max_error,
            );

            for w in poly.windows(2) {
                transform_oval_to_polygon(buffer, w[0], w[1], width, max_error, error_loc, 0);
            }
        }
        ShapeT::Ellipse | ShapeT::EllipseArc | ShapeT::Undefined => {
            // Unreachable from parsed board files.
        }
    }

    // NOTE(kicad parity): hatched fills with includeFill=true (GetHatching())
    // are never requested by the zone filler (PCB_SHAPE passes false).
}

/// Stroke path of a rounded rectangle (`ROUNDRECT::TransformToPolygon`
/// decomposition in `eda_shape.cpp:2973`): four corner arcs + four edge
/// segments, each polygonized like the C++ does per outline segment/arc.
fn stroke_rounded_rect_outline(
    es: &EdaShape,
    buffer: &mut ShapePolySet,
    width: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    let mut p0 = es.start;
    let mut p1 = es.end;

    if p0.x > p1.x {
        std::mem::swap(&mut p0.x, &mut p1.x);
    }
    if p0.y > p1.y {
        std::mem::swap(&mut p0.y, &mut p1.y);
    }

    let w = p1.x - p0.x;
    let h = p1.y - p0.y;
    let r = es.corner_radius.min(w / 2).min(h / 2);

    // Edge segments
    let segs = [
        Seg::new(Vector2I::new(p0.x + r, p0.y), Vector2I::new(p1.x - r, p0.y)),
        Seg::new(Vector2I::new(p1.x, p0.y + r), Vector2I::new(p1.x, p1.y - r)),
        Seg::new(Vector2I::new(p1.x - r, p1.y), Vector2I::new(p0.x + r, p1.y)),
        Seg::new(Vector2I::new(p0.x, p1.y - r), Vector2I::new(p0.x, p0.y + r)),
    ];

    for seg in segs {
        transform_oval_to_polygon(buffer, seg.a, seg.b, width, max_error, error_loc, 0);
    }

    if r <= 0 {
        return;
    }

    // Corner arcs: (start, mid, end) at each corner.
    let centers = [
        Vector2I::new(p1.x - r, p0.y + r), // top-right
        Vector2I::new(p1.x - r, p1.y - r), // bottom-right
        Vector2I::new(p0.x + r, p1.y - r), // bottom-left
        Vector2I::new(p0.x + r, p0.y + r), // top-left
    ];
    // (start, mid, end) offsets for each 90° corner arc.
    let rf = r as f64 / std::f64::consts::SQRT_2;
    let rd = kiround(rf);
    let arcs = [
        (Vector2I::new(0, -r), Vector2I::new(rd, -rd), Vector2I::new(r, 0)),
        (Vector2I::new(r, 0), Vector2I::new(rd, rd), Vector2I::new(0, r)),
        (Vector2I::new(0, r), Vector2I::new(-rd, rd), Vector2I::new(-r, 0)),
        (Vector2I::new(-r, 0), Vector2I::new(-rd, -rd), Vector2I::new(0, -r)),
    ];

    for (center, (s, m, e)) in centers.iter().zip(arcs.iter()) {
        transform_arc_to_polygon(
            buffer,
            *center + *s,
            *center + *m,
            *center + *e,
            width,
            max_error,
            error_loc,
        );
    }
}

/// `EDA_SHAPE::getBoundingBox` (`eda_shape.cpp:1541`).
fn eda_shape_bounding_box_impl(es: &EdaShape) -> Box2I {
    let mut bbox = Box2I::default();

    match es.shape {
        ShapeT::Rectangle => {
            for pt in rect_corners(es.start, es.end) {
                bbox.merge_point(pt);
            }
        }
        ShapeT::Segment => {
            bbox.set_origin(es.start);
            bbox.set_end(es.end);
        }
        ShapeT::Circle => {
            bbox.set_origin(es.start);
            bbox.inflate(es.get_radius());
        }
        ShapeT::Arc => {
            compute_arc_bbox(es, &mut bbox);
        }
        ShapeT::Poly => {
            if es.poly.outline_count() == 0 {
                // empty
            } else {
                for pt in es.poly.iterate_with_holes() {
                    bbox.merge_point(pt);
                }
            }
        }
        ShapeT::Bezier => {
            // The C++ merges the cached m_bezierPoints; we rebuild them with
            // the default ARC_HIGH_DEF error like the parser does.
            for pt in bezier::build_bezier_to_segments_points_list(
                es.start,
                es.bezier_c1,
                es.bezier_c2,
                es.end,
                ARC_HIGH_DEF,
            ) {
                bbox.merge_point(pt);
            }
        }
        ShapeT::Ellipse | ShapeT::EllipseArc | ShapeT::Undefined => {}
    }

    bbox.inflate(es.stroke.width.max(0) / 2);
    bbox.normalize();

    bbox
}

/// `ARC_HIGH_DEF` (`base_units.h`): 0.005 mm.
const ARC_HIGH_DEF: i32 = 5000;

/// `EDA_SHAPE::computeArcBBox` (`eda_shape.cpp`).
fn compute_arc_bbox(es: &EdaShape, bbox: &mut Box2I) {
    bbox.set_origin(es.start);
    bbox.merge_point(es.end);

    if es.fill != FillT::NoFill {
        bbox.merge_point(es.arc_center);
    }

    let radius = es.get_radius();
    let (t1, t2) = es.calc_arc_angles();
    let t1 = t1.normalize();
    let t2 = t2.normalize();
    let c = es.arc_center;

    if t2 > t1 {
        if t1 < ANGLE_0 && t2 > ANGLE_0 {
            bbox.merge_point(Vector2I::new(c.x + radius, c.y)); // right
        }
        if t1 < ANGLE_90 && t2 > ANGLE_90 {
            bbox.merge_point(Vector2I::new(c.x, c.y + radius)); // down
        }
        if t1 < ANGLE_180 && t2 > ANGLE_180 {
            bbox.merge_point(Vector2I::new(c.x - radius, c.y)); // left
        }
        if t1 < ANGLE_270 && t2 > ANGLE_270 {
            bbox.merge_point(Vector2I::new(c.x, c.y - radius)); // up
        }
    } else {
        if t1 < ANGLE_0 || t2 > ANGLE_0 {
            bbox.merge_point(Vector2I::new(c.x + radius, c.y)); // right
        }
        if t1 < ANGLE_90 || t2 > ANGLE_90 {
            bbox.merge_point(Vector2I::new(c.x, c.y + radius)); // down
        }
        if t1 < ANGLE_180 || t2 > ANGLE_180 {
            bbox.merge_point(Vector2I::new(c.x - radius, c.y)); // left
        }
        if t1 < ANGLE_270 || t2 > ANGLE_270 {
            bbox.merge_point(Vector2I::new(c.x, c.y - radius)); // up
        }
    }
}

/// `PCB_SHAPE::GetBoundingBox` → `EDA_SHAPE::getBoundingBox`.
pub fn shape_bounding_box(shape: &PcbShape) -> Box2I {
    eda_shape_bounding_box_impl(&shape.shape)
}

/// `PCB_SHAPE::TransformShapeToPolygon` (`pcb_shape.cpp:899`): forwards to
/// `EDA_SHAPE::TransformShapeToPolygon` with `includeFill = false`.
#[allow(clippy::too_many_arguments)]
pub fn shape_transform_shape_to_polygon(
    shape: &PcbShape,
    _layer: PcbLayerId,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    ignore_line_width: bool,
) {
    eda_shape_transform_shape_to_polygon(
        &shape.shape,
        buffer,
        clearance,
        max_error,
        error_loc,
        ignore_line_width,
        false,
    );
}

// ---------------------------------------------------------------------------
// PCB_TEXTBOX
// ---------------------------------------------------------------------------

/// `PCB_TEXTBOX::GetBoundingBox` (inherited `PCB_SHAPE::GetBoundingBox`).
pub fn textbox_bounding_box(tb: &PcbTextbox) -> Box2I {
    eda_shape_bounding_box_impl(&tb.shape.shape)
}

/// `PCB_TEXTBOX::TransformShapeToPolygon` (`pcb_textbox.cpp:716`): the
/// textbox is treated as filled even with no background colour.
#[allow(clippy::too_many_arguments)]
pub fn textbox_transform_shape_to_polygon(
    tb: &PcbTextbox,
    _layer: PcbLayerId,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    ignore_line_width: bool,
) {
    // NOTE(kicad parity): the C++ ignores aIgnoreLineWidth here (the border
    // is controlled by m_borderEnabled instead).
    let _ = ignore_line_width;

    let es = &tb.shape.shape;
    let width = es.stroke.width + 2 * clearance;

    if es.shape == ShapeT::Rectangle {
        let pts = rect_corners(es.start, es.end);

        buffer.new_outline();

        for pt in pts {
            buffer.append(pt);
        }

        if tb.border_enabled && width > 0 {
            transform_oval_to_polygon(buffer, pts[0], pts[1], width, max_error, error_loc, 0);
            transform_oval_to_polygon(buffer, pts[1], pts[2], width, max_error, error_loc, 0);
            transform_oval_to_polygon(buffer, pts[2], pts[3], width, max_error, error_loc, 0);
            transform_oval_to_polygon(buffer, pts[3], pts[0], width, max_error, error_loc, 0);
        }
    } else if es.shape == ShapeT::Poly && es.poly.outline_count() > 0 {
        buffer.new_outline();

        let poly = es.poly.outline(0);

        for ii in 0..poly.point_count() {
            buffer.append(poly.cpoint(ii));
        }

        if tb.border_enabled && width > 0 {
            for ii in 0..poly.segment_count() {
                let seg = poly.csegment(ii);
                transform_oval_to_polygon(buffer, seg.a, seg.b, width, max_error, error_loc, 0);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// PCB_TABLE
// ---------------------------------------------------------------------------

/// `PCB_TABLE::GetLayer` — the table's own layer.
pub fn table_layer(table: &PcbTable) -> PcbLayerId {
    table.item.layer
}

/// The table's UUID as a string (for DRC item lookup).
pub fn table_uuid(table: &PcbTable) -> String {
    table.item.uuid.as_string()
}

/// `PCB_TABLE::GetBoundingBox` (`pcb_table.cpp:459`): bbox of the first cell
/// merged with the last.
pub fn table_bounding_box(table: &PcbTable) -> Box2I {
    if table.cells.is_empty() {
        return Box2I::default();
    }

    let mut bbox = textbox_bounding_box(&table.cells[0].textbox);
    bbox.merge(&textbox_bounding_box(&table.cells[table.cells.len() - 1].textbox));
    bbox
}

/// `PCB_TABLE::TransformShapeToPolygon` (`pcb_table.cpp:572`).
#[allow(clippy::too_many_arguments)]
pub fn table_transform_shape_to_polygon(
    table: &PcbTable,
    layer: PcbLayerId,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    ignore_line_width: bool,
) {
    let _ = ignore_line_width;
    let mut gap = clearance;

    if table.stroke_columns || table.stroke_rows {
        gap = gap.max(clearance + table.separators_stroke.width / 2);
    }

    if table.stroke_external || table.stroke_header_separator {
        gap = gap.max(clearance + table.border_stroke.width / 2);
    }

    for cell in &table.cells {
        textbox_transform_shape_to_polygon(
            &cell.textbox,
            layer,
            buffer,
            gap,
            max_error,
            error_loc,
            false,
        );
    }
}

// ---------------------------------------------------------------------------
// PCB_TARGET
// ---------------------------------------------------------------------------

/// `PCB_TARGET::GetBoundingBox` (`pcb_target.cpp:107`).
pub fn target_bounding_box(target: &PcbTarget) -> Box2I {
    Box2I::from_pos_size(
        Vector2I::new(target.pos.x - target.size / 2, target.pos.y - target.size / 2),
        Vector2I::new(target.size, target.size),
    )
}

/// `PCB_TARGET::TransformShapeToPolygon` (`pcb_target.cpp:164`): two crossing
/// segments plus a ring.
#[allow(clippy::too_many_arguments)]
pub fn target_transform_shape_to_polygon(
    target: &PcbTarget,
    _layer: PcbLayerId,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    ignore_line_width: bool,
) {
    let is_x_shape = target.shape != 0;

    let size = kiround(if is_x_shape {
        target.size as f64 / 1.5
    } else {
        target.size as f64 / 2.0
    });
    let radius = kiround(if is_x_shape {
        target.size as f64 / 2.0
    } else {
        target.size as f64 / 3.0
    });

    let width = if ignore_line_width { 0 } else { target.line_width } + 2 * clearance;

    let mut line1 = [Vector2I::new(-size, 0), Vector2I::new(size, 0)];
    let mut line2 = [Vector2I::new(0, -size), Vector2I::new(0, size)];

    if is_x_shape {
        for pt in line1.iter_mut().chain(line2.iter_mut()) {
            rotate_point(pt, EdaAngle::from_degrees(45.0));
        }
    }

    for line in [line1, line2] {
        transform_oval_to_polygon(
            buffer,
            line[0] + target.pos,
            line[1] + target.pos,
            width,
            max_error,
            error_loc,
            0,
        );
    }

    // The circle primitive is an unfilled PCB_SHAPE circle → ring.
    transform_ring_to_polygon(buffer, target.pos, radius, width, max_error, error_loc);
}

// ---------------------------------------------------------------------------
// Dimensions
// ---------------------------------------------------------------------------

/// `INWARD_ARROW_LENGTH_TO_HEAD_RATIO` (`pcb_dimension.cpp:52`).
const INWARD_ARROW_LENGTH_TO_HEAD_RATIO: i32 = 2;

/// A dimension graphic shape (`PCB_DIMENSION_BASE::m_shapes`).
#[derive(Debug, Clone)]
enum DimShape {
    Segment(Seg),
    Circle(Vector2I, i32),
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
            shapes.push(DimShape::Segment(Seg::new(seg.b, b)));
        }
    }

    // If both queries returned nothing, the segment is either entirely inside
    // (knocked out) or entirely outside the polygon.
    if endpoint_a.is_none() && endpoint_b.is_none() && !poly.contains(seg.a, -1, 0, false) {
        shapes.push(DimShape::Segment(seg));
    }
}

/// `PCB_DIMENSION_BASE::drawAnArrow` (`pcb_dimension.cpp:357`).
fn draw_an_arrow(shapes: &mut Vec<DimShape>, start_point: Vector2I, angle: EdaAngle, length: i32, arrow_length: i32) {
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
/// implementations: the text box inflated by `(dx, dy)` and rotated by the
/// text angle about its centre.
fn dim_text_poly_box(dim: &PcbDimensionBase, dx: i32, dy: i32) -> ShapePolySet {
    let mut text_box = eda_text_get_text_box(&dim.text.text);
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

/// `sign()` as used by the dimension code.
fn sign_i(v: i32) -> i32 {
    match v.cmp(&0) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// `PCB_DIM_ALIGNED::updateGeometry` (`pcb_dimension.cpp:951`), shapes only
/// (text repositioning is skipped — the parsed text is already laid out).
fn dim_aligned_shapes(d: &PcbDimAligned) -> Vec<DimShape> {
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

    // BOX2I textBox = GetTextBox().Inflate( GetTextWidth() / 2, -GetEffectiveTextPenWidth() );
    let poly_box = dim_text_poly_box(
        dim,
        dim.text.text.attrs.size.x / 2,
        -dim.text.text.get_effective_text_pen_width(0),
    );

    let crossbar = Seg::new(cross_bar_start, cross_bar_end);
    collect_knocked_out_segments(&poly_box, crossbar, &mut shapes);

    let dim_angle = EdaAngle::from_vector(dimension);

    if dim.arrow_direction == kicad_pcb::pcb_dimension::DimArrowDirection::Inward {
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
fn dim_orthogonal_shapes(d: &PcbDimOrthogonal) -> Vec<DimShape> {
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

    // BOX2I textBox = GetTextBox().Inflate( GetTextWidth() / 2, GetEffectiveTextPenWidth() );
    let poly_box = dim_text_poly_box(
        dim,
        dim.text.text.attrs.size.x / 2,
        dim.text.text.get_effective_text_pen_width(0),
    );

    let crossbar = Seg::new(cross_bar_start, cross_bar_end);
    collect_knocked_out_segments(&poly_box, crossbar, &mut shapes);

    let cross_bar_angle = EdaAngle::from_vector(cross_bar_end - cross_bar_start);

    if dim.arrow_direction == kicad_pcb::pcb_dimension::DimArrowDirection::Inward {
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
fn dim_radial_shapes(d: &PcbDimRadial) -> Vec<DimShape> {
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
fn dim_leader_shapes(d: &PcbDimLeader) -> Vec<DimShape> {
    use kicad_pcb::pcb_dimension::DimTextBorder;

    let mut shapes = Vec::new();
    let dim = &d.dim;

    let mut text_box = eda_text_get_text_box(&dim.text.text);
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
fn dim_center_shapes(d: &PcbDimCenter) -> Vec<DimShape> {
    let mut shapes = Vec::new();
    let dim = &d.dim;

    let center = dim.start;
    let mut arm = dim.end - dim.start;

    shapes.push(DimShape::Segment(Seg::new(center - arm, center + arm)));

    rotate_point(&mut arm, -ANGLE_90);

    shapes.push(DimShape::Segment(Seg::new(center - arm, center + arm)));

    shapes
}

/// `PCB_DIMENSION_BASE::GetBoundingBox` (`pcb_dimension.cpp:766`).
fn dim_bounding_box(dim: &PcbDimensionBase, shapes: &[DimShape]) -> Box2I {
    let bbox = eda_text_get_text_box(&dim.text.text);
    let mut xmin = bbox.get_x();
    let mut xmax = bbox.get_right();
    let mut ymin = bbox.get_y();
    let mut ymax = bbox.get_bottom();

    for shape in shapes {
        let mut shape_box = match shape {
            DimShape::Segment(seg) => {
                let mut b = Box2I::default();
                b.set_origin(seg.a);
                b.set_end(seg.b);
                b.normalize();
                b
            }
            DimShape::Circle(center, radius) => {
                let mut b = Box2I::default();
                b.set_origin(*center);
                b.inflate(*radius);
                b
            }
        };
        shape_box.inflate(dim.line_thickness / 2);

        xmin = xmin.min(shape_box.get_origin().x);
        xmax = xmax.max(shape_box.get_end().x);
        ymin = ymin.min(shape_box.get_origin().y);
        ymax = ymax.max(shape_box.get_end().y);
    }

    let mut bbox = Box2I::default();
    bbox.set_x(xmin);
    bbox.set_y(ymin);
    bbox.set_width((xmax - xmin + 1) as i64);
    bbox.set_height((ymax - ymin + 1) as i64);
    bbox.normalize();

    bbox
}

/// `PCB_DIM_CENTER::GetBoundingBox` (`pcb_dimension.cpp:1782`) — like the
/// base implementation but seeded with the centre point instead of the text.
fn dim_center_bounding_box_impl(d: &PcbDimCenter, shapes: &[DimShape]) -> Box2I {
    let dim = &d.dim;
    let mut xmin = dim.start.x;
    let mut xmax = dim.start.x;
    let mut ymin = dim.start.y;
    let mut ymax = dim.start.y;

    for shape in shapes {
        let mut shape_box = match shape {
            DimShape::Segment(seg) => {
                let mut b = Box2I::default();
                b.set_origin(seg.a);
                b.set_end(seg.b);
                b.normalize();
                b
            }
            DimShape::Circle(center, radius) => {
                let mut b = Box2I::default();
                b.set_origin(*center);
                b.inflate(*radius);
                b
            }
        };
        shape_box.inflate(dim.line_thickness / 2);

        xmin = xmin.min(shape_box.get_origin().x);
        xmax = xmax.max(shape_box.get_end().x);
        ymin = ymin.min(shape_box.get_origin().y);
        ymax = ymax.max(shape_box.get_end().y);
    }

    let mut bbox = Box2I::default();
    bbox.set_x(xmin);
    bbox.set_y(ymin);
    bbox.set_width((xmax - xmin + 1) as i64);
    bbox.set_height((ymax - ymin + 1) as i64);
    bbox.normalize();

    bbox
}

pub fn dim_aligned_layer(d: &PcbDimAligned) -> PcbLayerId {
    d.dim.text.item.layer
}
pub fn dim_aligned_uuid(d: &PcbDimAligned) -> String {
    d.dim.text.item.uuid.as_string()
}
pub fn dim_aligned_bounding_box(d: &PcbDimAligned) -> Box2I {
    dim_bounding_box(&d.dim, &dim_aligned_shapes(d))
}

pub fn dim_orthogonal_layer(d: &PcbDimOrthogonal) -> PcbLayerId {
    d.aligned.dim.text.item.layer
}
pub fn dim_orthogonal_uuid(d: &PcbDimOrthogonal) -> String {
    d.aligned.dim.text.item.uuid.as_string()
}
pub fn dim_orthogonal_bounding_box(d: &PcbDimOrthogonal) -> Box2I {
    dim_bounding_box(&d.aligned.dim, &dim_orthogonal_shapes(d))
}

pub fn dim_radial_layer(d: &PcbDimRadial) -> PcbLayerId {
    d.dim.text.item.layer
}
pub fn dim_radial_uuid(d: &PcbDimRadial) -> String {
    d.dim.text.item.uuid.as_string()
}
pub fn dim_radial_bounding_box(d: &PcbDimRadial) -> Box2I {
    dim_bounding_box(&d.dim, &dim_radial_shapes(d))
}

pub fn dim_leader_layer(d: &PcbDimLeader) -> PcbLayerId {
    d.dim.text.item.layer
}
pub fn dim_leader_uuid(d: &PcbDimLeader) -> String {
    d.dim.text.item.uuid.as_string()
}
pub fn dim_leader_bounding_box(d: &PcbDimLeader) -> Box2I {
    dim_bounding_box(&d.dim, &dim_leader_shapes(d))
}

pub fn dim_center_layer(d: &PcbDimCenter) -> PcbLayerId {
    d.dim.text.item.layer
}
pub fn dim_center_uuid(d: &PcbDimCenter) -> String {
    d.dim.text.item.uuid.as_string()
}
pub fn dim_center_bounding_box(d: &PcbDimCenter) -> Box2I {
    dim_center_bounding_box_impl(d, &dim_center_shapes(d))
}

/// `PCB_DIMENSION_BASE::TransformShapeToPolygon` (`pcb_dimension.cpp:818`)
/// plus the `PCB_TEXT::TransformShapeToPolygon` call that
/// `ZONE_FILLER::addKnockout` performs on dimensions (`zone_filler.cpp:1672`).
pub fn dimension_transform_shape_to_polygon(
    item: &BoardDrawingItem,
    _layer: PcbLayerId,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
) {
    let (dim, shapes): (&PcbDimensionBase, Vec<DimShape>) = match item {
        BoardDrawingItem::DimAligned(d) => (&d.dim, dim_aligned_shapes(d)),
        BoardDrawingItem::DimOrthogonal(d) => (&d.aligned.dim, dim_orthogonal_shapes(d)),
        BoardDrawingItem::DimRadial(d) => (&d.dim, dim_radial_shapes(d)),
        BoardDrawingItem::DimLeader(d) => (&d.dim, dim_leader_shapes(d)),
        BoardDrawingItem::DimCenter(d) => (&d.dim, dim_center_shapes(d)),
        _ => return,
    };

    for shape in &shapes {
        match shape {
            DimShape::Circle(center, radius) => {
                transform_circle_to_polygon(
                    buffer,
                    *center,
                    radius + dim.line_thickness / 2 + clearance,
                    max_error,
                    error_loc,
                    0,
                );
            }
            DimShape::Segment(seg) => {
                transform_oval_to_polygon(
                    buffer,
                    seg.a,
                    seg.b,
                    dim.line_thickness + 2 * clearance,
                    max_error,
                    error_loc,
                    0,
                );
            }
        }
    }

    // dim->PCB_TEXT::TransformShapeToPolygon( aHoles, aLayer, aGap, ... )
    text_transform_shape_to_polygon(&dim.text, buffer, clearance, max_error, error_loc);
}
