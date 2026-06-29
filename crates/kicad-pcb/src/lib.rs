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
pub mod pcb_io_kicad_legacy;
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
    format_board_to_string, format_board_to_string_as_version, format_footprint_to_string,
    save_board_to_string, save_board_to_string_as_version, save_footprint_to_string,
};
pub use pcb_io_kicad_sexpr_parser::{
    parse_board_bytes, parse_footprint_bytes, ParsedItem, PcbIoKicadSexprParser,
};

/// Load a board from a byte buffer, sniffing the format the way the C++
/// `IO_MGR`/`FindPluginTypeFromBoardPath` does: a `.brd` file (or any buffer
/// whose first non-empty line begins with `PCBNEW-BOARD`) is the legacy
/// plain-text reader, otherwise the s-expression `.kicad_pcb` parser.
///
/// `path` is used only to pick the reader by extension and for error
/// messages; the bytes are the source of truth.
pub fn load_board_bytes(data: &[u8], path: &str) -> Result<board::Board, String> {
    let is_brd = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("brd"))
        .unwrap_or(false);

    if is_brd || pcb_io_kicad_legacy::is_legacy_board(data) {
        pcb_io_kicad_legacy::parse_legacy_board_bytes(data, path).map_err(|e| e.to_string())
    } else {
        parse_board_bytes(data, path).map_err(|e| e.to_string())
    }
}
