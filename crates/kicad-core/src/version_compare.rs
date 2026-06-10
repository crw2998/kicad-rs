//! Port of `libs/core/include/core/version_compare.h` +
//! `libs/core/src/version_compare.cpp`.

/// Port of `parseVersionString()`: parse a `major.minor.patch.build` string
/// into its integer components. A component that fails to parse is 0
/// (mirrors `std::from_chars` leaving the emplaced 0 on error, and clamping
/// on out-of-range input is reduced to a 0 component like the C++).
///
/// NOTE(kicad parity): on a component that starts with a character that is
/// neither a digit, '-' nor '.', the C++ loop makes no progress and spins
/// forever. We deviate by skipping one character (after recording the 0
/// component) so the function always terminates; purely numeric dotted
/// versions behave identically.
pub fn parse_version_string(version_string: &str) -> Vec<i32> {
    let bytes = version_string.as_bytes();
    let mut components = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        // On error, the last element will be 0
        let mut value: i32 = 0;
        let mut overflow = false;

        // std::from_chars<int> accepts an optional leading minus sign.
        let neg = bytes[i] == b'-';
        let mut j = i + usize::from(neg);
        let digits_start = j;

        while j < bytes.len() && bytes[j].is_ascii_digit() {
            let d = i32::from(bytes[j] - b'0');

            if !overflow {
                let next = value.checked_mul(10).and_then(|v| {
                    if neg {
                        v.checked_sub(d)
                    } else {
                        v.checked_add(d)
                    }
                });

                match next {
                    Some(v) => value = v,
                    // from_chars: result_out_of_range; the emplaced 0 stays.
                    None => overflow = true,
                }
            }

            j += 1;
        }

        if j == digits_start {
            // Parse failure: no characters consumed.
            components.push(0);
            // NOTE(kicad parity): deviation — advance to avoid the C++
            // infinite loop (see function docs). The '.'-skip below then
            // behaves as in the C++ for the "1..2" style input.
            if bytes[i] != b'.' {
                i += 1;
            }
        } else {
            components.push(if overflow { 0 } else { value });
            i = j;
        }

        if i < bytes.len() && bytes[i] == b'.' {
            i += 1; // Skip the dot separator
        }
    }

    components
}

/// Port of `compareVersionStrings()`: returns true if
/// `version1 <= version2` under component-wise comparison.
///
/// NOTE(kicad parity): when one version is a prefix of the other, the C++
/// returns `ver1.size() >= ver2.size()` — i.e. "1.0.0" vs "1.0" returns true
/// ("<=") even though it has more components. Ported verbatim.
pub fn compare_version_strings(version1: &str, version2: &str) -> bool {
    let ver1 = parse_version_string(version1);
    let ver2 = parse_version_string(version2);
    let len = ver1.len().min(ver2.len());

    // Compare each component
    for i in 0..len {
        if ver1[i] < ver2[i] {
            return true; // version1 < version2
        } else if ver1[i] > ver2[i] {
            return false; // version1 > version2
        }
    }

    ver1.len() >= ver2.len()
}

#[cfg(test)]
mod tests {
    // No dedicated C++ QA suite exists for version_compare; these exercise
    // the documented semantics of the C++ implementation.
    use super::*;

    #[test]
    fn parses_dotted_versions() {
        assert_eq!(parse_version_string("1.2.3"), vec![1, 2, 3]);
        assert_eq!(parse_version_string("9.0.2"), vec![9, 0, 2]);
        assert_eq!(parse_version_string("7"), vec![7]);
        assert_eq!(parse_version_string(""), Vec::<i32>::new());
        assert_eq!(parse_version_string("1..2"), vec![1, 0, 2]); // empty component -> 0
        assert_eq!(parse_version_string("-1.2"), vec![-1, 2]); // from_chars accepts '-'
    }

    #[test]
    fn compare_basics() {
        assert!(compare_version_strings("1.0.0", "2.0.0"));
        assert!(!compare_version_strings("2.0.0", "1.0.0"));
        assert!(compare_version_strings("1.0.0", "1.0.0"));
        assert!(compare_version_strings("1.2.3", "1.2.4"));
        assert!(!compare_version_strings("1.2.4", "1.2.3"));
        assert!(compare_version_strings("6.99.0", "7.0.0"));
        assert!(compare_version_strings("8.0.4", "8.0.10")); // numeric, not lexical
    }

    #[test]
    fn prefix_quirk() {
        // NOTE(kicad parity): equal prefix -> result is ver1.len() >= ver2.len().
        assert!(compare_version_strings("1.0.0", "1.0")); // longer "<= " shorter
        assert!(!compare_version_strings("1.0", "1.0.0")); // shorter not "<=" longer
    }

    #[test]
    fn garbage_components_terminate() {
        // Deviation from the (non-terminating) C++: junk chars consume one
        // position and contribute a 0 component.
        assert_eq!(parse_version_string("1.2b.3"), vec![1, 2, 0, 3]);
        assert_eq!(parse_version_string("abc"), vec![0, 0, 0]);
    }

    #[test]
    fn overflow_component_is_zero() {
        // from_chars out-of-range leaves the emplaced 0.
        assert_eq!(parse_version_string("99999999999"), vec![0]);
        assert_eq!(parse_version_string("1.99999999999.2"), vec![1, 0, 2]);
    }
}
