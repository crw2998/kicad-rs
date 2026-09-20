//! Pin enums and name tables (`common/pin_type.h`, `eeschema/pin_type.cpp`)
//! plus the s-expression tokens the kicad_sexpr format uses for pins
//! (`eeschema/sch_io/kicad_sexpr/sch_io_kicad_sexpr_common.cpp`).
//!
//! For pins the canonical electrical-type names (`pin_type.h:58`) and the
//! file-format tokens (`getPinElectricalTypeToken`,
//! `sch_io_kicad_sexpr_common.cpp:69`) are the same strings.

/// `ELECTRICAL_PINTYPE` (`pin_type.h:36`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(i32)]
pub enum ElectricalPinType {
    /// `PT_INPUT` — usual pin input: must be connected.
    Input = 0,
    /// `PT_OUTPUT` — usual output.
    Output,
    /// `PT_BIDI` — input or output.
    Bidi,
    /// `PT_TRISTATE` — tri-state bus pin.
    Tristate,
    /// `PT_PASSIVE`.
    Passive,
    /// `PT_NIC` — not internally connected.
    Nic,
    /// `PT_UNSPECIFIED`.
    Unspecified,
    /// `PT_POWER_IN`.
    PowerIn,
    /// `PT_POWER_OUT`.
    PowerOut,
    /// `PT_OPENCOLLECTOR`.
    OpenCollector,
    /// `PT_OPENEMITTER`.
    OpenEmitter,
    /// `PT_NC` — not connected (must be left open).
    Nc,
    /// `PT_INHERIT` — resolve through the library pin.
    Inherit,
}

/// `ELECTRICAL_PINTYPES_TOTAL` (`pin_type.h:56`).
pub const ELECTRICAL_PINTYPES_TOTAL: usize = ElectricalPinType::Nc as usize + 1;

impl ElectricalPinType {
    /// `GetCanonicalElectricalTypeName( ELECTRICAL_PINTYPE )`
    /// (`pin_type.h:58`); identical to `getPinElectricalTypeToken`
    /// (`sch_io_kicad_sexpr_common.cpp:69`).
    pub fn canonical_name(self) -> &'static str {
        match self {
            ElectricalPinType::Input => "input",
            ElectricalPinType::Output => "output",
            ElectricalPinType::Bidi => "bidirectional",
            ElectricalPinType::Tristate => "tri_state",
            ElectricalPinType::Passive => "passive",
            ElectricalPinType::Nic => "free",
            ElectricalPinType::Unspecified => "unspecified",
            ElectricalPinType::PowerIn => "power_in",
            ElectricalPinType::PowerOut => "power_out",
            ElectricalPinType::OpenCollector => "open_collector",
            ElectricalPinType::OpenEmitter => "open_emitter",
            ElectricalPinType::Nc => "no_connect",
            // NOTE(kicad parity): the C++ table has no entry for PT_INHERIT
            // (indexing it would be UB); INHERIT is never serialized.
            ElectricalPinType::Inherit => "",
        }
    }

    /// Inverse of [`canonical_name`](Self::canonical_name) — the parser's
    /// token → type mapping.
    pub fn from_token(token: &str) -> Option<ElectricalPinType> {
        Some(match token {
            "input" => ElectricalPinType::Input,
            "output" => ElectricalPinType::Output,
            "bidirectional" => ElectricalPinType::Bidi,
            "tri_state" => ElectricalPinType::Tristate,
            "passive" => ElectricalPinType::Passive,
            "free" => ElectricalPinType::Nic,
            "unspecified" => ElectricalPinType::Unspecified,
            "power_in" => ElectricalPinType::PowerIn,
            "power_out" => ElectricalPinType::PowerOut,
            "open_collector" => ElectricalPinType::OpenCollector,
            "open_emitter" => ElectricalPinType::OpenEmitter,
            "no_connect" => ElectricalPinType::Nc,
            _ => return None,
        })
    }

    /// All serializable types, in enum order.
    pub const ALL: [ElectricalPinType; ELECTRICAL_PINTYPES_TOTAL] = [
        ElectricalPinType::Input,
        ElectricalPinType::Output,
        ElectricalPinType::Bidi,
        ElectricalPinType::Tristate,
        ElectricalPinType::Passive,
        ElectricalPinType::Nic,
        ElectricalPinType::Unspecified,
        ElectricalPinType::PowerIn,
        ElectricalPinType::PowerOut,
        ElectricalPinType::OpenCollector,
        ElectricalPinType::OpenEmitter,
        ElectricalPinType::Nc,
    ];
}

/// `GRAPHIC_PINSHAPE` (`pin_type.h:84`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(i32)]
pub enum GraphicPinShape {
    Line = 0,
    Inverted,
    Clock,
    InvertedClock,
    InputLow,
    ClockLow,
    OutputLow,
    FallingEdgeClock,
    Nonlogic,
    /// `INHERIT` — resolve through the library pin.
    Inherit,
}

/// `GRAPHIC_PINSHAPES_TOTAL` (`pin_type.h:99`).
pub const GRAPHIC_PINSHAPES_TOTAL: usize = GraphicPinShape::Nonlogic as usize + 1;

impl GraphicPinShape {
    /// `getPinShapeToken( GRAPHIC_PINSHAPE )`
    /// (`sch_io_kicad_sexpr_common.cpp:118`).
    pub fn token(self) -> &'static str {
        match self {
            GraphicPinShape::Line => "line",
            GraphicPinShape::Inverted => "inverted",
            GraphicPinShape::Clock => "clock",
            GraphicPinShape::InvertedClock => "inverted_clock",
            GraphicPinShape::InputLow => "input_low",
            GraphicPinShape::ClockLow => "clock_low",
            GraphicPinShape::OutputLow => "output_low",
            // NOTE(kicad parity): FALLING_EDGE_CLOCK serializes as
            // "edge_clock_high" (sch_io_kicad_sexpr_common.cpp:145).
            GraphicPinShape::FallingEdgeClock => "edge_clock_high",
            GraphicPinShape::Nonlogic => "non_logic",
            GraphicPinShape::Inherit => "",
        }
    }

    /// Inverse of [`token`](Self::token).
    pub fn from_token(token: &str) -> Option<GraphicPinShape> {
        Some(match token {
            "line" => GraphicPinShape::Line,
            "inverted" => GraphicPinShape::Inverted,
            "clock" => GraphicPinShape::Clock,
            "inverted_clock" => GraphicPinShape::InvertedClock,
            "input_low" => GraphicPinShape::InputLow,
            "clock_low" => GraphicPinShape::ClockLow,
            "output_low" => GraphicPinShape::OutputLow,
            "edge_clock_high" => GraphicPinShape::FallingEdgeClock,
            "non_logic" => GraphicPinShape::Nonlogic,
            _ => return None,
        })
    }

    /// All serializable shapes, in enum order.
    pub const ALL: [GraphicPinShape; GRAPHIC_PINSHAPES_TOTAL] = [
        GraphicPinShape::Line,
        GraphicPinShape::Inverted,
        GraphicPinShape::Clock,
        GraphicPinShape::InvertedClock,
        GraphicPinShape::InputLow,
        GraphicPinShape::ClockLow,
        GraphicPinShape::OutputLow,
        GraphicPinShape::FallingEdgeClock,
        GraphicPinShape::Nonlogic,
    ];
}

/// `PIN_ORIENTATION` (`pin_type.h:104`).
///
/// # `Inherit` is a sentinel, not an orientation
///
/// Four of the five variants are real geometry; [`PinOrientation::Inherit`]
/// is the "ask the library pin" sentinel and has no direction of its own.
/// It appears **only** on the sparse schematic-side proxy pin
/// ([`crate::SchPin::new_symbol_pin`], which is what the schematic parser
/// builds for every pin of a placed symbol): a pin parsed out of a
/// `.kicad_sym` body always carries a concrete orientation, because the
/// parser maps the `(at … angle)` token through
/// [`PinOrientation::from_angle_degrees`].
///
/// Consumers should therefore resolve before they match, rather than
/// carrying a dead arm:
///
/// ```ignore
/// // `resolved_orientation` is documented never to return `Inherit`.
/// match pin.resolved_orientation(lib_pin) {
///     PinOrientation::Right => …,
///     PinOrientation::Left  => …,
///     PinOrientation::Up    => …,
///     PinOrientation::Down  => …,
///     // Still required by the compiler — the enum is one type — but
///     // unreachable; `unreachable!()` is a correct body here.
///     PinOrientation::Inherit => unreachable!(),
/// }
/// ```
///
/// [`PinOrientation::ALL`] is the four concrete orientations, for callers
/// that want to iterate or build a lookup table without the sentinel.
///
/// NOTE(kicad parity): the C++ `PIN_ORIENTATION` has the same five values
/// and the same sentinel; `SCH_PIN::GetOrientation()` (`sch_pin.cpp:344`)
/// is the resolver. Splitting `Inherit` into a separate type would deviate
/// from the C++ data model, so it is kept and documented instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(i32)]
pub enum PinOrientation {
    /// The pin extends rightwards from the connection point (left side of
    /// the symbol).
    Right = 0,
    /// The pin extends leftwards from the connection point (right side of
    /// the symbol).
    Left,
    /// The pin extends upwards from the connection point (bottom side of
    /// the symbol).
    Up,
    /// The pin extends downwards from the connection point (top side of the
    /// symbol).
    Down,
    /// `INHERIT` — **not a direction**: the sentinel meaning "resolve
    /// through the library pin".  Call
    /// [`crate::SchPin::resolved_orientation`] (or check
    /// [`PinOrientation::is_inherit`]) before interpreting an orientation
    /// geometrically; see the type-level docs.
    Inherit,
}

/// The number of real (non-sentinel) pin orientations.
pub const PIN_ORIENTATIONS_TOTAL: usize = PinOrientation::Down as usize + 1;

impl PinOrientation {
    /// The four concrete orientations, in enum order — the `Inherit`
    /// sentinel is excluded (same convention as [`ElectricalPinType::ALL`]
    /// and [`GraphicPinShape::ALL`]).
    pub const ALL: [PinOrientation; PIN_ORIENTATIONS_TOTAL] = [
        PinOrientation::Right,
        PinOrientation::Left,
        PinOrientation::Up,
        PinOrientation::Down,
    ];

    /// True for the `Inherit` sentinel, i.e. "this pin has no orientation of
    /// its own; resolve it through the library pin".
    pub fn is_inherit(self) -> bool {
        self == PinOrientation::Inherit
    }

    /// `getPinAngle( PIN_ORIENTATION )`
    /// (`sch_io_kicad_sexpr_common.cpp:156`) — the angle in degrees the
    /// kicad_sym format stores for a pin orientation.
    pub fn angle_degrees(self) -> f64 {
        match self {
            PinOrientation::Right => 0.0,
            PinOrientation::Left => 180.0,
            PinOrientation::Up => 90.0,
            PinOrientation::Down => 270.0,
            // C++ asserts and falls back to ANGLE_0.
            PinOrientation::Inherit => 0.0,
        }
    }

    /// Inverse of [`angle_degrees`](Self::angle_degrees) — the parser maps
    /// the `(at … angle)` token back to an orientation
    /// (`sch_io_kicad_sexpr_parser.cpp` pin parsing).
    pub fn from_angle_degrees(angle: f64) -> Option<PinOrientation> {
        Some(match angle as i64 {
            0 => PinOrientation::Right,
            90 => PinOrientation::Up,
            180 => PinOrientation::Left,
            270 => PinOrientation::Down,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn electrical_type_token_round_trip() {
        for t in ElectricalPinType::ALL {
            let token = t.canonical_name();
            assert!(!token.is_empty());
            assert_eq!(ElectricalPinType::from_token(token), Some(t));
        }
        assert_eq!(ElectricalPinType::from_token("bogus"), None);
    }

    #[test]
    fn electrical_type_canonical_names_match_cpp_table() {
        // pin_type.h:62-77 (msgPinElectricType, in enum order)
        let expected = [
            "input",
            "output",
            "bidirectional",
            "tri_state",
            "passive",
            "free",
            "unspecified",
            "power_in",
            "power_out",
            "open_collector",
            "open_emitter",
            "no_connect",
        ];
        for (t, name) in ElectricalPinType::ALL.iter().zip(expected) {
            assert_eq!(t.canonical_name(), name);
        }
        assert_eq!(ELECTRICAL_PINTYPES_TOTAL, 12);
    }

    #[test]
    fn pin_shape_token_round_trip() {
        for s in GraphicPinShape::ALL {
            let token = s.token();
            assert!(!token.is_empty());
            assert_eq!(GraphicPinShape::from_token(token), Some(s));
        }
        assert_eq!(GRAPHIC_PINSHAPES_TOTAL, 9);
        // The C++ oddity worth pinning down:
        assert_eq!(GraphicPinShape::FallingEdgeClock.token(), "edge_clock_high");
    }

    #[test]
    fn pin_orientation_angle_round_trip() {
        for o in [
            PinOrientation::Right,
            PinOrientation::Left,
            PinOrientation::Up,
            PinOrientation::Down,
        ] {
            assert_eq!(
                PinOrientation::from_angle_degrees(o.angle_degrees()),
                Some(o)
            );
        }
        assert_eq!(PinOrientation::from_angle_degrees(45.0), None);
    }

    /// B5 behaviour pin: `PinOrientation::ALL` is the four real
    /// orientations and excludes the `Inherit` sentinel, and `is_inherit`
    /// agrees with it.  `from_angle_degrees` (the only way the parser
    /// produces an orientation) never yields `Inherit` either.
    #[test]
    fn pin_orientation_all_excludes_the_inherit_sentinel() {
        assert_eq!(PinOrientation::ALL.len(), PIN_ORIENTATIONS_TOTAL);
        assert!(!PinOrientation::ALL.contains(&PinOrientation::Inherit));

        for o in PinOrientation::ALL {
            assert!(!o.is_inherit());
            assert_eq!(PinOrientation::from_angle_degrees(o.angle_degrees()), Some(o));
        }

        assert!(PinOrientation::Inherit.is_inherit());
    }
}
