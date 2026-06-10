//! Newstroke font data, converted from KiCad's generated
//! `common/newstroke_font.cpp` (`newstroke_font[]` / `newstroke_font_bufsize`).
//!
//! The blob in `data/newstroke_data.txt` is produced by
//! `tools/gen_newstroke.py`: every glyph definition string of the C array,
//! concatenated and separated by `'\n'` (a byte that cannot occur in the
//! Hershey-style 'R'-offset encoded data, which is printable ASCII only).
//!
//! The conversion was verified against a C oracle compiled from the original
//! `newstroke_font.cpp`: glyph count 65487, FNV-1a hash (NUL-separated)
//! `0xb266b7d17fc469a6`.
//!
//! Newstroke itself is CC0 / OFL licensed (see the header of the C++ file).

/// All glyph definitions, '\n'-separated, in original 'R'-offset encoding.
pub static NEWSTROKE_FONT_DATA: &str = include_str!("../data/newstroke_data.txt");

/// `newstroke_font_bufsize` from `common/newstroke_font.cpp`.
pub const NEWSTROKE_FONT_BUFSIZE: usize = 65487;

/// Iterate over the glyph definition strings, in the same order as the
/// C++ `newstroke_font[]` array.
pub fn glyph_defs() -> impl Iterator<Item = &'static str> {
    NEWSTROKE_FONT_DATA.split('\n')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_count_matches_cpp_bufsize() {
        assert_eq!(glyph_defs().count(), NEWSTROKE_FONT_BUFSIZE);
    }

    #[test]
    fn fnv1a_matches_c_oracle() {
        // Same hash as the C oracle run against the original
        // common/newstroke_font.cpp (FNV-1a over each NUL-terminated string).
        let mut h: u64 = 0xcbf29ce484222325;

        for def in glyph_defs() {
            for &b in def.as_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            h ^= 0; // NUL terminator
            h = h.wrapping_mul(0x100000001b3);
        }

        assert_eq!(h, 0xb266b7d17fc469a6);
    }
}
