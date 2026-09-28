//! Port of `include/drawing_sheet/ds_data_item.h` +
//! `common/drawing_sheet/ds_data_item.cpp`.
//!
//! Drawing-sheet data items.  NOTE: unlike the rest of KiCad, drawing-sheet
//! coordinates are stored in **millimetres as `f64`** (relative to one of
//! the four page corners), not in `i32` nanometres.  The conversion factor
//! to draw/plot units is `DS_DATA_MODEL::m_WSunits2Iu`.
//!
//! The C++ `SyncDrawItems` machinery (conversion to `DS_DRAW_ITEM_*` view
//! items) is out of scope for *this module*; it is ported in
//! [`crate::ds_draw_item`] alongside `DS_DRAW_ITEM_LIST::BuildDrawItemsList`.
//! The pure data/geometry methods here are ported with the owning
//! [`DsDataModel`] passed explicitly instead of through the C++ singleton
//! `DS_DATA_MODEL::GetTheInstance()`.

use kicad_eda::Color4d;
use kicad_eda::{GrTextHAlign, GrTextVAlign};
use kicad_math::trigo::{rotate_point, rotate_point_d};
use kicad_math::util::kiround_i32;
use kicad_math::vector2d::kiround_v2d;
use kicad_math::{EdaAngle, Vector2D, Vector2I};

use crate::ds_data_model::DsDataModel;

/// `TB_DEFAULT_TEXTSIZE`: default drawing sheet text size in mm.
pub const TB_DEFAULT_TEXTSIZE: f64 = 1.5;

/// `CORNER_ANCHOR`: a coordinate is relative to a page corner.  Any of the 4
/// corners can be a reference; the default is the right bottom corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CornerAnchor {
    /// `RB_CORNER`: right bottom corner (the default).
    #[default]
    RightBottom,
    /// `RT_CORNER`: right top corner.
    RightTop,
    /// `LB_CORNER`: left bottom corner.
    LeftBottom,
    /// `LT_CORNER`: left top corner.
    LeftTop,
}

/// `PAGE_OPTION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageOption {
    /// `ALL_PAGES`.
    #[default]
    AllPages,
    /// `FIRST_PAGE_ONLY` (`(option page1only)`).
    FirstPageOnly,
    /// `SUBSEQUENT_PAGES` (`(option notonpage1)`).
    SubsequentPages,
}

/// `POINT_COORD`: a coordinate point, always relative to the corner anchor.
/// The coordinate goes from the anchor point towards the opposite corner.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PointCoord {
    /// `m_Pos` (mm).
    pub pos: Vector2D,
    /// `m_Anchor`.
    pub anchor: CornerAnchor,
}

impl PointCoord {
    pub fn new(pos: Vector2D, anchor: CornerAnchor) -> Self {
        Self { pos, anchor }
    }
}

/// `DS_DATA_ITEM::DS_ITEM_TYPE` discriminants plus the data of the derived
/// classes (`DS_DATA_ITEM_TEXT`, `DS_DATA_ITEM_POLYGONS`,
/// `DS_DATA_ITEM_BITMAP`).
#[derive(Debug, Clone, PartialEq)]
pub enum DsItemKind {
    /// `DS_SEGMENT` (`(line ...)`).
    Segment,
    /// `DS_RECT` (`(rect ...)`).
    Rect,
    /// `DS_TEXT` (`(tbtext ...)`).
    Text(Box<DsTextProps>),
    /// `DS_POLYPOLYGON` (`(polygon ...)`).
    Polygons(DsPolyProps),
    /// `DS_BITMAP` (`(bitmap ...)`).
    Bitmap(DsBitmapProps),
}

/// `DS_DATA_ITEM_TEXT`-specific fields.
#[derive(Debug, Clone, PartialEq)]
pub struct DsTextProps {
    /// `m_TextBase`: the basic text, with format symbols.
    pub text_base: String,
    /// `m_FullText`: the expanded text, shown on screen.
    pub full_text: String,
    /// `m_Orient`: orientation in degrees.
    pub orient: f64,
    /// `m_Hjustify`.
    pub hjustify: GrTextHAlign,
    /// `m_Vjustify`.
    pub vjustify: GrTextVAlign,
    /// `m_Italic`.
    pub italic: bool,
    /// `m_Bold`.
    pub bold: bool,
    /// `m_Font`: the C++ stores a `KIFONT::FONT*` resolved from the
    /// `(font (face ...))` name; for file IO only the face name matters.
    pub font_face: Option<String>,
    /// `m_TextSize` (mm); `(0, 0)` means "use the model default".
    pub text_size: Vector2D,
    /// `m_TextColor`; default `COLOR4D::UNSPECIFIED`.
    pub text_color: Color4d,
    /// `m_BoundingBoxSize`: when not null, the max size of the full text
    /// (`(maxlen ...)` / `(maxheight ...)`).
    pub bounding_box_size: Vector2D,
    /// `m_ConstrainedTextSize`: actual text size if constrained by
    /// `bounding_box_size` (computed, not stored in the file).
    pub constrained_text_size: Vector2D,
}

impl Default for DsTextProps {
    /// `DS_DATA_ITEM_TEXT::DS_DATA_ITEM_TEXT()` defaults (text-specific
    /// part; the base-class part lives in [`DsDataItem::new`]).
    fn default() -> Self {
        Self {
            text_base: String::new(),
            full_text: String::new(),
            orient: 0.0,
            hjustify: GrTextHAlign::Left,
            vjustify: GrTextVAlign::Center,
            italic: false,
            bold: false,
            font_face: None,
            text_size: Vector2D::new(0.0, 0.0),
            text_color: kicad_eda::COLOR4D_UNSPECIFIED,
            bounding_box_size: Vector2D::new(0.0, 0.0),
            constrained_text_size: Vector2D::new(0.0, 0.0),
        }
    }
}

/// `DS_DATA_ITEM_POLYGONS`-specific fields.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DsPolyProps {
    /// `m_Orient`: orientation.
    pub orient: EdaAngle,
    /// `m_Corners`: corner list (all contours, concatenated), in mm,
    /// relative to the polygon position.
    pub corners: Vec<Vector2D>,
    /// `m_polyIndexEnd`: index of the last point of each polygon.
    pub poly_index_end: Vec<usize>,
    /// `m_minCoord`: min coord of corners, relative to `pos`
    /// (see [`DsPolyProps::set_bounding_box`]).
    pub min_coord: Vector2D,
    /// `m_maxCoord`: max coord of corners, relative to `pos`.
    pub max_coord: Vector2D,
}

impl DsPolyProps {
    /// `AppendCorner()`.
    pub fn append_corner(&mut self, corner: Vector2D) {
        self.corners.push(corner);
    }

    /// `CloseContour()`: stores the index of the last corner of the current
    /// polygon in `m_polyIndexEnd`.
    ///
    /// NOTE(kicad parity): the C++ pushes `m_Corners.size() - 1` even when
    /// the corner list is empty (which would underflow `size_t`); that only
    /// happens for a `(polygon ...)` with an empty `(pts)` list.  We push a
    /// saturated 0 instead of the C++ `SIZE_MAX`.
    pub fn close_contour(&mut self) {
        self.poly_index_end
            .push(self.corners.len().saturating_sub(1));
    }

    /// `GetPolyCount()`.
    pub fn poly_count(&self) -> usize {
        self.poly_index_end.len()
    }

    /// `GetPolyIndexStart()`: index of the first corner of contour
    /// `contour`.
    pub fn poly_index_start(&self, contour: usize) -> usize {
        if contour == 0 {
            0
        } else {
            self.poly_index_end[contour - 1] + 1
        }
    }

    /// `GetPolyIndexEnd()`: index of the last corner of contour `contour`.
    pub fn poly_index_end(&self, contour: usize) -> usize {
        self.poly_index_end[contour]
    }

    /// `SetBoundingBox()`: calculate the bounding box of the set polygons.
    ///
    /// NOTE(kicad parity): the C++ converts each corner to `VECTOR2I`
    /// (truncating the mm doubles towards zero, with clamping) and rotates
    /// with the integer `RotatePoint`, then stores the int min/max back into
    /// the double `m_minCoord`/`m_maxCoord`.  The truncation is ported
    /// as-is.
    pub fn set_bounding_box(&mut self) {
        if self.corners.is_empty() {
            self.min_coord = Vector2D::new(0.0, 0.0);
            self.max_coord = Vector2D::new(0.0, 0.0);
            return;
        }

        let to_v2i = |v: Vector2D| -> Vector2I {
            Vector2I::new(
                v.x.clamp(i32::MIN as f64, i32::MAX as f64) as i32,
                v.y.clamp(i32::MIN as f64, i32::MAX as f64) as i32,
            )
        };

        let mut pos = to_v2i(self.corners[0]);
        rotate_point(&mut pos, self.orient);
        let mut min = pos;
        let mut max = pos;

        for corner in &self.corners[1..] {
            let mut pos = to_v2i(*corner);
            rotate_point(&mut pos, self.orient);

            min.x = min.x.min(pos.x);
            min.y = min.y.min(pos.y);
            max.x = max.x.max(pos.x);
            max.y = max.y.max(pos.y);
        }

        self.min_coord = Vector2D::new(min.x as f64, min.y as f64);
        self.max_coord = Vector2D::new(max.x as f64, max.y as f64);
    }
}

/// `DS_DATA_ITEM_BITMAP`-specific fields: the file-IO subset of
/// `BITMAP_BASE` (`include/bitmap_base.h`).
///
/// The C++ holds decoded `wxImage`s; for the data model + IO port only the
/// original encoded image bytes and the scale factor are kept.  `None`
/// corresponds to `GetOriginalImageData() == nullptr` (no `(data ...)` or
/// `(pngdata ...)` section was read): such bitmaps are dropped by the
/// parser and skipped by the writer.
#[derive(Debug, Clone, PartialEq)]
pub struct DsBitmapProps {
    /// `BITMAP_BASE::m_scale`.
    pub scale: f64,
    /// The original encoded image bytes (`BITMAP_BASE::m_imageData`).
    pub image_data: Option<Vec<u8>>,
}

impl Default for DsBitmapProps {
    fn default() -> Self {
        Self {
            scale: 1.0,
            image_data: None,
        }
    }
}

/// `DS_DATA_ITEM` (base-class fields) plus the per-type payload.
#[derive(Debug, Clone, PartialEq)]
pub struct DsDataItem {
    /// `m_Name`: a name used in the drawing sheet editor to identify items.
    pub name: String,
    /// `m_Info`: a comment, only useful in the drawing sheet editor.
    pub info: String,
    /// `m_Pos`.
    pub pos: PointCoord,
    /// `m_End` (only meaningful for segments and rects).
    pub end: PointCoord,
    /// `m_LineWidth` (mm); 0 means "use the model default".
    pub line_width: f64,
    /// `m_RepeatCount`: repeat count for duplicate items.
    pub repeat_count: i32,
    /// `m_IncrementVector`: move vector for position increment of
    /// duplicate items (mm).
    pub increment_vector: Vector2D,
    /// `m_IncrementLabel`.
    pub increment_label: i32,
    /// `m_pageOption`.
    pub page_option: PageOption,
    /// `m_type` + derived-class data.
    pub kind: DsItemKind,
}

impl DsDataItem {
    /// `DS_DATA_ITEM::DS_DATA_ITEM( DS_ITEM_TYPE )` defaults.
    pub fn new(kind: DsItemKind) -> Self {
        Self {
            name: String::new(),
            info: String::new(),
            pos: PointCoord::default(),
            end: PointCoord::default(),
            line_width: 0.0,
            repeat_count: 1,
            increment_vector: Vector2D::new(0.0, 0.0),
            increment_label: 1,
            page_option: PageOption::AllPages,
            kind,
        }
    }

    /// `DS_DATA_ITEM_TEXT::DS_DATA_ITEM_TEXT( const wxString& aTextBase )`.
    pub fn new_text(text_base: impl Into<String>) -> Self {
        Self::new(DsItemKind::Text(Box::new(DsTextProps {
            text_base: text_base.into(),
            ..DsTextProps::default()
        })))
    }

    /// `DS_DATA_ITEM_POLYGONS::DS_DATA_ITEM_POLYGONS()`.
    pub fn new_polygons() -> Self {
        Self::new(DsItemKind::Polygons(DsPolyProps::default()))
    }

    /// `DS_DATA_ITEM_BITMAP::DS_DATA_ITEM_BITMAP()`.
    pub fn new_bitmap() -> Self {
        Self::new(DsItemKind::Bitmap(DsBitmapProps::default()))
    }

    /// `SetStart()`.
    pub fn set_start(&mut self, x: f64, y: f64, anchor: CornerAnchor) {
        self.pos = PointCoord::new(Vector2D::new(x, y), anchor);
    }

    /// `SetEnd()`.
    pub fn set_end(&mut self, x: f64, y: f64, anchor: CornerAnchor) {
        self.end = PointCoord::new(Vector2D::new(x, y), anchor);
    }

    /// `GetClassName()`.
    pub fn class_name(&self) -> &'static str {
        match self.kind {
            DsItemKind::Text(_) => "Text",
            DsItemKind::Segment => "Line",
            DsItemKind::Rect => "Rectangle",
            DsItemKind::Polygons(_) => "Imported Shape",
            DsItemKind::Bitmap(_) => "Image",
        }
    }

    /// Resolve an anchored position to absolute page coordinates (the body
    /// shared by `GetStartPos` / `GetEndPos`).
    fn anchored_pos(&self, model: &DsDataModel, coord: &PointCoord, ii: i32) -> Vector2D {
        let mut pos = Vector2D::new(
            coord.pos.x + self.increment_vector.x * ii as f64,
            coord.pos.y + self.increment_vector.y * ii as f64,
        );

        match coord.anchor {
            CornerAnchor::RightBottom => {
                pos = model.rb_corner - pos;
            }
            CornerAnchor::RightTop => {
                pos.x = model.rb_corner.x - pos.x;
                pos.y += model.lt_corner.y;
            }
            CornerAnchor::LeftBottom => {
                pos.x += model.lt_corner.x;
                pos.y = model.rb_corner.y - pos.y;
            }
            CornerAnchor::LeftTop => {
                pos = model.lt_corner + pos;
            }
        }

        pos
    }

    /// `GetStartPos()`: coordinate (mm) of the starting point for the
    /// repeated item `ii`.
    pub fn get_start_pos(&self, model: &DsDataModel, ii: i32) -> Vector2D {
        self.anchored_pos(model, &self.pos, ii)
    }

    /// `GetStartPosIU()`.
    pub fn get_start_pos_iu(&self, model: &DsDataModel, ii: i32) -> Vector2I {
        kiround_v2d(self.get_start_pos(model, ii) * model.ws_units_to_iu)
    }

    /// `GetEndPos()`.
    pub fn get_end_pos(&self, model: &DsDataModel, ii: i32) -> Vector2D {
        self.anchored_pos(model, &self.end, ii)
    }

    /// `GetEndPosIU()`.
    pub fn get_end_pos_iu(&self, model: &DsDataModel, ii: i32) -> Vector2I {
        let pos = self.get_end_pos(model, ii) * model.ws_units_to_iu;
        Vector2I::new(kiround_i32(pos.x), kiround_i32(pos.y))
    }

    /// `GetPenSizeIU()` (virtual: text and polygons override).
    pub fn get_pen_size_iu(&self, model: &DsDataModel) -> i32 {
        match &self.kind {
            DsItemKind::Polygons(_) => kiround_i32(self.line_width * model.ws_units_to_iu),
            DsItemKind::Text(_) => {
                if self.line_width != 0.0 {
                    kiround_i32(self.line_width * model.ws_units_to_iu)
                } else {
                    kiround_i32(model.default_text_thickness * model.ws_units_to_iu)
                }
            }
            _ => {
                if self.line_width != 0.0 {
                    kiround_i32(self.line_width * model.ws_units_to_iu)
                } else {
                    kiround_i32(model.default_line_width * model.ws_units_to_iu)
                }
            }
        }
    }

    /// Anchored-position write-back shared by `MoveStartPointTo` /
    /// `MoveEndPointTo`: convert an absolute position (mm, from the left
    /// top paper corner) back to a corner-relative offset.
    fn rel_from_abs(model: &DsDataModel, anchor: CornerAnchor, abs: Vector2D) -> Vector2D {
        match anchor {
            CornerAnchor::RightBottom => model.rb_corner - abs,
            CornerAnchor::RightTop => {
                Vector2D::new(model.rb_corner.x - abs.x, abs.y - model.lt_corner.y)
            }
            CornerAnchor::LeftBottom => {
                Vector2D::new(abs.x - model.lt_corner.x, model.rb_corner.y - abs.y)
            }
            CornerAnchor::LeftTop => abs - model.lt_corner,
        }
    }

    /// `MoveStartPointTo()` (mm).
    pub fn move_start_point_to(&mut self, model: &DsDataModel, position: Vector2D) {
        self.pos.pos = Self::rel_from_abs(model, self.pos.anchor, position);
    }

    /// `MoveEndPointTo()` (mm); only items defined by 2 points (segments
    /// and rectangles) are modified.
    pub fn move_end_point_to(&mut self, model: &DsDataModel, position: Vector2D) {
        let rel = Self::rel_from_abs(model, self.end.anchor, position);

        match self.kind {
            DsItemKind::Segment | DsItemKind::Rect => self.end.pos = rel,
            _ => {}
        }
    }

    /// `MoveTo()` (mm).
    pub fn move_to(&mut self, model: &DsDataModel, position: Vector2D) {
        let vector = position - self.get_start_pos(model, 0);
        let endpos = vector + self.get_end_pos(model, 0);

        self.move_start_point_to(model, position);
        self.move_end_point_to(model, endpos);
    }

    /// `IsInsidePage()` (virtual: polygons override).
    pub fn is_inside_page(&self, model: &DsDataModel, ii: i32) -> bool {
        if let DsItemKind::Polygons(poly) = &self.kind {
            // DS_DATA_ITEM_POLYGONS::IsInsidePage
            let mut pos = self.get_start_pos(model, ii);
            pos += poly.min_coord; // left top pos of bounding box

            if model.lt_corner.x > pos.x || model.lt_corner.y > pos.y {
                return false;
            }

            let mut pos = self.get_start_pos(model, ii);
            pos += poly.max_coord; // right bottom pos of bounding box

            if model.rb_corner.x < pos.x || model.rb_corner.y < pos.y {
                return false;
            }

            return true;
        }

        for pos in [self.get_start_pos(model, ii), self.get_end_pos(model, ii)] {
            if model.rb_corner.x < pos.x || model.lt_corner.x > pos.x {
                return false;
            }

            if model.rb_corner.y < pos.y || model.lt_corner.y > pos.y {
                return false;
            }
        }

        true
    }

    /// `DS_DATA_ITEM_POLYGONS::GetCornerPosition()`: the coordinate (mm) of
    /// corner `idx` of the repeated item `repeat`.  Returns `None` if the
    /// item is not a polygon (the C++ method only exists on the subclass).
    pub fn get_corner_position(
        &self,
        model: &DsDataModel,
        idx: usize,
        repeat: i32,
    ) -> Option<Vector2D> {
        let DsItemKind::Polygons(poly) = &self.kind else {
            return None;
        };

        let mut pos = *poly.corners.get(idx)?;
        rotate_point_d(&mut pos, poly.orient);
        pos += self.get_start_pos(model, repeat);
        Some(pos)
    }

    /// `DS_DATA_ITEM_POLYGONS::GetCornerPositionIU()`.
    ///
    /// NOTE(kicad parity): the C++ truncates with `int( pos.x )`, not
    /// `KiROUND`.
    pub fn get_corner_position_iu(
        &self,
        model: &DsDataModel,
        idx: usize,
        repeat: i32,
    ) -> Option<Vector2I> {
        let pos = self.get_corner_position(model, idx, repeat)? * model.ws_units_to_iu;
        Some(Vector2I::new(
            pos.x.clamp(i32::MIN as f64, i32::MAX as f64) as i32,
            pos.y.clamp(i32::MIN as f64, i32::MAX as f64) as i32,
        ))
    }
}

impl DsTextProps {
    /// `DS_DATA_ITEM_TEXT::IncrementLabel()`: build a text which is an
    /// increment of `text_base`.  Only meaningful when `text_base` is a
    /// basic text (one char): a digit builds a number, a letter uses the
    /// letter with ASCII code `incr + <basic char code>`.  The result goes
    /// to `full_text`.
    pub fn increment_label(&mut self, incr: i32) {
        // NOTE(kicad parity): the C++ indexes m_TextBase[len - 1] without an
        // empty check (UB on empty); we treat empty as a no-op.
        let Some(lbchar) = self.text_base.chars().last() else {
            self.full_text = self.text_base.clone();
            return;
        };

        let mut full: String = self.text_base.clone();
        full.pop();

        if lbchar.is_ascii_digit() {
            // A number is expected:
            full.push_str(&(incr + (lbchar as i32 - '0' as i32)).to_string());
        } else {
            let code = incr.wrapping_add(lbchar as i32);
            if let Some(c) = u32::try_from(code).ok().and_then(char::from_u32) {
                full.push(c);
            }
        }

        self.full_text = full;
    }

    /// `DS_DATA_ITEM_TEXT::ReplaceAntiSlashSequence()`: replace the `\n`
    /// sequence by EOL and `\\` by a single `\` inside `full_text`.
    /// Returns true if the EOL symbol is found or inserted (multiline
    /// text).
    pub fn replace_anti_slash_sequence(&mut self) -> bool {
        let mut multiline = false;
        let chars: Vec<char> = self.full_text.chars().collect();
        let mut out: Vec<char> = Vec::with_capacity(chars.len());
        let mut ii = 0;

        while ii < chars.len() {
            let c = chars[ii];

            if c == '\n' {
                multiline = true;
                out.push(c);
            } else if c == '\\' {
                ii += 1;
                if ii >= chars.len() {
                    out.push('\\');
                    break;
                }

                if chars[ii] == '\\' {
                    // a double \\ sequence is replaced by a single \ char
                    out.push('\\');
                } else if chars[ii] == 'n' {
                    // Replace the "\n" sequence by a EOL char
                    multiline = true;
                    out.push('\n');
                } else {
                    out.push('\\');
                    out.push(chars[ii]);
                }
            } else {
                out.push(c);
            }

            ii += 1;
        }

        self.full_text = out.into_iter().collect();
        multiline
    }

    /// The simple part of `DS_DATA_ITEM_TEXT::SetConstrainedTextSize()`:
    /// substitute the model defaults when the size is 0.  The
    /// bounding-box-constrained shrink requires font metrics
    /// (`EDA_TEXT::GetTextBox`) and is deliberately not ported (see
    /// COVERAGE.md).
    pub fn set_constrained_text_size(&mut self, default_text_size: Vector2D) {
        self.constrained_text_size = self.text_size;

        if self.constrained_text_size.x == 0.0 {
            self.constrained_text_size.x = default_text_size.x;
        }

        if self.constrained_text_size.y == 0.0 {
            self.constrained_text_size.y = default_text_size.y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> DsDataModel {
        // SetupDrawEnvironment( A4 landscape, 10 mm margins ): the C++
        // computes the corners from the page size in mils.
        DsDataModel {
            lt_corner: Vector2D::new(10.0, 10.0),
            rb_corner: Vector2D::new(287.0, 200.0),
            ..DsDataModel::default()
        }
    }

    /// `DS_DATA_ITEM::GetStartPos` anchor math (`ds_data_item.cpp`).
    #[test]
    fn start_pos_per_anchor() {
        let m = model();
        let mut item = DsDataItem::new(DsItemKind::Segment);
        item.increment_vector = Vector2D::new(3.0, 5.0);

        item.set_start(20.0, 30.0, CornerAnchor::RightBottom);
        assert_eq!(item.get_start_pos(&m, 0), Vector2D::new(267.0, 170.0));
        // repeat 1: pos + increment, then anchored
        assert_eq!(item.get_start_pos(&m, 1), Vector2D::new(264.0, 165.0));

        item.set_start(20.0, 30.0, CornerAnchor::RightTop);
        assert_eq!(item.get_start_pos(&m, 0), Vector2D::new(267.0, 40.0));

        item.set_start(20.0, 30.0, CornerAnchor::LeftBottom);
        assert_eq!(item.get_start_pos(&m, 0), Vector2D::new(30.0, 170.0));

        item.set_start(20.0, 30.0, CornerAnchor::LeftTop);
        assert_eq!(item.get_start_pos(&m, 0), Vector2D::new(30.0, 40.0));
    }

    #[test]
    fn start_pos_iu_uses_kiround() {
        let mut m = model();
        m.ws_units_to_iu = 1000.0;

        let mut item = DsDataItem::new(DsItemKind::Segment);
        item.set_start(20.0004, 30.0, CornerAnchor::LeftTop);

        // (10 + 20.0004) * 1000 = 30000.4 -> 30000
        assert_eq!(item.get_start_pos_iu(&m, 0), Vector2I::new(30000, 40000));
    }

    /// `MoveStartPointTo` is the inverse of `GetStartPos` for every anchor.
    #[test]
    fn move_start_point_roundtrips() {
        let m = model();

        for anchor in [
            CornerAnchor::RightBottom,
            CornerAnchor::RightTop,
            CornerAnchor::LeftBottom,
            CornerAnchor::LeftTop,
        ] {
            let mut item = DsDataItem::new(DsItemKind::Segment);
            item.set_start(20.0, 30.0, anchor);
            item.set_end(40.0, 50.0, anchor);

            let target = Vector2D::new(123.0, 45.0);
            item.move_start_point_to(&m, target);
            assert_eq!(item.get_start_pos(&m, 0), target, "anchor {anchor:?}");

            item.move_end_point_to(&m, target);
            assert_eq!(item.get_end_pos(&m, 0), target, "anchor {anchor:?}");
        }
    }

    /// `MoveEndPointTo` only applies to segments and rects.
    #[test]
    fn move_end_point_ignored_for_text() {
        let m = model();
        let mut item = DsDataItem::new_text("x");
        item.set_end(40.0, 50.0, CornerAnchor::RightBottom);

        let before = item.end;
        item.move_end_point_to(&m, Vector2D::new(1.0, 2.0));
        assert_eq!(item.end, before);
    }

    #[test]
    fn is_inside_page() {
        let m = model();
        let mut item = DsDataItem::new(DsItemKind::Segment);
        item.set_start(20.0, 30.0, CornerAnchor::LeftTop);
        item.set_end(30.0, 40.0, CornerAnchor::LeftTop);
        item.increment_vector = Vector2D::new(100.0, 0.0);

        assert!(item.is_inside_page(&m, 0));
        assert!(item.is_inside_page(&m, 1));
        // x = 10 + 30 + 3*100 > 287
        assert!(!item.is_inside_page(&m, 3));
    }

    /// `GetPenSizeIU` per item type (`ds_data_item.cpp`).
    #[test]
    fn pen_size_iu() {
        let mut m = model();
        m.ws_units_to_iu = 1000.0;
        m.default_line_width = 0.15;
        m.default_text_thickness = 0.3;

        let mut line = DsDataItem::new(DsItemKind::Segment);
        assert_eq!(line.get_pen_size_iu(&m), 150);
        line.line_width = 0.2;
        assert_eq!(line.get_pen_size_iu(&m), 200);

        let mut text = DsDataItem::new_text("x");
        assert_eq!(text.get_pen_size_iu(&m), 300);
        text.line_width = 0.2;
        assert_eq!(text.get_pen_size_iu(&m), 200);

        // Polygons use only their own width (no default fallback).
        let poly = DsDataItem::new_polygons();
        assert_eq!(poly.get_pen_size_iu(&m), 0);
    }

    /// `DS_DATA_ITEM_TEXT::IncrementLabel()`.
    #[test]
    fn increment_label() {
        let mut text = DsTextProps {
            text_base: "1".to_string(),
            ..DsTextProps::default()
        };

        text.increment_label(25);
        assert_eq!(text.full_text, "26");

        text.text_base = "A".to_string();
        text.increment_label(1);
        assert_eq!(text.full_text, "B");

        text.text_base = "Page 1".to_string();
        text.increment_label(2);
        assert_eq!(text.full_text, "Page 3");

        // digit + large increment concatenates the number
        text.text_base = "9".to_string();
        text.increment_label(5);
        assert_eq!(text.full_text, "14");
    }

    /// `DS_DATA_ITEM_TEXT::ReplaceAntiSlashSequence()`.
    #[test]
    fn replace_anti_slash_sequence() {
        let mut text = DsTextProps {
            full_text: "a\\nb".to_string(),
            ..DsTextProps::default()
        };
        assert!(text.replace_anti_slash_sequence());
        assert_eq!(text.full_text, "a\nb");

        text.full_text = "a\\\\b".to_string();
        assert!(!text.replace_anti_slash_sequence());
        assert_eq!(text.full_text, "a\\b");

        text.full_text = "a\nb".to_string();
        assert!(text.replace_anti_slash_sequence());
        assert_eq!(text.full_text, "a\nb");

        text.full_text = "a\\xb".to_string();
        assert!(!text.replace_anti_slash_sequence());
        assert_eq!(text.full_text, "a\\xb");

        text.full_text = "ab\\".to_string();
        assert!(!text.replace_anti_slash_sequence());
        assert_eq!(text.full_text, "ab\\");
    }

    /// `DS_DATA_ITEM_POLYGONS` contour bookkeeping + bounding box.
    #[test]
    fn polygon_contours_and_bounding_box() {
        let mut poly = DsPolyProps::default();
        poly.append_corner(Vector2D::new(1.6, -2.4));
        poly.append_corner(Vector2D::new(10.2, 5.9));
        poly.close_contour();
        poly.append_corner(Vector2D::new(-3.0, 0.0));
        poly.close_contour();

        assert_eq!(poly.poly_count(), 2);
        assert_eq!(poly.poly_index_start(0), 0);
        assert_eq!(poly.poly_index_end(0), 1);
        assert_eq!(poly.poly_index_start(1), 2);
        assert_eq!(poly.poly_index_end(1), 2);

        poly.set_bounding_box();
        // NOTE(kicad parity): corners are truncated to ints first.
        assert_eq!(poly.min_coord, Vector2D::new(-3.0, -2.0));
        assert_eq!(poly.max_coord, Vector2D::new(10.0, 5.0));
    }

    /// `GetCornerPosition` applies rotation then the anchored start pos.
    #[test]
    fn polygon_corner_position() {
        let m = model();
        let mut item = DsDataItem::new_polygons();
        item.set_start(10.0, 20.0, CornerAnchor::LeftTop);

        if let DsItemKind::Polygons(poly) = &mut item.kind {
            poly.append_corner(Vector2D::new(5.0, 0.0));
            poly.close_contour();
            poly.orient = kicad_math::eda_angle::ANGLE_90;
        }

        // RotatePoint( (5,0), 90deg ) = (0,-5); + start (20, 30) -> wait:
        // start = lt_corner + pos = (10+10, 10+20) = (20, 30).
        let corner = item.get_corner_position(&m, 0, 0).unwrap();
        assert!((corner.x - 20.0).abs() < 1e-9);
        assert!((corner.y - 25.0).abs() < 1e-9);

        // Truncating IU conversion.
        let m2 = {
            let mut m2 = m.clone();
            m2.ws_units_to_iu = 1000.0;
            m2
        };
        assert_eq!(
            item.get_corner_position_iu(&m2, 0, 0).unwrap(),
            Vector2I::new(20000, 25000)
        );

        assert!(item.get_corner_position(&m, 7, 0).is_none());

        let line = DsDataItem::new(DsItemKind::Segment);
        assert!(line.get_corner_position(&m, 0, 0).is_none());
    }

    #[test]
    fn constrained_text_size_defaults() {
        let mut text = DsTextProps {
            text_size: Vector2D::new(0.0, 2.0),
            ..DsTextProps::default()
        };
        text.set_constrained_text_size(Vector2D::new(1.5, 1.5));
        assert_eq!(text.constrained_text_size, Vector2D::new(1.5, 2.0));
    }
}
