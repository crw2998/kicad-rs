//! `kicad-core`: Rust port of KiCad's core utility types.
//!
//! C++ sources of truth (paths relative to the KiCad tree):
//! - `include/kiid.h` + `common/kiid.cpp`            -> [`kiid`]
//! - `include/base_units.h`                          -> [`base_units`]
//! - `include/eda_units.h` + `common/eda_units.cpp`  -> [`eda_units`] (non-UI parts)
//! - `libs/kimath/include/math/util.h` (+ .cpp)      -> [`math_util`]
//! - `libs/core/include/core/minoptmax.h`            -> [`minoptmax`]
//! - `common/string_utils.cpp` (natural sort, wildcard) -> [`string_utils`]
//! - `libs/core/.../version_compare.h` (+ .cpp)      -> [`version_compare`]

#![forbid(unsafe_code)]

pub mod base_units;
pub mod eda_units;
pub mod kiid;
pub mod math_util;
pub mod minoptmax;
pub mod string_utils;
pub mod version_compare;

pub use base_units::{
    EdaIuScale, ARC_HIGH_DEF, ARC_LOW_DEF, DRAW_SHEET_IU_SCALE, GERB_IU_SCALE, PCB_IU_SCALE,
    SCH_IU_SCALE, UNITY_SCALE,
};
pub use eda_units::{EdaDataType, EdaUnits};
pub use kiid::{Kiid, KiidNilSetReset, KiidPath, Timestamp, NIL_UUID};
pub use math_util::{kiround, kiround_i64, rescale_i32, rescale_i64};
pub use minoptmax::MinOptMax;
pub use string_utils::{str_num_cmp, str_num_cmp_ordering, wild_compare_string};
pub use version_compare::{compare_version_strings, parse_version_string};
