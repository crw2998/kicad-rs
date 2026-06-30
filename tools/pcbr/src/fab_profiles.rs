//! `FabProfile` — a pcbr-local *preset* of board fabrication minimums.
//!
//! KiCad has no "fab profile" / manufacturer-preset type: its design-rule story
//! is the numeric constraint members of `BOARD_DESIGN_SETTINGS`
//! (`board_design_settings.h`: `m_MinClearance`, `m_TrackMinWidth`,
//! `m_ViasMinAnnularWidth`, `m_ViasMinSize`, `m_MinThroughDrill`, …), which the
//! port mirrors field-for-field in `BoardDesignSettings`. So a `FabProfile` is
//! NOT a parallel constraint system — it is purely a named bundle of values that
//! pcbr writes into the ported `BoardDesignSettings` (pcbr playing the role the
//! Board Setup dialog plays in the GUI). The port stays the single source of
//! constraint truth.
//!
//! Used by `drc --fab`, `status --fab`, `score --fab` (overwrite a *clone* of
//! the board's mins before DRC) and `init --fab` (seed a new board fab-legal).

use crate::load::die;
use crate::route::mm_to_iu;

/// A named set of fabrication minimums, all in internal units (IU; 1 mm =
/// 1_000_000 IU). Each field maps 1:1 onto a `BoardDesignSettings` member:
/// `track_min_width` → `track_min_width`, `clearance_min` → `min_clearance`,
/// `annular_min` → `vias_min_annular_width`, `hole_min` → `min_through_drill`,
/// `via_min` → `vias_min_size`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FabProfile {
    /// Minimum copper track width (`m_TrackMinWidth`).
    pub track_min_width: i32,
    /// Minimum copper-to-copper clearance / spacing (`m_MinClearance`).
    pub clearance_min: i32,
    /// Minimum via annular ring width (`m_ViasMinAnnularWidth`).
    pub annular_min: i32,
    /// Minimum drill / through-hole diameter (`m_MinThroughDrill`).
    pub hole_min: i32,
    /// Minimum (non-micro) via diameter (`m_ViasMinSize`).
    pub via_min: i32,
    /// The profile's recommended *operational* (default) via diameter — the via
    /// `init --fab` seeds as the board's "current via size" so every
    /// `route`/`via`/stitch lays a fab-legal via by construction. This is NOT a
    /// minimum: it is the value `GetCurrentViaSize()` returns in KiCad (sourced
    /// from the project's via list / default net class), chosen comfortably above
    /// the `via_min`/`annular_min`/`hole_min` floors so the ring is never starved.
    pub via_size: i32,
    /// The operational via drill seeded alongside `via_size` (KiCad
    /// `GetCurrentViaDrill()`).
    pub via_drill: i32,
}

impl FabProfile {
    /// JLCPCB 1 oz starting values (illustrative — confirm against the fab's
    /// current capability sheet before relying on them): trace/space 0.127 mm,
    /// drill 0.2 mm, annular ring 0.13 mm, via 0.45 mm. These are *stricter*
    /// than the board defaults on clearance (0.127 vs 0) and via/drill, which is
    /// the whole point of gating DRC against them.
    pub(crate) fn jlcpcb() -> FabProfile {
        FabProfile {
            track_min_width: mm_to_iu(0.127),
            clearance_min: mm_to_iu(0.127),
            annular_min: mm_to_iu(0.13),
            hole_min: mm_to_iu(0.2),
            via_min: mm_to_iu(0.45),
            // 0.6/0.3 — JLCPCB's standard via: 0.15 mm annular ring (> 0.13 min),
            // 0.6 mm pad (> 0.45 min), 0.3 mm drill (> 0.2 min). This is the via
            // the rvE route hand-edited every 0.5 mm via UP to; seeding it makes
            // that `sed` treadmill unnecessary.
            via_size: mm_to_iu(0.6),
            via_drill: mm_to_iu(0.3),
        }
    }

    /// The current board defaults (the KiCad `BOARD_DESIGN_SETTINGS` ctor
    /// values): track 0.2 mm, clearance 0 mm, annular 0.1 mm, drill 0.3 mm, via
    /// 0.5 mm. Applying `standard` is a no-op on a fresh board — it exists so
    /// `--fab standard` is an explicit "use board defaults" choice and so the
    /// preset table is closed.
    pub(crate) fn standard() -> FabProfile {
        FabProfile {
            track_min_width: mm_to_iu(0.2),
            clearance_min: mm_to_iu(0.0),
            // (0.5 - 0.3) / 2 = 0.1 mm — the derived default annular ring.
            annular_min: mm_to_iu(0.1),
            hole_min: mm_to_iu(0.3),
            via_min: mm_to_iu(0.5),
            // The KiCad board-default via (0.5/0.3) — so `--fab standard` keeps the
            // operational via exactly at the board default (a true no-op).
            via_size: mm_to_iu(0.5),
            via_drill: mm_to_iu(0.3),
        }
    }

    /// Resolve a profile by name (the `--fab` value). Dies on an unknown name so
    /// a typo fails loud rather than silently routing against board defaults.
    pub(crate) fn from_name(name: &str) -> FabProfile {
        match name {
            "jlcpcb" => FabProfile::jlcpcb(),
            "standard" => FabProfile::standard(),
            other => die(&format!(
                "unknown --fab profile '{other}' (known: jlcpcb, standard)"
            )),
        }
    }

    /// Overwrite the five fab minimums on `bds` from this profile. Only these
    /// five members are touched; everything else on `BoardDesignSettings` is
    /// left as-is.
    pub(crate) fn apply_to(&self, bds: &mut kicad_pcb::board_design_settings::BoardDesignSettings) {
        bds.track_min_width = self.track_min_width;
        bds.min_clearance = self.clearance_min;
        bds.vias_min_annular_width = self.annular_min;
        bds.min_through_drill = self.hole_min;
        bds.vias_min_size = self.via_min;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jlcpcb_values_in_iu() {
        let p = FabProfile::jlcpcb();
        assert_eq!(p.track_min_width, 127_000);
        assert_eq!(p.clearance_min, 127_000);
        assert_eq!(p.annular_min, 130_000);
        assert_eq!(p.hole_min, 200_000);
        assert_eq!(p.via_min, 450_000);
        // Operational via 0.6/0.3 — fab-legal on all three floors simultaneously.
        assert_eq!(p.via_size, 600_000);
        assert_eq!(p.via_drill, 300_000);
        assert!(p.via_size >= p.via_min, "operational via >= via_min");
        assert!(p.via_drill >= p.hole_min, "operational drill >= hole_min");
        assert!(
            (p.via_size - p.via_drill) / 2 >= p.annular_min,
            "operational via annular ring >= annular_min"
        );
    }

    #[test]
    fn standard_matches_board_defaults() {
        // `standard` must equal a fresh board's design-settings mins, so
        // `--fab standard` is a true no-op.
        let bds = kicad_pcb::board_design_settings::BoardDesignSettings::default();
        let p = FabProfile::standard();
        assert_eq!(p.track_min_width, bds.track_min_width);
        assert_eq!(p.clearance_min, bds.min_clearance);
        assert_eq!(p.annular_min, bds.vias_min_annular_width);
        assert_eq!(p.hole_min, bds.min_through_drill);
        assert_eq!(p.via_min, bds.vias_min_size);
    }

    #[test]
    fn from_name_known_and_unknown() {
        assert_eq!(FabProfile::from_name("jlcpcb"), FabProfile::jlcpcb());
        assert_eq!(FabProfile::from_name("standard"), FabProfile::standard());
        // (unknown name dies via process::exit; not exercised here.)
    }

    #[test]
    fn apply_to_sets_only_the_five_mins() {
        let mut bds = kicad_pcb::board_design_settings::BoardDesignSettings::default();
        let before_conn = bds.min_conn;
        FabProfile::jlcpcb().apply_to(&mut bds);
        assert_eq!(bds.track_min_width, 127_000);
        assert_eq!(bds.min_clearance, 127_000);
        assert_eq!(bds.vias_min_annular_width, 130_000);
        assert_eq!(bds.min_through_drill, 200_000);
        assert_eq!(bds.vias_min_size, 450_000);
        // An untouched member stays put.
        assert_eq!(bds.min_conn, before_conn);
    }
}
