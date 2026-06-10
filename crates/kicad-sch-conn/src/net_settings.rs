//! `NET_SETTINGS::ParseBusVector` / `ParseBusGroup`
//! (`common/project/net_settings.cpp:1230` / `:1438`) — the only parts of
//! `NET_SETTINGS` that schematic connectivity needs.
//!
//! Bus vectors look like `BUS_NAME[M..N]`, bus groups like
//! `NAME{A[15..0] D RW}` (the name is optional).  See the long comment at
//! the top of `eeschema/sch_connection.cpp`.

use crate::string_utils::escape_string_netname;

/// `isSuperSubOverbar( wxChar )` (`net_settings.cpp:1197`).
fn is_super_sub_overbar(c: char) -> bool {
    c == '_' || c == '^' || c == '~'
}

/// `isEscaped( const wxString&, size_t )` (`net_settings.cpp:1210`): true if
/// the character at `pos` is preceded by an odd number of backslashes.
fn is_escaped(chars: &[char], pos: usize) -> bool {
    if pos == 0 {
        return false;
    }

    let mut backslash_count = 0;
    let mut p = pos;

    while p > 0 && chars[p - 1] == '\\' {
        backslash_count += 1;
        p -= 1;
    }

    backslash_count % 2 == 1
}

/// `NET_SETTINGS::ParseBusVector` (`net_settings.cpp:1230`).
///
/// On success returns `Some((name, members))`; members are
/// `prefix<idx>suffix` for `idx` in the (swapped-if-needed) range.
pub fn parse_bus_vector(bus: &str) -> Option<(String, Vec<String>)> {
    let chars: Vec<char> = bus.chars().collect();
    let bus_len = chars.len();
    let mut i = 0usize;
    let mut prefix = String::new();
    let mut suffix = String::new();
    let mut tmp = String::new();
    let mut begin: i64 = 0;
    let mut end: i64 = 0;
    let mut brace_nesting: i32 = 0;
    let mut fmt_wraps_name = false;
    let mut in_quotes = false;

    // Parse prefix
    while i < bus_len {
        // Handle quoted strings (allows spaces inside)
        if chars[i] == '"' && !is_escaped(&chars, i) {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }

        if in_quotes {
            // Inside quotes, add characters directly (including spaces)
            if chars[i] == '\\' && i + 1 < bus_len {
                i += 1;
                prefix.push(chars[i]);
            } else {
                prefix.push(chars[i]);
            }

            i += 1;
            continue;
        }

        if chars[i] == '{' {
            if i > 0 && is_super_sub_overbar(chars[i - 1]) {
                brace_nesting += 1;
                prefix.push('{');
                i += 1;
                continue;
            } else {
                return None;
            }
        } else if chars[i] == '}' {
            brace_nesting -= 1;
            prefix.push('}');
            i += 1;
            continue;
        }

        // Handle backslash-escaped spaces
        if chars[i] == '\\' && i + 1 < bus_len && chars[i + 1] == ' ' {
            i += 1;
            prefix.push(chars[i]);
            i += 1;
            continue;
        }

        // Unescaped space or ] in bus vector prefix is not allowed
        if chars[i] == ' ' || chars[i] == ']' {
            return None;
        }

        if chars[i] == '[' {
            if brace_nesting > 0 {
                // Formatting markers can wrap the range (D_{[1..2]}) or the
                // name (~{BE[0..3]}); see net_settings.cpp:1311.
                if let Some(fmt_start) = prefix.rfind('{') {
                    let prefix_chars: Vec<char> = prefix.chars().collect();
                    let fmt_start_idx = prefix[..fmt_start].chars().count();

                    if fmt_start_idx > 0 && is_super_sub_overbar(prefix_chars[fmt_start_idx - 1]) {
                        if fmt_start_idx == prefix_chars.len() - 1 {
                            // '{' immediately precedes '[' — the formatting
                            // decorates the range indices: strip "X{".
                            prefix = prefix_chars[..fmt_start_idx - 1].iter().collect();
                        } else {
                            fmt_wraps_name = true;
                        }
                    }
                }
            }

            break;
        }

        prefix.push(chars[i]);
        i += 1;
    }

    // Parse start number
    i += 1; // '[' character

    if i >= bus_len {
        return None;
    }

    while i < bus_len {
        if chars[i] == '.' && i + 1 < bus_len && chars[i + 1] == '.' {
            // wxString::ToLong leaves `begin` at 0 when tmp is empty/invalid.
            begin = tmp.parse::<i64>().unwrap_or(0);
            i += 2;
            break;
        }

        if !chars[i].is_ascii_digit() {
            return None;
        }

        tmp.push(chars[i]);
        i += 1;
    }

    // Parse end number
    tmp.clear();

    if i >= bus_len {
        return None;
    }

    while i < bus_len {
        if chars[i] == ']' {
            end = tmp.parse::<i64>().unwrap_or(0);
            i += 1;
            break;
        }

        if !chars[i].is_ascii_digit() {
            return None;
        }

        tmp.push(chars[i]);
        i += 1;
    }

    // Parse suffix
    while i < bus_len {
        if chars[i] == '}' {
            brace_nesting -= 1;

            if fmt_wraps_name {
                suffix.push(chars[i]);
            }
        } else if chars[i] == '+' || chars[i] == '-' || chars[i] == 'P' || chars[i] == 'N' {
            suffix.push(chars[i]);
        } else {
            return None;
        }

        i += 1;
    }

    if brace_nesting != 0 {
        return None;
    }

    if begin == end {
        return None;
    } else if begin > end {
        std::mem::swap(&mut begin, &mut end);
    }

    let mut members = Vec::with_capacity((end - begin + 1) as usize);

    for idx in begin..=end {
        members.push(format!("{prefix}{idx}{suffix}"));
    }

    Some((prefix, members))
}

/// `escapeSpacesForBus` (`net_settings.cpp:1454`): re-escape bare spaces in
/// member names so recursive parsing works.
fn escape_spaces_for_bus(member: &str) -> String {
    let mut escaped = String::with_capacity(member.len() * 2);

    for c in member.chars() {
        if c == ' ' {
            escaped.push_str("\\ ");
        } else {
            escaped.push(c);
        }
    }

    escaped
}

/// `NET_SETTINGS::ParseBusGroup` (`net_settings.cpp:1438`).
///
/// On success returns `Some((name, members))`.  Member names come back
/// netname-escaped, exactly as the C++ does.
pub fn parse_bus_group(group: &str) -> Option<(String, Vec<String>)> {
    let chars: Vec<char> = group.chars().collect();
    let group_len = chars.len();
    let mut i = 0usize;
    let mut prefix = String::new();
    let mut tmp = String::new();
    let mut brace_nesting: i32 = 0;
    let mut in_quotes = false;
    let mut members: Vec<String> = Vec::new();

    // Parse prefix
    while i < group_len {
        if chars[i] == '"' && !is_escaped(&chars, i) {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }

        if in_quotes {
            if chars[i] == '\\' && i + 1 < group_len {
                i += 1;
                prefix.push(chars[i]);
            } else {
                prefix.push(chars[i]);
            }

            i += 1;
            continue;
        }

        if chars[i] == '{' {
            if i > 0 && is_super_sub_overbar(chars[i - 1]) {
                brace_nesting += 1;
                prefix.push('{');
                i += 1;
                continue;
            } else {
                break;
            }
        } else if chars[i] == '}' {
            brace_nesting -= 1;
            prefix.push('}');
            i += 1;
            continue;
        }

        // Handle backslash-escaped spaces
        if chars[i] == '\\' && i + 1 < group_len && chars[i + 1] == ' ' {
            i += 1;
            prefix.push(chars[i]);
            i += 1;
            continue;
        }

        // Unescaped space, [, or ] in bus group prefix is not allowed
        if chars[i] == ' ' || chars[i] == '[' || chars[i] == ']' {
            return None;
        }

        prefix.push(chars[i]);
        i += 1;
    }

    if brace_nesting != 0 {
        return None;
    }

    let name = prefix;

    // Parse members
    i += 1; // '{' character

    if i >= group_len {
        return None;
    }

    in_quotes = false;

    while i < group_len {
        if chars[i] == '"' && !is_escaped(&chars, i) {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }

        if in_quotes {
            if chars[i] == '\\' && i + 1 < group_len {
                i += 1;
                tmp.push(chars[i]);
            } else {
                tmp.push(chars[i]);
            }

            i += 1;
            continue;
        }

        if chars[i] == '{' {
            if i > 0 && is_super_sub_overbar(chars[i - 1]) {
                brace_nesting += 1;
                // Keep the full formatting notation (e.g. ~{CAS}) in the
                // member name.
                tmp.push('{');
                i += 1;
                continue;
            } else {
                return None;
            }
        } else if chars[i] == '}' {
            if brace_nesting != 0 {
                brace_nesting -= 1;
                tmp.push('}');
                i += 1;
                continue;
            } else {
                if !tmp.is_empty() {
                    members.push(escape_string_netname(&escape_spaces_for_bus(&tmp)));
                }

                return Some((name, members));
            }
        }

        // Handle backslash-escaped spaces in member names
        if chars[i] == '\\' && i + 1 < group_len && chars[i + 1] == ' ' {
            i += 1;
            tmp.push(chars[i]);
            i += 1;
            continue;
        }

        // Unescaped space or comma separates members
        if chars[i] == ' ' || chars[i] == ',' {
            if !tmp.is_empty() {
                members.push(escape_string_netname(&escape_spaces_for_bus(&tmp)));
            }

            tmp.clear();
            i += 1;
            continue;
        }

        tmp.push(chars[i]);
        i += 1;
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ported from `qa/tests/eeschema/test_bus_parsing.cpp` and the
    /// documentation block in `sch_connection.cpp`.
    #[test]
    fn bus_vector_basics() {
        let (name, members) = parse_bus_vector("A[3..0]").unwrap();
        assert_eq!(name, "A");
        assert_eq!(members, vec!["A0", "A1", "A2", "A3"]);

        // Order-independent range.
        let (_, members2) = parse_bus_vector("A[0..3]").unwrap();
        assert_eq!(members, members2);

        // Single-element vectors are not buses.
        assert!(parse_bus_vector("A[1..1]").is_none());

        // Whitespace not allowed.
        assert!(parse_bus_vector("A B[1..2]").is_none());

        // Not vectors at all.
        assert!(parse_bus_vector("SIGNAL").is_none());
        assert!(parse_bus_vector("{A B}").is_none());
    }

    #[test]
    fn bus_vector_formatting_markup() {
        // Formatting in the name is preserved: I^{2}C[0..1]
        let (name, members) = parse_bus_vector("I^{2}C[0..1]").unwrap();
        assert_eq!(name, "I^{2}C");
        assert_eq!(members, vec!["I^{2}C0", "I^{2}C1"]);

        // Formatting wrapping the range is stripped: D_{[1..2]}
        let (name, members) = parse_bus_vector("D_{[1..2]}").unwrap();
        assert_eq!(name, "D");
        assert_eq!(members, vec!["D1", "D2"]);

        // Formatting wrapping the whole name keeps the closing brace in the
        // suffix: ~{BE[0..1]}
        let (name, members) = parse_bus_vector("~{BE[0..1]}").unwrap();
        assert_eq!(name, "~{BE");
        assert_eq!(members, vec!["~{BE0}", "~{BE1}"]);
    }

    #[test]
    fn bus_vector_suffixes() {
        let (name, members) = parse_bus_vector("D[0..1]P").unwrap();
        assert_eq!(name, "D");
        assert_eq!(members, vec!["D0P", "D1P"]);

        assert!(parse_bus_vector("D[0..1]X").is_none());
    }

    #[test]
    fn bus_group_basics() {
        let (name, members) = parse_bus_group("USB{DP DM}").unwrap();
        assert_eq!(name, "USB");
        assert_eq!(members, vec!["DP", "DM"]);

        // Unnamed group.
        let (name, members) = parse_bus_group("{USB_DP USB_DN}").unwrap();
        assert_eq!(name, "");
        assert_eq!(members, vec!["USB_DP", "USB_DN"]);

        // Commas separate too.
        let (_, members) = parse_bus_group("{A,B C}").unwrap();
        assert_eq!(members, vec!["A", "B", "C"]);

        // Vector members are kept unexpanded.
        let (name, members) = parse_bus_group("MEM{A[1..0] RW}").unwrap();
        assert_eq!(name, "MEM");
        assert_eq!(members, vec!["A[1..0]", "RW"]);

        // Unterminated group.
        assert!(parse_bus_group("{A B").is_none());

        // Not groups.
        assert!(parse_bus_group("SIGNAL").is_none());
        assert!(parse_bus_group("A[1..0]").is_none());
    }

    #[test]
    fn bus_group_formatting_and_escapes() {
        // ~{CAS} member keeps its overbar markup.
        let (_, members) = parse_bus_group("CTRL{~{CAS} ~{RAS}}").unwrap();
        assert_eq!(members, vec!["~{CAS}", "~{RAS}"]);

        // Member names with slashes get netname-escaped.
        let (_, members) = parse_bus_group("{A/B C}").unwrap();
        assert_eq!(members, vec!["A{slash}B", "C"]);

        // Quoted members keep spaces (escaped on output).
        let (_, members) = parse_bus_group("{\"A B\" C}").unwrap();
        assert_eq!(members, vec!["A\\ B", "C"]);
    }
}
