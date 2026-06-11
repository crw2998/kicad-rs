#![forbid(unsafe_code)]
//! PADS PowerPCB importer (`pcbnew/pcb_io/pads/` + `common/io/pads/`).
//!
//! Reads PADS PowerPCB ASCII (`.asc`) files and produces a kicad-pcb
//! [`board::Board`](kicad_pcb::board::Board). The CLI entry point is
//! [`import_pads`].
//!
//! See `COVERAGE.md` for the per-file port status and the per-fixture oracle
//! table.

pub mod import;
pub mod pads_attribute_mapper;
pub mod pads_common;
pub mod pads_layer_mapper;
pub mod pads_unit_converter;

pub use import::{import_pads, ImportStatistics, PadsImport, PadsImportError};
pub use pads_attribute_mapper::PadsAttributeMapper;
pub use pads_common::{
    convert_inverted_net_name, detect_pads_file_type, generate_deterministic_uuid, PadsFileType,
};
pub use pads_layer_mapper::{PadsLayerMapper, PadsLayerType};
pub use pads_unit_converter::{PadsUnitConverter, PadsUnitType};
