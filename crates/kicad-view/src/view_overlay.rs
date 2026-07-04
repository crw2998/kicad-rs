//! Port of `include/view/view_overlay.h` + `common/view/view_overlay.cpp`
//! (`KIGFX::VIEW_OVERLAY`) — a view item recording a list of drawing
//! commands replayed straight into the GAL on the general-purpose overlay
//! layer.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use kicad_gal::Gal;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::{Box2I, Seg, ShapeLineChain, ShapePolySet, Vector2D, Vector2I};
use kicad_settings::color4d::Color4d;

use crate::layer_ids::LAYER_GP_OVERLAY;
use crate::view::View;
use crate::view_item::ViewItem;

/// `VIEW_OVERLAY::COMMAND*` (view_overlay.cpp:37-262).
///
/// `COMMAND_POLYGON` (deque form) and `COMMAND_POINT_POLYGON` (array form)
/// both call the point-list `GAL::DrawPolygon` and are merged into one
/// variant.
enum Command {
    Line(Vector2D, Vector2D),
    Rectangle(Vector2D, Vector2D),
    Circle(Vector2D, f64),
    Arc {
        center: Vector2D,
        radius: f64,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
    },
    Polygon(Vec<Vector2D>),
    PolyPolygon(Box<ShapePolySet>),
    SetStroke(bool),
    SetFill(bool),
    SetColor { is_stroke: bool, color: Color4d },
    SetWidth(f64),
    GlyphSize(Vector2I),
    BitmapText {
        text: String,
        position: Vector2I,
        angle: EdaAngle,
    },
}

impl Command {
    /// `COMMAND::Execute( VIEW* )` — commands only touch the GAL.
    fn execute(&self, gal: &mut dyn Gal) {
        match self {
            Command::Line(p0, p1) => gal.draw_line(*p0, *p1),
            Command::Rectangle(p0, p1) => gal.draw_rectangle(*p0, *p1),
            Command::Circle(center, radius) => gal.draw_circle(*center, *radius),
            Command::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => gal.draw_arc(*center, *radius, *start_angle, *end_angle - *start_angle),
            Command::Polygon(points) => gal.draw_polygon_pointlist(points),
            Command::PolyPolygon(poly_set) => gal.draw_polygon(poly_set, false),
            Command::SetStroke(is_stroke) => gal.set_is_stroke(*is_stroke),
            Command::SetFill(is_fill) => gal.set_is_fill(*is_fill),
            Command::SetColor { is_stroke, color } => {
                if *is_stroke {
                    gal.set_stroke_color(*color);
                } else {
                    gal.set_fill_color(*color);
                }
            }
            Command::SetWidth(width) => gal.set_line_width(*width as f32),
            Command::GlyphSize(size) => gal.state_mut().attributes.size = *size,
            Command::BitmapText {
                text,
                position,
                angle,
            } => gal.bitmap_text(text, *position, *angle),
        }
    }
}

/// `KIGFX::VIEW_OVERLAY`.
///
/// The C++ object is mutated through a `shared_ptr` handed out by
/// `VIEW::MakeOverlay`; all recording methods therefore take `&self` here
/// (interior mutability), so the same works through `Rc<ViewOverlay>`.
pub struct ViewOverlay {
    commands: RefCell<Vec<Command>>,
    /// `m_strokeColor` (only tracked for the getters, like the C++).
    stroke_color: Cell<Color4d>,
    /// `m_fillColor`.
    fill_color: Cell<Color4d>,
}

impl Default for ViewOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewOverlay {
    pub fn new() -> Self {
        ViewOverlay {
            commands: RefCell::new(Vec::new()),
            stroke_color: Cell::new(Color4d::new(0.0, 0.0, 0.0, 1.0)),
            fill_color: Cell::new(Color4d::new(0.0, 0.0, 0.0, 1.0)),
        }
    }

    /// `VIEW_OVERLAY::Clear()`.
    pub fn clear(&self) {
        self.commands.borrow_mut().clear();
    }

    /// `VIEW_OVERLAY::Line( const VECTOR2D&, const VECTOR2D& )`.
    pub fn line(&self, start: Vector2D, end: Vector2D) {
        self.commands.borrow_mut().push(Command::Line(start, end));
    }

    /// `VIEW_OVERLAY::Line( const SEG& )`.
    pub fn line_seg(&self, seg: &Seg) {
        self.line(
            Vector2D::new(f64::from(seg.a.x), f64::from(seg.a.y)),
            Vector2D::new(f64::from(seg.b.x), f64::from(seg.b.y)),
        );
    }

    /// `VIEW_OVERLAY::Segment( ... )`.
    pub fn segment(&self, start: Vector2D, end: Vector2D, width: f64) {
        self.set_line_width(width);
        self.line(start, end);
    }

    /// `VIEW_OVERLAY::Polyline( const SHAPE_LINE_CHAIN& )` — recorded as
    /// stroke-only per-segment lines.
    pub fn polyline(&self, polyline: &ShapeLineChain) {
        self.set_is_stroke(true);
        self.set_is_fill(false);

        for i in 0..polyline.segment_count() {
            let seg = polyline.csegment(i);
            self.line_seg(&seg);
        }
    }

    /// `VIEW_OVERLAY::Polygon( const SHAPE_POLY_SET& )`.
    pub fn polygon_set(&self, poly_set: ShapePolySet) {
        self.commands
            .borrow_mut()
            .push(Command::PolyPolygon(Box::new(poly_set)));
    }

    /// `VIEW_OVERLAY::Polygon( const std::deque<VECTOR2D>& )` /
    /// `Polygon( const VECTOR2D[], int )`.
    pub fn polygon_points(&self, points: &[Vector2D]) {
        self.commands
            .borrow_mut()
            .push(Command::Polygon(points.to_vec()));
    }

    /// `VIEW_OVERLAY::Circle( const VECTOR2D&, double )`.
    pub fn circle(&self, center: Vector2D, radius: f64) {
        self.commands.borrow_mut().push(Command::Circle(center, radius));
    }

    /// `VIEW_OVERLAY::Arc( ... )`.
    pub fn arc(&self, center: Vector2D, radius: f64, start_angle: EdaAngle, end_angle: EdaAngle) {
        self.commands.borrow_mut().push(Command::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        });
    }

    /// `VIEW_OVERLAY::Rectangle( const VECTOR2D&, const VECTOR2D& )`.
    pub fn rectangle(&self, start: Vector2D, end: Vector2D) {
        self.commands
            .borrow_mut()
            .push(Command::Rectangle(start, end));
    }

    /// `VIEW_OVERLAY::Cross( const VECTOR2D&, int )`.
    pub fn cross(&self, p: Vector2D, size: i32) {
        let s = f64::from(size);
        self.line(p + Vector2D::new(-s, -s), p + Vector2D::new(s, s));
        self.line(p + Vector2D::new(s, -s), p + Vector2D::new(-s, s));
    }

    /// `VIEW_OVERLAY::SetIsFill( bool )`.
    pub fn set_is_fill(&self, is_fill: bool) {
        self.commands.borrow_mut().push(Command::SetFill(is_fill));
    }

    /// `VIEW_OVERLAY::SetIsStroke( bool )`.
    pub fn set_is_stroke(&self, is_stroke: bool) {
        self.commands.borrow_mut().push(Command::SetStroke(is_stroke));
    }

    /// `VIEW_OVERLAY::SetFillColor( const COLOR4D& )`.
    pub fn set_fill_color(&self, color: Color4d) {
        self.fill_color.set(color);
        self.commands.borrow_mut().push(Command::SetColor {
            is_stroke: false,
            color,
        });
    }

    /// `VIEW_OVERLAY::SetStrokeColor( const COLOR4D& )`.
    pub fn set_stroke_color(&self, color: Color4d) {
        self.stroke_color.set(color);
        self.commands.borrow_mut().push(Command::SetColor {
            is_stroke: true,
            color,
        });
    }

    /// `VIEW_OVERLAY::GetStrokeColor()`.
    pub fn stroke_color(&self) -> Color4d {
        self.stroke_color.get()
    }

    /// `VIEW_OVERLAY::GetFillColor()`.
    pub fn fill_color(&self) -> Color4d {
        self.fill_color.get()
    }

    /// `VIEW_OVERLAY::SetLineWidth( double )`.
    pub fn set_line_width(&self, width: f64) {
        self.commands.borrow_mut().push(Command::SetWidth(width));
    }

    /// `VIEW_OVERLAY::SetGlyphSize( const VECTOR2I& )`.
    pub fn set_glyph_size(&self, size: Vector2I) {
        self.commands.borrow_mut().push(Command::GlyphSize(size));
    }

    /// `VIEW_OVERLAY::BitmapText( ... )`.
    pub fn bitmap_text(&self, text: &str, position: Vector2I, angle: EdaAngle) {
        self.commands.borrow_mut().push(Command::BitmapText {
            text: text.to_owned(),
            position,
            angle,
        });
    }

    /// Number of recorded commands (test helper).
    pub fn command_count(&self) -> usize {
        self.commands.borrow().len()
    }
}

impl ViewItem for ViewOverlay {
    /// `VIEW_OVERLAY::ViewBBox()` — always the maximum box.
    fn view_bbox(&self) -> Box2I {
        let mut max_box = Box2I::default();
        max_box.set_maximum();
        max_box
    }

    /// `VIEW_OVERLAY::ViewGetLayers()`.
    fn view_get_layers(&self) -> Vec<i32> {
        vec![LAYER_GP_OVERLAY]
    }

    /// `VIEW_OVERLAY::ViewDraw( int, VIEW* )` — replay the commands at the
    /// minimum depth, restoring the depth afterwards
    /// (`GAL_SCOPED_ATTRS( LAYER_DEPTH )`).
    fn view_draw(&self, _layer: i32, view: &View) {
        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();

        let saved_depth = gal.state().layer_depth;
        let min_depth = gal.state().depth_range.x;
        gal.set_layer_depth(min_depth);

        for command in self.commands.borrow().iter() {
            command.execute(&mut *gal);
        }

        gal.set_layer_depth(saved_depth);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Convenience: `Rc<ViewOverlay>` upcast helper for [`View::add`].
pub fn as_view_item(overlay: &Rc<ViewOverlay>) -> Rc<dyn ViewItem> {
    Rc::clone(overlay) as Rc<dyn ViewItem>
}
