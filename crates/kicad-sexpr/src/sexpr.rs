//! A generic s-expression tree, modelled after `libs/sexpr/` but simplified
//! to the three shapes the DSN lexer actually distinguishes: lists, bare
//! symbols and quoted strings.  Numbers are kept as symbols carrying their
//! raw source text (formatting doubles is the per-document writers' job, via
//! [`crate::string_utils::format_double_2_str`]).
//!
//! The writer follows KiCad's `OUTPUTFORMATTER` conventions (`richio.cpp`):
//! two spaces per nest level, nested lists on their own line (like
//! `SEXPR::AsString()` in `libs/sexpr/sexpr.cpp`), and quoted strings escaped
//! with `OUTPUTFORMATTER::Quotes()`.

use crate::dsnlexer::{DsnLexer, NoKeyword, Token};
use crate::ki_exception::Error;
use crate::richio::{OutputFormatter, StringFormatter};

/// A parsed s-expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sexpr {
    /// `( … )`
    List(Vec<Sexpr>),
    /// A bare token: symbol, number (raw text), keyword, or a `|` bar token.
    Symbol(String),
    /// A quoted string (content only, unescaped).
    QuotedString(String),
}

impl Sexpr {
    pub fn symbol(s: impl Into<String>) -> Sexpr {
        Sexpr::Symbol(s.into())
    }

    pub fn quoted(s: impl Into<String>) -> Sexpr {
        Sexpr::QuotedString(s.into())
    }

    pub fn is_list(&self) -> bool {
        matches!(self, Sexpr::List(_))
    }

    pub fn as_list(&self) -> Option<&[Sexpr]> {
        match self {
            Sexpr::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_symbol(&self) -> Option<&str> {
        match self {
            Sexpr::Symbol(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_quoted_string(&self) -> Option<&str> {
        match self {
            Sexpr::QuotedString(s) => Some(s),
            _ => None,
        }
    }

    /// The atom text, whether symbol or quoted string (cf. `IsSymbol()` in
    /// `DSNLEXER`, where both count as symbols).
    pub fn atom_text(&self) -> Option<&str> {
        match self {
            Sexpr::Symbol(s) | Sexpr::QuotedString(s) => Some(s),
            Sexpr::List(_) => None,
        }
    }

    /// Parses a single datum from `input` (trailing input is not examined).
    pub fn parse_bytes(input: &[u8], source: &str) -> Result<Sexpr, Error> {
        let mut lexer = DsnLexer::new(input, source);
        Self::parse_with(&mut lexer)
    }

    /// Parses a single datum from a string.
    pub fn parse_str(input: &str, source: &str) -> Result<Sexpr, Error> {
        Self::parse_bytes(input.as_bytes(), source)
    }

    /// Parses every top-level datum until end of input.
    pub fn parse_all_bytes(input: &[u8], source: &str) -> Result<Vec<Sexpr>, Error> {
        let mut lexer = DsnLexer::new(input, source);
        let mut roots = Vec::new();
        loop {
            if lexer_at_eof(&mut lexer)? {
                return Ok(roots);
            }
            roots.push(Self::parse_after_first(&mut lexer)?);
        }
    }

    /// Parses one datum using a caller-supplied lexer (so callers can
    /// configure `set_knows_bar` etc. first).
    pub fn parse_with(lexer: &mut DsnLexer<'_, NoKeyword>) -> Result<Sexpr, Error> {
        let tok = lexer.next_tok()?;
        Self::parse_datum(lexer, tok)
    }

    fn parse_after_first(lexer: &mut DsnLexer<'_, NoKeyword>) -> Result<Sexpr, Error> {
        let tok = lexer.cur_tok();
        Self::parse_datum(lexer, tok)
    }

    /// Iterative parser (no recursion, so degenerate inputs with extreme
    /// nesting cannot overflow the stack).
    fn parse_datum(
        lexer: &mut DsnLexer<'_, NoKeyword>,
        first: Token<NoKeyword>,
    ) -> Result<Sexpr, Error> {
        let mut stack: Vec<Vec<Sexpr>> = Vec::new();
        let mut tok = first;

        loop {
            let completed: Option<Sexpr> = match tok {
                Token::Left => {
                    stack.push(Vec::new());
                    None
                }
                Token::Right => match stack.pop() {
                    Some(items) => Some(Sexpr::List(items)),
                    None => return Err(lexer.unexpected_tok(Token::Right)),
                },
                Token::String => Some(Sexpr::QuotedString(lexer.curr_text().to_string())),
                Token::Symbol | Token::Number => {
                    Some(Sexpr::Symbol(lexer.curr_text().to_string()))
                }
                Token::Bar => Some(Sexpr::Symbol("|".to_string())),
                Token::Comment => None, // only seen with comments-are-tokens
                Token::Eof => return Err(lexer.unexpected_tok(Token::Eof)),
                Token::None | Token::Keyword(_) => {
                    return Err(lexer.unexpected_tok(tok));
                }
            };

            if let Some(expr) = completed {
                match stack.last_mut() {
                    Some(top) => top.push(expr),
                    None => return Ok(expr),
                }
            }

            tok = lexer.next_tok()?;
        }
    }

    /// Serializes following `OUTPUTFORMATTER` conventions; layout matches
    /// `SEXPR::AsString()` (nested lists on a new line, two-space indent,
    /// children separated by single spaces) with proper `Quotes()` escaping.
    pub fn format<F: OutputFormatter + ?Sized>(&self, f: &mut F, nest_level: usize) {
        match self {
            Sexpr::List(children) => {
                if nest_level != 0 {
                    f.write_str("\n");
                }
                f.print(nest_level, "(");

                for (i, child) in children.iter().enumerate() {
                    child.format(f, nest_level + 1);
                    if i + 1 != children.len() {
                        f.write_str(" ");
                    }
                }

                f.write_str(")");
            }
            Sexpr::Symbol(s) => {
                if symbol_needs_quotes(s) {
                    let quoted = f.quotes(s);
                    f.write_str(&quoted);
                } else {
                    f.write_str(s);
                }
            }
            Sexpr::QuotedString(s) => {
                let quoted = f.quotes(s);
                f.write_str(&quoted);
            }
        }
    }

    /// Serializes to a `String` (a `STRING_FORMATTER` sink).
    pub fn to_sexpr_string(&self) -> String {
        let mut f = StringFormatter::new();
        self.format(&mut f, 0);
        f.into_string()
    }
}

fn lexer_at_eof(lexer: &mut DsnLexer<'_, NoKeyword>) -> Result<bool, Error> {
    Ok(lexer.next_tok()? == Token::Eof)
}

/// Iterative drop so that pathologically deep trees (which the iterative
/// parser happily builds from untrusted input) cannot overflow the stack
/// during destruction.
impl Drop for Sexpr {
    fn drop(&mut self) {
        if let Sexpr::List(children) = self {
            let mut worklist: Vec<Sexpr> = std::mem::take(children);
            while let Some(mut e) = worklist.pop() {
                if let Sexpr::List(c) = &mut e {
                    worklist.append(c);
                }
                // `e` drops here with empty children.
            }
        }
    }
}

/// Would this symbol fail to re-lex as one bare `DSN_SYMBOL`/`DSN_NUMBER`
/// token?  If so the writer must quote it (note: a quoted symbol re-parses
/// as a `QuotedString`; symbols produced by the parser never need quoting).
///
/// This is deliberately *not* `OUTPUTFORMATTER::GetQuoteChar()`: that
/// (specctra-heritage) helper also wraps embedded `-`, `%`, `{`, `}` and a
/// leading `#`, which would force-quote unquoted KiCad symbols such as
/// UUIDs.  `get_quote_char` is still available for the per-document writers.
fn symbol_needs_quotes(s: &str) -> bool {
    s.is_empty()
        || s.starts_with('"')
        || (s != "|" && s.bytes().any(|b| {
            matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\0' | b'(' | b')' | b'|')
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_simple() {
        let e = Sexpr::parse_str("(a \"b c\" -1.5 (d))", "t").unwrap();
        assert_eq!(
            e,
            Sexpr::List(vec![
                Sexpr::symbol("a"),
                Sexpr::quoted("b c"),
                Sexpr::symbol("-1.5"),
                Sexpr::List(vec![Sexpr::symbol("d")]),
            ])
        );
    }

    #[test]
    fn parse_atom_root_and_parse_all() {
        assert_eq!(Sexpr::parse_str("atom", "t").unwrap(), Sexpr::symbol("atom"));
        let all = Sexpr::parse_all_bytes(b"(a) (b) c", "t").unwrap();
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn parse_errors() {
        let err = Sexpr::parse_str("(a", "t").unwrap_err();
        assert_eq!(
            err.to_string(),
            "Unexpected 'end of input' in 't', line 2, offset 1."
        );
        let err = Sexpr::parse_str(")", "t").unwrap_err();
        assert!(err.to_string().starts_with("Unexpected ')'"));
        assert!(Sexpr::parse_str("", "t").is_err()); // empty input has no datum
        assert!(Sexpr::parse_all_bytes(b"", "t").unwrap().is_empty());
    }

    #[test]
    fn bar_round_trips_as_symbol() {
        let e = Sexpr::parse_str("(data |QktS+/=| )", "t").unwrap();
        assert_eq!(
            e,
            Sexpr::List(vec![
                Sexpr::symbol("data"),
                Sexpr::symbol("|"),
                Sexpr::symbol("QktS+/="),
                Sexpr::symbol("|"),
            ])
        );
        let again = Sexpr::parse_str(&e.to_sexpr_string(), "t").unwrap();
        assert_eq!(e, again);
    }

    #[test]
    fn writer_layout_matches_assstring_conventions() {
        let e = Sexpr::parse_str("(a b (c d) e)", "t").unwrap();
        assert_eq!(e.to_sexpr_string(), "(a b \n  (c d) e)");
    }

    #[test]
    fn writer_quotes_strings_and_odd_symbols() {
        let e = Sexpr::List(vec![
            Sexpr::quoted("has \"quotes\" and \\slash\\"),
            Sexpr::symbol("uuid-92bb791c-a2c9"), // dashes stay bare
            Sexpr::symbol("F.Cu"),
        ]);
        assert_eq!(
            e.to_sexpr_string(),
            "(\"has \\\"quotes\\\" and \\\\slash\\\\\" uuid-92bb791c-a2c9 F.Cu)"
        );
        let again = Sexpr::parse_str(&e.to_sexpr_string(), "t").unwrap();
        assert_eq!(e, again);
    }

    #[test]
    fn tree_round_trip() {
        let src = r#"
            (kicad_pcb (version 20240108) (generator "pcbnew")
              (net 0 "")
              (net 1 "Net-(R1-Pad1)")
              (footprint "Resistor_SMD:R_0603_1608Metric"
                (at 25.4 38.1 90)
                (descr "µ-sized resistor, 0.1% tol")
                (uuid 92bb791c-fd9e-4f7d-9d76-b1d3eeb01f7e)))
        "#;
        let t1 = Sexpr::parse_str(src, "t").unwrap();
        let written = t1.to_sexpr_string();
        let t2 = Sexpr::parse_str(&written, "t").unwrap();
        assert_eq!(t1, t2);
    }

    #[test]
    fn deep_nesting_does_not_overflow() {
        let depth = 200_000;
        let mut src = String::new();
        for _ in 0..depth {
            src.push('(');
        }
        src.push('x');
        for _ in 0..depth {
            src.push(')');
        }
        let e = Sexpr::parse_str(&src, "t").unwrap();
        drop(e);
    }
}
