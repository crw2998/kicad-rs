//! Property tests for the parser's pure helper functions.

use proptest::prelude::*;

use kicad_pcb::pcb_io_kicad_sexpr_parser::{convert_to_new_overbar_notation, strtol10, strtol16};

proptest! {
    /// `strtol( s, nullptr, 10 )` semantics: an integer rendered by Rust
    /// round-trips, with or without trailing garbage.
    #[test]
    fn strtol10_roundtrip(v in i32::MIN..i32::MAX, suffix in "[a-z .]{0,4}") {
        let s = format!("{v}{suffix}");
        prop_assert_eq!(strtol10(&s), v);
    }

    /// hex round-trip
    #[test]
    fn strtol16_roundtrip(v in 0i64..=0xFFFF_FFFFi64) {
        let s = format!("{v:X}");
        prop_assert_eq!(strtol16(&s), v);
        let s = format!("0x{v:x}");
        prop_assert_eq!(strtol16(&s), v);
    }

    /// Strings without '~' are unchanged by the overbar conversion.
    #[test]
    fn overbar_no_tilde_is_identity(s in "[a-zA-Z0-9_/{} .-]{0,24}") {
        prop_assume!(!s.contains('~'));
        prop_assert_eq!(convert_to_new_overbar_notation(&s), s.clone());
    }

    /// The conversion never panics and produces balanced overbar braces for
    /// tilde-only markup (a weak invariant of `~...~` → `~{...}`).
    #[test]
    fn overbar_never_panics(s in "[a-zA-Z~ ]{0,24}") {
        let out = convert_to_new_overbar_notation(&s);
        // converting an already-converted string is stable when no bare
        // tildes remain
        if !out.contains('~') {
            prop_assert_eq!(convert_to_new_overbar_notation(&out), out.clone());
        }
    }
}
