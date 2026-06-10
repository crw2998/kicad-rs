//! Shared EDA data-model types used by both the board (`.kicad_pcb`) and
//! schematic (`.kicad_sch`) file formats, ported from KiCad's `common/`.
//!
//! This crate is data-model only: rendering, hit-testing and editing logic
//! from the C++ classes is deliberately not ported (see `COVERAGE.md`).

#![forbid(unsafe_code)]

pub mod eda_shape;
pub mod eda_text;
pub mod embedded_files;
pub mod kicad_io_utils;
pub mod lib_id;
pub mod page_info;
pub mod stroke_params;
pub mod title_block;
pub mod units_fmt;

/// `KIGFX::COLOR4D` lives in `kicad-settings::color4d` (string-format subset of
/// `common/gal/color4d.cpp`); re-exported here so EDA model users have a single
/// import point.
pub use kicad_settings::color4d::{Color4d, UNSPECIFIED as COLOR4D_UNSPECIFIED};

/// `TEXT_ATTRIBUTES` and the `GR_TEXT_*_ALIGN_T` enums live in
/// `kicad-font::text_attributes` (`include/font/text_attributes.h`).
pub use kicad_font::text_attributes::{
    get_flipped_h_alignment, get_flipped_v_alignment, to_h_alignment, GrTextHAlign, GrTextVAlign,
    TextAttributes,
};

pub use eda_shape::{ArcMid, EdaShape, FillT, ShapeT};
pub use eda_text::{EdaText, DEFAULT_SIZE_TEXT};
pub use embedded_files::{EmbeddedFile, EmbeddedFileType, EmbeddedFiles};
pub use lib_id::LibId;
pub use page_info::{PageInfo, PageSizeType};
pub use stroke_params::{LineStyle, StrokeParams};
pub use title_block::TitleBlock;
