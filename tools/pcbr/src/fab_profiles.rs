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
//! the board's mins — and of the project's rules — before DRC), `init --fab`
//! (seed a new board fab-legal, persisting the minimums into the `.kicad_pro`)
//! and `rules --fab` (persist them for an existing board).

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

// ---------------------------------------------------------------------------
// The five minimums as KiCad PROJECT rules (notes.md E3 / E6)
// ---------------------------------------------------------------------------
//
// KiCad persists `BOARD_DESIGN_SETTINGS`' DRC minimums in the PROJECT file, under
// `board.design_settings.rules.*` — the `.kicad_pcb` `(setup)` block does not
// carry them. The port reads them from there
// (`kicad_drc::board_adapter::apply_project_design_settings`, which overlays the
// project values onto the board's settings inside `prepare_drc`), and
// `kicad_settings::project_file` round-trips the subtree. So "stamp the fab's
// minimums onto the board" durably means writing these keys into the sibling
// `.kicad_pro`.

/// One fab minimum: its `.kicad_pro` rules key (the key
/// `apply_project_design_settings` reads), the profile value and the matching
/// `BoardDesignSettings` member.
pub(crate) struct RuleKey {
    pub key: &'static str,
    pub profile: fn(&FabProfile) -> i32,
    pub board: fn(&kicad_pcb::board_design_settings::BoardDesignSettings) -> i32,
}

/// The five minimums a `FabProfile` governs, in `apply_to` order.
pub(crate) const RULE_KEYS: [RuleKey; 5] = [
    RuleKey { key: "min_track_width", profile: |p| p.track_min_width, board: |b| b.track_min_width },
    RuleKey { key: "min_clearance", profile: |p| p.clearance_min, board: |b| b.min_clearance },
    RuleKey {
        key: "min_via_annular_width",
        profile: |p| p.annular_min,
        board: |b| b.vias_min_annular_width,
    },
    RuleKey {
        key: "min_through_hole_diameter",
        profile: |p| p.hole_min,
        board: |b| b.min_through_drill,
    },
    RuleKey { key: "min_via_diameter", profile: |p| p.via_min, board: |b| b.vias_min_size },
];

/// IU → mm. A single division yields the nearest double to the decimal (so
/// 127_000 IU serializes as `0.127`), matching how the adapter reads it back
/// (`(mm * 1e6).round()`).
fn iu_to_mm(iu: i32) -> f64 {
    iu as f64 / 1e6
}

/// The board's OWN effective minimums — the board design settings overlaid with
/// the sibling project's `board.design_settings.rules` exactly as `prepare_drc`
/// does. This is the constraint set plain `drc` gates against.
pub(crate) fn effective_board_settings(
    board: &kicad_pcb::board::Board,
    project: Option<&serde_json::Value>,
) -> kicad_pcb::board_design_settings::BoardDesignSettings {
    let mut bds = board.design_settings.clone();
    if let Some(doc) = project {
        kicad_drc::board_adapter::apply_project_design_settings(&mut bds, doc);
    }
    bds
}

/// A minimum the profile sets LOWER than the board's own (so `--fab` is the more
/// permissive gate for that constraint).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Relaxation {
    pub key: &'static str,
    pub board_mm: f64,
    pub profile_mm: f64,
}

/// Which of the five minimums `profile` RELAXES relative to the board's own
/// effective minimums (notes.md E3). A pure value diff — no second DRC run.
pub(crate) fn relaxations(
    profile: &FabProfile,
    board: &kicad_pcb::board::Board,
    project: Option<&serde_json::Value>,
) -> Vec<Relaxation> {
    let bds = effective_board_settings(board, project);
    RULE_KEYS
        .iter()
        .filter_map(|k| {
            let (b, p) = ((k.board)(&bds), (k.profile)(profile));
            (p < b).then(|| Relaxation { key: k.key, board_mm: iu_to_mm(b), profile_mm: iu_to_mm(p) })
        })
        .collect()
}

/// Set the five `board.design_settings.rules` keys of a project document to the
/// profile's values, creating the path as needed and leaving every other key of
/// the document intact. Returns `(key, previous value, new value)` per key.
pub(crate) fn set_rules_in_doc(
    doc: &mut serde_json::Value,
    profile: &FabProfile,
) -> Vec<(&'static str, Option<f64>, f64)> {
    use serde_json::{json, Map, Value};
    if !doc.is_object() {
        *doc = json!({});
    }
    let mut cur = doc;
    for seg in ["board", "design_settings", "rules"] {
        let obj = cur.as_object_mut().expect("object");
        let next = obj.entry(seg).or_insert_with(|| Value::Object(Map::new()));
        if !next.is_object() {
            *next = Value::Object(Map::new());
        }
        cur = next;
    }
    let rules = cur.as_object_mut().expect("rules object");
    RULE_KEYS
        .iter()
        .map(|k| {
            let new = iu_to_mm((k.profile)(profile));
            let old = rules.get(k.key).and_then(|v| v.as_f64());
            rules.insert(k.key.to_string(), json!(new));
            (k.key, old, new)
        })
        .collect()
}

/// The project document a `--fab` DRC gates against: a CLONE of the sibling
/// project (or a bare document) with the profile's minimums written into its
/// rules. `prepare_drc` applies project rules ON TOP of the board settings, so
/// applying the profile only to the board clone (the old behaviour) was silently
/// overridden for any minimum the project sets — the profile must go in here.
pub(crate) fn project_with_profile(
    project: Option<&serde_json::Value>,
    profile: &FabProfile,
) -> serde_json::Value {
    let mut doc = project.cloned().unwrap_or_else(|| serde_json::json!({}));
    set_rules_in_doc(&mut doc, profile);
    doc
}

/// Persist `profile`'s minimums into the board's sibling `.kicad_pro` rules
/// (creating the project if absent), preserving everything else in the file.
/// Edits the raw JSON (like `netclass::seed_default_class_via`) rather than
/// round-tripping through a typed model, so no unrelated key can be dropped.
pub(crate) fn write_rules_to_project(
    board_path: &str,
    profile: &FabProfile,
) -> Vec<(&'static str, Option<f64>, f64)> {
    let project_path = crate::netclass::project_path_for(board_path);
    let mut doc: serde_json::Value = if project_path.exists() {
        let text = std::fs::read_to_string(&project_path)
            .unwrap_or_else(|e| die(&format!("read {}: {e}", project_path.display())));
        serde_json::from_str(&text)
            .unwrap_or_else(|e| die(&format!("parse {}: {e}", project_path.display())))
    } else {
        serde_json::json!({ "meta": { "version": 3 } })
    };
    let changes = set_rules_in_doc(&mut doc, profile);
    let out = serde_json::to_string_pretty(&doc)
        .unwrap_or_else(|e| die(&format!("serialize {}: {e}", project_path.display())));
    std::fs::write(&project_path, out + "\n")
        .unwrap_or_else(|e| die(&format!("write {}: {e}", project_path.display())));
    changes
}

/// `pcbr rules --board B [--fab PROFILE] [--json]` (notes.md E6).
///
/// Without `--fab`: report the board's effective DRC minimums (the five a fab
/// profile governs) and where each comes from — the sibling `.kicad_pro`'s
/// `board.design_settings.rules` or the built-in board default.
///
/// With `--fab PROFILE`: WRITE the profile's minimums into that project rules
/// block (creating the `.kicad_pro` if absent, preserving every other key), so
/// plain `drc`/`status`/`score`/`conflicts` gate at the fab's values from then on
/// — the durable form of what `drc --fab` applies per run. Reports each
/// constraint's previous and new value and whether the change relaxed it.
/// The board file itself is not touched.
pub(crate) fn rules_cmd(board_path: &str, fab: Option<&str>, as_json: bool) {
    use serde_json::json;
    let board = crate::load::load(board_path);
    let project_path = crate::netclass::project_path_for(board_path);
    let project = crate::netclass::load_sibling_project(board_path);
    let before = effective_board_settings(&board, project.as_ref());
    let in_project = |doc: Option<&serde_json::Value>, key: &str| {
        doc.and_then(|d| d.pointer(&format!("/board/design_settings/rules/{key}")))
            .and_then(|v| v.as_f64())
            .is_some()
    };

    let profile = fab.map(FabProfile::from_name);
    if let Some(p) = &profile {
        write_rules_to_project(board_path, p);
    }
    let after_project = if profile.is_some() {
        crate::netclass::load_sibling_project(board_path)
    } else {
        project.clone()
    };
    let after = effective_board_settings(&board, after_project.as_ref());

    let rows: Vec<serde_json::Value> = RULE_KEYS
        .iter()
        .map(|k| {
            let (old, new) = (iu_to_mm((k.board)(&before)), iu_to_mm((k.board)(&after)));
            let source = if in_project(after_project.as_ref(), k.key) { "project" } else { "board default" };
            let mut row = json!({ "constraint": k.key, "mm": new, "source": source });
            if profile.is_some() {
                row["previous_mm"] = json!(old);
                row["relaxed"] = json!(new < old);
            }
            row
        })
        .collect();

    if as_json {
        let doc = json!({
            "board": board_path,
            "project": project_path.to_string_lossy(),
            "fab": fab,
            "written": profile.is_some(),
            "rules": rows,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        match fab {
            Some(name) => println!(
                "rules: wrote fab profile '{name}' minimums to {} (board.design_settings.rules); plain `drc` now gates at them",
                project_path.display()
            ),
            None => println!("rules: effective DRC minimums for {board_path}"),
        }
        for r in &rows {
            let key = r["constraint"].as_str().unwrap_or("");
            let mm = r["mm"].as_f64().unwrap_or(0.0);
            let src = r["source"].as_str().unwrap_or("");
            match r.get("previous_mm").and_then(|v| v.as_f64()) {
                Some(prev) => {
                    let tag = if r["relaxed"].as_bool() == Some(true) { "  (RELAXED)" } else { "" };
                    println!("  {key:<26} {prev} -> {mm} mm{tag}");
                }
                None => println!("  {key:<26} {mm} mm  [{src}]"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_rules_merges_and_preserves_other_keys() {
        let mut doc = serde_json::json!({
            "meta": {"version": 3},
            "net_settings": {"classes": [{"name": "Default"}]},
            "board": {"design_settings": {"rules": {"min_hole_to_hole": 0.25, "min_track_width": 0.2}}}
        });
        let changes = set_rules_in_doc(&mut doc, &FabProfile::jlcpcb());
        let rules = &doc["board"]["design_settings"]["rules"];
        assert_eq!(rules["min_track_width"], serde_json::json!(0.127));
        assert_eq!(rules["min_through_hole_diameter"], serde_json::json!(0.2));
        assert_eq!(rules["min_hole_to_hole"], serde_json::json!(0.25), "unrelated rule kept");
        assert_eq!(doc["net_settings"]["classes"][0]["name"], "Default", "other subtree kept");
        assert!(changes.contains(&("min_track_width", Some(0.2), 0.127)));
    }

    #[test]
    fn relaxations_diff_board_vs_profile() {
        let board = kicad_pcb::board::Board::default();
        // Board defaults: track 0.2, clearance 0, annular 0.1, drill 0.3, via 0.5.
        let r = relaxations(&FabProfile::jlcpcb(), &board, None);
        let keys: Vec<_> = r.iter().map(|x| x.key).collect();
        assert_eq!(keys, vec!["min_track_width", "min_through_hole_diameter", "min_via_diameter"]);
        assert!(relaxations(&FabProfile::standard(), &board, None).is_empty());
    }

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
