//! `GERBER_PLOTTER` — port of `common/plotters/GERBER_plotter.cpp`,
//! `include/plotters/plotter_gerber.h`, `include/plotters/gbr_plotter_apertures.h`
//! and `include/plotters/gbr_plotter_aperture_macros.h`.
//!
//! RS-274X is emitted with KiCad's own printf-style formatting (see the
//! crate-level docs for the gerber-types decision).

use std::fmt::Write as _;

use kicad_core::kiround;
use kicad_font::font::Font;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_font::FontMetrics;
use kicad_math::trigo::rotate_point;
use kicad_math::{
    EdaAngle, ShapeArc, ShapeLineChain, ShapePolySet, Vector2D, Vector2I, ANGLE_0, ANGLE_180,
    ANGLE_90,
};

use crate::convert_shapes::{transform_round_chamfered_rect_to_polygon, ErrorLoc};
use crate::gbr_metadata::{format_net_attribute, GbrApertureAttrib, GbrMetadata};
use crate::plotter::{base_poly_arc, base_text, base_thick_arc, base_thick_poly, Plotter, PlotterState};
use crate::types::{
    Color4D, FillType, LineStyle, PlotData, PlotFormat, DO_NOT_SET_LINE_WIDTH,
    USE_DEFAULT_LINE_WIDTH,
};

// ---------------------------------------------------------------------------
// Aperture macro definitions (gbr_plotter_aperture_macros.h)
// ---------------------------------------------------------------------------

pub const APER_MACRO_ROUNDRECT_NAME: &str = "RoundRect";

pub const APER_MACRO_ROUNDRECT_HEADER: &str = "%AMRoundRect*\n\
0 Rectangle with rounded corners*\n\
0 $1 Rounding radius*\n\
0 $2 $3 $4 $5 $6 $7 $8 $9 X,Y pos of 4 corners*\n\
0 Add a 4 corners polygon primitive as box body*\n\
4,1,4,$2,$3,$4,$5,$6,$7,$8,$9,$2,$3,0*\n\
0 Add four circle primitives for the rounded corners*\n\
1,1,$1+$1,$2,$3*\n\
1,1,$1+$1,$4,$5*\n\
1,1,$1+$1,$6,$7*\n\
1,1,$1+$1,$8,$9*\n\
0 Add four rect primitives between the rounded corners*\n\
20,1,$1+$1,$2,$3,$4,$5,0*\n\
20,1,$1+$1,$4,$5,$6,$7,0*\n\
20,1,$1+$1,$6,$7,$8,$9,0*\n\
20,1,$1+$1,$8,$9,$2,$3,0*%\n";

pub const APER_MACRO_ROT_RECT_NAME: &str = "RotRect";

pub const APER_MACRO_ROT_RECT_HEADER: &str = "%AMRotRect*\n\
0 Rectangle, with rotation*\n\
0 The origin of the aperture is its center*\n\
0 $1 length*\n\
0 $2 width*\n\
0 $3 Rotation angle, in degrees counterclockwise*\n\
0 Add horizontal line*\n\
21,1,$1,$2,0,0,$3*%\n";

pub const APER_MACRO_SHAPE_OVAL_NAME: &str = "HorizOval";

pub const APER_MACRO_SHAPE_OVAL_HEADER: &str = "%AMHorizOval*\n\
0 Thick line with rounded ends*\n\
0 $1 width*\n\
0 $2 $3 position (X,Y) of the first rounded end (center of the circle)*\n\
0 $4 $5 position (X,Y) of the second rounded end (center of the circle)*\n\
0 Add line between two ends*\n\
20,1,$1,$2,$3,$4,$5,0*\n\
0 Add two circle primitives to create the rounded ends*\n\
1,1,$1,$2,$3*\n\
1,1,$1,$4,$5*%\n";

pub const APER_MACRO_OUTLINE4P_NAME: &str = "Outline4P";

pub const APER_MACRO_OUTLINE4P_HEADER: &str = "%AMOutline4P*\n\
0 Free polygon, 4 corners , with rotation*\n\
0 The origin of the aperture is its center*\n\
0 number of corners: always 4*\n\
0 $1 to $8 corner X, Y*\n\
0 $9 Rotation angle, in degrees counterclockwise*\n\
0 create outline with 4 corners*\n\
4,1,4,$1,$2,$3,$4,$5,$6,$7,$8,$1,$2,$9*%\n";

pub const APER_MACRO_OUTLINE5P_NAME: &str = "Outline5P";

pub const APER_MACRO_OUTLINE5P_HEADER: &str = "%AMOutline5P*\n\
0 Free polygon, 5 corners , with rotation*\n\
0 The origin of the aperture is its center*\n\
0 number of corners: always 5*\n\
0 $1 to $10 corner X, Y*\n\
0 $11 Rotation angle, in degrees counterclockwise*\n\
0 create outline with 5 corners*\n\
4,1,5,$1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$1,$2,$11*%\n";

pub const APER_MACRO_OUTLINE6P_NAME: &str = "Outline6P";

pub const APER_MACRO_OUTLINE6P_HEADER: &str = "%AMOutline6P*\n\
0 Free polygon, 6 corners , with rotation*\n\
0 The origin of the aperture is its center*\n\
0 number of corners: always 6*\n\
0 $1 to $12 corner X, Y*\n\
0 $13 Rotation angle, in degrees counterclockwise*\n\
0 create outline with 6 corners*\n\
4,1,6,$1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$1,$2,$13*%\n";

pub const APER_MACRO_OUTLINE7P_NAME: &str = "Outline7P";

pub const APER_MACRO_OUTLINE7P_HEADER: &str = "%AMOutline7P*\n\
0 Free polygon, 7 corners , with rotation*\n\
0 The origin of the aperture is its center*\n\
0 number of corners: always 7*\n\
0 $1 to $14 corner X, Y*\n\
0 $15 Rotation angle, in degrees counterclockwise*\n\
0 create outline with 7 corners*\n\
4,1,7,$1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$1,$2,$15*%\n";

pub const APER_MACRO_OUTLINE8P_NAME: &str = "Outline8P";

pub const APER_MACRO_OUTLINE8P_HEADER: &str = "%AMOutline8P*\n\
0 Free polygon, 8 corners , with rotation*\n\
0 The origin of the aperture is its center*\n\
0 number of corners: always 8*\n\
0 $1 to $16 corner X, Y*\n\
0 $17 Rotation angle, in degrees counterclockwise*\n\
0 create outline with 8 corners*\n\
4,1,8,$1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$1,$2,$17*%\n";

/// `FIRST_DCODE_VALUE` boundary: D_CODE < 10 is a command, >= 10 is a tool.
pub const FIRST_DCODE_VALUE: i32 = 10;

/// `GBR_MACRO_FOR_CUSTOM_PAD_MAX_CORNER_COUNT` (`GERBER_plotter.cpp:66`).
const GBR_MACRO_FOR_CUSTOM_PAD_MAX_CORNER_COUNT: usize = 4990;
const AM_FREEPOLY_BASENAME: &str = "FreePoly";

// ---------------------------------------------------------------------------
// APERTURE (gbr_plotter_apertures.h)
// ---------------------------------------------------------------------------

/// `APERTURE::APERTURE_TYPE` (`gbr_plotter_apertures.h:47`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApertureType {
    /// round aperture, to flash pads
    Circle,
    /// rect aperture, to flash pads
    Rect,
    /// round aperture, to plot lines
    Plotting,
    /// oval aperture, to flash pads
    Oval,
    /// Regular polygon (n vertices, n = 3 .. 12, with rotation)
    RegularPoly(i32),
    /// Aperture macro for round rect pads
    AmRoundRect,
    /// Aperture macro for rotated rect pads
    AmRotRect,
    /// Aperture macro for outline polygons with 4..8 corners
    AperMacroOutline(i32),
    /// Aperture macro for rotated oval pads
    AmRotatedOval,
    /// Aperture macro for a free polygon
    AmFreePolygon,
}

/// `APERTURE` (`gbr_plotter_apertures.h:44`).
#[derive(Debug, Clone)]
pub struct Aperture {
    pub aperture_type: ApertureType,
    /// horiz and vert size
    pub size: Vector2I,
    /// list of corners for polygon shape
    pub corners: Vec<Vector2I>,
    /// radius for polygon and round rect shape
    pub radius: i32,
    /// rotation in degrees
    pub rotation: EdaAngle,
    /// code number ( >= 10 )
    pub dcode: i32,
    /// the attribute attached to this aperture (`GbrApertureAttrib::as_int`)
    pub aperture_attribute: i32,
    pub custom_attribute: String,
}

impl Aperture {
    /// `APERTURE::GetDiameter` (`gbr_plotter_apertures.h:91`).
    pub fn get_diameter(&self) -> i32 {
        // For round primitive, the diameter is the m_Size.x or m_Size.y
        if matches!(self.aperture_type, ApertureType::Circle | ApertureType::Plotting) {
            return self.size.x;
        }

        // For rounded shapes (macro apertures), return m_Radius * 2
        self.radius * 2
    }

    /// `APERTURE::GetRegPolyVerticeCount`.
    pub fn get_reg_poly_vertice_count(&self) -> i32 {
        match self.aperture_type {
            ApertureType::RegularPoly(n) => n,
            _ => 0,
        }
    }
}

/// A helper function to compare 2 polygons (`GERBER_plotter.cpp:74`):
/// polygons are similar if they have the same number of vertices and each
/// vertex coordinate differs by no more than 2 IU.
fn poly_compare(polygon: &[Vector2I], test_polygon: &[Vector2I]) -> bool {
    if test_polygon.len() != polygon.len() {
        return false;
    }

    const MARGIN: i32 = 2;

    for (a, b) in polygon.iter().zip(test_polygon.iter()) {
        if (a.x - b.x).abs() > MARGIN || (a.y - b.y).abs() > MARGIN {
            return false;
        }
    }

    true
}

/// `APER_MACRO_FREEPOLY` (`gbr_plotter_apertures.h:152`).
#[derive(Debug, Clone)]
struct AperMacroFreepoly {
    corners: Vec<Vector2I>,
    id: usize,
}

impl AperMacroFreepoly {
    /// `APER_MACRO_FREEPOLY::Format` (`GERBER_plotter.cpp:1864`).
    fn format(&self, out: &mut String, iu_2_gbr_macro_unit: f64) {
        // Write aperture header
        let _ = writeln!(out, "%AM{}{}*", AM_FREEPOLY_BASENAME, self.id);
        let _ = write!(out, "4,1,{},", self.corners.len());

        // Insert a newline after curr_line_count_max coordinates.
        let mut curr_line_corner_count = 0;
        const CURR_LINE_COUNT_MAX: i32 = 20;

        for ii in 0..=self.corners.len() {
            let jj = if ii >= self.corners.len() { 0 } else { ii };

            // Note: parameter values are always mm or inches
            let _ = write!(
                out,
                "{:.6},{:.6},",
                self.corners[jj].x as f64 * iu_2_gbr_macro_unit,
                -self.corners[jj].y as f64 * iu_2_gbr_macro_unit
            );

            curr_line_corner_count += 1;

            if curr_line_corner_count >= CURR_LINE_COUNT_MAX {
                let _ = writeln!(out);
                curr_line_corner_count = 0;
            }
        }

        // output rotation parameter
        let _ = writeln!(out, "$1*%");
    }
}

/// `APER_MACRO_FREEPOLY_LIST` (`gbr_plotter_apertures.h:183`).
#[derive(Debug, Clone, Default)]
struct AperMacroFreepolyList {
    list: Vec<AperMacroFreepoly>,
}

impl AperMacroFreepolyList {
    fn clear(&mut self) {
        self.list.clear();
    }

    fn am_count(&self) -> usize {
        self.list.len()
    }

    fn append(&mut self, polygon: &[Vector2I]) {
        let id = self.am_count();
        self.list.push(AperMacroFreepoly { corners: polygon.to_vec(), id });
    }

    fn find_am(&self, polygon: &[Vector2I]) -> Option<usize> {
        self.list.iter().position(|am| poly_compare(&am.corners, polygon))
    }

    fn format(&self, out: &mut String, iu_2_gbr_macro_unit: f64) {
        for am in &self.list {
            am.format(out, iu_2_gbr_macro_unit);
        }
    }
}

// ---------------------------------------------------------------------------
// GERBER_PLOTTER
// ---------------------------------------------------------------------------

/// `GERBER_PLOTTER` (`plotter_gerber.h:29`).
pub struct GerberPlotter {
    st: PlotterState,
    /// Plot body, written between `start_plot` and `end_plot` (the C++ work
    /// file).  `end_plot()` splices the aperture definitions into it.
    work: String,
    /// Final output, available after `end_plot()`.
    final_out: Vec<u8>,

    /// The attributes dictionary created/modified by %TO commands.
    object_attributes_dictionary: String,
    /// The last aperture attribute generated.
    aperture_attribute: i32,

    apertures: Vec<Aperture>,
    current_aperture_idx: Option<usize>,

    has_aperture_round_rect: bool,
    has_aperture_rot_oval: bool,
    has_aperture_rot_rect: bool,
    has_aperture_outline_4p: bool,
    has_aperture_chamfered_rect: bool,

    gerber_unit_inch: bool,
    gerber_unit_fmt: i32,
    gerber_disable_apert_macros: bool,
    use_x2_format: bool,
    use_net_attributes: bool,

    am_freepoly_list: AperMacroFreepolyList,
}

impl Default for GerberPlotter {
    fn default() -> Self {
        Self::new()
    }
}

impl GerberPlotter {
    /// `GERBER_PLOTTER::GERBER_PLOTTER` (`GERBER_plotter.cpp:94`).
    pub fn new() -> Self {
        GerberPlotter {
            st: PlotterState::default(),
            work: String::new(),
            final_out: Vec::new(),
            object_attributes_dictionary: String::new(),
            aperture_attribute: 0,
            apertures: Vec::new(),
            current_aperture_idx: None,
            has_aperture_round_rect: false,
            has_aperture_rot_oval: false,
            has_aperture_rot_rect: false,
            has_aperture_outline_4p: false,
            has_aperture_chamfered_rect: false,
            gerber_unit_inch: false,
            gerber_unit_fmt: 6,
            gerber_disable_apert_macros: false,
            use_x2_format: true,
            use_net_attributes: true,
            am_freepoly_list: AperMacroFreepolyList::default(),
        }
    }

    pub fn get_default_file_extension() -> &'static str {
        "gbr"
    }

    /// `UseX2format`.
    pub fn use_x2_format(&mut self, enable: bool) {
        self.use_x2_format = enable;
    }

    /// `UseX2NetAttributes`.
    pub fn use_x2_net_attributes(&mut self, enable: bool) {
        self.use_net_attributes = enable;
    }

    /// `DisableApertMacros`.
    pub fn disable_apert_macros(&mut self, disable: bool) {
        self.gerber_disable_apert_macros = disable;
    }

    /// The produced bytes (valid after `end_plot()`).
    pub fn output(&self) -> &[u8] {
        &self.final_out
    }

    pub fn into_output(self) -> Vec<u8> {
        self.final_out
    }

    /// The aperture table (for tests).
    pub fn apertures(&self) -> &[Aperture] {
        &self.apertures
    }

    /// `GERBER_PLOTTER::emitDcode` (`GERBER_plotter.cpp:158`).
    fn emit_dcode(&mut self, pt: Vector2D, dcode: i32) {
        let _ = writeln!(self.work, "X{}Y{}D{:02}*", kiround(pt.x), kiround(pt.y), dcode);
    }

    /// `GERBER_PLOTTER::ClearAllAttributes` (`GERBER_plotter.cpp:164`).
    pub fn clear_all_attributes(&mut self) {
        // Remove all attributes from object attributes dictionary (TO. and TA commands)
        if self.use_x2_format {
            let _ = writeln!(self.work, "%TD*%");
        } else {
            let _ = writeln!(self.work, "G04 #@! TD*");
        }

        self.object_attributes_dictionary.clear();
    }

    /// `GERBER_PLOTTER::clearNetAttribute` (`GERBER_plotter.cpp:176`).
    fn clear_net_attribute(&mut self) {
        // disable a Gerber net attribute (exists only in X2 with net attributes mode).
        if self.object_attributes_dictionary.is_empty() {
            return;
        }

        if self.use_x2_format {
            let _ = writeln!(self.work, "%TD*%");
        } else {
            let _ = writeln!(self.work, "G04 #@! TD*");
        }

        self.object_attributes_dictionary.clear();
    }

    /// `GERBER_PLOTTER::formatNetAttribute` (`GERBER_plotter.cpp:206`).
    fn format_net_attribute(&mut self, data: Option<&PlotData>) {
        let Some(metadata) = data.and_then(|d| d.gerber()) else { return };

        if !self.use_net_attributes {
            return;
        }

        let use_x1_structured_comment = !self.use_x2_format;

        let Some((short_attribute_string, clear_dict)) = format_net_attribute(
            &mut self.object_attributes_dictionary,
            &metadata.netlist_metadata,
            use_x1_structured_comment,
        ) else {
            return;
        };

        if clear_dict {
            // NOTE(kicad parity): GERBER_PLOTTER::formatNetAttribute calls
            // clearNetAttribute() *after* FormatNetAttribute() already
            // replaced the dictionary, so the %TD*% reset is emitted and the
            // freshly stored dictionary is wiped again; the next object will
            // re-emit its attributes.  We mirror that behaviour.
            self.clear_net_attribute();
        }

        if !short_attribute_string.is_empty() {
            let _ = write!(self.work, "{}", short_attribute_string);
        }

        if self.use_x2_format && !metadata.netlist_metadata.extra_data.is_empty() {
            let _ = write!(self.work, "{}", metadata.netlist_metadata.extra_data);
        }
    }

    /// `GERBER_PLOTTER::GetOrCreateAperture` (size based)
    /// (`GERBER_plotter.cpp:424`).
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_create_aperture(
        &mut self,
        size: Vector2I,
        radius: i32,
        rotation: EdaAngle,
        aperture_type: ApertureType,
        aperture_attribute: i32,
        custom_attribute: &str,
    ) -> usize {
        let mut last_d_code = 9;

        // Search an existing aperture
        for (idx, tool) in self.apertures.iter().enumerate() {
            last_d_code = tool.dcode;

            if tool.aperture_type == aperture_type
                && tool.size == size
                && tool.radius == radius
                && tool.rotation == rotation
                && tool.aperture_attribute == aperture_attribute
                && tool.custom_attribute == custom_attribute
            {
                return idx;
            }
        }

        // Allocate a new aperture
        self.apertures.push(Aperture {
            size,
            aperture_type,
            corners: Vec::new(),
            radius,
            rotation,
            dcode: last_d_code + 1,
            aperture_attribute,
            custom_attribute: custom_attribute.to_owned(),
        });

        self.apertures.len() - 1
    }

    /// `GERBER_PLOTTER::GetOrCreateAperture` (corner list based)
    /// (`GERBER_plotter.cpp:462`).
    pub fn get_or_create_aperture_corners(
        &mut self,
        corners: &[Vector2I],
        rotation: EdaAngle,
        aperture_type: ApertureType,
        aperture_attribute: i32,
        custom_attribute: &str,
    ) -> usize {
        let mut last_d_code = 9;

        // For AM_FREE_POLYGON aperture macros, we need to create the macro
        // on the fly.
        if aperture_type == ApertureType::AmFreePolygon
            && self.am_freepoly_list.find_am(corners).is_none()
        {
            self.am_freepoly_list.append(corners);
        }

        // Search an existing aperture
        for (idx, tool) in self.apertures.iter().enumerate() {
            last_d_code = tool.dcode;

            if tool.aperture_type == aperture_type
                && tool.corners.len() == corners.len()
                && tool.rotation == rotation
                && tool.aperture_attribute == aperture_attribute
                && tool.custom_attribute == custom_attribute
                && poly_compare(&tool.corners, corners)
            {
                return idx;
            }
        }

        // Allocate a new aperture
        self.apertures.push(Aperture {
            corners: corners.to_vec(),
            size: Vector2I::new(0, 0), // Not used
            aperture_type,
            radius: 0, // Not used
            rotation,
            dcode: last_d_code + 1,
            aperture_attribute,
            custom_attribute: custom_attribute.to_owned(),
        });

        self.apertures.len() - 1
    }

    /// `GERBER_PLOTTER::selectAperture` (`GERBER_plotter.cpp:518`).
    #[allow(clippy::too_many_arguments)]
    fn select_aperture(
        &mut self,
        size: Vector2I,
        radius: i32,
        rotation: EdaAngle,
        aperture_type: ApertureType,
        aperture_attribute: i32,
        custom_attribute: &str,
    ) {
        let change = match self.current_aperture_idx {
            None => true,
            Some(idx) => {
                let tool = &self.apertures[idx];
                tool.aperture_type != aperture_type
                    || tool.size != size
                    || tool.radius != radius
                    || tool.rotation != rotation
                    || tool.aperture_attribute != aperture_attribute
                    || tool.custom_attribute != custom_attribute
            }
        };

        if change {
            // Pick an existing aperture or create a new one
            let idx = self.get_or_create_aperture(
                size,
                radius,
                rotation,
                aperture_type,
                aperture_attribute,
                custom_attribute,
            );
            self.current_aperture_idx = Some(idx);
            let _ = writeln!(self.work, "D{}*", self.apertures[idx].dcode);
        }
    }

    /// `GERBER_PLOTTER::selectAperture` (corner list)
    /// (`GERBER_plotter.cpp:544`).
    fn select_aperture_corners(
        &mut self,
        corners: &[Vector2I],
        rotation: EdaAngle,
        aperture_type: ApertureType,
        aperture_attribute: i32,
        custom_attribute: &str,
    ) {
        let mut change = match self.current_aperture_idx {
            None => true,
            Some(idx) => {
                let tool = &self.apertures[idx];
                tool.aperture_type != aperture_type
                    || tool.corners.len() != corners.len()
                    || tool.rotation != rotation
            }
        };

        if !change {
            // Compare corner lists
            if let Some(idx) = self.current_aperture_idx {
                for (ii, corner) in corners.iter().enumerate() {
                    if *corner != self.apertures[idx].corners[ii] {
                        change = true;
                        break;
                    }
                }
            }
        }

        if !change {
            if let Some(idx) = self.current_aperture_idx {
                let tool = &self.apertures[idx];
                change = tool.aperture_attribute != aperture_attribute
                    || tool.custom_attribute != custom_attribute;
            }
        }

        if change {
            let idx = self.get_or_create_aperture_corners(
                corners,
                rotation,
                aperture_type,
                aperture_attribute,
                custom_attribute,
            );
            self.current_aperture_idx = Some(idx);
            let _ = writeln!(self.work, "D{}*", self.apertures[idx].dcode);
        }
    }

    /// `GERBER_PLOTTER::selectApertureWithAttributes`
    /// (`GERBER_plotter.cpp:581`).
    fn select_aperture_with_attributes(
        &mut self,
        pos: Vector2I,
        gbr_metadata: Option<&PlotData>,
        size: Vector2I,
        radius: i32,
        angle: EdaAngle,
        aperture_type: ApertureType,
    ) {
        let pos_dev = self.st.user_to_device_coordinates(pos);

        let mut aperture_attribute = 0;
        let mut custom_attribute = String::new();

        if let Some(metadata) = gbr_metadata.and_then(|d| d.gerber()) {
            aperture_attribute = metadata.get_aperture_attrib().as_int();
            custom_attribute = metadata.get_custom_attribute().to_owned();
        }

        self.select_aperture(size, radius, angle, aperture_type, aperture_attribute, &custom_attribute);

        if gbr_metadata.and_then(|d| d.gerber()).is_some() {
            self.format_net_attribute(gbr_metadata);
        }

        self.emit_dcode(pos_dev, 3);
    }

    /// `fscale` for aperture definitions: aperture sizes are in inch or mm,
    /// regardless of the coordinates format.
    fn aperture_scale(&self) -> f64 {
        let mut fscale = 0.0001 * self.st.plot_scale / self.st.ius_per_decimil; // inches

        if !self.gerber_unit_inch {
            fscale *= 25.4; // size in mm
        }

        fscale
    }

    /// `GERBER_PLOTTER::writeApertureList` (`GERBER_plotter.cpp:606`).
    /// Writes into `out` (the final composed file).
    fn write_aperture_list(&mut self, out: &mut String) {
        let use_x1_structured_comment = !self.use_x2_format;
        let fscale = self.aperture_scale();

        // we have to clone the tool list to keep the borrow checker happy
        // while we mutate self.aperture_attribute below
        let tools = self.apertures.clone();

        for tool in &tools {
            let attribute = tool.aperture_attribute;

            if attribute != self.aperture_attribute {
                let _ = write!(
                    out,
                    "{}",
                    GbrApertureAttrib::from_int(attribute)
                        .format_attribute(use_x1_structured_comment, &tool.custom_attribute)
                );
            }

            let _ = write!(out, "%ADD{}", tool.dcode);

            // Note: the Gerber specs for mass parameters say that exponential
            // syntax is *not* allowed and the decimal point should always be
            // inserted; %f-style output is used (trailing zeros are fine).
            match tool.aperture_type {
                ApertureType::Circle => {
                    let _ = writeln!(out, "C,{:.6}*%", tool.get_diameter() as f64 * fscale);
                }
                ApertureType::Rect => {
                    let _ = writeln!(
                        out,
                        "R,{:.6}X{:.6}*%",
                        tool.size.x as f64 * fscale,
                        tool.size.y as f64 * fscale
                    );
                }
                ApertureType::Plotting => {
                    let _ = writeln!(out, "C,{:.6}*%", tool.size.x as f64 * fscale);
                }
                ApertureType::Oval => {
                    let _ = writeln!(
                        out,
                        "O,{:.6}X{:.6}*%",
                        tool.size.x as f64 * fscale,
                        tool.size.y as f64 * fscale
                    );
                }
                ApertureType::RegularPoly(_) => {
                    let _ = writeln!(
                        out,
                        "P,{:.6}X{}X{:.6}*%",
                        tool.get_diameter() as f64 * fscale,
                        tool.get_reg_poly_vertice_count(),
                        tool.rotation.as_degrees()
                    );
                }
                ApertureType::AmRoundRect => {
                    // The aperture macro needs the centers of the 4 corners
                    let mut half_size = Vector2I::new(
                        tool.size.x / 2 - tool.radius,
                        tool.size.y / 2 - tool.radius,
                    );

                    // Ensure half_size.x and half_size.y > minimal value to
                    // avoid shapes with null size (10 nm in 4.5 format).
                    const MIN_SIZE_VALUE: i32 = 10;
                    half_size.x = half_size.x.max(MIN_SIZE_VALUE);
                    half_size.y = half_size.y.max(MIN_SIZE_VALUE);

                    let mut corners = [
                        Vector2I::new(-half_size.x, -half_size.y),
                        Vector2I::new(half_size.x, -half_size.y),
                        Vector2I::new(half_size.x, half_size.y),
                        Vector2I::new(-half_size.x, half_size.y),
                    ];

                    // Rotate the corner coordinates:
                    for corner in corners.iter_mut() {
                        rotate_point(corner, -tool.rotation);
                    }

                    let _ = write!(
                        out,
                        "{},{:.6}X",
                        APER_MACRO_ROUNDRECT_NAME,
                        tool.radius as f64 * fscale
                    );

                    // Add each corner
                    for corner in &corners {
                        let _ = write!(
                            out,
                            "{:.6}X{:.6}X",
                            corner.x as f64 * fscale,
                            corner.y as f64 * fscale
                        );
                    }

                    let _ = writeln!(out, "0*%");
                }
                ApertureType::AmRotRect => {
                    let _ = writeln!(
                        out,
                        "{},{:.6}X{:.6}X{:.6}*%",
                        APER_MACRO_ROT_RECT_NAME,
                        tool.size.x as f64 * fscale,
                        tool.size.y as f64 * fscale,
                        tool.rotation.as_degrees()
                    );
                }
                ApertureType::AperMacroOutline(n) => {
                    let name = match n {
                        4 => APER_MACRO_OUTLINE4P_NAME,
                        5 => APER_MACRO_OUTLINE5P_NAME,
                        6 => APER_MACRO_OUTLINE6P_NAME,
                        7 => APER_MACRO_OUTLINE7P_NAME,
                        _ => APER_MACRO_OUTLINE8P_NAME,
                    };
                    let _ = write!(out, "{},", name);

                    // Output all corners (4 to 8 corners). The Y coordinate
                    // is negated (in Pcbnew the Y axis is top to bottom).
                    for corner in &tool.corners {
                        let _ = write!(
                            out,
                            "{:.6}X{:.6}X",
                            corner.x as f64 * fscale,
                            -corner.y as f64 * fscale
                        );
                    }

                    // close outline and output rotation
                    let _ = writeln!(out, "{:.6}*%", tool.rotation.as_degrees());
                }
                ApertureType::AmRotatedOval => {
                    // m_Size.x = full length; m_Size.y = width;
                    // the macro aperture expects the position of the ends.

                    // the seg_len is the distance between the 2 circle centers
                    let seg_len = tool.size.x - tool.size.y;

                    // Center of the circle on the segment start/end points:
                    let mut start = Vector2I::new(seg_len / 2, 0);
                    let mut end = Vector2I::new(-seg_len / 2, 0);

                    rotate_point(&mut start, tool.rotation);
                    rotate_point(&mut end, tool.rotation);

                    let _ = writeln!(
                        out,
                        "{},{:.6}X{:.6}X{:.6}X{:.6}X{:.6}X0*%",
                        APER_MACRO_SHAPE_OVAL_NAME,
                        tool.size.y as f64 * fscale,  // width
                        start.x as f64 * fscale,      // X,Y corner start pos
                        -start.y as f64 * fscale,
                        end.x as f64 * fscale,        // X,Y corner end pos
                        -end.y as f64 * fscale
                    );
                }
                ApertureType::AmFreePolygon => {
                    // Find the aperture macro name in the list of aperture
                    // macros created on the fly for this polygon:
                    if let Some(idx) = self.am_freepoly_list.find_am(&tool.corners) {
                        // %ADDxx is already in the buffer; emit name and rotation
                        let _ = writeln!(
                            out,
                            "{}{},{:.6}*%",
                            AM_FREEPOLY_BASENAME,
                            idx,
                            tool.rotation.as_degrees()
                        );
                    }
                }
            }

            self.aperture_attribute = attribute;

            // Currently reset the aperture attribute.
            if attribute != 0 {
                if self.use_x2_format {
                    let _ = writeln!(out, "%TD*%");
                } else {
                    let _ = writeln!(out, "G04 #@! TD*");
                }

                self.aperture_attribute = 0;
            }
        }
    }

    /// `GERBER_PLOTTER::plotArc( const SHAPE_ARC&, bool )`
    /// (`GERBER_plotter.cpp:906`).
    fn plot_arc_shape(&mut self, arc: &ShapeArc, plot_in_region: bool) {
        let start = arc.get_p0();
        let end = arc.get_p1();
        let center = arc.get_center();

        if !plot_in_region {
            self.move_to(start);
        } else {
            self.line_to(start);
        }

        let dev_end = self.st.user_to_device_coordinates(end);

        // devRelCenter is the position of the arc center relative to the arc
        // start, in Gerber coordinates.
        let dev_rel_center = self.st.user_to_device_coordinates(center)
            - self.st.user_to_device_coordinates(start);

        // We need to know if the arc is CW or CCW in device coordinates.
        let dev_start = self.st.user_to_device_coordinates(start);
        let dev_mid = self.st.user_to_device_coordinates(arc.get_arc_mid());
        let device_arc = ShapeArc::from_three_points(
            Vector2I::new(kiround(dev_start.x), kiround(dev_start.y)),
            Vector2I::new(kiround(dev_mid.x), kiround(dev_mid.y)),
            Vector2I::new(kiround(dev_end.x), kiround(dev_end.y)),
            0,
        );

        let _ = writeln!(self.work, "G75*"); // Multiquadrant (360 degrees) mode

        if device_arc.is_clockwise() {
            let _ = writeln!(self.work, "G02*"); // Active circular interpolation, CW
        } else {
            let _ = writeln!(self.work, "G03*"); // Active circular interpolation, CCW
        }

        let _ = writeln!(
            self.work,
            "X{}Y{}I{}J{}D01*",
            kiround(dev_end.x),
            kiround(dev_end.y),
            kiround(dev_rel_center.x),
            kiround(dev_rel_center.y)
        );

        let _ = writeln!(self.work, "G01*"); // Back to linear interpolate.
    }

    /// `GERBER_PLOTTER::plotArc( const VECTOR2I&, ... )`
    /// (`GERBER_plotter.cpp:944`).
    fn plot_arc(
        &mut self,
        center: Vector2I,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
        radius: f64,
        plot_in_region: bool,
    ) {
        let start = Vector2I::new(
            kiround(center.x as f64 + radius * start_angle.cos()),
            kiround(center.y as f64 + radius * start_angle.sin()),
        );

        if !plot_in_region {
            self.move_to(start);
        } else {
            self.line_to(start);
        }

        let end = Vector2I::new(
            kiround(center.x as f64 + radius * end_angle.cos()),
            kiround(center.y as f64 + radius * end_angle.sin()),
        );
        let dev_end = self.st.user_to_device_coordinates(end);

        let dev_rel_center = self.st.user_to_device_coordinates(center)
            - self.st.user_to_device_coordinates(start);

        let _ = writeln!(self.work, "G75*"); // Multiquadrant (360 degrees) mode

        if start_angle > end_angle {
            let _ = writeln!(self.work, "G03*"); // CCW
        } else {
            let _ = writeln!(self.work, "G02*"); // CW
        }

        let _ = writeln!(
            self.work,
            "X{}Y{}I{}J{}D01*",
            kiround(dev_end.x),
            kiround(dev_end.y),
            kiround(dev_rel_center.x),
            kiround(dev_rel_center.y)
        );

        let _ = writeln!(self.work, "G01*"); // Back to linear interpolate.
    }

    /// `GERBER_PLOTTER::PlotGerberRegion( const SHAPE_LINE_CHAIN&, ... )`
    /// (`GERBER_plotter.cpp:978`).
    pub fn plot_gerber_region_chain(&mut self, poly: &ShapeLineChain, metadata: Option<&GbrMetadata>) {
        if poly.point_count() <= 2 {
            return;
        }

        let mut clear_ta_aperfunction = false;

        if let Some(meta) = metadata {
            let attrib = meta.aperture_metadata.format_attribute(!self.use_x2_format);

            if !attrib.is_empty() {
                let _ = write!(self.work, "{}", attrib);
                clear_ta_aperfunction = true;
            }
        }

        let data = metadata.map(PlotData::Gerber);
        self.plot_poly_chain(poly, FillType::FilledShape, 0, data.as_ref());

        // Clear the TA attribute, to avoid the next item inheriting it:
        if clear_ta_aperfunction {
            if self.use_x2_format {
                let _ = writeln!(self.work, "%TD.AperFunction*%");
            } else {
                let _ = writeln!(self.work, "G04 #@! TD.AperFunction*");
            }
        }
    }

    /// `GERBER_PLOTTER::PlotGerberRegion( const std::vector<VECTOR2I>&, ... )`
    /// (`GERBER_plotter.cpp:1009`).
    pub fn plot_gerber_region(&mut self, corner_list: &[Vector2I], metadata: Option<&GbrMetadata>) {
        if corner_list.len() <= 2 {
            return;
        }

        let mut clear_ta_aperfunction = false;

        if let Some(meta) = metadata {
            let attrib = meta.aperture_metadata.format_attribute(!self.use_x2_format);

            if !attrib.is_empty() {
                let _ = write!(self.work, "{}", attrib);
                clear_ta_aperfunction = true;
            }
        }

        let data = metadata.map(PlotData::Gerber);
        self.plot_poly(corner_list, FillType::FilledShape, 0, data.as_ref());

        if clear_ta_aperfunction {
            if self.use_x2_format {
                let _ = writeln!(self.work, "%TD.AperFunction*%");
            } else {
                let _ = writeln!(self.work, "G04 #@! TD.AperFunction*");
            }
        }
    }

    /// `GERBER_PLOTTER::PlotPolyAsRegion` (`GERBER_plotter.cpp:1041`).
    pub fn plot_poly_as_region(
        &mut self,
        poly: &ShapeLineChain,
        fill: FillType,
        width: i32,
        metadata: Option<&GbrMetadata>,
    ) {
        // plot a filled polygon using Gerber region, therefore adding X2
        // attributes to the solid polygon
        if width != 0 || fill == FillType::NoFill {
            let data = metadata.map(PlotData::Gerber);
            self.plot_poly_chain(poly, FillType::NoFill, width, data.as_ref());
        }

        if fill != FillType::NoFill {
            self.plot_gerber_region_chain(poly, metadata);
        }
    }

    /// `GERBER_PLOTTER::plotRoundRectAsRegion` (`GERBER_plotter.cpp:1426`).
    fn plot_round_rect_as_region(
        &mut self,
        rect_center: Vector2I,
        size: Vector2I,
        corner_radius: i32,
        orient: EdaAngle,
    ) {
        // The region outline is generated by 4 sides and 4 90 deg arcs
        //  1 --- 2
        //  |  c  |
        //  4 --- 3
        struct RrEdge {
            start: Vector2I,
            end: Vector2I,
            center: Vector2I,
            arc_angle_start: EdaAngle,
        }

        let hsize_x = size.x / 2;
        let hsize_y = size.y / 2;

        // Build outline coordinates, relative to rectangle center, rotation 0
        // (top left corner 1, top right corner 2, bottom right corner 3,
        // bottom left corner 4, each preceded by the side leading to it):
        let mut rr_outline: Vec<RrEdge> = vec![
            RrEdge {
                start: Vector2I::new(-hsize_x, hsize_y - corner_radius),
                end: Vector2I::new(-hsize_x, -hsize_y + corner_radius),
                center: Vector2I::new(-hsize_x + corner_radius, -hsize_y + corner_radius),
                arc_angle_start: orient + ANGLE_180,
            },
            RrEdge {
                start: Vector2I::new(-hsize_x + corner_radius, -hsize_y),
                end: Vector2I::new(hsize_x - corner_radius, -hsize_y),
                center: Vector2I::new(hsize_x - corner_radius, -hsize_y + corner_radius),
                arc_angle_start: orient + ANGLE_90,
            },
            RrEdge {
                start: Vector2I::new(hsize_x, -hsize_y + corner_radius),
                end: Vector2I::new(hsize_x, hsize_y - corner_radius),
                center: Vector2I::new(hsize_x - corner_radius, hsize_y - corner_radius),
                arc_angle_start: orient + ANGLE_0,
            },
            RrEdge {
                start: Vector2I::new(hsize_x - corner_radius, hsize_y),
                end: Vector2I::new(-hsize_x + corner_radius, hsize_y),
                center: Vector2I::new(-hsize_x + corner_radius, hsize_y - corner_radius),
                arc_angle_start: orient - ANGLE_90,
            },
        ];

        // Move relative coordinates to the actual location and rotation:
        let mut arc_last_center = Vector2I::new(0, 0);
        let arc_last_angle = rr_outline[3].arc_angle_start - ANGLE_90;

        for rr_edge in rr_outline.iter_mut() {
            rotate_point(&mut rr_edge.start, orient);
            rotate_point(&mut rr_edge.end, orient);
            rotate_point(&mut rr_edge.center, orient);
            rr_edge.start += rect_center;
            rr_edge.end += rect_center;
            rr_edge.center += rect_center;
            arc_last_center = rr_edge.center;
        }

        // Ensure the region is a closed polygon: calculate the end of the
        // last arc and start there.
        let last_pt = Vector2I::new(
            arc_last_center.x + kiround(corner_radius as f64 * arc_last_angle.cos()),
            arc_last_center.y - kiround(corner_radius as f64 * arc_last_angle.sin()),
        );

        let _ = writeln!(self.work, "G36*"); // Start region
        let _ = writeln!(self.work, "G01*"); // Set linear interpolation.
        let first_pt = last_pt;
        self.move_to(first_pt); // Start point of region, must be same as end point

        let edges: Vec<(Vector2I, Vector2I, EdaAngle)> = rr_outline
            .iter()
            .map(|e| (e.center, e.end, e.arc_angle_start))
            .collect();

        for (center, end, arc_angle_start) in edges {

            if corner_radius != 0 {
                // Guard: ensure we do not create arcs with radius = 0
                self.plot_arc(
                    center,
                    -arc_angle_start,
                    -arc_angle_start + ANGLE_90,
                    corner_radius as f64,
                    true,
                );
            } else {
                self.line_to(end);
            }
        }

        let _ = writeln!(self.work, "G37*"); // Close region
    }

    /// `GERBER_PLOTTER::FlashPadChamferRoundRect`
    /// (`GERBER_plotter.cpp:1611`).
    #[allow(clippy::too_many_arguments)]
    pub fn flash_pad_chamfer_round_rect(
        &mut self,
        shape_pos: Vector2I,
        pad_size: Vector2I,
        corner_radius: i32,
        chamfer_ratio: f64,
        chamfer_positions: i32,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let gbr_metadata = data.and_then(|d| d.gerber());

        let pos_device = self.st.user_to_device_coordinates(shape_pos);
        let mut outline = ShapePolySet::new();
        let mut corner_list: Vec<Vector2I> = Vec::new();

        let has_rounded_corner = corner_radius != 0 && chamfer_positions != 15;

        // Round rect shape or aperture macros disabled
        if has_rounded_corner || self.gerber_disable_apert_macros {
            transform_round_chamfered_rect_to_polygon(
                &mut outline,
                shape_pos,
                pad_size,
                pad_orient,
                corner_radius,
                chamfer_ratio,
                chamfer_positions,
                0,
                self.get_plotter_arc_high_def(),
                ErrorLoc::Inside,
            );

            // Build the corner list
            let corners = outline.outline(0);

            for ii in 0..corners.point_count() {
                corner_list.push(corners.cpoint(ii));
            }

            // Close the polygon
            corner_list.push(corner_list[0]);

            if self.gerber_disable_apert_macros {
                let meta = gbr_metadata.cloned().unwrap_or_default();
                self.plot_gerber_region(&corner_list, Some(&meta));
            } else {
                // An AM will be created. The shape must be in position 0,0
                // and orientation 0 to be able to reuse the same AM.
                for corner in corner_list.iter_mut() {
                    *corner -= shape_pos;
                    rotate_point(corner, -pad_orient);
                }

                let (attrib, custom) = match gbr_metadata {
                    Some(m) => (m.get_aperture_attrib().as_int(), m.get_custom_attribute().to_owned()),
                    None => (0, String::new()),
                };

                self.select_aperture_corners(
                    &corner_list,
                    pad_orient,
                    ApertureType::AmFreePolygon,
                    attrib,
                    &custom,
                );
                self.format_net_attribute(data);

                self.emit_dcode(pos_device, 3);
            }

            return;
        }

        // Build the chamfered polygon (4 to 8 corners)
        transform_round_chamfered_rect_to_polygon(
            &mut outline,
            Vector2I::new(0, 0),
            pad_size,
            ANGLE_0,
            0,
            chamfer_ratio,
            chamfer_positions,
            0,
            self.get_plotter_arc_high_def(),
            ErrorLoc::Inside,
        );

        // Build the corner list
        let corners = outline.outline(0);

        for ii in 0..corners.point_count() {
            corner_list.push(corners.cpoint(ii));
        }

        let (attrib, custom) = match gbr_metadata {
            Some(m) => (m.get_aperture_attrib().as_int(), m.get_custom_attribute().to_owned()),
            None => (0, String::new()),
        };

        match corner_list.len() {
            4 => {
                self.has_aperture_outline_4p = true;
                self.select_aperture_corners(
                    &corner_list,
                    pad_orient,
                    ApertureType::AperMacroOutline(4),
                    attrib,
                    &custom,
                );
            }
            5..=8 => {
                self.has_aperture_chamfered_rect = true;
                self.select_aperture_corners(
                    &corner_list,
                    pad_orient,
                    ApertureType::AperMacroOutline(corner_list.len() as i32),
                    attrib,
                    &custom,
                );
            }
            _ => {
                // "FlashPadChamferRoundRect(): Unexpected number of corners"
            }
        }

        self.format_net_attribute(data);

        self.emit_dcode(pos_device, 3);
    }
}

impl GbrApertureAttrib {
    /// Reverse of `as_int` for `writeApertureList`.
    pub fn from_int(v: i32) -> GbrApertureAttrib {
        const ALL: [GbrApertureAttrib; 31] = [
            GbrApertureAttrib::None,
            GbrApertureAttrib::EtchedCmp,
            GbrApertureAttrib::Conductor,
            GbrApertureAttrib::EdgeCut,
            GbrApertureAttrib::NonConductor,
            GbrApertureAttrib::ViaPad,
            GbrApertureAttrib::ComponentPad,
            GbrApertureAttrib::SmdPadSmDef,
            GbrApertureAttrib::SmdPadCuDef,
            GbrApertureAttrib::BgaPadSmDef,
            GbrApertureAttrib::BgaPadCuDef,
            GbrApertureAttrib::ConnectorPad,
            GbrApertureAttrib::WasherPad,
            GbrApertureAttrib::TestPoint,
            GbrApertureAttrib::FiducialGlbl,
            GbrApertureAttrib::FiducialLocal,
            GbrApertureAttrib::HeatsinkPad,
            GbrApertureAttrib::CastellatedPad,
            GbrApertureAttrib::CastellatedDrill,
            GbrApertureAttrib::PressfitDrill,
            GbrApertureAttrib::ViaDrill,
            GbrApertureAttrib::BackDrill,
            GbrApertureAttrib::CmpDrill,
            GbrApertureAttrib::CmpOblongDrill,
            GbrApertureAttrib::CmpPosition,
            GbrApertureAttrib::Pad1Pos,
            GbrApertureAttrib::PadOtherPos,
            GbrApertureAttrib::CmpBody,
            GbrApertureAttrib::CmpLead2Lead,
            GbrApertureAttrib::CmpFootprint,
            GbrApertureAttrib::CmpCourtyard,
        ];

        ALL.iter().copied().find(|a| a.as_int() == v).unwrap_or(GbrApertureAttrib::None)
    }
}

impl Plotter for GerberPlotter {
    fn state(&self) -> &PlotterState {
        &self.st
    }

    fn state_mut(&mut self) -> &mut PlotterState {
        &mut self.st
    }

    fn as_plotter_mut(&mut self) -> &mut dyn Plotter {
        self
    }

    fn plotter_type(&self) -> PlotFormat {
        PlotFormat::Gerber
    }

    /// `GERBER_PLOTTER::SetViewport` (`GERBER_plotter.cpp:124`).
    fn set_viewport(&mut self, offset: Vector2I, ius_per_decimil: f64, _scale: f64, _mirror: bool) {
        self.st.plot_mirror = false;
        self.st.plot_offset = offset;
        self.st.plot_scale = 1.0; // Plot scale is *always* 1.0

        self.st.ius_per_decimil = ius_per_decimil;

        // default value to iuPerDeviceUnit, could be modified later by
        // set_gerber_coordinates_format()
        self.st.iu_per_device_unit =
            10f64.powi(self.gerber_unit_fmt) / (self.st.ius_per_decimil * 10000.0);

        // We don't handle the filmbox, keep the origin at the origin
        self.st.paper_size = Vector2I::new(0, 0);
    }

    /// `GERBER_PLOTTER::SetGerberCoordinatesFormat` (`GERBER_plotter.cpp:146`).
    fn set_gerber_coordinates_format(&mut self, resolution: i32, use_inches: bool) {
        self.gerber_unit_inch = use_inches;
        self.gerber_unit_fmt = resolution;

        self.st.iu_per_device_unit =
            10f64.powi(self.gerber_unit_fmt) / (self.st.ius_per_decimil * 10000.0);

        if !self.gerber_unit_inch {
            self.st.iu_per_device_unit *= 25.4; // gerber output in mm
        }
    }

    /// `GERBER_PLOTTER::StartPlot` (`GERBER_plotter.cpp:240`).
    fn start_plot(&mut self, _page_number: &str) -> bool {
        self.has_aperture_round_rect = false;
        self.has_aperture_rot_oval = false;
        self.has_aperture_rot_rect = false;
        self.has_aperture_outline_4p = false;
        self.has_aperture_chamfered_rect = false;
        self.am_freepoly_list.clear();

        self.work.clear();
        self.final_out.clear();

        for line in &self.st.header_extra_lines.clone() {
            if !line.is_empty() {
                let _ = writeln!(self.work, "{}", line);
            }
        }

        // Set coordinate format to 3.6 or 4.5 absolute, leading zero omitted
        let leading_digit_count = if self.gerber_unit_inch { 3 } else { 4 };

        let _ = writeln!(
            self.work,
            "%FSLAX{}{}Y{}{}*%",
            leading_digit_count, self.gerber_unit_fmt, leading_digit_count, self.gerber_unit_fmt
        );
        let _ = writeln!(
            self.work,
            "G04 Gerber Fmt {}.{}, Leading zero omitted, Abs format (unit {})*",
            leading_digit_count,
            self.gerber_unit_fmt,
            if self.gerber_unit_inch { "inch" } else { "mm" }
        );

        let title = format!("{} {}", self.st.creator, env!("CARGO_PKG_VERSION"));

        // In gerber files, only ASCII7 chars are allowed; ISO date format.
        let date = crate::format::iso8601_datetime(' ');
        let _ = writeln!(self.work, "G04 Created by KiCad ({}) date {}*", title, date);

        // Mass parameter: unit = IN/MM
        if self.gerber_unit_inch {
            let _ = writeln!(self.work, "%MOIN*%");
        } else {
            let _ = writeln!(self.work, "%MOMM*%");
        }

        // Be sure the usual dark polarity is selected:
        let _ = writeln!(self.work, "%LPD*%");

        // Set initial interpolation mode: always G01 (linear):
        let _ = writeln!(self.work, "G01*");

        // Add aperture list start point
        let _ = writeln!(self.work, "G04 APERTURE LIST*");

        // Give a minimal value to the default pen size, used in sketch mode
        let pen_min = (0.1 * self.st.ius_per_decimil * 10000.0 / 25.4) as i32; // min width 0.1mm
        self.st.render_settings.default_pen_width =
            self.st.render_settings.default_pen_width.max(pen_min);

        true
    }

    /// `GERBER_PLOTTER::EndPlot` (`GERBER_plotter.cpp:320`).
    fn end_plot(&mut self) -> bool {
        let _ = writeln!(self.work, "M02*");

        // Compose the final file: replay the work buffer and splice the
        // aperture (macro) definitions after the "G04 APERTURE LIST*" line.
        let work = std::mem::take(&mut self.work);
        let mut out = String::with_capacity(work.len() + 1024);

        for line in work.lines() {
            out.push_str(line);
            out.push('\n');

            if line == "G04 APERTURE LIST*" {
                // Add aperture list macro:
                if self.has_aperture_round_rect
                    || self.has_aperture_rot_oval
                    || self.has_aperture_outline_4p
                    || self.has_aperture_rot_rect
                    || self.has_aperture_chamfered_rect
                    || self.am_freepoly_list.am_count() > 0
                {
                    let _ = writeln!(out, "G04 Aperture macros list*");

                    if self.has_aperture_round_rect {
                        out.push_str(APER_MACRO_ROUNDRECT_HEADER);
                    }

                    if self.has_aperture_rot_oval {
                        out.push_str(APER_MACRO_SHAPE_OVAL_HEADER);
                    }

                    if self.has_aperture_rot_rect {
                        out.push_str(APER_MACRO_ROT_RECT_HEADER);
                    }

                    if self.has_aperture_outline_4p {
                        out.push_str(APER_MACRO_OUTLINE4P_HEADER);
                    }

                    if self.has_aperture_chamfered_rect {
                        out.push_str(APER_MACRO_OUTLINE5P_HEADER);
                        out.push_str(APER_MACRO_OUTLINE6P_HEADER);
                        out.push_str(APER_MACRO_OUTLINE7P_HEADER);
                        out.push_str(APER_MACRO_OUTLINE8P_HEADER);
                    }

                    if self.am_freepoly_list.am_count() > 0 {
                        // aperture sizes are in inch or mm, regardless the
                        // coordinates format
                        let fscale = self.aperture_scale();
                        let am_list = self.am_freepoly_list.clone();
                        am_list.format(&mut out, fscale);
                    }

                    let _ = writeln!(out, "G04 Aperture macros list end*");
                }

                self.write_aperture_list(&mut out);
                let _ = writeln!(out, "G04 APERTURE END LIST*");
            }
        }

        self.final_out = out.into_bytes();
        true
    }

    /// `GERBER_PLOTTER::SetCurrentLineWidth` (`GERBER_plotter.cpp:400`).
    fn set_current_line_width(&mut self, a_width: i32, data: Option<&PlotData>) {
        let width = if a_width == DO_NOT_SET_LINE_WIDTH {
            return;
        } else if a_width == USE_DEFAULT_LINE_WIDTH {
            self.st.render_settings.default_pen_width
        } else {
            a_width
        };

        let mut aperture_attribute = 0;
        let mut custom_attribute = String::new();

        if let Some(metadata) = data.and_then(|d| d.gerber()) {
            aperture_attribute = metadata.get_aperture_attrib().as_int();
            custom_attribute = metadata.get_custom_attribute().to_owned();
        }

        self.select_aperture(
            Vector2I::new(width, width),
            0,
            ANGLE_0,
            ApertureType::Plotting,
            aperture_attribute,
            &custom_attribute,
        );
        self.st.current_pen_width = width;
    }

    // RS274X has no dashing, nor colors
    fn set_dash(&mut self, _line_width: i32, _line_style: LineStyle) {}

    fn set_color(&mut self, _color: Color4D) {}

    /// `GERBER_PLOTTER::PenTo` (`GERBER_plotter.cpp:828`).
    fn pen_to(&mut self, pos: Vector2I, plume: u8) {
        let pos_dev = self.st.user_to_device_coordinates(pos);

        match plume {
            b'Z' => {}
            b'U' => self.emit_dcode(pos_dev, 2),
            b'D' => self.emit_dcode(pos_dev, 1),
            _ => {}
        }

        self.st.pen_state = plume;
    }

    /// `GERBER_PLOTTER::Rect` (`GERBER_plotter.cpp:850`).
    fn rect(&mut self, p1: Vector2I, p2: Vector2I, fill: FillType, width: i32, _corner_radius: i32) {
        // GERBER_PLOTTER must use PlotPolyAsRegion() for rounded-corner
        // rectangles (wxFAIL in the C++ when corner_radius > 0).
        let corner_list = [
            p1,
            Vector2I::new(p1.x, p2.y),
            p2,
            Vector2I::new(p2.x, p1.y),
            p1,
        ];

        self.plot_poly(&corner_list, fill, width, None);
    }

    /// `GERBER_PLOTTER::Circle` (`GERBER_plotter.cpp:875`).
    fn circle(&mut self, center: Vector2I, diameter: i32, fill: FillType, width: i32) {
        let center_d = Vector2D::new(center.x as f64, center.y as f64);
        self.arc(center_d, ANGLE_0, ANGLE_180, (diameter / 2) as f64, fill, width);
        self.arc(center_d, ANGLE_180, ANGLE_180, (diameter / 2) as f64, fill, width);
    }

    /// `GERBER_PLOTTER::Arc` (`GERBER_plotter.cpp:883`).
    fn arc(
        &mut self,
        center: Vector2D,
        start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        fill: FillType,
        width: i32,
    ) {
        self.set_current_line_width(width, None);

        let arc_length = (radius * angle.as_radians()).abs();

        if arc_length < 100.0 || angle.as_degrees().abs() < 0.1 {
            // Prevent plotting very short arcs as full circles, especially
            // with 4.5 mm precision; also reduces integer overflow risk.
            let pen = self.get_current_line_width();
            base_poly_arc(self, center, start_angle, angle, radius, fill, pen);
        } else {
            let end_angle = start_angle + angle;

            // aFill is not used here.
            let center_i = Vector2I::new(kiround(center.x), kiround(center.y));
            self.plot_arc(center_i, start_angle, end_angle, radius, false);
        }
    }

    /// `GERBER_PLOTTER::PlotPoly( const SHAPE_LINE_CHAIN&, ... )`
    /// (`GERBER_plotter.cpp:1054`).
    fn plot_poly_chain(
        &mut self,
        poly: &ShapeLineChain,
        fill: FillType,
        width: i32,
        data: Option<&PlotData>,
    ) {
        if poly.cpoints().len() <= 1 {
            return;
        }

        // Gerber format does not know filled polygons with thick outline.
        self.format_net_attribute(data);

        if fill != FillType::NoFill {
            let _ = writeln!(self.work, "G36*");

            self.move_to(poly.cpoint(0));

            let _ = writeln!(self.work, "G01*"); // Set linear interpolation.

            let mut ii = 1;

            while ii < poly.point_count() {
                let arcindex = poly.arc_index(ii);

                if arcindex < 0 {
                    // Plain point
                    self.line_to(poly.cpoint(ii));
                } else {
                    let arc = poly.arc(arcindex as usize).clone();
                    self.plot_arc_shape(&arc, true);

                    // skip points on arcs, since we plot the arc itself
                    while ii + 1 < poly.point_count() && arcindex == poly.arc_index(ii + 1) {
                        ii += 1;
                    }
                }

                ii += 1;
            }

            // If the polygon is not closed, close it:
            if poly.cpoint(0) != poly.clast_point() {
                self.finish_to(poly.cpoint(0));
            }

            let _ = writeln!(self.work, "G37*");
        } else if width != 0 {
            // Draw the polyline/polygon outline
            self.set_current_line_width(width, data);

            self.move_to(poly.cpoint(0));

            let mut ii = 1;

            while ii < poly.point_count() {
                let arcindex = poly.arc_index(ii);

                if arcindex < 0 {
                    self.line_to(poly.cpoint(ii));
                } else {
                    let arc = poly.arc(arcindex as usize).clone();
                    self.plot_arc_shape(&arc, true);

                    while ii + 1 < poly.point_count() && arcindex == poly.arc_index(ii + 1) {
                        ii += 1;
                    }
                }

                ii += 1;
            }

            // Ensure the thick outline is closed for filled polygons
            if poly.cpoint(0) != poly.clast_point()
                && (poly.is_closed() || fill != FillType::NoFill)
            {
                self.line_to(poly.cpoint(0));
            }

            self.pen_finish();
        }
    }

    /// `GERBER_PLOTTER::PlotPoly( const std::vector<VECTOR2I>&, ... )`
    /// (`GERBER_plotter.cpp:1140`).
    fn plot_poly(
        &mut self,
        corner_list: &[Vector2I],
        fill: FillType,
        width: i32,
        data: Option<&PlotData>,
    ) {
        if corner_list.len() <= 1 {
            return;
        }

        self.format_net_attribute(data);

        if fill != FillType::NoFill {
            let _ = writeln!(self.work, "G36*");

            self.move_to(corner_list[0]);
            let _ = writeln!(self.work, "G01*"); // Set linear interpolation.

            for corner in &corner_list[1..] {
                self.line_to(*corner);
            }

            // If the polygon is not closed, close it:
            if corner_list[0] != corner_list[corner_list.len() - 1] {
                self.finish_to(corner_list[0]);
            }

            let _ = writeln!(self.work, "G37*");
        }

        if width != 0 || fill == FillType::NoFill {
            // Draw the polyline/polygon outline
            self.set_current_line_width(width, data);

            self.move_to(corner_list[0]);

            for corner in &corner_list[1..] {
                self.line_to(*corner);
            }

            // Ensure the thick outline is closed for filled polygons
            if fill != FillType::NoFill && corner_list[corner_list.len() - 1] != corner_list[0] {
                self.line_to(corner_list[0]);
            }

            self.pen_finish();
        }
    }

    /// `GERBER_PLOTTER::ThickSegment` (`GERBER_plotter.cpp:1190`).
    fn thick_segment(&mut self, start: Vector2I, end: Vector2I, width: i32, data: Option<&PlotData>) {
        // 9.0.2 order (GERBER_plotter.cpp:1153): select the aperture, then
        // emit the net attribute.
        self.set_current_line_width(width, data);
        self.format_net_attribute(data);

        // A zero-length segment is plotted as a single flash of the
        // segment's aperture.
        if start == end {
            self.move_to(start);
            self.finish_to(end);
            return;
        }

        crate::plotter::base_thick_segment(self, start, end, DO_NOT_SET_LINE_WIDTH, data);
    }

    /// `GERBER_PLOTTER::ThickArc` (`GERBER_plotter.cpp:1211`).
    fn thick_arc(
        &mut self,
        centre: Vector2D,
        start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        width: i32,
        data: Option<&PlotData>,
    ) {
        self.set_current_line_width(width, data);
        self.format_net_attribute(data);
        base_thick_arc(self, centre, start_angle, angle, radius, DO_NOT_SET_LINE_WIDTH, data);
    }

    /// `GERBER_PLOTTER::ThickRect` (`GERBER_plotter.cpp:1222`).
    fn thick_rect(&mut self, p1: Vector2I, p2: Vector2I, width: i32, data: Option<&PlotData>) {
        self.set_current_line_width(width, data);
        self.format_net_attribute(data);
        crate::plotter::base_thick_rect(self, p1, p2, DO_NOT_SET_LINE_WIDTH, data);
    }

    /// `GERBER_PLOTTER::ThickCircle` (`GERBER_plotter.cpp:1232`).
    fn thick_circle(&mut self, pos: Vector2I, diametre: i32, width: i32, data: Option<&PlotData>) {
        self.set_current_line_width(width, data);
        self.format_net_attribute(data);
        crate::plotter::base_thick_circle(self, pos, diametre, DO_NOT_SET_LINE_WIDTH, data);
    }

    /// `GERBER_PLOTTER::FilledCircle` (`GERBER_plotter.cpp:1242`).
    fn filled_circle(&mut self, pos: Vector2I, diametre: i32, data: Option<&PlotData>) {
        // A filled circle is a graphic item, not a pad: drawn, not flashed.
        self.format_net_attribute(data);

        // Draw a circle of diameter = diameter/2 with a line thickness =
        // radius to create a filled circle
        self.set_current_line_width(diametre / 2, data);
        self.circle(pos, diametre / 2, FillType::NoFill, DO_NOT_SET_LINE_WIDTH);
    }

    /// `GERBER_PLOTTER::ThickPoly` (`GERBER_plotter.cpp:1256`).
    fn thick_poly(&mut self, poly: &ShapePolySet, width: i32, data: Option<&PlotData>) {
        self.format_net_attribute(data);

        self.set_current_line_width(width, data);
        base_thick_poly(self, poly, DO_NOT_SET_LINE_WIDTH, data);
    }

    /// `GERBER_PLOTTER::FlashPadCircle` (`GERBER_plotter.cpp:1266`).
    fn flash_pad_circle(&mut self, pos: Vector2I, diametre: i32, data: Option<&PlotData>) {
        let size = Vector2I::new(diametre, diametre);
        self.select_aperture_with_attributes(pos, data, size, 0, ANGLE_0, ApertureType::Circle);
    }

    /// `GERBER_PLOTTER::FlashPadOval` (`GERBER_plotter.cpp:1275`).
    fn flash_pad_oval(
        &mut self,
        pos: Vector2I,
        a_size: Vector2I,
        a_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let mut size = a_size;
        let mut orient = a_orient.normalize();

        // Flash a vertical or horizontal shape (this is a basic aperture).
        if orient.is_cardinal() {
            if orient.is_cardinal90() {
                std::mem::swap(&mut size.x, &mut size.y);
            }

            self.select_aperture_with_attributes(pos, data, size, 0, ANGLE_0, ApertureType::Oval);
        } else {
            // Plot pad as a macro or a region (only regions and flashed
            // items accept an object attribute TO.P for the pin name).
            if !self.gerber_disable_apert_macros {
                self.has_aperture_rot_oval = true;
                // We are using an aperture macro that expects size.y < size.x
                if size.x < size.y {
                    std::mem::swap(&mut size.x, &mut size.y);
                    orient += ANGLE_90;

                    if orient > ANGLE_180 {
                        orient -= ANGLE_180;
                    }
                }

                self.select_aperture_with_attributes(
                    pos,
                    data,
                    size,
                    0,
                    orient,
                    ApertureType::AmRotatedOval,
                );
                return;
            }

            // Draw the oval as round rect pad with a radius = 50% min size.
            // In the gerber file it will be drawn as a region with arcs.
            self.flash_pad_round_rect(pos, a_size, a_size.x.min(a_size.y) / 2, orient, data);
        }
    }

    /// `GERBER_PLOTTER::FlashPadRect` (`GERBER_plotter.cpp:1326`).
    fn flash_pad_rect(
        &mut self,
        pos: Vector2I,
        a_size: Vector2I,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let mut size = a_size;

        // Horizontal / vertical rect can use a basic aperture (not a macro)
        if orient.is_cardinal() {
            // Build the not rotated equivalent shape:
            if orient.is_cardinal90() {
                std::mem::swap(&mut size.x, &mut size.y);
            }

            self.select_aperture_with_attributes(pos, data, size, 0, ANGLE_0, ApertureType::Rect);
        } else if !self.gerber_disable_apert_macros {
            self.has_aperture_rot_rect = true;
            self.select_aperture_with_attributes(pos, data, size, 0, orient, ApertureType::AmRotRect);
        } else {
            // plot pad shape as Gerber region
            let coord = [
                Vector2I::new(-size.x / 2, size.y / 2),  // lower left
                Vector2I::new(-size.x / 2, -size.y / 2), // upper left
                Vector2I::new(size.x / 2, -size.y / 2),  // upper right
                Vector2I::new(size.x / 2, size.y / 2),   // lower right
            ];

            self.flash_pad_trapez(pos, &coord, orient, data);
        }
    }

    /// `GERBER_PLOTTER::FlashPadRoundRect` (`GERBER_plotter.cpp:1379`).
    fn flash_pad_round_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        corner_radius: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        if !self.gerber_disable_apert_macros {
            self.has_aperture_round_rect = true;

            self.select_aperture_with_attributes(
                pad_pos,
                data,
                size,
                corner_radius,
                orient,
                ApertureType::AmRoundRect,
            );
            return;
        }

        // A Pad RoundRect is plotted as a Gerber region.
        let mut clear_ta_aperfunction = false;

        if let Some(metadata) = data.and_then(|d| d.gerber()) {
            let attrib = metadata.aperture_metadata.format_attribute(!self.use_x2_format);
            self.format_net_attribute(data);

            if !attrib.is_empty() {
                let _ = write!(self.work, "{}", attrib);
                clear_ta_aperfunction = true;
            }
        }

        // Plot the region using arcs in corners.
        self.plot_round_rect_as_region(pad_pos, size, corner_radius, orient);

        // Clear the TA attribute, to avoid the next item inheriting it:
        if clear_ta_aperfunction {
            if self.use_x2_format {
                let _ = writeln!(self.work, "%TD.AperFunction*%");
            } else {
                let _ = writeln!(self.work, "G04 #@! TD.AperFunction*");
            }
        }
    }

    /// `GERBER_PLOTTER::FlashPadCustom` (`GERBER_plotter.cpp:1555`).
    fn flash_pad_custom(
        &mut self,
        pad_pos: Vector2I,
        _size: Vector2I,
        orient: EdaAngle,
        polygons: &ShapePolySet,
        data: Option<&PlotData>,
    ) {
        // A Pad custom is plotted as polygon (a region in Gerber language).
        let gbr_metadata = data.and_then(|d| d.gerber()).cloned().unwrap_or_default();

        let polyshape = polygons.clone_drop_triangulation();

        for cnt in 0..polyshape.outline_count() {
            let poly = polyshape.outline(cnt);

            let mut corner_list: Vec<Vector2I> = Vec::new();

            for ii in 0..poly.point_count() {
                corner_list.push(poly.cpoint(ii));
            }

            // Close polygon
            corner_list.push(corner_list[0]);

            if self.gerber_disable_apert_macros
                || corner_list.len() > GBR_MACRO_FOR_CUSTOM_PAD_MAX_CORNER_COUNT
            {
                self.plot_gerber_region(&corner_list, Some(&gbr_metadata));
            } else {
                // An AM will be created. The shape must be in position 0,0
                // and orientation 0 to be able to reuse the same AM for pads
                // having the same shape.
                for corner in corner_list.iter_mut() {
                    *corner -= pad_pos;
                    rotate_point(corner, -orient);
                }

                let pos_dev = self.st.user_to_device_coordinates(pad_pos);
                let attrib = gbr_metadata.get_aperture_attrib().as_int();
                let custom = gbr_metadata.get_custom_attribute().to_owned();
                self.select_aperture_corners(
                    &corner_list,
                    orient,
                    ApertureType::AmFreePolygon,
                    attrib,
                    &custom,
                );
                let meta_for_attr = PlotData::Gerber(&gbr_metadata);
                self.format_net_attribute(Some(&meta_for_attr));

                self.emit_dcode(pos_dev, 3);
            }
        }
    }

    /// `GERBER_PLOTTER::FlashPadTrapez` (`GERBER_plotter.cpp:1730`).
    fn flash_pad_trapez(
        &mut self,
        pad_pos: Vector2I,
        corners: &[Vector2I; 4],
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        // polygon corners list
        let mut corner_list: Vec<Vector2I> = corners.to_vec();

        for corner in corner_list.iter_mut() {
            rotate_point(corner, pad_orient);
            *corner += pad_pos;
        }

        // Close the polygon
        corner_list.push(corner_list[0]);

        let gbr_metadata = data.and_then(|d| d.gerber());

        if !self.gerber_disable_apert_macros {
            self.has_aperture_outline_4p = true;
            let pos_dev = self.st.user_to_device_coordinates(pad_pos);

            // polygon corners list (relative, not rotated)
            let macro_corners = corners.to_vec();

            let (aperture_attribute, custom_attribute) = match gbr_metadata {
                Some(m) => (m.get_aperture_attrib().as_int(), m.get_custom_attribute().to_owned()),
                None => (0, String::new()),
            };

            self.select_aperture_corners(
                &macro_corners,
                pad_orient,
                ApertureType::AperMacroOutline(4),
                aperture_attribute,
                &custom_attribute,
            );

            if gbr_metadata.is_some() {
                self.format_net_attribute(data);
            }

            self.emit_dcode(pos_dev, 3);
            return;
        }

        let metadata = gbr_metadata.cloned().unwrap_or_default();
        self.plot_gerber_region(&corner_list, Some(&metadata));
    }

    /// `GERBER_PLOTTER::FlashRegularPolygon` (`GERBER_plotter.cpp:1785`).
    fn flash_regular_polygon(
        &mut self,
        shape_pos: Vector2I,
        diameter: i32,
        corner_count: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let apert_type = ApertureType::RegularPoly(corner_count.clamp(3, 12));

        self.select_aperture_with_attributes(
            shape_pos,
            data,
            Vector2I::new(0, 0),
            diameter / 2,
            orient,
            apert_type,
        );
    }

    /// `GERBER_PLOTTER::Text` (`GERBER_plotter.cpp:1807`).
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        pos: Vector2I,
        color: Color4D,
        text: &str,
        orient: EdaAngle,
        size: Vector2I,
        h_justify: GrTextHAlign,
        v_justify: GrTextVAlign,
        pen_width: i32,
        italic: bool,
        bold: bool,
        multiline_allowed: bool,
        font: Option<&dyn Font>,
        font_metrics: &FontMetrics,
        data: Option<&PlotData>,
    ) {
        self.format_net_attribute(data);

        base_text(
            self,
            pos,
            color,
            text,
            orient,
            size,
            h_justify,
            v_justify,
            pen_width,
            italic,
            bold,
            multiline_allowed,
            font,
            font_metrics,
            data,
        );
    }

    /// `GERBER_PLOTTER::PlotText` (`GERBER_plotter.cpp:1832`).
    fn plot_text(
        &mut self,
        pos: Vector2I,
        color: Color4D,
        text: &str,
        attributes: &TextAttributes,
        font: Option<&dyn Font>,
        font_metrics: &FontMetrics,
        data: Option<&PlotData>,
    ) {
        self.format_net_attribute(data);

        crate::plotter::base_plot_text(self, pos, color, text, attributes, font, font_metrics, data);
    }

    /// `GERBER_PLOTTER::SetLayerPolarity` (`GERBER_plotter.cpp:1849`).
    fn set_layer_polarity(&mut self, positive: bool) {
        if positive {
            let _ = writeln!(self.work, "%LPD*%");
        } else {
            let _ = writeln!(self.work, "%LPC*%");
        }
    }

    /// `GERBER_PLOTTER::StartBlock` (`GERBER_plotter.cpp:192`).
    fn start_block(&mut self, data: Option<&PlotData>) {
        // Currently, it is the same as EndBlock(): clear all aperture net attributes
        self.end_block(data);
    }

    /// `GERBER_PLOTTER::EndBlock` (`GERBER_plotter.cpp:199`).
    fn end_block(&mut self, _data: Option<&PlotData>) {
        // Remove all net attributes from object attributes dictionary
        self.clear_net_attribute();
    }
}
