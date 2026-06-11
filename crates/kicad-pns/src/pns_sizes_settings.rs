//! Ported from `pcbnew/router/pns_sizes_settings.h/.cpp` —
//! `PNS::SIZES_SETTINGS` (data only; the board-import constructor lives with
//! the interface layer).

use std::collections::BTreeMap;

use crate::pns_via::ViaType;

/// PNS layer ids for the defaults of `GetLayerTop`/`GetLayerBottom`.
/// NOTE(kicad parity): the C++ returns `F_Cu`/`B_Cu` board ids; in the PNS
/// remapped space the front layer is 0. The bottom default is
/// interface-defined; we use `i32::MAX` as a placeholder sentinel.
pub const PNS_LAYER_TOP_DEFAULT: i32 = 0;
pub const PNS_LAYER_BOTTOM_DEFAULT: i32 = i32::MAX;

/// `PNS::SIZES_SETTINGS`.
#[derive(Clone, Debug)]
pub struct SizesSettings {
    pub clearance: i32,
    pub min_clearance: i32,
    pub track_width: i32,
    pub track_width_is_explicit: bool,
    pub board_min_track_width: i32,

    pub via_type: ViaType,
    pub via_diameter: i32,
    pub via_drill: i32,

    pub diff_pair_width: i32,
    pub diff_pair_gap: i32,
    pub diff_pair_via_gap: i32,
    pub diff_pair_via_gap_same_as_trace_gap: bool,

    pub hole_to_hole: i32,
    pub diff_pair_hole_to_hole: i32,

    layer_pairs: BTreeMap<i32, i32>,

    pub clearance_source: String,
    pub width_source: String,
    pub diff_pair_width_source: String,
    pub diff_pair_gap_source: String,
}

impl Default for SizesSettings {
    fn default() -> Self {
        SizesSettings {
            clearance: 0,
            min_clearance: 0,
            track_width: 155000,
            track_width_is_explicit: true,
            board_min_track_width: 0,
            via_type: ViaType::Through,
            via_diameter: 600000,
            via_drill: 250000,
            diff_pair_width: 125000,
            diff_pair_gap: 180000,
            diff_pair_via_gap: 180000,
            diff_pair_via_gap_same_as_trace_gap: true,
            hole_to_hole: 0,
            diff_pair_hole_to_hole: 0,
            layer_pairs: BTreeMap::new(),
            clearance_source: String::new(),
            width_source: String::new(),
            diff_pair_width_source: String::new(),
            diff_pair_gap_source: String::new(),
        }
    }
}

impl SizesSettings {
    /// `DiffPairViaGap()`
    pub fn diff_pair_via_gap(&self) -> i32 {
        if self.diff_pair_via_gap_same_as_trace_gap {
            self.diff_pair_gap
        } else {
            self.diff_pair_via_gap
        }
    }

    /// `ClearLayerPairs()`
    pub fn clear_layer_pairs(&mut self) {
        self.layer_pairs.clear();
    }

    /// `AddLayerPair( aL1, aL2 )`
    pub fn add_layer_pair(&mut self, l1: i32, l2: i32) {
        let top = l1.min(l2);
        let bottom = l1.max(l2);

        self.layer_pairs.insert(bottom, top);
        self.layer_pairs.insert(top, bottom);
    }

    /// `PairedLayer( aLayerId )`
    pub fn paired_layer(&self, layer_id: i32) -> Option<i32> {
        self.layer_pairs.get(&layer_id).copied()
    }

    /// `GetLayerTop()`
    pub fn layer_top(&self) -> i32 {
        match self.layer_pairs.iter().next() {
            Some((first, _)) => *first,
            None => PNS_LAYER_TOP_DEFAULT,
        }
    }

    /// `GetLayerBottom()`
    pub fn layer_bottom(&self) -> i32 {
        match self.layer_pairs.iter().next() {
            Some((_, second)) => *second,
            None => PNS_LAYER_BOTTOM_DEFAULT,
        }
    }
}
