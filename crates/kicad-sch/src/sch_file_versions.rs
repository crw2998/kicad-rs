//! File format version constants (`eeschema/sch_file_versions.h`).

/// `SEXPR_SYMBOL_LIB_FILE_VERSION` (`sch_file_versions.h:62`) — native
/// ellipse primitive.
pub const SEXPR_SYMBOL_LIB_FILE_VERSION: i32 = 20260508;

/// `SEXPR_SCHEMATIC_FILE_VERSION` (`sch_file_versions.h:142`) — net chains.
pub const SEXPR_SCHEMATIC_FILE_VERSION: i32 = 20260512;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_match_master() {
        assert_eq!(SEXPR_SCHEMATIC_FILE_VERSION, 20260512);
        assert_eq!(SEXPR_SYMBOL_LIB_FILE_VERSION, 20260508);
    }
}
