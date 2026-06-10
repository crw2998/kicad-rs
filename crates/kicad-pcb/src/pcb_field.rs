//! `PCB_FIELD` (`pcbnew/pcb_field.h`) and `FIELD_T`
//! (`include/template_fieldnames.h`).

use crate::pcb_text::PcbText;

/// `FIELD_T` (`template_fieldnames.h:43`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum FieldT {
    /// The field ID hasn't been set yet; user field.
    #[default]
    User = 0,
    Reference = 1,
    Value = 2,
    Footprint = 3,
    Datasheet = 4,
    Description = 5,
    IntersheetRefs = 6,
    SheetName = 7,
    SheetFilename = 8,
    SheetUser = 9,
}

/// `MANDATORY_FIELDS` for footprints (`template_fieldnames.h:57`): the
/// fields every footprint carries.
pub const MANDATORY_FIELDS: [FieldT; 4] = [
    FieldT::Reference,
    FieldT::Value,
    FieldT::Datasheet,
    FieldT::Description,
];

/// `PCB_FIELD` (`pcb_field.h:32`) — a PCB_TEXT with field identity.
#[derive(Debug, Clone, PartialEq)]
pub struct PcbField {
    /// `PCB_TEXT` base.
    pub text: PcbText,
    /// `m_id`.
    pub id: FieldT,
    /// `m_ordinal` — sort order for non-mandatory fields.
    pub ordinal: i32,
    /// `m_name` (empty for mandatory fields; their names are implied).
    pub name: String,
}

impl PcbField {
    /// `PCB_FIELD( FOOTPRINT*, FIELD_T, const wxString& )`.
    pub fn new(id: FieldT, name: impl Into<String>) -> Self {
        PcbField {
            text: PcbText::new_footprint_text(false),
            id,
            ordinal: 0,
            name: name.into(),
        }
    }

    /// `IsReference` / `IsValue` / `IsDatasheet`.
    pub fn is_reference(&self) -> bool {
        self.id == FieldT::Reference
    }

    pub fn is_value(&self) -> bool {
        self.id == FieldT::Value
    }

    pub fn is_datasheet(&self) -> bool {
        self.id == FieldT::Datasheet
    }

    /// `IsMandatory` (`pcb_field.cpp`): one of the four footprint fields.
    pub fn is_mandatory(&self) -> bool {
        MANDATORY_FIELDS.contains(&self.id)
    }

    /// `GetOrdinal` (`pcb_field.h:117`): mandatory fields sort by id.
    pub fn get_ordinal(&self) -> i32 {
        if self.is_mandatory() {
            self.id as i32
        } else {
            self.ordinal
        }
    }

    /// `SetOrdinal` (`pcb_field.h:121`) — forces the field to USER.
    pub fn set_ordinal(&mut self, ordinal: i32) {
        self.id = FieldT::User;
        self.ordinal = ordinal;
    }

    /// `GetCanonicalName` (`pcb_field.cpp`) — non-localized name.
    pub fn canonical_name(&self) -> &str {
        match self.id {
            FieldT::Reference => "Reference",
            FieldT::Value => "Value",
            FieldT::Footprint => "Footprint",
            FieldT::Datasheet => "Datasheet",
            FieldT::Description => "Description",
            _ => &self.name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mandatory_and_ordinal() {
        let f = PcbField::new(FieldT::Reference, "");
        assert!(f.is_mandatory() && f.is_reference());
        assert_eq!(f.get_ordinal(), FieldT::Reference as i32);
        assert_eq!(f.canonical_name(), "Reference");

        let mut f = PcbField::new(FieldT::User, "MPN");
        assert!(!f.is_mandatory());
        f.set_ordinal(42);
        assert_eq!(f.get_ordinal(), 42);
        assert_eq!(f.canonical_name(), "MPN");
    }
}
