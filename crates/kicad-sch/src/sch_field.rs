//! `SCH_FIELD` (`eeschema/sch_field.h`, `eeschema/sch_field.cpp`).
//!
//! A field is an `EDA_TEXT` with a name/id, owned by a symbol, sheet or
//! label.  Rendering, hit-testing and the variable-resolution machinery
//! (`GetShownText`) are deferred; only the serialized state and the
//! name/ordinal semantics the file IO needs are ported.

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_eda::EdaText;

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;
use crate::template_fieldnames::{get_canonical_field_name, get_default_field_name, FieldT};

/// The kind of parent that owns a field — stands in for the C++
/// `m_parent->Type()` checks (`GetName`, `GetDefaultLayer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldParentKind {
    #[default]
    Symbol,
    Sheet,
    Label,
}

/// `SCH_FIELD`.
#[derive(Debug, Clone, PartialEq)]
pub struct SchField {
    /// Flattened `SCH_ITEM` state.
    pub common: SchItemCommon,
    /// Flattened `EDA_TEXT` state.
    pub text: EdaText,
    /// `m_id` (default-ctor `FIELD_T::USER`, `sch_field.cpp:126`).
    pub id: FieldT,
    /// `m_ordinal` — sort order for non-mandatory fields (default 0).
    pub ordinal: i32,
    /// `m_name`.
    pub name: String,
    /// `m_showName` — render the field name in addition to its value
    /// (default false).
    pub show_name: bool,
    /// `m_allowAutoPlace` (default true).
    pub allow_autoplace: bool,
    /// `m_isGeneratedField` — true if the field name is a variable name like
    /// `${DNP}` (default false).  Updated by [`set_name`](Self::set_name).
    pub is_generated_field: bool,
    /// `m_autoAdded` (default false; not serialized).
    pub auto_added: bool,
    /// `m_showInChooser` (default true; not serialized).
    pub show_in_chooser: bool,
    /// What kind of item owns this field (affects name/layer semantics).
    pub parent_kind: FieldParentKind,
}

impl Default for SchField {
    /// `SCH_FIELD::SCH_FIELD()` (`sch_field.cpp:123`): id USER, ordinal 0,
    /// showName false, allowAutoPlace true, isGeneratedField false,
    /// autoAdded false, showInChooser true.  Note the base `SCH_ITEM` ctor
    /// leaves the layer at its `LAYER_WIRE` default until `setId` runs.
    fn default() -> Self {
        SchField {
            common: SchItemCommon::new(SchLayerId::Wire),
            text: EdaText::new(&SCH_IU_SCALE),
            id: FieldT::User,
            ordinal: 0,
            name: String::new(),
            show_name: false,
            allow_autoplace: true,
            is_generated_field: false,
            auto_added: false,
            show_in_chooser: true,
            parent_kind: FieldParentKind::Symbol,
        }
    }
}

impl SchField {
    /// `SCH_FIELD( SCH_ITEM* aParent, FIELD_T aFieldId, const wxString&
    /// aName )` (`sch_field.cpp:138`) — sets the name (default field name
    /// when empty), the id (which also sets the layer) and `visible = true`.
    ///
    /// NOTE(kicad parity): the C++ also pulls the default text size from
    /// `SCHEMATIC_SETTINGS` when parented to a schematic, and assigns the
    /// next user-field ordinal from the parent; the data model leaves both
    /// to the caller (the parser always overwrites them).
    pub fn new(parent_kind: FieldParentKind, field_id: FieldT, name: &str) -> Self {
        let mut field = SchField {
            parent_kind,
            ..SchField::default()
        };

        if !name.is_empty() {
            field.set_name(name);
        } else {
            field.set_name(&get_default_field_name(field_id));
        }

        field.set_id(field_id);
        field.text.visible = true;
        field
    }

    /// `SCH_FIELD::setId( FIELD_T )` (`sch_field.cpp:264`) — also updates
    /// the layer.
    pub fn set_id(&mut self, id: FieldT) {
        self.id = id;
        self.common.layer = self.default_layer();
    }

    /// `SCH_FIELD::GetOrdinal()` (`sch_field.h:138`).
    pub fn get_ordinal(&self) -> i32 {
        if self.is_mandatory() {
            self.id as i32
        } else {
            self.ordinal
        }
    }

    /// `SCH_FIELD::SetOrdinal( int )` (`sch_field.h:142`) — forces the field
    /// to USER.
    pub fn set_ordinal(&mut self, ordinal: i32) {
        self.id = FieldT::User;
        self.ordinal = ordinal;
    }

    /// `SCH_FIELD::SetName( const wxString& )` (`sch_field.cpp:1121`) — sets
    /// `m_isGeneratedField` when the name looks like `${VAR}`, and forces a
    /// generated field's text to its name.
    pub fn set_name(&mut self, name: &str) {
        self.name = name.to_owned();
        self.is_generated_field = is_generated_field_name(name);

        if self.is_generated_field {
            self.text.text = name.to_owned();
        }
    }

    /// `SCH_FIELD::SetText( const wxString& )` (`sch_field.cpp:1131`) —
    /// generated fields refuse text changes; mandatory field text is
    /// trimmed of leading/trailing whitespace.
    pub fn set_text(&mut self, text: &str) {
        if self.is_generated_field {
            return;
        }

        if self.is_mandatory() {
            self.text.text = text.trim().to_owned();
        } else {
            self.text.text = text.to_owned();
        }
    }

    /// `SCH_FIELD::IsMandatory()` (`sch_field.cpp:1501`).
    pub fn is_mandatory(&self) -> bool {
        matches!(
            self.id,
            FieldT::Reference
                | FieldT::Value
                | FieldT::Footprint
                | FieldT::Datasheet
                | FieldT::Description
                | FieldT::SheetName
                | FieldT::SheetFilename
                | FieldT::IntersheetRefs
        )
    }

    /// `SCH_FIELD::GetName( bool aUseDefaultName = true )`
    /// (`sch_field.cpp:1215`), without label-translation special cases.
    pub fn get_name(&self, use_default_name: bool) -> String {
        // NOTE(kicad parity): for label parents the C++ maps "Intersheetrefs"
        // and "Netclass" to translated display names; the data model returns
        // the stored (canonical) name.
        if self.parent_kind == FieldParentKind::Label {
            return self.name.clone();
        }

        if self.is_mandatory() {
            get_canonical_field_name(self.id)
        } else if self.name.is_empty() && use_default_name {
            get_default_field_name(self.id)
        } else {
            self.name.clone()
        }
    }

    /// `SCH_FIELD::GetCanonicalName()` (`sch_field.cpp:1229`).
    pub fn get_canonical_name(&self) -> String {
        if self.parent_kind == FieldParentKind::Label && is_netclass_label_field_name(&self.name) {
            return "Netclass".to_owned();
        }

        if self.is_mandatory() {
            return get_canonical_field_name(self.id);
        }

        self.name.clone()
    }

    /// `SCH_FIELD::IsEmpty()` (`sch_field.h:175`) — whitespace does not
    /// count as non-empty.
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty() && self.text.text.trim().is_empty()
    }

    /// `SCH_FIELD::GetDefaultLayer()` (`sch_field.cpp:460`).
    pub fn default_layer(&self) -> SchLayerId {
        if self.parent_kind == FieldParentKind::Label {
            let canonical = self.get_canonical_name();

            if canonical == "Netclass" || canonical == "Component Class" {
                return SchLayerId::NetclassRefs;
            }
        }

        match self.id {
            FieldT::Reference => SchLayerId::ReferencePart,
            FieldT::Value => SchLayerId::ValuePart,
            FieldT::SheetName => SchLayerId::SheetName,
            FieldT::SheetFilename => SchLayerId::SheetFilename,
            FieldT::SheetUser => SchLayerId::SheetFields,
            FieldT::IntersheetRefs => SchLayerId::IntersheetRefs,
            _ => SchLayerId::Fields,
        }
    }
}

/// `IsGeneratedField( const wxString& )` (`common/common.cpp:460`) — the
/// whole string matches `^\$\{\w*\}$`.
pub fn is_generated_field_name(name: &str) -> bool {
    let Some(inner) = name.strip_prefix("${").and_then(|s| s.strip_suffix('}')) else {
        return false;
    };

    inner.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// `SCH_FIELD::IsNetclassLabelFieldName( const wxString& )`
/// (`sch_field.cpp:108`) — recognise translated forms of the directive-label
/// "Netclass" field name written by older / cross-locale versions.
pub fn is_netclass_label_field_name(name: &str) -> bool {
    if name == "Netclass" {
        return true;
    }

    // Translations of "Net Class" (sch_field.cpp:60).
    const TRANSLATIONS: [&str; 40] = [
        "Net Class",
        "صنف الشبكة",       // ar
        "Верига Клас",      // bg
        "Classe de xarxa",  // ca
        "Třídy spojů",      // cs
        "Netklasse",        // da, nl
        "Netzklasse",       // de
        "Κλάση Δικτύου",    // el
        "Clase de red",     // es, es_MX
        "Ühendusniidiklass", // et
        "Verkkoluokka",     // fi
        "Classe d'Equipot", // fr
        "מחלקת רשת",        // he
        "नेट क्लास",          // hi
        "Hálózatosztály",   // hu
        "Kelas Net",        // id
        "Netclass",         // it, ro (same as canonical)
        "ネットクラス",      // ja
        "ქსელის კლასი",     // ka
        "네트 클래스",       // ko
        "Grandinių klasė",  // lt
        "Tīklu klase",      // lv
        "Nettklasse",       // no
        "Klasy sieci",      // pl
        "Classes da rede",  // pt_BR
        "Classe de Rede",   // pt
        "Класс цепей",      // ru
        "Triedy spojov",    // sk
        "Razred vozlišča",  // sl
        "Класа везе",       // sr
        "Nätklass",         // sv
        "நிகர வகுப்பு",       // ta
        "నెట్ క్లాస్",          // te
        "เน็ตคลาส",          // th
        "Ağ Sınıfı",        // tr
        "Клас зв'язків",    // uk
        "Lớp mạng",         // vi
        "网络类",            // zh_CN
        "網路類",            // zh_TW
        "Net Class",        // duplicate guard (keeps array size stable)
    ];

    TRANSLATIONS.contains(&name)
}

/// `NextFieldOrdinal( const std::vector<SCH_FIELD>& )` (`sch_field.h:370`).
pub fn next_field_ordinal(fields: &[SchField]) -> i32 {
    let mut ordinal = 42; // Arbitrarily larger than any mandatory FIELD_T id

    for field in fields {
        ordinal = ordinal.max(field.get_ordinal() + 1);
    }

    ordinal
}

/// `FindField( fields, FIELD_T )` (`sch_field.h:381`).
pub fn find_field_by_id(fields: &[SchField], field_id: FieldT) -> Option<&SchField> {
    fields.iter().find(|f| f.id == field_id)
}

/// `FindField( fields, const wxString& )` (`sch_field.h:400`).
pub fn find_field_by_name<'a>(fields: &'a [SchField], name: &str) -> Option<&'a SchField> {
    fields.iter().find(|f| f.get_name(true) == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_eda::DEFAULT_SIZE_TEXT;

    #[test]
    fn default_field_state() {
        // sch_field.cpp:123 (default ctor member init list)
        let f = SchField::default();
        assert_eq!(f.id, FieldT::User);
        assert_eq!(f.ordinal, 0);
        assert!(!f.show_name);
        assert!(f.allow_autoplace);
        assert!(!f.is_generated_field);
        assert!(!f.auto_added);
        assert!(f.show_in_chooser);
        // EDA_TEXT( schIUScale, wxEmptyString ): 50 mil square text.
        let mils50 = SCH_IU_SCALE.mils_to_iu(DEFAULT_SIZE_TEXT);
        assert_eq!(f.text.attrs.size.x, mils50);
        assert_eq!(f.text.attrs.size.y, mils50);
    }

    #[test]
    fn named_ctor_sets_layer_and_visibility() {
        // sch_field.cpp:138
        let f = SchField::new(FieldParentKind::Symbol, FieldT::Reference, "");
        assert_eq!(f.name, "Reference");
        assert_eq!(f.common.layer, SchLayerId::ReferencePart);
        assert!(f.text.visible);

        let f = SchField::new(FieldParentKind::Symbol, FieldT::Value, "");
        assert_eq!(f.common.layer, SchLayerId::ValuePart);

        let f = SchField::new(FieldParentKind::Symbol, FieldT::Footprint, "");
        assert_eq!(f.common.layer, SchLayerId::Fields);

        let f = SchField::new(FieldParentKind::Sheet, FieldT::SheetName, "");
        assert_eq!(f.name, "Sheetname");
        assert_eq!(f.common.layer, SchLayerId::SheetName);
    }

    #[test]
    fn ordinal_semantics() {
        // sch_field.h:138-146
        let mut f = SchField::new(FieldParentKind::Symbol, FieldT::Datasheet, "");
        assert!(f.is_mandatory());
        assert_eq!(f.get_ordinal(), FieldT::Datasheet as i32);

        f.set_ordinal(99);
        assert_eq!(f.id, FieldT::User);
        assert_eq!(f.get_ordinal(), 99);
    }

    #[test]
    fn next_ordinal_starts_at_42() {
        // sch_field.h:370-378
        let fields = vec![SchField::new(FieldParentKind::Symbol, FieldT::Reference, "")];
        assert_eq!(next_field_ordinal(&fields), 42);

        let mut user = SchField::new(FieldParentKind::Symbol, FieldT::User, "MPN");
        user.set_ordinal(50);
        let fields = vec![user];
        assert_eq!(next_field_ordinal(&fields), 51);
    }

    #[test]
    fn generated_field_detection() {
        // common.cpp:460 regex ^\$\{\w*\}$
        assert!(is_generated_field_name("${DNP}"));
        assert!(is_generated_field_name("${}"));
        assert!(!is_generated_field_name("${A B}"));
        assert!(!is_generated_field_name("${A}x"));
        assert!(!is_generated_field_name("DNP"));

        let mut f = SchField::default();
        f.set_name("${DNP}");
        assert!(f.is_generated_field);
        // Generated fields force text == name and refuse SetText.
        assert_eq!(f.text.text, "${DNP}");
        f.set_text("other");
        assert_eq!(f.text.text, "${DNP}");

        f.set_name("MPN");
        assert!(!f.is_generated_field);
    }

    #[test]
    fn mandatory_field_text_is_trimmed() {
        // sch_field.cpp:1138
        let mut f = SchField::new(FieldParentKind::Symbol, FieldT::Value, "");
        f.set_text("  10k  ");
        assert_eq!(f.text.text, "10k");

        let mut user = SchField::new(FieldParentKind::Symbol, FieldT::User, "Note");
        user.set_text("  spacey  ");
        assert_eq!(user.text.text, "  spacey  ");
    }

    #[test]
    fn netclass_translations_recognised() {
        // sch_field.cpp:108
        assert!(is_netclass_label_field_name("Netclass"));
        assert!(is_netclass_label_field_name("Net Class"));
        assert!(is_netclass_label_field_name("Netzklasse"));
        assert!(is_netclass_label_field_name("ネットクラス"));
        assert!(!is_netclass_label_field_name("NotANetclass"));
    }

    #[test]
    fn is_empty_trims_whitespace() {
        // sch_field.h:175
        let mut f = SchField {
            name: "  ".to_owned(),
            ..SchField::default()
        };
        f.text.text = "\t".to_owned();
        assert!(f.is_empty());
        f.text.text = "x".to_owned();
        assert!(!f.is_empty());
    }
}
