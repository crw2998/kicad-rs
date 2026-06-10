//! Port of the output side of `common/richio.cpp` / `include/richio.h`:
//! `OUTPUTFORMATTER` (quoting decisions, escaping, nest-level printing) and
//! `STRING_FORMATTER`.
//!
//! The input side (`LINE_READER` family) is folded into the lexer
//! (`dsnlexer.rs`), which mirrors `STRING_LINE_READER` semantics: lines are
//! delivered one at a time, newline included, line numbers starting at 1.

/// `LINE_READER_LINE_DEFAULT_MAX` from `include/richio.h`.
pub const LINE_READER_LINE_DEFAULT_MAX: usize = 16_000_000;

/// Port of the static `OUTPUTFORMATTER::GetQuoteChar( wrapee, quote_char )`.
///
/// Returns `quote_char` if the caller must wrap `wrapee` in quotes to keep a
/// lexer happy, otherwise `""`.
pub fn get_quote_char(wrapee: &str, quote_char: &'static str) -> &'static str {
    let bytes = wrapee.as_bytes();

    // Include '#' so a symbol is not confused with a comment.  We intend
    // to wrap any symbol starting with a '#'.
    if bytes.first() == Some(&b'#') {
        return quote_char;
    }

    if bytes.is_empty() {
        return quote_char;
    }

    for (i, &c) in bytes.iter().enumerate() {
        // "\t ()" + "%" (per Alfons of freerouting.net) + "{}" (guessed problems).
        if matches!(c, b'\t' | b' ' | b'(' | b')' | b'%' | b'{' | b'}') {
            return quote_char;
        }

        if i != 0 && c == b'-' {
            return quote_char;
        }
    }

    "" // caller does not need to wrap, can use an unwrapped string.
}

/// Port of `OUTPUTFORMATTER::Quotes()`: wraps in `"` and escapes
/// `\n`, `\r`, `\\` and `"`.
pub fn quotes(wrapee: &str) -> String {
    let mut ret = String::with_capacity(wrapee.len() * 2 + 2);

    ret.push('"');

    for c in wrapee.chars() {
        match c {
            '\n' => ret.push_str("\\n"),
            '\r' => ret.push_str("\\r"),
            '\\' => ret.push_str("\\\\"),
            '"' => ret.push_str("\\\""),
            _ => ret.push(c),
        }
    }

    ret.push('"');

    ret
}

/// How many spaces per nest level (`NESTWIDTH` in `OUTPUTFORMATTER::Print`).
pub const NESTWIDTH: usize = 2;

/// Port of the `OUTPUTFORMATTER` interface.  `Print( nestLevel, fmt, ... )`
/// becomes [`OutputFormatter::print`] taking pre-formatted text (use
/// `format!` at the call site); `GetQuoteChar` / `Quotes` keep their roles.
pub trait OutputFormatter {
    /// The low-level `write()` primitive of the formatter.
    fn write_str(&mut self, s: &str);

    /// The configured quote character (constructor argument in C++,
    /// always `"` for KiCad files).
    fn quote_char(&self) -> &'static str {
        "\""
    }

    /// Port of `OUTPUTFORMATTER::Print( int nestLevel, const char* fmt, ... )`:
    /// writes `NESTWIDTH` spaces per nest level, then the text.
    fn print(&mut self, nest_level: usize, s: &str) {
        for _ in 0..nest_level {
            self.write_str("  ");
        }
        self.write_str(s);
    }

    /// Port of the virtual `OUTPUTFORMATTER::GetQuoteChar( wrapee )`.
    fn get_quote_char(&self, wrapee: &str) -> &'static str {
        get_quote_char(wrapee, self.quote_char())
    }

    /// Port of `OUTPUTFORMATTER::Quotes()` (and `Quotew()`, which is the
    /// same thing once everything is UTF-8).
    fn quotes(&self, wrapee: &str) -> String {
        quotes(wrapee)
    }
}

/// Port of `STRING_FORMATTER`: an `OUTPUTFORMATTER` that appends to a string.
#[derive(Debug, Default, Clone)]
pub struct StringFormatter {
    string: String,
}

impl StringFormatter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Port of `GetString()`.
    pub fn get_string(&self) -> &str {
        &self.string
    }

    /// Consumes the formatter, returning the accumulated output.
    pub fn into_string(self) -> String {
        self.string
    }

    /// Port of `Clear()`.
    pub fn clear(&mut self) {
        self.string.clear();
    }

    /// Port of `StripUseless()`: removes all whitespace, `(`, `)` and `"`
    /// (used by callers to compare s-expressions loosely).
    pub fn strip_useless(&mut self) {
        // C isspace(): space, \t, \n, \v, \f, \r.
        self.string.retain(|c| {
            !matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r' | '(' | ')' | '"')
        });
    }
}

impl OutputFormatter for StringFormatter {
    fn write_str(&mut self, s: &str) {
        self.string.push_str(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_char_decisions() {
        assert_eq!(get_quote_char("plain", "\""), "");
        assert_eq!(get_quote_char("", "\""), "\"");
        assert_eq!(get_quote_char("#leading", "\""), "\"");
        assert_eq!(get_quote_char("has space", "\""), "\"");
        assert_eq!(get_quote_char("has(paren", "\""), "\"");
        assert_eq!(get_quote_char("has)paren", "\""), "\"");
        assert_eq!(get_quote_char("has\ttab", "\""), "\"");
        assert_eq!(get_quote_char("100%", "\""), "\"");
        assert_eq!(get_quote_char("br{ce", "\""), "\"");
        assert_eq!(get_quote_char("br}ce", "\""), "\"");
        // '-' quotes only when not the first character (specctra pin refs).
        assert_eq!(get_quote_char("-5", "\""), "");
        assert_eq!(get_quote_char("U2-14", "\""), "\"");
    }

    #[test]
    fn quotes_escaping() {
        assert_eq!(quotes("a"), "\"a\"");
        assert_eq!(quotes("a\"b"), "\"a\\\"b\"");
        assert_eq!(quotes("a\\b"), "\"a\\\\b\"");
        assert_eq!(quotes("a\nb"), "\"a\\nb\"");
        assert_eq!(quotes("a\rb"), "\"a\\rb\"");
    }

    #[test]
    fn print_indents_two_spaces_per_level() {
        let mut f = StringFormatter::new();
        f.print(0, "(kicad_pcb\n");
        f.print(2, "(layer F.Cu)\n");
        assert_eq!(f.get_string(), "(kicad_pcb\n    (layer F.Cu)\n");
    }

    #[test]
    fn strip_useless_removes_structure() {
        let mut f = StringFormatter::new();
        f.write_str("(a \"b\")\n");
        f.strip_useless();
        assert_eq!(f.get_string(), "ab");
    }
}
