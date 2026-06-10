//! The pieces of `common/string_utils.cpp` that connectivity needs:
//! `EscapeString( …, CTX_NETNAME )`, the stacked-pin notation helpers
//! (`ParseAlphaNumericPin`, `ExpandStackedPinNotation`) and a re-export of
//! `UnescapeString` (already ported in `kicad-sch`).

pub use kicad_sch::sch_io_kicad_sexpr_parser::string_utils::unescape_string;

/// `EscapeString( aSource, CTX_NETNAME )` (`common/string_utils.cpp:172`):
/// `/` → `{slash}`, `\n`/`\r` dropped, everything else passes through.
pub fn escape_string_netname(source: &str) -> String {
    let mut converted = String::with_capacity(source.len());

    for c in source.chars() {
        match c {
            '/' => converted.push_str("{slash}"),
            '\n' | '\r' => {} // drop
            _ => converted.push(c),
        }
    }

    converted
}

/// `ParseAlphaNumericPin( const wxString& )` (`common/string_utils.cpp:1644`):
/// split a pin number into a non-numeric prefix and a trailing numeric value
/// (or -1 when there is no trailing number).
fn parse_alpha_numeric_pin(pin_num: &str) -> (String, i64) {
    let chars: Vec<char> = pin_num.chars().collect();
    let mut num_start = chars.len();

    for i in (0..chars.len()).rev() {
        if !chars[i].is_ascii_digit() {
            num_start = i + 1;
            break;
        }

        if i == 0 {
            num_start = 0; // all digits
        }
    }

    if num_start < chars.len() {
        let prefix: String = chars[..num_start].iter().collect();
        let numeric: String = chars[num_start..].iter().collect();
        // NOTE(kicad parity): wxString::ToLong leaves the value untouched on
        // overflow; pin numbers that long do not occur in practice.
        let value = numeric.parse::<i64>().unwrap_or(-1);
        (prefix, value)
    } else {
        (String::new(), -1)
    }
}

/// `ExpandStackedPinNotation( const wxString&, bool* )`
/// (`common/string_utils.cpp:1672`): expand `[1-4]` / `[A1-A4,7]` stacked-pin
/// notation.  Returns `(expanded, valid)`.
pub fn expand_stacked_pin_notation(pin_name: &str) -> (Vec<String>, bool) {
    let mut valid = true;
    let mut expanded: Vec<String> = Vec::new();

    let has_open = pin_name.contains('[');
    let has_close = pin_name.contains(']');

    if (has_open || has_close) && (!pin_name.starts_with('[') || !pin_name.ends_with(']')) {
        return (vec![pin_name.to_owned()], false);
    }

    if !pin_name.starts_with('[') || !pin_name.ends_with(']') {
        return (vec![pin_name.to_owned()], true);
    }

    let chars: Vec<char> = pin_name.chars().collect();
    let inner: String = chars[1..chars.len() - 1].iter().collect();

    for raw_part in inner.split(',') {
        let part = raw_part.trim();

        if part.is_empty() {
            continue;
        }

        // wxString::Find( '-' ): first occurrence.
        if let Some(dash_pos) = part.find('-') {
            let start_txt = part[..dash_pos].trim();
            let end_txt = part[dash_pos + 1..].trim();

            let (start_prefix, start_val) = parse_alpha_numeric_pin(start_txt);
            let (end_prefix, end_val) = parse_alpha_numeric_pin(end_txt);

            if start_prefix != end_prefix || start_val == -1 || end_val == -1 || start_val > end_val
            {
                return (vec![pin_name.to_owned()], false);
            }

            for ii in start_val..=end_val {
                if start_prefix.is_empty() {
                    expanded.push(format!("{ii}"));
                } else {
                    expanded.push(format!("{start_prefix}{ii}"));
                }
            }
        } else {
            expanded.push(part.to_owned());
        }
    }

    if expanded.is_empty() {
        expanded.push(pin_name.to_owned());
        valid = false;
    }

    (expanded, valid)
}

/// `SCH_PIN::GetEffectivePadNumber()` (`sch_pin.cpp:716`): the smallest
/// logical pin number for a stacked pin, else the shown number unchanged.
pub fn effective_pad_number(shown_number: &str) -> String {
    let (numbers, valid) = expand_stacked_pin_notation(shown_number);

    if valid && !numbers.is_empty() {
        // GetSmallestLogicalNumber(): "Already in ascending order".
        // NOTE(kicad parity): the expansion preserves the file order, which
        // the C++ assumes is ascending.
        numbers[0].clone()
    } else {
        shown_number.to_owned()
    }
}

/// `StrNumCmp( const wxString&, const wxString&, bool aIgnoreCase = false )`
/// (`common/string_utils.cpp`) — KiCad's natural-sort comparison.
/// Only the case-sensitive flavour is needed here.
pub fn str_num_cmp(s1: &str, s2: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let a: Vec<char> = s1.chars().collect();
    let b: Vec<char> = s2.chars().collect();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < a.len() && j < b.len() {
        let mut c1 = a[i];
        let mut c2 = b[j];

        if c1.is_ascii_digit() && c2.is_ascii_digit() {
            let mut nb1: i64 = 0;
            let mut nb2: i64 = 0;

            loop {
                nb1 = nb1 * 10 + (a[i] as i64 - '0' as i64);
                i += 1;

                if i >= a.len() || !a[i].is_ascii_digit() {
                    break;
                }
            }

            loop {
                nb2 = nb2 * 10 + (b[j] as i64 - '0' as i64);
                j += 1;

                if j >= b.len() || !b[j].is_ascii_digit() {
                    break;
                }
            }

            match nb1.cmp(&nb2) {
                Ordering::Equal => {}
                other => return other,
            }

            // NOTE(kicad parity): after an equal numeric run the C++
            // compares the following character and then advances past it.
            c1 = if i < a.len() { a[i] } else { '\0' };
            c2 = if j < b.len() { b[j] } else { '\0' };
        }

        match c1.cmp(&c2) {
            Ordering::Equal => {}
            other => return other,
        }

        if i < a.len() {
            i += 1;
        }

        if j < b.len() {
            j += 1;
        }
    }

    if i >= a.len() && j < b.len() {
        Ordering::Less
    } else if i < a.len() && j >= b.len() {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn str_num_cmp_natural_order() {
        use std::cmp::Ordering;
        assert_eq!(str_num_cmp("a2", "a10"), Ordering::Less);
        assert_eq!(str_num_cmp("a10", "a2"), Ordering::Greater);
        assert_eq!(str_num_cmp("a2", "a2"), Ordering::Equal);
        assert_eq!(str_num_cmp("a", "ab"), Ordering::Less);
        assert_eq!(str_num_cmp("Net-(R1-Pad1)", "Net-(R2-Pad1)"), Ordering::Less);
    }

    #[test]
    fn netname_escaping() {
        assert_eq!(escape_string_netname("A/B"), "A{slash}B");
        assert_eq!(escape_string_netname("A\nB\r"), "AB");
        assert_eq!(escape_string_netname("plain"), "plain");
    }

    #[test]
    fn alpha_numeric_pin() {
        assert_eq!(parse_alpha_numeric_pin("A12"), ("A".to_owned(), 12));
        assert_eq!(parse_alpha_numeric_pin("7"), ("".to_owned(), 7));
        assert_eq!(parse_alpha_numeric_pin("GND"), ("".to_owned(), -1));
    }

    #[test]
    fn stacked_pin_expansion() {
        assert_eq!(
            expand_stacked_pin_notation("[1-3]"),
            (vec!["1".into(), "2".into(), "3".into()], true)
        );
        assert_eq!(
            expand_stacked_pin_notation("[A1-A2,7]"),
            (vec!["A1".into(), "A2".into(), "7".into()], true)
        );
        // Mismatched prefixes are invalid.
        assert_eq!(
            expand_stacked_pin_notation("[A1-B2]"),
            (vec!["[A1-B2]".into()], false)
        );
        // Bracket only on one side: invalid.
        assert_eq!(
            expand_stacked_pin_notation("1]"),
            (vec!["1]".into()], false)
        );
        // No brackets: passthrough.
        assert_eq!(expand_stacked_pin_notation("12"), (vec!["12".into()], true));
    }

    #[test]
    fn effective_pad_numbers() {
        assert_eq!(effective_pad_number("[2-4]"), "2");
        assert_eq!(effective_pad_number("9"), "9");
        assert_eq!(effective_pad_number("[B1-A2]"), "[B1-A2]");
    }
}
