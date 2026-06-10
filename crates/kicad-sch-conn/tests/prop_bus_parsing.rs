//! Property tests for the bus-name parsers (`NET_SETTINGS::ParseBusVector`
//! / `ParseBusGroup`) and the natural-sort comparator.

use proptest::prelude::*;

use kicad_sch_conn::string_utils::str_num_cmp;
use kicad_sch_conn::{is_bus_label, parse_bus_group, parse_bus_vector};

proptest! {
    /// A well-formed vector `P[a..b]` expands to |a-b|+1 members named
    /// `P<idx>`, ascending, regardless of the range direction.
    #[test]
    fn bus_vector_expansion(
        prefix in "[A-Z][A-Z0-9_]{0,7}",
        a in 0i64..50,
        b in 0i64..50,
    ) {
        let label = format!("{prefix}[{a}..{b}]");
        let parsed = parse_bus_vector(&label);

        if a == b {
            // Single-element vectors are not buses.
            prop_assert!(parsed.is_none());
        } else {
            let (name, members) = parsed.expect("valid vector");
            let (lo, hi) = (a.min(b), a.max(b));

            prop_assert_eq!(&name, &prefix);
            prop_assert_eq!(members.len() as i64, hi - lo + 1);

            for (i, member) in members.iter().enumerate() {
                prop_assert_eq!(member, &format!("{}{}", prefix, lo + i as i64));
            }

            prop_assert!(is_bus_label(&label));
        }
    }

    /// A group `NAME{A B C}` keeps its members verbatim (no spaces, no
    /// braces in the members here).  Names must not end in `_`/`^`/`~`:
    /// `X_{` parses as a formatting marker, not a group (a ported C++
    /// quirk, see `net_settings.rs`).
    #[test]
    fn bus_group_membership(
        name in "[A-Z]([A-Z0-9_]{0,6}[A-Z0-9])?",
        members in prop::collection::vec("[A-Z][A-Z0-9_]{0,7}", 1..6),
    ) {
        let label = format!("{name}{{{}}}", members.join(" "));
        let (parsed_name, parsed_members) = parse_bus_group(&label).expect("valid group");

        prop_assert_eq!(parsed_name, name);
        prop_assert_eq!(parsed_members, members);
        prop_assert!(is_bus_label(&label));
    }

    /// The parsers never panic on arbitrary input.
    #[test]
    fn parsers_total(input in ".{0,40}") {
        let _ = parse_bus_vector(&input);
        let _ = parse_bus_group(&input);
        let _ = is_bus_label(&input);
    }

    /// `StrNumCmp` is reflexive and antisymmetric.
    #[test]
    fn str_num_cmp_consistency(a in "[ -~]{0,12}", b in "[ -~]{0,12}") {
        use std::cmp::Ordering;

        prop_assert_eq!(str_num_cmp(&a, &a), Ordering::Equal);
        prop_assert_eq!(str_num_cmp(&a, &b), str_num_cmp(&b, &a).reverse());
    }
}
