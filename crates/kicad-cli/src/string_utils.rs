//! Small string helpers ported from `common/string_utils.cpp`.

/// `EscapeString( aSource, CTX_FILENAME )` (`common/string_utils.cpp:264`):
/// the per-symbol output filename used when unpacking a `.kicad_sym` library
/// to a directory (`SCH_IO_KICAD_SEXPR_LIB_CACHE::Save`, directory branch).
pub fn escape_filename(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for c in source.chars() {
        match c {
            '/' => out.push_str("{slash}"),
            '\\' => out.push_str("{backslash}"),
            '"' => out.push_str("{dblquote}"),
            '<' => out.push_str("{lt}"),
            '>' => out.push_str("{gt}"),
            '|' => out.push_str("{bar}"),
            ':' => out.push_str("{colon}"),
            '\t' => out.push_str("{tab}"),
            '\n' | '\r' => out.push_str("{return}"),
            _ => out.push(c),
        }
    }
    out
}
