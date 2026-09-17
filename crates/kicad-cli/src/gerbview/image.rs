//! Gerber (RS-274D/RS-274X) and Excellon file readers.
//!
//! Port of `gerbview/readgerb.cpp` (`GERBER_FILE_IMAGE::LoadGerberFile`),
//! `gerbview/rs274d.cpp`, `gerbview/rs274x.cpp`,
//! `gerbview/rs274_read_XY_and_IJ_coordinates.cpp`,
//! `gerbview/gerber_file_image.cpp` (state + `StepAndRepeatItem` +
//! `GetDcodesCount`) and the Excellon subset of
//! `gerbview/excellon_read_drill_file.cpp` used by `kicad-cli gerber`.
//!
//! GerbView internal units are 10 nm (`GERB_IU_PER_MM = 1e5`).
//!
//! Aperture macros (`%AM`) are parsed and evaluated by
//! [`super::aperture_macro`]: the flash polygon of a macro aperture is built
//! when its `%ADD` is read and cached in `DCode::polygon`. Unsupported
//! primitives are reported in `messages` (never silently dropped). (This used
//! to be unported — macro flashes rendered as nothing — which made every
//! `RoundRect` SMD pad vanish from `gerber convert png`; notes.md F5.)

use std::collections::BTreeMap;

use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::trigo::{rotate_point, rotate_point_about};
use kicad_math::util::kiround_i32 as kiround;
use kicad_math::vector2d::{Vector2D, Vector2I};

/// `GERB_IU_PER_MM` — gerbview IU is 10 nm.
pub const GERB_IU_PER_MM: f64 = 1e5;
/// `gerbIUScale.IU_PER_MILS`.
pub const GERB_IU_PER_MILS: f64 = GERB_IU_PER_MM * 0.0254;
/// `FIRST_DCODE` (`dcode.h:70`).
pub const FIRST_DCODE: i32 = 10;
/// `LAST_DCODE` (`dcode.h:71`).
pub const LAST_DCODE: i32 = 0x7FFF_FFFF;

/// `APERTURE_T` (`dcode.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApertureT {
    Circle,
    Rect,
    Oval,
    Polygon,
    Macro,
}

/// `APERTURE_DEF_HOLETYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoleType {
    None,
    Round,
    Rect,
}

/// `D_CODE` (`dcode.h`) — the fields used by the CLI paths.
#[derive(Debug, Clone)]
pub struct DCode {
    pub num_dcode: i32,
    pub size: Vector2I,
    pub apert_type: ApertureT,
    pub drill: Vector2I,
    pub drill_shape: HoleType,
    pub edges_count: i32,
    pub rotation_deg: f64,
    pub in_use: bool,
    pub defined: bool,
    /// `m_ApertType == APT_MACRO` with this macro name (its evaluated flash
    /// geometry is cached in `polygon` at `%ADD` time).
    pub macro_name: Option<String>,
    /// Flash polygon cache (`m_Polygon`), filled by
    /// [`super::geometry::convert_shape_to_polygon`].
    pub polygon: ShapePolySet,
}

impl DCode {
    fn new(num: i32) -> DCode {
        DCode {
            num_dcode: num,
            size: Vector2I::new(0, 0),
            apert_type: ApertureT::Circle,
            drill: Vector2I::new(0, 0),
            drill_shape: HoleType::None,
            edges_count: 0,
            rotation_deg: 0.0,
            in_use: false,
            defined: false,
            macro_name: None,
            polygon: ShapePolySet::new(),
        }
    }

    /// `D_CODE::IsValidDcodeValue`.
    pub fn is_valid_dcode_value(code: i32) -> bool {
        (FIRST_DCODE..=LAST_DCODE).contains(&code)
    }
}

/// `GBR_SHAPE_TYPE`-ish (`gerber_draw_item.h` shape ids).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GbrShape {
    Segment,
    Arc,
    Circle,
    SpotCircle,
    SpotRect,
    SpotOval,
    SpotPoly,
    SpotMacro,
    Polygon,
}

/// `GERBER_DRAW_ITEM` — geometry-relevant state only.
#[derive(Debug, Clone)]
pub struct GerberDrawItem {
    pub shape_type: GbrShape,
    pub start: Vector2I,
    pub end: Vector2I,
    pub size: Vector2I,
    pub arc_centre: Vector2I,
    pub dcode: i32,
    pub flashed: bool,
    /// `m_LayerNegative` (from LPC).
    pub layer_negative: bool,
    pub shape_as_polygon: ShapePolySet,
    // `SetLayerParameters()` snapshot (per-item copies of the image state at
    // creation time):
    pub swap_axis: bool,
    pub mirror_a: bool,
    pub mirror_b: bool,
    pub draw_scale: Vector2D,
    pub layer_offset: Vector2I,
    pub lyr_rotation_deg: f64,
}

impl GerberDrawItem {
    fn new(image: &GerberFileImage) -> GerberDrawItem {
        GerberDrawItem {
            shape_type: GbrShape::Segment,
            start: Vector2I::new(0, 0),
            end: Vector2I::new(0, 0),
            size: Vector2I::new(15, 15),
            arc_centre: Vector2I::new(0, 0),
            dcode: 0,
            flashed: false,
            layer_negative: image.layer_negative,
            shape_as_polygon: ShapePolySet::new(),
            swap_axis: image.swap_axis,
            mirror_a: image.mirror_a,
            mirror_b: image.mirror_b,
            draw_scale: image.scale,
            layer_offset: image.offset,
            lyr_rotation_deg: image.local_rotation,
        }
    }

    /// `GERBER_DRAW_ITEM::GetABPosition` (`gerber_draw_item.cpp:133`).
    pub fn ab_position(&self, image: &GerberFileImage, xy: Vector2I) -> Vector2I {
        let mut ab = xy + image.image_justify_offset;

        if self.swap_axis {
            std::mem::swap(&mut ab.x, &mut ab.y);
        }

        ab += self.layer_offset + image.image_offset;
        ab.x = kiround(ab.x as f64 * self.draw_scale.x);
        ab.y = kiround(ab.y as f64 * self.draw_scale.y);

        let rotation = self.lyr_rotation_deg + image.image_rotation as f64;
        if rotation != 0.0 {
            rotate_point(&mut ab, -EdaAngle::from_degrees(rotation));
        }

        if self.mirror_a {
            ab.x = -ab.x;
        }
        if !self.mirror_b {
            ab.y = -ab.y;
        }

        // m_DisplayRotation / m_DisplayOffset are GUI-only (always 0 here).
        ab
    }

    /// `GERBER_DRAW_ITEM::MoveXY`.
    pub fn move_xy(&mut self, vec: Vector2I) {
        self.start += vec;
        self.end += vec;
        self.arc_centre += vec;
        self.shape_as_polygon.move_by(vec);
    }
}

/// `GERB_INTERPOL_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interpol {
    Linear1x,
    ArcNeg,
    ArcPos,
}

/// `GERBER_FILE_IMAGE` — reader state + items.
pub struct GerberFileImage {
    pub items: Vec<GerberDrawItem>,
    pub aperture_list: BTreeMap<i32, DCode>,
    /// `%AM` definitions by name.
    pub aperture_macros: BTreeMap<String, super::aperture_macro::ApertureMacro>,
    pub messages: Vec<String>,
    pub file_name: String,
    pub is_excellon: bool,

    // RS274X image state
    pub image_negative: bool,
    pub image_justify_offset: Vector2I,
    image_justify_x_center: bool,
    image_justify_y_center: bool,
    pub gerb_metric: bool,
    relative: bool,
    no_trailing_zeros: bool,
    pub image_offset: Vector2I,
    pub image_rotation: i32,
    pub local_rotation: f64,
    pub offset: Vector2I,
    pub scale: Vector2D,
    pub mirror_a: bool,
    pub mirror_b: bool,
    pub swap_axis: bool,
    pub has_dcode: bool,
    pub has_missing_dcode: bool,
    fmt_scale: Vector2I,
    fmt_len: Vector2I,

    iterpolation: Interpol,
    arc_360_enbl: bool,
    as_arc_g74_g75_cmd: bool,
    current_tool: i32,
    pub current_pos: Vector2I,
    previous_pos: Vector2I,
    ij_pos: Vector2I,
    last_coord_is_ij_pos: bool,
    arc_radius: i32,
    last_arc_data_type: ArcInfoType,
    polygon_fill_mode: bool,
    polygon_fill_mode_state: i32,
    last_pen_command: i32,
    exposure: bool,
    pub layer_negative: bool,

    // Step & repeat (layer params)
    step_for_repeat: Vector2D,
    x_repeat_count: i32,
    y_repeat_count: i32,
    step_for_repeat_metric: bool,

    // Excellon extras
    excellon_state_header: bool,
    has_format: bool,
    route_mode_on: bool,
    slot_on: bool,
    route_positions: Vec<RouteCoord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArcInfoType {
    None,
    Center,
    Radius,
}

#[derive(Debug, Clone, Copy)]
struct RouteCoord {
    pos: Vector2I,
    cx: i32,
    cy: i32,
    radius: i32,
    rmode: i32, // 0 = linear, ROUTE_CW = 1, ROUTE_CCW = 2
    arc_type_info: ArcInfoType,
}

const ROUTE_CW: i32 = 1;
const ROUTE_CCW: i32 = 2;

impl RouteCoord {
    fn linear(pos: Vector2I) -> RouteCoord {
        RouteCoord { pos, cx: 0, cy: 0, radius: 0, rmode: 0, arc_type_info: ArcInfoType::None }
    }
}

/// `scaletoIU` (`rs274_read_XY_and_IJ_coordinates.cpp:58`).
fn scale_to_iu(coord: f64, is_metric: bool) -> i32 {
    if is_metric {
        kiround(coord * GERB_IU_PER_MM)
    } else {
        kiround(coord * GERB_IU_PER_MM * 25.4)
    }
}

/// `scale_list` (`rs274_read_XY_and_IJ_coordinates.cpp:40`), inch units.
fn scale_list(fmt_scale: i32) -> f64 {
    let exps = [1000.0, 100.0, 10.0, 1.0, 0.1, 0.01, 0.001, 0.0001, 0.00001];
    let idx = fmt_scale.clamp(0, 8) as usize;
    exps[idx] * GERB_IU_PER_MM * 0.0254
}

fn is_number_char(c: u8) -> bool {
    c.is_ascii_digit() || c == b'-' || c == b'+' || c == b'.'
}

/// A cursor over the file contents, mirroring the C++ `char*& text` plus the
/// `fgets` line refills (`m_LineBuffer`).  We read the whole file up front and
/// iterate lines.
struct Cursor {
    lines: Vec<Vec<u8>>,
    line: usize,
    col: usize,
}

impl Cursor {
    fn new(content: &[u8]) -> Cursor {
        // Mirror `fgets` + `StrPurge`: split on '\n', strip CR + leading and
        // trailing whitespace per line (the main loop also skips spaces).
        let lines = content
            .split(|&b| b == b'\n')
            .map(|l| {
                let mut v = l.to_vec();
                while v.last().is_some_and(|b| b.is_ascii_whitespace()) {
                    v.pop();
                }
                let start = v.iter().take_while(|b| b.is_ascii_whitespace()).count();
                v.drain(..start);
                v
            })
            .collect();
        Cursor { lines, line: 0, col: 0 }
    }

    /// Current byte, or 0 at end-of-line (C string semantics).
    fn peek(&self) -> u8 {
        self.lines
            .get(self.line)
            .and_then(|l| l.get(self.col))
            .copied()
            .unwrap_or(0)
    }

    fn advance(&mut self) {
        if self
            .lines
            .get(self.line)
            .map(|l| self.col < l.len())
            .unwrap_or(false)
        {
            self.col += 1;
        }
    }

    /// `fgets` — move to the next line.  Returns false at EOF.
    fn next_line(&mut self) -> bool {
        if self.line + 1 < self.lines.len() {
            self.line += 1;
            self.col = 0;
            true
        } else {
            self.line = self.lines.len();
            self.col = 0;
            false
        }
    }

    fn at_line_end(&self) -> bool {
        self.lines
            .get(self.line)
            .map(|l| self.col >= l.len())
            .unwrap_or(true)
    }

    fn at_eof(&self) -> bool {
        self.line >= self.lines.len()
    }

    /// `CodeNumber` — `strtol(text + 1, …)`: skip the current command letter
    /// then read an integer.
    fn code_number(&mut self) -> i32 {
        self.advance(); // skip command letter
        self.read_int_raw()
    }

    fn read_int_raw(&mut self) -> i32 {
        let mut neg = false;
        let mut any = false;
        let mut val: i64 = 0;
        if self.peek() == b'-' || self.peek() == b'+' {
            neg = self.peek() == b'-';
            self.advance();
        }
        while self.peek().is_ascii_digit() {
            any = true;
            val = val * 10 + (self.peek() - b'0') as i64;
            self.advance();
            if val > i64::from(i32::MAX) {
                val = i64::from(i32::MAX);
            }
        }
        if !any {
            return 0;
        }
        if neg {
            -(val as i32)
        } else {
            val as i32
        }
    }

    /// `ReadInt` (with optional separator skip).
    fn read_int(&mut self, skip_separator: bool) -> i32 {
        let v = self.read_int_raw();
        if (self.peek() == b',' || self.peek() == b' ') && skip_separator {
            self.advance();
        }
        v
    }

    /// `ReadDouble`.
    fn read_double(&mut self, skip_separator: bool) -> f64 {
        while self.peek() == b' ' {
            self.advance();
        }
        let mut s = String::new();
        if self.peek() == b'-' || self.peek() == b'+' {
            s.push(self.peek() as char);
            self.advance();
        }
        while self.peek().is_ascii_digit() || self.peek() == b'.' {
            s.push(self.peek() as char);
            self.advance();
        }
        if (self.peek() == b',' || self.peek() == b' ') && skip_separator {
            self.advance();
        }
        s.parse::<f64>().unwrap_or(0.0)
    }
}

impl Default for GerberFileImage {
    fn default() -> Self {
        Self::new()
    }
}

impl GerberFileImage {
    pub fn new() -> GerberFileImage {
        GerberFileImage {
            items: Vec::new(),
            aperture_list: BTreeMap::new(),
            aperture_macros: BTreeMap::new(),
            messages: Vec::new(),
            file_name: String::new(),
            is_excellon: false,
            image_negative: false,
            image_justify_offset: Vector2I::new(0, 0),
            image_justify_x_center: false,
            image_justify_y_center: false,
            gerb_metric: false,
            relative: false,
            no_trailing_zeros: false,
            image_offset: Vector2I::new(0, 0),
            image_rotation: 0,
            local_rotation: 0.0,
            offset: Vector2I::new(0, 0),
            scale: Vector2D::new(1.0, 1.0),
            mirror_a: false,
            mirror_b: false,
            swap_axis: false,
            has_dcode: false,
            has_missing_dcode: false,
            fmt_scale: Vector2I::new(4, 4),
            fmt_len: Vector2I::new(7, 7),
            iterpolation: Interpol::Linear1x,
            arc_360_enbl: true,
            as_arc_g74_g75_cmd: false,
            current_tool: 0,
            current_pos: Vector2I::new(0, 0),
            previous_pos: Vector2I::new(0, 0),
            ij_pos: Vector2I::new(0, 0),
            last_coord_is_ij_pos: false,
            arc_radius: 0,
            last_arc_data_type: ArcInfoType::None,
            polygon_fill_mode: false,
            polygon_fill_mode_state: 0,
            last_pen_command: 0,
            exposure: false,
            layer_negative: false,
            step_for_repeat: Vector2D::new(0.0, 0.0),
            x_repeat_count: 1,
            y_repeat_count: 1,
            step_for_repeat_metric: false,
            excellon_state_header: true,
            has_format: false,
            route_mode_on: false,
            slot_on: false,
            route_positions: Vec::new(),
        }
    }

    /// `GetItemsCount`.
    pub fn items_count(&self) -> usize {
        self.items.len()
    }

    /// `GetDcodesCount` (`gerber_file_image.cpp:283`).
    pub fn dcodes_count(&self) -> i32 {
        self.aperture_list
            .values()
            .filter(|d| d.in_use || d.defined)
            .count() as i32
    }

    pub fn add_message(&mut self, msg: impl Into<String>) {
        self.messages.push(msg.into());
    }

    /// `GetDCODE` (no create).
    pub fn dcode(&self, code: i32) -> Option<&DCode> {
        self.aperture_list.get(&code)
    }

    fn dcode_or_create(&mut self, code: i32) -> Option<&mut DCode> {
        if !DCode::is_valid_dcode_value(code) {
            return None;
        }
        Some(
            self.aperture_list
                .entry(code)
                .or_insert_with(|| DCode::new(code)),
        )
    }

    /// `LoadGerberFile` (`readgerb.cpp:232`).
    pub fn load_gerber_file(path: &str) -> Result<GerberFileImage, String> {
        let content =
            std::fs::read(path).map_err(|e| format!("Failed to open file: {e}"))?;
        let mut image = GerberFileImage::new();
        image.file_name = path.to_string();
        let mut cur = Cursor::new(&content);

        while !cur.at_eof() {
            while !cur.at_line_end() {
                match cur.peek() {
                    b' ' | b'\r' | b'\n' => cur.advance(),
                    b'*' => {
                        cur.advance();
                    }
                    b'M' => {
                        // End of file: skip the rest of the line.
                        while !cur.at_line_end() {
                            cur.advance();
                        }
                    }
                    b'G' => {
                        let g = cur.code_number();
                        image.execute_g_command(&mut cur, g);
                    }
                    b'D' => {
                        let d = cur.code_number();
                        image.execute_dcode_command(&mut cur, d);
                    }
                    b'X' | b'Y' => {
                        image.current_pos = image.read_xy_coord(&mut cur, false);
                        if cur.peek() == b'*' {
                            let lp = image.last_pen_command;
                            image.execute_dcode_command(&mut cur, lp);
                        }
                    }
                    b'I' | b'J' => {
                        image.ij_pos = image.read_ij_coord(&mut cur);
                        if cur.peek() == b'*' {
                            let lp = image.last_pen_command;
                            image.execute_dcode_command(&mut cur, lp);
                        }
                    }
                    b'%' => {
                        image.read_rs274x_command(&mut cur);
                    }
                    other => {
                        image.add_message(format!(
                            "Unexpected char 0x{:02X} ({})",
                            other,
                            if other >= 32 { other as char } else { '?' }
                        ));
                        cur.advance();
                    }
                }
            }

            if !cur.next_line() {
                break;
            }
        }

        Ok(image)
    }

    /// `ReadXYCoord` (`rs274_read_XY_and_IJ_coordinates.cpp:79`).
    fn read_xy_coord(&mut self, cur: &mut Cursor, excellon_mode: bool) -> Vector2I {
        let mut pos = Vector2I::new(0, 0);
        let mut is_float = false;

        if !self.relative {
            pos = self.current_pos;
        }

        while matches!(cur.peek(), b'X' | b'Y' | b'A') {
            let type_coord = cur.peek();
            cur.advance();
            let mut nbdigits = 0;
            let mut s = String::new();
            while is_number_char(cur.peek()) {
                if cur.peek() == b'.' {
                    is_float = true;
                }
                if cur.peek().is_ascii_digit() {
                    nbdigits += 1;
                }
                s.push(cur.peek() as char);
                cur.advance();
            }
            let val: f64 = s.parse().unwrap_or(0.0);

            let current_coord = if is_float {
                scale_to_iu(val, self.gerb_metric)
            } else {
                let fmt_scale = if type_coord == b'X' { self.fmt_scale.x } else { self.fmt_scale.y };
                let mut decimal_scale = 1.0;
                if self.no_trailing_zeros {
                    let digit_count =
                        if type_coord == b'X' { self.fmt_len.x } else { self.fmt_len.y };
                    if nbdigits < digit_count || (excellon_mode && nbdigits > digit_count) {
                        decimal_scale = 10f64.powi(digit_count - nbdigits);
                    }
                }
                let mut real_scale = scale_list(fmt_scale);
                if self.gerb_metric {
                    real_scale /= 25.4;
                }
                kiround(val * real_scale * decimal_scale)
            };

            match type_coord {
                b'X' => pos.x = current_coord,
                b'Y' => pos.y = current_coord,
                _ => {
                    self.arc_radius = current_coord;
                    self.last_arc_data_type = ArcInfoType::Radius;
                }
            }
        }

        if self.relative {
            pos += self.current_pos;
        }

        self.current_pos = pos;
        pos
    }

    /// `ReadIJCoord`.
    fn read_ij_coord(&mut self, cur: &mut Cursor) -> Vector2I {
        let mut pos = Vector2I::new(0, 0);
        let mut is_float = false;

        while matches!(cur.peek(), b'I' | b'J') {
            let type_coord = cur.peek();
            cur.advance();
            let mut nbdigits = 0;
            let mut s = String::new();
            while is_number_char(cur.peek()) {
                if cur.peek() == b'.' {
                    is_float = true;
                }
                if cur.peek().is_ascii_digit() {
                    nbdigits += 1;
                }
                s.push(cur.peek() as char);
                cur.advance();
            }
            let val: f64 = s.trim().parse().unwrap_or(0.0);

            let current_coord = if is_float {
                scale_to_iu(val, self.gerb_metric)
            } else {
                let fmt_scale = if type_coord == b'I' { self.fmt_scale.x } else { self.fmt_scale.y };
                let mut decimal_scale = 1.0;
                if self.no_trailing_zeros {
                    let digit_count =
                        if type_coord == b'I' { self.fmt_len.x } else { self.fmt_len.y };
                    if nbdigits < digit_count {
                        decimal_scale = 10f64.powi(digit_count - nbdigits);
                    }
                }
                let mut real_scale = scale_list(fmt_scale);
                if self.gerb_metric {
                    real_scale /= 25.4;
                }
                kiround(val * real_scale * decimal_scale)
            };

            if type_coord == b'I' {
                pos.x = current_coord;
            } else {
                pos.y = current_coord;
            }
        }

        self.ij_pos = pos;
        self.last_arc_data_type = ArcInfoType::Center;
        self.last_coord_is_ij_pos = true;
        pos
    }

    /// `Execute_G_Command` (`rs274d.cpp:425`).
    fn execute_g_command(&mut self, cur: &mut Cursor, g_command: i32) -> bool {
        match g_command {
            55 => {} // GC_PHOTO_MODE
            1 | 10 | 11 | 12 | 60 => self.iterpolation = Interpol::Linear1x,
            2 | 20 | 21 => self.iterpolation = Interpol::ArcNeg,
            3 | 30 | 31 => self.iterpolation = Interpol::ArcPos,
            4 => {
                // comment — X2 structured comments (G04 #@! …) are X2
                // attributes; the CLI info path doesn't need them, so skip
                // the rest of the block.
                self.get_end_of_block(cur);
            }
            54 => {
                // GC_SELECT_TOOL
                let d = cur.code_number();
                if d < FIRST_DCODE {
                    return false;
                }
                self.current_tool = d;
                if let Some(dc) = self.aperture_list.get_mut(&d) {
                    dc.in_use = true;
                }
            }
            70 => self.gerb_metric = false,
            71 => self.gerb_metric = true,
            74 => {
                self.arc_360_enbl = false;
                self.iterpolation = Interpol::Linear1x;
                self.as_arc_g74_g75_cmd = true;
            }
            75 => {
                self.arc_360_enbl = true;
                self.as_arc_g74_g75_cmd = true;
            }
            90 => self.relative = false,
            91 => self.relative = true,
            36 => {
                self.polygon_fill_mode = true;
                self.exposure = false;
            }
            37 => {
                if self.exposure {
                    if let Some(last) = self.items.last_mut() {
                        if last.shape_as_polygon.vertex_count(0, -1) > 0 {
                            let first = last.shape_as_polygon.outline(0).cpoint(0);
                            last.shape_as_polygon.append(first);
                        }
                        let item = self.items.last().unwrap().clone();
                        self.step_and_repeat_item(&item);
                    }
                }
                self.exposure = false;
                self.polygon_fill_mode = false;
                self.polygon_fill_mode_state = 0;
                self.iterpolation = Interpol::Linear1x;
            }
            _ => {
                self.add_message(format!("G{g_command:02} command not handled"));
                return false;
            }
        }
        true
    }

    /// `Execute_DCODE_Command` (`rs274d.cpp:557`).
    fn execute_dcode_command(&mut self, _cur: &mut Cursor, d_command: i32) -> bool {
        if d_command >= FIRST_DCODE {
            // Set-tool command.
            self.current_tool = d_command;
            if let Some(dc) = self.aperture_list.get_mut(&d_command) {
                dc.in_use = true;
            } else {
                self.has_missing_dcode = true;
            }
            return true;
        }
        self.last_pen_command = d_command;

        if self.polygon_fill_mode {
            match d_command {
                1 => {
                    if !self.exposure {
                        self.exposure = true;
                        let mut item = GerberDrawItem::new(self);
                        item.shape_type = GbrShape::Polygon;
                        item.flashed = false;
                        item.dcode = 0;
                        self.items.push(item);
                    }

                    match self.iterpolation {
                        Interpol::ArcNeg | Interpol::ArcPos => {
                            if !self.as_arc_g74_g75_cmd {
                                self.add_message(
                                    "Invalid Gerber file: missing G74 or G75 arc command",
                                );
                                self.as_arc_g74_g75_cmd = true;
                            }
                            let clockwise = self.iterpolation == Interpol::ArcPos;
                            let (prev, curr, ij) =
                                (self.previous_pos, self.current_pos, self.ij_pos);
                            let (multi, neg) = (self.arc_360_enbl, self.layer_negative);
                            if let Some(last) = self.items.last_mut() {
                                fill_arc_poly(last, prev, curr, ij, clockwise, multi, neg);
                            }
                        }
                        _ => {
                            let (prev, curr) = (self.previous_pos, self.current_pos);
                            if let Some(last) = self.items.last_mut() {
                                last.start = prev;
                                if last.shape_as_polygon.outline_count() == 0 {
                                    last.shape_as_polygon.new_outline();
                                    last.shape_as_polygon.append(last.start);
                                }
                                last.end = curr;
                                last.shape_as_polygon.append(last.end);
                            }
                        }
                    }

                    self.previous_pos = self.current_pos;
                    self.polygon_fill_mode_state = 1;
                }
                2 => {
                    if self.exposure && !self.items.is_empty() {
                        if let Some(last) = self.items.last_mut() {
                            if last.shape_as_polygon.vertex_count(0, -1) > 0 {
                                let first = last.shape_as_polygon.outline(0).cpoint(0);
                                last.shape_as_polygon.append(first);
                            }
                        }
                        let item = self.items.last().unwrap().clone();
                        self.step_and_repeat_item(&item);
                    }
                    self.exposure = false;
                    self.previous_pos = self.current_pos;
                    self.polygon_fill_mode_state = 0;
                }
                _ => return false,
            }
        } else {
            match d_command {
                1 => {
                    self.exposure = true;
                    let (mut size, mut dcode, mut aperture) =
                        (Vector2I::new(15, 15), 0, ApertureT::Circle);
                    if let Some(tool) = self.dcode(self.current_tool) {
                        size = tool.size;
                        dcode = tool.num_dcode;
                        aperture = tool.apert_type;
                    }
                    let _ = aperture;

                    match self.iterpolation {
                        Interpol::Linear1x => {
                            let mut item = GerberDrawItem::new(self);
                            fill_line_item(
                                &mut item,
                                dcode,
                                self.previous_pos,
                                self.current_pos,
                                size,
                                self.layer_negative,
                            );
                            self.items.push(item.clone());
                            self.step_and_repeat_item(&item);
                        }
                        Interpol::ArcNeg | Interpol::ArcPos => {
                            let mut item = GerberDrawItem::new(self);
                            if self.last_coord_is_ij_pos {
                                fill_arc_item(
                                    &mut item,
                                    dcode,
                                    self.previous_pos,
                                    self.current_pos,
                                    self.ij_pos,
                                    size,
                                    self.iterpolation == Interpol::ArcPos,
                                    self.arc_360_enbl,
                                    self.layer_negative,
                                );
                                self.last_coord_is_ij_pos = false;
                            } else {
                                fill_line_item(
                                    &mut item,
                                    dcode,
                                    self.previous_pos,
                                    self.current_pos,
                                    size,
                                    self.layer_negative,
                                );
                            }
                            self.items.push(item.clone());
                            self.step_and_repeat_item(&item);
                        }
                    }
                    self.previous_pos = self.current_pos;
                }
                2 => {
                    self.exposure = false;
                    self.previous_pos = self.current_pos;
                }
                3 => {
                    let (mut size, mut dcode, mut aperture) =
                        (Vector2I::new(15, 15), 0, ApertureT::Circle);
                    if let Some(tool) = self.dcode(self.current_tool) {
                        size = tool.size;
                        dcode = tool.num_dcode;
                        aperture = tool.apert_type;
                    }
                    let mut item = GerberDrawItem::new(self);
                    fill_flashed_item(
                        &mut item,
                        aperture,
                        dcode,
                        self.current_pos,
                        size,
                        self.layer_negative,
                    );
                    self.items.push(item.clone());
                    self.step_and_repeat_item(&item);
                    self.previous_pos = self.current_pos;
                }
                _ => return false,
            }
        }
        true
    }

    /// `StepAndRepeatItem` (`gerber_file_image.cpp:310`).
    fn step_and_repeat_item(&mut self, item: &GerberDrawItem) {
        if self.x_repeat_count < 2 && self.y_repeat_count < 2 {
            return;
        }
        for ii in 0..self.x_repeat_count {
            for jj in 0..self.y_repeat_count {
                if ii == 0 && jj == 0 {
                    continue;
                }
                let mut dup = item.clone();
                let mv = Vector2I::new(
                    scale_to_iu(
                        ii as f64 * self.step_for_repeat.x,
                        self.step_for_repeat_metric,
                    ),
                    scale_to_iu(
                        jj as f64 * self.step_for_repeat.y,
                        self.step_for_repeat_metric,
                    ),
                );
                dup.move_xy(mv);
                self.items.push(dup);
            }
        }
    }

    /// `GetEndOfBlock`: skip to the next `*` or `%` (multi-line capable).
    fn get_end_of_block(&mut self, cur: &mut Cursor) -> bool {
        loop {
            while !cur.at_line_end() {
                if cur.peek() == b'*' || cur.peek() == b'%' {
                    return true;
                }
                cur.advance();
            }
            if !cur.next_line() {
                return false;
            }
        }
    }

    /// `ReadRS274XCommand` (`rs274x.cpp:142`) — `cur` points at `%`.
    fn read_rs274x_command(&mut self, cur: &mut Cursor) -> bool {
        cur.advance(); // skip '%'
        loop {
            while !cur.at_line_end() {
                match cur.peek() {
                    b'%' => {
                        cur.advance();
                        return true;
                    }
                    b' ' | b'\r' | b'\n' | b'*' => cur.advance(),
                    _ => {
                        let c1 = cur.peek();
                        cur.advance();
                        let c2 = cur.peek();
                        cur.advance();
                        if !self.execute_rs274x_command(cur, c1, c2) {
                            return false;
                        }
                    }
                }
            }
            if !cur.next_line() {
                return false;
            }
        }
    }

    /// `ExecuteRS274XCommand` (`rs274x.cpp:198`).
    fn execute_rs274x_command(&mut self, cur: &mut Cursor, c1: u8, c2: u8) -> bool {
        let cmd = ((c1 as u16) << 8) | c2 as u16;
        let code = |a: u8, b: u8| ((a as u16) << 8) | b as u16;

        let mut conv_scale = GERB_IU_PER_MILS * 1000.0;
        if self.gerb_metric {
            conv_scale /= 25.4;
        }

        let mut ok = true;

        if cmd == code(b'F', b'S') {
            // FORMAT_STATEMENT
            while cur.peek() != b'*' && !cur.at_line_end() {
                match cur.peek() {
                    b' ' => cur.advance(),
                    b'L' | b'D' => {
                        self.no_trailing_zeros = false;
                        cur.advance();
                    }
                    b'T' => {
                        self.no_trailing_zeros = true;
                        cur.advance();
                    }
                    b'A' => {
                        self.relative = false;
                        cur.advance();
                    }
                    b'I' => {
                        self.relative = true;
                        cur.advance();
                    }
                    b'G' | b'N' => {
                        cur.advance();
                        cur.advance(); // sequence len digit
                    }
                    b'M' => {
                        cur.advance();
                        if cur.peek().is_ascii_digit() {
                            cur.advance();
                        }
                    }
                    b'X' | b'Y' => {
                        let which = cur.peek();
                        cur.advance();
                        let int_digits = (cur.peek() as i32 - '0' as i32).max(0);
                        cur.advance();
                        let mut frac = cur.peek() as i32 - '0' as i32;
                        frac = frac.clamp(0, 7);
                        if which == b'X' {
                            self.fmt_scale.x = frac;
                            self.fmt_len.x = int_digits + frac;
                        } else {
                            self.fmt_scale.y = frac;
                            self.fmt_len.y = int_digits + frac;
                        }
                        cur.advance();
                    }
                    _ => {
                        self.add_message(format!(
                            "Unknown id ({}) in FS command",
                            cur.peek() as char
                        ));
                        self.get_end_of_block(cur);
                        ok = false;
                        break;
                    }
                }
            }
        } else if cmd == code(b'A', b'S') {
            self.swap_axis = false;
            let mut tail = Vec::new();
            while cur.peek() != b'*' && !cur.at_line_end() {
                tail.push(cur.peek());
                cur.advance();
            }
            if tail.starts_with(b"AYBX") {
                self.swap_axis = true;
            }
        } else if cmd == code(b'M', b'I') {
            self.mirror_a = false;
            self.mirror_b = false;
            while cur.peek() != b'*' && !cur.at_line_end() {
                match cur.peek() {
                    b'A' => {
                        cur.advance();
                        if cur.peek() == b'1' {
                            self.mirror_a = true;
                        }
                    }
                    b'B' => {
                        cur.advance();
                        if cur.peek() == b'1' {
                            self.mirror_b = true;
                        }
                    }
                    _ => cur.advance(),
                }
            }
        } else if cmd == code(b'M', b'O') {
            let u1 = cur.peek();
            cur.advance();
            let u2 = cur.peek();
            cur.advance();
            if u1 == b'I' && u2 == b'N' {
                self.gerb_metric = false;
            } else if u1 == b'M' && u2 == b'M' {
                self.gerb_metric = true;
            }
        } else if cmd == code(b'T', b'F')
            || cmd == code(b'T', b'A')
            || cmd == code(b'T', b'O')
            || cmd == code(b'T', b'D')
        {
            // X2 attributes: not needed by info/diff/png — skip the block.
        } else if cmd == code(b'O', b'F') {
            self.offset = Vector2I::new(0, 0);
            while cur.peek() != b'*' && !cur.at_line_end() {
                match cur.peek() {
                    b'A' => {
                        cur.advance();
                        let v = cur.read_double(true);
                        self.offset.x = kiround(v * conv_scale);
                    }
                    b'B' => {
                        cur.advance();
                        let v = cur.read_double(true);
                        self.offset.y = kiround(v * conv_scale);
                    }
                    _ => cur.advance(),
                }
            }
        } else if cmd == code(b'S', b'F') {
            self.scale = Vector2D::new(1.0, 1.0);
            while cur.peek() != b'*' && !cur.at_line_end() {
                match cur.peek() {
                    b'A' => {
                        cur.advance();
                        self.scale.x = cur.read_double(true);
                    }
                    b'B' => {
                        cur.advance();
                        self.scale.y = cur.read_double(true);
                    }
                    _ => cur.advance(),
                }
            }
        } else if cmd == code(b'I', b'O') {
            self.image_offset = Vector2I::new(0, 0);
            while cur.peek() != b'*' && !cur.at_line_end() {
                match cur.peek() {
                    b'A' => {
                        cur.advance();
                        let v = cur.read_double(true);
                        self.image_offset.x = kiround(v * conv_scale);
                    }
                    b'B' => {
                        cur.advance();
                        let v = cur.read_double(true);
                        self.image_offset.y = kiround(v * conv_scale);
                    }
                    _ => cur.advance(),
                }
            }
        } else if cmd == code(b'I', b'R') {
            let v = cur.read_int(false);
            if matches!(v, 0 | 90 | 180 | 270) {
                self.image_rotation = v;
            } else {
                self.add_message("RS274X: Command \"IR\" rotation value not allowed");
            }
        } else if cmd == code(b'S', b'R') {
            self.iterpolation = Interpol::Linear1x;
            self.step_for_repeat = Vector2D::new(0.0, 0.0);
            self.x_repeat_count = 1;
            self.y_repeat_count = 1;
            self.step_for_repeat_metric = self.gerb_metric;
            while cur.peek() != b'*' && !cur.at_line_end() {
                match cur.peek() {
                    b'I' => {
                        cur.advance();
                        self.step_for_repeat.x = cur.read_double(true);
                    }
                    b'J' => {
                        cur.advance();
                        self.step_for_repeat.y = cur.read_double(true);
                    }
                    b'X' => {
                        cur.advance();
                        self.x_repeat_count = cur.read_int(true);
                    }
                    b'Y' => {
                        cur.advance();
                        self.y_repeat_count = cur.read_int(true);
                    }
                    _ => cur.advance(),
                }
            }
        } else if cmd == code(b'I', b'J') {
            self.image_justify_x_center = false;
            self.image_justify_y_center = false;
            self.image_justify_offset = Vector2I::new(0, 0);
            while cur.peek() != b'*' && !cur.at_line_end() {
                match cur.peek() {
                    b'A' => {
                        cur.advance();
                        if cur.peek() == b'C' || cur.peek() == b'L' {
                            self.image_justify_x_center = true;
                            cur.advance();
                        } else {
                            let v = cur.read_double(true);
                            self.image_justify_offset.x = kiround(v * conv_scale);
                        }
                    }
                    b'B' => {
                        cur.advance();
                        if cur.peek() == b'C' || cur.peek() == b'L' {
                            self.image_justify_y_center = true;
                            cur.advance();
                        } else {
                            let v = cur.read_double(true);
                            self.image_justify_offset.y = kiround(v * conv_scale);
                        }
                    }
                    _ => cur.advance(),
                }
            }
            if self.image_justify_x_center {
                self.image_justify_offset.x = 0;
            }
            if self.image_justify_y_center {
                self.image_justify_offset.y = 0;
            }
        } else if cmd == code(b'K', b'O') {
            self.iterpolation = Interpol::Linear1x;
            self.add_message("RS274X: Command KNOCKOUT ignored by GerbView");
        } else if cmd == code(b'R', b'O') {
            self.iterpolation = Interpol::Linear1x;
            self.local_rotation = cur.read_double(true);
        } else if cmd == code(b'I', b'N') || cmd == code(b'L', b'N') {
            while cur.peek() != b'*' && !cur.at_line_end() {
                cur.advance();
            }
        } else if cmd == code(b'I', b'P') {
            let mut tail = Vec::new();
            while cur.peek() != b'*' && !cur.at_line_end() {
                tail.push(cur.peek().to_ascii_uppercase());
                cur.advance();
            }
            if tail.starts_with(b"NEG") {
                self.image_negative = true;
                self.add_message("IPNEG Gerber command is deprecated since 2012. Skip it");
            } else {
                self.image_negative = false;
            }
        } else if cmd == code(b'L', b'P') {
            self.layer_negative = cur.peek() == b'C';
            cur.advance();
        } else if cmd == code(b'A', b'M') {
            // Aperture macro: collect the body (line breaks are not significant
            // in RS-274X) up to the closing '%', then parse it.
            let mut name = String::new();
            while cur.peek() != b'*' && !cur.at_line_end() {
                name.push(cur.peek() as char);
                cur.advance();
            }
            let mut body = String::new();
            loop {
                if cur.at_line_end() {
                    if !cur.next_line() {
                        return false;
                    }
                    continue;
                }
                let c = cur.peek();
                if c == b'%' {
                    break;
                }
                body.push(c as char);
                cur.advance();
            }
            let am = super::aperture_macro::ApertureMacro::parse(&name, &body);
            self.aperture_macros.insert(name, am);
            return true; // cur points at '%' — let the caller consume it
        } else if cmd == code(b'A', b'D') {
            // AP_DEFINITION
            if cur.peek() != b'D' {
                ok = false;
            } else {
                cur.advance();
                self.has_dcode = true;
                let code_num = cur.read_int(true);

                // Peek the aperture descriptor.
                let std_aperture = cur.peek();
                // look one ahead for ','
                let next_is_comma = {
                    let line = &cur.lines[cur.line.min(cur.lines.len() - 1)];
                    line.get(cur.col + 1).copied() == Some(b',')
                };

                if next_is_comma && matches!(std_aperture, b'C' | b'R' | b'O' | b'P') {
                    cur.advance();
                    cur.advance(); // skip "C,"
                    let first = cur.read_double(false);
                    let size0 = kiround(first * conv_scale);

                    // Collect optional X-separated params.
                    let mut params: Vec<f64> = Vec::new();
                    loop {
                        while cur.peek() == b' ' {
                            cur.advance();
                        }
                        if cur.peek() == b'X' {
                            cur.advance();
                            params.push(cur.read_double(false));
                        } else {
                            break;
                        }
                    }

                    if let Some(dcode) = self.dcode_or_create(code_num) {
                        dcode.size = Vector2I::new(size0, size0);
                        match std_aperture {
                            b'C' => {
                                dcode.apert_type = ApertureT::Circle;
                                if let Some(p) = params.first() {
                                    let v = kiround(p * conv_scale);
                                    dcode.drill = Vector2I::new(v, v);
                                    dcode.drill_shape = HoleType::Round;
                                }
                                if let Some(p) = params.get(1) {
                                    dcode.drill.y = kiround(p * conv_scale);
                                    dcode.drill_shape = HoleType::Rect;
                                }
                            }
                            b'O' | b'R' => {
                                dcode.apert_type = if std_aperture == b'O' {
                                    ApertureT::Oval
                                } else {
                                    ApertureT::Rect
                                };
                                if let Some(p) = params.first() {
                                    dcode.size.y = kiround(p * conv_scale);
                                }
                                if let Some(p) = params.get(1) {
                                    let v = kiround(p * conv_scale);
                                    dcode.drill = Vector2I::new(v, v);
                                    dcode.drill_shape = HoleType::Round;
                                }
                                if let Some(p) = params.get(2) {
                                    dcode.drill.y = kiround(p * conv_scale);
                                    dcode.drill_shape = HoleType::Rect;
                                }
                            }
                            _ => {
                                // 'P' regular polygon
                                dcode.apert_type = ApertureT::Polygon;
                                if let Some(p) = params.first() {
                                    dcode.edges_count = *p as i32;
                                }
                                if let Some(p) = params.get(1) {
                                    dcode.rotation_deg = *p;
                                }
                                if let Some(p) = params.get(2) {
                                    let v = kiround(p * conv_scale);
                                    dcode.drill = Vector2I::new(v, v);
                                    dcode.drill_shape = HoleType::Round;
                                }
                                if let Some(p) = params.get(3) {
                                    dcode.drill.y = kiround(p * conv_scale);
                                    dcode.drill_shape = HoleType::Rect;
                                }
                            }
                        }
                        dcode.defined = true;
                    }
                } else {
                    // Aperture macro reference.
                    let mut name = String::new();
                    while !cur.at_line_end() && cur.peek() != b'*' && cur.peek() != b',' {
                        name.push(cur.peek() as char);
                        cur.advance();
                    }
                    let mut params: Vec<f64> = Vec::new();
                    if cur.peek() == b',' {
                        cur.advance();
                        while !cur.at_line_end() && cur.peek() != b'*' {
                            let before = (cur.line, cur.col);
                            params.push(cur.read_double(false));
                            while cur.peek() == b' ' {
                                cur.advance();
                            }
                            if cur.peek() == b'X' || cur.peek() == b'x' {
                                cur.advance();
                            } else if (cur.line, cur.col) == before {
                                // Unparsable character: skip it rather than spin.
                                cur.advance();
                            }
                        }
                    }
                    let polygon = match self.aperture_macros.get(&name) {
                        Some(am) => {
                            let mut warnings = Vec::new();
                            let poly = am.build_polygon(&params, conv_scale, &mut warnings);
                            for w in warnings {
                                if !self.messages.contains(&w) {
                                    self.add_message(w);
                                }
                            }
                            if poly.outline_count() == 0 {
                                self.add_message(format!(
                                    "RS274X: aperture D{code_num} (macro {name}) has empty flash geometry"
                                ));
                            }
                            poly
                        }
                        None => {
                            self.add_message(format!(
                                "RS274X: aperture D{code_num} uses undefined aperture macro {name}"
                            ));
                            ShapePolySet::new()
                        }
                    };
                    if let Some(dcode) = self.dcode_or_create(code_num) {
                        dcode.apert_type = ApertureT::Macro;
                        dcode.macro_name = Some(name);
                        dcode.polygon = polygon;
                        dcode.defined = true;
                    }
                }
            }
        } else {
            ok = false;
        }

        if !self.get_end_of_block(cur) {
            ok = false;
        }
        ok
    }
}

/// `fillLineGBRITEM` (`rs274d.cpp:154`).
fn fill_line_item(
    item: &mut GerberDrawItem,
    dcode: i32,
    start: Vector2I,
    end: Vector2I,
    pen_size: Vector2I,
    layer_negative: bool,
) {
    item.flashed = false;
    item.size = pen_size;
    item.start = start;
    item.end = end;
    item.dcode = dcode;
    item.layer_negative = layer_negative;
}

/// `fillFlashedGBRITEM` (`rs274d.cpp:100`).
fn fill_flashed_item(
    item: &mut GerberDrawItem,
    aperture: ApertureT,
    dcode: i32,
    pos: Vector2I,
    size: Vector2I,
    layer_negative: bool,
) {
    item.size = size;
    item.start = pos;
    item.end = pos;
    item.dcode = dcode;
    item.layer_negative = layer_negative;
    item.flashed = true;
    item.shape_type = match aperture {
        ApertureT::Polygon => GbrShape::SpotPoly,
        ApertureT::Circle => {
            item.size.y = item.size.x;
            GbrShape::SpotCircle
        }
        ApertureT::Oval => GbrShape::SpotOval,
        ApertureT::Rect => GbrShape::SpotRect,
        ApertureT::Macro => GbrShape::SpotMacro,
    };
}

/// `fillArcGBRITEM` (`rs274d.cpp:203`).
#[allow(clippy::too_many_arguments)]
fn fill_arc_item(
    item: &mut GerberDrawItem,
    dcode: i32,
    start: Vector2I,
    end: Vector2I,
    rel_center: Vector2I,
    pen_size: Vector2I,
    clockwise: bool,
    multiquadrant: bool,
    layer_negative: bool,
) {
    item.shape_type = GbrShape::Arc;
    item.size = pen_size;
    item.flashed = false;

    let mut center;
    if multiquadrant {
        center = start + rel_center;
    } else {
        center = rel_center;
        let delta = end - start;
        if delta.x >= 0 && delta.y >= 0 {
            center.x = -center.x;
        } else if delta.x >= 0 && delta.y < 0 {
            // nothing
        } else if delta.x < 0 && delta.y >= 0 {
            center.x = -center.x;
            center.y = -center.y;
        } else {
            center.y = -center.y;
        }
        if !clockwise {
            center = Vector2I::new(-center.x, -center.y);
        }
        center += start;
    }

    if clockwise {
        item.start = start;
        item.end = end;
    } else {
        item.start = end;
        item.end = start;
    }
    item.arc_centre = center;
    item.dcode = dcode;
    item.layer_negative = layer_negative;
}

/// `fillArcPOLY` (`rs274d.cpp:329`).
fn fill_arc_poly(
    item: &mut GerberDrawItem,
    start: Vector2I,
    end: Vector2I,
    rel_center: Vector2I,
    clockwise: bool,
    multiquadrant: bool,
    layer_negative: bool,
) {
    item.layer_negative = layer_negative;

    let mut dummy = item.clone();
    dummy.shape_as_polygon = ShapePolySet::new();
    fill_arc_item(
        &mut dummy,
        0,
        start,
        end,
        rel_center,
        Vector2I::new(0, 0),
        clockwise,
        multiquadrant,
        layer_negative,
    );

    let center = dummy.arc_centre;
    let arc_start = dummy.start - center;
    let arc_end = dummy.end - center;

    let mut start_angle = EdaAngle::from_vector(Vector2D::new(arc_start.x as f64, arc_start.y as f64));
    let mut end_angle = EdaAngle::from_vector(Vector2D::new(arc_end.x as f64, arc_end.y as f64));
    let _ = &mut start_angle;
    if start_angle >= end_angle {
        end_angle += EdaAngle::from_degrees(360.0);
    }
    let arc_angle = start_angle - end_angle;

    // approx error 5 microns
    let approx_err_max = kiround(GERB_IU_PER_MM * 0.005);
    let radius = {
        let d = start - rel_center;
        kiround(((d.x as f64).powi(2) + (d.y as f64).powi(2)).sqrt())
    };
    let count = kicad_math::geometry_utils::get_arc_to_segment_count(
        radius,
        approx_err_max,
        arc_angle.abs(),
    )
    .max(1);
    let increment_angle = arc_angle.abs() / count as f64;

    if item.shape_as_polygon.outline_count() == 0 {
        item.shape_as_polygon.new_outline();
    }

    for ii in 0..=count {
        let rot = if clockwise {
            increment_angle * ii as f64
        } else {
            increment_angle * (count - ii) as f64
        };
        let end_arc = if ii < count {
            let mut p = arc_start;
            rotate_point(&mut p, -rot);
            p
        } else if clockwise {
            arc_end
        } else {
            arc_start
        };
        item.shape_as_polygon.append(end_arc + center);
    }
    let _ = rotate_point_about; // (helper parity; unused here)
}

// ===========================================================================
// Excellon (`excellon_read_drill_file.cpp`) — the subset used by
// `gerber info` (type/items/bbox/apertures).
// ===========================================================================

/// `FMT_*` defaults (`excellon_defaults.h`).
const FMT_MANTISSA_MM: i32 = 3;
const FMT_MANTISSA_INCH: i32 = 4;
const FMT_INTEGER_MM: i32 = 3;
const FMT_INTEGER_INCH: i32 = 2;

/// `IsExcellonFile` (`gerber_to_png.cpp:36`).
pub fn is_excellon_file(path: &str) -> bool {
    let ext = std::path::Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "drl" | "xln" | "exc" | "ncd")
}

impl GerberFileImage {
    /// `EXCELLON_IMAGE::SelectUnits` (defaults only).
    fn excellon_select_units(&mut self, metric: bool) {
        self.gerb_metric = metric;
        if !self.has_format {
            if metric {
                self.fmt_scale = Vector2I::new(FMT_MANTISSA_MM, FMT_MANTISSA_MM);
                let l = FMT_INTEGER_MM + FMT_MANTISSA_MM;
                self.fmt_len = Vector2I::new(l, l);
            } else {
                self.fmt_scale = Vector2I::new(FMT_MANTISSA_INCH, FMT_MANTISSA_INCH);
                let l = FMT_INTEGER_INCH + FMT_MANTISSA_INCH;
                self.fmt_len = Vector2I::new(l, l);
            }
        }
    }

    /// `EXCELLON_IMAGE::LoadFile` (`excellon_read_drill_file.cpp:467`).
    pub fn load_excellon_file(path: &str) -> Result<GerberFileImage, String> {
        let content =
            std::fs::read(path).map_err(|e| format!("Failed to open file: {e}"))?;
        let mut image = GerberFileImage::new();
        image.file_name = path.to_string();
        image.is_excellon = true;
        // EXCELLON_IMAGE::ResetDefaultValues: default unit inch, NoTrailingZeros.
        image.no_trailing_zeros = true;
        image.excellon_select_units(false);
        image.excellon_state_header = true;

        let mut cur = Cursor::new(&content);
        while !cur.at_eof() {
            if !cur.at_line_end() {
                if image.excellon_state_header {
                    image.excellon_header_or_m_command(&mut cur);
                    let metric = image.gerb_metric;
                    image.excellon_select_units(metric);
                } else {
                    match cur.peek() {
                        b';' | b'M' => {
                            image.excellon_header_or_m_command(&mut cur);
                        }
                        b'G' => {
                            image.excellon_g_command(&mut cur);
                        }
                        b'X' | b'Y' => {
                            image.excellon_drill_command(&mut cur);
                        }
                        b'I' | b'J' => {
                            image.read_ij_coord(&mut cur);
                            if cur.peek() == b'*' {
                                image.excellon_drill_command(&mut cur);
                            }
                        }
                        b'T' => {
                            image.excellon_select_tool(&mut cur);
                        }
                        b'%' => {
                            while !cur.at_line_end() {
                                cur.advance();
                            }
                        }
                        other => {
                            image.add_message(format!(
                                "Unexpected symbol 0x{:02X} <{}>",
                                other, other as char
                            ));
                            while !cur.at_line_end() {
                                cur.advance();
                            }
                        }
                    }
                }
            }
            if !cur.next_line() {
                break;
            }
        }

        Ok(image)
    }

    /// `Execute_HEADER_And_M_Command` — recognized commands subset.
    fn excellon_header_or_m_command(&mut self, cur: &mut Cursor) {
        let line: Vec<u8> = {
            let l = &cur.lines[cur.line];
            l[cur.col..].to_vec()
        };
        let starts = |p: &[u8]| line.starts_with(p);

        // Order matters (mirrors excellonHeaderCmdList).
        if starts(b"M48") {
            self.excellon_state_header = true;
            skip_line(cur);
        } else if starts(b"M95") || starts(b"%") {
            self.excellon_state_header = false;
            skip_line(cur);
        } else if starts(b"M30") || starts(b"M00") || starts(b"M0") {
            if self.route_mode_on {
                self.finish_route_command();
            }
            skip_line(cur);
        } else if starts(b"M15") {
            if self.route_positions.len() > 1 {
                let last = *self.route_positions.last().unwrap();
                self.route_positions.clear();
                self.route_positions.push(last);
            }
            skip_line(cur);
        } else if starts(b"M16") || starts(b"M17") {
            self.finish_route_command();
            skip_line(cur);
        } else if starts(b"METRIC") || starts(b"INCH") {
            let metric = starts(b"METRIC");
            self.excellon_select_units(metric);
            let skip = if metric { 6 } else { 4 };
            for _ in 0..skip {
                cur.advance();
            }
            if cur.peek() == b',' {
                cur.advance();
                self.no_trailing_zeros = cur.peek() != b'T';
            }
            skip_line(cur);
        } else if starts(b"M71") {
            self.excellon_select_units(true);
            skip_line(cur);
        } else if starts(b"M72") {
            self.excellon_select_units(false);
            skip_line(cur);
        } else if starts(b"ICI") {
            for _ in 0..3 {
                cur.advance();
            }
            if cur.peek() == b',' {
                cur.advance();
                let rest: Vec<u8> = {
                    let l = &cur.lines[cur.line];
                    l[cur.col..].to_vec()
                };
                if rest.starts_with(b"ON") {
                    self.relative = true;
                } else if rest.starts_with(b"OFF") {
                    self.relative = false;
                }
            }
            skip_line(cur);
        } else if starts(b";FILE_FORMAT") {
            for _ in 0..12 {
                cur.advance();
            }
            self.excellon_read_file_format(cur);
            skip_line(cur);
        } else if starts(b";") {
            skip_line(cur);
        } else if starts(b"T") {
            cur.advance();
            self.excellon_read_tool_information(cur);
            skip_line(cur);
        } else if starts(b"FMAT")
            || starts(b"DETECT")
            || starts(b"ATC")
            || starts(b"TCST")
            || starts(b"AFS")
            || starts(b"VER")
            || starts(b"R")
            || starts(b"/")
            || starts(b"M into")
        {
            skip_line(cur);
        } else {
            self.add_message(format!(
                "Unknown Excellon command <{}>",
                String::from_utf8_lossy(&line)
            ));
            skip_line(cur);
        }
    }

    /// `readFileFormat` — `;FILE_FORMAT=n:m`.
    fn excellon_read_file_format(&mut self, cur: &mut Cursor) {
        if cur.peek() != b'=' {
            return;
        }
        cur.advance();
        if !cur.peek().is_ascii_digit() {
            return;
        }
        let characteristic = (cur.peek() - b'0') as i32;
        cur.advance();
        if cur.peek() != b':' {
            return;
        }
        cur.advance();
        if !cur.peek().is_ascii_digit() {
            return;
        }
        let mantissa = (cur.peek() - b'0') as i32;
        self.has_format = true;
        let l = characteristic + mantissa;
        self.fmt_len = Vector2I::new(l, l);
        self.fmt_scale = Vector2I::new(mantissa, mantissa);
    }

    /// `readToolInformation` — tool definitions `T1C0.02…`.
    fn excellon_read_tool_information(&mut self, cur: &mut Cursor) {
        if cur.peek() == b'T' {
            cur.advance();
        }
        let iprm = cur.read_int(false);

        while matches!(cur.peek(), b'F' | b'S') {
            cur.advance();
            cur.read_int(false);
        }

        if cur.at_line_end() {
            self.add_message("Tool definition shape not found");
        } else if cur.peek() != b'C' {
            self.add_message(format!("Tool definition '{}' not supported", cur.peek() as char));
        }
        if !cur.at_line_end() {
            cur.advance();
        }

        let dprm = cur.read_double(false);
        self.has_dcode = true;

        let mut conv_scale = GERB_IU_PER_MILS * 1000.0;
        if self.gerb_metric {
            conv_scale /= 25.4;
        }

        if let Some(dcode) = self.dcode_or_create(iprm + FIRST_DCODE) {
            let v = kiround(dprm * conv_scale);
            dcode.size = Vector2I::new(v, v);
            dcode.apert_type = ApertureT::Circle;
            dcode.defined = true;
        }
    }

    /// `Select_Tool`.
    fn excellon_select_tool(&mut self, cur: &mut Cursor) {
        let start_col = cur.col;
        let tool_id = cur.code_number();
        if tool_id >= 0 {
            let mut dcode_id = tool_id + FIRST_DCODE;
            if !DCode::is_valid_dcode_value(dcode_id) {
                dcode_id = LAST_DCODE;
            }
            self.current_tool = dcode_id;
            if self.dcode(dcode_id).is_none() && tool_id > 0 {
                cur.col = start_col;
                cur.advance(); // skip 'T'
                // rewind handled: text starts at the beginning of the command
                cur.col = start_col;
                self.excellon_read_tool_information(cur);
            }
            if self.dcode(dcode_id).is_none() {
                let _ = self.dcode_or_create(dcode_id);
            }
            if let Some(d) = self.aperture_list.get_mut(&dcode_id) {
                d.in_use = true;
            }
        }
        skip_line(cur);
    }

    /// `Execute_EXCELLON_G_Command`.
    fn excellon_g_command(&mut self, cur: &mut Cursor) {
        let line: Vec<u8> = {
            let l = &cur.lines[cur.line];
            l[cur.col..].to_vec()
        };
        let starts = |p: &[u8]| line.starts_with(p);

        if starts(b"G90") {
            self.relative = false;
            for _ in 0..3 {
                cur.advance();
            }
        } else if starts(b"G91") {
            self.relative = true;
            for _ in 0..3 {
                cur.advance();
            }
        } else if starts(b"G93") {
            for _ in 0..3 {
                cur.advance();
            }
            self.read_xy_coord(cur, true);
            self.offset = self.current_pos;
        } else if starts(b"G00") {
            for _ in 0..3 {
                cur.advance();
            }
            self.slot_on = false;
            if self.route_mode_on {
                self.finish_route_command();
            }
            self.route_mode_on = true;
            self.route_positions.clear();
            self.last_arc_data_type = ArcInfoType::None;
            self.read_xy_coord(cur, true);
            self.route_positions.push(RouteCoord::linear(self.current_pos));
        } else if starts(b"G05") {
            for _ in 0..3 {
                cur.advance();
            }
            self.slot_on = false;
            if self.route_mode_on {
                self.finish_route_command();
            }
            self.route_mode_on = false;
            self.route_positions.clear();
            self.last_arc_data_type = ArcInfoType::None;
        } else if starts(b"G85") {
            for _ in 0..3 {
                cur.advance();
            }
            self.slot_on = true;
        } else if starts(b"G01") || starts(b"G02") || starts(b"G03") {
            let mode = line[2];
            for _ in 0..3 {
                cur.advance();
            }
            match mode {
                b'1' => {
                    self.last_arc_data_type = ArcInfoType::None;
                    self.iterpolation = Interpol::Linear1x;
                    self.read_xy_coord(cur, true);
                    self.route_positions.push(RouteCoord::linear(self.current_pos));
                }
                b'2' | b'3' => {
                    self.iterpolation =
                        if mode == b'2' { Interpol::ArcNeg } else { Interpol::ArcPos };
                    self.read_xy_coord(cur, true);
                    if cur.peek() == b'I' || cur.peek() == b'J' {
                        self.read_ij_coord(cur);
                    }
                    let rmode = if mode == b'2' { ROUTE_CW } else { ROUTE_CCW };
                    if self.last_arc_data_type == ArcInfoType::Center {
                        self.route_positions.push(RouteCoord {
                            pos: self.current_pos,
                            cx: self.ij_pos.x,
                            cy: self.ij_pos.y,
                            radius: 0,
                            rmode,
                            arc_type_info: ArcInfoType::Center,
                        });
                    } else {
                        self.route_positions.push(RouteCoord {
                            pos: self.current_pos,
                            cx: 0,
                            cy: 0,
                            radius: self.arc_radius,
                            rmode,
                            arc_type_info: ArcInfoType::Radius,
                        });
                    }
                }
                _ => {}
            }
        } else {
            self.add_message(format!(
                "Unknown Excellon G Code: <{}>",
                String::from_utf8_lossy(&line)
            ));
            skip_line(cur);
        }
    }

    /// `Execute_Drill_Command`.
    fn excellon_drill_command(&mut self, cur: &mut Cursor) {
        loop {
            match cur.peek() {
                b'X' | b'Y' => {
                    self.read_xy_coord(cur, true);
                    if cur.peek() == b'I' || cur.peek() == b'J' {
                        self.read_ij_coord(cur);
                    }
                }
                b'G' => {
                    self.previous_pos = self.current_pos;
                    self.excellon_g_command(cur);
                }
                0 => {
                    // E.O.L: execute command
                    if self.route_mode_on {
                        let rmode = match self.iterpolation {
                            Interpol::ArcNeg => ROUTE_CW,
                            Interpol::ArcPos => ROUTE_CCW,
                            _ => 0,
                        };
                        if self.last_arc_data_type == ArcInfoType::Center {
                            self.route_positions.push(RouteCoord {
                                pos: self.current_pos,
                                cx: self.ij_pos.x,
                                cy: self.ij_pos.y,
                                radius: 0,
                                rmode,
                                arc_type_info: ArcInfoType::Center,
                            });
                        } else {
                            self.route_positions.push(RouteCoord {
                                pos: self.current_pos,
                                cx: 0,
                                cy: 0,
                                radius: self.arc_radius,
                                rmode,
                                arc_type_info: ArcInfoType::Radius,
                            });
                        }
                        return;
                    }

                    let Some(tool) = self.dcode(self.current_tool).cloned() else {
                        self.add_message(format!("Tool {} not defined", self.current_tool));
                        return;
                    };

                    let mut item = GerberDrawItem::new(self);
                    if self.slot_on {
                        fill_line_item(
                            &mut item,
                            tool.num_dcode,
                            self.previous_pos,
                            self.current_pos,
                            tool.size,
                            false,
                        );
                        self.slot_on = false;
                    } else {
                        fill_flashed_item(
                            &mut item,
                            tool.apert_type,
                            tool.num_dcode,
                            self.current_pos,
                            tool.size,
                            false,
                        );
                    }
                    self.items.push(item.clone());
                    self.step_and_repeat_item(&item);
                    self.previous_pos = self.current_pos;
                    return;
                }
                _ => cur.advance(),
            }
        }
    }

    /// `FinishRouteCommand` (`excellon_read_drill_file.cpp:1127`).
    fn finish_route_command(&mut self) {
        if !self.route_mode_on {
            return;
        }
        let Some(tool) = self.dcode(self.current_tool).cloned() else {
            self.add_message(format!("Unknown tool code {}", self.current_tool));
            return;
        };

        let positions = std::mem::take(&mut self.route_positions);
        for ii in 1..positions.len() {
            let mut item = GerberDrawItem::new(self);
            if positions[ii].rmode == 0 {
                fill_line_item(
                    &mut item,
                    tool.num_dcode,
                    positions[ii - 1].pos,
                    positions[ii].pos,
                    tool.size,
                    false,
                );
            } else {
                let rot_ccw = positions[ii].rmode == ROUTE_CW;
                let mut radius = positions[ii].radius;
                let center = if positions[ii].arc_type_info == ArcInfoType::Center {
                    Vector2I::new(positions[ii].cx, positions[ii].cy)
                } else {
                    compute_center(positions[ii - 1].pos, positions[ii].pos, &mut radius, rot_ccw)
                };
                fill_arc_item(
                    &mut item,
                    tool.num_dcode,
                    positions[ii - 1].pos,
                    positions[ii].pos,
                    center - positions[ii - 1].pos,
                    tool.size,
                    !rot_ccw,
                    true,
                    false,
                );
            }
            self.items.push(item.clone());
            self.step_and_repeat_item(&item);
        }
        self.route_mode_on = false;
    }
}

fn skip_line(cur: &mut Cursor) {
    while !cur.at_line_end() {
        cur.advance();
    }
}

/// `computeCenter` (`excellon_read_drill_file.cpp:89`).
fn compute_center(start: Vector2I, end: Vector2I, radius: &mut i32, rot_ccw: bool) -> Vector2I {
    let endf = Vector2D::new((end.x - start.x) as f64, (end.y - start.y) as f64);
    let min_radius = (endf.x * endf.x + endf.y * endf.y).sqrt() * 2.0;

    if min_radius <= *radius as f64 {
        *radius = kiround(min_radius);
        return Vector2I::new((start.x + end.x + 1) / 2, (start.y + end.y + 1) / 2);
    }

    let seg_angle = endf.y.atan2(endf.x);
    // rotate the segment to horizontal
    let rot = |v: Vector2D, a: f64| -> Vector2D {
        Vector2D::new(v.x * a.cos() + v.y * a.sin(), -v.x * a.sin() + v.y * a.cos())
    };
    let h_segm = rot(endf, seg_angle);
    let cx = h_segm.x / 2.0;
    let r = *radius as f64;
    let cy1 = (r * r - cx * cx).max(0.0).sqrt();

    let center1 = rot(Vector2D::new(cx, cy1), -seg_angle);
    let center2 = rot(Vector2D::new(cx, -cy1), -seg_angle);

    let angle_of = |c: Vector2D| -> f64 {
        let a_end = (endf.y - c.y).atan2(endf.x - c.x);
        let a_start = (-c.y).atan2(-c.x);
        a_end - a_start
    };
    let mut arc_angle1 = angle_of(center1).to_degrees();

    if !rot_ccw {
        if arc_angle1 < 0.0 {
            arc_angle1 += 360.0;
        }
    } else if arc_angle1 > 0.0 {
        arc_angle1 -= 360.0;
    }

    // Arc angle must be <= 180 degrees: choose the center accordingly.
    let chosen = if arc_angle1.abs() <= 180.0 { center1 } else { center2 };
    Vector2I::new(kiround(chosen.x) + start.x, kiround(chosen.y) + start.y)
}
