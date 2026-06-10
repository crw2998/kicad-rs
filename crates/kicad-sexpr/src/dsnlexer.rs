//! Port of KiCad's `DSNLEXER` (`common/dsnlexer.cpp`, `include/dsnlexer.h`)
//! together with the `STRING_LINE_READER` line-reading semantics from
//! `common/richio.cpp`.
//!
//! The lexer is a pull-style tokenizer over a byte buffer.  It reads the
//! input one line at a time (mirroring `LINE_READER`), tracks line numbers
//! and byte offsets for KiCad-style error messages, decodes the KiCad
//! quoted-string escape rules and supports caller-provided keyword tables
//! through the [`Keyword`] trait.
//!
//! Deliberately omitted from the port: specctra mode (`SetSpecctraMode`,
//! `DSN_DASH`, `DSN_STRING_QUOTE`, `DSN_QUOTE_DEF`, configurable string
//! delimiters), the reader stack (`PushReader`/`PopReader`) and
//! `SyncLineReaderWith` — none are needed for KiCad-format files.
//! See COVERAGE.md.

use crate::ki_exception::{Error, ParseError};
use crate::richio::LINE_READER_LINE_DEFAULT_MAX;

/// A caller-provided keyword table, the analogue of the `KEYWORD` /
/// `KEYWORD_MAP` tables passed to `DSNLEXER`.  Implement this on an enum of
/// document keywords; bare tokens matching `from_token` are returned as
/// [`Token::Keyword`] instead of [`Token::Symbol`].
pub trait Keyword: Copy + Eq + std::fmt::Debug {
    /// `DSNLEXER::findToken()`: look the bare token up in the keyword table.
    fn from_token(tok: &str) -> Option<Self>;

    /// `DSNLEXER::GetTokenText()` for keywords: the canonical keyword text.
    fn name(&self) -> &'static str;
}

/// An empty keyword table (the `empty_keywords` constructor of `DSNLEXER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoKeyword {}

impl Keyword for NoKeyword {
    fn from_token(_tok: &str) -> Option<Self> {
        None
    }

    fn name(&self) -> &'static str {
        match *self {}
    }
}

/// Token kinds, mirroring `DSN_SYNTAX_T`.  Keyword hits (non-negative token
/// codes in C++) are folded into [`Token::Keyword`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token<K = NoKeyword> {
    /// `DSN_NONE`: no token has been read yet.
    None,
    /// `DSN_BAR`: `|` (only when [`DsnLexer::set_knows_bar`] is enabled).
    Bar,
    /// `DSN_COMMENT`: a whole `#` comment line (only when
    /// [`DsnLexer::set_comments_are_tokens`] is enabled).
    Comment,
    /// `DSN_SYMBOL`: a bare token that is neither a number nor a keyword.
    Symbol,
    /// `DSN_NUMBER`: a bare token shaped like a number.
    Number,
    /// `DSN_RIGHT`: `)`.
    Right,
    /// `DSN_LEFT`: `(`.
    Left,
    /// `DSN_STRING`: a quoted string, stripped of the quotes and unescaped.
    String,
    /// `DSN_EOF`: end of input.
    Eof,
    /// A keyword-table hit (token code `>= 0` in C++).
    Keyword(K),
}

impl<K: Keyword> Token<K> {
    /// Port of `DSNLEXER::Syntax()` (plus keyword names via the table),
    /// i.e. `GetTokenText()`.
    pub fn text(&self) -> &'static str {
        match self {
            Token::None => "NONE",
            Token::Bar => "|",
            Token::Comment => "comment", // no Syntax() entry in C++; never printed there
            Token::Symbol => "symbol",
            Token::Number => "number",
            Token::Right => ")",
            Token::Left => "(",
            Token::String => "quoted string",
            Token::Eof => "end of input",
            Token::Keyword(k) => k.name(),
        }
    }

    /// Port of `DSNLEXER::GetTokenString()`: the token text wrapped in `'`.
    pub fn quoted_text(&self) -> String {
        format!("'{}'", self.text())
    }

    /// Port of the static `DSNLEXER::IsSymbol()`: a `SYMBOL`, a quoted
    /// `STRING`, or a coincidental keyword match may all be used as a symbol.
    pub fn is_symbol(&self) -> bool {
        matches!(self, Token::Symbol | Token::String | Token::Keyword(_))
    }

    /// Port of `DSNLEXER::IsNumber()`.
    pub fn is_number(&self) -> bool {
        matches!(self, Token::Number)
    }
}

/// Whitespace by KiCad's definition (a subset of ASCII; bytes with the MSB
/// set are likely part of a multibyte UTF-8 character).  `'\0'` is included
/// because PCAD s-expression files contain it.
fn is_space(cc: u8) -> bool {
    matches!(cc, b' ' | b'\n' | b'\r' | b'\t' | b'\0')
}

/// Port of the static `isNumber()`: integer, fixed point, or float with
/// exponent; the whole token must match.
fn is_number_token(tok: &[u8]) -> bool {
    let mut cp = 0;
    let limit = tok.len();
    let mut saw_number = false;

    if cp < limit && (tok[cp] == b'-' || tok[cp] == b'+') {
        cp += 1;
    }

    while cp < limit && tok[cp].is_ascii_digit() {
        cp += 1;
        saw_number = true;
    }

    if cp < limit && tok[cp] == b'.' {
        cp += 1;

        while cp < limit && tok[cp].is_ascii_digit() {
            cp += 1;
            saw_number = true;
        }
    }

    if saw_number && cp < limit && (tok[cp] == b'E' || tok[cp] == b'e') {
        cp += 1;

        saw_number = false; // exponent mandates at least one digit thereafter.

        if cp < limit && (tok[cp] == b'-' || tok[cp] == b'+') {
            cp += 1;
        }

        while cp < limit && tok[cp].is_ascii_digit() {
            cp += 1;
            saw_number = true;
        }
    }

    saw_number && cp == limit
}

/// Pull-style DSN tokenizer over an in-memory byte buffer.
///
/// Equivalent to `DSNLEXER` over a `STRING_LINE_READER`.  Construct with
/// [`DsnLexer::new`] (raw bytes) or [`DsnLexer::from_str`].
pub struct DsnLexer<'a, K: Keyword = NoKeyword> {
    input: &'a [u8],

    // STRING_LINE_READER state.
    ndx: usize,      // read position for the next ReadLine()
    line_num: u32,   // 1-based; incremented even on EOF reads (KiCad parity)
    line_start: usize,
    line_end: usize, // "limit"

    // DSNLEXER state.
    next: usize,       // "next": first byte after the current token
    cur_offset: isize, // "curOffset": 0-based start of the current token in the line
    cur_text: String,
    cur_tok: Token<K>,
    prev_tok: Token<K>,

    source: String,
    knows_bar: bool,
    comments_are_tokens: bool,
    string_delimiter: u8,
}

impl<'a> DsnLexer<'a, NoKeyword> {
    /// The keyword-less constructor (`DSNLEXER( const std::string&, … )`).
    pub fn new(input: &'a [u8], source: impl Into<String>) -> Self {
        Self::with_keywords(input, source)
    }

    /// Convenience constructor over a `&str`.
    pub fn from_str(input: &'a str, source: impl Into<String>) -> Self {
        Self::new(input.as_bytes(), source)
    }
}

impl<'a, K: Keyword> DsnLexer<'a, K> {
    /// Constructor with a keyword table chosen via the type parameter.
    pub fn with_keywords(input: &'a [u8], source: impl Into<String>) -> Self {
        DsnLexer {
            input,
            ndx: 0,
            line_num: 0,
            line_start: 0,
            line_end: 0,
            next: 0,
            cur_offset: 0,
            cur_text: String::new(),
            cur_tok: Token::None,
            prev_tok: Token::None,
            source: source.into(),
            // DSNLEXER::init(): SetKnowsBar( true ) -- default since version 20240706
            knows_bar: true,
            comments_are_tokens: false,
            string_delimiter: b'"',
        }
    }

    /// Port of `SetKnowsBar()`; returns the previous setting.
    pub fn set_knows_bar(&mut self, knows_bar: bool) -> bool {
        std::mem::replace(&mut self.knows_bar, knows_bar)
    }

    /// Port of `SetCommentsAreTokens()`; returns the previous setting.
    pub fn set_comments_are_tokens(&mut self, value: bool) -> bool {
        std::mem::replace(&mut self.comments_are_tokens, value)
    }

    /// Port of `CurTok()`.
    pub fn cur_tok(&self) -> Token<K> {
        self.cur_tok
    }

    /// Port of `PrevTok()`.
    pub fn prev_tok(&self) -> Token<K> {
        self.prev_tok
    }

    /// Port of `CurText()` / `CurStr()`: the current token text.
    pub fn curr_text(&self) -> &str {
        &self.cur_text
    }

    /// Port of `CurSource()`.
    pub fn cur_source(&self) -> &str {
        &self.source
    }

    /// Port of `CurLineNumber()` (1-based).
    pub fn cur_line_number(&self) -> u32 {
        self.line_num
    }

    /// Port of `CurLine()`: the current line of input (lossily decoded).
    pub fn cur_line(&self) -> String {
        String::from_utf8_lossy(&self.input[self.line_start..self.line_end]).into_owned()
    }

    /// Port of `CurOffset()`: 1-based byte offset of the current token
    /// within the current line.
    pub fn cur_offset(&self) -> isize {
        self.cur_offset + 1
    }

    /// `STRING_LINE_READER::ReadLine()`: returns the new line length
    /// (0 at EOF); the line includes its terminating `\n` if present.
    fn read_line(&mut self) -> Result<usize, Error> {
        let new_length = match self.input[self.ndx..].iter().position(|&b| b == b'\n') {
            Some(pos) => pos + 1, // include the newline
            None => self.input.len() - self.ndx,
        };

        if new_length >= LINE_READER_LINE_DEFAULT_MAX {
            return Err(Error::Io("Line length exceeded".to_string()));
        }

        self.line_start = self.ndx;
        self.line_end = self.ndx + new_length;
        self.ndx += new_length;

        // this gets incremented even if no bytes were read (KiCad parity:
        // leads to better error reporting on end of file).
        self.line_num += 1;

        Ok(new_length)
    }

    fn is_sep(&self, cc: u8) -> bool {
        is_space(cc) || cc == b'(' || cc == b')' || (self.knows_bar && cc == b'|')
    }

    /// Builds a `ParseError` at an explicit byte index (the
    /// `THROW_PARSE_ERROR` macro analogue).
    fn parse_error_at(&self, problem: impl Into<String>, byte_index: isize) -> Error {
        Error::Parse(ParseError {
            problem: problem.into(),
            source: self.source.clone(),
            input_line: self.cur_line(),
            line_number: self.line_num,
            byte_index,
        })
    }

    /// Builds a `ParseError` at the current token (`CurOffset()`).
    pub fn parse_error(&self, problem: impl Into<String>) -> Error {
        self.parse_error_at(problem, self.cur_offset())
    }

    /// Port of `Expecting( int aTok )`: `"Expecting '<tok>'"`.
    pub fn expecting_tok(&self, tok: Token<K>) -> Error {
        self.parse_error(format!("Expecting {}", tok.quoted_text()))
    }

    /// Port of `Expecting( const char* )`: `"Expecting <text>. Got '<cur>'"`.
    pub fn expecting(&self, text: &str) -> Error {
        self.parse_error(format!(
            "Expecting {}. Got {}",
            text,
            self.cur_tok.quoted_text()
        ))
    }

    /// Port of `Unexpected( int aTok )`: `"Unexpected '<tok>'"`.
    pub fn unexpected_tok(&self, tok: Token<K>) -> Error {
        self.parse_error(format!("Unexpected {}", tok.quoted_text()))
    }

    /// Port of `Unexpected( const char* )`: `"Unexpected <text>"`.
    pub fn unexpected(&self, text: &str) -> Error {
        self.parse_error(format!("Unexpected {text}"))
    }

    /// Port of `Duplicate( int aTok )`.
    pub fn duplicate(&self, tok: Token<K>) -> Error {
        self.parse_error(format!("{} is a duplicate", tok.quoted_text()))
    }

    /// Port of `NeedLEFT()`.
    pub fn need_left(&mut self) -> Result<(), Error> {
        let tok = self.next_tok()?;
        if tok != Token::Left {
            return Err(self.expecting_tok(Token::Left));
        }
        Ok(())
    }

    /// Port of `NeedRIGHT()`.
    pub fn need_right(&mut self) -> Result<(), Error> {
        let tok = self.next_tok()?;
        if tok != Token::Right {
            return Err(self.expecting_tok(Token::Right));
        }
        Ok(())
    }

    /// Port of `NeedBAR()`.
    pub fn need_bar(&mut self) -> Result<(), Error> {
        let tok = self.next_tok()?;
        if tok != Token::Bar {
            return Err(self.expecting_tok(Token::Bar));
        }
        Ok(())
    }

    /// Port of `NeedSYMBOL()`.
    pub fn need_symbol(&mut self) -> Result<Token<K>, Error> {
        let tok = self.next_tok()?;
        if !tok.is_symbol() {
            return Err(self.expecting_tok(Token::Symbol));
        }
        Ok(tok)
    }

    /// Port of `NeedSYMBOLorNUMBER()`.
    pub fn need_symbol_or_number(&mut self) -> Result<Token<K>, Error> {
        let tok = self.next_tok()?;
        if !tok.is_symbol() && !tok.is_number() {
            return Err(self.expecting("a symbol or number"));
        }
        Ok(tok)
    }

    /// Port of `NeedNUMBER( const char* aExpectation )`.
    pub fn need_number(&mut self, expectation: &str) -> Result<Token<K>, Error> {
        let tok = self.next_tok()?;
        if !tok.is_number() {
            return Err(self.parse_error(format!("need a number for '{expectation}'")));
        }
        Ok(tok)
    }

    /// Port of `DSNLEXER::parseDouble()`.
    ///
    /// NOTE(kicad parity): the C++ uses `fast_float::from_chars` with
    /// `skip_white_space | general`, which parses the longest valid prefix,
    /// does *not* accept a leading `'+'`, and fails only when no digits can
    /// be consumed at all.  We replicate that prefix behaviour.
    pub fn parse_double(&self) -> Result<f64, Error> {
        let s = self.cur_text.as_bytes();
        let mut i = 0;

        // skip_white_space
        while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            i += 1;
        }

        let start = i;
        if i < s.len() && s[i] == b'-' {
            i += 1;
        }

        let mut digits = 0;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
        if i < s.len() && s[i] == b'.' {
            i += 1;
            while i < s.len() && s[i].is_ascii_digit() {
                i += 1;
                digits += 1;
            }
        }
        if digits == 0 {
            return Err(self.parse_error("Invalid floating point number"));
        }
        // Optional exponent; only consumed if it has at least one digit.
        if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
            let mut j = i + 1;
            if j < s.len() && (s[j] == b'-' || s[j] == b'+') {
                j += 1;
            }
            let exp_digits_start = j;
            while j < s.len() && s[j].is_ascii_digit() {
                j += 1;
            }
            if j > exp_digits_start {
                i = j;
            }
        }

        std::str::from_utf8(&s[start..i])
            .ok()
            .and_then(|t| t.parse::<f64>().ok())
            .ok_or_else(|| self.parse_error("Invalid floating point number"))
    }

    /// Port of `DSNLEXER::NextTok()`: returns the next token, or
    /// [`Token::Eof`] at end of input.
    pub fn next_tok(&mut self) -> Result<Token<K>, Error> {
        let input = self.input;
        let mut cur = self.next;
        let mut head = cur;

        self.prev_tok = self.cur_tok;

        'exit: {
            if self.cur_tok == Token::Eof {
                break 'exit;
            }

            // Whitespace / line-reading preamble; `need_read` models the
            // `goto L_read` paths of the C++.
            let mut need_read = cur >= self.line_end;
            loop {
                if need_read {
                    // blank lines are returned as "\n" (len 1); EOF has len 0.
                    let len = self.read_line()?;

                    if len == 0 {
                        cur = self.line_start;
                        self.cur_tok = Token::Eof;
                        break 'exit;
                    }

                    cur = self.line_start;

                    // skip leading whitespace
                    while cur < self.line_end && is_space(input[cur]) {
                        cur += 1;
                    }

                    // If the first non-blank character is #, this line is a
                    // comment.  Comments cannot follow any other token on the
                    // same line.
                    if cur < self.line_end && input[cur] == b'#' {
                        if self.comments_are_tokens {
                            // Grab the entire current line, excluding end of
                            // line char(s), as the current token.
                            let mut limit = self.line_end;
                            while limit > self.line_start
                                && (input[limit - 1] == b'\n' || input[limit - 1] == b'\r')
                            {
                                limit -= 1;
                            }

                            self.cur_text = String::from_utf8_lossy(
                                &input[self.line_start..limit],
                            )
                            .into_owned();

                            cur = self.line_start; // ensure a good curOffset below
                            self.cur_tok = Token::Comment;
                            head = limit; // do a readLine() on next call in here.
                            self.line_end = limit;
                            break 'exit;
                        } else {
                            continue; // goto L_read
                        }
                    }
                } else {
                    // skip leading whitespace
                    while cur < self.line_end && is_space(input[cur]) {
                        cur += 1;
                    }
                }

                if cur >= self.line_end {
                    need_read = true; // goto L_read
                    continue;
                }

                break;
            }

            let c = input[cur];

            if c == b'(' {
                self.cur_text.clear();
                self.cur_text.push('(');
                self.cur_tok = Token::Left;
                head = cur + 1;
                break 'exit;
            }

            if c == b')' {
                self.cur_text.clear();
                self.cur_text.push(')');
                self.cur_tok = Token::Right;
                head = cur + 1;
                break 'exit;
            }

            if self.knows_bar && c == b'|' {
                self.cur_text.clear();
                self.cur_text.push('|');
                self.cur_tok = Token::Bar;
                head = cur + 1;
                break 'exit;
            }

            // Non-specctraMode quoted string: understands and deciphers
            // escaped \, \r, \n, and \"; strips the surrounding quotes.
            if c == self.string_delimiter {
                // Collected as bytes: escape sequences may produce arbitrary
                // bytes; converted (lossily) to a String at token end.
                let mut text: Vec<u8> = Vec::new();

                cur += 1; // skip over the leading delimiter, always " here

                head = cur;

                while head < self.line_end {
                    let hc = input[head];

                    // ESCAPE SEQUENCES:
                    if hc == b'\\' {
                        head += 1;
                        if head >= self.line_end {
                            break; // unterminated, error below
                        }

                        let esc = input[head];
                        head += 1;

                        let decoded: u8 = match esc {
                            b'"' | b'\\' => esc,
                            b'a' => 0x07,
                            b'b' => 0x08,
                            b'f' => 0x0c,
                            b'n' => b'\n',
                            b'r' => b'\r',
                            b't' => 0x09,
                            b'v' => 0x0b,

                            // 1 or 2 byte hex escape sequence
                            b'x' => {
                                let mut i = 0;
                                let mut val: u32 = 0;
                                while i < 2 && head + i < self.line_end {
                                    let d = input[head + i];
                                    if !d.is_ascii_hexdigit() {
                                        break;
                                    }
                                    val = val * 16 + (d as char).to_digit(16).unwrap_or(0);
                                    i += 1;
                                }

                                if i > 0 {
                                    head += i;
                                    (val & 0xff) as u8 // (char) strtoul(..., 16)
                                } else {
                                    b'x' // a goofed hex escape sequence
                                }
                            }

                            // 1-3 byte octal escape sequence
                            _ => {
                                head -= 1; // back to the escape character

                                let mut i = 0;
                                let mut val: u32 = 0;
                                while i < 3 && head + i < self.line_end {
                                    let d = input[head + i];
                                    if !(b'0'..=b'7').contains(&d) {
                                        break;
                                    }
                                    val = val * 8 + (d - b'0') as u32;
                                    i += 1;
                                }

                                if i > 0 {
                                    head += i;
                                    (val & 0xff) as u8 // (char) strtoul(..., 8)
                                } else {
                                    b'\\' // a goofed octal escape sequence
                                }
                            }
                        };

                        text.push(decoded);
                    } else if hc == b'"' {
                        // end of the DSN_STRING
                        self.cur_tok = Token::String;
                        head += 1; // omit this trailing double quote
                        self.cur_text = String::from_utf8_lossy(&text).into_owned();
                        break 'exit;
                    } else {
                        text.push(hc);
                        head += 1;
                    }
                }

                // L_unterminated; the C++ passes the raw byte index
                // `cur - start + curText.length()` (not CurOffset()).
                return Err(self.parse_error_at(
                    "Unterminated delimited string",
                    cur as isize - self.line_start as isize + text.len() as isize,
                ));
            }

            // non-quoted token, read it into curText.
            head = cur;
            while head < self.line_end && !self.is_sep(input[head]) {
                head += 1;
            }

            let token_bytes = &input[cur..head];
            self.cur_text = String::from_utf8_lossy(token_bytes).into_owned();

            if is_number_token(token_bytes) {
                self.cur_tok = Token::Number;
                break 'exit;
            }

            self.cur_tok = match K::from_token(&self.cur_text) {
                Some(k) => Token::Keyword(k),
                None => Token::Symbol, // not a keyword, some arbitrary symbol.
            };
        } // 'exit: single point of exit

        self.cur_offset = cur as isize - self.line_start as isize;
        self.next = head;

        Ok(self.cur_tok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(input: &str) -> Vec<(Token, String)> {
        let mut lexer = DsnLexer::from_str(input, "test");
        let mut out = Vec::new();
        loop {
            let tok = lexer.next_tok().expect("lex error");
            if tok == Token::Eof {
                return out;
            }
            out.push((tok, lexer.curr_text().to_string()));
        }
    }

    #[test]
    fn basic_tokens() {
        let toks = collect("(module \"My Mod\" -1.5 +2 1e-3 raw)");
        assert_eq!(
            toks,
            vec![
                (Token::Left, "(".into()),
                (Token::Symbol, "module".into()),
                (Token::String, "My Mod".into()),
                (Token::Number, "-1.5".into()),
                (Token::Number, "+2".into()),
                (Token::Number, "1e-3".into()),
                (Token::Symbol, "raw".into()),
                (Token::Right, ")".into()),
            ]
        );
    }

    #[test]
    fn numbers_vs_symbols() {
        assert!(is_number_token(b"0"));
        assert!(is_number_token(b"-1"));
        assert!(is_number_token(b"+1"));
        assert!(is_number_token(b".5"));
        assert!(is_number_token(b"1."));
        assert!(is_number_token(b"1.5e10"));
        assert!(is_number_token(b"1.5E-10"));
        assert!(!is_number_token(b""));
        assert!(!is_number_token(b"-"));
        assert!(!is_number_token(b"1e")); // exponent mandates a digit
        assert!(!is_number_token(b"1.5.6"));
        assert!(!is_number_token(b"abc"));
        assert!(!is_number_token(b"1x"));
    }

    #[test]
    fn escape_sequences() {
        let toks = collect(r#"("a\"b" "c\\d" "e\nf" "g\th" "\x41B" "\101" "\x" "\8")"#);
        let texts: Vec<&str> = toks
            .iter()
            .filter(|(t, _)| *t == Token::String)
            .map(|(_, s)| s.as_str())
            .collect();
        assert_eq!(
            texts,
            vec![
                "a\"b",
                "c\\d",
                "e\nf",
                "g\th",
                "AB",      // \x41 hex escape
                "A",       // \101 octal escape
                "x",       // goofed hex escape -> literal 'x'
                "\\8",     // goofed octal escape -> literal '\' then '8'
            ]
        );
    }

    #[test]
    fn unterminated_string_error() {
        let mut lexer = DsnLexer::from_str("(\"abc", "clipboard");
        assert_eq!(lexer.next_tok().unwrap(), Token::Left);
        let err = lexer.next_tok().unwrap_err();
        match err {
            Error::Parse(pe) => {
                assert_eq!(pe.problem, "Unterminated delimited string");
                assert_eq!(pe.line_number, 1);
                // cur - start + curText.length() = 2 + 3
                assert_eq!(pe.byte_index, 5);
                assert_eq!(
                    pe.to_string(),
                    "Unterminated delimited string in 'clipboard', line 1, offset 5."
                );
            }
            other => panic!("expected parse error, got {other:?}"),
        }
    }

    #[test]
    fn line_and_offset_tracking() {
        let mut lexer = DsnLexer::from_str("(a\n  (b c))", "f.kicad_pcb");
        assert_eq!(lexer.next_tok().unwrap(), Token::Left);
        assert_eq!(lexer.cur_line_number(), 1);
        assert_eq!(lexer.cur_offset(), 1);
        assert_eq!(lexer.next_tok().unwrap(), Token::Symbol);
        assert_eq!(lexer.cur_offset(), 2);
        assert_eq!(lexer.next_tok().unwrap(), Token::Left);
        assert_eq!(lexer.cur_line_number(), 2);
        assert_eq!(lexer.cur_offset(), 3);
        assert_eq!(lexer.cur_line(), "  (b c))");
        assert_eq!(lexer.next_tok().unwrap(), Token::Symbol);
        assert_eq!(lexer.curr_text(), "b");
        assert_eq!(lexer.cur_offset(), 4);
    }

    #[test]
    fn comments_skipped_by_default() {
        let toks = collect("# leading comment\n(a)\n# trailing comment\n");
        assert_eq!(toks.len(), 3);
        assert_eq!(toks[1], (Token::Symbol, "a".into()));
    }

    #[test]
    fn comments_as_tokens() {
        let mut lexer = DsnLexer::from_str("  # full line\n(a)", "t");
        lexer.set_comments_are_tokens(true);
        assert_eq!(lexer.next_tok().unwrap(), Token::Comment);
        // The '#' character may not be at offset zero: whole line, EOL stripped.
        assert_eq!(lexer.curr_text(), "  # full line");
        assert_eq!(lexer.next_tok().unwrap(), Token::Left);
    }

    #[test]
    fn bar_token_toggle() {
        let toks = collect("(data |QktS| )");
        assert_eq!(toks[2].0, Token::Bar);
        assert_eq!(toks[3], (Token::Symbol, "QktS".into()));
        assert_eq!(toks[4].0, Token::Bar);

        let mut lexer = DsnLexer::from_str("(a|b)", "t");
        lexer.set_knows_bar(false);
        assert_eq!(lexer.next_tok().unwrap(), Token::Left);
        assert_eq!(lexer.next_tok().unwrap(), Token::Symbol);
        assert_eq!(lexer.curr_text(), "a|b");
    }

    #[test]
    fn keyword_table() {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Kw {
            Module,
            Layer,
        }
        impl Keyword for Kw {
            fn from_token(tok: &str) -> Option<Self> {
                match tok {
                    "module" => Some(Kw::Module),
                    "layer" => Some(Kw::Layer),
                    _ => None,
                }
            }
            fn name(&self) -> &'static str {
                match self {
                    Kw::Module => "module",
                    Kw::Layer => "layer",
                }
            }
        }

        let mut lexer: DsnLexer<Kw> = DsnLexer::with_keywords(b"(module foo (layer))", "t");
        assert_eq!(lexer.next_tok().unwrap(), Token::Left);
        assert_eq!(lexer.next_tok().unwrap(), Token::Keyword(Kw::Module));
        assert!(lexer.cur_tok().is_symbol()); // coincidental keyword is a symbol
        assert_eq!(lexer.next_tok().unwrap(), Token::Symbol);
        assert_eq!(lexer.curr_text(), "foo");
        assert_eq!(lexer.next_tok().unwrap(), Token::Left);
        assert_eq!(lexer.next_tok().unwrap(), Token::Keyword(Kw::Layer));
        assert_eq!(lexer.next_tok().unwrap(), Token::Right);
        assert_eq!(lexer.next_tok().unwrap(), Token::Right);
        assert_eq!(lexer.next_tok().unwrap(), Token::Eof);
    }

    #[test]
    fn need_helpers_and_messages() {
        let mut lexer = DsnLexer::from_str("(a 1)", "src");
        lexer.need_left().unwrap();
        lexer.need_symbol().unwrap();
        let err = lexer.need_right().unwrap_err();
        assert_eq!(err.to_string(), "Expecting ')' in 'src', line 1, offset 4.");

        let mut lexer = DsnLexer::from_str("(", "src");
        lexer.need_left().unwrap();
        let err = lexer.need_number("zone priority").unwrap_err();
        // Line 2: the line counter advances even on the EOF read (KiCad parity).
        assert_eq!(
            err.to_string(),
            "need a number for 'zone priority' in 'src', line 2, offset 1."
        );
    }

    #[test]
    fn parse_double_prefix_semantics() {
        let mut lexer = DsnLexer::from_str("1.5 -2e3 +7 nope", "t");
        lexer.next_tok().unwrap();
        assert_eq!(lexer.parse_double().unwrap(), 1.5);
        lexer.next_tok().unwrap();
        assert_eq!(lexer.parse_double().unwrap(), -2000.0);
        lexer.next_tok().unwrap();
        // NOTE(kicad parity): fast_float rejects a leading '+'.
        assert!(lexer.parse_double().is_err());
        lexer.next_tok().unwrap();
        assert!(lexer.parse_double().is_err());
    }

    #[test]
    fn eof_is_sticky() {
        let mut lexer = DsnLexer::from_str("a", "t");
        assert_eq!(lexer.next_tok().unwrap(), Token::Symbol);
        assert_eq!(lexer.next_tok().unwrap(), Token::Eof);
        assert_eq!(lexer.next_tok().unwrap(), Token::Eof);
        assert_eq!(lexer.next_tok().unwrap(), Token::Eof);
    }

    #[test]
    fn nul_bytes_are_whitespace() {
        // PCAD s-expression files contain '\0'.
        let toks = collect("(a\0b)");
        assert_eq!(toks.len(), 4);
        assert_eq!(toks[1], (Token::Symbol, "a".into()));
        assert_eq!(toks[2], (Token::Symbol, "b".into()));
    }
}
