//! kicad-plot — port of KiCad's PLOTTER output backends
//! (`common/plotters/`, `include/plotters/`).
//!
//! The C++ plotters write through a `FILE*`; this port writes into an
//! in-memory byte buffer owned by each plotter.  `end_plot()` finalizes the
//! buffer and `output()` / `into_output()` expose the produced bytes; callers
//! are responsible for persisting them.  `open_file()` therefore only records
//! the file name (it is used in SVG/PDF headers), it does not touch the
//! filesystem.
//!
//! Gerber emission decision: we port KiCad's own printf-style RS-274X
//! emission verbatim (rather than going through the `gerber-types` crate) so
//! the produced bytes match the C++ plotter; `gerber_parser` is used as a
//! dev-dependency to validate the output syntactically.

#![forbid(unsafe_code)]

pub mod convert_shapes;
pub mod dxf_colors;
pub mod dxf_plotter;
pub mod format;
pub mod gbr_metadata;
pub mod gerber_plotter;
pub mod page_info;
pub mod pdf_plotter;
pub mod plotter;
pub mod png_plotter;
pub mod ps_plotter;
pub mod pslike;
pub mod svg_plotter;
pub mod types;

pub use dxf_plotter::{DxfPlotter, DxfUnits};
pub use gbr_metadata::{
    GbrApertureAttrib, GbrApertureMetadata, GbrDataField, GbrMetadata, GbrNetlistMetadata,
    GBR_NETINFO_ALL, GBR_NETINFO_CMP, GBR_NETINFO_NET, GBR_NETINFO_PAD,
};
pub use gerber_plotter::{Aperture, ApertureType, GerberPlotter};
pub use page_info::{PageInfo, PageSizeType};
pub use pdf_plotter::PdfPlotter;
pub use plotter::{Plotter, PlotterState};
pub use png_plotter::{PngPlotter, DEFAULT_PNG_DPI, MAX_PNG_DPI, MIN_PNG_DPI};
pub use ps_plotter::PsPlotter;
pub use svg_plotter::SvgPlotter;
pub use types::{
    Color4D, DxfOutlineMode, FillType, LineStyle, PlotData, PlotFormat, PlotTextMode,
    RenderSettings, DO_NOT_SET_LINE_WIDTH, USE_DEFAULT_LINE_WIDTH,
};
