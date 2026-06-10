//! `SCH_BITMAP` (`eeschema/sch_bitmap.h`, `eeschema/sch_bitmap.cpp`) over a
//! data-model `REFERENCE_IMAGE` (`include/reference_image.h`,
//! `common/reference_image.cpp`).
//!
//! The C++ `BITMAP_BASE` owns a decoded `wxImage`; the data model stores the
//! raw image bytes exactly as serialized in the `(image … (data …))` token,
//! plus the scale.  Decoding is a rendering concern.

use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_item::SchItemCommon;

/// Data-model subset of `REFERENCE_IMAGE`: position, scale, raw bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceImage {
    /// `m_pos` (image center).
    pub pos: Vector2I,
    /// `BITMAP_BASE::m_scale` — image "zoom"; 1.0 = original size
    /// (serialized as `(scale …)` only when != 1.0,
    /// `sch_io_kicad_sexpr.cpp:1166`).
    pub image_scale: f64,
    /// The raw (PNG/JPEG/…) bytes as stored in the file's base64 `(data …)`
    /// blob.
    pub data: Vec<u8>,
}

impl Default for ReferenceImage {
    /// `REFERENCE_IMAGE::REFERENCE_IMAGE( const EDA_IU_SCALE& )`
    /// (`reference_image.cpp:68`): position (0,0), empty bitmap, scale 1.0.
    fn default() -> Self {
        ReferenceImage {
            pos: Vector2I::new(0, 0),
            image_scale: 1.0,
            data: Vec::new(),
        }
    }
}

/// `SCH_BITMAP`.
#[derive(Debug, Clone, PartialEq)]
pub struct SchBitmap {
    /// Flattened `SCH_ITEM` state (layer `LAYER_NOTES`,
    /// `sch_bitmap.cpp:53`).
    pub common: SchItemCommon,
    /// `m_referenceImage`.
    pub reference_image: ReferenceImage,
}

impl Default for SchBitmap {
    fn default() -> Self {
        SchBitmap::new(Vector2I::new(0, 0))
    }
}

impl SchBitmap {
    /// `SCH_BITMAP::SCH_BITMAP( const VECTOR2I& )` (`sch_bitmap.cpp:48`).
    pub fn new(pos: Vector2I) -> Self {
        SchBitmap {
            common: SchItemCommon::new(SchLayerId::Notes),
            reference_image: ReferenceImage {
                pos,
                ..ReferenceImage::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_defaults() {
        // sch_bitmap.cpp:48-55, reference_image.cpp:68
        let b = SchBitmap::default();
        assert_eq!(b.common.layer, SchLayerId::Notes);
        assert_eq!(b.reference_image.image_scale, 1.0);
        assert!(b.reference_image.data.is_empty());
    }
}
