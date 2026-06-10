//! The string conversions the schematic parser needs from
//! `common/string_utils.cpp`: `ConvertToNewOverbarNotation` (legacy `~…~`
//! overbars → `~{…}`) and `UnescapeString` (KiCad `{token}` markup).

/// `ConvertToNewOverbarNotation( const wxString& )`
/// (`common/string_utils.cpp:88`).
pub fn convert_to_new_overbar_notation(old: &str) -> String {
    // Don't get tripped up by the legacy empty-string token.
    if old == "~" {
        return old.to_owned();
    }

    let chars: Vec<char> = old.chars().collect();
    let mut new_str = String::with_capacity(old.len());
    let mut in_overbar = false;
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];

        if ch == '~' {
            let lookahead = chars.get(i + 1).copied();

            if lookahead == Some('~') {
                if chars.get(i + 2).copied() == Some('{') {
                    // This way the subsequent opening curly brace will not
                    // start an overbar.
                    new_str.push_str("~~{}");
                    i += 1;
                    continue;
                }

                // Two subsequent tildes mean a tilde.
                new_str.push('~');
                i += 2;
                continue;
            } else if lookahead == Some('{') {
                // Could mean the user wants "{" with an overbar, but more
                // likely this is a case of double notation conversion.  Bail
                // out.
                return old.to_owned();
            } else {
                if in_overbar {
                    new_str.push('}');
                    in_overbar = false;
                } else {
                    new_str.push_str("~{");
                    in_overbar = true;
                }

                i += 1;
                continue;
            }
        } else if (ch == ' ' || ch == '}' || ch == ')') && in_overbar {
            // Spaces were used to terminate overbar as well.
            new_str.push('}');
            in_overbar = false;
        }

        new_str.push(ch);
        i += 1;
    }

    // Explicitly end the overbar even if there was no terminating '~'.
    if in_overbar {
        new_str.push('}');
    }

    new_str
}

/// `UnescapeString( const wxString& )` (`common/string_utils.cpp:313`).
pub fn unescape_string(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let source_len = chars.len();

    // Smallest escape string is three characters, shortcut everything else.
    if source_len <= 2 {
        return source.to_owned();
    }

    let mut newbuf = String::with_capacity(source.len());
    let mut prev = '\0';
    let mut ch = '\0';
    let mut i = 0;

    while i < source_len {
        prev = if i > 0 { ch } else { prev };
        ch = chars[i];

        if ch == '{' {
            let mut token = String::new();
            let mut depth = 1;
            let mut terminated = false;

            i += 1;
            while i < source_len {
                ch = chars[i];

                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                }

                if depth <= 0 {
                    terminated = true;
                    break;
                } else {
                    token.push(ch);
                }

                i += 1;
            }

            if !terminated {
                newbuf.push('{');
                newbuf.push_str(&unescape_string(&token));
            } else if prev == '$' || prev == '~' || prev == '^' || prev == '_' {
                newbuf.push('{');
                newbuf.push_str(&unescape_string(&token));
                newbuf.push('}');
            } else {
                match token.as_str() {
                    "dblquote" => newbuf.push('"'),
                    "quote" => newbuf.push('\''),
                    "lt" => newbuf.push('<'),
                    "gt" => newbuf.push('>'),
                    "backslash" => newbuf.push('\\'),
                    "slash" => newbuf.push('/'),
                    "bar" => newbuf.push('|'),
                    "comma" => newbuf.push(','),
                    "colon" => newbuf.push(':'),
                    "space" => newbuf.push(' '),
                    "dollar" => newbuf.push('$'),
                    "tab" => newbuf.push('\t'),
                    "return" => newbuf.push('\n'),
                    "brace" => newbuf.push('{'),
                    _ => {
                        newbuf.push('{');
                        newbuf.push_str(&unescape_string(&token));
                        newbuf.push('}');
                    }
                }
            }
        } else {
            newbuf.push(ch);
        }

        i += 1;
    }

    newbuf
}

/// `EDA_TEXT::ValidateHyperlink( const wxString& )`
/// (`common/eda_text.cpp:1258`): empty or `#…` (goto-page) hyperlinks are
/// valid, otherwise the URL must parse with a scheme.
///
/// NOTE(kicad parity): the C++ delegates to `wxURI::Create` + `HasScheme`;
/// this port checks for an RFC-3986 scheme prefix
/// (`ALPHA *( ALPHA / DIGIT / "+" / "-" / "." ) ":"`), which is what
/// `wxURI` recognises as a scheme.
pub fn validate_hyperlink(url: &str) -> bool {
    if url.is_empty() || url.starts_with('#') {
        return true;
    }

    let mut chars = url.chars();

    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }

    for c in chars {
        if c == ':' {
            return true;
        }

        if !(c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
            return false;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cases mirrored from `qa/tests/common/test_format_units.cpp` /
    /// the documented `~…~` → `~{…}` conversion.
    #[test]
    fn overbar_conversion() {
        assert_eq!(convert_to_new_overbar_notation("~"), "~");
        assert_eq!(convert_to_new_overbar_notation("~A~"), "~{A}");
        assert_eq!(convert_to_new_overbar_notation("~A"), "~{A}");
        assert_eq!(convert_to_new_overbar_notation("~A B"), "~{A} B");
        assert_eq!(convert_to_new_overbar_notation("~~"), "~");
        // Already-converted text is returned unchanged.
        assert_eq!(convert_to_new_overbar_notation("~{A}"), "~{A}");
        assert_eq!(convert_to_new_overbar_notation("RESET"), "RESET");
    }

    #[test]
    fn unescape_tokens() {
        assert_eq!(unescape_string("a{slash}b"), "a/b");
        assert_eq!(unescape_string("a{dblquote}b"), "a\"b");
        assert_eq!(unescape_string("ab"), "ab"); // length shortcut
        assert_eq!(unescape_string("${VAR}"), "${VAR}"); // variable refs kept
        assert_eq!(unescape_string("~{ABC}"), "~{ABC}"); // overbars kept
        assert_eq!(unescape_string("{unknown}"), "{unknown}");
    }

    #[test]
    fn hyperlink_validation() {
        assert!(validate_hyperlink(""));
        assert!(validate_hyperlink("#page2"));
        assert!(validate_hyperlink("https://kicad.org"));
        assert!(validate_hyperlink("file:///tmp/x"));
        assert!(!validate_hyperlink("not a url"));
        assert!(!validate_hyperlink("3http://x"));
    }
}
