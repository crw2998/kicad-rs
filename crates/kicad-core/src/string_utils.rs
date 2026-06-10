//! Port of the natural-sort / wildcard helpers from
//! `common/string_utils.cpp` (`StrNumCmp`, `WildCompareString`).

use std::cmp::Ordering;

/// Single-character uppercase, mirroring `wxToupper` (`towupper`): map a char
/// to its uppercase form only when that form is a single character, otherwise
/// leave it unchanged.
fn wx_toupper(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }

    let mut it = c.to_uppercase();

    match (it.next(), it.next()) {
        (Some(u), None) => u,
        _ => c, // multi-char mappings (e.g. ß -> SS): towupper leaves these alone
    }
}

/// Port of `StrNumCmp( const wxString&, const wxString&, bool aIgnoreCase )`:
/// the numeric-aware compare KiCad uses for reference-designator ordering.
///
/// Returns -1, 0 or 1 exactly like the C++.
///
/// NOTE(kicad parity): digit runs are accumulated into a C `int`; KiCad does
/// not guard against overflow there (UB in C++, wraps in practice) — we
/// reproduce the wrapping with `wrapping_mul`/`wrapping_add`.
///
/// NOTE(kicad parity): `wxIsdigit` is locale-dependent; for the C locale it
/// matches ASCII digits only, which is what we implement
/// (`char::is_ascii_digit`).
pub fn str_num_cmp(s1: &str, s2: &str, ignore_case: bool) -> i32 {
    let a: Vec<char> = s1.chars().collect();
    let b: Vec<char> = s2.chars().collect();

    let mut i = 0usize;
    let mut j = 0usize;

    while i < a.len() && j < b.len() {
        let mut c1 = a[i];
        let mut c2 = b[j];

        // Both characters are digits, do numeric compare.
        if c1.is_ascii_digit() && c2.is_ascii_digit() {
            let mut nb1: i32 = 0;
            let mut nb2: i32 = 0;

            loop {
                c1 = a[i];
                nb1 = nb1.wrapping_mul(10).wrapping_add(c1 as i32 - '0' as i32);
                i += 1;

                if i >= a.len() || !a[i].is_ascii_digit() {
                    break;
                }
            }

            loop {
                c2 = b[j];
                nb2 = nb2.wrapping_mul(10).wrapping_add(c2 as i32 - '0' as i32);
                j += 1;

                if j >= b.len() || !b[j].is_ascii_digit() {
                    break;
                }
            }

            if nb1 < nb2 {
                return -1;
            }

            if nb1 > nb2 {
                return 1;
            }

            c1 = if i < a.len() { a[i] } else { '\0' };
            c2 = if j < b.len() { b[j] } else { '\0' };
        }

        // Any numerical comparisons to here are identical.
        if ignore_case {
            if c1 != c2 {
                let uc1 = wx_toupper(c1);
                let uc2 = wx_toupper(c2);

                if uc1 != uc2 {
                    return if uc1 < uc2 { -1 } else { 1 };
                }
            }
        } else {
            if c1 < c2 {
                return -1;
            }

            if c1 > c2 {
                return 1;
            }
        }

        if i < a.len() {
            i += 1;
        }

        if j < b.len() {
            j += 1;
        }
    }

    // NOTE(kicad parity): the C++ comments here are swapped relative to what
    // the code does; the *code* is what we mirror.
    if i >= a.len() && j < b.len() {
        -1 // Identical to here but aString2 is longer.
    } else if i < a.len() && j >= b.len() {
        1 // Identical to here but aString1 is longer.
    } else {
        0
    }
}

/// [`str_num_cmp`] as a [`std::cmp::Ordering`], convenient for sorting
/// (mirrors the `StrNumCmp(...) < 0` comparator used by `SortStringsNumeric`).
pub fn str_num_cmp_ordering(s1: &str, s2: &str, ignore_case: bool) -> Ordering {
    str_num_cmp(s1, s2, ignore_case).cmp(&0)
}

/// Port of `WildCompareString( const wxString& pattern, const wxString&
/// string_to_tst, bool case_sensitive )`: shell-style wildcard match with
/// `*` (any run, possibly empty) and `?` (exactly one char).
pub fn wild_compare_string(pattern: &str, string_to_tst: &str, case_sensitive: bool) -> bool {
    let (pat, txt): (Vec<char>, Vec<char>) = if case_sensitive {
        (pattern.chars().collect(), string_to_tst.chars().collect())
    } else {
        // wx MakeUpper is a per-character towupper.
        (
            pattern.chars().map(wx_toupper).collect(),
            string_to_tst.chars().map(wx_toupper).collect(),
        )
    };

    let mut w = 0usize; // wild
    let mut t = 0usize; // str
    let mut mp = 0usize;
    let mut cp = 0usize;

    while t < txt.len() && pat.get(w) != Some(&'*') {
        if pat.get(w) != Some(&txt[t]) && pat.get(w) != Some(&'?') {
            return false;
        }

        w += 1;
        t += 1;
    }

    while t < txt.len() {
        if pat.get(w) == Some(&'*') {
            w += 1;

            if w >= pat.len() {
                return true;
            }

            mp = w;
            cp = t + 1;
        } else if pat.get(w) == Some(&txt[t]) || pat.get(w) == Some(&'?') {
            w += 1;
            t += 1;
        } else {
            // mp/cp are always initialized here: this branch is only
            // reachable after a '*' has been seen (same invariant as the C++
            // null-pointer dance).
            w = mp;
            t = cp;
            cp += 1;
        }
    }

    while pat.get(w) == Some(&'*') {
        w += 1;
    }

    w >= pat.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from qa/tests/common/test_kicad_string.cpp,
    // BOOST_AUTO_TEST_CASE( NaturalNumberCompare ).
    //
    // Each case is (s1, s2, expected case-sensitive, expected case-insensitive);
    // the C++ calls StrNumCmp(a, b) [aIgnoreCase = false] and
    // StrNumCmp(a, b, true) [aIgnoreCase = true].
    #[test]
    fn natural_number_compare() {
        const CASES: &[(&str, &str, i32, i32)] = &[
            ("a", "b", -1, -1),
            ("b", "a", 1, 1),
            ("a", "a", 0, 0),
            ("a", "A", 1, 0),
            ("A", "a", -1, 0),
            ("a", "", 1, 1),
            ("", "a", -1, -1),
            ("1", "", 1, 1),
            ("", "1", -1, -1),
            ("10", "2", 1, 1),
            ("2", "10", -1, -1),
            ("2", "2", 0, 0),
            ("10", "10", 0, 0),
            ("01", "1", 0, 0),
            ("01a", "1a", 0, 0),
            ("01a", "1b", -1, -1),
            ("01b", "1a", 1, 1),
            ("10 ten", "2 two", 1, 1),
            ("SYM1", "sym2", -1, -1),
            ("sym2", "SYM1", 1, 1),
            ("a10b20c30", "a10b20c31", -1, -1),
            ("a10b20c31", "a10b20c30", 1, 1),
            ("10UF", "10UF", 0, 0),
            ("10uF", "10uF", 0, 0),
            ("u10", "u10", 0, 0),
            ("U10", "U10", 0, 0),
            ("u10", "U10", 1, 0),
            ("U10", "u10", -1, 0),
            ("U10.1", "U10.10", -1, -1),
            ("U10-1", "U10-10", -1, -1),
            ("U10,1", "U10,10", -1, -1),
            ("U10.A", "U10.a", -1, 0),
            ("U10-A", "U10-a", -1, 0),
            ("U10,A", "U10,a", -1, 0),
        ];

        for &(s1, s2, sensitive, insensitive) in CASES {
            assert_eq!(
                str_num_cmp(s1, s2, false),
                sensitive,
                "{s1:?} AND {s2:?} failed for case sensitive"
            );
            assert_eq!(
                str_num_cmp(s1, s2, true),
                insensitive,
                "{s1:?} AND {s2:?} failed for case insensitive"
            );
        }
    }

    /// Documented behavioral differences between KiCad's StrNumCmp and the
    /// `natord` crate (which is why we port the exact KiCad algorithm rather
    /// than wrapping natord).
    #[test]
    fn differences_from_natord() {
        use std::cmp::Ordering;

        // 1. Leading zeros: KiCad treats "01" and "1" as EQUAL; natord uses
        //    the digit-run length as a tie breaker.
        assert_eq!(str_num_cmp("01", "1", false), 0);
        assert_ne!(natord::compare("01", "1"), Ordering::Equal);

        // 2. ...which propagates to suffixed strings.
        assert_eq!(str_num_cmp("01a", "1a", false), 0);
        assert_ne!(natord::compare("01a", "1a"), Ordering::Equal);

        // 3. Case-insensitivity: KiCad's flag uppercases (wxToupper), while
        //    natord::compare_ignore_case lowercases. They differ for strings
        //    where chars sort differently after the case fold, e.g. '_' (0x5F)
        //    sits between 'Z' (0x5A) and 'a' (0x61).
        assert_eq!(str_num_cmp("a", "_", true), -1); // 'A' < '_'
        assert_eq!(
            natord::compare_ignore_case("a", "_"),
            Ordering::Greater // 'a' > '_'
        );

        // 4. Digit runs longer than an i32: KiCad wraps (C int overflow);
        //    natord compares arbitrary-precision. 4294967296 = 2^32 wraps to 0.
        assert_eq!(str_num_cmp("4294967296", "0", false), 0);
        assert_eq!(natord::compare("4294967296", "0"), Ordering::Greater);

        // Where both agree on common refdes-style input:
        for (a, b) in [("U2", "U10"), ("C1", "C2"), ("R10", "R10")] {
            let kicad = str_num_cmp(a, b, false);
            let nat = match natord::compare(a, b) {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            };
            assert_eq!(kicad, nat, "{a:?} vs {b:?}");
        }
    }

    // WildCompareString has no dedicated C++ QA suite; these verify the
    // documented `*`/`?` semantics of the ported algorithm.
    #[test]
    fn wild_compare() {
        // Exact match, no wildcards
        assert!(wild_compare_string("abc", "abc", true));
        assert!(!wild_compare_string("abc", "abd", true));
        assert!(!wild_compare_string("abc", "ab", true));
        assert!(!wild_compare_string("ab", "abc", true));

        // '?' matches exactly one character
        assert!(wild_compare_string("a?c", "abc", true));
        assert!(!wild_compare_string("a?c", "ac", true));

        // '*' matches any run, including empty
        assert!(wild_compare_string("*", "anything", true));
        assert!(wild_compare_string("*", "", true));
        assert!(wild_compare_string("a*", "abc", true));
        assert!(wild_compare_string("a*c", "abc", true));
        assert!(wild_compare_string("a*c", "ac", true));
        assert!(wild_compare_string("a*c", "aXYZc", true));
        assert!(!wild_compare_string("a*c", "aXYZd", true));
        assert!(wild_compare_string("*c", "abc", true));
        assert!(wild_compare_string("a*b*c", "aXbYc", true));
        assert!(wild_compare_string("**", "x", true));

        // Backtracking across '*'
        assert!(wild_compare_string("*abc", "xxabc", true));
        assert!(wild_compare_string("*abc*", "xxabcxx", true));
        assert!(!wild_compare_string("*abc", "xxabd", true));

        // Empty pattern only matches empty string
        assert!(wild_compare_string("", "", true));
        assert!(!wild_compare_string("", "a", true));

        // Case sensitivity flag
        assert!(!wild_compare_string("ABC", "abc", true));
        assert!(wild_compare_string("ABC", "abc", false));
        assert!(wild_compare_string("a*C", "AbC", false));
    }

    #[test]
    fn str_num_cmp_ordering_matches() {
        assert_eq!(str_num_cmp_ordering("U2", "U10", false), Ordering::Less);
        assert_eq!(str_num_cmp_ordering("U10", "U2", false), Ordering::Greater);
        assert_eq!(str_num_cmp_ordering("U2", "U2", false), Ordering::Equal);
    }
}
