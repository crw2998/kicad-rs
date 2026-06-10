//! `TITLE_BLOCK` data model (`include/title_block.h`, `common/title_block.cpp`).
//!
//! The stored texts plus `TITLE_BLOCK::Format` are ported; the text-variable
//! resolver and the current-date helpers (wxDateTime-based) are left to the
//! writer / app layers.

use kicad_sexpr::richio::OutputFormatter;

/// Number of comment slots serialized by the file formats.
///
/// `TITLE_BLOCK::Format` (`common/title_block.cpp:31`) iterates comments
/// 0..=8 (`GetComment( ii )` for `ii < 9`).
pub const TITLE_BLOCK_COMMENT_COUNT: usize = 9;

/// `TITLE_BLOCK` — the information shown in the lower right corner of a plot.
///
/// The C++ stores all texts in one `wxArrayString` indexed by `TEXTS_IDX`
/// (title/date/revision/company then comments); the Rust model uses named
/// fields plus a fixed comment array, which round-trips identically.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleBlock {
    pub title: String,
    pub date: String,
    pub revision: String,
    pub company: String,
    /// `GetComment(0..9)`; unset slots are empty strings (matches the C++
    /// `getTbText` returning `m_emptyString` for missing indices).
    pub comments: [String; TITLE_BLOCK_COMMENT_COUNT],
}

impl TitleBlock {
    /// `TITLE_BLOCK::Clear`.
    pub fn clear(&mut self) {
        *self = TitleBlock::default();
    }

    /// `GetComment( aIdx )` — out-of-range returns empty (C++ `getTbText`).
    pub fn comment(&self, idx: usize) -> &str {
        self.comments.get(idx).map(String::as_str).unwrap_or("")
    }

    /// `SetComment( aIdx, ... )`; out-of-range indices are ignored (the C++
    /// grows the array unboundedly but the file format only has 9 slots).
    pub fn set_comment(&mut self, idx: usize, comment: impl Into<String>) {
        if let Some(slot) = self.comments.get_mut(idx) {
            *slot = comment.into();
        }
    }

    /// True when nothing would be serialized (`Format` emits nothing useful).
    pub fn is_empty(&self) -> bool {
        self.title.is_empty()
            && self.date.is_empty()
            && self.revision.is_empty()
            && self.company.is_empty()
            && self.comments.iter().all(String::is_empty)
    }

    /// `TITLE_BLOCK::Format( OUTPUTFORMATTER* )` (`common/title_block.cpp:31`).
    ///
    /// Master emits everything compact (no nest levels); pretty-printing is a
    /// separate pass in the writers.
    pub fn format(&self, f: &mut dyn OutputFormatter) {
        // Don't write the title block information if there is nothing to write.
        if self.is_empty() {
            return;
        }

        f.write_str("(title_block");

        if !self.title.is_empty() {
            let q = f.quotes(&self.title);
            f.write_str(&format!("(title {q})"));
        }

        if !self.date.is_empty() {
            let q = f.quotes(&self.date);
            f.write_str(&format!("(date {q})"));
        }

        if !self.revision.is_empty() {
            let q = f.quotes(&self.revision);
            f.write_str(&format!("(rev {q})"));
        }

        if !self.company.is_empty() {
            let q = f.quotes(&self.company);
            f.write_str(&format!("(company {q})"));
        }

        for ii in 0..TITLE_BLOCK_COMMENT_COUNT {
            if !self.comment(ii).is_empty() {
                let q = f.quotes(self.comment(ii));
                f.write_str(&format!("(comment {} {q})", ii + 1));
            }
        }

        f.write_str(")");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_sexpr::richio::StringFormatter;

    /// Output shape from `common/title_block.cpp:31` (`Quotew` always wraps
    /// in double quotes; comments are 1-based in the file).
    #[test]
    fn format_full() {
        let mut tb = TitleBlock {
            title: "My Board".into(),
            date: "2026-06-10".into(),
            revision: "r1".into(),
            company: "ACME".into(),
            ..TitleBlock::default()
        };
        tb.set_comment(0, "first");
        tb.set_comment(8, "ninth \"quoted\"");

        let mut f = StringFormatter::new();
        tb.format(&mut f);
        assert_eq!(
            f.get_string(),
            "(title_block(title \"My Board\")(date \"2026-06-10\")(rev \"r1\")\
             (company \"ACME\")(comment 1 \"first\")(comment 9 \"ninth \\\"quoted\\\"\"))"
        );
    }

    /// An all-empty title block emits nothing (`title_block.cpp:34-46`).
    #[test]
    fn format_empty_emits_nothing() {
        let tb = TitleBlock::default();
        let mut f = StringFormatter::new();
        tb.format(&mut f);
        assert_eq!(f.get_string(), "");
    }
}
