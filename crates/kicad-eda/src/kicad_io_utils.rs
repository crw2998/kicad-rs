//! Port of `common/io/kicad/kicad_io_utils.cpp` (`KICAD_FORMAT`):
//! `Prettify()` (the formatter run by `PRETTIFIED_FILE_OUTPUTFORMATTER` on
//! `Finish()`), `FormatStreamData()` (base64 `(data ...)` blocks) and the
//! small `FormatBool` / `FormatOptBool` / `FormatUuid` helpers shared by the
//! s-expression writers. Moved here from kicad-wks so board/schematic
//! writers can share it.

use base64::Engine as _;
use kicad_core::kiid::Kiid;
use kicad_sexpr::OutputFormatter;

/// `KICAD_FORMAT::FormatBool( OUTPUTFORMATTER*, const wxString&, bool )`
/// (`kicad_io_utils.cpp:35`).
pub fn format_bool(out: &mut dyn OutputFormatter, key: &str, value: bool) {
    out.write_str(&format!("({} {})", key, if value { "yes" } else { "no" }));
}

/// `KICAD_FORMAT::FormatOptBool` (`kicad_io_utils.cpp:40`).
pub fn format_opt_bool(out: &mut dyn OutputFormatter, key: &str, value: Option<bool>) {
    match value {
        Some(v) => format_bool(out, key, v),
        None => out.write_str(&format!("({key} none)")),
    }
}

/// `KICAD_FORMAT::FormatUuid( OUTPUTFORMATTER*, const KIID& )`
/// (`kicad_io_utils.cpp:49`).
pub fn format_uuid(out: &mut dyn OutputFormatter, uuid: &Kiid) {
    // Quotew() always wraps in quotes.
    let q = out.quotes(&uuid.as_string());
    out.write_str(&format!("(uuid {q})"));
}

/// `include/ctl_flags.h` control bits used by the s-expression writers.
pub mod ctl_flags {
    pub const CTL_OMIT_EXTRA: i32 = 1 << 0;
    pub const CTL_OMIT_NETS: i32 = 1 << 1;
    /// Omit pads net names (useless in library).
    pub const CTL_OMIT_PAD_NETS: i32 = 1 << 1;
    /// Omit component unique ids (useless in library).
    pub const CTL_OMIT_UUIDS: i32 = 1 << 2;
    pub const CTL_OMIT_FP_UUID: i32 = 1 << 3;
    /// Omit component sheet time stamp (useless in library).
    pub const CTL_OMIT_PATH: i32 = 1 << 4;
    /// Omit position and rotation (always saved with position 0,0 and
    /// rotation = 0 in library).
    pub const CTL_OMIT_AT: i32 = 1 << 5;
    pub const CTL_OMIT_LIBNAME: i32 = 1 << 7;
    pub const CTL_OMIT_FOOTPRINT_VERSION: i32 = 1 << 8;
    pub const CTL_OMIT_FILTERS: i32 = 1 << 9;
    pub const CTL_OMIT_INITIAL_COMMENTS: i32 = 1 << 10;
    pub const CTL_OMIT_COLOR: i32 = 1 << 11;
    pub const CTL_OMIT_HYPERLINK: i32 = 1 << 12;
}

/// `KICAD_FORMAT::FORMAT_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormatMode {
    /// `FORMAT_MODE::NORMAL`.
    #[default]
    Normal,
    /// `FORMAT_MODE::COMPACT_TEXT_PROPERTIES` (short-form `(font ...)`,
    /// `(stroke ...)`, ... lists kept on one line).
    CompactTextProperties,
    /// `FORMAT_MODE::LIBRARY_TABLE` (one `(lib ...)` row per line).
    LibraryTable,
}

/// `KICAD_FORMAT::FormatStreamData()`: writes binary data as a base64
/// `(data ...)` block, wrapped at the MIME width of 76 characters.
pub fn format_stream_data(out: &mut dyn OutputFormatter, data: &[u8]) {
    out.write_str("(data");

    let encoded = base64::engine::general_purpose::STANDARD.encode(data);

    // Apparently the MIME standard character width for base64 encoding is 76
    // (unconfirmed) so use it in a vein attempt to be standard like.
    const MIME_BASE64_LENGTH: usize = 76;

    let mut first = 0;

    while first < encoded.len() {
        let end = (first + MIME_BASE64_LENGTH).min(encoded.len());
        out.write_str("\n\"");
        out.write_str(&encoded[first..end]);
        out.write_str("\"");
        first += MIME_BASE64_LENGTH;
    }

    out.write_str(")"); // Closes data token.
}

/// `KICAD_FORMAT::Prettify()`.
///
/// Formatting rules:
/// - All extra (non-indentation) whitespace is trimmed.
/// - Indentation is one tab.
/// - Starting a new list (open paren) starts a new line with one deeper
///   indentation.
/// - Lists with no inner lists go on a single line.
/// - End of multi-line lists (close paren) goes on a single line at the same
///   indentation as its start.
pub fn prettify(a_source: &str, a_mode: FormatMode) -> String {
    // Configuration
    let quote_char = b'"';
    let indent_char = b'\t';
    let indent_size = 1usize;

    // In order to visually compress PCB files, it is helpful to special-case
    // long lists of (xy ...) lists, which we allow to exist on a single line
    // until we reach column 99.
    let xy_special_case_column_limit = 99usize;

    // If whitespace occurs inside a list after this threshold, it will be
    // converted into a newline and the indentation will be increased.  This
    // is mainly used for image and group objects, which contain potentially
    // long sets of string tokens within a single list.
    let consecutive_token_wrap_threshold = 72usize;

    let text_special_case = a_mode == FormatMode::CompactTextProperties;
    let lib_special_case = a_mode == FormatMode::LibraryTable;

    let src = a_source.as_bytes();
    let mut formatted: Vec<u8> = Vec::with_capacity(a_source.len());

    let mut list_depth = 0usize;
    let mut lib_depth = 0usize;
    let mut last_non_whitespace = 0u8;
    let mut in_quote = false;
    let mut has_inserted_space = false;
    let mut in_multi_line_list = false;
    let mut in_xy = false;
    let mut in_short_form = false;
    let mut in_lib_row = false;
    let mut short_form_depth = 0usize;
    let mut column = 0usize;
    let mut backslash_count = 0usize; // successive backslashes since any other char

    let is_whitespace = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r');

    let next_non_whitespace = |from: usize| -> u8 {
        let mut seek = from;

        while seek < src.len() && is_whitespace(src[seek]) {
            seek += 1;
        }

        if seek == src.len() {
            return 0;
        }

        src[seek]
    };

    let is_xy = |at: usize| -> bool {
        src.get(at + 1) == Some(&b'x') && src.get(at + 2) == Some(&b'y')
            && src.get(at + 3) == Some(&b' ')
    };

    let alpha_token_after = |at: usize| -> String {
        let mut seek = at + 1;
        let mut token = String::new();

        while seek < src.len() && (src[seek] as char).is_ascii_alphabetic() {
            token.push(src[seek] as char);
            seek += 1;
        }

        token
    };

    let is_short_form = |at: usize| -> bool {
        matches!(
            alpha_token_after(at).as_str(),
            "font" | "stroke" | "fill" | "teardrop" | "offset" | "rotate" | "scale"
        )
    };

    let is_lib = |at: usize| -> bool { alpha_token_after(at) == "lib" };

    let indent = |depth: usize| -> Vec<u8> { vec![indent_char; depth * indent_size] };

    let mut cursor = 0usize;

    while cursor < src.len() {
        let next = next_non_whitespace(cursor);
        let c = src[cursor];

        if is_whitespace(c) && !in_quote {
            if !has_inserted_space            // Only permit one space between chars
                && list_depth > 0             // Do not permit spaces in outer list
                && last_non_whitespace != b'(' // Remove extra space after start of list
                && next != b')'               // Remove extra space before end of list
                && next != b'('
            // Remove extra space before newline
            {
                if in_xy || column < consecutive_token_wrap_threshold {
                    // Note that we only insert spaces here, no matter what
                    // kind of whitespace is in the input.  Newlines will be
                    // inserted as needed by the logic below.
                    formatted.push(b' ');
                    column += 1;
                } else if in_short_form || in_lib_row {
                    formatted.push(b' ');
                } else {
                    formatted.push(b'\n');
                    formatted.extend_from_slice(&indent(list_depth));
                    column = list_depth * indent_size;
                    in_multi_line_list = true;
                }

                has_inserted_space = true;
            }
        } else {
            has_inserted_space = false;

            if c == b'(' && !in_quote {
                let current_is_xy = is_xy(cursor);
                let current_is_short_form = text_special_case && is_short_form(cursor);
                let current_is_lib = lib_special_case && is_lib(cursor);

                if formatted.is_empty() {
                    formatted.push(b'(');
                    column += 1;
                } else if in_xy && current_is_xy && column < xy_special_case_column_limit {
                    // List-of-points special case
                    formatted.extend_from_slice(b" (");
                    column += 2;
                } else if in_short_form || in_lib_row {
                    formatted.extend_from_slice(b" (");
                    column += 2;
                } else {
                    formatted.push(b'\n');
                    formatted.extend_from_slice(&indent(list_depth));
                    formatted.push(b'(');
                    column = list_depth * indent_size + 1;
                }

                in_xy = current_is_xy;

                if current_is_short_form {
                    in_short_form = true;
                    short_form_depth = list_depth;
                } else if current_is_lib {
                    in_lib_row = true;
                    lib_depth = list_depth;
                }

                list_depth += 1;
            } else if c == b')' && !in_quote {
                list_depth = list_depth.saturating_sub(1);

                if in_short_form {
                    formatted.push(b')');
                    column += 1;
                } else if in_lib_row && list_depth == lib_depth {
                    formatted.push(b')');
                    in_lib_row = false;
                } else if last_non_whitespace == b')' || in_multi_line_list {
                    formatted.push(b'\n');
                    formatted.extend_from_slice(&indent(list_depth));
                    formatted.push(b')');
                    column = list_depth * indent_size + 1;
                    in_multi_line_list = false;
                } else {
                    formatted.push(b')');
                    column += 1;
                }

                if short_form_depth == list_depth {
                    in_short_form = false;
                    short_form_depth = 0;
                }
            } else {
                // The output formatter escapes double-quotes (like \")
                // But a corner case is a sequence like \\"
                // therefore a '\' is attached to a '"' if a odd number of
                // '\' is detected
                if c == b'\\' {
                    backslash_count += 1;
                } else if c == quote_char && (backslash_count & 1) == 0 {
                    in_quote = !in_quote;
                }

                if c != b'\\' {
                    backslash_count = 0;
                }

                // Bytes of multi-byte UTF-8 characters pass through
                // unchanged (they are not whitespace/parens/quote).
                formatted.push(c);
                column += 1;
            }

            last_non_whitespace = c;
        }

        cursor += 1;
    }

    // newline required at end of line / file for POSIX compliance.
    // Keeps git diffs clean.
    formatted.push(b'\n');

    // The input is valid UTF-8 and only ASCII bytes were inserted, so the
    // output is valid UTF-8 too.
    String::from_utf8(formatted).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_sexpr::StringFormatter;

    #[test]
    fn stream_data_wraps_at_76_chars() {
        let mut out = StringFormatter::new();
        let data: Vec<u8> = (0u8..=255).collect();
        format_stream_data(&mut out, &data);

        let s = out.get_string();
        assert!(s.starts_with("(data\n\""));
        assert!(s.ends_with("\")"));

        for line in s.lines().skip(1) {
            let line = line.trim_end_matches(')');
            assert!(line.len() <= 78, "chunk too long: {line}");
            assert!(line.starts_with('"') && line.ends_with('"'));
        }

        // 256 bytes -> ceil(256/3)*4 = 344 chars -> 5 chunks.
        assert_eq!(s.lines().count(), 6);
    }

    #[test]
    fn prettify_simple_nesting() {
        let s = "(first (second (third list) (another list)) (fifth))";
        assert_eq!(
            prettify(s, FormatMode::Normal),
            "(first\n\t(second\n\t\t(third list)\n\t\t(another list)\n\t)\n\t(fifth)\n)\n"
        );
    }

    #[test]
    fn prettify_keeps_xy_runs_on_one_line() {
        let s = "(pts (xy 1 2) (xy 3 4) (xy 5 6))";
        assert_eq!(
            prettify(s, FormatMode::Normal),
            "(pts\n\t(xy 1 2) (xy 3 4) (xy 5 6)\n)\n"
        );
    }

    #[test]
    fn prettify_quoted_strings_are_left_alone() {
        let s = "(a (b \"with ( spaces ) and \\\" quote\"))";
        assert_eq!(
            prettify(s, FormatMode::Normal),
            "(a\n\t(b \"with ( spaces ) and \\\" quote\")\n)\n"
        );
    }

    #[test]
    fn prettify_compact_text_properties_mode_inlines_font() {
        let s = "(text (font (size 1 1) (bold)))";
        assert_eq!(
            prettify(s, FormatMode::CompactTextProperties),
            "(text\n\t(font (size 1 1) (bold))\n)\n"
        );
        // NORMAL mode expands it.
        assert_eq!(
            prettify(s, FormatMode::Normal),
            "(text\n\t(font\n\t\t(size 1 1)\n\t\t(bold)\n\t)\n)\n"
        );
    }

    #[test]
    fn prettify_is_idempotent_on_its_own_output() {
        let s = "(a (b 1 2) (c (d \"x\") (e 5)) (pts (xy 0 0) (xy 1 1)))";
        let once = prettify(s, FormatMode::Normal);
        let twice = prettify(&once, FormatMode::Normal);
        assert_eq!(once, twice);
    }

    #[test]
    fn prettify_preserves_multibyte_utf8() {
        let s = "(a (b \"héllo µm\"))";
        let out = prettify(s, FormatMode::Normal);
        assert!(out.contains("\"héllo µm\""));
    }
}
