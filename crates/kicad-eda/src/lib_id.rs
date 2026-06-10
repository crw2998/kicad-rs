//! `LIB_ID` minimal port (`include/lib_id.h`, `common/lib_id.cpp`).
//!
//! Only parse/format and the validity predicates the file IO needs.
//! `FixIllegalChars` / `HasIllegalChars` (which reject control characters)
//! are ported in simplified form; the sub-library name (UI-only grouping,
//! never serialized) is omitted.

/// `LIB_ID` — `"library_nickname:item_name"`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LibId {
    /// `m_libraryName` — the nickname of the library, or empty.
    pub library_name: String,
    /// `m_itemName` — the name of the entry in the library.
    pub item_name: String,
}

impl LibId {
    pub fn new(library_name: impl Into<String>, item_name: impl Into<String>) -> Self {
        LibId {
            library_name: library_name.into(),
            item_name: item_name.into(),
        }
    }

    /// `LIB_ID::Parse( aId, aFix = false )` (`common/lib_id.cpp:52`).
    ///
    /// Returns `Err(offset)` with the byte offset of the offending character,
    /// mirroring the C++ returning `>= 0`; `Ok(lib_id)` mirrors `-1`.
    pub fn parse(id: &str) -> Result<LibId, usize> {
        let mut out = LibId::default();

        let item = match id.find(':') {
            Some(idx) => {
                let nickname = &id[..idx];
                // checkLibNickname: a nickname cannot itself contain ':'
                // (guaranteed by splitting on the *first* ':'), but the C++
                // checks anyway via find_first_of(":").
                out.library_name = nickname.to_owned();
                &id[idx + 1..]
            }
            None => id,
        };

        if let Some(offset) = Self::has_illegal_chars(item) {
            // C++ returns the offset within the item-name portion.
            return Err(offset);
        }

        out.item_name = item.to_owned();
        Ok(out)
    }

    /// `LIB_ID::HasIllegalChars` (`common/lib_id.cpp:176`): returns the byte
    /// index of the first illegal character, or `None` (C++ returns -1).
    pub fn has_illegal_chars(item_name: &str) -> Option<usize> {
        item_name
            .char_indices()
            .find(|&(_, ch)| !Self::is_legal_char(ch))
            .map(|(offset, _)| offset)
    }

    /// `LIB_ID::isLegalChar` (`common/lib_id.cpp:209`): `:`, tab, newline,
    /// carriage return and the illegal filename chars `\ < > "` are rejected;
    /// space and everything else is allowed.
    fn is_legal_char(ch: char) -> bool {
        !matches!(ch, ':' | '\t' | '\n' | '\r' | '\\' | '<' | '>' | '"')
    }

    /// `LIB_ID::FixIllegalChars( aLibItemName, aLib = false )`
    /// (`common/lib_id.cpp:192`): replace illegal item-name chars with '_'.
    pub fn fix_illegal_chars(item_name: &str) -> String {
        item_name
            .chars()
            .map(|ch| if Self::is_legal_char(ch) { ch } else { '_' })
            .collect()
    }

    /// `LIB_ID::Format` (`common/lib_id.cpp:117`).
    pub fn format(&self) -> String {
        if self.library_name.is_empty() {
            self.item_name.clone()
        } else {
            format!("{}:{}", self.library_name, self.item_name)
        }
    }

    /// `IsValid`: both parts non-empty.
    pub fn is_valid(&self) -> bool {
        !self.library_name.is_empty() && !self.item_name.is_empty()
    }

    /// `IsLegacy`: only the item name is defined.
    pub fn is_legacy(&self) -> bool {
        self.library_name.is_empty() && !self.item_name.is_empty()
    }

    /// `empty`.
    pub fn is_empty(&self) -> bool {
        self.library_name.is_empty() && self.item_name.is_empty()
    }

    /// `clear`.
    pub fn clear(&mut self) {
        self.library_name.clear();
        self.item_name.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrors cases from `qa/tests/common/test_lib_id.cpp`.
    #[test]
    fn parse_and_format() {
        let id = LibId::parse("Device:R").unwrap();
        assert_eq!(id.library_name, "Device");
        assert_eq!(id.item_name, "R");
        assert!(id.is_valid());
        assert_eq!(id.format(), "Device:R");

        let legacy = LibId::parse("R").unwrap();
        assert!(legacy.is_legacy());
        assert_eq!(legacy.format(), "R");

        let empty = LibId::parse("").unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn illegal_chars() {
        assert!(LibId::parse("Device:R\tbad").is_err());
        assert_eq!(LibId::has_illegal_chars("ok<"), Some(2));
        assert_eq!(LibId::has_illegal_chars("spaces are fine"), None);
        assert_eq!(LibId::fix_illegal_chars("a:b\\c"), "a_b_c");
    }
}
