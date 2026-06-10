//! Property tests: arbitrary unicode strings written as quoted strings must
//! re-lex to the identical content.

use kicad_sexpr::{quotes, DsnLexer, Sexpr, Token};
use proptest::prelude::*;

proptest! {
    /// OUTPUTFORMATTER::Quotes() → DSNLEXER quoted-string unescape is the
    /// identity for arbitrary unicode content.
    #[test]
    fn quotes_then_lex_round_trips(s in "\\PC*") {
        let written = quotes(&s);
        let mut lexer = DsnLexer::from_str(&written, "proptest");
        let tok = lexer.next_tok().unwrap();
        prop_assert_eq!(tok, Token::String);
        prop_assert_eq!(lexer.curr_text(), s.as_str());
        prop_assert_eq!(lexer.next_tok().unwrap(), Token::Eof);
    }

    /// Same through the tree writer: a QuotedString survives
    /// write → reparse for arbitrary content.
    #[test]
    fn quoted_string_tree_round_trips(s in "\\PC*") {
        let tree = Sexpr::List(vec![Sexpr::quoted(s)]);
        let written = tree.to_sexpr_string();
        let again = Sexpr::parse_str(&written, "proptest").unwrap();
        prop_assert_eq!(tree, again);
    }

    /// Bare symbols restricted to the chars the lexer would actually emit as
    /// one symbol token round-trip unquoted.
    #[test]
    fn plain_symbol_tree_round_trips(s in "[A-Za-z0-9_.:/+*µΩ-]{1,40}") {
        prop_assume!(!is_number_shaped(&s));
        let tree = Sexpr::List(vec![Sexpr::symbol(s)]);
        let written = tree.to_sexpr_string();
        let again = Sexpr::parse_str(&written, "proptest").unwrap();
        prop_assert_eq!(tree, again);
    }
}

/// A number-shaped symbol comes back as Token::Number, which still maps to
/// Sexpr::Symbol — but this helper keeps the generator honest about what it
/// claims to test (pure symbols).
fn is_number_shaped(s: &str) -> bool {
    let mut lexer = DsnLexer::from_str(s, "t");
    matches!(lexer.next_tok(), Ok(Token::Number))
}
