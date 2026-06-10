//! `EDA_SHAPE` data model + arc geometry helpers (`include/eda_shape.h`,
//! `common/eda_shape.cpp`).
//!
//! Only the serialized fields and the arc helpers the file IO depends on are
//! ported. Hit-testing, plotting, hatching, editing and polygonization are
//! deferred (see `COVERAGE.md`).

use kicad_core::kiround;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0, ANGLE_360};
use kicad_math::trigo::{calc_arc_center, rotate_point_about};
use kicad_math::vector2d::{Vector2, Vector2I};
use kicad_math::ShapePolySet;
use kicad_settings::color4d::{Color4d, UNSPECIFIED};

use crate::stroke_params::StrokeParams;

/// `SHAPE_T` (`eda_shape.h:47`). Values mirror the C++ (`UNDEFINED = -1`).
///
/// `ELLIPSE` / `ELLIPSE_ARC` exist in master but are not serialized by the
/// board/schematic formats; they are converted to beziers on save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i8)]
pub enum ShapeT {
    Undefined = -1,
    Segment = 0,
    Rectangle = 1,
    Arc = 2,
    Circle = 3,
    Poly = 4,
    Bezier = 5,
    Ellipse = 6,
    EllipseArc = 7,
}

/// `FILL_T` (`eda_shape.h:62`). Values start at 1 in the C++.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i8)]
pub enum FillT {
    NoFill = 1,
    FilledShape = 2,
    FilledWithBgBodycolor = 3,
    FilledWithColor = 4,
    Hatch = 5,
    ReverseHatch = 6,
    CrossHatch = 7,
}

/// `ARC_MID` (`eda_shape.h:84`) — holding struct keeping the originating
/// arc midpoint so re-saving a file does not churn coordinates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArcMid {
    pub mid: Vector2I,
    pub start: Vector2I,
    pub end: Vector2I,
    pub center: Vector2I,
}

/// `EDA_SHAPE` — serialized fields only.
#[derive(Debug, Clone)]
pub struct EdaShape {
    /// `m_endsSwapped` — true if start/end were swapped (e.g.
    /// `SetArcAngleAndEnd`, or `SetArcGeometry` flipping winding).
    pub ends_swapped: bool,
    /// `m_shape`.
    pub shape: ShapeT,
    /// `m_stroke`.
    pub stroke: StrokeParams,
    /// `m_fill`.
    pub fill: FillT,
    /// `m_fillColor`.
    pub fill_color: Color4d,
    /// `m_cornerRadius` — rounded-rectangle corner radius; serialized as
    /// `(radius ...)` for RECTANGLE shapes (`pcb_io_kicad_sexpr.cpp:1091`).
    pub corner_radius: i32,
    /// `m_start` — line start point or circle center.
    pub start: Vector2I,
    /// `m_end` — line end point or circle 3 o'clock point.
    pub end: Vector2I,
    /// `m_arcCenter` — used only for arcs.
    pub arc_center: Vector2I,
    /// `m_arcMidData` — originating data as loaded from file.
    pub arc_mid_data: ArcMid,
    /// `m_bezierC1`.
    pub bezier_c1: Vector2I,
    /// `m_bezierC2`.
    pub bezier_c2: Vector2I,
    /// `m_bezierPoints` — flattened bezier (computed; not serialized).
    pub bezier_points: Vec<Vector2I>,
    /// `m_poly` — the `SHAPE_T::POLY` outline(s).
    pub poly: ShapePolySet,
    /// `m_proxyItem` (`eda_shape.h:613`) — a shape storing proxy information
    /// (e.g. a pad number box or thermal-spoke template in custom pads).
    pub proxy_item: bool,
}

impl Default for EdaShape {
    /// `EDA_SHAPE( SHAPE_T aType, int aLineWidth, FILL_T aFill )`
    /// (`common/eda_shape.cpp:57`) with the most common construction
    /// `(UNDEFINED, 0, NO_FILL)`; stroke style DEFAULT, colors UNSPECIFIED.
    fn default() -> Self {
        EdaShape::new(ShapeT::Undefined, 0, FillT::NoFill)
    }
}

impl EdaShape {
    /// `EDA_SHAPE::EDA_SHAPE( SHAPE_T, int, FILL_T )` (`eda_shape.cpp:57`).
    pub fn new(shape: ShapeT, line_width: i32, fill: FillT) -> Self {
        EdaShape {
            ends_swapped: false,
            shape,
            stroke: StrokeParams {
                width: line_width,
                ..StrokeParams::default()
            },
            fill,
            fill_color: UNSPECIFIED,
            corner_radius: 0,
            start: Vector2I::new(0, 0),
            end: Vector2I::new(0, 0),
            arc_center: Vector2I::new(0, 0),
            arc_mid_data: ArcMid::default(),
            bezier_c1: Vector2I::new(0, 0),
            bezier_c2: Vector2I::new(0, 0),
            bezier_points: Vec::new(),
            poly: ShapePolySet::default(),
            proxy_item: false,
        }
    }

    /// `IsFilled` / `IsAnyFill` style check used by the writer: anything
    /// other than `NO_FILL`.
    pub fn is_filled(&self) -> bool {
        self.fill != FillT::NoFill
    }

    /// `EDA_SHAPE::GetArcMid` (`eda_shape.cpp:1294`).
    ///
    /// If none of the inputs changed since the arc was loaded, return the
    /// original midpoint to minimize churn.
    pub fn get_arc_mid(&self) -> Vector2I {
        if self.arc_mid_data.start == self.start
            && self.arc_mid_data.end == self.end
            && self.arc_mid_data.center == self.arc_center
        {
            return self.arc_mid_data.mid;
        }

        let mut mid = self.start;
        rotate_point_about(&mut mid, self.arc_center, -(self.get_arc_angle() / 2.0));
        mid
    }

    /// `EDA_SHAPE::CalcArcAngles` (`eda_shape.cpp:1307`).
    pub fn calc_arc_angles(&self) -> (EdaAngle, EdaAngle) {
        let center = self.get_center();
        let start_radial = self.start - center;
        let end_radial = self.end - center;

        let start_angle = EdaAngle::from_vector(start_radial);
        let mut end_angle = EdaAngle::from_vector(end_radial);

        if end_angle == start_angle {
            end_angle = start_angle + ANGLE_360; // ring, not null
        }

        while end_angle < start_angle {
            end_angle += ANGLE_360;
        }

        (start_angle, end_angle)
    }

    /// `EDA_SHAPE::GetArcAngle` (`eda_shape.cpp:1398`).
    pub fn get_arc_angle(&self) -> EdaAngle {
        let (start_angle, end_angle) = self.calc_arc_angles();
        end_angle - start_angle
    }

    /// `EDA_SHAPE::GetSegmentAngle` (`eda_shape.cpp:1383`).
    pub fn get_segment_angle(&self) -> EdaAngle {
        EdaAngle::from_radians(
            ((self.start.y - self.end.y) as f64).atan2((self.end.x - self.start.x) as f64),
        )
    }

    /// `EDA_SHAPE::IsClockwiseArc` (`eda_shape.cpp:1408`).
    pub fn is_clockwise_arc(&self) -> bool {
        debug_assert_eq!(self.shape, ShapeT::Arc);

        let mid = self.get_arc_mid();
        let orient = (mid.x - self.start.x) as f64 * (self.end.y - self.start.y) as f64
            - (mid.y - self.start.y) as f64 * (self.end.x - self.start.x) as f64;

        orient < 0.0
    }

    /// `EDA_SHAPE::GetRadius` (`eda_shape.cpp:1323`); only meaningful for
    /// `Arc` and `Circle`.
    pub fn get_radius(&self) -> i32 {
        let mut radius = match self.shape {
            ShapeT::Arc => self
                .arc_center
                .distance(Vector2::new(self.start.x as i64, self.start.y as i64)),
            ShapeT::Circle => self
                .start
                .distance(Vector2::new(self.end.x as i64, self.end.y as i64)),
            // NOTE(kicad parity): UNIMPLEMENTED_FOR asserts in debug; release
            // leaves radius at 0. We return 1 below via std::max like the C++.
            _ => 0.0,
        };

        // don't allow degenerate circles/arcs
        if radius > i32::MAX as f64 / 2.0 {
            radius = i32::MAX as f64 / 2.0;
        }

        std::cmp::max(1, kiround(radius))
    }

    /// `getCenter` (`eda_shape.cpp`, switch over shape type) — subset needed
    /// by the arc helpers (arc center for arcs, start for circles).
    pub fn get_center(&self) -> Vector2I {
        match self.shape {
            ShapeT::Arc => self.arc_center,
            ShapeT::Circle => self.start,
            ShapeT::Segment => (self.start + self.end) / 2.0,
            _ => Vector2I::new(0, 0),
        }
    }

    /// `EDA_SHAPE::SetCachedArcData` (`eda_shape.cpp:1349`) — set the cached
    /// mid point exactly as loaded from file.
    pub fn set_cached_arc_data(
        &mut self,
        start: Vector2I,
        mid: Vector2I,
        end: Vector2I,
        center: Vector2I,
    ) {
        self.arc_mid_data = ArcMid {
            mid,
            start,
            end,
            center,
        };
    }

    /// `EDA_SHAPE::SetArcGeometry` (`eda_shape.cpp:1359`): set an arc from
    /// three points (start/mid/end), computing the center and normalizing the
    /// winding (swapping start/end and setting `ends_swapped` if needed).
    pub fn set_arc_geometry(&mut self, start: Vector2I, mid: Vector2I, end: Vector2I) {
        self.arc_mid_data = ArcMid::default();
        self.start = start;
        self.end = end;
        self.arc_center = calc_arc_center(start, mid, end);
        let new_mid = self.get_arc_mid();

        self.ends_swapped = false;

        // Watch the ordering here. get_arc_mid above needs to be called prior
        // to initializing arc_mid_data to ensure we get the calculated
        // variant, not the cached one.
        self.set_cached_arc_data(start, mid, end, self.arc_center);

        // If the input winding doesn't match our internal winding, the
        // calculated midpoint ends up on the other side of the arc: flip.
        let dist = (new_mid - mid).squared_euclidean_norm();
        let dist2 = (new_mid - self.arc_center).squared_euclidean_norm();

        if dist > dist2 {
            std::mem::swap(&mut self.start, &mut self.end);
            self.ends_swapped = true;
        }
    }

    /// `EDA_SHAPE::SetArcAngleAndEnd` (`eda_shape.cpp:1426`): keep the start
    /// point and center, recompute the end from the included angle.
    pub fn set_arc_angle_and_end(&mut self, angle: EdaAngle, check_negative_angle: bool) {
        self.end = self.start;
        rotate_point_about(&mut self.end, self.arc_center, -angle.normalize720());

        if check_negative_angle && angle < ANGLE_0 {
            std::mem::swap(&mut self.start, &mut self.end);
            self.ends_swapped = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Defaults from `EDA_SHAPE::EDA_SHAPE` (`eda_shape.cpp:57`).
    #[test]
    fn defaults() {
        let s = EdaShape::default();
        assert_eq!(s.shape, ShapeT::Undefined);
        assert_eq!(s.fill, FillT::NoFill);
        assert!(!s.is_filled());
        assert_eq!(s.stroke.width, 0);
        assert_eq!(s.fill_color, UNSPECIFIED);
        assert!(!s.ends_swapped);
    }

    /// 90° quarter arc in KiCad's internal winding (angles measured with
    /// `EDA_ANGLE( VECTOR2D )` = atan2(y, x), arc runs start → end with
    /// increasing angle): start at 12 o'clock (screen up = -Y), end at
    /// 3 o'clock.
    #[test]
    fn arc_geometry_quarter() {
        let mut s = EdaShape::new(ShapeT::Arc, 0, FillT::NoFill);
        let start = Vector2I::new(0, -1000);
        let mid = Vector2I::new(707, -707);
        let end = Vector2I::new(1000, 0);
        s.set_arc_geometry(start, mid, end);

        assert!(!s.ends_swapped);
        assert_eq!(s.arc_center, Vector2I::new(0, 0));
        // cached mid is returned verbatim
        assert_eq!(s.get_arc_mid(), mid);
        let angle = s.get_arc_angle().as_degrees();
        assert!((angle - 90.0).abs() < 0.1, "angle = {angle}");
        assert_eq!(s.get_radius(), 1000);
    }

    /// `SetArcGeometry` flips ends when the input winding is reversed.
    #[test]
    fn arc_geometry_winding_flip() {
        let mut s = EdaShape::new(ShapeT::Arc, 0, FillT::NoFill);
        let start = Vector2I::new(1000, 0);
        let mid = Vector2I::new(707, -707);
        let end = Vector2I::new(0, -1000);
        s.set_arc_geometry(start, mid, end);

        assert!(s.ends_swapped);
        assert_eq!(s.start, end);
        assert_eq!(s.end, start);
        // recomputed mid lands on the originally supplied midpoint
        assert_eq!(s.get_arc_mid(), mid);
    }

    fn vec_within_tol(a: Vector2I, b: Vector2I, tol: i32) -> bool {
        (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol
    }

    /// Port of `qa/tests/common/test_eda_shape.cpp` `SetAngleAndEnd`
    /// (issue 13626 regression data).
    #[test]
    fn set_angle_and_end_cpp_cases() {
        struct Case {
            name: &'static str,
            start: Vector2I,
            center: Vector2I,
            angle: f64,
            expected_end_before_swap: Vector2I,
            expected_swapped: bool,
        }

        let cases = [
            Case {
                name: "Issue 13626: clockwise semicircle",
                start: Vector2I::new(-428_880_000, 117_229_160),
                center: Vector2I::new(-430_060_565, 113_472_820),
                angle: 180.0,
                expected_end_before_swap: Vector2I::new(-431_241_130, 109_716_480),
                expected_swapped: false,
            },
            Case {
                name: "Issue 13626: anticlockwise arc",
                start: Vector2I::new(-431_241_130, 109_716_480),
                center: Vector2I::new(-434_923_630, 112_954_230),
                angle: -138.46654568595355,
                expected_end_before_swap: Vector2I::new(-439_827_050, 112_936_200),
                expected_swapped: true,
            },
        ];

        // SHAPE_ARC::DefaultAccuracyForPCB() = ARC_HIGH_DEF
        let tol = kicad_core::base_units::ARC_HIGH_DEF;

        for c in cases {
            let mut shape = EdaShape::new(ShapeT::Arc, 0, FillT::NoFill);
            shape.start = c.start;
            shape.arc_center = c.center;

            shape.set_arc_angle_and_end(EdaAngle::from_degrees(c.angle), true);

            assert_eq!(shape.ends_swapped, c.expected_swapped, "{}", c.name);

            let new_end = if shape.ends_swapped { shape.start } else { shape.end };
            assert!(
                vec_within_tol(new_end, c.expected_end_before_swap, tol),
                "{}: end {new_end:?} != {:?}",
                c.name,
                c.expected_end_before_swap
            );
        }
    }

    /// Port of `qa/tests/common/test_eda_shape.cpp` `SetArcGeometry`
    /// (issue 15694 regression data).
    #[test]
    fn set_arc_geometry_cpp_cases() {
        struct Case {
            name: &'static str,
            start: Vector2I,
            mid: Vector2I,
            end: Vector2I,
            expected_center: Vector2I,
            expected_radius: i32,
            expected_swapped: bool,
            expected_end_after_swap: Vector2I,
            expected_angle_after_swap_deg: f64,
        }

        let cases = [
            Case {
                name: "Issue 15694: clockwise arc",
                start: Vector2I::new(10_000_000, 0),
                mid: Vector2I::new(0, 10_000_000),
                end: Vector2I::new(-10_000_000, 0),
                expected_center: Vector2I::new(0, 0),
                expected_radius: 10_000_000,
                expected_swapped: false,
                expected_end_after_swap: Vector2I::new(-10_000_000, 0),
                expected_angle_after_swap_deg: 180.0,
            },
            Case {
                name: "Issue 15694: anticlockwise arc",
                start: Vector2I::new(-10_000_000, 0),
                mid: Vector2I::new(0, 10_000_000),
                end: Vector2I::new(10_000_000, 0),
                expected_center: Vector2I::new(0, 0),
                expected_radius: 10_000_000,
                expected_swapped: true,
                expected_end_after_swap: Vector2I::new(10_000_000, 0),
                expected_angle_after_swap_deg: 180.0,
            },
        ];

        let tol = kicad_core::base_units::ARC_HIGH_DEF;
        let angle_tol = 0.1;

        for c in cases {
            let mut shape = EdaShape::new(ShapeT::Arc, 0, FillT::NoFill);
            shape.set_arc_geometry(c.start, c.mid, c.end);

            assert!(
                vec_within_tol(shape.get_center(), c.expected_center, tol),
                "{}: center {:?}",
                c.name,
                shape.get_center()
            );
            assert!(
                (shape.get_radius() - c.expected_radius).abs() <= tol,
                "{}: radius {}",
                c.name,
                shape.get_radius()
            );
            assert_eq!(shape.ends_swapped, c.expected_swapped, "{}", c.name);

            let new_end = if shape.ends_swapped { shape.start } else { shape.end };
            assert!(
                vec_within_tol(new_end, c.expected_end_after_swap, tol),
                "{}: end {new_end:?}",
                c.name
            );

            // IsWithinWrapped( angle, expected, 360.0, 0.1 )
            let angle = shape.get_arc_angle().as_degrees();
            let diff = (angle - c.expected_angle_after_swap_deg).rem_euclid(360.0);
            assert!(
                diff <= angle_tol || (360.0 - diff) <= angle_tol,
                "{}: angle {angle}",
                c.name
            );
        }
    }

    /// `SetArcAngleAndEnd` mirrors `eda_shape.cpp:1426`:
    /// `RotatePoint( m_end, m_arcCenter, -angle )`, and KiCad's RotatePoint
    /// by -90° maps (1000, 0) → (0, 1000).
    #[test]
    fn arc_angle_and_end() {
        let mut s = EdaShape::new(ShapeT::Arc, 0, FillT::NoFill);
        s.start = Vector2I::new(1000, 0);
        s.arc_center = Vector2I::new(0, 0);
        s.set_arc_angle_and_end(EdaAngle::from_degrees(90.0), false);
        assert_eq!(s.end, Vector2I::new(0, 1000));
        assert!(!s.ends_swapped);

        let mut s2 = EdaShape::new(ShapeT::Arc, 0, FillT::NoFill);
        s2.start = Vector2I::new(1000, 0);
        s2.arc_center = Vector2I::new(0, 0);
        s2.set_arc_angle_and_end(EdaAngle::from_degrees(-90.0), true);
        assert!(s2.ends_swapped);
        assert_eq!(s2.start, Vector2I::new(0, -1000));
        assert_eq!(s2.end, Vector2I::new(1000, 0));
    }
}
