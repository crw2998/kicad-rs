//! kicad-fab — fabrication-output exporters ported from
//! `pcbnew/exporters/` (drill files, position/placement files, IPC-D-356).
//!
//! Each module mirrors a C++ source file so reviewers can map them. Writers
//! return their output as in-memory strings/bytes; the CLI layer persists them.

#![forbid(unsafe_code)]

pub mod drill_map;
pub mod export_d356;
pub mod export_gencad_writer;
pub mod gendrill_excellon_writer;
pub mod gendrill_gerber_writer;
pub mod gendrill_writer_base;
pub mod place_file_exporter;

pub use export_d356::Ipc356dWriter;
pub use export_gencad_writer::GencadExporter;
pub use gendrill_excellon_writer::{DrillFile, ExcellonWriter};
pub use gendrill_gerber_writer::GerberDrillWriter;
pub use gendrill_writer_base::{DrillSpan, GendrillWriterBase, ZerosFmt};
pub use place_file_exporter::PlaceFileExporter;
