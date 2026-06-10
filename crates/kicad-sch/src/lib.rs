//! Eeschema data model (`kicad/eeschema/*`), ported for the
//! `.kicad_sch` / `.kicad_sym` file formats.
//!
//! This crate is data-model only: rendering, hit-testing, connectivity,
//! netlisting and editing logic are deliberately not ported (see
//! `COVERAGE.md`).  Module names mirror the C++ source files.

#![forbid(unsafe_code)]

pub mod bus_alias;
pub mod embedded_files_parser;
pub mod layer_ids;
pub mod lib_symbol;
pub mod pin_type;
pub mod sch_bitmap;
pub mod sch_bus_entry;
pub mod sch_field;
pub mod sch_file_versions;
pub mod sch_group;
pub mod sch_io_kicad_sexpr;
pub mod sch_io_kicad_sexpr_common;
pub mod sch_io_kicad_sexpr_lib_cache;
pub mod sch_io_kicad_sexpr_parser;
pub mod sch_item;
pub mod sch_junction;
pub mod sch_label;
pub mod sch_line;
pub mod sch_no_connect;
pub mod sch_pin;
pub mod sch_rule_area;
pub mod sch_screen;
pub mod sch_shape;
pub mod sch_sheet;
pub mod sch_sheet_pin;
pub mod sch_symbol;
pub mod sch_table;
pub mod sch_text;
pub mod sch_textbox;
pub mod schematic_keywords;
pub mod stroke_params_parser;
pub mod symbol;
pub mod template_fieldnames;
pub mod transform;

pub use bus_alias::BusAlias;
pub use layer_ids::SchLayerId;
pub use lib_symbol::{LibSymbol, LibSymbolDrawing, LibSymbolOptions};
pub use pin_type::{ElectricalPinType, GraphicPinShape, PinOrientation};
pub use sch_bitmap::{ReferenceImage, SchBitmap};
pub use sch_bus_entry::{BusEntryKind, SchBusEntry};
pub use sch_field::{FieldParentKind, SchField};
pub use sch_file_versions::{SEXPR_SCHEMATIC_FILE_VERSION, SEXPR_SYMBOL_LIB_FILE_VERSION};
pub use sch_group::SchGroup;
pub use sch_item::{AutoplaceAlgo, BodyStyle, SchItemCommon};
pub use sch_junction::SchJunction;
pub use sch_label::{
    LabelFlagShape, SchDirectiveLabel, SchGlobalLabel, SchHierLabel, SchLabel, SchLabelBase,
    SpinStyle,
};
pub use sch_line::SchLine;
pub use sch_no_connect::SchNoConnect;
pub use sch_pin::{PinAlt, SchPin};
pub use sch_rule_area::SchRuleArea;
pub use sch_screen::{SchItem, SchNetChain, SchematicFile, SymbolLibFile};
pub use sch_shape::SchShape;
pub use sch_sheet::{SchSheet, SchSheetInstance};
pub use sch_sheet_pin::{SchSheetPin, SheetSide};
pub use sch_io_kicad_sexpr::{format_schematic_to_string, save_schematic_to_string};
pub use sch_io_kicad_sexpr_lib_cache::{
    format_lib_symbol, load_symbol, load_symbol_lib, save_lib_symbol_to_string, save_symbol,
    save_symbol_lib_to_string, LoadedSymbolLib,
};
pub use sch_io_kicad_sexpr_parser::SchIoKicadSexprParser;
pub use sch_symbol::{PassthroughMode, SchSymbol, SchSymbolInstance, SchVariant};
pub use schematic_keywords::SchematicKeyword;
pub use sch_table::{SchTable, SchTableCell};
pub use sch_text::SchText;
pub use sch_textbox::SchTextBox;
pub use symbol::SymbolCommon;
pub use template_fieldnames::FieldT;
pub use transform::Transform;
