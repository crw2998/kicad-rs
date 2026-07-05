//! `kicad-wks`: the drawing-sheet (worksheet, `.kicad_wks`) layer of the
//! KiCad C++ → Rust port.
//!
//! Module map (Rust module ← C++ source of truth, all under
//! `common/drawing_sheet/` + `include/drawing_sheet/`):
//! - [`keywords`] ← `drawing_sheet.keywords` (the `DRAWING_SHEET_LEXER`
//!   token table).
//! - [`ds_file_versions`] ← `ds_file_versions.h`.
//! - [`ds_data_item`] ← `ds_data_item.h` / `ds_data_item.cpp`
//!   (`DS_DATA_ITEM` + `_TEXT`, `_POLYGONS`, `_BITMAP`).
//! - [`ds_data_model`] ← `ds_data_model.h` / `ds_data_model.cpp`.
//! - [`ds_draw_item`] ← `ds_draw_item.h`/`.cpp` (`DS_DRAW_ITEM_*` +
//!   `BuildDrawItemsList`), the `SyncDrawItems` expansion of
//!   `ds_data_item.cpp` and `BuildFullText`/text-variable resolution of
//!   `ds_painter.cpp` (9.0.2).
//! - [`drawing_sheet_parser`] ← `drawing_sheet_parser.cpp`.
//! - [`ds_data_model_io`] ← `ds_data_model_io.cpp`.
//! - [`drawing_sheet_default_description`] ←
//!   `drawing_sheet_default_description.cpp`.
//! - [`kicad_io_utils`] ← the `KICAD_FORMAT::Prettify` /
//!   `FormatStreamData` subset of `common/io/kicad/kicad_io_utils.cpp`
//!   needed by the drawing-sheet file writer.
//!
//! NOTE: drawing-sheet coordinates are stored in **mm as `f64`** (not the
//! usual `i32` nanometres), exactly as in the C++ data model.

#![forbid(unsafe_code)]

pub mod drawing_sheet_default_description;
pub mod drawing_sheet_parser;
pub mod ds_data_item;
pub mod ds_draw_item;
pub mod ds_data_model;
pub mod ds_data_model_io;
pub mod ds_file_versions;
pub mod keywords;
pub mod kicad_io_utils;

pub use drawing_sheet_default_description::{DEFAULT_DRAWING_SHEET, EMPTY_DRAWING_SHEET};
pub use drawing_sheet_parser::{convert_legacy_variable_refs, DrawingSheetParser};
pub use ds_data_item::{
    CornerAnchor, DsBitmapProps, DsDataItem, DsItemKind, DsPolyProps, DsTextProps, PageOption,
    PointCoord, TB_DEFAULT_TEXTSIZE,
};
pub use ds_data_model::DsDataModel;
pub use ds_draw_item::{
    expand_text_vars, DsDrawBitmap, DsDrawItem, DsDrawItemList, DsDrawLine, DsDrawPolyPolygons,
    DsDrawRect, DsDrawText, DsProject, DsTextMeasure, DsTextMeasurer,
};
pub use ds_data_model_io::{save_file_string, save_in_string, save_items_in_string};
pub use ds_file_versions::SEXPR_WORKSHEET_FILE_VERSION;
pub use keywords::{DsKeyword, DS_KEYWORDS};
pub use kicad_io_utils::{format_stream_data, prettify, FormatMode};

use thiserror::Error;

/// Errors raised by the drawing-sheet parser (`PARSE_ERROR`, `IO_ERROR`
/// and `FUTURE_FORMAT_ERROR` analogues).
#[derive(Debug, Clone, PartialEq, Error)]
pub enum WksError {
    /// A `PARSE_ERROR` / `IO_ERROR` from the lexer layer.
    #[error(transparent)]
    Sexpr(#[from] kicad_sexpr::Error),

    /// `FUTURE_FORMAT_ERROR`: the file requires a newer file format than
    /// `SEXPR_WORKSHEET_FILE_VERSION`.
    #[error(
        "KiCad was unable to read this file because it was created with a more recent \
         version than the one you are running. (format version {required_version}, \
         generator version {generator_version})"
    )]
    FutureFormat {
        /// Date of KiCad file format required to open the file.
        required_version: String,
        /// Version of KiCad required to open the file.
        generator_version: String,
    },

    /// A `THROW_IO_ERROR` with a plain message (e.g. "Failed to read image
    /// data.").
    #[error("{0}")]
    Io(String),
}
