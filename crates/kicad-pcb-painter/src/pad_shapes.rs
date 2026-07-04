//! `PAD::buildEffectiveShape` (pad.cpp, 9.0.2) for the painter's
//! simple-shape drawing path.
//!
//! kicad-connectivity's `pad_effective_shape` is collision-oriented and
//! simplifies custom-pad primitives (outline 0 only, always filled); the
//! painter needs the C++ shape decomposition exactly — most visibly for
//! CUSTOM pads whose primitives are unfilled or multi-outline polygons
//! (`EDA_SHAPE::makeEffectiveShapes`).

use kicad_eda::eda_shape::{EdaShape, ShapeT};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_circle::ShapeCircle;
use kicad_math::shape_collisions::OwnedShape;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_rect::ShapeRect;
use kicad_math::shape_segment::ShapeSegment;
use kicad_math::shape_simple::ShapeSimple;
use kicad_math::trigo::rotate_point_about;
use kicad_math::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::PadShape;

/// `PAD::GetEffectiveShape( aLayer )` = `buildEffectiveShape` (pad.cpp,
/// 9.0.2), decomposed exactly as pcbnew's painter consumes it. The
/// kicad-connectivity variant polygonizes roundrects/oval-ends for the
/// collision engine; the painter must keep the C++ compound (e.g.
/// roundrect = shrunk rect + four `2r`-wide edge segments) because each
/// piece rasterizes through a different GAL primitive.
pub fn pad_effective_shapes(pad: &Pad, layer: PcbLayerId, max_error: i32) -> Vec<OwnedShape> {
    let mut out: Vec<OwnedShape> = Vec::new();

    let shape_pos = kicad_connectivity::effective_shape::pad_shape_pos(pad, layer);
    let orientation = pad.padstack.orientation;
    let props = &pad.padstack.copper_layer(layer).shape;
    let size = props.size;

    let mut effective_shape = pad.padstack.shape(layer);
    if effective_shape == PadShape::Custom {
        effective_shape = props.anchor_shape;
    }

    match effective_shape {
        PadShape::Circle => {
            out.push(OwnedShape::Circle(ShapeCircle::new(shape_pos, size.x / 2)));
        }

        PadShape::Oval => {
            if size.x == size.y {
                // The oval pad is in fact a circle.
                out.push(OwnedShape::Circle(ShapeCircle::new(shape_pos, size.x / 2)));
            } else {
                let half_size = Vector2I::new(size.x / 2, size.y / 2);
                let half_width = half_size.x.min(half_size.y);
                let mut half_len =
                    Vector2I::new(half_size.x - half_width, half_size.y - half_width);
                kicad_math::trigo::rotate_point(&mut half_len, orientation);
                out.push(OwnedShape::Segment(ShapeSegment::new(
                    shape_pos - half_len,
                    shape_pos + half_len,
                    half_width * 2,
                )));
            }
        }

        PadShape::Rectangle | PadShape::Trapezoid | PadShape::Roundrect => {
            let r = if effective_shape == PadShape::Roundrect {
                round_rect_corner_radius(props)
            } else {
                0
            };
            let mut half_size = Vector2I::new(size.x / 2, size.y / 2);
            let mut trap_delta = Vector2I::new(0, 0);

            if r != 0 {
                half_size -= Vector2I::new(r, r);

                // For a roundrect pad very near a circle, use only a circle.
                let min_len = mm_to_iu_f(0.0001);
                if half_size.x < min_len && half_size.y < min_len {
                    out.push(OwnedShape::Circle(ShapeCircle::new(shape_pos, r)));
                    return finish_custom(out, pad, layer, orientation, shape_pos);
                }
            } else if effective_shape == PadShape::Trapezoid {
                let d = props.trapezoid_delta_size;
                trap_delta = Vector2I::new(d.x / 2, d.y / 2);
            }

            let mut corners: Vec<Vector2I> = vec![
                Vector2I::new(-half_size.x - trap_delta.y, half_size.y + trap_delta.x),
                Vector2I::new(half_size.x + trap_delta.y, half_size.y - trap_delta.x),
                Vector2I::new(half_size.x - trap_delta.y, -half_size.y + trap_delta.x),
                Vector2I::new(-half_size.x + trap_delta.y, -half_size.y - trap_delta.x),
            ];
            for c in corners.iter_mut() {
                kicad_math::trigo::rotate_point(c, orientation);
                *c += shape_pos;
            }

            // GAL renders rectangles faster than 4-point polygons.
            let is_rect = (corners[0].y == corners[1].y
                && corners[1].x == corners[2].x
                && corners[2].y == corners[3].y
                && corners[3].x == corners[0].x)
                || (corners[0].x == corners[1].x
                    && corners[1].y == corners[2].y
                    && corners[2].x == corners[3].x
                    && corners[3].y == corners[0].y);

            if is_rect {
                let width = (corners[2].x - corners[0].x).abs();
                let height = (corners[2].y - corners[0].y).abs();
                let pos = Vector2I::new(
                    corners[2].x.min(corners[0].x),
                    corners[2].y.min(corners[0].y),
                );
                out.push(OwnedShape::Rect(ShapeRect::from_pos_wh(pos, width, height)));
            } else {
                let chain = ShapeLineChain::from_points(&corners, true);
                out.push(OwnedShape::Simple(ShapeSimple::from_chain(&chain)));
            }

            if r != 0 {
                for i in 0..4 {
                    out.push(OwnedShape::Segment(ShapeSegment::new(
                        corners[i],
                        corners[(i + 1) % 4],
                        r * 2,
                    )));
                }
            }
        }

        PadShape::ChamferedRect => {
            let mut outline = kicad_math::shape_poly_set::ShapePolySet::new();
            kicad_zone_filler::convert_shapes::transform_round_chamfered_rect_to_polygon(
                &mut outline,
                shape_pos,
                size,
                orientation,
                round_rect_corner_radius(props),
                props.chamfered_rect_ratio,
                props.chamfered_rect_positions,
                0,
                max_error,
                kicad_zone_filler::convert_shapes::ErrorLoc::Inside,
            );
            if outline.outline_count() > 0 {
                out.push(OwnedShape::Simple(ShapeSimple::from_chain(outline.outline(0))));
            }
        }

        PadShape::Custom => unreachable!("anchor substituted above"),
    }

    finish_custom(out, pad, layer, orientation, shape_pos)
}

/// `pcbIUScale.mmToIU` for the degenerate-roundrect guard.
fn mm_to_iu_f(mm: f64) -> i32 {
    (mm * 1e6).round() as i32
}

/// `PADSTACK::RoundRectRadius( aLayer )`.
fn round_rect_corner_radius(props: &kicad_pcb::padstack::ShapeProps) -> i32 {
    let smaller = props.size.x.min(props.size.y);
    kicad_math::util::kiround_i32(f64::from(smaller) * props.round_rect_radius_ratio)
}

/// The CUSTOM-pad primitive appendix of `buildEffectiveShape`.
fn finish_custom(
    mut out: Vec<OwnedShape>,
    pad: &Pad,
    layer: PcbLayerId,
    orientation: EdaAngle,
    shape_pos: Vector2I,
) -> Vec<OwnedShape> {
    if pad.padstack.shape(layer) == PadShape::Custom {
        for prim in &pad.padstack.copper_layer(layer).custom_shapes {
            if prim.shape.proxy_item {
                continue;
            }

            for mut shape in make_effective_shapes(&prim.shape) {
                rotate_move(&mut shape, orientation, shape_pos);
                out.push(shape);
            }
        }
    }

    out
}

/// `SHAPE::Rotate( orientation )` about the origin + `Move( shapePos )`.
fn rotate_move(shape: &mut OwnedShape, orientation: EdaAngle, offset: Vector2I) {
    let origin = Vector2I::new(0, 0);
    let xf = |p: Vector2I| -> Vector2I {
        let mut r = p;
        rotate_point_about(&mut r, origin, orientation);
        r + offset
    };

    match shape {
        OwnedShape::Circle(c) => {
            let center = xf(c.get_center());
            *c = ShapeCircle::new(center, c.get_radius());
        }
        OwnedShape::Segment(s) => {
            let a = xf(s.get_seg().a);
            let b = xf(s.get_seg().b);
            *s = ShapeSegment::new(a, b, s.get_width());
        }
        OwnedShape::Arc(a) => {
            a.rotate(orientation, origin);
            a.move_by(offset);
        }
        OwnedShape::Rect(r) => {
            // Rotating an axis-aligned rect by a non-cardinal angle isn't
            // representable; the C++ only emits SHAPE_RECT for unrotated
            // pads, so rotate/move reduces to a translation here.
            if orientation.as_degrees() == 0.0 {
                r.move_by(offset);
            } else {
                let p = xf(r.get_position());
                *r = ShapeRect::from_pos_wh(p, r.get_width(), r.get_height());
            }
        }
        OwnedShape::Simple(s) => {
            let pts: Vec<Vector2I> = s.vertices().cpoints().iter().map(|p| xf(*p)).collect();
            let chain = ShapeLineChain::from_points(&pts, true);
            *s = ShapeSimple::from_chain(&chain);
        }
        OwnedShape::LineChain(c) => {
            let closed = c.is_closed();
            let pts: Vec<Vector2I> = c.cpoints().iter().map(|p| xf(*p)).collect();
            *c = ShapeLineChain::from_points(&pts, closed);
        }
    }
}

/// `EDA_SHAPE::makeEffectiveShapes( aEdgeOnly = false, aLineChainOnly =
/// false )` (common/eda_shape.cpp, 9.0.2) for pad primitives.
pub fn make_effective_shapes(es: &EdaShape) -> Vec<OwnedShape> {
    let mut out: Vec<OwnedShape> = Vec::new();
    let width = es.stroke.width.max(0);
    let filled = es.is_filled();

    match es.shape {
        ShapeT::Arc => {
            out.push(OwnedShape::Arc(ShapeArc::from_three_points(
                es.start,
                es.get_arc_mid(),
                es.end,
                width,
            )));
        }

        ShapeT::Segment => {
            out.push(OwnedShape::Segment(ShapeSegment::new(es.start, es.end, width)));
        }

        ShapeT::Rectangle => {
            let tl = Vector2I::new(es.start.x.min(es.end.x), es.start.y.min(es.end.y));
            let br = Vector2I::new(es.start.x.max(es.end.x), es.start.y.max(es.end.y));
            let pts = [
                tl,
                Vector2I::new(br.x, tl.y),
                br,
                Vector2I::new(tl.x, br.y),
            ];

            if filled || es.proxy_item {
                let chain = ShapeLineChain::from_points(&pts, true);
                out.push(OwnedShape::Simple(ShapeSimple::from_chain(&chain)));
            }

            if width > 0 || !filled {
                for i in 0..4 {
                    out.push(OwnedShape::Segment(ShapeSegment::new(
                        pts[i],
                        pts[(i + 1) % 4],
                        width,
                    )));
                }
            }
        }

        ShapeT::Circle => {
            let center = es.get_center();
            let radius = es.get_radius();

            if filled {
                out.push(OwnedShape::Circle(ShapeCircle::new(center, radius)));
            }

            if width > 0 || !filled {
                // 360° arc (SHAPE_ARC circle).
                let start = Vector2I::new(center.x + radius, center.y);
                let mid = Vector2I::new(center.x - radius, center.y);
                out.push(OwnedShape::Arc(ShapeArc::from_three_points(
                    start, mid, start, width,
                )));
            }
        }

        ShapeT::Poly => {
            for i in 0..es.poly.outline_count() {
                let chain = es.poly.outline(i);

                if filled {
                    out.push(OwnedShape::Simple(ShapeSimple::from_chain(chain)));
                }

                if width > 0 || !filled {
                    let n = chain.segment_count();
                    for j in 0..n {
                        let seg = chain.csegment(j);
                        out.push(OwnedShape::Segment(ShapeSegment::new(seg.a, seg.b, width)));
                    }
                }
            }
        }

        ShapeT::Bezier => {
            // C++ converts the bezier to its polyline points and emits
            // segments.
            let pts = &es.bezier_points;
            for w in pts.windows(2) {
                out.push(OwnedShape::Segment(ShapeSegment::new(w[0], w[1], width)));
            }
        }

        _ => {}
    }

    out
}
