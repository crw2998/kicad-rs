//! `PCB_REFERENCE_IMAGE` (`pcbnew/pcb_reference_image.h`) + the shared
//! `REFERENCE_IMAGE` (`include/reference_image.h`) and the serialized subset
//! of `BITMAP_BASE` (`include/bitmap_base.h`).
//!
//! The wxImage/rendering machinery is not ported; the image is stored as the
//! raw (PNG) bytes exactly as embedded in the file.

use kicad_math::vector2d::Vector2I;

use crate::board_item::BoardItemCommon;

/// Serialized subset of `BITMAP_BASE` (`bitmap_base.h`).
#[derive(Debug, Clone, PartialEq)]
pub struct BitmapBase {
    /// `m_scale` (ctor 1.0): 1.0 = original size of bitmap.
    pub scale: f64,
    /// `m_ppi` (ctor 300).
    pub ppi: i32,
    /// `m_isMirroredX` / `m_isMirroredY` (ctor false).
    pub is_mirrored_x: bool,
    pub is_mirrored_y: bool,
    /// The image file bytes (PNG re-encoded on save; base64 in the file).
    pub image_data: Vec<u8>,
}

impl Default for BitmapBase {
    /// `BITMAP_BASE::BITMAP_BASE` (`common/bitmap_base.cpp:42`).
    fn default() -> Self {
        BitmapBase {
            scale: 1.0,
            ppi: 300,
            is_mirrored_x: false,
            is_mirrored_y: false,
            image_data: Vec::new(),
        }
    }
}

/// `REFERENCE_IMAGE` (`reference_image.h:42`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReferenceImage {
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_transformOriginOffset`.
    pub transform_origin_offset: Vector2I,
    /// `m_bitmapBase`.
    pub bitmap: BitmapBase,
}

/// `PCB_REFERENCE_IMAGE` (`pcb_reference_image.h:41`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PcbReferenceImage {
    pub item: BoardItemCommon,
    /// `m_referenceImage`.
    pub reference_image: ReferenceImage,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `bitmap_base.cpp:42` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let b = BitmapBase::default();
        assert_eq!(b.scale, 1.0);
        assert_eq!(b.ppi, 300);
        assert!(!b.is_mirrored_x && !b.is_mirrored_y);
    }
}
