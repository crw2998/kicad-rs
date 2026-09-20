//! `SCH_PIN` (`eeschema/sch_pin.h`, `eeschema/sch_pin.cpp`) and the pin
//! default-size constants (`eeschema/default_values.h`).
//!
//! The same class models both a pin *of a `LIB_SYMBOL`* (full data) and a
//! pin *of a placed `SCH_SYMBOL`* (sparse data — `Option` fields — resolved
//! through the corresponding library pin).  The C++ resolves through the
//! `m_libPin` pointer; the Rust port passes the library pin into the
//! `resolved_*` helpers instead.

use std::collections::BTreeMap;

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::pin_type::{ElectricalPinType, GraphicPinShape, PinOrientation};
use crate::sch_item::SchItemCommon;

/// `DEFAULT_PIN_LENGTH` (`default_values.h:39`) — mils.
pub const DEFAULT_PIN_LENGTH: i32 = 100;
/// `DEFAULT_PINNUM_SIZE` (`default_values.h:42`) — mils.
pub const DEFAULT_PINNUM_SIZE: i32 = 50;
/// `DEFAULT_PINNAME_SIZE` (`default_values.h:45`) — mils.
pub const DEFAULT_PINNAME_SIZE: i32 = 50;
/// `DEFAULT_PIN_NAME_OFFSET` (`default_values.h:78`) — mils; offset of the
/// pin name from the end of the pin.
pub const DEFAULT_PIN_NAME_OFFSET: i32 = 20;

/// `SCH_PIN::ALT` (`sch_pin.h:43`) — an alternate pin function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinAlt {
    /// `m_Name`.
    pub name: String,
    /// `m_Shape` — shape drawn around the pin.
    pub shape: GraphicPinShape,
    /// `m_Type` — electrical type.
    pub pin_type: ElectricalPinType,
}

/// `SCH_PIN`.
#[derive(Debug, Clone, PartialEq)]
pub struct SchPin {
    /// Flattened `SCH_ITEM` state (`m_layer` is `LAYER_DEVICE` for library
    /// pins, `LAYER_PIN` for instance pins).
    pub common: SchItemCommon,
    /// `m_alternates` — map of alternate name → [`PinAlt`] (only valid for
    /// pins in `LIB_SYMBOL`s).  `BTreeMap` mirrors the sorted `std::map`.
    pub alternates: BTreeMap<String, PinAlt>,
    /// `m_position`.
    pub position: Vector2I,
    /// `m_length` — `None` on instance pins (inherit from the library pin).
    pub length: Option<i32>,
    /// `m_orientation`.
    pub orientation: PinOrientation,
    /// `m_shape`.
    pub shape: GraphicPinShape,
    /// `m_type`.
    pub pin_type: ElectricalPinType,
    /// `m_hidden` — `None` on instance pins.
    pub hidden: Option<bool>,
    /// `m_name`.
    pub name: String,
    /// `m_number`.
    pub number: String,
    /// `m_numTextSize`.
    pub num_text_size: Option<i32>,
    /// `m_nameTextSize`.
    pub name_text_size: Option<i32>,
    /// `m_alt` — the currently selected alternate on an instance pin.
    pub alt: String,
}

impl Default for SchPin {
    fn default() -> Self {
        SchPin::new_lib_pin()
    }
}

impl SchPin {
    /// `SCH_PIN::SCH_PIN( LIB_SYMBOL* )` (`sch_pin.cpp:123`): length 100
    /// mils, orientation RIGHT, shape LINE, type UNSPECIFIED, visible, num
    /// and name text size 50 mils, layer `LAYER_DEVICE`.
    ///
    /// NOTE(kicad parity): the C++ ctor then overrides length/text sizes
    /// from `SYMBOL_EDITOR_SETTINGS` when running inside the app; the data
    /// model keeps the hard defaults.
    pub fn new_lib_pin() -> Self {
        SchPin {
            common: SchItemCommon::with_unit(SchLayerId::Device, 0, 0),
            alternates: BTreeMap::new(),
            position: Vector2I::new(0, 0),
            length: Some(SCH_IU_SCALE.mils_to_iu(DEFAULT_PIN_LENGTH)),
            orientation: PinOrientation::Right,
            shape: GraphicPinShape::Line,
            pin_type: ElectricalPinType::Unspecified,
            hidden: Some(false),
            name: String::new(),
            number: String::new(),
            num_text_size: Some(SCH_IU_SCALE.mils_to_iu(DEFAULT_PINNUM_SIZE)),
            name_text_size: Some(SCH_IU_SCALE.mils_to_iu(DEFAULT_PINNAME_SIZE)),
            alt: String::new(),
        }
    }

    /// `SCH_PIN::SCH_PIN( SCH_SYMBOL*, const wxString& aNumber, const
    /// wxString& aAlt, const KIID& )` (`sch_pin.cpp:188`) — the sparse
    /// "proxy" pin the schematic file stores for a placed symbol: number +
    /// selected alternate + uuid; everything else inherits from the library
    /// pin.  Layer `LAYER_PIN`.
    pub fn new_symbol_pin(number: &str, alt: &str, uuid: kicad_core::kiid::Kiid) -> Self {
        let mut common = SchItemCommon::new(SchLayerId::Pin);
        common.uuid = uuid;

        SchPin {
            common,
            alternates: BTreeMap::new(),
            position: Vector2I::new(0, 0),
            length: None,
            orientation: PinOrientation::Inherit,
            shape: GraphicPinShape::Inherit,
            pin_type: ElectricalPinType::Inherit,
            hidden: None,
            name: String::new(),
            number: number.to_owned(),
            num_text_size: None,
            name_text_size: None,
            alt: alt.to_owned(),
        }
    }

    /// `SCH_PIN::SetName( const wxString& )` (`sch_pin.cpp:503`) — pin name
    /// strings do not support spaces (replaced by underscores).
    pub fn set_name(&mut self, name: &str) {
        self.name = name.replace(' ', "_");
    }

    /// `SCH_PIN::SetNumber( const wxString& )` (`sch_pin.cpp`, same rule as
    /// names: no spaces).
    pub fn set_number(&mut self, number: &str) {
        self.number = number.replace(' ', "_");
    }

    /// `SCH_PIN::SetAlt( const wxString& )` (`sch_pin.cpp:518`) applied
    /// against the library pin: setting the alternate to the empty string
    /// or the base name (or an unknown alternate) clears it.
    pub fn set_alt(&mut self, alt: &str, lib_pin: Option<&SchPin>) {
        let Some(lib_pin) = lib_pin else {
            self.alt = String::new();
            return;
        };

        if alt.is_empty() || alt == lib_pin.name || !lib_pin.alternates.contains_key(alt) {
            self.alt = String::new();
            return;
        }

        self.alt = alt.to_owned();
    }

    /// `SCH_PIN::GetOrientation()` (`sch_pin.cpp:344`) — resolve INHERIT
    /// through the library pin.
    ///
    /// **Never returns [`PinOrientation::Inherit`]**: an unresolvable
    /// orientation falls back to `Right`, exactly as the C++ does.  Match on
    /// the result of this, not on `self.orientation` — see the
    /// [`PinOrientation`] type docs.  (Rust still forces an `Inherit` arm,
    /// because the return type is the same enum; `unreachable!()` is the
    /// correct body for it.)
    pub fn resolved_orientation(&self, lib_pin: Option<&SchPin>) -> PinOrientation {
        if self.orientation == PinOrientation::Inherit {
            match lib_pin {
                Some(lp) => lp.resolved_orientation(None),
                None => PinOrientation::Right,
            }
        } else {
            self.orientation
        }
    }

    /// `SCH_PIN::GetShape()` (`sch_pin.cpp:358`) — an active alternate
    /// overrides the shape.
    pub fn resolved_shape(&self, lib_pin: Option<&SchPin>) -> GraphicPinShape {
        if !self.alt.is_empty() {
            match lib_pin.and_then(|lp| lp.alternates.get(&self.alt)) {
                Some(alt) => alt.shape,
                None => GraphicPinShape::Line,
            }
        } else if self.shape == GraphicPinShape::Inherit {
            match lib_pin {
                Some(lp) => lp.resolved_shape(None),
                None => GraphicPinShape::Line,
            }
        } else {
            self.shape
        }
    }

    /// `SCH_PIN::GetType()` (`sch_pin.cpp:393`) — an active alternate
    /// overrides the electrical type.
    pub fn resolved_type(&self, lib_pin: Option<&SchPin>) -> ElectricalPinType {
        if !self.alt.is_empty() {
            match lib_pin.and_then(|lp| lp.alternates.get(&self.alt)) {
                Some(alt) => alt.pin_type,
                None => ElectricalPinType::Unspecified,
            }
        } else if self.pin_type == ElectricalPinType::Inherit {
            match lib_pin {
                Some(lp) => lp.resolved_type(None),
                None => ElectricalPinType::Unspecified,
            }
        } else {
            self.pin_type
        }
    }

    /// `SCH_PIN::GetLength()` (`sch_pin.cpp:379`).
    pub fn resolved_length(&self, lib_pin: Option<&SchPin>) -> i32 {
        match self.length {
            Some(len) => len,
            None => lib_pin.map_or(0, |lp| lp.resolved_length(None)),
        }
    }

    /// `SCH_PIN::IsVisible()` (`sch_pin.cpp:471`).
    pub fn resolved_visible(&self, lib_pin: Option<&SchPin>) -> bool {
        match self.hidden {
            Some(hidden) => !hidden,
            None => lib_pin.is_none_or(|lp| lp.resolved_visible(None)),
        }
    }

    /// `SCH_PIN::GetName()` (`sch_pin.cpp:485`) — the active alternate name
    /// wins, otherwise the base name (resolved through the library pin).
    pub fn resolved_name<'a>(&'a self, lib_pin: Option<&'a SchPin>) -> &'a str {
        if !self.alt.is_empty() {
            return &self.alt;
        }

        self.base_name(lib_pin)
    }

    /// `SCH_PIN::GetBaseName()` (`sch_pin.cpp:494`).
    pub fn base_name<'a>(&'a self, lib_pin: Option<&'a SchPin>) -> &'a str {
        match lib_pin {
            Some(lp) => lp.base_name(None),
            None => &self.name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_core::kiid::Kiid;

    /// Defaults from `SCH_PIN::SCH_PIN( LIB_SYMBOL* )` (`sch_pin.cpp:123`).
    #[test]
    fn lib_pin_defaults() {
        let pin = SchPin::new_lib_pin();
        assert_eq!(pin.length, Some(SCH_IU_SCALE.mils_to_iu(100)));
        assert_eq!(pin.orientation, PinOrientation::Right);
        assert_eq!(pin.shape, GraphicPinShape::Line);
        assert_eq!(pin.pin_type, ElectricalPinType::Unspecified);
        assert_eq!(pin.hidden, Some(false));
        assert_eq!(pin.num_text_size, Some(SCH_IU_SCALE.mils_to_iu(50)));
        assert_eq!(pin.name_text_size, Some(SCH_IU_SCALE.mils_to_iu(50)));
        assert_eq!(pin.common.layer, SchLayerId::Device);
        assert!(pin.resolved_visible(None));
    }

    /// B5 behaviour pin: the resolvers are the documented escape hatch from
    /// the `Inherit` sentinel, so they must never hand one back — including
    /// in the degenerate cases (no library pin at all, and a library pin
    /// that is itself `Inherit`).
    #[test]
    fn resolvers_never_return_the_inherit_sentinel() {
        let proxy = SchPin::new_symbol_pin("1", "", Kiid::new());
        assert_eq!(proxy.orientation, PinOrientation::Inherit);

        // No library pin to resolve against.
        assert_eq!(proxy.resolved_orientation(None), PinOrientation::Right);
        assert_eq!(proxy.resolved_shape(None), GraphicPinShape::Line);
        assert_eq!(proxy.resolved_type(None), ElectricalPinType::Unspecified);

        // A library pin that is itself unset.
        let unset = SchPin::new_symbol_pin("1", "", Kiid::new());
        assert_eq!(
            proxy.resolved_orientation(Some(&unset)),
            PinOrientation::Right
        );
        assert_eq!(proxy.resolved_shape(Some(&unset)), GraphicPinShape::Line);
        assert_eq!(
            proxy.resolved_type(Some(&unset)),
            ElectricalPinType::Unspecified
        );

        // And a normal library pin resolves to its own orientation.
        let mut lib_pin = SchPin::new_lib_pin();
        lib_pin.orientation = PinOrientation::Down;
        assert_eq!(
            proxy.resolved_orientation(Some(&lib_pin)),
            PinOrientation::Down
        );
    }

    /// Ported from `qa/tests/eeschema/test_sch_pin.cpp` (DefaultProperties /
    /// Copy): an instance pin inherits name/number/visibility/type from its
    /// library pin.
    #[test]
    fn symbol_pin_inherits_from_lib_pin() {
        let mut lib_pin = SchPin::new_lib_pin();
        lib_pin.set_number("42");
        lib_pin.set_name("pinname");
        lib_pin.pin_type = ElectricalPinType::Input;
        lib_pin.position = Vector2I::new(1, 2);

        let sch_pin = SchPin::new_symbol_pin("42", "", Kiid::new());

        assert_eq!(sch_pin.resolved_name(Some(&lib_pin)), "pinname");
        assert_eq!(sch_pin.number, "42");
        assert_eq!(
            sch_pin.resolved_visible(Some(&lib_pin)),
            lib_pin.resolved_visible(None)
        );
        assert_eq!(
            sch_pin.resolved_type(Some(&lib_pin)),
            ElectricalPinType::Input
        );
        assert_eq!(
            sch_pin.resolved_orientation(Some(&lib_pin)),
            PinOrientation::Right
        );
        assert_eq!(
            sch_pin.resolved_length(Some(&lib_pin)),
            SCH_IU_SCALE.mils_to_iu(100)
        );
    }

    /// Ported from `test_sch_pin.cpp` AlternatePinTypeReturnsCorrectType
    /// (issue #22286): `GetType()`/`GetShape()` return the alternate's
    /// values when an alternate is selected.
    #[test]
    fn alternate_pin_type_returns_correct_type() {
        let mut lib_pin = SchPin::new_lib_pin();
        lib_pin.set_name("base");
        lib_pin.pin_type = ElectricalPinType::Nc;
        lib_pin.alternates.insert(
            "8.pow".to_owned(),
            PinAlt {
                name: "8.pow".to_owned(),
                shape: GraphicPinShape::Line,
                pin_type: ElectricalPinType::PowerIn,
            },
        );

        let mut sch_pin = SchPin::new_symbol_pin("8", "", Kiid::new());

        // Before selecting the alternate, the type is the default (NC).
        assert_eq!(sch_pin.resolved_type(Some(&lib_pin)), ElectricalPinType::Nc);

        sch_pin.set_alt("8.pow", Some(&lib_pin));
        assert_eq!(sch_pin.alt, "8.pow");
        assert_eq!(
            sch_pin.resolved_type(Some(&lib_pin)),
            ElectricalPinType::PowerIn
        );
        assert_eq!(
            sch_pin.resolved_shape(Some(&lib_pin)),
            GraphicPinShape::Line
        );
        // The shown name is the alternate name.
        assert_eq!(sch_pin.resolved_name(Some(&lib_pin)), "8.pow");
    }

    /// `SCH_PIN::SetAlt` (`sch_pin.cpp:518`): empty / base-name / unknown
    /// alternates are cleared.
    #[test]
    fn set_alt_validation() {
        let mut lib_pin = SchPin::new_lib_pin();
        lib_pin.set_name("base");
        lib_pin.alternates.insert(
            "ALT1".to_owned(),
            PinAlt {
                name: "ALT1".to_owned(),
                shape: GraphicPinShape::Inverted,
                pin_type: ElectricalPinType::Output,
            },
        );

        let mut pin = SchPin::new_symbol_pin("1", "", Kiid::new());

        pin.set_alt("base", Some(&lib_pin));
        assert_eq!(pin.alt, "");

        pin.set_alt("MISSING", Some(&lib_pin));
        assert_eq!(pin.alt, "");

        pin.set_alt("ALT1", Some(&lib_pin));
        assert_eq!(pin.alt, "ALT1");

        pin.set_alt("", Some(&lib_pin));
        assert_eq!(pin.alt, "");
    }

    /// `SCH_PIN::SetName` / `SetNumber` strip spaces (`sch_pin.cpp:511`).
    #[test]
    fn names_and_numbers_replace_spaces() {
        let mut pin = SchPin::new_lib_pin();
        pin.set_name("a name");
        assert_eq!(pin.name, "a_name");
        pin.set_number("4 2");
        assert_eq!(pin.number, "4_2");
    }
}
