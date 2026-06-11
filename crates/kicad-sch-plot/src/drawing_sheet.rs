//! `PlotDrawingSheet` (`common/plotters/common_plot_functions.cpp:53`).
//!
//! Plots the worksheet (page frame + title block) onto the active plotter.
//!
//! ## Status
//!
//! The C++ entry point delegates to
//! `DS_DRAW_ITEM_LIST::BuildDrawItemsList`, which expands the drawing-sheet
//! *data model* (`common/drawing_sheet/ds_data_item.cpp` `SyncDrawItems`) into
//! concrete line/rect/text/poly draw items, performing title-block text-var
//! substitution and repeated-item expansion.  The kicad-wks port currently
//! ships the data model and per-item coordinate maths but **not** the
//! `SyncDrawItems` draw-item generation (it is explicitly stubbed in
//! `kicad-wks/src/ds_data_item.rs`).
//!
//! Until that generation is ported (into kicad-wks, additively), this function
//! is a no-op so the orchestration is fully wired and callers can opt in with
//! `plot_drawing_sheet = true` once the dependency lands.  The CLI/oracle path
//! runs with `--exclude-drawing-sheet` (`plot_drawing_sheet = false`) so the
//! schematic body is plotted byte-for-byte.
//!
//! See `crates/kicad-sch-plot/COVERAGE.md` for the tracked gap.

use kicad_eda::title_block::TitleBlock;
use kicad_plot::page_info::PageInfo;
use kicad_plot::types::Color4D;
use kicad_plot::Plotter;

/// Plot the drawing sheet.  Currently a documented no-op pending the
/// kicad-wks draw-item generation port (see module docs).
pub fn plot_drawing_sheet(
    _plotter: &mut dyn Plotter,
    _page_info: &PageInfo,
    _title_block: &TitleBlock,
    _color: Color4D,
) {
    // Intentionally empty — see module documentation.
}
