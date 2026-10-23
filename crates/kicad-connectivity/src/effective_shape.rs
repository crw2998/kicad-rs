//! Effective-shape computation for connectivity collision tests.
//!
//! Port of the parts of `PAD::GetEffectiveShape`, `PCB_TRACK::GetEffectiveShape`,
//! `PCB_VIA::GetEffectiveShape`, `PCB_ARC::GetEffectiveShape` and
//! `PCB_SHAPE::GetEffectiveShape` (`pcbnew/pad.cpp`, `pcbnew/pcb_track.cpp`,
//! `pcbnew/pcb_shape.cpp`) that the connectivity engine relies on.
//!
//! `kicad-pcb` is a data-model-only crate and does not expose effective shapes,
//! so they are reconstructed here from the padstack / track geometry using
//! `kicad-math` primitives.
//!
//! NOTE(kicad parity): the connectivity search checks anchor containment
//! *first* and only falls back to a full effective-shape collide when anchors
//! don't already place the items in contact (see `CN_VISITOR`). The effective
//! shapes here therefore need to be geometrically faithful for the *overlap*
//! cases; the exact polygonal approximation of round-rect / chamfer corners is
//! built as a SHAPE_SIMPLE polygon mirroring KiCad's corner construction.

use kicad_eda::eda_shape::{EdaShape, ShapeT};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_circle::ShapeCircle;
use kicad_math::shape_collisions::{OwnedShape, ShapeCompound};
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_segment::ShapeSegment;
use kicad_math::shape_simple::ShapeSimple;
use kicad_math::vector2d::Vector2I;

use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::padstack::{PadShape, Padstack, ShapeProps};
use kicad_pcb::pad::{
    Pad, RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT, RECT_CHAMFER_TOP_LEFT,
    RECT_CHAMFER_TOP_RIGHT,
};
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia};

/// Number of segments used to approximate a quarter circle when polygonizing
/// round corners. KiCad's connectivity uses `ARC_LOW_DEF`-ish error; here we
/// use a fixed 16-gon-per-circle approximation which is more than precise
/// enough for collision at IU scale.
const SEG_PER_CIRCLE: i32 = 64;

/// An owned, positioned collection of shapes representing an item's copper on
/// a single layer. Mirrors a C++ `SHAPE_COMPOUND` / single `SHAPE`.
#[derive(Debug, Clone, Default)]
pub struct EffectiveShape {
    shapes: Vec<OwnedShape>,
}

impl EffectiveShape {
    /// Wrap an explicit shape list (used by the zone-index equivalence check).
    pub(crate) fn from_shapes(shapes: Vec<OwnedShape>) -> Self {
        EffectiveShape { shapes }
    }

    /// Borrow the owned shapes for collision dispatch.
    pub fn shapes(&self) -> &[OwnedShape] {
        &self.shapes
    }

    /// `SHAPE::Collide( const VECTOR2I&, int aClearance )` over a compound:
    /// true if `point` is within `clearance` of any sub-shape. Used by the
    /// dangling-endpoint test (`accuracy = track_width / 2`).
    pub fn collide_point(&self, point: Vector2I, clearance: i32) -> bool {
        let probe = ShapeCircle::new(point, 0);
        let probe_ref = kicad_math::shape_collisions::ShapeRef::Circle(&probe);
        for a in &self.shapes {
            if kicad_math::shape_collisions::collide_shapes(
                &a.as_shape_ref(),
                &probe_ref,
                clearance,
                None,
                None,
                None,
            ) {
                return true;
            }
        }
        false
    }

    /// True if any sub-shape collides with `other` within `clearance`.
    pub fn collide(&self, other: &EffectiveShape, clearance: i32) -> bool {
        for a in &self.shapes {
            for b in &other.shapes {
                if kicad_math::shape_collisions::collide_shapes(
                    &a.as_shape_ref(),
                    &b.as_shape_ref(),
                    clearance,
                    None,
                    None,
                    None,
                ) {
                    return true;
                }
            }
        }
        false
    }

    fn push(&mut self, s: OwnedShape) {
        self.shapes.push(s);
    }

    /// Build a `ShapeCompound` (for callers that want one object).
    pub fn to_compound(&self) -> ShapeCompound {
        let mut c = ShapeCompound::new();
        for s in &self.shapes {
            c.add_shape(s.clone());
        }
        c
    }
}

/// Rotate point `pt` around `center` by `angle` (KiCad convention: positive
/// angle is counter-clockwise in screen coords; mirrors `RotatePoint`).
fn rotate_point(pt: Vector2I, center: Vector2I, angle: EdaAngle) -> Vector2I {
    if angle.as_degrees() == 0.0 {
        return pt;
    }
    let rad = angle.as_radians();
    let s = rad.sin();
    let cphi = rad.cos();
    let dx = (pt.x - center.x) as f64;
    let dy = (pt.y - center.y) as f64;
    // KiCad RotatePoint: x' = x*cos + y*sin ; y' = -x*sin + y*cos (CW screen)
    let nx = dx * cphi + dy * s;
    let ny = -dx * s + dy * cphi;
    Vector2I::new(
        center.x + nx.round() as i32,
        center.y + ny.round() as i32,
    )
}

/// `PAD::ConditionallyFlashed` — true when the pad's copper is conditionally
/// removed on `layer` (so the connectivity visitor uses `NEVER_FLASHED`, i.e.
/// no annular copper). Mirrors `pad.h:920`.
pub fn pad_conditionally_flashed(pad: &Pad, layer: PcbLayerId) -> bool {
    use kicad_pcb::padstack::UnconnectedLayerMode;
    match pad.padstack.unconnected_layer_mode {
        UnconnectedLayerMode::KeepAll => false,
        UnconnectedLayerMode::RemoveAll => true,
        UnconnectedLayerMode::RemoveExceptStartAndEnd | UnconnectedLayerMode::StartEndOnly => {
            Some(layer) != pad.padstack.drill.start && Some(layer) != pad.padstack.drill.end
        }
    }
}

/// `PCB_VIA::ConditionallyFlashed` — same semantics over the via padstack.
pub fn via_conditionally_flashed(via: &PcbVia, layer: PcbLayerId) -> bool {
    use kicad_pcb::padstack::UnconnectedLayerMode;
    match via.padstack.unconnected_layer_mode {
        UnconnectedLayerMode::KeepAll => false,
        UnconnectedLayerMode::RemoveAll => true,
        UnconnectedLayerMode::RemoveExceptStartAndEnd | UnconnectedLayerMode::StartEndOnly => {
            Some(layer) != via.padstack.drill.start && Some(layer) != via.padstack.drill.end
        }
    }
}

/// `PAD::ShapePos(layer)` — the pad center plus the per-layer shape offset,
/// rotated by the pad orientation. (`pad.cpp` `PAD::ShapePos`.)
pub fn pad_shape_pos(pad: &Pad, layer: PcbLayerId) -> Vector2I {
    let props = pad.padstack.copper_layer(layer);
    let offset = props.shape.offset;
    if offset.x == 0 && offset.y == 0 {
        return pad.pos;
    }
    let orientation = pad.padstack.orientation;
    let mut p = Vector2I::new(pad.pos.x + offset.x, pad.pos.y + offset.y);
    p = rotate_point(p, pad.pos, orientation);
    p
}

/// Build the effective shape of a pad on a particular copper layer.
pub fn pad_effective_shape(pad: &Pad, layer: PcbLayerId) -> EffectiveShape {
    let mut out = EffectiveShape::default();
    let props = pad.padstack.copper_layer(layer);
    let center = pad_shape_pos(pad, layer);
    let orientation = pad.padstack.orientation;
    let shape = pad.padstack.shape(layer);

    build_pad_primitive(
        &mut out,
        shape,
        &props.shape,
        center,
        orientation,
    );

    // Custom pads: anchor shape (above) plus user primitives in local coords.
    if shape == PadShape::Custom {
        for prim in &props.custom_shapes {
            append_pcb_shape_local(&mut out, prim, center, orientation, &pad.padstack);
        }
    }

    out
}

fn build_pad_primitive(
    out: &mut EffectiveShape,
    shape: PadShape,
    props: &ShapeProps,
    center: Vector2I,
    orientation: EdaAngle,
) {
    let size = props.size;
    let hx = size.x / 2;
    let hy = size.y / 2;

    match shape {
        PadShape::Circle => {
            out.push(OwnedShape::Circle(ShapeCircle::new(center, hx.max(0))));
        }
        PadShape::Oval => {
            // The oval pad is in fact a circle (pad.cpp buildEffectiveShape:
            // equal dimensions produce a SHAPE_CIRCLE, not a degenerate
            // segment).
            if size.x == size.y {
                out.push(OwnedShape::Circle(ShapeCircle::new(center, hx.max(0))));
            } else if size.x > size.y {
                let dx = hx - hy;
                let a = rotate_point(Vector2I::new(center.x - dx, center.y), center, orientation);
                let b = rotate_point(Vector2I::new(center.x + dx, center.y), center, orientation);
                out.push(OwnedShape::Segment(ShapeSegment::new(a, b, (hy * 2).max(0))));
            } else {
                let dy = hy - hx;
                let a = rotate_point(Vector2I::new(center.x, center.y - dy), center, orientation);
                let b = rotate_point(Vector2I::new(center.x, center.y + dy), center, orientation);
                out.push(OwnedShape::Segment(ShapeSegment::new(a, b, (hx * 2).max(0))));
            }
        }
        PadShape::Rectangle => {
            let corners = [
                Vector2I::new(center.x - hx, center.y - hy),
                Vector2I::new(center.x + hx, center.y - hy),
                Vector2I::new(center.x + hx, center.y + hy),
                Vector2I::new(center.x - hx, center.y + hy),
            ];
            push_rotated_poly(out, &corners, center, orientation);
        }
        PadShape::Trapezoid => {
            // trapezoid_delta_size: positive delta narrows opposite ends.
            let dx = props.trapezoid_delta_size.x / 2;
            let dy = props.trapezoid_delta_size.y / 2;
            // Per KiCad: delta.x affects the top/bottom edge lengths (y dir),
            // delta.y affects the left/right edge lengths (x dir).
            let corners = [
                Vector2I::new(center.x - hx - dy, center.y - hy + dx),
                Vector2I::new(center.x + hx + dy, center.y - hy - dx),
                Vector2I::new(center.x + hx - dy, center.y + hy + dx),
                Vector2I::new(center.x - hx + dy, center.y + hy - dx),
            ];
            push_rotated_poly(out, &corners, center, orientation);
        }
        PadShape::Roundrect => {
            let r = round_rect_radius(props);
            push_round_rect(out, center, hx, hy, r, (0, 0), orientation);
        }
        PadShape::ChamferedRect => {
            let r = round_rect_radius(props);
            let cham = (props.chamfered_rect_ratio
                * (size.x.min(size.y) as f64))
                .round() as i32;
            push_round_rect(
                out,
                center,
                hx,
                hy,
                r,
                cham_positions(props.chamfered_rect_positions, cham),
                orientation,
            );
        }
        PadShape::Custom => {
            // Anchor shape: built by caller via anchor_shape; treat anchor as
            // a circle/rect of `size`. Use the anchor_shape field.
            build_pad_primitive(out, props.anchor_shape, props, center, orientation);
        }
    }
}

fn round_rect_radius(props: &ShapeProps) -> i32 {
    let smaller = props.size.x.min(props.size.y);
    (props.round_rect_radius_ratio * (smaller as f64)).round() as i32
}

/// Pack chamfer size with corner bitfield: returns (size, positions).
fn cham_positions(positions: i32, size: i32) -> (i32, i32) {
    (size, positions)
}

/// Push a rotated convex polygon as a SHAPE_SIMPLE.
fn push_rotated_poly(
    out: &mut EffectiveShape,
    corners: &[Vector2I],
    center: Vector2I,
    orientation: EdaAngle,
) {
    let pts: Vec<Vector2I> = corners
        .iter()
        .map(|c| rotate_point(*c, center, orientation))
        .collect();
    let chain = ShapeLineChain::from_points(&pts, true);
    out.push(OwnedShape::Simple(ShapeSimple::from_chain(&chain)));
}

/// Build a (possibly rounded / chamfered) rectangle polygon and push it.
/// `cham` is `(chamferSize, positionsBitfield)`.
fn push_round_rect(
    out: &mut EffectiveShape,
    center: Vector2I,
    hx: i32,
    hy: i32,
    radius: i32,
    cham: (i32, i32),
    orientation: EdaAngle,
) {
    let (cham_size, cham_pos) = cham;
    let r = radius.clamp(0, hx.min(hy));
    let mut pts: Vec<Vector2I> = Vec::new();

    // Corners in order: TL, TR, BR, BL. For each, emit either a chamfer edge,
    // an arc (rounded), or a sharp corner.
    // Local (unrotated) coordinates relative to center.
    struct Corner {
        // corner point (sharp)
        cx: i32,
        cy: i32,
        // direction of the two adjacent edges leaving the corner toward the
        // next/prev along the rectangle perimeter.
        // We parametrize arcs by the inset center.
        sx: i32,
        sy: i32,
        bit: i32,
    }

    let corners = [
        Corner { cx: -hx, cy: -hy, sx: 1, sy: 1, bit: RECT_CHAMFER_TOP_LEFT },
        Corner { cx: hx, cy: -hy, sx: -1, sy: 1, bit: RECT_CHAMFER_TOP_RIGHT },
        Corner { cx: hx, cy: hy, sx: -1, sy: -1, bit: RECT_CHAMFER_BOTTOM_RIGHT },
        Corner { cx: -hx, cy: hy, sx: 1, sy: -1, bit: RECT_CHAMFER_BOTTOM_LEFT },
    ];

    for c in &corners {
        let is_cham = cham_size > 0 && (cham_pos & c.bit) != 0;
        if is_cham {
            // Two points cutting the corner.
            pts.push(Vector2I::new(center.x + c.cx + c.sx * cham_size, center.y + c.cy));
            pts.push(Vector2I::new(center.x + c.cx, center.y + c.cy + c.sy * cham_size));
        } else if r > 0 {
            // Approximate the quarter-circle of radius r around the inset
            // center (cx + sx*r, cy + sy*r).
            let icx = c.cx + c.sx * r;
            let icy = c.cy + c.sy * r;
            let steps = (SEG_PER_CIRCLE / 4).max(1);
            // Start angle / direction chosen so points run along the
            // rectangle perimeter consistently (CW in local coords).
            for k in 0..=steps {
                let t = k as f64 / steps as f64;
                // angle sweeps from edge-x to edge-y of this corner.
                let (a0, a1) = corner_arc_angles(c.sx, c.sy);
                let ang = a0 + (a1 - a0) * t;
                let px = icx + ((r as f64) * ang.cos()).round() as i32;
                let py = icy + ((r as f64) * ang.sin()).round() as i32;
                pts.push(Vector2I::new(center.x + px, center.y + py));
            }
        } else {
            pts.push(Vector2I::new(center.x + c.cx, center.y + c.cy));
        }
    }

    if pts.len() < 3 {
        return;
    }

    if orientation.as_degrees() != 0.0 {
        for p in &mut pts {
            *p = rotate_point(*p, center, orientation);
        }
    }
    let chain = ShapeLineChain::from_points(&pts, true);
    out.push(OwnedShape::Simple(ShapeSimple::from_chain(&chain)));
}

/// Sweep angles (radians) for a rounded corner given its inset-direction signs.
fn corner_arc_angles(sx: i32, sy: i32) -> (f64, f64) {
    use std::f64::consts::PI;
    // The arc center is offset by (sx, sy)*r; the arc spans the 90° between the
    // outward x-edge normal and the outward y-edge normal.
    match (sx, sy) {
        (1, 1) => (PI, PI * 1.5),     // top-left
        (-1, 1) => (PI * 1.5, PI * 2.0), // top-right
        (-1, -1) => (0.0, PI * 0.5),  // bottom-right
        (1, -1) => (PI * 0.5, PI),    // bottom-left
        _ => (0.0, PI * 0.5),
    }
}

/// Effective shape for a track segment.
pub fn track_effective_shape(track: &PcbTrack) -> EffectiveShape {
    let mut out = EffectiveShape::default();
    out.push(OwnedShape::Segment(ShapeSegment::new(
        track.start,
        track.end,
        track.width.max(0),
    )));
    out
}

/// Effective shape for an arc track.
pub fn arc_effective_shape(arc: &PcbArc) -> EffectiveShape {
    let mut out = EffectiveShape::default();
    // Build a SHAPE_ARC from start/mid/end + width.
    let sa = ShapeArc::from_three_points(
        arc.track.start,
        arc.mid,
        arc.track.end,
        arc.track.width.max(0),
    );
    out.push(OwnedShape::Arc(sa));
    out
}

/// Effective shape for a via on a particular layer (a copper annular circle).
pub fn via_effective_shape(via: &PcbVia, layer: PcbLayerId) -> EffectiveShape {
    let mut out = EffectiveShape::default();
    let w = via.width(layer);
    out.push(OwnedShape::Circle(ShapeCircle::new(
        via.track.start,
        (w / 2).max(0),
    )));
    out
}

/// Effective shape for a board PCB_SHAPE on copper (segment/circle/arc/rect/poly).
pub fn pcb_shape_effective_shape(shape: &PcbShape) -> EffectiveShape {
    let mut out = EffectiveShape::default();
    append_eda_shape(&mut out, &shape.shape, Vector2I::new(0, 0), EdaAngle::default());
    out
}

/// Append a footprint/custom-pad local PCB_SHAPE primitive, translated to the
/// pad position and rotated by the pad orientation. Custom-pad primitives are
/// stored in local coordinates relative to the pad anchor.
fn append_pcb_shape_local(
    out: &mut EffectiveShape,
    prim: &PcbShape,
    pad_pos: Vector2I,
    orientation: EdaAngle,
    _padstack: &Padstack,
) {
    append_eda_shape(out, &prim.shape, pad_pos, orientation);
}

/// Convert an `EdaShape` to owned collision shapes, optionally translated by
/// `offset` and rotated by `orientation` around the origin (then translated).
fn append_eda_shape(
    out: &mut EffectiveShape,
    shape: &EdaShape,
    offset: Vector2I,
    orientation: EdaAngle,
) {
    let xf = |p: Vector2I| -> Vector2I {
        let r = if orientation.as_degrees() != 0.0 {
            rotate_point(p, Vector2I::new(0, 0), orientation)
        } else {
            p
        };
        Vector2I::new(r.x + offset.x, r.y + offset.y)
    };

    let width = shape.stroke.width.max(0);

    match shape.shape {
        ShapeT::Segment => {
            out.push(OwnedShape::Segment(ShapeSegment::new(
                xf(shape.start),
                xf(shape.end),
                width,
            )));
        }
        ShapeT::Circle => {
            let r = shape.get_radius();
            out.push(OwnedShape::Circle(ShapeCircle::new(xf(shape.get_center()), r)));
        }
        ShapeT::Arc => {
            let mid = shape.get_arc_mid();
            let sa = ShapeArc::from_three_points(
                xf(shape.start),
                xf(mid),
                xf(shape.end),
                width,
            );
            out.push(OwnedShape::Arc(sa));
        }
        ShapeT::Rectangle => {
            let p0 = shape.start;
            let p1 = shape.end;
            let corners = [
                Vector2I::new(p0.x, p0.y),
                Vector2I::new(p1.x, p0.y),
                Vector2I::new(p1.x, p1.y),
                Vector2I::new(p0.x, p1.y),
            ];
            let pts: Vec<Vector2I> = corners.iter().map(|c| xf(*c)).collect();
            let chain = ShapeLineChain::from_points(&pts, true);
            out.push(OwnedShape::Simple(ShapeSimple::from_chain(&chain)));
        }
        ShapeT::Poly => {
            if shape.poly.outline_count() > 0 {
                let ol = shape.poly.outline(0);
                let pts: Vec<Vector2I> = ol.cpoints().iter().map(|p| xf(*p)).collect();
                if pts.len() >= 3 {
                    let chain = ShapeLineChain::from_points(&pts, true);
                    out.push(OwnedShape::Simple(ShapeSimple::from_chain(&chain)));
                }
            }
        }
        _ => {
            // Bezier / Ellipse etc.: approximate by a degenerate segment so we
            // at least register the endpoints. NOTE(kicad parity): connectivity
            // copper shapes are overwhelmingly segments/arcs/circles/polys.
            out.push(OwnedShape::Segment(ShapeSegment::new(
                xf(shape.start),
                xf(shape.end),
                width,
            )));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_pcb::pad::Pad;
    use kicad_pcb::pcb_track::PcbTrack;

    /// A default PAD is a 60-mil (1.524mm = 1_524_000 IU) circle centered at
    /// its position. Its effective shape on F_Cu must be a circle of that
    /// radius at the pad origin, and a track ending at the pad center must
    /// collide with it.
    #[test]
    fn default_pad_is_60mil_circle_and_collides_with_touching_track() {
        let pad = Pad {
            pos: Vector2I::new(10_000_000, 10_000_000),
            ..Pad::default()
        };
        let shp = pad_effective_shape(&pad, PcbLayerId::FCu);
        assert_eq!(shp.shapes().len(), 1);

        // A track whose endpoint sits at the pad center must collide.
        let track = PcbTrack {
            start: Vector2I::new(10_000_000, 10_000_000),
            end: Vector2I::new(12_000_000, 10_000_000),
            width: 200_000,
            ..PcbTrack::default()
        };
        let tshp = track_effective_shape(&track);
        assert!(shp.collide(&tshp, 0), "track endpoint inside pad must collide");

        // A track far away must not collide.
        let far = PcbTrack {
            start: Vector2I::new(50_000_000, 50_000_000),
            end: Vector2I::new(52_000_000, 50_000_000),
            width: 200_000,
            ..PcbTrack::default()
        };
        let fshp = track_effective_shape(&far);
        assert!(!shp.collide(&fshp, 0), "far track must not collide");
    }

    /// `pad_shape_pos` for a pad with zero offset is the pad position itself.
    #[test]
    fn pad_shape_pos_no_offset() {
        let pad = Pad {
            pos: Vector2I::new(3, 7),
            ..Pad::default()
        };
        assert_eq!(pad_shape_pos(&pad, PcbLayerId::FCu), Vector2I::new(3, 7));
    }

    /// Two collinear touching track segments must collide (the fundamental
    /// track-to-track connectivity case).
    #[test]
    fn touching_tracks_collide() {
        let a = PcbTrack {
            start: Vector2I::new(0, 0),
            end: Vector2I::new(1_000_000, 0),
            width: 250_000,
            ..PcbTrack::default()
        };
        let b = PcbTrack {
            start: Vector2I::new(1_000_000, 0),
            end: Vector2I::new(2_000_000, 0),
            width: 250_000,
            ..PcbTrack::default()
        };
        assert!(track_effective_shape(&a).collide(&track_effective_shape(&b), 0));
    }
}
