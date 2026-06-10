//! kicad-pcb — the board (`.kicad_pcb`) data model, ported from
//! `pcbnew/` (KiCad master, board file version 20260603).
//!
//! Data model only: no file IO (a parser/writer crate builds on this), no
//! rendering, DRC, or editing logic. Constructor defaults mirror the C++
//! constructors exactly — the s-expression parser relies on them for
//! omitted tokens.

#![forbid(unsafe_code)]

pub mod board;
pub mod board_design_settings;
pub mod board_item;
pub mod board_stackup;
pub mod embedded_files_parser;
pub mod footprint;
pub mod layer_ids;
pub mod lset;
pub mod netinfo;
pub mod pad;
pub mod padstack;
pub mod pcb_barcode;
pub mod pcb_dimension;
pub mod pcb_field;
pub mod pcb_generator;
pub mod pcb_group;
pub mod pcb_io_kicad_sexpr;
pub mod pcb_io_kicad_sexpr_parser;
pub mod pcb_keywords;
pub mod pcb_plot_params;
pub mod pcb_plot_params_parser;
pub mod pcb_point;
pub mod pcb_reference_image;
pub mod pcb_shape;
pub mod pcb_table;
pub mod pcb_target;
pub mod pcb_text;
pub mod pcb_textbox;
pub mod pcb_track;
pub mod stroke_params_parser;
pub mod teardrop_parameters;
pub mod zone;
pub mod zone_settings;
pub mod zones;

pub use layer_ids::{LayerType, PcbLayerId};
pub use lset::Lset;
pub use pcb_io_kicad_sexpr::{
    format_board_to_string, format_footprint_to_string, save_board_to_string,
    save_footprint_to_string,
};
pub use pcb_io_kicad_sexpr_parser::{
    parse_board_bytes, parse_footprint_bytes, ParsedItem, PcbIoKicadSexprParser,
};
