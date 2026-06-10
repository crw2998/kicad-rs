//! `PCB_TABLE` + `PCB_TABLECELL` (`pcbnew/pcb_table.h`,
//! `pcbnew/pcb_tablecell.h`).

use kicad_eda::stroke_params::StrokeParams;
use std::collections::BTreeMap;

use crate::board_item::BoardItemCommon;
use crate::pcb_textbox::PcbTextbox;

/// `PCB_TABLECELL` (`pcb_tablecell.h:33`) — a `PCB_TEXTBOX` with spans.
#[derive(Debug, Clone)]
pub struct PcbTablecell {
    /// `PCB_TEXTBOX` base.
    pub textbox: PcbTextbox,
    /// `m_colSpan` (ctor 1).
    pub col_span: i32,
    /// `m_rowSpan` (ctor 1).
    pub row_span: i32,
}

impl Default for PcbTablecell {
    /// `PCB_TABLECELL( BOARD_ITEM* )` (`pcb_tablecell.cpp:33`): spans 1,
    /// rectangle sized `INT_MAX/2` placeholder until the table lays out.
    fn default() -> Self {
        let mut textbox = PcbTextbox::new();
        // SetRectangleHeight/Width( std::numeric_limits<int>::max() / 2 )
        textbox.shape.shape.end = textbox.shape.shape.start
            + kicad_math::vector2d::Vector2I::new(i32::MAX / 2, i32::MAX / 2);
        PcbTablecell {
            textbox,
            col_span: 1,
            row_span: 1,
        }
    }
}

/// `PCB_TABLE` (`pcb_table.h:36`).
#[derive(Debug, Clone)]
pub struct PcbTable {
    pub item: BoardItemCommon,
    /// `m_strokeExternal` (ctor true).
    pub stroke_external: bool,
    /// `m_StrokeHeaderSeparator` (ctor true).
    pub stroke_header_separator: bool,
    /// `m_borderStroke` (ctor `STROKE_PARAMS( aLineWidth, DEFAULT, UNSPECIFIED )`).
    pub border_stroke: StrokeParams,
    /// `m_strokeRows` (ctor true).
    pub stroke_rows: bool,
    /// `m_strokeColumns` (ctor true).
    pub stroke_columns: bool,
    /// `m_separatorsStroke`.
    pub separators_stroke: StrokeParams,
    /// `m_colCount` (ctor 0).
    pub col_count: i32,
    /// `m_colWidths` — map col index → width.
    pub col_widths: BTreeMap<i32, i32>,
    /// `m_rowHeights` — map row index → height.
    pub row_heights: BTreeMap<i32, i32>,
    /// `m_cells` (owned, row-major).
    pub cells: Vec<PcbTablecell>,
}

impl Default for PcbTable {
    fn default() -> Self {
        PcbTable::new(0)
    }
}

impl PcbTable {
    /// `PCB_TABLE( BOARD_ITEM*, int aLineWidth )` (`pcb_table.cpp:31`).
    pub fn new(line_width: i32) -> Self {
        PcbTable {
            item: BoardItemCommon::default(),
            stroke_external: true,
            stroke_header_separator: true,
            border_stroke: StrokeParams {
                width: line_width,
                ..StrokeParams::default()
            },
            stroke_rows: true,
            stroke_columns: true,
            separators_stroke: StrokeParams {
                width: line_width,
                ..StrokeParams::default()
            },
            col_count: 0,
            col_widths: BTreeMap::new(),
            row_heights: BTreeMap::new(),
            cells: Vec::new(),
        }
    }

    /// `GetRowCount` (`pcb_table.h:125`).
    pub fn row_count(&self) -> i32 {
        if self.col_count == 0 {
            0
        } else {
            self.cells.len() as i32 / self.col_count
        }
    }

    /// `GetCell( aRow, aCol )` (`pcb_table.h:131`).
    pub fn cell(&self, row: i32, col: i32) -> Option<&PcbTablecell> {
        let idx = row * self.col_count + col;
        usize::try_from(idx).ok().and_then(|i| self.cells.get(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_table.cpp:31` / `pcb_tablecell.cpp:33` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let t = PcbTable::new(120_000);
        assert!(t.stroke_external && t.stroke_header_separator);
        assert!(t.stroke_rows && t.stroke_columns);
        assert_eq!(t.border_stroke.width, 120_000);
        assert_eq!(t.separators_stroke.width, 120_000);
        assert_eq!(t.col_count, 0);
        assert_eq!(t.row_count(), 0);

        let c = PcbTablecell::default();
        assert_eq!(c.col_span, 1);
        assert_eq!(c.row_span, 1);
    }
}
