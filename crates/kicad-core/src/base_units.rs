//! Port of `include/base_units.h`: internal-unit (IU) scales and the
//! conversion helpers attached to `EDA_IU_SCALE`.

/// Gerbview IU is 10 nanometers.
pub const GERB_IU_PER_MM: f64 = 1e5;
/// Pcbnew IU is 1 nanometer.
pub const PCB_IU_PER_MM: f64 = 1e6;
/// Drawing-sheet (page layout) internal units in microns.
pub const PL_IU_PER_MM: f64 = 1e3;
/// Schematic internal units: 1 IU = 100 nm (10000 IU per mm, mil-based grid).
pub const SCH_IU_PER_MM: f64 = 1e4;

/// Port of `struct EDA_IU_SCALE`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdaIuScale {
    pub iu_per_mm: f64,
    pub iu_per_mils: f64,
    /// Internal time units are attoseconds (IU per picosecond).
    pub iu_per_ps: f64,
    /// Internal delay units are attoseconds/mm.
    pub iu_per_ps_per_mm: f64,
    pub mm_per_iu: f64,
}

impl EdaIuScale {
    pub const fn new(iu_per_mm: f64) -> Self {
        EdaIuScale {
            iu_per_mm,
            iu_per_mils: iu_per_mm * 0.0254,
            iu_per_ps: 1e6,
            iu_per_ps_per_mm: 1e6,
            mm_per_iu: 1.0 / iu_per_mm,
        }
    }

    /// C++ `IUTomm()`.
    pub const fn iu_to_mm(&self, iu: i32) -> f64 {
        iu as f64 / self.iu_per_mm
    }

    /// C++ `mmToIU()`.
    ///
    /// NOTE(kicad parity): the C++ does a plain `(int)` cast after adding
    /// ±0.5 (truncation toward zero). For out-of-range values the C++ cast is
    /// UB; Rust's `as` saturates, which is the sane reduction of that.
    pub const fn mm_to_iu(&self, mm: f64) -> i32 {
        (if mm < 0.0 {
            mm * self.iu_per_mm - 0.5
        } else {
            mm * self.iu_per_mm + 0.5
        }) as i32
    }

    /// C++ `MilsToIU()`.
    pub const fn mils_to_iu(&self, mils: i32) -> i32 {
        let x = mils as f64 * self.iu_per_mils;
        (if x < 0.0 { x - 0.5 } else { x + 0.5 }) as i32
    }

    /// C++ `IUToMils()`.
    pub const fn iu_to_mils(&self, iu: i32) -> i32 {
        let mils = iu as f64 / self.iu_per_mils;
        (if mils < 0.0 { mils - 0.5 } else { mils + 0.5 }) as i32
    }

    /// C++ `IUToNm()`.
    ///
    /// NOTE(kicad parity): the C++ multiplies by
    /// `static_cast<int64_t>( 1000000.0 / IU_PER_MM )`, i.e. the *truncated
    /// integer* nm-per-IU factor — for scales finer than 1 IU/nm this
    /// truncates (e.g. a hypothetical 1e7 IU/mm scale would give factor 0).
    pub const fn iu_to_nm(&self, iu: i32) -> i64 {
        iu as i64 * ((1_000_000.0 / self.iu_per_mm) as i64)
    }

    /// C++ `NmToIU()`.
    pub const fn nm_to_iu(&self, nm: i64) -> i32 {
        let iu = nm as f64 * self.iu_per_mm / 1_000_000.0;
        (if iu < 0.0 { iu - 0.5 } else { iu + 0.5 }) as i32
    }
}

/// C++ `gerbIUScale`.
pub const GERB_IU_SCALE: EdaIuScale = EdaIuScale::new(GERB_IU_PER_MM);
/// C++ `pcbIUScale`.
pub const PCB_IU_SCALE: EdaIuScale = EdaIuScale::new(PCB_IU_PER_MM);
/// C++ `drawSheetIUScale`.
pub const DRAW_SHEET_IU_SCALE: EdaIuScale = EdaIuScale::new(PL_IU_PER_MM);
/// C++ `schIUScale`.
pub const SCH_IU_SCALE: EdaIuScale = EdaIuScale::new(SCH_IU_PER_MM);
/// C++ `unityScale`.
pub const UNITY_SCALE: EdaIuScale = EdaIuScale::new(1.0);

/// Allowed error to approximate an arc by segments, in millimeters.
pub const ARC_LOW_DEF_MM: f64 = 0.02;
pub const ARC_HIGH_DEF_MM: f64 = 0.005;

/// Allowed error to approximate an arc by segments, in Pcbnew IU.
pub const ARC_LOW_DEF: i32 = PCB_IU_SCALE.mm_to_iu(ARC_LOW_DEF_MM);
pub const ARC_HIGH_DEF: i32 = PCB_IU_SCALE.mm_to_iu(ARC_HIGH_DEF_MM);

#[cfg(test)]
mod tests {
    // No dedicated C++ QA suite exists for base_units.h; these check the
    // documented constant values and round/truncate semantics.
    use super::*;

    #[test]
    fn scale_constants() {
        assert_eq!(PCB_IU_SCALE.iu_per_mm, 1e6);
        assert_eq!(SCH_IU_SCALE.iu_per_mm, 1e4);
        assert_eq!(GERB_IU_SCALE.iu_per_mm, 1e5);
        assert_eq!(DRAW_SHEET_IU_SCALE.iu_per_mm, 1e3);
        assert_eq!(UNITY_SCALE.iu_per_mm, 1.0);

        assert_eq!(PCB_IU_SCALE.iu_per_mils, 1e6 * 0.0254); // 25400 IU per mil
        assert_eq!(SCH_IU_SCALE.iu_per_mils, 1e4 * 0.0254); // 254 IU per mil
        assert_eq!(PCB_IU_SCALE.mm_per_iu, 1e-6);

        assert_eq!(ARC_LOW_DEF, 20000);
        assert_eq!(ARC_HIGH_DEF, 5000);
    }

    #[test]
    fn mm_to_iu_rounds_half_away_from_zero() {
        assert_eq!(PCB_IU_SCALE.mm_to_iu(1.0), 1_000_000);
        assert_eq!(PCB_IU_SCALE.mm_to_iu(-1.0), -1_000_000);
        assert_eq!(PCB_IU_SCALE.mm_to_iu(0.000_000_5), 1);
        assert_eq!(PCB_IU_SCALE.mm_to_iu(-0.000_000_5), -1);
        assert_eq!(PCB_IU_SCALE.mm_to_iu(0.000_000_4), 0);
        assert_eq!(PCB_IU_SCALE.mm_to_iu(0.0), 0);
    }

    #[test]
    fn mils_round_trip() {
        // 1 mil = 0.0254 mm = 25400 nm in pcbnew IU
        assert_eq!(PCB_IU_SCALE.mils_to_iu(1), 25400);
        assert_eq!(PCB_IU_SCALE.mils_to_iu(-1), -25400);
        assert_eq!(PCB_IU_SCALE.iu_to_mils(25400), 1);
        assert_eq!(PCB_IU_SCALE.iu_to_mils(-25400), -1);

        // eeschema: 1 mil = 254 IU
        assert_eq!(SCH_IU_SCALE.mils_to_iu(50), 12700);
        assert_eq!(SCH_IU_SCALE.iu_to_mils(12700), 50);
    }

    #[test]
    fn nm_conversions() {
        assert_eq!(PCB_IU_SCALE.iu_to_nm(123), 123); // pcbnew IU is the nm
        assert_eq!(PCB_IU_SCALE.nm_to_iu(123), 123);
        assert_eq!(GERB_IU_SCALE.iu_to_nm(1), 10); // gerbview IU is 10 nm
        assert_eq!(GERB_IU_SCALE.nm_to_iu(10), 1);
        assert_eq!(GERB_IU_SCALE.nm_to_iu(15), 2); // 1.5 rounds away from zero
        assert_eq!(GERB_IU_SCALE.nm_to_iu(-15), -2);
        assert_eq!(SCH_IU_SCALE.iu_to_nm(1), 100);
    }

    #[test]
    fn iu_to_mm_is_exact_division() {
        assert_eq!(PCB_IU_SCALE.iu_to_mm(1_000_000), 1.0);
        assert_eq!(PCB_IU_SCALE.iu_to_mm(-500_000), -0.5);
    }
}
