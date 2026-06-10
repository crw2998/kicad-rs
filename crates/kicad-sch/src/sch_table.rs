//! `SCH_TABLE` + `SCH_TABLECELL` (`eeschema/sch_table.h`,
//! `eeschema/sch_table.cpp`, `eeschema/sch_tablecell.h`,
//! `eeschema/sch_tablecell.cpp`).

use kicad_eda::eda_shape::FillT;
use kicad_eda::{LineStyle, StrokeParams, COLOR4D_UNSPECIFIED};

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;
use crate::sch_textbox::SchTextBox;

/// `SCH_TABLECELL` — a textbox with a row/column span.
#[derive(Debug, Clone)]
pub struct SchTableCell {
    /// The underlying `SCH_TEXTBOX` (layer `LAYER_NOTES`).
    pub textbox: SchTextBox,
    /// `m_colSpan` (ctor default 1, `sch_tablecell.cpp:37`).
    pub col_span: i32,
    /// `m_rowSpan` (ctor default 1).
    pub row_span: i32,
}

impl Default for SchTableCell {
    /// `SCH_TABLECELL( int aLineWidth = 0, FILL_T aFillType = NO_FILL )`
    /// (`sch_tablecell.cpp:35`).
    fn default() -> Self {
        SchTableCell {
            textbox: SchTextBox::new(SchLayerId::Notes, 0, FillT::NoFill, ""),
            col_span: 1,
            row_span: 1,
        }
    }
}

/// `SCH_TABLE`.
#[derive(Debug, Clone)]
pub struct SchTable {
    /// Flattened `SCH_ITEM` state (layer `LAYER_NOTES`,
    /// `sch_table.cpp:51`).
    pub common: SchItemCommon,
    /// `m_strokeExternal` (ctor default true).
    pub stroke_external: bool,
    /// `m_StrokeHeaderSeparator` (ctor default true).
    pub stroke_header_separator: bool,
    /// `m_borderStroke` (ctor: width from arg, style DEFAULT, color
    /// UNSPECIFIED).
    pub border_stroke: StrokeParams,
    /// `m_strokeRows` (ctor default true).
    pub stroke_rows: bool,
    /// `m_strokeColumns` (ctor default true).
    pub stroke_columns: bool,
    /// `m_separatorsStroke`.
    pub separators_stroke: StrokeParams,
    /// `m_colCount` (ctor default 0).
    pub col_count: i32,
    /// `m_colWidths` — by column index.
    pub col_widths: Vec<i32>,
    /// `m_rowHeights` — by row index.
    pub row_heights: Vec<i32>,
    /// `m_cells` — owned cells, row-major.
    pub cells: Vec<SchTableCell>,
}

impl Default for SchTable {
    fn default() -> Self {
        SchTable::new(0)
    }
}

impl SchTable {
    /// `SCH_TABLE::SCH_TABLE( int aLineWidth = 0 )` (`sch_table.cpp:41`).
    pub fn new(line_width: i32) -> Self {
        SchTable {
            common: SchItemCommon::new(SchLayerId::Notes),
            stroke_external: true,
            stroke_header_separator: true,
            border_stroke: StrokeParams::new(line_width, LineStyle::Default, COLOR4D_UNSPECIFIED),
            stroke_rows: true,
            stroke_columns: true,
            separators_stroke: StrokeParams::new(
                line_width,
                LineStyle::Default,
                COLOR4D_UNSPECIFIED,
            ),
            col_count: 0,
            col_widths: Vec::new(),
            row_heights: Vec::new(),
            cells: Vec::new(),
        }
    }

    /// `SCH_TABLE::GetRowCount()` (`sch_table.h:90`).
    pub fn row_count(&self) -> i32 {
        if self.col_count == 0 {
            0
        } else {
            self.cells.len() as i32 / self.col_count
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_defaults() {
        // sch_table.cpp:41-52
        let t = SchTable::new(5);
        assert_eq!(t.common.layer, SchLayerId::Notes);
        assert!(t.stroke_external);
        assert!(t.stroke_header_separator);
        assert!(t.stroke_rows);
        assert!(t.stroke_columns);
        assert_eq!(t.border_stroke.width, 5);
        assert_eq!(t.border_stroke.line_style, LineStyle::Default);
        assert_eq!(t.separators_stroke.width, 5);
        assert_eq!(t.col_count, 0);
        assert_eq!(t.row_count(), 0);
    }

    #[test]
    fn cell_defaults() {
        // sch_tablecell.cpp:35-39
        let c = SchTableCell::default();
        assert_eq!(c.col_span, 1);
        assert_eq!(c.row_span, 1);
        assert_eq!(c.textbox.shape.common.layer, SchLayerId::Notes);
    }

    #[test]
    fn row_count_from_cells() {
        let mut t = SchTable::new(0);
        t.col_count = 2;
        t.cells = vec![
            SchTableCell::default(),
            SchTableCell::default(),
            SchTableCell::default(),
            SchTableCell::default(),
        ];
        assert_eq!(t.row_count(), 2);
    }
}
