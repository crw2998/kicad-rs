//! Port of `common/drawing_sheet/drawing_sheet.keywords`: the token table fed
//! to the generated `DRAWING_SHEET_LEXER` (namespace `DRAWINGSHEET_T`,
//! `T_<keyword>` constants in C++).
//!
//! The table below must stay byte-identical (text and order) to the
//! `.keywords` file; `tests/keywords_match.rs`-style test in this module
//! asserts that against the C++ tree.

use kicad_sexpr::Keyword;

macro_rules! ds_keywords {
    ( $( $variant:ident => $text:literal ),+ $(,)? ) => {
        /// The drawing-sheet keyword set (`DRAWINGSHEET_T::T` without the
        /// lexer-syntax negative codes, which live in
        /// [`kicad_sexpr::Token`]).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum DsKeyword {
            $( $variant, )+
        }

        /// The keyword table in `.keywords` file order, `(token, text)`.
        pub const DS_KEYWORDS: &[(DsKeyword, &str)] = &[
            $( (DsKeyword::$variant, $text), )+
        ];

        impl Keyword for DsKeyword {
            fn from_token(tok: &str) -> Option<Self> {
                match tok {
                    $( $text => Some(DsKeyword::$variant), )+
                    _ => None,
                }
            }

            fn name(&self) -> &'static str {
                match self {
                    $( DsKeyword::$variant => $text, )+
                }
            }
        }
    };
}

ds_keywords! {
    PageLayout => "page_layout",
    DrawingSheet => "drawing_sheet",
    Version => "version",
    KicadWks => "kicad_wks",
    Setup => "setup",
    LeftMargin => "left_margin",
    RightMargin => "right_margin",
    TopMargin => "top_margin",
    BottomMargin => "bottom_margin",
    Linewidth => "linewidth",
    Textlinewidth => "textlinewidth",
    Textsize => "textsize",
    Comment => "comment",
    Option => "option",
    Page1only => "page1only",
    Notonpage1 => "notonpage1",
    Line => "line",
    Rect => "rect",
    Polygon => "polygon",
    Bitmap => "bitmap",
    Tbtext => "tbtext",
    Ltcorner => "ltcorner",
    Lbcorner => "lbcorner",
    Rbcorner => "rbcorner",
    Rtcorner => "rtcorner",
    Name => "name",
    Pos => "pos",
    Start => "start",
    End => "end",
    Scale => "scale",
    Pngdata => "pngdata",
    Data => "data",
    Pts => "pts",
    Xy => "xy",
    Maxlen => "maxlen",
    Maxheight => "maxheight",
    Font => "font",
    Face => "face",
    Bold => "bold",
    Italic => "italic",
    Color => "color",
    Size => "size",
    Justify => "justify",
    Left => "left",
    Center => "center",
    Right => "right",
    Top => "top",
    Bottom => "bottom",
    Rotate => "rotate",
    Repeat => "repeat",
    Incrx => "incrx",
    Incry => "incry",
    Incrlabel => "incrlabel",
    Generator => "generator",
    GeneratorVersion => "generator_version",
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assert the Rust token table matches the C++
    /// `drawing_sheet.keywords` file exactly (same tokens, same order).
    #[test]
    fn keyword_table_matches_cpp_keywords_file() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../kicad/common/drawing_sheet/drawing_sheet.keywords"
        );
        let contents = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("cannot read {path}: {e}"));

        let expected: Vec<&str> = contents
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();

        let actual: Vec<&str> = DS_KEYWORDS.iter().map(|(_, text)| *text).collect();
        assert_eq!(actual, expected);

        // Round-trip through the Keyword trait.
        for (kw, text) in DS_KEYWORDS {
            assert_eq!(kw.name(), *text);
            assert_eq!(DsKeyword::from_token(text), Some(*kw));
        }
        assert_eq!(DsKeyword::from_token("no_such_keyword"), None);
    }
}
