//! kicad-pcb-plot — port of KiCad's board plotting pipeline:
//! `pcbnew/pcb_plotter.cpp`, `pcbnew/plot_board_layers.cpp`,
//! `pcbnew/plot_brditems_plotter.cpp` and `pcbnew/pcbplot.cpp` on top of the
//! `kicad-plot` PLOTTER backends and the `kicad-pcb` board model.
//!
//! Entry points (see COVERAGE.md for the CLI mapping):
//! * [`pcb_plotter::PcbPlotter::plot`] — the per-layer orchestration used by
//!   `kicad-cli pcb export svg/pdf/dxf/ps/gerber` (`PCB_PLOTTER::Plot`).
//! * [`pcb_plotter::plot_gerbers_job`] — the multi-file Gerber export loop
//!   (`PCBNEW_JOBS_HANDLER::JobExportGerbers`).
//! * [`plot_board_layers::start_plot_board`] /
//!   [`plot_board_layers::plot_board_layers`] — the lower-level pieces.
//!
//! All plotters write to in-memory buffers (see kicad-plot); the produced
//! files are returned as `(file name, bytes)` pairs.

#![forbid(unsafe_code)]

pub mod any_plotter;
pub mod brditems_plotter;
pub mod color_settings;
pub mod dimension_shapes;
pub mod item_helpers;
pub mod layer_polys;
pub mod pcb_plotter;
pub mod pcbplot;
pub mod plot_board_layers;
pub mod text_resolver;

pub use any_plotter::AnyPlotter;
pub use brditems_plotter::BrdItemsPlotter;
pub use color_settings::ColorSettings;
pub use pcb_plotter::{PcbPlotter, PlotOutput};
