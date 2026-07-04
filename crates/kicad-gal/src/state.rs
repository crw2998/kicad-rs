//! The `KIGFX::GAL` base-class state and its non-virtual logic.
//!
//! Port of the data members of `include/gal/graphics_abstraction_layer.h`
//! (lines 1151-1214) and the member functions of
//! `common/gal/graphics_abstraction_layer.cpp`. Backends embed a [`GalState`]
//! and expose it through [`crate::Gal::state`] / [`crate::Gal::state_mut`];
//! the trait's provided methods implement the C++ base-class accessors on top
//! of it.

use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign};
use kicad_font::TextAttributes;
use kicad_math::util::kiround_i32;
use kicad_math::{Box2D, Vector2D, Vector2I};
use kicad_settings::color4d::Color4d;

use crate::definitions::{MAX_DEPTH, MIN_DEPTH};
use crate::gal_display_options::{CrossHairMode, GalDisplayOptions, GridSnapping, GridStyle};
use crate::matrix3x3::Matrix3x3D;

/// The state shared by every GAL backend (the `KIGFX::GAL` data members).
#[derive(Debug, Clone)]
pub struct GalState {
    /// `m_options` — snapshot of the display options this GAL was last
    /// updated with (the C++ holds a reference to a shared observable).
    pub options: GalDisplayOptions,

    /// `m_screenSize` — screen size in pixels.
    pub screen_size: Vector2I,

    /// `m_worldUnitLength` — the unit length of world coordinates \[inch\].
    pub world_unit_length: f64,
    /// `m_screenDPI` — dots per inch of the screen.
    pub screen_dpi: f64,
    /// `m_lookAtPoint` — point to be looked at in world space.
    pub look_at_point: Vector2D,

    /// `m_zoomFactor`
    pub zoom_factor: f64,
    /// `m_rotation` — rotation transformation (radians).
    pub rotation: f64,
    /// `m_worldScreenMatrix` — world transformation.
    pub world_screen_matrix: Matrix3x3D,
    /// `m_screenWorldMatrix` — screen transformation.
    pub screen_world_matrix: Matrix3x3D,
    /// `m_worldScale` — the scale factor world->screen.
    pub world_scale: f64,
    /// `COMMON_SETTINGS::m_Appearance.zoom_correction_factor` (default 1.0,
    /// `common/settings/common_settings.cpp:124`); factored into
    /// `computeWorldScale()` in the C++ via `PgmOrNull()`.
    pub zoom_correction_factor: f64,

    /// `m_globalFlipX`
    pub global_flip_x: bool,
    /// `m_globalFlipY`
    pub global_flip_y: bool,

    /// `m_lineWidth`
    pub line_width: f32,
    /// `m_minLineWidth` — minimum line width in pixels.
    pub min_line_width: f32,

    /// `m_isFillEnabled`
    pub is_fill_enabled: bool,
    /// `m_isStrokeEnabled`
    pub is_stroke_enabled: bool,

    /// `m_fillColor`
    pub fill_color: Color4d,
    /// `m_strokeColor`
    pub stroke_color: Color4d,
    /// `m_clearColor`
    pub clear_color: Color4d,
    /// `m_hoverColor`
    pub hover_color: Color4d,

    /// `m_layerDepth`
    pub layer_depth: f64,
    /// `m_depthRange` — x = min depth (closest), y = max depth (farthest).
    pub depth_range: Vector2D,

    // Grid settings.
    /// `m_gridVisibility`
    pub grid_visibility: bool,
    /// `m_gridStyle`
    pub grid_style: GridStyle,
    /// `m_gridSize`
    pub grid_size: Vector2D,
    /// `m_gridOrigin`
    pub grid_origin: Vector2D,
    /// `m_gridOffset`
    pub grid_offset: Vector2D,
    /// `m_gridColor`
    pub grid_color: Color4d,
    /// `m_axesColor`
    pub axes_color: Color4d,
    /// `m_axesEnabled`
    pub axes_enabled: bool,
    /// `m_gridTick`
    pub grid_tick: i32,
    /// `m_gridLineWidth`
    pub grid_line_width: f32,
    /// `m_gridMinSpacing`
    pub grid_min_spacing: i32,

    // Cursor settings.
    /// `m_isCursorEnabled`
    pub is_cursor_enabled: bool,
    /// `m_forceDisplayCursor`
    pub force_display_cursor: bool,
    /// `m_cursorColor`
    pub cursor_color: Color4d,
    /// `m_crossHairMode`
    pub cross_hair_mode: CrossHairMode,
    /// `m_cursorPosition` — current cursor position (world coordinates).
    pub cursor_position: Vector2D,

    /// `m_attributes` (text attributes).
    pub attributes: TextAttributes,
}

impl GalState {
    /// `GAL::GAL( GAL_DISPLAY_OPTIONS& )`
    /// (`common/gal/graphics_abstraction_layer.cpp:43-98`).
    pub fn new(options: GalDisplayOptions) -> Self {
        let mut state = GalState {
            options,
            screen_size: Vector2I::new(0, 0),
            world_unit_length: 0.0,
            screen_dpi: 0.0,
            look_at_point: Vector2D::new(0.0, 0.0),
            zoom_factor: 1.0,
            rotation: 0.0,
            // NOTE(kicad parity): MATRIX3x3 default-constructs to all-zero;
            // the matrices are only valid after ComputeWorldScreenMatrix().
            world_screen_matrix: Matrix3x3D::default(),
            screen_world_matrix: Matrix3x3D::default(),
            world_scale: 0.0,
            zoom_correction_factor: 1.0,
            global_flip_x: false,
            global_flip_y: false,
            line_width: 1.0,
            min_line_width: 1.0,
            is_fill_enabled: false,
            is_stroke_enabled: true,
            fill_color: Color4d::new(0.0, 0.0, 0.0, 0.0),
            stroke_color: Color4d::new(1.0, 1.0, 1.0, 1.0),
            // COLOR4D() default-constructs to opaque black (color4d.h:108).
            clear_color: Color4d::new(0.0, 0.0, 0.0, 1.0),
            hover_color: Color4d::new(0.0, 0.0, 0.0, 1.0),
            layer_depth: 0.0,
            depth_range: Vector2D::new(f64::from(MIN_DEPTH), f64::from(MAX_DEPTH)),
            grid_visibility: true,
            grid_style: GridStyle::Lines,
            grid_size: Vector2D::new(0.0, 0.0),
            grid_origin: Vector2D::new(0.0, 0.0),
            grid_offset: Vector2D::new(0.0, 0.0),
            grid_color: Color4d::new(0.0, 0.0, 0.0, 1.0),
            axes_color: Color4d::new(0.0, 0.0, 0.0, 1.0),
            axes_enabled: false,
            grid_tick: 10,
            grid_line_width: 0.5,
            grid_min_spacing: 10,
            is_cursor_enabled: false,
            force_display_cursor: false,
            cursor_color: Color4d::new(1.0, 1.0, 1.0, 1.0),
            cross_hair_mode: CrossHairMode::SmallCross,
            cursor_position: Vector2D::new(0.0, 0.0),
            attributes: TextAttributes::default(),
        };

        // This value for SetWorldUnitLength is only suitable for Pcbnew:
        // 1 nm expressed in inches.
        state.world_unit_length = 1e-9 / 0.0254;

        // `ADVANCED_CFG::m_ScreenDPI` default (`common/advanced_config.cpp:344`).
        state.screen_dpi = 91.0;

        state.compute_world_scale();
        state.reset_text_attributes();
        state
    }

    /// `GAL::computeWorldScale()`
    /// (`include/gal/graphics_abstraction_layer.h:1090-1098`).
    pub fn compute_world_scale(&mut self) {
        self.world_scale = self.screen_dpi * self.world_unit_length * self.zoom_factor;
        self.world_scale *= self.zoom_correction_factor;
    }

    /// `GAL::ComputeWorldScreenMatrix()`
    /// (`common/gal/graphics_abstraction_layer.cpp:200-227`).
    pub fn compute_world_screen_matrix(&mut self) {
        self.compute_world_scale();

        let mut translation = Matrix3x3D::identity();
        // We're deliberately dividing integers to avoid fractional pixel
        // offsets.
        translation.set_translation(Vector2D::new(
            f64::from(self.screen_size.x / 2),
            f64::from(self.screen_size.y / 2),
        ));

        let mut rotate = Matrix3x3D::identity();
        rotate.set_rotation(self.rotation);

        let mut scale = Matrix3x3D::identity();
        scale.set_scale(Vector2D::new(self.world_scale, self.world_scale));

        let mut flip = Matrix3x3D::identity();
        flip.set_scale(Vector2D::new(
            if self.global_flip_x { -1.0 } else { 1.0 },
            if self.global_flip_y { -1.0 } else { 1.0 },
        ));

        let mut lookat = Matrix3x3D::identity();
        lookat.set_translation(-self.look_at_point);

        self.world_screen_matrix = translation * rotate * flip * scale * lookat;
        self.screen_world_matrix = self.world_screen_matrix.inverse();
    }

    /// `GAL::GetVisibleWorldExtents()`
    /// (`common/gal/graphics_abstraction_layer.cpp:230-242`).
    pub fn visible_world_extents(&self) -> Box2D {
        let matrix = &self.screen_world_matrix;

        let half_size = Vector2D::new(
            matrix.get_scale().x * f64::from(self.screen_size.x) * 0.5,
            matrix.get_scale().y * f64::from(self.screen_size.y) * 0.5,
        );

        let mut extents = Box2D::new(Vector2D::new(0.0, 0.0), Vector2D::new(0.0, 0.0));
        extents.set_origin(self.look_at_point - half_size);
        extents.set_size((half_size * 2.0).x, (half_size * 2.0).y);
        extents
    }

    /// `GAL::computeMinGridSpacing()`
    /// (`common/gal/graphics_abstraction_layer.cpp:245-250`).
    pub fn compute_min_grid_spacing(&self) -> f64 {
        f64::from(self.grid_min_spacing)
    }

    /// `GAL::GetGridPoint( const VECTOR2D& )`
    /// (`common/gal/graphics_abstraction_layer.cpp:253-272`, the live `#else`
    /// branch).
    pub fn get_grid_point(&self, point: Vector2D) -> Vector2D {
        // If grid size == 0.0 there is no grid, so use the point itself as
        // the grid reference position.
        let cx = if self.grid_size.x > 0.0 {
            f64::from(kiround_i32((point.x - self.grid_offset.x) / self.grid_size.x))
                * self.grid_size.x
                + self.grid_offset.x
        } else {
            point.x
        };
        let cy = if self.grid_size.y > 0.0 {
            f64::from(kiround_i32((point.y - self.grid_offset.y) / self.grid_size.y))
                * self.grid_size.y
                + self.grid_offset.y
        } else {
            point.y
        };

        Vector2D::new(cx, cy)
    }

    /// `GAL::GetVisibleGridSize()`
    /// (`include/gal/graphics_abstraction_layer.h:902-921`).
    pub fn get_visible_grid_size(&self) -> Vector2D {
        let mut grid_screen_size = self.grid_size;
        grid_screen_size.x = grid_screen_size.x.max(100.0);
        grid_screen_size.y = grid_screen_size.y.max(100.0);

        let mut grid_threshold = self.compute_min_grid_spacing() / self.world_scale;

        if self.grid_style == GridStyle::SmallCross {
            grid_threshold *= 2.0;
        }

        // If we cannot display the grid density, scale down by a tick size
        // and try again. Eventually, we get some representation of the grid.
        while grid_screen_size.x.min(grid_screen_size.y) <= grid_threshold {
            grid_screen_size = grid_screen_size * f64::from(self.grid_tick);
        }

        grid_screen_size
    }

    /// `GAL::SetGridOrigin( const VECTOR2D& )`
    /// (`include/gal/graphics_abstraction_layer.h:850-863`).
    pub fn set_grid_origin(&mut self, grid_origin: Vector2D) {
        self.grid_origin = grid_origin;

        if self.grid_size.x == 0.0 || self.grid_size.y == 0.0 {
            self.grid_offset = Vector2D::new(0.0, 0.0);
        } else {
            // The C++ casts to `long` before the modulo.
            self.grid_offset = Vector2D::new(
                ((self.grid_origin.x as i64) % (self.grid_size.x as i64)) as f64,
                ((self.grid_origin.y as i64) % (self.grid_size.y as i64)) as f64,
            );
        }
    }

    /// `GAL::SetGridSize( const VECTOR2D& )`
    /// (`include/gal/graphics_abstraction_layer.h:875-885`).
    pub fn set_grid_size(&mut self, grid_size: Vector2D) {
        self.grid_size = grid_size;

        // Avoid stupid grid size values: a grid size should be >= 1 in
        // internal units.
        self.grid_size.x = self.grid_size.x.max(1.0);
        self.grid_size.y = self.grid_size.y.max(1.0);

        self.grid_offset = Vector2D::new(
            ((self.grid_origin.x as i64) % (self.grid_size.x as i64)) as f64,
            ((self.grid_origin.y as i64) % (self.grid_size.y as i64)) as f64,
        );
    }

    /// `GAL::GetGridSnapping()`
    /// (`include/gal/graphics_abstraction_layer.h:839-843`).
    pub fn get_grid_snapping(&self) -> bool {
        self.options.grid_snapping == GridSnapping::Always
            || (self.grid_visibility && self.options.grid_snapping == GridSnapping::WithGrid)
    }

    /// `GAL::SetLayerDepth( double )` — the `wxCHECK` guards make an
    /// out-of-range depth a silent no-op
    /// (`include/gal/graphics_abstraction_layer.h:468-476`).
    pub fn set_layer_depth(&mut self, layer_depth: f64) {
        if layer_depth > self.depth_range.y || layer_depth < self.depth_range.x {
            return;
        }
        self.layer_depth = layer_depth;
    }

    /// `GAL::AdvanceDepth()`
    /// (`include/gal/graphics_abstraction_layer.h:485-488`).
    pub fn advance_depth(&mut self) {
        self.set_layer_depth(self.layer_depth - 0.1);
    }

    /// `GAL::ResetTextAttributes()`
    /// (`common/gal/graphics_abstraction_layer.cpp:184-197`).
    pub fn reset_text_attributes(&mut self) {
        // Tiny but non-zero - this will always need setting; there is no
        // built-in default.
        self.attributes.size = Vector2I::new(1, 1);
        self.attributes.halign = GrTextHAlign::Center;
        self.attributes.valign = GrTextVAlign::Center;
        self.attributes.bold = false;
        self.attributes.italic = false;
        self.attributes.underlined = false;
        self.attributes.mirrored = false;
    }

    /// `GAL::ToWorld( const VECTOR2D& )`.
    pub fn to_world(&self, point: Vector2D) -> Vector2D {
        self.screen_world_matrix * point
    }

    /// `GAL::ToScreen( const VECTOR2D& )`.
    pub fn to_screen(&self, point: Vector2D) -> Vector2D {
        self.world_screen_matrix * point
    }

    /// `GAL::getCursorColor()`
    /// (`common/gal/graphics_abstraction_layer.cpp:285-295`).
    pub fn get_cursor_color(&self) -> Color4d {
        let mut color = self.cursor_color;

        // Dim the cursor if it's only on because it was forced (this helps
        // provide a hint for active tools).
        if !self.is_cursor_enabled {
            color.a *= 0.5;
        }

        color
    }

    /// `GAL::IsCursorEnabled()`
    /// (`include/gal/graphics_abstraction_layer.h:1027-1030`).
    pub fn is_cursor_shown(&self) -> bool {
        self.is_cursor_enabled || self.force_display_cursor
    }

    /// `GAL::updatedGalDisplayOptions( const GAL_DISPLAY_OPTIONS& )`
    /// (`common/gal/graphics_abstraction_layer.cpp:139-181`). `self.options`
    /// must already hold the new values (the C++ observer reads the shared,
    /// already-updated `m_options`).
    pub fn updated_gal_display_options(&mut self) -> bool {
        let mut refresh = false;

        if self.options.grid_style != self.grid_style {
            self.grid_style = self.options.grid_style;
            refresh = true;
        }

        // NOTE(kicad parity): the C++ compares the *raw* option against the
        // *derived* member (scale * width + 0.25), so this recomputes on
        // every update whenever the two differ; ported bug-for-bug.
        if self.options.grid_line_width != f64::from(self.grid_line_width) {
            self.grid_line_width =
                (self.options.scale_factor * self.options.grid_line_width + 0.25) as f32;
            refresh = true;
        }

        if self.options.grid_min_spacing != f64::from(self.grid_min_spacing) {
            // NOTE(kicad parity): `m_gridMinSpacing` is an int member fed
            // from a double option; the C++ implicit conversion truncates.
            self.grid_min_spacing = self.options.grid_min_spacing as i32;
            refresh = true;
        }

        if self.options.axes_enabled != self.axes_enabled {
            self.axes_enabled = self.options.axes_enabled;
            refresh = true;
        }

        if self.options.force_display_cursor != self.force_display_cursor {
            self.force_display_cursor = self.options.force_display_cursor;
            refresh = true;
        }

        if self.options.cross_hair_mode != self.cross_hair_mode {
            self.cross_hair_mode = self.options.cross_hair_mode;
            refresh = true;
        }

        refresh
    }
}
