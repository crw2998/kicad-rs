//! Ported from `include/font/glyph.h` and `common/font/glyph.cpp`.

use kicad_math::box2::{Box2D, Box2I};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::trigo::rotate_point_d_about;
use kicad_math::vector2d::{Vector2D, Vector2I};

/// `KIFONT::STROKE_GLYPH` — a glyph as a set of polylines.
///
/// The C++ class derives from `std::vector<std::vector<VECTOR2D>>`; here the
/// strokes are a plain field accessible via [`StrokeGlyph::strokes`].
#[derive(Debug, Clone, Default)]
pub struct StrokeGlyph {
    strokes: Vec<Vec<Vector2D>>,
    pen_is_down: bool,
    bounding_box: Box2D,
    is_hover: bool,
}

impl StrokeGlyph {
    pub fn new() -> Self {
        Self::default()
    }

    /// `STROKE_GLYPH::AddPoint`
    pub fn add_point(&mut self, point: Vector2D) {
        if !self.pen_is_down {
            self.strokes.push(Vec::with_capacity(16));
            self.pen_is_down = true;
        }

        if let Some(last) = self.strokes.last_mut() {
            last.push(point);
        }
    }

    /// `STROKE_GLYPH::RaisePen`
    pub fn raise_pen(&mut self) {
        self.pen_is_down = false;
    }

    /// `STROKE_GLYPH::Finalize` (a no-op in the C++ as shipped).
    pub fn finalize(&mut self) {}

    /// The polylines making up this glyph.
    pub fn strokes(&self) -> &[Vec<Vector2D>] {
        &self.strokes
    }

    /// `STROKE_GLYPH::BoundingBox`
    pub fn bounding_box(&self) -> Box2D {
        self.bounding_box
    }

    /// `STROKE_GLYPH::SetBoundingBox`
    pub fn set_bounding_box(&mut self, bbox: Box2D) {
        self.bounding_box = bbox;
    }

    /// `STROKE_GLYPH::Transform` (`common/font/glyph.cpp:74`).
    ///
    /// Returns a scaled / tilted / offset / mirrored / rotated copy.
    #[allow(clippy::too_many_arguments)]
    pub fn transform(
        &self,
        glyph_size: Vector2D,
        offset: Vector2I,
        tilt: f64,
        angle: EdaAngle,
        mirror: bool,
        origin: Vector2I,
    ) -> StrokeGlyph {
        let mut glyph = self.clone();

        let mut end = glyph.bounding_box.get_end();

        end.x *= glyph_size.x;
        end.y *= glyph_size.y;

        if tilt != 0.0 {
            end.x -= end.y * tilt;
        }

        glyph.bounding_box.set_end(end);
        glyph
            .bounding_box
            .offset(Vector2D::new(offset.x as f64, offset.y as f64));

        let origin_d = Vector2D::new(origin.x as f64, origin.y as f64);
        let offset_d = Vector2D::new(offset.x as f64, offset.y as f64);

        for point_list in &mut glyph.strokes {
            for point in point_list.iter_mut() {
                point.x *= glyph_size.x;
                point.y *= glyph_size.y;

                if tilt != 0.0 {
                    point.x -= point.y * tilt;
                }

                *point += offset_d;

                if mirror {
                    point.x = origin_d.x - (point.x - origin_d.x);
                }

                if !angle.is_zero() {
                    rotate_point_d_about(point, origin_d, angle);
                }
            }
        }

        glyph
    }

    /// `STROKE_GLYPH::Move`
    pub fn move_by(&mut self, offset: Vector2I) {
        let offset_d = Vector2D::new(offset.x as f64, offset.y as f64);

        self.bounding_box.offset(offset_d);

        for point_list in &mut self.strokes {
            for point in point_list.iter_mut() {
                *point += offset_d;
            }
        }
    }
}

/// `KIFONT::OUTLINE_GLYPH` — a polygonal glyph (filled outline font glyph).
///
/// Only the data shell is ported; triangulation caching is a rendering
/// concern that lives with the (future) outline font implementation.
#[derive(Debug, Clone, Default)]
pub struct OutlineGlyph {
    pub poly: ShapePolySet,
    is_hover: bool,
}

impl OutlineGlyph {
    pub fn new(poly: ShapePolySet) -> Self {
        Self { poly, is_hover: false }
    }

    /// `OUTLINE_GLYPH::BoundingBox` — the integer poly-set bbox as doubles.
    pub fn bounding_box(&self) -> Box2D {
        let bbox: Box2I = self.poly.bbox(0);
        Box2D::new(
            Vector2D::new(bbox.get_origin().x as f64, bbox.get_origin().y as f64),
            Vector2D::new(bbox.get_size().x as f64, bbox.get_size().y as f64),
        )
    }
}

/// `KIFONT::GLYPH` — abstract base class, modelled as an enum so that
/// outline glyphs can slot in next to stroke glyphs.
#[derive(Debug, Clone)]
pub enum Glyph {
    Stroke(StrokeGlyph),
    Outline(Box<OutlineGlyph>),
}

impl Glyph {
    pub fn is_stroke(&self) -> bool {
        matches!(self, Glyph::Stroke(_))
    }

    pub fn is_outline(&self) -> bool {
        matches!(self, Glyph::Outline(_))
    }

    pub fn bounding_box(&self) -> Box2D {
        match self {
            Glyph::Stroke(g) => g.bounding_box(),
            Glyph::Outline(g) => g.bounding_box(),
        }
    }

    pub fn is_hover(&self) -> bool {
        match self {
            Glyph::Stroke(g) => g.is_hover,
            Glyph::Outline(g) => g.is_hover,
        }
    }

    pub fn set_is_hover(&mut self, is_hover: bool) {
        match self {
            Glyph::Stroke(g) => g.is_hover = is_hover,
            Glyph::Outline(g) => g.is_hover = is_hover,
        }
    }
}
