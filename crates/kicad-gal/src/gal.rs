//! The [`Gal`] trait — Rust mirror of the `KIGFX::GAL` virtual interface
//! (`include/gal/graphics_abstraction_layer.h`).
//!
//! Naming: C++ overloads are split into suffixed methods
//! (`DrawPolyline(vector<VECTOR2D>)` → [`Gal::draw_polyline`],
//! `DrawPolyline(SHAPE_LINE_CHAIN)` → [`Gal::draw_polyline_chain`], ...).
//! All coordinates are world coordinates unless stated otherwise, exactly as
//! in the C++.
//!
//! The trait is object-safe and free of backend (tiny-skia) types so that the
//! M3 WebGL2 backend can implement it unchanged.

use kicad_font::Glyph;
use kicad_math::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2D, Vector2I};
use kicad_settings::color4d::Color4d;

use crate::definitions::RenderTarget;
use crate::gal_display_options::GalDisplayOptions;
use crate::matrix3x3::Matrix3x3D;
use crate::state::GalState;

/// Errors reported by GAL backends.
#[derive(Debug, thiserror::Error)]
pub enum GalError {
    /// Outline (TTF) glyph rendering is unsupported by a backend. The
    /// raster backend implements outline glyphs (the cairo_gal.cpp
    /// 1961-2004 triangulation path); backends without that support return
    /// this error.
    #[error("outline glyphs are not supported by this backend")]
    OutlineGlyphsUnsupported,

    /// A pixmap of the requested size could not be allocated.
    #[error("cannot create a {width}x{height} pixel surface")]
    SurfaceCreation { width: u32, height: u32 },

    /// PNG encoding/IO failed (test/tool helpers only).
    #[error("PNG write failed: {0}")]
    PngEncode(String),
}

/// Abstract interface for drawing on a 2D surface (`KIGFX::GAL`).
pub trait Gal {
    /// Access the shared base-class state (`KIGFX::GAL` data members).
    fn state(&self) -> &GalState;
    /// Mutable access to the shared base-class state.
    fn state_mut(&mut self) -> &mut GalState;

    /// `IsCairoEngine()` — true when the backend follows the Cairo GAL's
    /// drawing semantics (the raster backend does).
    fn is_cairo_engine(&self) -> bool {
        false
    }

    /// `IsOpenGlEngine()`
    fn is_opengl_engine(&self) -> bool {
        false
    }

    // ---------------
    // Drawing methods
    // ---------------

    /// `DrawLine( const VECTOR2D&, const VECTOR2D& )`
    fn draw_line(&mut self, start: Vector2D, end: Vector2D);

    /// `DrawSegment( const VECTOR2D&, const VECTOR2D&, double )` — a rounded
    /// (stadium) segment: filled body when fill is on, 1px outline when off.
    fn draw_segment(&mut self, start: Vector2D, end: Vector2D, width: f64);

    /// `DrawSegmentChain( const std::vector<VECTOR2D>&, double )`
    fn draw_segment_chain(&mut self, points: &[Vector2D], width: f64);

    /// `DrawSegmentChain( const SHAPE_LINE_CHAIN&, double )`
    fn draw_segment_chain_shape(&mut self, chain: &ShapeLineChain, width: f64);

    /// `DrawPolyline( const std::vector<VECTOR2D>& )`
    fn draw_polyline(&mut self, points: &[Vector2D]);

    /// `DrawPolyline( const SHAPE_LINE_CHAIN& )`
    fn draw_polyline_chain(&mut self, chain: &ShapeLineChain);

    /// `DrawPolylines( const std::vector<std::vector<VECTOR2D>>& )`
    fn draw_polylines(&mut self, point_lists: &[Vec<Vector2D>]);

    /// `DrawCircle( const VECTOR2D&, double )`
    fn draw_circle(&mut self, center: Vector2D, radius: f64);

    /// `DrawHoleWall( const VECTOR2D&, double, double )`
    fn draw_hole_wall(&mut self, center: Vector2D, hole_radius: f64, wall_width: f64);

    /// `DrawArc( const VECTOR2D&, double, const EDA_ANGLE&, const EDA_ANGLE& )`
    /// — draws a pie piece when fill is on, a thick stroke when fill is off.
    fn draw_arc(&mut self, center: Vector2D, radius: f64, start_angle: EdaAngle, angle: EdaAngle);

    /// `DrawArcSegment( ... )` — with fill *on* behaves like `DrawArc` with
    /// fill *off* (thick stroked arc); with fill *off* draws the outline of
    /// the thick arc. `max_error` is unused (the Cairo GAL draws true arcs).
    fn draw_arc_segment(
        &mut self,
        center: Vector2D,
        radius: f64,
        start_angle: EdaAngle,
        angle: EdaAngle,
        width: f64,
        max_error: f64,
    );

    /// `DrawEllipse( const VECTOR2D&, double, double, const EDA_ANGLE& )`
    fn draw_ellipse(
        &mut self,
        center: Vector2D,
        major_radius: f64,
        minor_radius: f64,
        rotation: EdaAngle,
    );

    /// `DrawEllipseArc( ... )`
    #[allow(clippy::too_many_arguments)]
    fn draw_ellipse_arc(
        &mut self,
        center: Vector2D,
        major_radius: f64,
        minor_radius: f64,
        rotation: EdaAngle,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
    );

    /// `DrawRectangle( const VECTOR2D&, const VECTOR2D& )`
    fn draw_rectangle(&mut self, start: Vector2D, end: Vector2D);

    /// `DrawPolygon( const std::deque<VECTOR2D>& )` (point-list form).
    fn draw_polygon_pointlist(&mut self, points: &[Vector2D]);

    /// `DrawPolygon( const SHAPE_POLY_SET&, bool )`.
    ///
    /// NOTE(kicad parity): the Cairo GAL draws only `COutline(i)` of each
    /// polygon — **holes are ignored** (cairo_gal.cpp:546-550). Zone fills
    /// are fractured before display so this never shows in practice; ported
    /// bug-for-bug. `stroke_triangulation` is OpenGL-only debug aid, unused.
    fn draw_polygon(&mut self, poly_set: &ShapePolySet, stroke_triangulation: bool);

    /// `DrawPolygon( const SHAPE_LINE_CHAIN& )`
    fn draw_polygon_chain(&mut self, chain: &ShapeLineChain);

    /// `DrawCurve( ... )` — cubic Bezier. `filter_value` is unused by the
    /// Cairo GAL (cairo draws true cubics); kept for trait parity.
    fn draw_curve(
        &mut self,
        start: Vector2D,
        control_a: Vector2D,
        control_b: Vector2D,
        end: Vector2D,
        filter_value: f64,
    );

    /// `DrawGlyph( const KIFONT::GLYPH&, int, int )` — stroke glyphs draw
    /// as polylines; outline glyphs draw their cached triangulation
    /// (backends without outline support return
    /// [`GalError::OutlineGlyphsUnsupported`]).
    fn draw_glyph(&mut self, glyph: &Glyph, nth: usize, total: usize) -> Result<(), GalError>;

    /// `DrawGlyphs( ... )` — the Cairo override (cairo_gal.h:140-144) which,
    /// unlike the base `GAL::DrawGlyphs`, does *not* apply the hover color.
    fn draw_glyphs(&mut self, glyphs: &[Glyph]) -> Result<(), GalError> {
        for (i, glyph) in glyphs.iter().enumerate() {
            self.draw_glyph(glyph, i, glyphs.len())?;
        }
        Ok(())
    }

    /// `BitmapText( const wxString&, const VECTOR2I&, const EDA_ANGLE& )`.
    ///
    /// STUB (documented, M1): the base-class implementation lays the text
    /// out with the stroke font at 0.95x height and 0.74x stroke width
    /// (graphics_abstraction_layer.cpp:298-315) and is used only for netname
    /// labels, which are hidden in all M1 parity scenarios. The default
    /// implementation is a no-op; wire it through `kicad-font` when netnames
    /// enter the parity matrix.
    fn bitmap_text(&mut self, _text: &str, _position: Vector2I, _angle: EdaAngle) {}

    // --------------
    // Screen methods
    // --------------

    /// `ResizeScreen( int, int )`
    fn resize_screen(&mut self, width: i32, height: i32);

    /// `GetScreenPixelSize()`
    fn get_screen_pixel_size(&self) -> Vector2I {
        self.state().screen_size
    }

    /// `Flush()`
    fn flush(&mut self) {}

    /// `SetClearColor( const COLOR4D& )`
    fn set_clear_color(&mut self, color: Color4d) {
        self.state_mut().clear_color = color;
    }

    /// `GetClearColor()`
    fn get_clear_color(&self) -> Color4d {
        self.state().clear_color
    }

    /// `ClearScreen()`
    fn clear_screen(&mut self);

    // -----------------
    // Attribute setting
    // -----------------

    /// `SetIsFill( bool )`
    fn set_is_fill(&mut self, is_fill_enabled: bool) {
        self.state_mut().is_fill_enabled = is_fill_enabled;
    }

    /// `GetIsFill()`
    fn get_is_fill(&self) -> bool {
        self.state().is_fill_enabled
    }

    /// `SetIsStroke( bool )`
    fn set_is_stroke(&mut self, is_stroke_enabled: bool) {
        self.state_mut().is_stroke_enabled = is_stroke_enabled;
    }

    /// `GetIsStroke()`
    fn get_is_stroke(&self) -> bool {
        self.state().is_stroke_enabled
    }

    /// `SetFillColor( const COLOR4D& )`
    fn set_fill_color(&mut self, color: Color4d) {
        self.state_mut().fill_color = color;
    }

    /// `GetFillColor()`
    fn get_fill_color(&self) -> Color4d {
        self.state().fill_color
    }

    /// `SetStrokeColor( const COLOR4D& )`
    fn set_stroke_color(&mut self, color: Color4d) {
        self.state_mut().stroke_color = color;
    }

    /// `GetStrokeColor()`
    fn get_stroke_color(&self) -> Color4d {
        self.state().stroke_color
    }

    /// `SetHoverColor( const COLOR4D& )`
    fn set_hover_color(&mut self, color: Color4d) {
        self.state_mut().hover_color = color;
    }

    /// `SetLineWidth( float )`
    fn set_line_width(&mut self, line_width: f32) {
        self.state_mut().line_width = line_width;
    }

    /// `GetLineWidth()`
    fn get_line_width(&self) -> f32 {
        self.state().line_width
    }

    /// `SetMinLineWidth( float )` — minimum line width in pixels.
    fn set_min_line_width(&mut self, line_width: f32) {
        self.state_mut().min_line_width = line_width;
    }

    /// `GetMinLineWidth()`
    fn get_min_line_width(&self) -> f32 {
        self.state().min_line_width
    }

    /// `SetLayerDepth( double )` — smaller is closer to the viewer.
    fn set_layer_depth(&mut self, layer_depth: f64) {
        self.state_mut().set_layer_depth(layer_depth);
    }

    /// `AdvanceDepth()` — steps the current depth by -0.1.
    fn advance_depth(&mut self) {
        let depth = self.state().layer_depth;
        self.set_layer_depth(depth - 0.1);
    }

    // --------------
    // Transformation
    // --------------

    /// `Transform( const MATRIX3x3D& )`
    fn transform(&mut self, transformation: &Matrix3x3D);

    /// `Rotate( double )` — angle in radians.
    fn rotate(&mut self, angle: f64);

    /// `Translate( const VECTOR2D& )`
    fn translate(&mut self, translation: Vector2D);

    /// `Scale( const VECTOR2D& )`
    fn scale(&mut self, scale: Vector2D);

    /// `Save()`
    fn save(&mut self);

    /// `Restore()`
    fn restore(&mut self);

    // -------------
    // Group methods
    // -------------

    /// `BeginGroup()` — returns the group number.
    fn begin_group(&mut self) -> i32;

    /// `EndGroup()`
    fn end_group(&mut self);

    /// `DrawGroup( int )`
    fn draw_group(&mut self, group_number: i32);

    /// `ChangeGroupColor( int, const COLOR4D& )`
    fn change_group_color(&mut self, group_number: i32, new_color: Color4d);

    /// `ChangeGroupDepth( int, int )`
    fn change_group_depth(&mut self, group_number: i32, depth: i32);

    /// `DeleteGroup( int )`
    fn delete_group(&mut self, group_number: i32);

    /// `ClearCache()`
    fn clear_cache(&mut self);

    // --------------------------------------------
    // Handling the world <-> screen transformation
    // --------------------------------------------

    /// `ComputeWorldScreenMatrix()`
    fn compute_world_screen_matrix(&mut self) {
        self.state_mut().compute_world_screen_matrix();
    }

    /// `GetWorldScreenMatrix()`
    fn get_world_screen_matrix(&self) -> Matrix3x3D {
        self.state().world_screen_matrix
    }

    /// `GetScreenWorldMatrix()`
    fn get_screen_world_matrix(&self) -> Matrix3x3D {
        self.state().screen_world_matrix
    }

    /// `SetWorldScreenMatrix( const MATRIX3x3D& )`
    fn set_world_screen_matrix(&mut self, matrix: Matrix3x3D) {
        self.state_mut().world_screen_matrix = matrix;
    }

    /// `SetWorldUnitLength( double )` — length \[inch\] per one integer.
    fn set_world_unit_length(&mut self, world_unit_length: f64) {
        self.state_mut().world_unit_length = world_unit_length;
    }

    /// `SetScreenSize( const VECTOR2I& )`
    fn set_screen_size(&mut self, size: Vector2I) {
        self.state_mut().screen_size = size;
    }

    /// `SetScreenDPI( double )`
    fn set_screen_dpi(&mut self, screen_dpi: f64) {
        self.state_mut().screen_dpi = screen_dpi;
    }

    /// `SetLookAtPoint( const VECTOR2D& )`
    fn set_look_at_point(&mut self, point: Vector2D) {
        self.state_mut().look_at_point = point;
    }

    /// `SetZoomFactor( double )`
    fn set_zoom_factor(&mut self, zoom_factor: f64) {
        self.state_mut().zoom_factor = zoom_factor;
    }

    /// `SetRotation( double )` — radians.
    fn set_rotation(&mut self, rotation: f64) {
        self.state_mut().rotation = rotation;
    }

    /// `SetDepthRange( const VECTOR2D& )`
    fn set_depth_range(&mut self, depth_range: Vector2D) {
        self.state_mut().depth_range = depth_range;
    }

    /// `GetWorldScale()`
    fn get_world_scale(&self) -> f64 {
        self.state().world_scale
    }

    /// `SetFlip( bool, bool )`
    fn set_flip(&mut self, x_axis: bool, y_axis: bool) {
        self.state_mut().global_flip_x = x_axis;
        self.state_mut().global_flip_y = y_axis;
    }

    /// `IsFlippedX()`
    fn is_flipped_x(&self) -> bool {
        self.state().global_flip_x
    }

    /// `IsFlippedY()`
    fn is_flipped_y(&self) -> bool {
        self.state().global_flip_y
    }

    /// `ToWorld( const VECTOR2D& )` — screen to world coordinates.
    fn to_world(&self, point: Vector2D) -> Vector2D {
        self.state().to_world(point)
    }

    /// `ToScreen( const VECTOR2D& )` — world to screen coordinates.
    fn to_screen(&self, point: Vector2D) -> Vector2D {
        self.state().to_screen(point)
    }

    // ---------------------------
    // Buffer manipulation methods
    // ---------------------------

    /// `SetTarget( RENDER_TARGET )`
    fn set_target(&mut self, target: RenderTarget);

    /// `GetTarget()`
    fn get_target(&self) -> RenderTarget;

    /// `ClearTarget( RENDER_TARGET )`
    fn clear_target(&mut self, target: RenderTarget);

    /// `HasTarget( RENDER_TARGET )` — the Cairo GAL inherits the base
    /// implementation that reports every target as available.
    fn has_target(&mut self, _target: RenderTarget) -> bool {
        true
    }

    /// `SetNegativeDrawMode( bool )` — drawn items subtract from previously
    /// drawn items (Gerber negatives; Cairo `CAIRO_OPERATOR_CLEAR`).
    fn set_negative_draw_mode(&mut self, _set: bool) {}

    /// `StartDiffLayer()`
    fn start_diff_layer(&mut self) {}

    /// `EndDiffLayer()`
    fn end_diff_layer(&mut self) {}

    /// `StartNegativesLayer()`
    fn start_negatives_layer(&mut self) {}

    /// `EndNegativesLayer()`
    fn end_negatives_layer(&mut self) {}

    // -------------
    // Grid methods
    // -------------

    /// `DrawGrid()` — provided: the shared port of
    /// `CAIRO_GAL_BASE::DrawGrid` (cairo_gal.cpp:1828-1949), implemented over
    /// the `draw_grid_*` backend hooks below.
    fn draw_grid(&mut self) {
        crate::grid::draw_grid(self);
    }

    /// `drawAxes( const VECTOR2D&, const VECTOR2D& )` — backend hook
    /// (device-space rendering of the axes cross, in the axes color).
    fn draw_grid_axes(&mut self, start: Vector2D, end: Vector2D);

    /// `drawGridLine( const VECTOR2D&, const VECTOR2D& )` — backend hook.
    fn draw_grid_line(&mut self, start: Vector2D, end: Vector2D);

    /// `drawGridCross( const VECTOR2D& )` — backend hook.
    fn draw_grid_cross(&mut self, point: Vector2D);

    /// `drawGridPoint( const VECTOR2D&, double, double )` — backend hook;
    /// width/height are in device pixels.
    fn draw_grid_point(&mut self, point: Vector2D, width: f64, height: f64);

    /// Backend hook for the DOTS/CROSS grid branch: the Cairo GAL forces
    /// `m_lineWidthIsOdd = true` before the loops (cairo_gal.cpp:1922) so
    /// grid dot positions round to pixel centers.
    fn grid_begin_dots(&mut self) {}

    // -------
    // Cursor
    // -------

    /// `SetGridVisibility( bool )` and friends are plain state accessors —
    /// use [`Gal::state_mut`] (`state().grid_visibility`, `set_grid_size`,
    /// `set_grid_origin`, `grid_color`, `axes_color`, ...).
    ///
    /// `SetCoarseGrid( int )`
    fn set_coarse_grid(&mut self, interval: i32) {
        self.state_mut().grid_tick = interval;
    }

    /// `SetCursorEnabled( bool )`
    fn set_cursor_enabled(&mut self, enabled: bool) {
        self.state_mut().is_cursor_enabled = enabled;
    }

    /// `SetCursorColor( const COLOR4D& )`
    fn set_cursor_color(&mut self, color: Color4d) {
        self.state_mut().cursor_color = color;
    }

    /// `DrawCursor( const VECTOR2D& )` — cursor position in world
    /// coordinates; the Cairo GAL just stores it and blits the crosshair
    /// during `EndDrawing`.
    fn draw_cursor(&mut self, cursor_position: Vector2D) {
        self.state_mut().cursor_position = cursor_position;
    }

    // ----------------
    // Drawing context
    // ----------------

    /// `BeginDrawing()` — must be called for every new frame.
    fn begin_drawing(&mut self);

    /// `EndDrawing()` — composites the buffers and finishes the frame.
    fn end_drawing(&mut self);

    /// `OnGalDisplayOptionsChanged` / `updatedGalDisplayOptions` — install a
    /// new set of display options. Returns true if something changed that
    /// requires a refresh.
    fn update_display_options(&mut self, options: &GalDisplayOptions) -> bool {
        self.state_mut().options = options.clone();
        self.state_mut().updated_gal_display_options()
    }
}
