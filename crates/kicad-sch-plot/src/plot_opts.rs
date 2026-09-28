//! `SCH_PLOT_OPTS` and `PageFormatReq` (`eeschema/sch_plotter.h`).

use kicad_plot::dxf_plotter::DxfUnits;

/// `PageFormatReq` (`eeschema/sch_plotter.h:47`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageFormatReq {
    /// `PAGE_SIZE_AUTO` — keep the schematic's own page size.
    Auto,
    /// `PAGE_SIZE_A4`.
    A4,
    /// `PAGE_SIZE_A`.
    A,
}

impl PageFormatReq {
    /// Mirror of the integer `m_pageSizeSelect`: 0 = AUTO, 1 = A4, 2 = A.
    pub fn from_select(select: i32) -> PageFormatReq {
        match select {
            1 => PageFormatReq::A4,
            2 => PageFormatReq::A,
            _ => PageFormatReq::Auto,
        }
    }
}

/// `SCH_PLOT_OPTS` (`eeschema/sch_plotter.h:55`).
#[derive(Debug, Clone)]
pub struct SchPlotOpts {
    /// `m_plotAll` — plot every sheet in the hierarchy.
    pub plot_all: bool,
    /// `m_plotDrawingSheet` — draw the worksheet / title block.
    pub plot_drawing_sheet: bool,
    /// `m_plotPages` — explicit page-number selection (empty = all).
    pub plot_pages: Vec<String>,

    /// `m_plotHopOver` — draw hop-over arcs at wire crossings.
    pub plot_hop_over: bool,
    /// `m_blackAndWhite`.
    pub black_and_white: bool,
    /// `m_pageSizeSelect`.
    pub page_size_select: PageFormatReq,
    /// `m_useBackgroundColor`.
    pub use_background_color: bool,
    /// `m_PDFPropertyPopups`.
    pub pdf_property_popups: bool,
    /// `m_PDFHierarchicalLinks`.
    pub pdf_hierarchical_links: bool,
    /// `m_PDFMetadata`.
    pub pdf_metadata: bool,
    /// `m_theme` — colour-theme name (empty = schematic/default theme).
    pub theme: String,

    /// `m_outputDirectory`.
    pub output_directory: String,
    /// `m_outputFile` — when set, a single explicit file path.
    pub output_file: String,
    /// `m_variant`.
    pub variant: String,

    /// `m_DXF_File_Unit` (DXF only).
    pub dxf_file_unit: DxfUnits,

    /// `m_pngDPI` (PNG only).
    pub png_dpi: i32,
    /// `m_pngAntialias` (PNG only).
    pub png_antialias: bool,

    /// **Not in `SCH_PLOT_OPTS`.**  The `.kicad_wks` drawing-sheet
    /// description to lay the page out with, i.e. the C++
    /// `SCHEMATIC_SETTINGS::m_SchDrawingSheetFileName` /
    /// `DS_DATA_MODEL::LoadDrawingSheet` argument, which reaches
    /// `PlotDrawingSheet` through the `DS_DATA_MODEL` singleton rather than
    /// through the options.  Empty (the default) selects the built-in default
    /// sheet, exactly like `DS_DATA_MODEL::SetDefaultLayout()`.
    pub drawing_sheet_file: String,

    /// **Not in `SCH_PLOT_OPTS`.**  `GetBaseVersion()` for the drawing
    /// sheet's `${KICAD_VERSION}`.  The C++ resolves that token only when
    /// `PgmOrNull()` is non-null (`ds_painter.cpp:123`), which is the case for
    /// `kicad-cli`; `None` leaves the reference verbatim.
    pub kicad_version: Option<String>,

    /// **Deviation switch (not in `SCH_PLOT_OPTS`).**  When `true`, plot
    /// Do-Not-Populate symbols the way KiCad *master* does — the symbol body /
    /// pins plus the `PlotDNP` cross-out marker.  `kicad-cli` 9.0.2 (our oracle)
    /// omits DNP symbols entirely, so this defaults to `false` to preserve
    /// oracle parity.  See COVERAGE.md.
    pub plot_dnp_master: bool,
}

impl Default for SchPlotOpts {
    /// `SCH_PLOT_OPTS::SCH_PLOT_OPTS()` (`eeschema/sch_plotter.h:80`).
    fn default() -> Self {
        SchPlotOpts {
            plot_all: true,
            plot_drawing_sheet: true,
            plot_pages: Vec::new(),
            plot_hop_over: false,
            black_and_white: false,
            page_size_select: PageFormatReq::Auto,
            use_background_color: true,
            pdf_property_popups: false,
            pdf_hierarchical_links: false,
            pdf_metadata: false,
            theme: String::new(),
            output_directory: String::new(),
            output_file: String::new(),
            variant: String::new(),
            dxf_file_unit: DxfUnits::Inch,
            png_dpi: 300,
            png_antialias: true,
            drawing_sheet_file: String::new(),
            kicad_version: Some(crate::render_settings::BASE_VERSION.to_owned()),
            plot_dnp_master: false,
        }
    }
}
