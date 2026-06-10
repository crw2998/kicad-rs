//! Port of `STROKE_PARAMS_PARSER::ParseStroke` (`common/stroke_params.cpp`).
//!
//! The C++ runs a dedicated lexer (stroke_params.keywords) synchronized with
//! the caller's reader; here the caller's lexer is borrowed directly and the
//! stroke tokens are matched by text, which is equivalent.

use kicad_core::kiround;
use kicad_eda::stroke_params::{LineStyle, StrokeParams};
use kicad_settings::color4d::Color4d;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::{DsnLexer, Keyword, Token};

/// `STROKE_PARAMS_PARSER::parseInt( const char* )`.
fn parse_int<K: Keyword>(lexer: &mut DsnLexer<'_, K>, expectation: &str) -> Result<i32, Error> {
    let tok = lexer.next_tok()?;
    if !tok.is_number() {
        return Err(lexer.expecting(expectation));
    }
    Ok(crate::pcb_io_kicad_sexpr_parser::strtol10(lexer.curr_text()))
}

/// `STROKE_PARAMS_PARSER::parseDouble( const char* )`.
fn parse_double<K: Keyword>(lexer: &mut DsnLexer<'_, K>, expectation: &str) -> Result<f64, Error> {
    let tok = lexer.next_tok()?;
    if !tok.is_number() {
        return Err(lexer.expecting(expectation));
    }
    lexer.parse_double()
}

/// `STROKE_PARAMS_PARSER::ParseStroke( STROKE_PARAMS& )`; `iu_per_mm` is the
/// `m_iuPerMM` scale of the document.
pub fn parse_stroke<K: Keyword>(
    lexer: &mut DsnLexer<'_, K>,
    stroke: &mut StrokeParams,
    iu_per_mm: f64,
) -> Result<(), Error> {
    loop {
        let token = lexer.next_tok()?;
        if token == Token::Right {
            break;
        }

        if token != Token::Left {
            return Err(lexer.expecting_tok(Token::Left));
        }

        lexer.next_tok()?;

        match lexer.curr_text() {
            "width" => {
                stroke.width = kiround(parse_double(lexer, "stroke width")? * iu_per_mm);
                lexer.need_right()?;
            }
            "type" => {
                lexer.next_tok()?;

                match lexer.curr_text() {
                    "dash" => stroke.line_style = LineStyle::Dash,
                    "dot" => stroke.line_style = LineStyle::Dot,
                    "dash_dot" => stroke.line_style = LineStyle::DashDot,
                    "dash_dot_dot" => stroke.line_style = LineStyle::DashDotDot,
                    "solid" => stroke.line_style = LineStyle::Solid,
                    "default" => stroke.line_style = LineStyle::Default,
                    _ => {
                        return Err(lexer
                            .expecting("solid, dash, dash_dot, dash_dot_dot, dot or default"))
                    }
                }

                lexer.need_right()?;
            }
            "color" => {
                let r = parse_int(lexer, "red")? as f64 / 255.0;
                let g = parse_int(lexer, "green")? as f64 / 255.0;
                let b = parse_int(lexer, "blue")? as f64 / 255.0;
                let a = parse_double(lexer, "alpha")?.clamp(0.0, 1.0);

                stroke.color = Color4d::new(r, g, b, a);
                lexer.need_right()?;
            }
            _ => return Err(lexer.expecting("width, type, or color")),
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_sexpr::NoKeyword;

    #[test]
    fn parse_stroke_basic() {
        // as written by STROKE_PARAMS::Format
        let text = "(width 0.12) (type dash_dot) (color 255 0 128 0.5))";
        let mut lexer: DsnLexer<'_, NoKeyword> = DsnLexer::new(text.as_bytes(), "test");
        let mut stroke = StrokeParams::default();
        parse_stroke(&mut lexer, &mut stroke, 1e6).unwrap();
        assert_eq!(stroke.width, 120_000);
        assert_eq!(stroke.line_style, LineStyle::DashDot);
        assert_eq!(stroke.color.r, 1.0);
        assert_eq!(stroke.color.b, 128.0 / 255.0);
        assert_eq!(stroke.color.a, 0.5);
    }
}
