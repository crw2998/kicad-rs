//! kicad-sch-plot — port of KiCad's headless schematic plotting
//! (`eeschema/sch_plotter.cpp` plus the per-item `SCH_*::Plot` methods).
//!
//! # Entry points
//!
//! The CLI front-end (`kicad/cli/command_sch_export_plot.cpp`) maps directly:
//!
//! * [`SchPlotter::load`] — open a `.kicad_sch` root file.
//! * [`SchPlotter::plot`] — render every requested sheet for a
//!   [`kicad_plot::types::PlotFormat`], returning one [`PlotOutput`] per file
//!   (SVG/PS/DXF: one per sheet; PDF: a single multi-page document).
//! * [`SchPlotOpts`] — the [`kicad_plot`]-independent options
//!   (`SCH_PLOT_OPTS`): page selection, black & white, background colour,
//!   drawing-sheet toggle, theme, output directory/file, DXF units, …
//!
//! HPGL is removed in master (and rejected by the CLI); it is intentionally
//! unsupported here.
//!
//! See `COVERAGE.md` for the per-file porting status and known gaps.

#![forbid(unsafe_code)]

pub mod convert;
pub mod drawing_sheet;
pub mod items;
pub mod plot_opts;
pub mod render_settings;
pub mod sch_plotter;
pub mod symbol;
pub mod text;
pub mod theme;

pub use plot_opts::{PageFormatReq, SchPlotOpts};
pub use sch_plotter::{PlotOutput, SchPlotError, SchPlotter};
