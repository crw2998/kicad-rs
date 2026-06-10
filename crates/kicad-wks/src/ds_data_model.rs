//! Port of `include/drawing_sheet/ds_data_model.h` +
//! `common/drawing_sheet/ds_data_model.cpp`.
//!
//! The C++ singleton accessors (`GetTheInstance` / `SetAltInstance`) are not
//! ported; the model is passed explicitly wherever the C++ reaches for the
//! singleton.

use kicad_eda::PageInfo;
use kicad_math::Vector2D;

use crate::drawing_sheet_default_description::{DEFAULT_DRAWING_SHEET, EMPTY_DRAWING_SHEET};
use crate::drawing_sheet_parser::DrawingSheetParser;
use crate::ds_data_item::{DsDataItem, TB_DEFAULT_TEXTSIZE};
use crate::WksError;

/// `DS_DATA_MODEL`: handles the graphic items list to draw/plot the frame
/// and title block.
#[derive(Debug, Clone, PartialEq)]
pub struct DsDataModel {
    /// `m_WSunits2Iu`: conversion factor between ws units (mm) and
    /// draw/plot units.
    pub ws_units_to_iu: f64,
    /// `m_RB_Corner`: coordinates of the right bottom corner (mm).
    pub rb_corner: Vector2D,
    /// `m_LT_Corner`: coordinates of the left top corner (mm).
    pub lt_corner: Vector2D,
    /// `m_DefaultLineWidth`: used when an object line width is 0.
    pub default_line_width: f64,
    /// `m_DefaultTextSize`: used when an object text size is 0.
    pub default_text_size: Vector2D,
    /// `m_DefaultTextThickness`: used when an object text stroke width is 0.
    pub default_text_thickness: f64,
    /// `m_EditMode`: toggles variable substitution in the editor.
    pub edit_mode: bool,
    /// `m_list`.
    pub items: Vec<DsDataItem>,
    /// `m_allowVoidList`.
    pub allow_void_list: bool,
    /// `m_fileFormatVersionAtLoad`.
    pub file_format_version_at_load: i32,
    /// `m_leftMargin`: the left page margin in mm.
    pub left_margin: f64,
    /// `m_rightMargin`.
    pub right_margin: f64,
    /// `m_topMargin`.
    pub top_margin: f64,
    /// `m_bottomMargin`.
    pub bottom_margin: f64,
}

impl Default for DsDataModel {
    /// `DS_DATA_MODEL::DS_DATA_MODEL()`.
    fn default() -> Self {
        Self {
            ws_units_to_iu: 1000.0,
            rb_corner: Vector2D::new(0.0, 0.0),
            lt_corner: Vector2D::new(0.0, 0.0),
            default_line_width: 0.0,
            default_text_size: Vector2D::new(TB_DEFAULT_TEXTSIZE, TB_DEFAULT_TEXTSIZE),
            default_text_thickness: 0.0,
            edit_mode: false,
            items: Vec::new(),
            allow_void_list: false,
            file_format_version_at_load: 0,
            left_margin: 10.0,
            right_margin: 10.0,
            top_margin: 10.0,
            bottom_margin: 10.0,
        }
    }
}

impl DsDataModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// `SetupDrawEnvironment()`.
    pub fn setup_draw_environment(&mut self, page_info: &PageInfo, mils_to_iu: f64) {
        const MILS_TO_MM: f64 = 25.4 / 1000.0;

        self.ws_units_to_iu = mils_to_iu / MILS_TO_MM;

        // Left top corner position
        self.lt_corner = Vector2D::new(self.left_margin, self.top_margin);

        // Right bottom corner position
        self.rb_corner = Vector2D::new(
            page_info.get_size_mils().x * MILS_TO_MM - self.right_margin,
            page_info.get_size_mils().y * MILS_TO_MM - self.bottom_margin,
        );
    }

    /// `ClearList()`.
    pub fn clear_list(&mut self) {
        self.items.clear();
    }

    /// `Append()`.
    pub fn append(&mut self, item: DsDataItem) {
        self.items.push(item);
    }

    /// `GetItem()`.
    pub fn get_item(&self, idx: usize) -> Option<&DsDataItem> {
        self.items.get(idx)
    }

    /// `GetCount()`.
    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// `SetDefaultLayout()`.
    pub fn set_default_layout(&mut self) {
        self.set_page_layout(DEFAULT_DRAWING_SHEET, false);
    }

    /// `SetEmptyLayout()`.
    pub fn set_empty_layout(&mut self) {
        self.set_page_layout(EMPTY_DRAWING_SHEET, false);
    }

    /// `DefaultLayout()`: the built-in default layout description.
    pub fn default_layout() -> &'static str {
        DEFAULT_DRAWING_SHEET
    }

    /// `EmptyLayout()`: the built-in empty layout description.
    pub fn empty_layout() -> &'static str {
        EMPTY_DRAWING_SHEET
    }

    /// `SetPageLayout( const char*, bool, const wxString& )`: populate the
    /// list from an S-expr description stored in a string.
    ///
    /// NOTE(kicad parity): like the C++, parse errors are swallowed ("best
    /// efforts"): items parsed before the error are kept.
    pub fn set_page_layout(&mut self, layout: &str, append: bool) {
        if !append {
            self.clear_list();
        }

        let mut parser = DrawingSheetParser::new(layout.as_bytes(), "Sexpr_string");
        let _ = parser.parse(self);
    }

    /// The parsing core of `LoadDrawingSheet()` once the file bytes are in
    /// memory: clears the list (unless appending), parses, and propagates
    /// errors (the partially-parsed items are kept, as in the C++).
    pub fn parse_layout_bytes(
        &mut self,
        data: &[u8],
        source: &str,
        append: bool,
    ) -> Result<(), WksError> {
        if !append {
            self.clear_list();
        }

        let mut parser = DrawingSheetParser::new(data, source);
        parser.parse(self)
    }

    /// `LoadDrawingSheet()`: populate the list with a custom layout, or the
    /// default layout if no custom layout is available.
    pub fn load_drawing_sheet(&mut self, full_file_name: &str, append: bool) -> Result<(), WksError> {
        if !append {
            if full_file_name.is_empty() {
                self.set_default_layout();
                return Ok(()); // we assume its fine / default init
            }

            if !std::path::Path::new(full_file_name).exists() {
                self.set_default_layout();
                return Err(WksError::Io("File not found.".to_string()));
            }
        }

        let data = match std::fs::read(full_file_name) {
            Ok(data) => data,
            Err(_) => {
                if !append {
                    self.set_default_layout();
                }
                return Err(WksError::Io("File could not be opened.".to_string()));
            }
        };

        self.parse_layout_bytes(&data, full_file_name, append)
    }

    /// `Save()`, returning the exact file bytes (prettified s-expression)
    /// instead of writing to disk.
    pub fn save_file_string(&self) -> String {
        crate::ds_data_model_io::save_file_string(self)
    }

    /// `SaveInString( wxString* )` (compact, non-prettified form).
    pub fn save_in_string(&self) -> String {
        crate::ds_data_model_io::save_in_string(self)
    }

    /// `SaveInString( std::vector<DS_DATA_ITEM*>&, wxString* )`.
    pub fn save_items_in_string(&self, items: &[DsDataItem]) -> String {
        crate::ds_data_model_io::save_items_in_string(self, items)
    }
}
