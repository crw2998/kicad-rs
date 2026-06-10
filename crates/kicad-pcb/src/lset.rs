//! `LSET` — a bitset of `PCB_LAYER_ID`s (`include/lset.h`, `common/lset.cpp`).
//!
//! 128 bits, one per possible board layer. Includes the canonical layer-name
//! tables (`LSET::Name` / `LSET::NameToLayer`), the standard masks, and
//! `FlipStandardLayers`.

use crate::layer_ids::{PcbLayerId, MAX_CU_LAYERS, MAX_USER_DEFINED_LAYERS, PCB_LAYER_ID_COUNT};

/// `LSET` (`include/lset.h:47`): 128-bit layer set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Lset(pub [u64; 2]);

impl Lset {
    pub const fn new() -> Lset {
        Lset([0, 0])
    }

    pub fn from_layers(layers: &[PcbLayerId]) -> Lset {
        let mut s = Lset::new();
        for &l in layers {
            // LSET( std::initializer_list ) skips negative layers (lset.cpp:43)
            if l as i32 >= 0 {
                s.set(l);
            }
        }
        s
    }

    fn bit(idx: i32) -> Option<(usize, u64)> {
        if (0..PCB_LAYER_ID_COUNT).contains(&idx) {
            Some(((idx / 64) as usize, 1u64 << (idx % 64)))
        } else {
            None
        }
    }

    /// `set( aLayer )`.
    pub fn set(&mut self, layer: PcbLayerId) -> &mut Lset {
        if let Some((w, m)) = Self::bit(layer as i32) {
            self.0[w] |= m;
        }
        self
    }

    /// `reset( aLayer )`.
    pub fn reset(&mut self, layer: PcbLayerId) -> &mut Lset {
        if let Some((w, m)) = Self::bit(layer as i32) {
            self.0[w] &= !m;
        }
        self
    }

    /// `set( aLayer, aValue )`.
    pub fn assign(&mut self, layer: PcbLayerId, value: bool) -> &mut Lset {
        if value {
            self.set(layer)
        } else {
            self.reset(layer)
        }
    }

    /// `set()` — set every layer bit.
    pub fn set_all(&mut self) -> &mut Lset {
        self.0 = [u64::MAX, u64::MAX];
        self
    }

    /// `reset()` — clear all.
    pub fn reset_all(&mut self) -> &mut Lset {
        self.0 = [0, 0];
        self
    }

    /// `test( aLayer )`.
    pub fn test(&self, layer: PcbLayerId) -> bool {
        match Self::bit(layer as i32) {
            Some((w, m)) => self.0[w] & m != 0,
            None => false,
        }
    }

    /// `count()`.
    pub fn count(&self) -> u32 {
        self.0[0].count_ones() + self.0[1].count_ones()
    }

    /// `none()`.
    pub fn is_empty(&self) -> bool {
        self.0 == [0, 0]
    }

    /// `Seq()`-like ascending-ID iteration over set layers.
    pub fn iter(&self) -> impl Iterator<Item = PcbLayerId> + '_ {
        (0..PCB_LAYER_ID_COUNT).filter_map(move |i| {
            let (w, m) = Self::bit(i)?;
            if self.0[w] & m != 0 {
                PcbLayerId::from_i32(i)
            } else {
                None
            }
        })
    }

    /// `ExtractLayer` (`lset.cpp:543`): the single set layer, or the
    /// UNSELECTED/UNDEFINED sentinels for 0 / >1 set bits.
    pub fn extract_layer(&self) -> PcbLayerId {
        match self.count() {
            0 => PcbLayerId::UnselectedLayer,
            1 => self.iter().next().unwrap_or(PcbLayerId::UndefinedLayer),
            _ => PcbLayerId::UndefinedLayer,
        }
    }

    /// `ClearCopperLayers`.
    pub fn clear_copper_layers(&mut self) -> &mut Lset {
        for l in PcbLayerId::board_layers() {
            if l.is_copper() {
                self.reset(l);
            }
        }
        self
    }

    /// `ClearUserDefinedLayers`.
    pub fn clear_user_defined_layers(&mut self) -> &mut Lset {
        for l in PcbLayerId::board_layers() {
            if l.is_user_defined() {
                self.reset(l);
            }
        }
        self
    }

    /// `ClearNonCopperLayers`.
    pub fn clear_non_copper_layers(&mut self) -> &mut Lset {
        for l in PcbLayerId::board_layers() {
            if !l.is_copper() {
                self.reset(l);
            }
        }
        self
    }

    /// `CuStack()` (`lset.cpp:263`): set copper layers, front to back —
    /// F_Cu, inner layers ascending, B_Cu last (copper_layers_iterator order,
    /// `lset.cpp:859`).
    pub fn cu_stack(&self) -> Vec<PcbLayerId> {
        let mut out = Vec::new();
        if self.test(PcbLayerId::FCu) {
            out.push(PcbLayerId::FCu);
        }
        let mut id = PcbLayerId::In1Cu as i32;
        while id < PCB_LAYER_ID_COUNT {
            if let Some(l) = PcbLayerId::from_i32(id) {
                if self.test(l) {
                    out.push(l);
                }
            }
            id += 2;
        }
        if self.test(PcbLayerId::BCu) {
            out.push(PcbLayerId::BCu);
        }
        out
    }

    /// `Seq( const LSEQ& aSequence )` — the set layers in the given order.
    pub fn seq(&self, sequence: &[PcbLayerId]) -> Vec<PcbLayerId> {
        sequence.iter().copied().filter(|l| self.test(*l)).collect()
    }

    /// Set non-copper layers in ascending ID order
    /// (`non_copper_layers_iterator`, `lset.cpp`).
    pub fn non_copper_layers(&self) -> Vec<PcbLayerId> {
        self.iter().filter(|l| (*l as i32) & 1 == 1).collect()
    }

    /// `LSET::SeqStackupTop2Bottom( aSelectedLayer )` (`lset.cpp:343`):
    /// the editor/writer stack-up order — guide layers, user-defined layers,
    /// front tech, copper front-to-back, back tech; `aSelectedLayer` (if any)
    /// is hoisted to the front.
    pub fn seq_stackup_top2bottom(&self, selected_layer: Option<PcbLayerId>) -> Vec<PcbLayerId> {
        use PcbLayerId::*;

        let mut seq = self.seq(&[EdgeCuts, Margin, DwgsUser, CmtsUser, Eco1User, Eco2User]);

        for l in self.non_copper_layers() {
            if (l as i32) >= (User1 as i32) {
                seq.push(l);
            }
        }

        seq.extend(self.seq(&[FFab, FSilkS, FPaste, FAdhes, FMask, FCrtYd]));
        seq.extend(self.cu_stack());
        seq.extend(self.seq(&[BCrtYd, BMask, BAdhes, BPaste, BSilkS, BFab]));

        if let Some(sel) = selected_layer {
            if let Some(pos) = seq.iter().position(|l| *l == sel) {
                seq.remove(pos);
                seq.insert(0, sel);
            }
        }

        seq
    }

    /// `LSET::SeqStackupForPlotting()` (`lset.cpp:404`): bottom-to-top
    /// plotting order (bottom tech flipped, copper back-to-front, top tech,
    /// user layers, guides).
    pub fn seq_stackup_for_plotting(&self) -> Vec<PcbLayerId> {
        use PcbLayerId::*;

        let mut seq = self.seq(&[BCu, BMask, BPaste, BSilkS, BAdhes, BCrtYd, BFab]);

        // Reversed copper stack, skipping B_Cu (already emitted above).
        let mut temp: Vec<PcbLayerId> =
            self.cu_stack().into_iter().filter(|l| *l != BCu).collect();
        temp.reverse();
        seq.extend(temp);

        seq.extend(self.seq(&[FMask, FPaste, FSilkS, FAdhes, FCrtYd, FFab]));
        seq.extend(self.seq(&[DwgsUser, CmtsUser, Eco1User, Eco2User]));

        let mut temp: Vec<PcbLayerId> = self
            .non_copper_layers()
            .into_iter()
            .filter(|l| (*l as i32) >= (User1 as i32))
            .collect();
        temp.reverse();
        seq.extend(temp);

        seq.extend(self.seq(&[Margin, EdgeCuts]));

        seq
    }

    /// `BASE_SET::FmtHex()` (`include/base_set.h:302`): 32 nibbles (LSB
    /// first, string reversed), `_` between groups of 8.
    pub fn fmt_hex(&self) -> String {
        const HEX: &[u8] = b"0123456789abcdef";
        let nibble_count = (PCB_LAYER_ID_COUNT as usize).div_ceil(4);
        let mut ret = Vec::with_capacity(nibble_count + nibble_count / 8);

        for nibble in 0..nibble_count {
            let mut ndx = 0usize;

            for nibble_bit in 0..4 {
                let nibble_pos = (nibble * 4 + nibble_bit) as i32;
                if let Some((w, m)) = Self::bit(nibble_pos) {
                    if self.0[w] & m != 0 {
                        ndx |= 1 << nibble_bit;
                    }
                }
            }

            if nibble != 0 && nibble % 8 == 0 {
                ret.push(b'_');
            }

            ret.push(HEX[ndx]);
        }

        ret.reverse();
        String::from_utf8(ret).unwrap_or_default()
    }

    /// `BASE_SET::FmtBin()` (`include/base_set.h:276`): one char per bit
    /// (LSB last after reversal), `_` every 4 bits, `|` every 8.
    pub fn fmt_bin(&self) -> String {
        let mut ret = Vec::new();

        for bit in 0..PCB_LAYER_ID_COUNT {
            if bit != 0 {
                if bit % 8 == 0 {
                    ret.push(b'|');
                } else if bit % 4 == 0 {
                    ret.push(b'_');
                }
            }

            let set = match Self::bit(bit) {
                Some((w, m)) => self.0[w] & m != 0,
                None => false,
            };
            ret.push(if set { b'1' } else { b'0' });
        }

        ret.reverse();
        String::from_utf8(ret).unwrap_or_default()
    }

    /// `BASE_SET::ParseHex()` (`include/base_set.h:359`): inverse of
    /// [`fmt_hex`](Self::fmt_hex); parses right-to-left, skipping `_`,
    /// stopping at the first non-hex character. Returns the number of bytes
    /// consumed (0 means parse failure, set unchanged — like the C++, which
    /// only commits `tmp` on success).
    pub fn parse_hex(&mut self, s: &str) -> usize {
        let mut tmp = Lset::new();
        let bytes = s.as_bytes();
        let bitcount = PCB_LAYER_ID_COUNT;

        let mut nibble_ndx = 0i32;
        let mut consumed = 0usize;

        for &cc in bytes.iter().rev() {
            consumed += 1;

            if cc == b'_' {
                continue;
            }

            let nibble = match cc {
                b'0'..=b'9' => (cc - b'0') as i32,
                b'a'..=b'f' => (cc - b'a' + 10) as i32,
                b'A'..=b'F' => (cc - b'A' + 10) as i32,
                _ => {
                    consumed -= 1;
                    break;
                }
            };

            let mut bit = nibble_ndx * 4;

            for ndx in 0..4 {
                if bit >= bitcount {
                    break;
                }
                if nibble & (1 << ndx) != 0 {
                    // BASE_SET::ParseHex sets raw bit positions; bits without
                    // a named PCB_LAYER_ID still round-trip.
                    if let Some((w, m)) = Self::bit(bit) {
                        tmp.0[w] |= m;
                    }
                }
                bit += 1;
            }

            if bit >= bitcount {
                break;
            }

            nibble_ndx += 1;
        }

        if consumed > 0 {
            *self = tmp;
        }

        consumed
    }

    /// `LSET::NameToLayer` raw form (`common/lset.cpp:117`): returns the raw
    /// layer number, which (like the C++ `int` return) may exceed the actual
    /// enum range for large `In<N>.Cu` / `User.<N>` names; -1 when unknown.
    pub fn name_to_layer_raw(name: &str) -> i32 {
        if let Some(l) = Self::name_to_layer_fixed(name) {
            return l as i32;
        }

        if let Some(num) = name.strip_prefix("User.") {
            if let Ok(offset) = num.parse::<i64>() {
                if offset > 0 {
                    return PcbLayerId::User1 as i32 + ((offset - 1) * 2) as i32;
                }
            }
        }

        if let Some(rest) = name.strip_prefix("In") {
            // C++ removes the last 3 chars (".Cu") unconditionally
            if let Some(num) = rest.strip_suffix(".Cu") {
                if let Ok(offset) = num.parse::<i64>() {
                    if offset > 0 {
                        return PcbLayerId::In1Cu as i32 + ((offset - 1) * 2) as i32;
                    }
                }
            }
        }

        -1
    }

    /// `TechAndUserUIOrder()` (`lset.cpp:270`): fixed tech-layer order, then
    /// any set user layers in ascending ID order.
    pub fn tech_and_user_ui_order(&self) -> Vec<PcbLayerId> {
        use PcbLayerId::*;
        const UI: [PcbLayerId; 18] = [
            FAdhes, BAdhes, FPaste, BPaste, FSilkS, BSilkS, FMask, BMask, DwgsUser, CmtsUser,
            Eco1User, Eco2User, EdgeCuts, Margin, FCrtYd, BCrtYd, FFab, BFab,
        ];

        let mut out: Vec<PcbLayerId> = UI.iter().copied().filter(|l| self.test(*l)).collect();

        for l in self.iter() {
            if !l.is_copper() && (l as i32) >= (User1 as i32) {
                out.push(l);
            }
        }

        out
    }

    /// `UIOrder()` (`lset.cpp:744`): copper stack then tech/user order.
    pub fn ui_order(&self) -> Vec<PcbLayerId> {
        let mut out = self.cu_stack();
        out.extend(self.tech_and_user_ui_order());
        out
    }

    /// `FlipStandardLayers( aCopperLayersCount )` (`lset.cpp:485`).
    pub fn flip_standard_layers(&mut self, copper_layers_count: i32) -> &mut Lset {
        use PcbLayerId::*;

        let mut old_mask = *self;
        self.reset_all();

        const FLIP_MAP: [(PcbLayerId, PcbLayerId); 14] = [
            (FCu, BCu),
            (BCu, FCu),
            (FSilkS, BSilkS),
            (BSilkS, FSilkS),
            (FAdhes, BAdhes),
            (BAdhes, FAdhes),
            (FMask, BMask),
            (BMask, FMask),
            (FPaste, BPaste),
            (BPaste, FPaste),
            (FCrtYd, BCrtYd),
            (BCrtYd, FCrtYd),
            (FFab, BFab),
            (BFab, FFab),
        ];

        for (from, to) in FLIP_MAP {
            if old_mask.test(from) {
                self.set(to);
            }
            old_mask.reset(from);
        }

        if copper_layers_count >= 4 {
            let internal_mask = old_mask & Lset::internal_cu_mask();
            let inner_layer_count = copper_layers_count - 2;

            for ii in 1..=inner_layer_count {
                // ( innerLayerCount - ii + 1 ) * 2 + B_Cu
                let src = (inner_layer_count - ii + 1) * 2 + BCu as i32;
                let dst = ii * 2 + BCu as i32;

                if let (Some(src), Some(dst)) =
                    (PcbLayerId::from_i32(src), PcbLayerId::from_i32(dst))
                {
                    if internal_mask.test(src) {
                        self.set(dst);
                    }
                }
            }
        }

        old_mask.clear_copper_layers();

        // Copy across any remaining, non-side-specific layers
        for layer in old_mask.iter() {
            self.set(layer);
        }

        self
    }

    // ---- canonical names ---------------------------------------------------

    /// `LSET::Name( PCB_LAYER_ID )` (`common/lset.cpp:188`).
    pub fn name(layer: PcbLayerId) -> String {
        use PcbLayerId::*;
        match layer {
            FCu => "F.Cu".into(),
            BCu => "B.Cu".into(),
            BAdhes => "B.Adhes".into(),
            FAdhes => "F.Adhes".into(),
            BPaste => "B.Paste".into(),
            FPaste => "F.Paste".into(),
            BSilkS => "B.SilkS".into(),
            FSilkS => "F.SilkS".into(),
            BMask => "B.Mask".into(),
            FMask => "F.Mask".into(),
            DwgsUser => "Dwgs.User".into(),
            CmtsUser => "Cmts.User".into(),
            Eco1User => "Eco1.User".into(),
            Eco2User => "Eco2.User".into(),
            EdgeCuts => "Edge.Cuts".into(),
            Margin => "Margin".into(),
            FCrtYd => "F.CrtYd".into(),
            BCrtYd => "B.CrtYd".into(),
            FFab => "F.Fab".into(),
            BFab => "B.Fab".into(),
            Rescue => "Rescue".into(),
            other => {
                let v = other as i32;
                if v < 0 {
                    "UNDEFINED".into()
                } else if v & 1 == 1 {
                    // odd: User.N where N = (id - Rescue) / 2
                    format!("User.{}", (v - Rescue as i32) / 2)
                } else {
                    // even: InN.Cu where N = (id - B_Cu) / 2
                    format!("In{}.Cu", (v - BCu as i32) / 2)
                }
            }
        }
    }

    /// The fixed-name part of `LSET::NameToLayer` (`lset.cpp:119` layerMap).
    fn name_to_layer_fixed(name: &str) -> Option<PcbLayerId> {
        use PcbLayerId::*;
        match name {
            "F.Cu" => Some(FCu),
            "B.Cu" => Some(BCu),
            "F.Adhes" => Some(FAdhes),
            "B.Adhes" => Some(BAdhes),
            "F.Paste" => Some(FPaste),
            "B.Paste" => Some(BPaste),
            "F.SilkS" => Some(FSilkS),
            "B.SilkS" => Some(BSilkS),
            "F.Mask" => Some(FMask),
            "B.Mask" => Some(BMask),
            "Dwgs.User" => Some(DwgsUser),
            "Cmts.User" => Some(CmtsUser),
            "Eco1.User" => Some(Eco1User),
            "Eco2.User" => Some(Eco2User),
            "Edge.Cuts" => Some(EdgeCuts),
            "Margin" => Some(Margin),
            "F.CrtYd" => Some(FCrtYd),
            "B.CrtYd" => Some(BCrtYd),
            "F.Fab" => Some(FFab),
            "B.Fab" => Some(BFab),
            "Rescue" => Some(Rescue),
            _ => None,
        }
    }

    /// `LSET::NameToLayer( wxString& )` (`common/lset.cpp:117`). Returns
    /// `None` where the C++ returns -1 *or* an out-of-range raw value (use
    /// [`name_to_layer_raw`](Self::name_to_layer_raw) for the exact C++
    /// integer semantics).
    pub fn name_to_layer(name: &str) -> Option<PcbLayerId> {
        PcbLayerId::from_i32(Self::name_to_layer_raw(name))
    }

    // ---- standard masks (lset.cpp:563-744) ---------------------------------

    /// `LSET::InternalCuMask()` (`lset.cpp:577`).
    pub fn internal_cu_mask() -> Lset {
        let mut s = Lset::new();
        for n in 1..=30 {
            if let Some(l) = PcbLayerId::inner_cu(n) {
                s.set(l);
            }
        }
        s
    }

    /// `LSET::AllCuMask( aCuLayerCount )` (`lset.cpp:599`).
    pub fn all_cu_mask(cu_layer_count: i32) -> Lset {
        Lset::from_layers(&crate::layer_ids::copper_layer_range(cu_layer_count))
    }

    /// `LSET::AllCuMask()` — all 32 copper layers.
    pub fn all_cu() -> Lset {
        Lset::all_cu_mask(MAX_CU_LAYERS as i32)
    }

    /// `LSET::ExternalCuMask()` (`lset.cpp:634`).
    pub fn external_cu_mask() -> Lset {
        Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::BCu])
    }

    /// `LSET::AllLayersMask()` (`lset.cpp:641`): `LSET().set()` — every one
    /// of the 128 bits, including bits with no named layer (KiCad parity).
    pub fn all_layers_mask() -> Lset {
        let mut s = Lset::new();
        s.set_all();
        s
    }

    /// `LSET::AllNonCuMask()` (`lset.cpp:617`): all 128 bits minus the 32
    /// copper layers (the copper iterator only visits F_Cu, In1..In30, B_Cu).
    pub fn all_non_cu_mask() -> Lset {
        let mut s = Lset::all_layers_mask();
        s.clear_copper_layers();
        s
    }

    /// `LSET::FrontTechMask()` (`lset.cpp:662`).
    pub fn front_tech_mask() -> Lset {
        use PcbLayerId::*;
        Lset::from_layers(&[FSilkS, FMask, FAdhes, FPaste, FCrtYd, FFab])
    }

    /// `LSET::BackTechMask()` (`lset.cpp:648`).
    pub fn back_tech_mask() -> Lset {
        use PcbLayerId::*;
        Lset::from_layers(&[BSilkS, BMask, BAdhes, BPaste, BCrtYd, BFab])
    }

    /// `LSET::FrontBoardTechMask()` (`lset.cpp:669`).
    pub fn front_board_tech_mask() -> Lset {
        use PcbLayerId::*;
        Lset::from_layers(&[FSilkS, FMask, FAdhes, FPaste])
    }

    /// `LSET::BackBoardTechMask()` (`lset.cpp:655`).
    pub fn back_board_tech_mask() -> Lset {
        use PcbLayerId::*;
        Lset::from_layers(&[BSilkS, BMask, BAdhes, BPaste])
    }

    /// `LSET::AllTechMask()` (`lset.cpp:676`).
    pub fn all_tech_mask() -> Lset {
        Lset::back_tech_mask() | Lset::front_tech_mask()
    }

    /// `LSET::AllBoardTechMask()` (`lset.cpp:683`).
    pub fn all_board_tech_mask() -> Lset {
        Lset::back_board_tech_mask() | Lset::front_board_tech_mask()
    }

    /// `LSET::UserMask()` (`lset.cpp:690`).
    pub fn user_mask() -> Lset {
        use PcbLayerId::*;
        Lset::from_layers(&[DwgsUser, CmtsUser, Eco1User, Eco2User, EdgeCuts, Margin])
    }

    /// `LSET::PhysicalLayersMask()` (`lset.cpp:697`).
    pub fn physical_layers_mask() -> Lset {
        Lset::all_board_tech_mask() | Lset::all_cu()
    }

    /// `LSET::UserDefinedLayersMask( count )` (`lset.cpp:704`).
    pub fn user_defined_layers_mask(user_defined_layer_count: i32) -> Lset {
        let mut s = Lset::new();
        for n in 1..=user_defined_layer_count.min(MAX_USER_DEFINED_LAYERS as i32) {
            if let Some(l) = PcbLayerId::user(n) {
                s.set(l);
            }
        }
        s
    }

    /// `LSET::FrontMask()` (`lset.cpp:722`).
    pub fn front_mask() -> Lset {
        let mut s = Lset::front_tech_mask();
        s.set(PcbLayerId::FCu);
        s
    }

    /// `LSET::BackMask()` (`lset.cpp:729`).
    pub fn back_mask() -> Lset {
        let mut s = Lset::back_tech_mask();
        s.set(PcbLayerId::BCu);
        s
    }

    /// `LSET::SideSpecificMask()` (`lset.cpp:736`).
    pub fn side_specific_mask() -> Lset {
        Lset::back_tech_mask() | Lset::front_tech_mask() | Lset::all_cu()
    }

    /// `LSET::FrontAssembly()` (`lset.cpp:563`).
    pub fn front_assembly() -> Lset {
        use PcbLayerId::*;
        Lset::from_layers(&[FSilkS, FMask, FFab, FCrtYd])
    }

    /// `LSET::BackAssembly()` (`lset.cpp:570`).
    pub fn back_assembly() -> Lset {
        use PcbLayerId::*;
        Lset::from_layers(&[BSilkS, BMask, BFab, BCrtYd])
    }
}

impl std::ops::BitOr for Lset {
    type Output = Lset;
    fn bitor(self, rhs: Lset) -> Lset {
        Lset([self.0[0] | rhs.0[0], self.0[1] | rhs.0[1]])
    }
}

impl std::ops::BitOrAssign for Lset {
    fn bitor_assign(&mut self, rhs: Lset) {
        self.0[0] |= rhs.0[0];
        self.0[1] |= rhs.0[1];
    }
}

impl std::ops::BitAnd for Lset {
    type Output = Lset;
    fn bitand(self, rhs: Lset) -> Lset {
        Lset([self.0[0] & rhs.0[0], self.0[1] & rhs.0[1]])
    }
}

impl std::ops::BitAndAssign for Lset {
    fn bitand_assign(&mut self, rhs: Lset) {
        self.0[0] &= rhs.0[0];
        self.0[1] &= rhs.0[1];
    }
}

impl std::ops::Not for Lset {
    type Output = Lset;
    fn not(self) -> Lset {
        Lset([!self.0[0], !self.0[1]])
    }
}

impl FromIterator<PcbLayerId> for Lset {
    fn from_iter<T: IntoIterator<Item = PcbLayerId>>(iter: T) -> Lset {
        let mut s = Lset::new();
        for l in iter {
            if l as i32 >= 0 {
                s.set(l);
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (b) LSET name <-> layer round-trip over all layers incl. user layers.
    #[test]
    fn name_round_trip_all_layers() {
        for layer in PcbLayerId::board_layers() {
            let name = Lset::name(layer);
            assert_eq!(
                Lset::name_to_layer(&name),
                Some(layer),
                "round-trip failed for {layer:?} ({name})"
            );
        }
    }

    /// (c) canonical names hand-checked against `lset.cpp:188-258`
    /// (`LSET::Name`) and `lset.cpp:117-140` (`NameToLayer`).
    #[test]
    fn canonical_names_match_lset_cpp() {
        let expected: &[(PcbLayerId, &str)] = &[
            (PcbLayerId::FCu, "F.Cu"),
            (PcbLayerId::BCu, "B.Cu"),
            (PcbLayerId::In1Cu, "In1.Cu"),
            (PcbLayerId::In30Cu, "In30.Cu"),
            (PcbLayerId::FMask, "F.Mask"),
            (PcbLayerId::BMask, "B.Mask"),
            (PcbLayerId::FSilkS, "F.SilkS"),
            (PcbLayerId::BSilkS, "B.SilkS"),
            (PcbLayerId::FAdhes, "F.Adhes"),
            (PcbLayerId::BAdhes, "B.Adhes"),
            (PcbLayerId::FPaste, "F.Paste"),
            (PcbLayerId::BPaste, "B.Paste"),
            (PcbLayerId::DwgsUser, "Dwgs.User"),
            (PcbLayerId::CmtsUser, "Cmts.User"),
            (PcbLayerId::Eco1User, "Eco1.User"),
            (PcbLayerId::Eco2User, "Eco2.User"),
            (PcbLayerId::EdgeCuts, "Edge.Cuts"),
            (PcbLayerId::Margin, "Margin"),
            (PcbLayerId::FCrtYd, "F.CrtYd"),
            (PcbLayerId::BCrtYd, "B.CrtYd"),
            (PcbLayerId::FFab, "F.Fab"),
            (PcbLayerId::BFab, "B.Fab"),
            (PcbLayerId::Rescue, "Rescue"),
            // User.N = (id - Rescue)/2: User_1=39 -> (39-37)/2 = 1
            (PcbLayerId::User1, "User.1"),
            (PcbLayerId::User45, "User.45"),
        ];
        for (layer, name) in expected {
            assert_eq!(Lset::name(*layer), *name);
        }
        assert_eq!(Lset::name(PcbLayerId::UndefinedLayer), "UNDEFINED");
    }

    #[test]
    fn masks() {
        assert_eq!(Lset::all_cu().count(), 32);
        assert_eq!(Lset::internal_cu_mask().count(), 30);
        assert_eq!(Lset::external_cu_mask().count(), 2);
        // AllLayersMask is LSET().set(): all 128 bits (lset.cpp:641)
        assert_eq!(Lset::all_layers_mask().count(), 128);
        // AllNonCuMask = 128 - 32 copper layers (lset.cpp:617)
        assert_eq!(Lset::all_non_cu_mask().count(), 96);
        assert_eq!(Lset::all_tech_mask().count(), 12);
        assert_eq!(Lset::user_mask().count(), 6);
        assert_eq!(Lset::user_defined_layers_mask(45).count(), 45);
        assert_eq!(Lset::user_defined_layers_mask(4).count(), 4);
        // AllCuMask(4) = F, In1, In2, B
        let cu4 = Lset::all_cu_mask(4);
        assert_eq!(cu4.count(), 4);
        assert!(cu4.test(PcbLayerId::In2Cu) && !cu4.test(PcbLayerId::In3Cu));
    }

    #[test]
    fn cu_stack_order() {
        let mut s = Lset::new();
        s.set(PcbLayerId::BCu);
        s.set(PcbLayerId::FCu);
        s.set(PcbLayerId::In2Cu);
        s.set(PcbLayerId::In1Cu);
        assert_eq!(
            s.cu_stack(),
            vec![
                PcbLayerId::FCu,
                PcbLayerId::In1Cu,
                PcbLayerId::In2Cu,
                PcbLayerId::BCu
            ]
        );
    }

    #[test]
    fn flip_standard_layers() {
        // 4-layer board: F.Cu+In1+B.Cu+F.SilkS+Edge.Cuts
        let mut s = Lset::from_layers(&[
            PcbLayerId::FCu,
            PcbLayerId::In1Cu,
            PcbLayerId::BCu,
            PcbLayerId::FSilkS,
            PcbLayerId::EdgeCuts,
        ]);
        s.flip_standard_layers(4);
        assert!(s.test(PcbLayerId::FCu) && s.test(PcbLayerId::BCu));
        // In1 -> In2 on a 4-layer board
        assert!(s.test(PcbLayerId::In2Cu) && !s.test(PcbLayerId::In1Cu));
        assert!(s.test(PcbLayerId::BSilkS) && !s.test(PcbLayerId::FSilkS));
        assert!(s.test(PcbLayerId::EdgeCuts));
    }

    /// Port of `qa/tests/pcbnew/test_lset.cpp` `FmtHex` / `FmtBin`.
    #[test]
    fn fmt_hex_bin_cpp_cases() {
        let cases: &[(Lset, &str, &str)] = &[
            (
                Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::FFab]),
                "00000000_00000000_00000008_00000001",
                "0000_0000|0000_0000|0000_0000|0000_0000|0000_0000|0000_0000|0000_0000|0000_0000|\
                 0000_0000|0000_0000|0000_0000|0000_1000|0000_0000|0000_0000|0000_0000|0000_0001",
            ),
            (
                Lset::from_layers(&[
                    PcbLayerId::In14Cu,
                    PcbLayerId::BAdhes,
                    PcbLayerId::Rescue,
                ]),
                "00000000_00000000_00000020_40000800",
                "0000_0000|0000_0000|0000_0000|0000_0000|0000_0000|0000_0000|0000_0000|0000_0000|\
                 0000_0000|0000_0000|0000_0000|0010_0000|0100_0000|0000_0000|0000_1000|0000_0000",
            ),
        ];

        for (set, hex, bin) in cases {
            assert_eq!(set.fmt_hex(), *hex);
            assert_eq!(set.fmt_bin(), *bin);
            // ParseHex round-trips
            let mut parsed = Lset::new();
            assert_eq!(parsed.parse_hex(hex), hex.len());
            assert_eq!(parsed, *set);
        }
    }

    /// Port of `test_lset.cpp` `LSETNameToLayerInternalCuLayers` /
    /// `LSETNameToLayerUserDefinedLayers`: the C++ returns the raw integer
    /// even beyond the real layer range.
    #[test]
    fn name_to_layer_raw_dynamic() {
        for i in 1..=300 {
            assert_eq!(
                Lset::name_to_layer_raw(&format!("In{i}.Cu")),
                PcbLayerId::In1Cu as i32 + (i - 1) * 2
            );
            assert_eq!(
                Lset::name_to_layer_raw(&format!("User.{i}")),
                PcbLayerId::User1 as i32 + (i - 1) * 2
            );
        }
        assert_eq!(Lset::name_to_layer_raw("NotALayer"), -1);
        assert_eq!(Lset::name_to_layer_raw("User.0"), -1);
        assert_eq!(Lset::name_to_layer_raw("In0.Cu"), -1);
    }

    /// `SeqStackupTop2Bottom` order (`lset.cpp:343`) on a 4-layer board with
    /// tech layers.
    #[test]
    fn seq_stackup_top2bottom() {
        use PcbLayerId::*;
        let set = Lset::from_layers(&[
            FCu, In1Cu, In2Cu, BCu, FSilkS, BSilkS, EdgeCuts, User1, DwgsUser,
        ]);

        assert_eq!(
            set.seq_stackup_top2bottom(None),
            vec![EdgeCuts, DwgsUser, User1, FSilkS, FCu, In1Cu, In2Cu, BCu, BSilkS]
        );

        // selected layer hoisted to the front
        assert_eq!(
            set.seq_stackup_top2bottom(Some(In2Cu)),
            vec![In2Cu, EdgeCuts, DwgsUser, User1, FSilkS, FCu, In1Cu, BCu, BSilkS]
        );
    }

    /// `SeqStackupForPlotting` order (`lset.cpp:404`).
    #[test]
    fn seq_stackup_for_plotting() {
        use PcbLayerId::*;
        let set = Lset::from_layers(&[
            FCu, In1Cu, BCu, FMask, BMask, EdgeCuts, Margin, User1, CmtsUser,
        ]);

        assert_eq!(
            set.seq_stackup_for_plotting(),
            vec![BCu, BMask, In1Cu, FCu, FMask, CmtsUser, User1, Margin, EdgeCuts]
        );
    }

    proptest::proptest! {
        /// ParseHex is the inverse of FmtHex for any 128-bit set.
        #[test]
        fn prop_fmt_hex_round_trip(w0: u64, w1: u64) {
            let set = Lset([w0, w1]);
            let hex = set.fmt_hex();
            let mut parsed = Lset::new();
            proptest::prop_assert_eq!(parsed.parse_hex(&hex), hex.len());
            proptest::prop_assert_eq!(parsed, set);
        }

        /// FmtBin has one bit per layer and agrees with test().
        #[test]
        fn prop_fmt_bin_bit_count(w0: u64, w1: u64) {
            let set = Lset([w0, w1]);
            let bin = set.fmt_bin();
            let ones = bin.chars().filter(|c| *c == '1').count();
            proptest::prop_assert_eq!(ones as u32, set.count());
        }
    }

    #[test]
    fn extract_layer() {
        assert_eq!(Lset::new().extract_layer(), PcbLayerId::UnselectedLayer);
        let mut s = Lset::new();
        s.set(PcbLayerId::FCu);
        assert_eq!(s.extract_layer(), PcbLayerId::FCu);
        s.set(PcbLayerId::BCu);
        assert_eq!(s.extract_layer(), PcbLayerId::UndefinedLayer);
    }
}
