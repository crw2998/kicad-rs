//! `LIB_SYMBOL` (`eeschema/lib_symbol.h`, `eeschema/lib_symbol.cpp`).
//!
//! The C++ keeps a parent `weak_ptr` for derived symbols; the Rust model
//! stores the parent *name* (`m_parentName`, what the file format stores as
//! `(extends …)`) and leaves resolution/flattening to the library container.

use std::collections::{BTreeMap, BTreeSet};

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_eda::{EmbeddedFiles, LibId};

use crate::layer_ids::SchLayerId;
use crate::sch_field::{next_field_ordinal, FieldParentKind, SchField};
use crate::sch_item::SchItemCommon;
use crate::sch_pin::{SchPin, DEFAULT_PIN_NAME_OFFSET};
use crate::sch_shape::SchShape;
use crate::sch_text::SchText;
use crate::sch_textbox::SchTextBox;
use crate::symbol::SymbolCommon;
use crate::template_fieldnames::FieldT;

/// `LIBRENTRYOPTIONS` (`lib_symbol.h:57`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibSymbolOptions {
    /// `ENTRY_NORMAL` — a standard symbol.
    #[default]
    Normal,
    /// `ENTRY_GLOBAL_POWER` — a power symbol.
    GlobalPower,
    /// `ENTRY_LOCAL_POWER` — a sheet-local power symbol.
    LocalPower,
}

/// A non-field drawing owned by a `LIB_SYMBOL` (`LIB_ITEMS_CONTAINER`,
/// `lib_symbol.h:52`).  Each variant carries its own `unit` / `body_style`
/// in its embedded [`SchItemCommon`].
#[derive(Debug, Clone)]
pub enum LibSymbolDrawing {
    Pin(SchPin),
    Shape(SchShape),
    Text(SchText),
    TextBox(SchTextBox),
}

impl LibSymbolDrawing {
    /// Access the shared item state regardless of variant.
    pub fn common(&self) -> &SchItemCommon {
        match self {
            LibSymbolDrawing::Pin(p) => &p.common,
            LibSymbolDrawing::Shape(s) => &s.common,
            LibSymbolDrawing::Text(t) => &t.common,
            LibSymbolDrawing::TextBox(t) => &t.shape.common,
        }
    }
}

/// `LIB_SYMBOL_UNIT` (`lib_symbol.h:68`) — key for grouping drawings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LibSymbolUnitKey {
    pub unit: i32,
    pub body_style: i32,
}

/// `LIB_SYMBOL`.
#[derive(Debug, Clone)]
pub struct LibSymbol {
    /// Flattened `SCH_ITEM` state (uuid; layer is irrelevant for a library
    /// symbol and stays at the `SCH_ITEM` ctor default).
    pub common: SchItemCommon,
    /// Flattened `SYMBOL` state (transform unused for library symbols).
    pub symbol: SymbolCommon,
    /// `m_name`.
    pub name: String,
    /// `m_libId`.
    pub lib_id: LibId,
    /// `m_parentName` — name of the parent symbol (`(extends …)`); empty
    /// for a root symbol.
    pub parent_name: String,
    /// `m_unitCount` — number of units (parts) per package (ctor default 1).
    pub unit_count: i32,
    /// `m_unitsLocked` — true when units are NOT interchangeable (ctor
    /// default false).
    pub units_locked: bool,
    /// `m_demorgan` — true when there are exactly the two De Morgan body
    /// styles (ctor default false).
    pub demorgan: bool,
    /// `m_bodyStyleNames` — custom body style names (version 20250827+).
    pub body_style_names: Vec<String>,
    /// `m_unitDisplayNames`.
    pub unit_display_names: BTreeMap<i32, String>,
    /// `m_options` (ctor default `ENTRY_NORMAL`).
    pub options: LibSymbolOptions,
    /// The `SCH_FIELD`s from `m_drawings[SCH_FIELD_T]`.
    pub fields: Vec<SchField>,
    /// The non-field items from `m_drawings` (pins, shapes, text,
    /// textboxes), in file order.
    pub drawings: Vec<LibSymbolDrawing>,
    /// `m_keyWords`.
    pub key_words: String,
    /// `m_fpFilters`.
    pub fp_filters: Vec<String>,
    /// `m_jumperPinGroups` — sets of pin numbers treated as internally
    /// connected.
    pub jumper_pin_groups: Vec<BTreeSet<String>>,
    /// `m_duplicatePinNumbersAreJumpers` (ctor default false).
    pub duplicate_pin_numbers_are_jumpers: bool,
    /// `EMBEDDED_FILES` base class.
    pub embedded_files: EmbeddedFiles,
}

impl LibSymbol {
    /// `LIB_SYMBOL::LIB_SYMBOL( const wxString&, LIB_SYMBOL*,
    /// LEGACY_SYMBOL_LIB* )` (`lib_symbol.cpp:226`): unit count 1, normal,
    /// not unit-locked, no De Morgan, pin name offset 20 mils, and the five
    /// mandatory fields with reference/value visible and
    /// footprint/datasheet/description hidden.
    pub fn new(name: &str) -> Self {
        let add_field = |id: FieldT, visible: bool| {
            let mut field = SchField::new(FieldParentKind::Symbol, id, "");
            field.text.visible = visible;
            field
        };

        let fields = vec![
            add_field(FieldT::Reference, true),
            add_field(FieldT::Value, true),
            add_field(FieldT::Footprint, false),
            add_field(FieldT::Datasheet, false),
            add_field(FieldT::Description, false),
        ];

        LibSymbol {
            common: SchItemCommon::new(SchLayerId::Wire),
            symbol: SymbolCommon {
                pin_name_offset: SCH_IU_SCALE.mils_to_iu(DEFAULT_PIN_NAME_OFFSET),
                ..SymbolCommon::default()
            },
            name: name.to_owned(),
            lib_id: LibId::new("", name),
            parent_name: String::new(),
            unit_count: 1,
            units_locked: false,
            demorgan: false,
            body_style_names: Vec::new(),
            unit_display_names: BTreeMap::new(),
            options: LibSymbolOptions::Normal,
            fields,
            drawings: Vec::new(),
            key_words: String::new(),
            fp_filters: Vec::new(),
            jumper_pin_groups: Vec::new(),
            duplicate_pin_numbers_are_jumpers: false,
            embedded_files: EmbeddedFiles::default(),
        }
    }

    /// `LIB_SYMBOL::SetName` (`lib_symbol.cpp:482`) — also updates the
    /// LIB_ID item name.
    pub fn set_name(&mut self, name: &str) {
        self.name = name.to_owned();
        self.lib_id.item_name = name.to_owned();
    }

    /// `LIB_SYMBOL::IsRoot()` — no derivation (`lib_symbol.h:199`).
    pub fn is_root(&self) -> bool {
        self.parent_name.is_empty()
    }

    /// `LIB_SYMBOL::IsDerived()` (`lib_symbol.h:200`).
    pub fn is_derived(&self) -> bool {
        !self.parent_name.is_empty()
    }

    /// `LIB_SYMBOL::IsGlobalPower()` (`lib_symbol.cpp:758`), local data only
    /// (derived symbols must be resolved by the caller).
    pub fn is_global_power(&self) -> bool {
        self.options == LibSymbolOptions::GlobalPower
    }

    /// `LIB_SYMBOL::IsLocalPower()` (`lib_symbol.cpp:727`).
    pub fn is_local_power(&self) -> bool {
        self.options == LibSymbolOptions::LocalPower
    }

    /// `LIB_SYMBOL::IsPower()` (`lib_symbol.cpp:772`).
    pub fn is_power(&self) -> bool {
        self.is_global_power() || self.is_local_power()
    }

    /// `LIB_SYMBOL::IsNormal()` (`lib_symbol.cpp:795`).
    pub fn is_normal(&self) -> bool {
        self.options == LibSymbolOptions::Normal
    }

    /// `LIB_SYMBOL::IsMultiUnit()` (`lib_symbol.h:771`).
    pub fn is_multi_unit(&self) -> bool {
        self.unit_count > 1
    }

    /// `LIB_SYMBOL::GetBodyStyleCount()` (`lib_symbol.h:777`).
    pub fn body_style_count(&self) -> i32 {
        if self.demorgan {
            2
        } else {
            std::cmp::max(1, self.body_style_names.len() as i32)
        }
    }

    /// `LIB_SYMBOL::IsMultiBodyStyle()` (`lib_symbol.h:775`).
    pub fn is_multi_body_style(&self) -> bool {
        self.body_style_count() > 1
    }

    /// `LIB_SYMBOL::GetNextFieldOrdinal()` (`lib_symbol.cpp`).
    pub fn next_field_ordinal(&self) -> i32 {
        next_field_ordinal(&self.fields)
    }

    /// `FindField`-style lookup by field id.
    pub fn field(&self, id: FieldT) -> Option<&SchField> {
        self.fields.iter().find(|f| f.id == id)
    }

    /// Mutable lookup by field id.
    pub fn field_mut(&mut self, id: FieldT) -> Option<&mut SchField> {
        self.fields.iter_mut().find(|f| f.id == id)
    }

    /// `LIB_SYMBOL::GetGraphicalPins( int aUnit = 0, int aBodyStyle = 0 )`
    /// (`lib_symbol.cpp`): unit 0 / body style 0 act as wildcards, as does
    /// an item with unit/body-style 0.
    pub fn graphical_pins(&self, unit: i32, body_style: i32) -> Vec<&SchPin> {
        self.drawings
            .iter()
            .filter_map(|d| match d {
                LibSymbolDrawing::Pin(p) => Some(p),
                _ => None,
            })
            .filter(|p| {
                (unit == 0 || p.common.unit == 0 || unit == p.common.unit)
                    && (body_style == 0
                        || p.common.body_style == 0
                        || body_style == p.common.body_style)
            })
            .collect()
    }

    /// `LIB_SYMBOL::GetUnitDrawItems( int aUnit, int aBodyStyle )`
    /// (`lib_symbol.cpp:1966`) — note the *exact*-match semantics, which
    /// differ from `GetGraphicalPins`: `-1` is the wildcard here.
    pub fn unit_drawings(&self, unit: i32, body_style: i32) -> Vec<&LibSymbolDrawing> {
        self.drawings
            .iter()
            .filter(|d| {
                let item = d.common();
                (body_style == -1 && item.unit == unit)
                    || (unit == -1 && item.body_style == body_style)
                    || (unit == item.unit && body_style == item.body_style)
            })
            .collect()
    }

    /// `LIB_SYMBOL::LetterSubReference( int aUnit, wxChar aInitialLetter )`
    /// (`lib_symbol.cpp:826`) — unit number → letter suffix (A…Z, AA…).
    pub fn letter_sub_reference(unit: i32, initial_letter: char) -> String {
        let mut suffix = String::new();
        let mut unit = unit;

        loop {
            let u = (unit - 1).rem_euclid(26);
            let letter = char::from_u32(initial_letter as u32 + u as u32).unwrap_or('?');
            suffix.insert(0, letter);
            unit = (unit - u) / 26;

            if unit <= 0 {
                break;
            }
        }

        suffix
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin_type::ElectricalPinType;

    /// Ported from `qa/tests/eeschema/test_lib_part.cpp` DefaultProperties /
    /// DefaultDrawings / DefaultFields.
    #[test]
    fn default_properties() {
        let part = LibSymbol::new("part_name");
        assert_eq!(part.name, "part_name");
        assert!(part.is_root());
        assert!(!part.is_derived());
        assert_eq!(part.unit_count, 1);
        assert!(!part.is_multi_unit());
        assert!(!part.demorgan);
        assert!(part.is_normal());
        assert!(!part.is_power());

        // Five mandatory fields, no graphical items.
        assert_eq!(part.fields.len(), 5);
        assert!(part.drawings.is_empty());
        assert_eq!(part.graphical_pins(0, 0).len(), 0);

        // Field ids/names per lib_symbol.cpp:246-251.
        let expect = [
            (FieldT::Reference, "Reference", true),
            (FieldT::Value, "Value", true),
            (FieldT::Footprint, "Footprint", false),
            (FieldT::Datasheet, "Datasheet", false),
            (FieldT::Description, "Description", false),
        ];
        for (i, (id, name, visible)) in expect.iter().enumerate() {
            assert_eq!(part.fields[i].id, *id);
            assert_eq!(part.fields[i].get_name(true), *name);
            assert_eq!(part.fields[i].text.visible, *visible);
        }

        // LIB_SYMBOL ctor: pin name offset 20 mils (lib_symbol.cpp:233).
        assert_eq!(
            part.symbol.pin_name_offset,
            SCH_IU_SCALE.mils_to_iu(DEFAULT_PIN_NAME_OFFSET)
        );
    }

    /// Ported from test_lib_part.cpp SubReference (lib_symbol.cpp:826).
    #[test]
    fn letter_sub_reference_cases() {
        let cases: [(i32, &str); 10] = [
            (1, "A"),
            (2, "B"),
            (26, "Z"),
            (27, "AA"),
            (28, "AB"),
            (53, "BA"),
            (79, "CA"),
            (105, "DA"),
            (131, "EA"),
            (157, "FA"),
        ];
        for (unit, expected) in cases {
            assert_eq!(LibSymbol::letter_sub_reference(unit, 'A'), expected);
        }
        assert_eq!(LibSymbol::letter_sub_reference(1, 'a'), "a");
    }

    /// Ported from test_lib_part.cpp GetUnitItems (lib_symbol.cpp:1966).
    #[test]
    fn unit_drawings_filtering() {
        let mut part = LibSymbol::new("part");
        assert!(part.unit_drawings(1, 1).is_empty());

        // Pin on unit 0 / body style 0 matches everything by exact-match
        // rules only through the wildcard arms.
        let mut pin = SchPin::new_lib_pin();
        pin.pin_type = ElectricalPinType::Input;
        part.drawings.push(LibSymbolDrawing::Pin(pin));

        assert_eq!(part.unit_drawings(0, 0).len(), 1);
        assert_eq!(part.unit_drawings(1, -1).len(), 0);
        assert_eq!(part.unit_drawings(-1, 1).len(), 0);

        // Move the pin to unit 1, common body style.
        if let LibSymbolDrawing::Pin(p) = &mut part.drawings[0] {
            p.common.unit = 1;
        }
        assert_eq!(part.unit_drawings(1, -1).len(), 1);

        // Set body style 1 too.
        if let LibSymbolDrawing::Pin(p) = &mut part.drawings[0] {
            p.common.body_style = 1;
        }
        assert_eq!(part.unit_drawings(1, 1).len(), 1);
        assert_eq!(part.unit_drawings(2, 1).len(), 0);
    }

    #[test]
    fn body_style_count_rules() {
        // lib_symbol.h:777
        let mut part = LibSymbol::new("p");
        assert_eq!(part.body_style_count(), 1);
        assert!(!part.is_multi_body_style());

        part.demorgan = true;
        assert_eq!(part.body_style_count(), 2);

        part.demorgan = false;
        part.body_style_names = vec!["a".into(), "b".into(), "c".into()];
        assert_eq!(part.body_style_count(), 3);
        assert!(part.is_multi_body_style());
    }

    #[test]
    fn set_name_updates_lib_id() {
        let mut part = LibSymbol::new("old");
        assert_eq!(part.lib_id.item_name, "old");
        part.set_name("new");
        assert_eq!(part.name, "new");
        assert_eq!(part.lib_id.item_name, "new");
    }
}
