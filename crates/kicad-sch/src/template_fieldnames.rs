//! `FIELD_T` and the default field names (`include/template_fieldnames.h`,
//! `common/template_fieldnames.cpp`).
//!
//! Only the canonical (non-translated) names are ported; translation is a UI
//! concern.

/// `FIELD_T` (`template_fieldnames.h:43`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(i32)]
pub enum FieldT {
    /// The field ID hasn't been set yet; field is invalid.
    User = 0,
    /// Field Reference of part, i.e. "IC21".
    Reference = 1,
    /// Field Value of part, i.e. "3.3K".
    Value = 2,
    /// Field Name Module PCB, i.e. "16DIP300".
    Footprint = 3,
    /// Name of datasheet.
    Datasheet = 4,
    /// Field Description of part.
    Description = 5,
    /// Global label cross-reference page numbers.
    IntersheetRefs = 6,
    SheetName = 7,
    SheetFilename = 8,
    SheetUser = 9,
}

/// `MANDATORY_FIELDS` (`template_fieldnames.h:57`).
pub const MANDATORY_FIELDS: [FieldT; 5] = [
    FieldT::Reference,
    FieldT::Value,
    FieldT::Footprint,
    FieldT::Datasheet,
    FieldT::Description,
];

/// `GLOBALLABEL_MANDATORY_FIELDS` (`template_fieldnames.h:63`).
pub const GLOBALLABEL_MANDATORY_FIELDS: [FieldT; 1] = [FieldT::IntersheetRefs];

/// `SHEET_MANDATORY_FIELDS` (`template_fieldnames.h:65`).
pub const SHEET_MANDATORY_FIELDS: [FieldT; 2] = [FieldT::SheetName, FieldT::SheetFilename];

/// `GetDefaultFieldName( FIELD_T, false /* !DO_TRANSLATE */ )`
/// (`template_fieldnames.cpp:55`) — canonical branch only.
pub fn get_default_field_name(field_id: FieldT) -> String {
    match field_id {
        FieldT::Reference => "Reference".to_owned(),
        FieldT::Value => "Value".to_owned(),
        FieldT::Footprint => "Footprint".to_owned(),
        FieldT::Datasheet => "Datasheet".to_owned(),
        FieldT::Description => "Description".to_owned(),
        FieldT::SheetName => "Sheetname".to_owned(),
        FieldT::SheetFilename => "Sheetfile".to_owned(),
        FieldT::IntersheetRefs => "Intersheetrefs".to_owned(),
        // NOTE(kicad parity): the C++ default branch returns
        // `GetUserFieldName( 42, … )`, i.e. literally "Field42".
        _ => get_user_field_name(42),
    }
}

/// `GetUserFieldName( int, false )` (`template_fieldnames.cpp:90`).
pub fn get_user_field_name(field_ndx: i32) -> String {
    format!("Field{field_ndx}")
}

/// `GetCanonicalFieldName( FIELD_T )` (`template_fieldnames.h:85`).
pub fn get_canonical_field_name(field_type: FieldT) -> String {
    get_default_field_name(field_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_field_names() {
        // template_fieldnames.cpp:35-43
        assert_eq!(get_canonical_field_name(FieldT::Reference), "Reference");
        assert_eq!(get_canonical_field_name(FieldT::Value), "Value");
        assert_eq!(get_canonical_field_name(FieldT::Footprint), "Footprint");
        assert_eq!(get_canonical_field_name(FieldT::Datasheet), "Datasheet");
        assert_eq!(get_canonical_field_name(FieldT::Description), "Description");
        assert_eq!(get_canonical_field_name(FieldT::SheetName), "Sheetname");
        assert_eq!(get_canonical_field_name(FieldT::SheetFilename), "Sheetfile");
        assert_eq!(
            get_canonical_field_name(FieldT::IntersheetRefs),
            "Intersheetrefs"
        );
        // C++ oddity: USER (and SHEET_USER) fall through to "Field42".
        assert_eq!(get_canonical_field_name(FieldT::User), "Field42");
    }

    #[test]
    fn user_field_name_format() {
        assert_eq!(get_user_field_name(7), "Field7");
    }
}
