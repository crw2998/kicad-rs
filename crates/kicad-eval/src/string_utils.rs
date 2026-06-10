//! Port of `WildCompareString` from `common/string_utils.cpp`.

/// Compare a string against a wildcard pattern (`*` matches any run of
/// characters, `?` matches any single character).
///
/// Port of `WildCompareString()` (common/string_utils.cpp). When
/// `case_sensitive` is false both strings are upper-cased before comparing,
/// mirroring the C++ `MakeUpper()` calls.
pub fn wild_compare_string(pattern: &str, string_to_tst: &str, case_sensitive: bool) -> bool {
    let (pat, st): (Vec<char>, Vec<char>) = if case_sensitive {
        (pattern.chars().collect(), string_to_tst.chars().collect())
    } else {
        (
            pattern.to_uppercase().chars().collect(),
            string_to_tst.to_uppercase().chars().collect(),
        )
    };

    let mut w = 0usize; // index into pat ("wild")
    let mut s = 0usize; // index into st ("str")
    let mut mp = 0usize;
    let mut cp = 0usize;
    let mut have_star = false;

    while s < st.len() && pat.get(w) != Some(&'*') {
        if pat.get(w) != Some(&st[s]) && pat.get(w) != Some(&'?') {
            return false;
        }

        w += 1;
        s += 1;
    }

    while s < st.len() {
        if pat.get(w) == Some(&'*') {
            w += 1;

            if w == pat.len() {
                return true;
            }

            mp = w;
            cp = s + 1;
            have_star = true;
        } else if pat.get(w) == Some(&st[s]) || pat.get(w) == Some(&'?') {
            w += 1;
            s += 1;
        } else {
            // NOTE(kicad parity): in the C++ the backtrack pointers are
            // guaranteed to have been set before this branch is reachable
            // (the first loop only exits into this one on a '*'). The guard
            // is defensive so the library can never panic.
            if !have_star {
                return false;
            }

            w = mp;
            s = cp;
            cp += 1;
        }
    }

    while pat.get(w) == Some(&'*') {
        w += 1;
    }

    w == pat.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wild_compare_string("HV_*", "HV_LINE", false));
        assert!(wild_compare_string("hv_line", "HV_LINE", false));
        assert!(!wild_compare_string("hv_line", "HV_LINE", true));
        assert!(wild_compare_string("*", "anything", false));
        assert!(wild_compare_string("*", "", false));
        assert!(wild_compare_string("", "", false));
        assert!(!wild_compare_string("", "x", false));
        assert!(wild_compare_string("a?c", "abc", true));
        assert!(!wild_compare_string("a?c", "abcd", true));
        assert!(wild_compare_string("a*c*", "abcdcx", true));
        assert!(!wild_compare_string("a*z", "abcdcx", true));
        assert!(wild_compare_string("F.Cu", "F.Cu", false));
    }
}
