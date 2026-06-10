//! Property tests for kicad-core (conventions: proptest for algebraic
//! invariants).
//!
//! - KIID string round-trip (uuid form and legacy-timestamp form).
//! - StrNumCmp total-order properties (reflexivity, antisymmetry,
//!   transitivity) on generated refdes-like strings.

use std::cmp::Ordering;

use kicad_core::kiid::{Kiid, KiidPath};
use kicad_core::string_utils::str_num_cmp;
use proptest::prelude::*;

/// Refdes-like strings: prefixes, digit runs, separators, mixed case —
/// the realistic input domain of StrNumCmp.
fn refdes_like() -> impl Strategy<Value = String> {
    proptest::string::string_regex("[A-Za-z]{0,3}[0-9]{0,4}([.,-][A-Za-z0-9]{0,3})?")
        .expect("valid regex")
}

/// Arbitrary 16 random bytes turned into a v4 uuid, deterministic under
/// proptest's seeding.
fn arb_kiid() -> impl Strategy<Value = Kiid> {
    any::<[u8; 16]>()
        .prop_map(|bytes| Kiid::from(uuid::Builder::from_random_bytes(bytes).into_uuid()))
}

fn sign_of(v: i32) -> i32 {
    v.signum()
}

proptest! {
    // ---- KIID string round-trip ----

    #[test]
    fn kiid_string_round_trip(k in arb_kiid()) {
        let s = k.as_string();
        prop_assert_eq!(Kiid::from_string(&s), k);
        prop_assert!(Kiid::sniff_test(&s));
        // boost to_string emits lowercase; round-trip must preserve exactly.
        prop_assert_eq!(Kiid::from_string(&s).as_string(), s);
    }

    #[test]
    fn kiid_legacy_timestamp_round_trip(ts in any::<u32>()) {
        let k = Kiid::from_timestamp(ts);
        prop_assert!(k.is_legacy_timestamp());
        prop_assert_eq!(k.as_legacy_timestamp(), ts);

        let s = k.as_legacy_timestamp_string();
        prop_assert_eq!(s.len(), 8);
        let back = Kiid::from_string(&s);
        prop_assert_eq!(back, k);
        prop_assert_eq!(back.as_legacy_timestamp(), ts);
    }

    #[test]
    fn kiid_path_round_trip(ids in proptest::collection::vec(arb_kiid(), 0..6)) {
        let path = KiidPath(ids);
        prop_assert_eq!(KiidPath::from_string(&path.as_string()), path);
    }

    #[test]
    fn kiid_combine_is_self_inverse(a in arb_kiid(), b in arb_kiid()) {
        // (a ^ b) ^ b == a, and combine is commutative.
        let c = Kiid::combine(&a, &b);
        prop_assert_eq!(Kiid::combine(&c, &b), a);
        prop_assert_eq!(Kiid::combine(&b, &a), c);
    }

    // ---- StrNumCmp order properties ----

    #[test]
    fn str_num_cmp_reflexive(a in refdes_like(), ignore_case in any::<bool>()) {
        prop_assert_eq!(str_num_cmp(&a, &a, ignore_case), 0);
    }

    #[test]
    fn str_num_cmp_antisymmetric(a in refdes_like(), b in refdes_like(),
                                 ignore_case in any::<bool>()) {
        let ab = str_num_cmp(&a, &b, ignore_case);
        let ba = str_num_cmp(&b, &a, ignore_case);
        prop_assert_eq!(sign_of(ab), -sign_of(ba), "a={:?} b={:?}", a, b);
    }

    #[test]
    fn str_num_cmp_transitive(a in refdes_like(), b in refdes_like(), c in refdes_like(),
                              ignore_case in any::<bool>()) {
        // For each ordered pair test: a<=b && b<=c implies a<=c, and the
        // strict/equal variants.
        let mut v = [a, b, c];
        // Sort with the comparator and verify the result is totally ordered,
        // which fails if transitivity is violated on this triple.
        v.sort_by(|x, y| str_num_cmp(x, y, ignore_case).cmp(&0));

        prop_assert!(str_num_cmp(&v[0], &v[1], ignore_case) <= 0);
        prop_assert!(str_num_cmp(&v[1], &v[2], ignore_case) <= 0);
        prop_assert!(str_num_cmp(&v[0], &v[2], ignore_case) <= 0,
                     "transitivity violated: {:?}", v);

        // Equality is transitive/substitutable too.
        if str_num_cmp(&v[0], &v[1], ignore_case) == 0 {
            prop_assert_eq!(str_num_cmp(&v[0], &v[2], ignore_case),
                            str_num_cmp(&v[1], &v[2], ignore_case));
        }
    }

    /// On simple separator-free refdes strings without leading zeros, KiCad's
    /// StrNumCmp and natord agree (the documented differences need leading
    /// zeros, case folding of symbols, or >i32 digit runs).
    #[test]
    fn str_num_cmp_agrees_with_natord_on_plain_refdes(
        p1 in "[A-Z]{1,2}", n1 in 0u32..100_000,
        p2 in "[A-Z]{1,2}", n2 in 0u32..100_000)
    {
        let a = format!("{p1}{n1}");
        let b = format!("{p2}{n2}");

        let kicad = str_num_cmp(&a, &b, false);
        let nat = match natord::compare(&a, &b) {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        };
        prop_assert_eq!(kicad, nat, "a={:?} b={:?}", a, b);
    }
}
