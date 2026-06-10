//! `KICAD_FORMAT::Prettify()` / `FormatStreamData()` — the module now lives
//! in `kicad_eda::kicad_io_utils` so that the board/schematic writers can
//! share it; re-exported here to keep the kicad-wks API stable.

pub use kicad_eda::kicad_io_utils::{format_stream_data, prettify, FormatMode};
