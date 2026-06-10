//! `PCB_BARCODE` (`pcbnew/pcb_barcode.h`, `pcb_barcode.cpp`) — data model.
//!
//! The barcode geometry synthesis (`AssembleBarcode`, zint rendering into
//! `m_poly`) is not ported; only the serialized fields are modeled.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0};
use kicad_math::vector2d::Vector2I;

use crate::board_item::BoardItemCommon;
use crate::layer_ids::PcbLayerId;
use crate::pcb_text::PcbText;

/// `BARCODE_T` (`pcb_barcode.h:43`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum BarcodeT {
    Code39 = 0,
    Code128 = 1,
    DataMatrix = 2,
    #[default]
    QrCode = 3,
    MicroQrCode = 4,
}

/// `BARCODE_ECC_T` (`pcb_barcode.h:52`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum BarcodeEccT {
    #[default]
    L = 1,
    M = 2,
    Q = 3,
    H = 4,
}

/// `PCB_BARCODE` (`pcb_barcode.h:77`).
#[derive(Debug, Clone)]
pub struct PcbBarcode {
    pub item: BoardItemCommon,
    /// `m_width` (ctor 40 mm).
    pub width: i32,
    /// `m_height` (ctor 40 mm).
    pub height: i32,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_margin` — margin around the barcode (only valid for knockout).
    pub margin: Vector2I,
    /// `m_text` — embedded human-readable text (its visibility is the
    /// serialized `hide` flag, its string the barcode content).
    pub text: PcbText,
    /// `m_kind` (ctor QR_CODE).
    pub kind: BarcodeT,
    /// `m_angle` (ctor 0).
    pub angle: EdaAngle,
    /// `m_errorCorrection` (ctor L).
    pub error_correction: BarcodeEccT,
}

impl Default for PcbBarcode {
    /// `PCB_BARCODE::PCB_BARCODE( BOARD_ITEM* )` (`pcb_barcode.cpp:62`):
    /// 40 mm square QR code with ECC L on Dwgs_User.
    fn default() -> Self {
        PcbBarcode {
            item: BoardItemCommon::new(PcbLayerId::DwgsUser),
            width: PCB_IU_SCALE.mm_to_iu(40.0),
            height: PCB_IU_SCALE.mm_to_iu(40.0),
            pos: Vector2I::new(0, 0),
            margin: Vector2I::new(0, 0),
            text: PcbText::new_board_text(),
            kind: BarcodeT::QrCode,
            angle: ANGLE_0,
            error_correction: BarcodeEccT::L,
        }
    }
}

impl PcbBarcode {
    /// `PCB_BARCODE::SetTextSize` (`pcb_barcode.cpp:263`) minus the
    /// `AssembleBarcode()` re-render.
    pub fn set_text_size(&mut self, text_size: i32) {
        let sz = std::cmp::max(1, text_size);
        self.text.text.attrs.size = Vector2I::new(sz, sz);
        self.text.text.attrs.stroke_width =
            std::cmp::max(1, kicad_eda::eda_text::get_pen_size_for_normal(sz));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pcb_barcode.cpp:62` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let b = PcbBarcode::default();
        assert_eq!(b.item.layer, PcbLayerId::DwgsUser);
        assert_eq!(b.width, 40_000_000);
        assert_eq!(b.height, 40_000_000);
        assert_eq!(b.kind, BarcodeT::QrCode);
        assert_eq!(b.error_correction, BarcodeEccT::L);
        assert_eq!(b.angle, ANGLE_0);
        assert!(b.text.text.visible);
    }
}
