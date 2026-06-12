//! `PCB_LAYER_ID` and layer-type helpers (`include/layer_ids.h`,
//! `common/layer_id.cpp`, `pcbnew/board.h` `LAYER_T`).
//!
//! Copper layers are the even IDs (`F_Cu = 0`, `B_Cu = 2`, `In1_Cu = 4` ...);
//! non-copper layers are the odd IDs. This is the KiCad 9+ numbering.

/// `MAX_CU_LAYERS` (`layer_ids.h:177`).
pub const MAX_CU_LAYERS: usize = 32;
/// `MAX_USER_DEFINED_LAYERS` (`layer_ids.h:178`).
pub const MAX_USER_DEFINED_LAYERS: usize = 45;
/// `PCB_LAYER_ID_COUNT` (`layer_ids.h:171`).
pub const PCB_LAYER_ID_COUNT: i32 = 128;

macro_rules! pcb_layers {
    ( $( $name:ident = $val:expr ),+ $(,)? ) => {
        /// `PCB_LAYER_ID` (`include/layer_ids.h:59`). Values match the C++.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(i32)]
        pub enum PcbLayerId {
            $( $name = $val, )+
        }

        impl PcbLayerId {
            /// All enum values in declaration order; the first two entries
            /// are the negative `UNDEFINED`/`UNSELECTED` sentinels, use
            /// [`PcbLayerId::board_layers`] for real board layers only.
            pub const ALL: [PcbLayerId; 96 + 2] = [ $( PcbLayerId::$name, )+ ];

            /// All 96 real board layers (32 copper + 64 non-copper,
            /// IDs 0..=127), in declaration order.
            pub fn board_layers() -> impl Iterator<Item = PcbLayerId> {
                Self::ALL.iter().copied().filter(|l| (*l as i32) >= 0)
            }

            /// `ToLAYER_ID`-ish: map a raw integer back to a layer.
            pub fn from_i32(v: i32) -> Option<PcbLayerId> {
                match v {
                    $( $val => Some(PcbLayerId::$name), )+
                    _ => None,
                }
            }
        }
    };
}

// NOTE: UndefinedLayer / UnselectedLayer included first; ALL slices them off
// via the +2 in its length (they are the first two entries).
pcb_layers! {
    UndefinedLayer = -1,
    UnselectedLayer = -2,
    FCu = 0,
    BCu = 2,
    In1Cu = 4, In2Cu = 6, In3Cu = 8, In4Cu = 10, In5Cu = 12, In6Cu = 14,
    In7Cu = 16, In8Cu = 18, In9Cu = 20, In10Cu = 22, In11Cu = 24, In12Cu = 26,
    In13Cu = 28, In14Cu = 30, In15Cu = 32, In16Cu = 34, In17Cu = 36,
    In18Cu = 38, In19Cu = 40, In20Cu = 42, In21Cu = 44, In22Cu = 46,
    In23Cu = 48, In24Cu = 50, In25Cu = 52, In26Cu = 54, In27Cu = 56,
    In28Cu = 58, In29Cu = 60, In30Cu = 62,
    FMask = 1, BMask = 3,
    FSilkS = 5, BSilkS = 7,
    FAdhes = 9, BAdhes = 11,
    FPaste = 13, BPaste = 15,
    DwgsUser = 17, CmtsUser = 19, Eco1User = 21, Eco2User = 23,
    EdgeCuts = 25, Margin = 27,
    BCrtYd = 29, FCrtYd = 31,
    BFab = 33, FFab = 35,
    Rescue = 37,
    User1 = 39, User2 = 41, User3 = 43, User4 = 45, User5 = 47, User6 = 49,
    User7 = 51, User8 = 53, User9 = 55, User10 = 57, User11 = 59, User12 = 61,
    User13 = 63, User14 = 65, User15 = 67, User16 = 69, User17 = 71,
    User18 = 73, User19 = 75, User20 = 77, User21 = 79, User22 = 81,
    User23 = 83, User24 = 85, User25 = 87, User26 = 89, User27 = 91,
    User28 = 93, User29 = 95, User30 = 97, User31 = 99, User32 = 101,
    User33 = 103, User34 = 105, User35 = 107, User36 = 109, User37 = 111,
    User38 = 113, User39 = 115, User40 = 117, User41 = 119, User42 = 121,
    User43 = 123, User44 = 125, User45 = 127,
}

impl PcbLayerId {
    pub const fn as_i32(self) -> i32 {
        self as i32
    }

    /// `IsCopperLayer( int )` (`layer_ids.h:679`): even IDs in range.
    pub const fn is_copper(self) -> bool {
        let v = self as i32;
        (v & 1) == 0 && v < PCB_LAYER_ID_COUNT && v >= 0
    }

    /// `IsExternalCopperLayer`.
    pub const fn is_external_copper(self) -> bool {
        matches!(self, PcbLayerId::FCu | PcbLayerId::BCu)
    }

    /// `IsInnerCopperLayer`.
    pub const fn is_inner_copper(self) -> bool {
        self.is_copper() && !self.is_external_copper()
    }

    /// `IsFrontLayer( PCB_LAYER_ID )` (`layer_ids.h`).
    pub const fn is_front(self) -> bool {
        matches!(
            self,
            PcbLayerId::FCu
                | PcbLayerId::FAdhes
                | PcbLayerId::FPaste
                | PcbLayerId::FSilkS
                | PcbLayerId::FMask
                | PcbLayerId::FCrtYd
                | PcbLayerId::FFab
        )
    }

    /// `IsBackLayer( PCB_LAYER_ID )` (`layer_ids.h`).
    pub const fn is_back(self) -> bool {
        matches!(
            self,
            PcbLayerId::BCu
                | PcbLayerId::BAdhes
                | PcbLayerId::BPaste
                | PcbLayerId::BSilkS
                | PcbLayerId::BMask
                | PcbLayerId::BCrtYd
                | PcbLayerId::BFab
        )
    }

    /// User-definable layer (`User_1`..`User_45`).
    pub const fn is_user_defined(self) -> bool {
        (self as i32) >= PcbLayerId::User1 as i32 && (self as i32 & 1) == 1
    }

    /// `FlipLayer( PCB_LAYER_ID, int aCopperLayersCount )`
    /// (`common/layer_id.cpp:173`).
    pub fn flipped(self, copper_layers_count: i32) -> PcbLayerId {
        use PcbLayerId::*;
        match self {
            BCu => FCu,
            FCu => BCu,
            BSilkS => FSilkS,
            FSilkS => BSilkS,
            BAdhes => FAdhes,
            FAdhes => BAdhes,
            BMask => FMask,
            FMask => BMask,
            BPaste => FPaste,
            FPaste => BPaste,
            BCrtYd => FCrtYd,
            FCrtYd => BCrtYd,
            BFab => FFab,
            FFab => BFab,
            other => {
                if other.is_copper() && copper_layers_count >= 4 {
                    let inner_index = (other as i32 - In1Cu as i32) / 2;
                    let mut flipped_index = copper_layers_count - 3 - inner_index;
                    flipped_index = flipped_index.clamp(0, copper_layers_count - 3);
                    PcbLayerId::from_i32(In1Cu as i32 + flipped_index * 2)
                        .unwrap_or(UndefinedLayer)
                }
                // No change for the other layers
                else {
                    other
                }
            }
        }
    }

    /// The inner copper layer with 1-based index `n` (`In1_Cu + (n-1)*2`).
    pub fn inner_cu(n: i32) -> Option<PcbLayerId> {
        if (1..=30).contains(&n) {
            PcbLayerId::from_i32(PcbLayerId::In1Cu as i32 + (n - 1) * 2)
        } else {
            None
        }
    }

    /// The user layer with 1-based index `n` (`User_1 + (n-1)*2`).
    pub fn user(n: i32) -> Option<PcbLayerId> {
        if n >= 1 && n <= MAX_USER_DEFINED_LAYERS as i32 {
            PcbLayerId::from_i32(PcbLayerId::User1 as i32 + (n - 1) * 2)
        } else {
            None
        }
    }
}

/// `LAYER_RANGE( F_Cu, B_Cu, aCopperLayerCount )` iteration order:
/// F_Cu, In1_Cu .. In(count-2)_Cu, B_Cu. Used everywhere copper layers are
/// iterated "front to back".
pub fn copper_layer_range(copper_layer_count: i32) -> Vec<PcbLayerId> {
    let mut out = Vec::new();
    if copper_layer_count <= 0 {
        return out;
    }
    out.push(PcbLayerId::FCu);
    for n in 1..=(copper_layer_count - 2).max(0) {
        if let Some(l) = PcbLayerId::inner_cu(n) {
            out.push(l);
        }
    }
    if copper_layer_count >= 2 {
        out.push(PcbLayerId::BCu);
    }
    out
}

/// `BoardLayerFromLegacyId( int )` (`common/layer_id.cpp:221`): the modern
/// `PCB_LAYER_ID` for a board-file legacy copper/tech layer index. Returns
/// `None` for `UNDEFINED_LAYER`. Used by the legacy `.brd` reader's
/// `leg_layer2new` for inner copper layers.
pub fn board_layer_from_legacy_id(legacy_id: i32) -> Option<PcbLayerId> {
    use PcbLayerId::*;

    match legacy_id {
        0 => Some(FCu),
        31 => Some(BCu),
        n if n < 0 => PcbLayerId::from_i32(n),
        n if n < 31 => PcbLayerId::from_i32(In1Cu as i32 + (n - 1) * 2),
        32 => Some(BAdhes),
        33 => Some(FAdhes),
        34 => Some(BPaste),
        35 => Some(FPaste),
        36 => Some(BSilkS),
        37 => Some(FSilkS),
        38 => Some(BMask),
        39 => Some(FMask),
        40 => Some(DwgsUser),
        41 => Some(CmtsUser),
        42 => Some(Eco1User),
        43 => Some(Eco2User),
        44 => Some(EdgeCuts),
        45 => Some(Margin),
        46 => Some(BCrtYd),
        47 => Some(FCrtYd),
        48 => Some(BFab),
        49 => Some(FFab),
        50 => Some(User1),
        51 => Some(User2),
        52 => Some(User3),
        53 => Some(User4),
        54 => Some(User5),
        55 => Some(User6),
        56 => Some(User7),
        57 => Some(User8),
        58 => Some(User9),
        59 => Some(Rescue),
        _ => None,
    }
}

/// `LAYER_T` (`pcbnew/board.h:185`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i8)]
pub enum LayerType {
    Undefined = -1,
    #[default]
    Signal = 0,
    Power = 1,
    Mixed = 2,
    Jumper = 3,
    Aux = 4,
    Front = 5,
    Back = 6,
}

impl LayerType {
    /// `LAYER::ShowType` (`pcbnew/board.cpp:833`).
    pub fn show_type(self) -> &'static str {
        match self {
            // NOTE(kicad parity): the C++ default branch maps everything
            // unknown (incl. LT_UNDEFINED) to "signal".
            LayerType::Undefined | LayerType::Signal => "signal",
            LayerType::Power => "power",
            LayerType::Mixed => "mixed",
            LayerType::Jumper => "jumper",
            LayerType::Aux => "auxiliary",
            LayerType::Front => "front",
            LayerType::Back => "back",
        }
    }

    /// `LAYER::ParseType` (`pcbnew/board.cpp:849`).
    pub fn parse_type(s: &str) -> LayerType {
        match s {
            "signal" => LayerType::Signal,
            "power" => LayerType::Power,
            "mixed" => LayerType::Mixed,
            "jumper" => LayerType::Jumper,
            "auxiliary" => LayerType::Aux,
            "front" => LayerType::Front,
            "back" => LayerType::Back,
            _ => LayerType::Undefined,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_values_match_cpp() {
        // Spot checks against include/layer_ids.h:60-168
        assert_eq!(PcbLayerId::FCu as i32, 0);
        assert_eq!(PcbLayerId::BCu as i32, 2);
        assert_eq!(PcbLayerId::In30Cu as i32, 62);
        assert_eq!(PcbLayerId::FMask as i32, 1);
        assert_eq!(PcbLayerId::EdgeCuts as i32, 25);
        assert_eq!(PcbLayerId::Rescue as i32, 37);
        assert_eq!(PcbLayerId::User1 as i32, 39);
        assert_eq!(PcbLayerId::User45 as i32, 127);
        // 32 copper + 19 named non-copper + 45 user layers + 2 sentinels
        assert_eq!(PcbLayerId::ALL.len(), 98);
        assert_eq!(PcbLayerId::board_layers().count(), 96);
    }

    #[test]
    fn copper_predicates() {
        assert!(PcbLayerId::FCu.is_copper());
        assert!(PcbLayerId::In5Cu.is_copper());
        assert!(!PcbLayerId::FMask.is_copper());
        assert!(!PcbLayerId::User1.is_copper());
        assert!(PcbLayerId::User1.is_user_defined());
        assert!(!PcbLayerId::Rescue.is_user_defined());
    }

    #[test]
    fn flip_layers() {
        assert_eq!(PcbLayerId::FCu.flipped(2), PcbLayerId::BCu);
        assert_eq!(PcbLayerId::FSilkS.flipped(2), PcbLayerId::BSilkS);
        // Inner layers on a 4-layer board: In1 <-> In2 per layer_id.cpp:198
        assert_eq!(PcbLayerId::In1Cu.flipped(4), PcbLayerId::In2Cu);
        assert_eq!(PcbLayerId::In2Cu.flipped(4), PcbLayerId::In1Cu);
        // Inner layers stay put on 2-layer boards
        assert_eq!(PcbLayerId::In1Cu.flipped(2), PcbLayerId::In1Cu);
        // Non-side-specific layers stay put
        assert_eq!(PcbLayerId::EdgeCuts.flipped(4), PcbLayerId::EdgeCuts);
    }

    #[test]
    fn copper_range() {
        assert_eq!(
            copper_layer_range(4),
            vec![
                PcbLayerId::FCu,
                PcbLayerId::In1Cu,
                PcbLayerId::In2Cu,
                PcbLayerId::BCu
            ]
        );
        assert_eq!(
            copper_layer_range(2),
            vec![PcbLayerId::FCu, PcbLayerId::BCu]
        );
    }

    #[test]
    fn layer_type_round_trip() {
        for t in [
            LayerType::Signal,
            LayerType::Power,
            LayerType::Mixed,
            LayerType::Jumper,
            LayerType::Aux,
            LayerType::Front,
            LayerType::Back,
        ] {
            assert_eq!(LayerType::parse_type(t.show_type()), t);
        }
        assert_eq!(LayerType::parse_type("bogus"), LayerType::Undefined);
    }
}
