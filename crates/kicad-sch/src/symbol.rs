//! `SYMBOL` base class for `LIB_SYMBOL` and `SCH_SYMBOL`
//! (`eeschema/symbol.h`).

use crate::transform::Transform;

/// `SYMBOL_ORIENTATION_T` (`symbol.h:34`).  These are plain ints in the C++
/// because rotation and mirror values are OR-combined.
pub mod symbol_orientation {
    /// `SYM_NORMAL` — no rotation or mirror.
    pub const SYM_NORMAL: i32 = 0;
    /// `SYM_ROTATE_CLOCKWISE` — rotate -90 (incremental).
    pub const SYM_ROTATE_CLOCKWISE: i32 = 1;
    /// `SYM_ROTATE_COUNTERCLOCKWISE` — rotate +90 (incremental).
    pub const SYM_ROTATE_COUNTERCLOCKWISE: i32 = 2;
    /// `SYM_ORIENT_0`.
    pub const SYM_ORIENT_0: i32 = 3;
    /// `SYM_ORIENT_90`.
    pub const SYM_ORIENT_90: i32 = 4;
    /// `SYM_ORIENT_180`.
    pub const SYM_ORIENT_180: i32 = 5;
    /// `SYM_ORIENT_270`.
    pub const SYM_ORIENT_270: i32 = 6;
    /// `SYM_MIRROR_X` — mirror around the X axis (OR-able flag).
    pub const SYM_MIRROR_X: i32 = 0x100;
    /// `SYM_MIRROR_Y` — mirror around the Y axis (OR-able flag).
    pub const SYM_MIRROR_Y: i32 = 0x200;
}

/// Flattened `SYMBOL` state (`SYMBOL::SYMBOL( EDA_ITEM*, KICAD_T )`,
/// `symbol.h:69`): pin name offset 0, pin names/numbers shown, all exclude
/// flags false, DNP false, identity transform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolCommon {
    /// `m_transform` — rotation/mirror transformation.
    pub transform: Transform,
    /// `m_pinNameOffset` — offset (IU) to draw the pin name; 0 = above the
    /// pin (ctor default 0; `LIB_SYMBOL` ctor overrides to 20 mils).
    pub pin_name_offset: i32,
    /// `m_showPinNames` (ctor default true).
    pub show_pin_names: bool,
    /// `m_showPinNumbers` (ctor default true).
    pub show_pin_numbers: bool,
    /// `m_excludedFromSim` (ctor default false).
    pub excluded_from_sim: bool,
    /// `m_excludedFromBOM` (ctor default false).
    pub excluded_from_bom: bool,
    /// `m_excludedFromBoard` (ctor default false).
    pub excluded_from_board: bool,
    /// `m_excludedFromPosFiles` (ctor default false).
    pub excluded_from_pos_files: bool,
    /// `m_DNP` (ctor default false).
    pub dnp: bool,
}

impl Default for SymbolCommon {
    /// `SYMBOL( EDA_ITEM* aParent, KICAD_T idType )` (`symbol.h:69`).
    fn default() -> Self {
        SymbolCommon {
            transform: Transform::default(),
            pin_name_offset: 0,
            show_pin_names: true,
            show_pin_numbers: true,
            excluded_from_sim: false,
            excluded_from_bom: false,
            excluded_from_board: false,
            excluded_from_pos_files: false,
            dnp: false,
        }
    }
}
