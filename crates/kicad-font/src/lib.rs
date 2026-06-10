//! `kicad-font`: port of KiCad's font subsystem (stroke font, text layout,
//! markup parser).
//!
//! Module names map to the C++ files:
//! - [`newstroke`]       <- `common/newstroke_font.cpp` (converted data blob)
//! - [`glyph`]           <- `include/font/glyph.h` / `common/font/glyph.cpp`
//! - [`font_metrics`]    <- `include/font/font_metrics.h`
//! - [`text_attributes`] <- `include/font/text_attributes.h` / `.cpp`
//! - [`stroke_font`]     <- `include/font/stroke_font.h` / `common/font/stroke_font.cpp`
//! - [`font`]            <- `include/font/font.h` / `common/font/font.cpp`
//! - [`markup_parser`]   <- `include/markup_parser.h` / `common/markup_parser.cpp`
//! - [`gr_text`]         <- `include/gr_text.h` / `common/gr_text.cpp` (pen widths only)
//!
//! `OUTLINE_FONT` (FreeType/HarfBuzz) is deliberately not ported yet; the
//! [`font::Font`] trait is designed so it can slot in later.

#![forbid(unsafe_code)]

pub mod font;
pub mod font_metrics;
pub mod glyph;
pub mod gr_text;
pub mod markup_parser;
pub mod newstroke;
pub mod stroke_font;
pub mod text_attributes;

pub use font::{Font, TextStyleFlags, ITALIC_TILT, KICAD_FONT_NAME};
pub use font_metrics::FontMetrics;
pub use glyph::{Glyph, OutlineGlyph, StrokeGlyph};
pub use markup_parser::{MarkupNode, MarkupParser, NodeType};
pub use stroke_font::StrokeFont;
pub use text_attributes::{GrTextHAlign, GrTextVAlign, TextAttributes};
