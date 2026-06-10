//! `PAD` (`pcbnew/pad.h`, `pcbnew/pad.cpp`) — a pad on top of [`Padstack`].
//!
//! Local clearances / margins / thermal settings all live in the padstack
//! (LEVEL-1 overrides); the PAD itself adds identity and fabrication
//! attributes. Effective-shape computation, polygon caches and DRC helpers
//! are not ported.

use std::collections::BTreeMap;

use kicad_core::eda_units::mils_to_iu;
use kicad_math::vector2d::Vector2I;

use crate::board_item::{BoardConnectedItem, BoardItemCommon};
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::padstack::{
    PadAttrib, PadDrillShape, PadProp, PadShape, Padstack, ALL_LAYERS,
};
use crate::pcb_track::ZoneLayerOverride;

/// `PAD_SIM_ELECTRICAL_TYPE` (`pad.h:56`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum PadSimElectricalType {
    #[default]
    None = 0,
    Source = 1,
    Sink = 2,
}

/// `RECT_CHAMFER_POSITIONS` (`convert_basic_shapes_to_polygon.h:34`):
/// bit-OR of corners to chamfer, relative to a pad with orientation 0.
pub const RECT_NO_CHAMFER: i32 = 0;
pub const RECT_CHAMFER_TOP_LEFT: i32 = 1;
pub const RECT_CHAMFER_TOP_RIGHT: i32 = 2;
pub const RECT_CHAMFER_BOTTOM_LEFT: i32 = 4;
pub const RECT_CHAMFER_BOTTOM_RIGHT: i32 = 8;
pub const RECT_CHAMFER_ALL: i32 = RECT_CHAMFER_BOTTOM_RIGHT
    | RECT_CHAMFER_BOTTOM_LEFT
    | RECT_CHAMFER_TOP_RIGHT
    | RECT_CHAMFER_TOP_LEFT;

/// `PAD` (`pad.h:64`).
#[derive(Debug, Clone)]
pub struct Pad {
    pub item: BoardItemCommon,
    pub connected: BoardConnectedItem,
    /// `m_number` — pad name (pin number in schematic).
    pub number: String,
    /// `m_pinFunction` — pin name in schematic.
    pub pin_function: String,
    /// `m_pinType` — pin electrical type in schematic.
    pub pin_type: String,
    /// `m_pos` — pad position on board.
    pub pos: Vector2I,
    /// `m_padStack`.
    pub padstack: Padstack,
    /// `m_subRatsnest` (ctor 0; not serialized).
    pub sub_ratsnest: i32,
    /// `m_attribute` (ctor `PAD_ATTRIB::PTH`).
    pub attribute: PadAttrib,
    /// `m_property` (ctor `PAD_PROP::NONE`).
    pub property: PadProp,
    /// `m_lengthPadToDie` (ctor 0).
    pub length_pad_to_die: i32,
    /// `m_delayPadToDie` (ctor 0).
    pub delay_pad_to_die: i32,
    /// `m_simElectricalType` (default NONE).
    pub sim_electrical_type: PadSimElectricalType,
    /// `m_zoneLayerOverrides` (computed; not serialized).
    pub zone_layer_overrides: BTreeMap<PcbLayerId, ZoneLayerOverride>,
}

impl Default for Pad {
    /// `PAD::PAD( FOOTPRINT* )` (`pad.cpp:81`): 60 mil circular pad with a
    /// 30 mil circular drill, PTH attribute, PTH layer mask, round-rect
    /// radius ratio 0.25, chamfer ratio 0.2 with no chamfered corners.
    fn default() -> Self {
        let mut padstack = Padstack::new();
        let size = mils_to_iu(&kicad_core::base_units::PCB_IU_SCALE, 60);
        let drill = mils_to_iu(&kicad_core::base_units::PCB_IU_SCALE, 30);

        {
            let props = padstack.copper_layer_mut(ALL_LAYERS);
            props.shape.size = Vector2I::new(size, size);
            props.shape.shape = PadShape::Circle;
            props.shape.anchor_shape = PadShape::Circle;
            props.shape.round_rect_radius_ratio = 0.25; // IPC-7351C
            props.shape.chamfered_rect_ratio = 0.2;
            props.shape.chamfered_rect_positions = RECT_NO_CHAMFER;
        }

        padstack.drill.size = Vector2I::new(drill, drill);
        padstack.drill.shape = PadDrillShape::Circle;
        padstack.layer_set = Pad::pth_mask();

        Pad {
            item: BoardItemCommon::default(),
            connected: BoardConnectedItem::default(),
            number: String::new(),
            pin_function: String::new(),
            pin_type: String::new(),
            pos: Vector2I::new(0, 0),
            padstack,
            sub_ratsnest: 0,
            attribute: PadAttrib::Pth,
            property: PadProp::None,
            length_pad_to_die: 0,
            delay_pad_to_die: 0,
            sim_electrical_type: PadSimElectricalType::None,
            zone_layer_overrides: BTreeMap::new(),
        }
    }
}

impl Pad {
    /// `PAD::PTHMask` (`pad.cpp:372`): all copper + F.Mask/B.Mask.
    pub fn pth_mask() -> Lset {
        Lset::all_cu() | Lset::from_layers(&[PcbLayerId::FMask, PcbLayerId::BMask])
    }

    /// `PAD::SMDMask` (`pad.cpp:379`).
    pub fn smd_mask() -> Lset {
        Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::FPaste, PcbLayerId::FMask])
    }

    /// `PAD::ConnSMDMask` (`pad.cpp:386`).
    pub fn conn_smd_mask() -> Lset {
        Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::FMask])
    }

    /// `PAD::UnplatedHoleMask` (`pad.cpp:393`).
    pub fn unplated_hole_mask() -> Lset {
        Lset::from_layers(&[
            PcbLayerId::FCu,
            PcbLayerId::BCu,
            PcbLayerId::FMask,
            PcbLayerId::BMask,
        ])
    }

    /// `PAD::ApertureMask` (`pad.cpp:400`).
    pub fn aperture_mask() -> Lset {
        Lset::from_layers(&[PcbLayerId::FPaste])
    }

    /// `GetLocalClearance` (`pad.h:606`) — stored in the padstack.
    pub fn local_clearance(&self) -> Option<i32> {
        self.padstack.copper_layer(PcbLayerId::FCu).clearance
    }

    /// `HasHole` (`pad.h`): drill size x > 0.
    pub fn has_hole(&self) -> bool {
        self.padstack.drill.size.x > 0
    }

    /// `IsAperturePad`: an aperture pad is on no copper layer.
    pub fn is_aperture_pad(&self) -> bool {
        (self.padstack.layer_set & Lset::all_cu()).is_empty()
    }

    /// `IsFlipped`: pads of footprints on the back are on B_Cu.
    pub fn is_flipped(&self) -> bool {
        self.item.layer == PcbLayerId::BCu
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pad.cpp:81` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let p = Pad::default();
        // 60 mils = 1.524mm = 1_524_000 IU; 30 mils drill
        assert_eq!(p.padstack.size(ALL_LAYERS), Vector2I::new(1_524_000, 1_524_000));
        assert_eq!(p.padstack.drill.size, Vector2I::new(762_000, 762_000));
        assert_eq!(p.padstack.shape(ALL_LAYERS), PadShape::Circle);
        assert_eq!(
            p.padstack.copper_layer(ALL_LAYERS).shape.anchor_shape,
            PadShape::Circle
        );
        assert_eq!(p.padstack.drill.shape, PadDrillShape::Circle);
        assert_eq!(p.attribute, PadAttrib::Pth);
        assert_eq!(p.property, PadProp::None);
        assert_eq!(
            p.padstack.copper_layer(ALL_LAYERS).shape.round_rect_radius_ratio,
            0.25
        );
        assert_eq!(
            p.padstack.copper_layer(ALL_LAYERS).shape.chamfered_rect_ratio,
            0.2
        );
        assert_eq!(p.padstack.layer_set, Pad::pth_mask());
        assert_eq!(p.length_pad_to_die, 0);
        assert_eq!(p.delay_pad_to_die, 0);
        assert!(p.has_hole());
        assert!(!p.is_aperture_pad());
    }

    /// Standard masks (`pad.cpp:372-404`).
    #[test]
    fn standard_masks() {
        assert_eq!(Pad::pth_mask().count(), 34);
        assert_eq!(Pad::smd_mask().count(), 3);
        assert_eq!(Pad::conn_smd_mask().count(), 2);
        assert_eq!(Pad::unplated_hole_mask().count(), 4);
        assert_eq!(Pad::aperture_mask().count(), 1);
    }
}
