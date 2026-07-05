//! `kicad-pcb-painter` — port of pcbnew's canvas rendering layer:
//! `PCB_PAINTER` / `PCB_RENDER_SETTINGS` (`pcbnew/pcb_painter.{h,cpp}`) and
//! the `PCB_DRAW_PANEL_GAL` board→view glue
//! (`pcbnew/pcb_draw_panel_gal.cpp`), over `kicad-gal` + `kicad-view`.
//!
//! Oracle: KiCad **9.0.2** (the gui-parity reference captures); code
//! structure follows master `02d3e8e6` with 9.0.2 behavioral deltas noted
//! at each use site. See `COVERAGE.md`.

#![forbid(unsafe_code)]

pub mod bbox;
pub mod display_options;
pub mod draw_panel;
pub mod ds_view; // [sheet-ratsnest hook]
pub mod gal_layers;
pub mod items;
pub mod net_colors;
pub mod pad_shapes;
pub mod painter;
pub mod ratsnest_view; // [sheet-ratsnest hook]
pub mod render_settings;
pub mod text_draw;
pub mod zone_hatch;

pub use display_options::{HighContrastMode, NetColorMode, PcbDisplayConfig, ZoneDisplayMode};
pub use items::{BoardCtx, ItemRef, PcbItem};
pub use painter::PcbPainter;
pub use render_settings::PcbRenderSettings;
