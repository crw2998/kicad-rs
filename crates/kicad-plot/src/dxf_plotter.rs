//! `DXF_PLOTTER` — port of `common/plotters/DXF_plotter.cpp` and
//! `include/plotters/plotter_dxf.h` (R2004/AC1018-style output with the
//! R12-era TEXT entity emission KiCad writes).

use std::fmt::Write as _;

use kicad_core::kiround;
use kicad_font::font::Font;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
use kicad_font::FontMetrics;
use kicad_math::trigo::rotate_point_about;
use kicad_math::{
    Box2I, CornerStrategy, EdaAngle, ShapeLineChain, ShapePolySet, ShapeRect, Vector2D, Vector2I, Vector2L,
    ANGLE_90,
};

use crate::convert_shapes::{transform_oval_to_polygon, ErrorLoc};
use crate::dxf_colors::{DXF_COLOR_NAMES, DXF_COLOR_VALUES};
use crate::plotter::{
    base_plot_poly_chain, base_plot_text, base_text, Plotter, PlotterState,
};
use crate::types::{
    Color4D, DxfOutlineMode, FillType, LineStyle, PlotData, PlotFormat, PlotTextMode,
    DO_NOT_SET_LINE_WIDTH,
};

/// Oblique angle for DXF native text (`DXF_plotter.cpp:42`).
const DXF_OBLIQUE_ANGLE: f64 = 15.0;

/// `DXF_UNITS` (`plotter.h:51`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DxfUnits {
    Inch,
    Mm,
}

/// `DXF_LAYER_OUTPUT_MODE` (`plotter.h:122`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DxfLayerOutputMode {
    LayerName,
    LayerColorName,
    CurrentLayerName,
    CurrentLayerColorName,
}

/// `getDXFLineType` (`DXF_plotter.cpp:580`).
fn get_dxf_line_type(style: LineStyle) -> &'static str {
    match style {
        LineStyle::Default | LineStyle::Solid => "CONTINUOUS",
        LineStyle::Dash => "DASHED",
        LineStyle::Dot => "DOTTED",
        LineStyle::DashDot => "DASHDOT",
        LineStyle::DashDotDot => "DIVIDE",
    }
}

/// `formatCoord` (`DXF_plotter.cpp:720`): convert to string with 16 decimal
/// digits and remove trailing zeros.
fn format_coord(value: f64) -> String {
    let mut buf = format!("{:.16}", value);

    while buf.ends_with('0') {
        buf.pop();
    }

    buf
}

/// `containsNonAsciiChars` (`DXF_plotter.cpp:2005`).
fn contains_non_ascii_chars(string: &str) -> bool {
    string.chars().any(|c| c as u32 > 255)
}

#[derive(Debug, Clone)]
struct DxfLayout {
    name: &'static str,
    block_name: &'static str,
    block_record_handle: String,
    layout_handle: String,
    is_paper_space: bool,
}

/// `DXF_PLOTTER` (`plotter_dxf.h:283`).
pub struct DxfPlotter {
    st: PlotterState,
    out: String,

    text_as_lines: bool,
    current_color: Color4D,
    current_line_type: LineStyle,

    plot_units: DxfUnits,
    unit_scaling_factor: f64,
    measurement_directive: u32,
    ins_units: u32,

    handle: u64,
    model_space_handle: String,
    plot_style_normal_handle: String,
    plot_style_name_dict_handle: String,
    named_object_dict_handle: String,
    layout_dict_handle: String,
    dxf_layouts: Vec<DxfLayout>,
}

impl Default for DxfPlotter {
    fn default() -> Self {
        Self::new()
    }
}

impl DxfPlotter {
    /// `DXF_PLOTTER::DXF_PLOTTER` (`plotter_dxf.h:286`).
    pub fn new() -> Self {
        let mut p = DxfPlotter {
            st: PlotterState::default(),
            out: String::new(),
            text_as_lines: true,
            current_color: Color4D::BLACK,
            current_line_type: LineStyle::Solid,
            plot_units: DxfUnits::Inch,
            unit_scaling_factor: 0.0001,
            measurement_directive: 0,
            ins_units: 1,
            handle: 0,
            model_space_handle: String::new(),
            plot_style_normal_handle: String::new(),
            plot_style_name_dict_handle: String::new(),
            named_object_dict_handle: String::new(),
            layout_dict_handle: String::new(),
            dxf_layouts: Vec::new(),
        };
        p.set_units(DxfUnits::Inch);
        p
    }

    pub fn get_default_file_extension() -> &'static str {
        "dxf"
    }

    pub fn output(&self) -> &[u8] {
        self.out.as_bytes()
    }

    pub fn into_output(self) -> Vec<u8> {
        self.out.into_bytes()
    }

    /// `DXF_PLOTTER::SetUnits` (`DXF_plotter.cpp:695`).
    pub fn set_units(&mut self, unit: DxfUnits) {
        self.plot_units = unit;

        match unit {
            DxfUnits::Mm => {
                self.unit_scaling_factor = 0.00254;
                self.measurement_directive = 1;
                self.ins_units = 4;
            }
            DxfUnits::Inch => {
                self.unit_scaling_factor = 0.0001;
                self.measurement_directive = 0;
                self.ins_units = 1;
            }
        }
    }

    pub fn get_units(&self) -> DxfUnits {
        self.plot_units
    }

    pub fn get_unit_scaling(&self) -> f64 {
        self.unit_scaling_factor
    }

    pub fn get_measurement_directive(&self) -> u32 {
        self.measurement_directive
    }

    pub fn get_ins_units(&self) -> u32 {
        self.ins_units
    }

    /// `DXF_PLOTTER::FindNearestLegacyColor` (`DXF_plotter.cpp:601`).
    pub fn find_nearest_legacy_color(r: i32, g: i32, b: i32) -> usize {
        let mut nearest_color_value_index = 0usize;
        let mut nearest_distance = i32::MAX;

        for (trying, c) in DXF_COLOR_VALUES.iter().enumerate() {
            let (cb, cg, cr) = *c;
            let distance = (r - cr) * (r - cr) + (g - cg) * (g - cg) + (b - cb) * (b - cb);

            if distance < nearest_distance {
                nearest_distance = distance;
                nearest_color_value_index = trying;
            }
        }

        nearest_color_value_index
    }

    /// `DXF_PLOTTER::GetCurrentLayerName` (`DXF_plotter.cpp:648`).
    pub fn get_current_layer_name(
        &self,
        mode: DxfLayerOutputMode,
        layer_id: Option<i32>,
    ) -> String {
        let actual_layer_id = layer_id.unwrap_or(self.st.layer);

        match mode {
            DxfLayerOutputMode::LayerName | DxfLayerOutputMode::CurrentLayerName => {
                if self.st.layers_to_export.is_empty() {
                    let layer_color = if mode == DxfLayerOutputMode::CurrentLayerName {
                        self.current_color
                    } else {
                        self.st.render_settings.get_layer_color(actual_layer_id)
                    };

                    let color = Self::find_nearest_legacy_color(
                        (layer_color.r * 255.0) as i32,
                        (layer_color.g * 255.0) as i32,
                        (layer_color.b * 255.0) as i32,
                    );
                    return DXF_COLOR_NAMES[color].0.to_owned();
                }

                self.st
                    .layers_to_export
                    .iter()
                    .find(|(id, _)| *id == actual_layer_id)
                    .map(|(_, name)| name.clone())
                    .unwrap_or_else(|| "BLACK".to_owned())
            }

            DxfLayerOutputMode::LayerColorName | DxfLayerOutputMode::CurrentLayerColorName => {
                let layer_color = if mode == DxfLayerOutputMode::CurrentLayerColorName {
                    self.st.render_settings.get_layer_color(self.st.layer)
                } else {
                    self.st.render_settings.get_layer_color(actual_layer_id)
                };

                let color = Self::find_nearest_legacy_color(
                    (layer_color.r * 255.0) as i32,
                    (layer_color.g * 255.0) as i32,
                    (layer_color.b * 255.0) as i32,
                );
                DXF_COLOR_NAMES[color].0.to_owned()
            }
        }
    }

    /// `DXF_PLOTTER::nextHandle` (`DXF_plotter.cpp:760`).
    fn next_handle(&mut self) -> String {
        self.handle += 1;
        format!("{:X}", self.handle)
    }

    /// `DXF_PLOTTER::emitEntityHandle` (`DXF_plotter.cpp:766`).
    fn emit_entity_handle(
        &mut self,
        entity_type: &str,
        subclass: Option<&str>,
        layer_name: &str,
        owner: Option<&str>,
    ) -> String {
        let handle = self.next_handle();
        let owner = match owner {
            Some(o) if !o.is_empty() => o.to_owned(),
            _ => self.model_space_handle.clone(),
        };

        let _ = write!(
            self.out,
            "  0\n{}\n  5\n{}\n330\n{}\n100\nAcDbEntity\n  8\n{}\n",
            entity_type, handle, owner, layer_name
        );

        if let Some(subclass) = subclass {
            let _ = write!(self.out, "100\n{}\n", subclass);
        }

        handle
    }

    /// `DXF_PLOTTER::emitSymbolTableHeader` (`DXF_plotter.cpp:788`).
    fn emit_symbol_table_header(&mut self, table_name: &str, count: i32) -> String {
        let handle = self.next_handle();

        let _ = write!(
            self.out,
            "  0\nTABLE\n  2\n{}\n  5\n{}\n330\n0\n100\nAcDbSymbolTable\n 70\n{}\n",
            table_name, handle, count
        );

        handle
    }

    /// `DXF_PLOTTER::writeObjectsSection` (`DXF_plotter.cpp:1195`).
    fn write_objects_section(&mut self) {
        // Root Named Object Dictionary.
        let acad_group_dict_handle = self.next_handle();

        let _ = write!(
            self.out,
            "  0\nSECTION\n  2\nOBJECTS\n  0\nDICTIONARY\n  5\n{}\n330\n0\n\
100\nAcDbDictionary\n281\n1\n  3\nACAD_GROUP\n350\n{}\n  3\nACAD_LAYOUT\n350\n{}\n\
  3\nACAD_PLOTSTYLENAME\n350\n{}\n",
            self.named_object_dict_handle,
            acad_group_dict_handle,
            self.layout_dict_handle,
            self.plot_style_name_dict_handle
        );

        // ACAD_GROUP - empty, but the named-object root requires it.
        let _ = write!(
            self.out,
            "  0\nDICTIONARY\n  5\n{}\n330\n{}\n100\nAcDbDictionary\n281\n1\n",
            acad_group_dict_handle, self.named_object_dict_handle
        );

        // ACDBDICTIONARYWDFLT with the Normal placeholder default.
        let _ = write!(
            self.out,
            "  0\nACDBDICTIONARYWDFLT\n  5\n{}\n330\n{}\n100\nAcDbDictionary\n281\n1\n\
  3\nNormal\n350\n{}\n100\nAcDbDictionaryWithDefault\n340\n{}\n",
            self.plot_style_name_dict_handle,
            self.named_object_dict_handle,
            self.plot_style_normal_handle,
            self.plot_style_normal_handle
        );

        // ACDBPLACEHOLDER for the "Normal" plot style.
        let _ = write!(
            self.out,
            "  0\nACDBPLACEHOLDER\n  5\n{}\n330\n{}\n",
            self.plot_style_normal_handle, self.plot_style_name_dict_handle
        );

        // ACAD_LAYOUT names every LAYOUT object emitted below.
        let _ = write!(
            self.out,
            "  0\nDICTIONARY\n  5\n{}\n330\n{}\n100\nAcDbDictionary\n281\n1\n",
            self.layout_dict_handle, self.named_object_dict_handle
        );

        for l in &self.dxf_layouts {
            let _ = write!(self.out, "  3\n{}\n350\n{}\n", l.name, l.layout_handle);
        }

        const PAPER_NAME: &str = "A3";
        const PAPER_WIDTH_MM: f64 = 420.0;
        const PAPER_HEIGHT_MM: f64 = 297.0;
        const PLOT_FLAG_MODELTYPE: i32 = 1024;

        // Field set and ordering match what ODA File Converter writes for R2004.
        for (i, l) in self.dxf_layouts.clone().iter().enumerate() {
            let plot_layout_flag = if l.is_paper_space { 0 } else { PLOT_FLAG_MODELTYPE };

            let _ = write!(
                self.out,
                "  0\nLAYOUT\n  5\n{}\n330\n{}\n100\nAcDbPlotSettings\n  1\n\n  2\nnone_device\n  4\n{}\n  6\n\n\
 40\n0.0\n 41\n0.0\n 42\n0.0\n 43\n0.0\n 44\n{:.1}\n 45\n{:.1}\n 46\n0.0\n 47\n0.0\n 48\n0.0\n 49\n0.0\n\
140\n0.0\n141\n0.0\n142\n1.0\n143\n1.0\n 70\n{}\n 72\n1\n 73\n0\n 74\n5\n  7\n\n 75\n16\n 76\n0\n 77\n2\n 78\n300\n\
147\n1.0\n148\n0.0\n149\n0.0\n100\nAcDbLayout\n  1\n{}\n 70\n1\n 71\n{}\n 10\n0.0\n 20\n0.0\n 11\n{:.1}\n 21\n{:.1}\n\
 12\n0.0\n 22\n0.0\n 32\n0.0\n 14\n1e+20\n 24\n1e+20\n 34\n1e+20\n 15\n-1e+20\n 25\n-1e+20\n 35\n-1e+20\n\
146\n0.0\n 13\n0.0\n 23\n0.0\n 33\n0.0\n 16\n1.0\n 26\n0.0\n 36\n0.0\n 17\n0.0\n 27\n1.0\n 37\n0.0\n 76\n0\n330\n{}\n",
                l.layout_handle,
                self.layout_dict_handle,
                PAPER_NAME,
                PAPER_WIDTH_MM,
                PAPER_HEIGHT_MM,
                plot_layout_flag,
                l.name,
                i,
                PAPER_WIDTH_MM,
                PAPER_HEIGHT_MM,
                l.block_record_handle
            );
        }

        let _ = write!(self.out, "  0\nENDSEC\n");
    }

    /// `DXF_PLOTTER::plotOneLineOfText` (`DXF_plotter.cpp:2093`).
    fn plot_one_line_of_text(
        &mut self,
        pos: Vector2I,
        color: Color4D,
        text: &str,
        attributes: &TextAttributes,
    ) {
        // Emit text as a TEXT entity. This loses formatting and shape but
        // it's more useful as a CAD object.
        let origin_dev = self.st.user_to_device_coordinates(pos);
        self.set_color(color);
        let layer_name = self.get_current_layer_name(DxfLayerOutputMode::CurrentLayerName, None);

        let size_dev = self.st.user_to_device_size_v(attributes.size);

        let h_code = match attributes.halign {
            GrTextHAlign::Left => 0,
            GrTextHAlign::Center => 1,
            GrTextHAlign::Right => 2,
            GrTextHAlign::Indeterminate => 0,
        };

        let v_code = match attributes.valign {
            GrTextVAlign::Top => 3,
            GrTextVAlign::Center => 2,
            GrTextVAlign::Bottom => 1,
            GrTextVAlign::Indeterminate => 0,
        };

        let text_style = if attributes.bold {
            if attributes.italic {
                "KICADBI"
            } else {
                "KICADB"
            }
        } else if attributes.italic {
            "KICADI"
        } else {
            "KICAD"
        };

        // The DXF spec requires two AcDbText subclass markers on TEXT, with
        // group 73 (vertical alignment) scoped under the second one.
        self.emit_entity_handle("TEXT", Some("AcDbText"), &layer_name, None);

        let _ = write!(
            self.out,
            " 10\n{}\n 20\n{}\n 30\n0\n 40\n{}\n",
            format_coord(origin_dev.x),
            format_coord(origin_dev.y),
            format_coord(size_dev.y)
        );

        // Our overline character (~) must be converted to the appropriate
        // control sequence %%O or %%o; encoding is Latin1.
        let mut brace_nesting = 0;
        let mut overbar_depth = -1;

        let _ = writeln!(self.out, "  1");

        let chars: Vec<char> = text.chars().collect();
        let mut i = 0usize;

        while i < chars.len() {
            let ch = chars[i];

            if ch as u32 > 255 {
                // I can't encode this...
                self.out.push('?');
            } else {
                if ch == '~' && i + 1 < chars.len() && chars[i + 1] == '{' {
                    let _ = write!(self.out, "%%o");
                    overbar_depth = brace_nesting;

                    // Skip the '{'
                    i += 2;
                    continue;
                } else if ch == '{' {
                    brace_nesting += 1;
                } else if ch == '}' {
                    if brace_nesting > 0 {
                        brace_nesting -= 1;
                    }

                    if brace_nesting == overbar_depth {
                        let _ = write!(self.out, "%%O");
                        overbar_depth = -1;
                        i += 1;
                        continue;
                    }
                }

                self.out.push(ch);
            }

            i += 1;
        }

        let _ = writeln!(self.out);

        // Remaining AcDbText fields, plus the second AcDbText marker.
        let _ = write!(
            self.out,
            " 50\n{:.8}\n 41\n{}\n 51\n{:.8}\n  7\n{}\n 71\n{}\n 72\n{}\n 11\n{}\n 21\n{}\n 31\n0\n\
100\nAcDbText\n 73\n{}\n",
            attributes.angle.as_degrees(),
            format_coord((size_dev.x / size_dev.y).abs()),
            if attributes.italic { DXF_OBLIQUE_ANGLE } else { 0.0 },
            text_style,
            if attributes.mirrored { 2 } else { 0 },
            h_code,
            format_coord(origin_dev.x),
            format_coord(origin_dev.y),
            v_code
        );
    }
}

/// `arcPts` (`DXF_plotter.cpp:1561`): approximate an arc in the old way.
fn arc_pts(center: Vector2D, a_start_angle: EdaAngle, a_angle: EdaAngle, radius: f64) -> Vec<Vector2I> {
    let mut pts: Vec<Vector2I> = Vec::new();

    let mut start_angle = -a_start_angle;
    let mut end_angle = start_angle - a_angle;
    let delta = EdaAngle::from_degrees(5.0); // increment to draw circles

    if start_angle > end_angle {
        std::mem::swap(&mut start_angle, &mut end_angle);
    }

    // Usual trig arc plotting routine...
    let start = Vector2I::new(
        kiround(center.x + radius * (-start_angle).cos()),
        kiround(center.y + radius * (-start_angle).sin()),
    );
    pts.push(start);

    let mut ii = start_angle + delta;

    while ii < end_angle {
        pts.push(Vector2I::new(
            kiround(center.x + radius * (-ii).cos()),
            kiround(center.y + radius * (-ii).sin()),
        ));
        ii += delta;
    }

    pts.push(Vector2I::new(
        kiround(center.x + radius * (-end_angle).cos()),
        kiround(center.y + radius * (-end_angle).sin()),
    ));

    pts
}

impl Plotter for DxfPlotter {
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
        PlotFormat::Dxf
    }

    /// `DXF_PLOTTER::SetTextMode` (`plotter_dxf.h:307`).
    fn set_text_mode(&mut self, mode: PlotTextMode) {
        if mode != PlotTextMode::Default {
            self.text_as_lines = mode != PlotTextMode::Native;
        }
    }

    /// `DXF_PLOTTER::SetViewport` (`DXF_plotter.cpp:736`).
    fn set_viewport(&mut self, offset: Vector2I, ius_per_decimil: f64, scale: f64, _mirror: bool) {
        self.st.plot_offset = offset;
        self.st.plot_scale = scale;

        // DXF paper is 'virtual' so there is no need of a paper size.
        self.st.paper_size = Vector2I::new(0, 0);

        self.st.ius_per_decimil = ius_per_decimil;
        // Gives a DXF in decimils, then scaled for the current units
        self.st.iu_per_device_unit = (1.0 / ius_per_decimil) * self.get_unit_scaling();

        self.st.plot_mirror = false; // No mirroring on DXF
        self.current_color = Color4D::BLACK;
    }

    /// `DXF_PLOTTER::StartPlot` (`DXF_plotter.cpp:806`).
    fn start_plot(&mut self, _page_number: &str) -> bool {
        self.out.clear();

        // Reset state so a single DXF_PLOTTER instance can be reused.
        self.handle = 0;
        self.model_space_handle.clear();

        // Tagged AC1018 (R2004) because the LAYER table emits the 420
        // true-color group.
        let _ = write!(
            self.out,
            "  0\nSECTION\n  2\nHEADER\n  9\n$ACADVER\n  1\nAC1018\n  9\n$HANDSEED\n  5\nFFFFFFFF\n\
  9\n$ANGBASE\n  50\n0.0\n  9\n$ANGDIR\n  70\n1\n  9\n$MEASUREMENT\n  70\n{}\n  9\n$INSUNITS\n  70\n{}\n\
  0\nENDSEC\n",
            self.get_measurement_directive(),
            self.get_ins_units()
        );

        let _ = write!(self.out, "  0\nSECTION\n  2\nTABLES\n");

        // AutoCAD refuses to load R2000+ files lacking an ACAD APPID entry.
        let appid_table_handle = self.emit_symbol_table_header("APPID", 1);

        let next = self.next_handle();
        let _ = write!(
            self.out,
            "  0\nAPPID\n  5\n{}\n330\n{}\n100\nAcDbSymbolTableRecord\n100\nAcDbRegAppTableRecord\n\
  2\nACAD\n 70\n0\n  0\nENDTAB\n",
            next, appid_table_handle
        );

        // Linetype table.
        struct LtypePattern {
            name: &'static str,
            description: &'static str,
            element_count: i32,
            pattern_length: f64,
            dashes: &'static str,
        }

        static LTYPES: [LtypePattern; 6] = [
            LtypePattern { name: "ByBlock", description: "", element_count: 0, pattern_length: 0.0, dashes: "" },
            LtypePattern { name: "ByLayer", description: "", element_count: 0, pattern_length: 0.0, dashes: "" },
            LtypePattern { name: "CONTINUOUS", description: "Solid line", element_count: 0, pattern_length: 0.0, dashes: "" },
            LtypePattern {
                name: "DASHDOT",
                description: "Dash Dot ____ _ ____ _",
                element_count: 4,
                pattern_length: 2.0,
                dashes: " 49\n1.25\n 74\n0\n 49\n-0.25\n 74\n0\n 49\n0.25\n 74\n0\n 49\n-0.25\n 74\n0\n",
            },
            LtypePattern {
                name: "DASHED",
                description: "Dashed __ __ __ __ __",
                element_count: 2,
                pattern_length: 0.75,
                dashes: " 49\n0.5\n 74\n0\n 49\n-0.25\n 74\n0\n",
            },
            LtypePattern {
                name: "DOTTED",
                description: "Dotted .  .  .  .",
                element_count: 2,
                pattern_length: 0.2,
                dashes: " 49\n0.0\n 74\n0\n 49\n-0.2\n 74\n0\n",
            },
        ];

        let ltype_table_handle = self.emit_symbol_table_header("LTYPE", LTYPES.len() as i32);

        for lt in &LTYPES {
            let next = self.next_handle();
            let _ = write!(
                self.out,
                "  0\nLTYPE\n  5\n{}\n330\n{}\n100\nAcDbSymbolTableRecord\n100\nAcDbLinetypeTableRecord\n\
  2\n{}\n 70\n0\n  3\n{}\n 72\n65\n 73\n{}\n 40\n{}\n{}",
                next, ltype_table_handle, lt.name, lt.description, lt.element_count, lt.pattern_length, lt.dashes
            );
        }

        let _ = write!(self.out, "  0\nENDTAB\n");

        // STYLE table - one entry per bold/italic combination.
        let style_table_handle = self.emit_symbol_table_header("STYLE", 4);

        static STYLE_NAME: [&str; 4] = ["KICAD", "KICADB", "KICADI", "KICADBI"];

        for (i, name) in STYLE_NAME.iter().enumerate() {
            let next = self.next_handle();
            let _ = write!(
                self.out,
                "  0\nSTYLE\n  5\n{}\n330\n{}\n100\nAcDbSymbolTableRecord\n100\nAcDbTextStyleTableRecord\n\
  2\n{}\n 70\n0\n 40\n0\n 41\n1\n 42\n1\n 50\n{}\n 71\n0\n  3\nisocp.shx\n",
                next,
                style_table_handle,
                name,
                crate::format::fmt_g(if i < 2 { 0.0 } else { DXF_OBLIQUE_ANGLE })
            );
        }

        let _ = write!(self.out, "  0\nENDTAB\n");

        let mut num_layers = if self.st.layers_to_export.is_empty() {
            DXF_COLOR_NAMES.len() as i32
        } else {
            self.st.layers_to_export.len() as i32
        };

        // If printing in monochrome, only output the black layer
        if !self.st.color_mode && self.st.layers_to_export.is_empty() {
            num_layers = 1;
        }

        // Every LAYER record must carry a 390 hard-pointer to a
        // PlotStyleName object; the +1 on the count is the default layer "0".
        let layer_table_handle = self.emit_symbol_table_header("LAYER", num_layers + 1);

        self.plot_style_normal_handle = self.next_handle();
        self.plot_style_name_dict_handle = self.next_handle();

        // Default layer "0" is required by name in the LAYER table.
        let next = self.next_handle();
        let _ = write!(
            self.out,
            "  0\nLAYER\n  5\n{}\n330\n{}\n100\nAcDbSymbolTableRecord\n100\nAcDbLayerTableRecord\n\
  2\n0\n 70\n0\n 62\n7\n  6\nCONTINUOUS\n390\n{}\n",
            next, layer_table_handle, self.plot_style_normal_handle
        );

        #[allow(clippy::needless_range_loop)]
        for i in 0..num_layers as usize {
            let (layer_name, color_number, actual_color) = if !self.st.layers_to_export.is_empty()
            {
                let layer_id = self.st.layers_to_export[i].0;
                let layer_name =
                    self.get_current_layer_name(DxfLayerOutputMode::LayerName, Some(layer_id));
                let color_name =
                    self.get_current_layer_name(DxfLayerOutputMode::LayerColorName, Some(layer_id));

                let color_number = DXF_COLOR_NAMES
                    .iter()
                    .find(|(name, _)| *name == color_name)
                    .map(|(_, idx)| *idx)
                    .unwrap_or(7); // Default to white/black

                let actual_color = self.st.render_settings.get_layer_color(layer_id);
                (layer_name, color_number, Some(actual_color))
            } else {
                (DXF_COLOR_NAMES[i].0.to_owned(), DXF_COLOR_NAMES[i].1, None)
            };

            let next = self.next_handle();
            let _ = write!(
                self.out,
                "  0\nLAYER\n  5\n{}\n330\n{}\n100\nAcDbSymbolTableRecord\n100\nAcDbLayerTableRecord\n\
  2\n{}\n 70\n0\n 62\n{}\n",
                next, layer_table_handle, layer_name, color_number
            );

            if let Some(actual_color) = actual_color {
                // Group 420 carries the 24-bit true color introduced in R2004.
                let r = (actual_color.r * 255.0) as i32;
                let g = (actual_color.g * 255.0) as i32;
                let b = (actual_color.b * 255.0) as i32;

                let true_color_value = (r << 16) | (g << 8) | b;

                let _ = write!(self.out, "420\n{}\n", true_color_value);
            }

            // 6 (linetype) and 390 (plot style) are mandatory on R2000+ LAYER.
            let _ = write!(
                self.out,
                "  6\nCONTINUOUS\n390\n{}\n",
                self.plot_style_normal_handle
            );
        }

        let _ = write!(self.out, "  0\nENDTAB\n");

        // Empty headers satisfy AutoCAD's R2000+ reader.
        for table_name in ["VPORT", "VIEW", "UCS"] {
            self.emit_symbol_table_header(table_name, 0);
            let _ = write!(self.out, "  0\nENDTAB\n");
        }

        // DIMSTYLE uses group code 105 and carries an extra
        // AcDbDimStyleTable subclass marker.
        let dimstyle_table_handle = self.emit_symbol_table_header("DIMSTYLE", 1);

        let next = self.next_handle();
        let _ = write!(
            self.out,
            "100\nAcDbDimStyleTable\n 71\n0\n  0\nDIMSTYLE\n105\n{}\n330\n{}\n\
100\nAcDbSymbolTableRecord\n100\nAcDbDimStyleTableRecord\n  2\nStandard\n 70\n0\n  0\nENDTAB\n",
            next, dimstyle_table_handle
        );

        // R2004 mandates three empty layout blocks.
        let block_record_table_handle = self.emit_symbol_table_header("BLOCK_RECORD", 3);

        self.model_space_handle = self.next_handle();
        let paper_space_br = self.next_handle();
        let paper_space0_br = self.next_handle();

        let lh1 = self.next_handle();
        let lh2 = self.next_handle();
        let lh3 = self.next_handle();
        self.dxf_layouts = vec![
            DxfLayout {
                name: "Model",
                block_name: "*Model_Space",
                block_record_handle: self.model_space_handle.clone(),
                layout_handle: lh1,
                is_paper_space: false,
            },
            DxfLayout {
                name: "Layout1",
                block_name: "*Paper_Space",
                block_record_handle: paper_space_br,
                layout_handle: lh2,
                is_paper_space: true,
            },
            DxfLayout {
                name: "Layout2",
                block_name: "*Paper_Space0",
                block_record_handle: paper_space0_br,
                layout_handle: lh3,
                is_paper_space: true,
            },
        ];

        // The root Named Object Dictionary and ACAD_LAYOUT live in OBJECTS.
        self.named_object_dict_handle = self.next_handle();
        self.layout_dict_handle = self.next_handle();

        for l in self.dxf_layouts.clone() {
            let _ = write!(
                self.out,
                "  0\nBLOCK_RECORD\n  5\n{}\n330\n{}\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n\
  2\n{}\n340\n{}\n 70\n0\n280\n1\n281\n0\n",
                l.block_record_handle, block_record_table_handle, l.block_name, l.layout_handle
            );
        }

        let _ = write!(self.out, "  0\nENDTAB\n  0\nENDSEC\n");

        // Three empty BLOCK/ENDBLK pairs back the three BLOCK_RECORD entries.
        let _ = write!(self.out, "  0\nSECTION\n  2\nBLOCKS\n");

        for l in self.dxf_layouts.clone() {
            let h1 = self.next_handle();
            let h2 = self.next_handle();
            let _ = write!(
                self.out,
                "  0\nBLOCK\n  5\n{}\n330\n{}\n100\nAcDbEntity\n{}  8\n0\n100\nAcDbBlockBegin\n\
  2\n{}\n 70\n0\n 10\n0.0\n 20\n0.0\n 30\n0.0\n  3\n{}\n  1\n\n  0\nENDBLK\n  5\n{}\n330\n{}\n\
100\nAcDbEntity\n{}  8\n0\n100\nAcDbBlockEnd\n",
                h1,
                l.block_record_handle,
                if l.is_paper_space { " 67\n1\n" } else { "" },
                l.block_name,
                l.block_name,
                h2,
                l.block_record_handle,
                if l.is_paper_space { " 67\n1\n" } else { "" }
            );
        }

        let _ = write!(self.out, "  0\nENDSEC\n");

        // Begin ENTITIES section
        let _ = write!(self.out, "  0\nSECTION\n  2\nENTITIES\n");

        true
    }

    /// `DXF_PLOTTER::EndPlot` (`DXF_plotter.cpp:1343`).
    fn end_plot(&mut self) -> bool {
        let _ = write!(self.out, "  0\nENDSEC\n");

        self.write_objects_section();

        let _ = write!(self.out, "  0\nEOF\n");
        true
    }

    /// `DXF_PLOTTER::SetColor` (`DXF_plotter.cpp:1363`).
    fn set_color(&mut self, color: Color4D) {
        if self.st.color_mode || color == Color4D::BLACK || color == Color4D::WHITE {
            self.current_color = color;
        } else {
            self.current_color = Color4D::BLACK;
        }
    }

    // No support for linewidths in DXF.
    fn set_current_line_width(&mut self, _width: i32, _data: Option<&PlotData>) {}

    /// `DXF_PLOTTER::SetDash` (`DXF_plotter.cpp:1680`).
    fn set_dash(&mut self, _line_width: i32, line_style: LineStyle) {
        self.current_line_type = line_style;
    }

    /// `DXF_PLOTTER::Rect` (`DXF_plotter.cpp:1378`).
    fn rect(&mut self, p1: Vector2I, p2: Vector2I, fill: FillType, width: i32, corner_radius: i32) {
        if corner_radius > 0 {
            let mut box2 = Box2I::new(p1, Vector2L::new((p2.x - p1.x) as i64, (p2.y - p1.y) as i64));
            box2.normalize();
            let mut rect = ShapeRect::from_box(&box2);
            rect.set_radius(corner_radius);
            let outline = rect.outline();
            self.plot_poly_chain(&outline, fill, width, None);
            return;
        }

        if p1 != p2 {
            self.move_to(p1);
            self.line_to(Vector2I::new(p1.x, p2.y));
            self.line_to(Vector2I::new(p2.x, p2.y));
            self.line_to(Vector2I::new(p2.x, p1.y));
            self.finish_to(Vector2I::new(p1.x, p1.y));
        } else {
            // Draw as a point
            let layer_name =
                self.get_current_layer_name(DxfLayerOutputMode::CurrentLayerName, None);

            let point_dev = self.st.user_to_device_coordinates(p1);

            self.emit_entity_handle("POINT", Some("AcDbPoint"), &layer_name, None);
            let _ = write!(
                self.out,
                " 10\n{}\n 20\n{}\n 30\n0\n",
                format_coord(point_dev.x),
                format_coord(point_dev.y)
            );
        }
    }

    /// `DXF_PLOTTER::Circle` (`DXF_plotter.cpp:1416`).
    fn circle(&mut self, centre: Vector2I, diameter: i32, fill: FillType, _width: i32) {
        let radius = self.st.user_to_device_size((diameter / 2) as f64);
        let centre_dev = self.st.user_to_device_coordinates(centre);

        let layer = self.get_current_layer_name(DxfLayerOutputMode::CurrentLayerName, None);

        if radius > 0.0 {
            if fill == FillType::NoFill {
                self.emit_entity_handle("CIRCLE", Some("AcDbCircle"), &layer, None);
                let _ = write!(
                    self.out,
                    " 10\n{}\n 20\n{}\n 30\n0\n 40\n{}\n",
                    format_coord(centre_dev.x),
                    format_coord(centre_dev.y),
                    format_coord(radius)
                );
            } else if fill == FillType::FilledShape {
                let r = radius * 0.5;

                // 10/20/30 is the 2D polyline elevation dummy point.
                let poly_handle =
                    self.emit_entity_handle("POLYLINE", Some("AcDb2dPolyline"), &layer, None);
                let r_str = format_coord(radius);

                let _ = write!(
                    self.out,
                    " 66\n1\n 10\n0\n 20\n0\n 30\n0\n 70\n1\n 40\n{}\n 41\n{}\n",
                    r_str, r_str
                );

                for offset in [-r, r] {
                    self.emit_entity_handle("VERTEX", Some("AcDbVertex"), &layer, Some(&poly_handle));
                    let _ = write!(
                        self.out,
                        "100\nAcDb2dVertex\n 10\n{}\n 20\n{}\n 30\n0\n 42\n1.0\n",
                        format_coord(centre_dev.x + offset),
                        format_coord(centre_dev.y)
                    );
                }

                self.emit_entity_handle("SEQEND", None, &layer, Some(&poly_handle));
            }
        } else {
            // Draw as a point
            self.emit_entity_handle("POINT", Some("AcDbPoint"), &layer, None);
            let _ = write!(
                self.out,
                " 10\n{}\n 20\n{}\n 30\n0\n",
                format_coord(centre_dev.x),
                format_coord(centre_dev.y)
            );
        }
    }

    /// `DXF_PLOTTER::PlotPoly` (`DXF_plotter.cpp:1476`).
    fn plot_poly(
        &mut self,
        corner_list: &[Vector2I],
        fill: FillType,
        width: i32,
        _data: Option<&PlotData>,
    ) {
        if corner_list.len() <= 1 {
            return;
        }

        let last = corner_list.len() - 1;

        // Plot outlines with lines (thickness = 0) to define the polygon
        if width <= 0 || fill == FillType::NoFill {
            self.move_to(corner_list[0]);

            for corner in &corner_list[1..] {
                self.line_to(*corner);
            }

            // Close polygon if 'fill' requested
            if fill != FillType::NoFill && corner_list[last] != corner_list[0] {
                self.line_to(corner_list[0]);
            }

            self.pen_finish();
            return;
        }

        // The polygon outline has thickness, and is filled.  Build and plot
        // the polygon which contains the initial polygon and its thick
        // outline.
        let mut buffer_outline = ShapePolySet::new();
        let mut buffer_polybase = ShapePolySet::new();

        buffer_polybase.new_outline();

        // enter outline as polygon:
        let max_error = self.get_plotter_arc_high_def();

        for window in corner_list.windows(2) {
            transform_oval_to_polygon(
                &mut buffer_outline,
                window[0],
                window[1],
                width,
                max_error,
                ErrorLoc::Inside,
                0,
            );
        }

        // enter the initial polygon:
        for corner in corner_list {
            buffer_polybase.append(*corner);
        }

        // Merge polygons to build the polygon which contains the initial
        // polygon and its thick outline
        buffer_polybase.boolean_add(&buffer_outline);
        buffer_polybase.fracture(false);

        if buffer_polybase.outline_count() < 1 {
            // should not happen
            return;
        }

        let path = buffer_polybase.outline(0).clone();

        if path.point_count() < 2 {
            // should not happen
            return;
        }

        // Now, output the final polygon to DXF file:
        let last = path.point_count() - 1;
        let start_point = path.cpoint(0);
        self.move_to(start_point);

        for ii in 1..path.point_count() {
            self.line_to(path.cpoint(ii));
        }

        // Close polygon, if needed
        let end_point = path.cpoint(last);

        if end_point != start_point {
            self.line_to(start_point);
        }

        self.pen_finish();
    }

    /// `DXF_PLOTTER::PlotPoly( const SHAPE_LINE_CHAIN&, ... )`
    /// (`DXF_plotter.cpp:1599`).
    fn plot_poly_chain(
        &mut self,
        line_chain: &ShapeLineChain,
        fill: FillType,
        width: i32,
        data: Option<&PlotData>,
    ) {
        let mut handled_arcs: Vec<i32> = Vec::new();
        let mut corner_list: Vec<Vector2I> = Vec::new();

        for ii in 0..line_chain.segment_count() {
            if line_chain.is_arc_segment(ii) {
                let arc_index = line_chain.arc_index(ii);

                if !handled_arcs.contains(&arc_index) {
                    handled_arcs.push(arc_index);
                    let arc = line_chain.arc(arc_index as usize);
                    let center = arc.get_center();
                    let pts = arc_pts(
                        Vector2D::new(center.x as f64, center.y as f64),
                        arc.get_start_angle(),
                        arc.get_central_angle(),
                        arc.get_radius(),
                    );

                    for pt in pts.iter().rev() {
                        corner_list.push(*pt);
                    }
                }
            } else {
                let seg = line_chain.segment(ii);
                corner_list.push(seg.a);
                corner_list.push(seg.b);
            }
        }

        if line_chain.is_closed()
            && !corner_list.is_empty()
            && corner_list.first() != corner_list.last()
        {
            corner_list.push(line_chain.cpoint(0));
        }

        self.plot_poly(&corner_list, fill, width, data);
    }

    /// `DXF_PLOTTER::PenTo` (`DXF_plotter.cpp:1636`).
    fn pen_to(&mut self, pos: Vector2I, plume: u8) {
        if plume == b'Z' {
            return;
        }

        let pos_dev = self.st.user_to_device_coordinates(pos);
        let pen_lastpos_dev = self.st.user_to_device_coordinates(self.st.pen_lastpos);

        if self.st.pen_lastpos != pos && plume == b'D' {
            // DXF LINE
            let layer = self.get_current_layer_name(DxfLayerOutputMode::CurrentLayerName, None);
            let lname = get_dxf_line_type(self.current_line_type);

            // The linetype name (6) sits on the AcDbEntity side, before the
            // AcDbLine marker.
            let handle = self.next_handle();
            let _ = write!(
                self.out,
                "  0\nLINE\n  5\n{}\n330\n{}\n100\nAcDbEntity\n  8\n{}\n  6\n{}\n100\nAcDbLine\n\
 10\n{}\n 20\n{}\n 30\n0\n 11\n{}\n 21\n{}\n 31\n0\n",
                handle,
                self.model_space_handle,
                layer,
                lname,
                format_coord(pen_lastpos_dev.x),
                format_coord(pen_lastpos_dev.y),
                format_coord(pos_dev.x),
                format_coord(pos_dev.y)
            );
        }

        self.st.pen_lastpos = pos;
    }

    /// `DXF_PLOTTER::Arc` (`DXF_plotter.cpp:1689`).
    fn arc(
        &mut self,
        center: Vector2D,
        a_start_angle: EdaAngle,
        a_angle: EdaAngle,
        radius: f64,
        _fill: FillType,
        _width: i32,
    ) {
        if radius <= 0.0 {
            return;
        }

        let mut start_angle = -a_start_angle;
        let mut end_angle = start_angle - a_angle;

        // In DXF, arcs are drawn CCW.  If startAngle > endAngle, it is CW,
        // so transform it to CCW
        if end_angle < start_angle {
            std::mem::swap(&mut start_angle, &mut end_angle);
        }

        let center_i = Vector2I::new(kiround(center.x), kiround(center.y));
        let centre_device = self.st.user_to_device_coordinates(center_i);
        let radius_device = self.st.user_to_device_size(radius);

        // ARC carries two subclass markers, AcDbCircle then AcDbArc.
        let layer = self.get_current_layer_name(DxfLayerOutputMode::CurrentLayerName, None);

        self.emit_entity_handle("ARC", Some("AcDbCircle"), &layer, None);
        let _ = write!(
            self.out,
            " 10\n{}\n 20\n{}\n 30\n0\n 40\n{}\n100\nAcDbArc\n 50\n{:.8}\n 51\n{:.8}\n",
            format_coord(centre_device.x),
            format_coord(centre_device.y),
            format_coord(radius_device),
            start_angle.as_degrees(),
            end_angle.as_degrees()
        );
    }

    /// `DXF_PLOTTER::ThickSegment` (`DXF_plotter.cpp:1726`).
    fn thick_segment(&mut self, start: Vector2I, end: Vector2I, width: i32, data: Option<&PlotData>) {
        let sketch = matches!(data.and_then(|d| d.dxf_mode()), Some(DxfOutlineMode::Sketch));

        if sketch {
            let mut outline_buffer = ShapePolySet::new();
            let max_error = self.get_plotter_arc_high_def();
            transform_oval_to_polygon(
                &mut outline_buffer,
                start,
                end,
                width,
                max_error,
                ErrorLoc::Inside,
                0,
            );
            let path = outline_buffer.outline(0).clone();

            let mut corner_list: Vec<Vector2I> = Vec::with_capacity(path.point_count() as usize);

            for jj in 0..path.point_count() {
                corner_list.push(path.cpoint(jj));
            }

            // Ensure the polygon is closed
            if corner_list[0] != corner_list[corner_list.len() - 1] {
                corner_list.push(corner_list[0]);
            }

            self.plot_poly(&corner_list, FillType::NoFill, DO_NOT_SET_LINE_WIDTH, None);
        } else {
            self.move_to(start);
            self.finish_to(end);
        }
    }

    /// `DXF_PLOTTER::ThickArc` (`DXF_plotter.cpp:1757`).
    fn thick_arc(
        &mut self,
        centre: Vector2D,
        start_angle: EdaAngle,
        angle: EdaAngle,
        radius: f64,
        width: i32,
        data: Option<&PlotData>,
    ) {
        let sketch = matches!(data.and_then(|d| d.dxf_mode()), Some(DxfOutlineMode::Sketch));

        if sketch {
            self.arc(
                centre,
                start_angle,
                angle,
                radius - (width / 2) as f64,
                FillType::NoFill,
                DO_NOT_SET_LINE_WIDTH,
            );
            self.arc(
                centre,
                start_angle,
                angle,
                radius + (width / 2) as f64,
                FillType::NoFill,
                DO_NOT_SET_LINE_WIDTH,
            );
        } else {
            self.arc(centre, start_angle, angle, radius, FillType::NoFill, DO_NOT_SET_LINE_WIDTH);
        }
    }

    /// `DXF_PLOTTER::ThickRect` (`DXF_plotter.cpp:1774`).
    fn thick_rect(&mut self, p1: Vector2I, p2: Vector2I, width: i32, data: Option<&PlotData>) {
        let sketch = matches!(data.and_then(|d| d.dxf_mode()), Some(DxfOutlineMode::Sketch));

        if sketch {
            let mut offsetp1 = Vector2I::new(p1.x - width / 2, p1.y - width / 2);
            let mut offsetp2 = Vector2I::new(p2.x + width / 2, p2.y + width / 2);
            self.rect(offsetp1, offsetp2, FillType::NoFill, DO_NOT_SET_LINE_WIDTH, 0);

            offsetp1.x += width;
            offsetp1.y += width;
            offsetp2.x -= width;
            offsetp2.y -= width;
            self.rect(offsetp1, offsetp2, FillType::NoFill, DO_NOT_SET_LINE_WIDTH, 0);
        } else {
            self.rect(p1, p2, FillType::NoFill, DO_NOT_SET_LINE_WIDTH, 0);
        }
    }

    /// `DXF_PLOTTER::ThickCircle` (`DXF_plotter.cpp:1797`).
    fn thick_circle(&mut self, pos: Vector2I, diametre: i32, width: i32, data: Option<&PlotData>) {
        let sketch = matches!(data.and_then(|d| d.dxf_mode()), Some(DxfOutlineMode::Sketch));

        if sketch {
            self.circle(pos, diametre - width, FillType::NoFill, DO_NOT_SET_LINE_WIDTH);
            self.circle(pos, diametre + width, FillType::NoFill, DO_NOT_SET_LINE_WIDTH);
        } else {
            self.circle(pos, diametre, FillType::NoFill, DO_NOT_SET_LINE_WIDTH);
        }
    }

    /// `DXF_PLOTTER::FilledCircle` (`DXF_plotter.cpp:1813`).
    fn filled_circle(&mut self, pos: Vector2I, diametre: i32, data: Option<&PlotData>) {
        let sketch = matches!(data.and_then(|d| d.dxf_mode()), Some(DxfOutlineMode::Sketch));

        if sketch {
            self.circle(pos, diametre, FillType::NoFill, DO_NOT_SET_LINE_WIDTH);
        } else {
            self.circle(pos, diametre, FillType::FilledShape, 0);
        }
    }

    /// `DXF_PLOTTER::ThickPoly` (`DXF_plotter.cpp:1824`).
    fn thick_poly(&mut self, poly: &ShapePolySet, width: i32, data: Option<&PlotData>) {
        let sketch = matches!(data.and_then(|d| d.dxf_mode()), Some(DxfOutlineMode::Sketch));

        if sketch {
            let max_error = self.get_plotter_arc_high_def();

            let mut outline = poly.clone_drop_triangulation();
            outline.inflate(width / 2, CornerStrategy::RoundAllCorners, max_error, false);
            let chain = outline.outline(0).clone();
            base_plot_poly_chain(self, &chain, FillType::NoFill, DO_NOT_SET_LINE_WIDTH, data);

            let mut outline = poly.clone_drop_triangulation();
            outline.deflate(width / 2, CornerStrategy::RoundAllCorners, max_error);
            let chain = outline.outline(0).clone();
            base_plot_poly_chain(self, &chain, FillType::NoFill, DO_NOT_SET_LINE_WIDTH, data);
        } else {
            let chain = poly.outline(0).clone();
            base_plot_poly_chain(self, &chain, FillType::NoFill, width, data);
        }
    }

    /// `DXF_PLOTTER::FlashPadOval` (`DXF_plotter.cpp:1845`).
    fn flash_pad_oval(
        &mut self,
        pos: Vector2I,
        a_size: Vector2I,
        a_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let mut size = a_size;
        let mut orient = a_orient;

        // The chip is reduced to an oval tablet with size.y > size.x
        if size.x > size.y {
            std::mem::swap(&mut size.x, &mut size.y);
            orient += ANGLE_90;
        }

        self.thick_oval(pos, size, orient, DO_NOT_SET_LINE_WIDTH, data);
    }

    /// `DXF_PLOTTER::FlashPadCircle` (`DXF_plotter.cpp:1865`).
    fn flash_pad_circle(&mut self, pos: Vector2I, diametre: i32, _data: Option<&PlotData>) {
        self.circle(pos, diametre, FillType::NoFill, DO_NOT_SET_LINE_WIDTH);
    }

    /// `DXF_PLOTTER::FlashPadRect` (`DXF_plotter.cpp:1872`).
    fn flash_pad_rect(
        &mut self,
        pos: Vector2I,
        pad_size: Vector2I,
        orient: EdaAngle,
        _data: Option<&PlotData>,
    ) {
        let mut size = Vector2I::new(pad_size.x / 2, pad_size.y / 2);

        if size.x < 0 {
            size.x = 0;
        }

        if size.y < 0 {
            size.y = 0;
        }

        // If a dimension is zero, the trace is reduced to 1 line
        if size.x == 0 {
            let mut start = Vector2I::new(pos.x, pos.y - size.y);
            let mut end = Vector2I::new(pos.x, pos.y + size.y);
            rotate_point_about(&mut start, pos, orient);
            rotate_point_about(&mut end, pos, orient);
            self.move_to(start);
            self.finish_to(end);
            return;
        }

        if size.y == 0 {
            let mut start = Vector2I::new(pos.x - size.x, pos.y);
            let mut end = Vector2I::new(pos.x + size.x, pos.y);
            rotate_point_about(&mut start, pos, orient);
            rotate_point_about(&mut end, pos, orient);
            self.move_to(start);
            self.finish_to(end);
            return;
        }

        let mut start = Vector2I::new(pos.x - size.x, pos.y - size.y);
        rotate_point_about(&mut start, pos, orient);
        self.move_to(start);

        let mut end = Vector2I::new(pos.x - size.x, pos.y + size.y);
        rotate_point_about(&mut end, pos, orient);
        self.line_to(end);

        let mut end = Vector2I::new(pos.x + size.x, pos.y + size.y);
        rotate_point_about(&mut end, pos, orient);
        self.line_to(end);

        let mut end = Vector2I::new(pos.x + size.x, pos.y - size.y);
        rotate_point_about(&mut end, pos, orient);
        self.line_to(end);

        self.finish_to(start);
    }

    /// `DXF_PLOTTER::FlashPadRoundRect` (`DXF_plotter.cpp:1931`).
    fn flash_pad_round_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        corner_radius: i32,
        orient: EdaAngle,
        _data: Option<&PlotData>,
    ) {
        let mut outline = ShapePolySet::new();
        let max_error = self.get_plotter_arc_high_def();
        crate::convert_shapes::transform_round_chamfered_rect_to_polygon(
            &mut outline,
            pad_pos,
            size,
            orient,
            corner_radius,
            0.0,
            0,
            0,
            max_error,
            ErrorLoc::Inside,
        );

        // TransformRoundRectToPolygon creates only one convex polygon
        let poly = outline.outline(0).clone();

        self.move_to(poly.cpoint(0));

        for ii in 1..poly.point_count() {
            self.line_to(poly.cpoint(ii));
        }

        self.finish_to(poly.cpoint(0));
    }

    /// `DXF_PLOTTER::FlashPadCustom` (`DXF_plotter.cpp:1950`).
    fn flash_pad_custom(
        &mut self,
        _pad_pos: Vector2I,
        _size: Vector2I,
        _pad_orient: EdaAngle,
        polygons: &ShapePolySet,
        _data: Option<&PlotData>,
    ) {
        for cnt in 0..polygons.outline_count() {
            let poly = polygons.outline(cnt).clone();

            self.move_to(poly.cpoint(0));

            for ii in 1..poly.point_count() {
                self.line_to(poly.cpoint(ii));
            }

            self.finish_to(poly.cpoint(0));
        }
    }

    /// `DXF_PLOTTER::FlashPadTrapez` (`DXF_plotter.cpp:1968`).
    fn flash_pad_trapez(
        &mut self,
        pad_pos: Vector2I,
        corners: &[Vector2I; 4],
        pad_orient: EdaAngle,
        _data: Option<&PlotData>,
    ) {
        let mut coord = [Vector2I::new(0, 0); 4];

        for ii in 0..4 {
            let mut c = corners[ii];
            kicad_math::trigo::rotate_point(&mut c, pad_orient);
            coord[ii] = c + pad_pos;
        }

        // Plot edge:
        self.move_to(coord[0]);
        self.line_to(coord[1]);
        self.line_to(coord[2]);
        self.line_to(coord[3]);
        self.finish_to(coord[0]);
    }

    /// `DXF_PLOTTER::FlashRegularPolygon` (`DXF_plotter.cpp:1990`).
    fn flash_regular_polygon(
        &mut self,
        _shape_pos: Vector2I,
        _diameter: i32,
        _corner_count: i32,
        _orient: EdaAngle,
        _data: Option<&PlotData>,
    ) {
        // Do nothing (wxASSERT(0) in the C++)
    }

    /// `DXF_PLOTTER::Text` (`DXF_plotter.cpp:2018`).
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
        width: i32,
        italic: bool,
        bold: bool,
        multiline_allowed: bool,
        font: Option<&dyn Font>,
        font_metrics: &FontMetrics,
        data: Option<&PlotData>,
    ) {
        let mut multiline_allowed = multiline_allowed;

        // Fix me: see how to use DXF text mode for multiline texts
        if multiline_allowed && !text.contains('\n') {
            multiline_allowed = false; // the text has only one line.
        }

        let process_super_sub = text.contains("^{") || text.contains("_{");

        if self.text_as_lines
            || contains_non_ascii_chars(text)
            || multiline_allowed
            || process_super_sub
        {
            // output text as graphics.
            base_text(
                self,
                pos,
                color,
                text,
                orient,
                size,
                h_justify,
                v_justify,
                width,
                italic,
                bold,
                multiline_allowed,
                font,
                font_metrics,
                data,
            );
        } else {
            let attrs = TextAttributes {
                halign: h_justify,
                valign: v_justify,
                stroke_width: width,
                angle: orient,
                italic,
                bold,
                mirrored: size.x < 0,
                multiline: false,
                size,
                ..TextAttributes::default()
            };
            self.plot_one_line_of_text(pos, color, text, &attrs);
        }
    }

    /// `DXF_PLOTTER::PlotText` (`DXF_plotter.cpp:2063`).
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
        let mut attrs = attributes.clone();

        // Fix me: see how to use DXF text mode for multiline texts
        if attrs.multiline && !text.contains('\n') {
            attrs.multiline = false; // the text has only one line.
        }

        let process_super_sub = text.contains("^{") || text.contains("_{");

        if self.text_as_lines
            || contains_non_ascii_chars(text)
            || attrs.multiline
            || process_super_sub
        {
            // output text as graphics.
            base_plot_text(self, pos, color, text, attributes, font, font_metrics, data);
        } else {
            self.plot_one_line_of_text(pos, color, text, &attrs);
        }
    }
}
