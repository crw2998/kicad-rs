//! Port of `ConvertToNewOverbarNotation` from `common/string_utils.cpp`
//! (needed by the NET_SETTINGS 0→1 schema migration).

/// Convert legacy `~...~` overbar notation to `~{...}`.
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
            let lookahead = chars.get(i + 1);

            if lookahead == Some(&'~') {
                if chars.get(i + 2) == Some(&'{') {
                    // This way the subsequent opening curly brace will not start an
                    // overbar.
                    new_str.push_str("~~{}");
                    i += 1;
                    continue;
                }

                // Two subsequent tildes mean a tilde.
                new_str.push('~');
                i += 2;
                continue;
            } else if lookahead == Some(&'{') {
                // Could mean the user wants "{" with an overbar, but more likely this
                // is a case of double notation conversion.  Bail out.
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
            // Spaces were used to terminate overbar as well
            new_str.push('}');
            in_overbar = false;
        }

        new_str.push(ch);
        i += 1;
    }

    // Explicitly end the overbar even if there was no terminating '~' in the input.
    if in_overbar {
        new_str.push('}');
    }

    new_str
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overbar_conversion() {
        assert_eq!(convert_to_new_overbar_notation("~"), "~");
        assert_eq!(convert_to_new_overbar_notation("~RESET"), "~{RESET}");
        assert_eq!(convert_to_new_overbar_notation("~RESET~"), "~{RESET}");
        assert_eq!(convert_to_new_overbar_notation("A~B~C"), "A~{B}C");
        assert_eq!(convert_to_new_overbar_notation("~~"), "~");
        assert_eq!(convert_to_new_overbar_notation("~{FOO}"), "~{FOO}");
        assert_eq!(convert_to_new_overbar_notation("~CS PIN"), "~{CS} PIN");
    }
}
