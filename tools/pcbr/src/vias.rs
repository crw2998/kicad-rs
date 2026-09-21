//! `pcbr edit-vias` — a headless port of KiCad's **Global Edit Tracks & Vias**
//! dialog (`pcbnew/dialogs/dialog_global_edit_tracks_and_vias.cpp`), restricted
//! to the via half (the demonstrated pain; track-width global edit is the same
//! dialog's other half and can follow if needed).
//!
//! The dialog batch-sets the filtered tracks/vias to EITHER their net-class
//! values (`SetTrackSegmentWidth(item, undo, /*useNetclass=*/true)`) OR a chosen
//! predefined size, filtered by net / layer / selection, and undo-able. This
//! command mirrors that:
//!
//! * `--to-netclass` → each matching via takes its net's class via (the durable
//!   fab seed, via [`crate::route::resolve_via_size`]); equivalent to the dialog's
//!   "Set to net class values" branch.
//! * `--via-size D [--via-drill d]` → set to a specified size (the "Set to
//!   specified values" branch); an omitted drill keeps each via's existing drill
//!   (KiCad's `SetTrackSegmentWidth` leaves the drill when the new one is unset).
//!
//! Filters mirror `visitItem`: `--net NAME` (net-code match) and `--layer L`
//! (the via's top layer, `PCB_VIA::GetLayer() == Padstack().Drill().start`). The
//! pcbr-only `--undersized` filter matches only vias whose annular ring is below
//! the active fab/design-rule minimum — the safe, targeted replacement for the
//! blind `sed` that bumped every via.
//!
//! Like every pcbr write it snapshots+mints a state tag (undo-able), and reports
//! `{changed, by_size}` in `--json`.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_track::PcbVia;
use kicad_pcb::PcbLayerId;

use crate::fab_profiles::FabProfile;
use crate::load::{die, iu_mm, load};
use crate::netindex::NetIndex;
use crate::route::{mm_to_iu, resolve_via_size, write_board};
use crate::state_tag;

/// The `edit-vias` CLI parameters, bundled to avoid a long positional list.
pub struct EditViasCmd<'a> {
    pub board_path: &'a str,
    /// `--to-netclass`: set each via to its net-class via (vs `--via-size`).
    pub to_netclass: bool,
    /// `--via-size D` (mm): set each via to this diameter.
    pub via_size_mm: Option<f64>,
    /// `--via-drill d` (mm): the drill to set alongside `--via-size` (else keep).
    pub via_drill_mm: Option<f64>,
    /// `--net NAME|CODE`: only vias on this net.
    pub net: Option<&'a str>,
    /// `--layer L`: only vias whose top layer is L.
    pub layer: Option<&'a str>,
    /// `--undersized`: only vias whose annular ring is below the active minimum.
    pub undersized: bool,
    /// `--fab PROFILE`: the fab whose `annular_min` defines "undersized" (else the
    /// board's own `vias_min_annular_width`).
    pub fab: Option<&'a str>,
    pub out: Option<&'a str>,
    pub as_json: bool,
}

/// A via's annular ring width (IU): `(diameter - drill) / 2`, mirroring the DRC
/// annular-width provider (`drc_test_provider_annular_width.cpp`: `ptA` at
/// `drill/2`, `ptB` at `width/2`). The drill falls back to the board-current via
/// drill when the via leaves it to the net class (`GetDrillValue()` unset).
fn via_annular(via: &PcbVia, fallback_drill: i32) -> i32 {
    let diameter = via.width(PcbLayerId::FCu);
    let drill = via.drill_value().unwrap_or(fallback_drill);
    (diameter - drill) / 2
}

/// A via with no copper ring at all — diameter ≤ 0, an undefined drill, or a
/// diameter ≤ its drill (notes.md E1/E2). It is unmanufacturable (a bare hole or
/// nothing), and because its copper has zero (or negative) extent it collides
/// with NOTHING, so clearance/short/hole-clearance checks and `conflicts` are
/// blind to whatever it sits on. This is stricter than, and independent of, the
/// DRC `via_diameter`/`annular_width` minimums (which a project can set to 0, and
/// which `drc --quick` skips).
#[derive(Debug, Clone)]
pub(crate) struct DegenerateVia {
    pub x_mm: f64,
    pub y_mm: f64,
    pub net: String,
    /// Smallest padstack copper diameter across the via's shape layers (mm).
    pub diameter_mm: f64,
    /// The via's own drill (mm); `None` when undefined (≤ 0).
    pub drill_mm: Option<f64>,
}

impl DegenerateVia {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "x": self.x_mm, "y": self.y_mm, "net": self.net,
            "diameter_mm": self.diameter_mm, "drill_mm": self.drill_mm,
        })
    }

    pub(crate) fn describe(&self) -> String {
        let drill = self.drill_mm.map(|d| format!("{d:.3}")).unwrap_or_else(|| "undefined".into());
        format!(
            "({:.3}, {:.3}) net={} size={:.3} drill={}",
            self.x_mm, self.y_mm, self.net, self.diameter_mm, drill
        )
    }
}

/// Every via on the board with no annular ring (see [`DegenerateVia`]). A
/// linear scan of `board.tracks` — cheap enough to run on every write.
pub(crate) fn degenerate_vias(board: &Board) -> Vec<DegenerateVia> {
    let mut out = Vec::new();
    for t in &board.tracks {
        let TrackItem::Via(via) = t else { continue };
        let diameter = via
            .padstack
            .unique_layers()
            .into_iter()
            .map(|l| via.padstack.size(l).x)
            .min()
            .unwrap_or(0)
            .min(via.width(PcbLayerId::FCu));
        let drill = via.drill_value();
        let bad = diameter <= 0 || drill.map(|d| diameter <= d).unwrap_or(true);
        if !bad {
            continue;
        }
        let code = via.track.connected.net_code;
        let net = board
            .net_info
            .iter()
            .find(|n| n.net_code == code)
            .map(|n| n.net_name.clone())
            .unwrap_or_default();
        out.push(DegenerateVia {
            x_mm: iu_mm(via.track.start.x),
            y_mm: iu_mm(via.track.start.y),
            net,
            diameter_mm: iu_mm(diameter.max(0)),
            drill_mm: drill.map(iu_mm),
        });
    }
    out
}

/// Why a degenerate via matters beyond its own DRC line (notes.md E2).
pub(crate) const DEGENERATE_MASKING_NOTE: &str =
    "vias with no annular ring (size 0 / diameter <= drill) have no copper extent, so clearance, \
     short and hole-clearance checks cannot see what they overlap: DRC and conflict counts may be \
     HIDING real violations around them. Repair with `edit-vias --to-netclass --undersized`, then \
     `fill` and re-run `drc`.";

/// Print the text-mode WARNING block for degenerate vias (no-op when none).
pub(crate) fn print_degenerate_warning(bad: &[DegenerateVia]) {
    if bad.is_empty() {
        return;
    }
    println!("  WARNING: {} degenerate via(s) — {}", bad.len(), DEGENERATE_MASKING_NOTE);
    for d in bad.iter().take(8) {
        println!("    via {}", d.describe());
    }
    if bad.len() > 8 {
        println!("    … {} more", bad.len() - 8);
    }
}

/// The defence-in-depth write guard (notes.md E1): refuse to persist a board
/// holding a [`DegenerateVia`]. Called by `route::write_board`, the single
/// funnel every pcbr board write goes through, so no command — whatever path
/// produced the via — can put a zero-size via on disk. Refusing (exit 2, nothing
/// written) beats writing scrap; the message names each via and the repair.
///
/// Because this is the one hook every board write passes through, it also runs
/// R3-23's write guard ([`state_tag::guard_write`]): take the board's write
/// lock and refuse a STALE write (the file changed on disk since this process
/// loaded it). That runs after the via check, so a refused write never takes
/// the lock for nothing, and before `write_board` touches the file.
pub(crate) fn refuse_degenerate_vias(board: &Board, path: &str) {
    refuse_degenerate_vias_only(board, path);
    state_tag::guard_write(path, &kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string(board));
}

/// The degenerate-via half of [`refuse_degenerate_vias`].
fn refuse_degenerate_vias_only(board: &Board, path: &str) {
    let bad = degenerate_vias(board);
    if bad.is_empty() {
        return;
    }
    let shown: Vec<String> = bad.iter().take(8).map(DegenerateVia::describe).collect();
    let more = if bad.len() > shown.len() {
        format!("; … {} more", bad.len() - shown.len())
    } else {
        String::new()
    };
    die(&format!(
        "refusing to write {path}: {} via(s) with no annular ring (diameter <= drill, e.g. size 0) — \
         unmanufacturable, and invisible to clearance checks: {}{more}. Nothing was written. \
         Repair with `pcbr edit-vias --board B --to-netclass --undersized` (or `pcbr via --board B \
         --at X,Y --remove`), then `fill` + `drc`.",
        bad.len(),
        shown.join("; ")
    ));
}

// ---------------------------------------------------------------------------
// `via` placement guard (R3-05)
// ---------------------------------------------------------------------------
//
// The `via` command's conflict guard (`route::place_via`, `ConflictDelta`) only
// counts inter-net COPPER collisions. Three field agents were bitten by what it
// does not see: a via inside a footprint's keepout rule area (`drc` then said
// `items_not_allowed`), a via whose annular ring (0.125 mm) was under the
// project's `min_via_annular_width` (0.13 mm), and a GND via dropped into the
// middle of a VBUS power pour. This guard runs BEFORE `place_via` and closes
// those gaps.
//
// Rules are not re-implemented here: the candidate via is put on a probe board
// and the REAL DRC (`metrics::run_drc_with_project`, the engine `drc` runs, with
// the same sibling `.kicad_pro` rules and optional `--fab` profile) is asked
// which rule violations name that via. So the guard and `drc` cannot disagree.

/// The DRC rule types the placement guard enforces for the new via. These are
/// the via's own design-rule checks (keepout/rule areas, annular ring, via
/// diameter, drill size); copper collisions stay with the conflict guard.
const VIA_RULE_KEYS: &[&str] = &[
    "items_not_allowed",
    "annular_width",
    "via_diameter",
    "drill_out_of_range",
];

/// One other-net copper pour a candidate via would cut.
#[derive(Debug, Clone)]
pub(crate) struct PourCut {
    pub net: String,
    pub layers: Vec<String>,
    /// The hole the refill will clear around the via: diameter + 2 x the pour's
    /// clearance (mm).
    pub keepout_mm: f64,
}

/// The `via` placement-guard parameters.
pub struct ViaGuardCmd<'a> {
    pub board_path: &'a str,
    pub x: f64,
    pub y: f64,
    pub net: &'a str,
    pub via_size_mm: Option<f64>,
    pub via_drill_mm: Option<f64>,
    /// `--fab PROFILE`: also gate the via's annular/diameter/drill against a fab
    /// profile, exactly as `drc --fab PROFILE` would.
    pub fab: Option<&'a str>,
    /// `--allow-conflicts`: place anyway (the rule refusal becomes a warning).
    pub allow: bool,
    pub as_json: bool,
}

/// DRC rule violations (of [`VIA_RULE_KEYS`]) that the via `via` would cause,
/// by running the real DRC on a probe board: the board's footprints (their
/// pads and footprint keepouts) and rule areas, with the candidate via as the
/// ONLY track item and no copper pours (neither can change a via's own rule
/// checks, and leaving them out keeps the run small). A violation counts only
/// if it names the candidate via (by uuid), so pre-existing board errors never
/// block a placement.
pub(crate) fn via_rule_violations(
    board: &Board,
    project: Option<&Value>,
    fab: Option<&str>,
    via: &PcbVia,
) -> Vec<kicad_drc::ResolvedViolation> {
    let uuid = via.track.item.uuid.to_string();
    let mut probe = board.clone();
    probe.tracks = vec![TrackItem::Via(Box::new(via.clone()))];
    probe.zones.retain(|z| z.is_rule_area);
    crate::metrics::run_drc_with_project(&probe, fab, project, false)
        .into_iter()
        .filter(|v| VIA_RULE_KEYS.contains(&v.item.settings_key()))
        .filter(|v| v.affected.iter().any(|a| a.uuid == uuid) || v.item.ids.contains(&uuid))
        .collect()
}

/// The copper pours of OTHER nets that a via at `at` with `diameter` would cut
/// on any copper layer it spans (a through via spans them all): the via's own
/// copper overlaps the pour's outline. A same-net pour is stitching and is
/// never reported.
pub(crate) fn pour_cuts(board: &Board, net_code: i32, at: Vector2I, diameter: i32) -> Vec<PourCut> {
    let net_name = |code: i32| {
        board
            .net_info
            .iter()
            .find(|n| n.net_code == code)
            .map(|n| n.net_name.clone())
            .unwrap_or_else(|| format!("<net {code}>"))
    };
    let mut out = Vec::new();
    for z in &board.zones {
        if z.is_rule_area || !z.is_on_copper_layer() {
            continue;
        }
        let zcode = z.connected.net_code;
        if zcode == net_code {
            continue;
        }
        if !z.poly.collide_point(at, diameter / 2, None, None) {
            continue;
        }
        let layers: Vec<String> =
            (z.layer_set & Lset::all_cu()).iter().map(Lset::name).collect();
        out.push(PourCut {
            net: if zcode <= 0 { "<no net>".into() } else { net_name(zcode) },
            layers,
            keepout_mm: iu_mm(diameter + 2 * z.zone_clearance.max(0)),
        });
    }
    out
}

/// R3-05 — the `via` placement guard. Runs before `route::place_via` (which
/// keeps its copper-conflict guard). Returns normally when placement may
/// proceed; otherwise prints a refusal (`placed:false`, `status:
/// "refused_rules"`, the violations) and exits 1 with nothing written.
///
/// * A via that breaks one of its OWN design rules (inside a keepout / rule
///   area, annular ring / diameter / drill below the project or `--fab`
///   minimum) is REFUSED — `drc` would report it as an error, and the agent's
///   next `drc` is the wrong place to find out. `--allow-conflicts` places it
///   anyway, with a warning.
/// * A via inside ANOTHER net's copper pour is a WARNING, not a refusal: it is
///   routine (every signal via on a board with a ground plane cuts that plane)
///   and the refill clears around it, so refusing would block the common case.
///   But it can matter (a stitch via punching a narrow power trunk), so the
///   warning names the pour's net, layers and the keep-out diameter. A via in a
///   SAME-net pour is stitching and says nothing.
pub fn via_placement_guard(cmd: &ViaGuardCmd) {
    let board = load(cmd.board_path);
    // Resolve the net as `place_via` does (a NAME, else a numeric code); if it
    // does not resolve, leave the error to `place_via`'s own message.
    let Some(code) = board
        .net_info
        .net_by_name(cmd.net)
        .map(|n| n.net_code)
        .or_else(|| cmd.net.parse::<i32>().ok())
    else {
        return;
    };
    let project = crate::netclass::load_sibling_project(cmd.board_path);
    let (diameter, drill) = resolve_via_size(
        &board,
        project.as_ref(),
        code,
        cmd.via_size_mm.map(mm_to_iu),
        cmd.via_drill_mm.map(mm_to_iu),
    );
    let via = crate::route::through_via(code, cmd.x, cmd.y, diameter, drill);
    let (x, y) = (cmd.x, cmd.y);

    let cuts = pour_cuts(&board, code, via.track.start, diameter);
    for c in &cuts {
        eprintln!(
            "via: WARNING pour-cut: a via on net '{}' at ({x:.3}, {y:.3}) lies inside net '{}''s \
             copper pour on {} — the refill will clear a {:.3} mm hole in that pour around it. \
             Fine for a plane; NOT fine for a narrow power trunk. `pcbr locate --at {x:.3},{y:.3}` \
             shows the pour.",
            cmd.net,
            c.net,
            c.layers.join(","),
            c.keepout_mm
        );
    }

    let violations = via_rule_violations(&board, project.as_ref(), cmd.fab, &via);
    if violations.is_empty() {
        return;
    }
    let lines: Vec<String> = violations
        .iter()
        .map(|v| format!("{} ({})", v.item.settings_key(), v.item.error_message()))
        .collect();
    let rules_src = match cmd.fab {
        Some(f) => format!("the '{f}' fab profile"),
        None if project.is_some() => "the board + sibling .kicad_pro rules".to_string(),
        None => "the board's design rules".to_string(),
    };
    if cmd.allow {
        eprintln!(
            "via: WARNING --allow-conflicts: placing a via that `drc` will report: {}",
            lines.join("; ")
        );
        return;
    }
    let reason = format!(
        "a via on net '{}' at ({x:.3}, {y:.3}) (size {:.3} / drill {:.3} mm) breaks {} of its own \
         design rules under {rules_src}: {}; NOT placed. Move it out of the keepout / rule area, \
         or give a legal --via-size/--via-drill (annular ring = (size - drill) / 2), or pass \
         --allow-conflicts to place it anyway. To find a coordinate that WILL take a via instead \
         of guessing the next one, ask: `pcbr locate --board {} --region {:.3},{:.3},{:.3},{:.3} \
         --grid 0.25 --net {}` maps the region cell by cell ('.' = a via of this net's class fits \
         here, K = keepout, # = other-net clearance, h = hole, E = board edge) using this same DRC \
         engine, and lists the free points nearest the centre. [R4-06]",
        cmd.net,
        iu_mm(diameter),
        iu_mm(drill),
        violations.len(),
        lines.join("; "),
        cmd.board_path,
        x - 2.0,
        y - 2.0,
        x + 2.0,
        y + 2.0,
        cmd.net,
    );
    if cmd.as_json {
        let arr: Vec<Value> = violations
            .iter()
            .map(|v| json!({ "type": v.item.settings_key(), "message": v.item.error_message() }))
            .collect();
        let pours: Vec<Value> = cuts
            .iter()
            .map(|c| json!({ "net": c.net, "layers": c.layers, "keepout_mm": c.keepout_mm }))
            .collect();
        let doc = json!({
            "placed": false,
            "status": "refused_rules",
            "reason": reason,
            "violations": arr,
            "pour_cuts": pours,
            "net": cmd.net, "code": code, "at": [x, y],
            "diameter_mm": iu_mm(diameter), "drill_mm": iu_mm(drill),
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("via: REFUSED_RULES — {reason}");
    }
    std::process::exit(1);
}

/// Set a via's diameter (and optionally drill) in place, the way `place_via` /
/// `finalize_added_vias` stamp a via: both `track.width` and the padstack copper
/// shape carry the diameter; the drill is set only when `new_drill` is `Some`.
/// Returns `true` if anything actually changed (KiCad only records an undo when
/// the width or drill differs).
fn set_via_size(via: &mut PcbVia, new_diameter: i32, new_drill: Option<i32>) -> bool {
    let old_diameter = via.width(PcbLayerId::FCu);
    let old_drill = via.drill_value();
    let drill_changes = matches!(new_drill, Some(d) if Some(d) != old_drill);
    if old_diameter == new_diameter && !drill_changes {
        return false;
    }
    via.track.width = new_diameter;
    via.padstack.copper_layer_mut(PcbLayerId::FCu).shape.size =
        Vector2I::new(new_diameter, new_diameter);
    if let Some(d) = new_drill {
        via.padstack.drill.size = Vector2I::new(d, d);
    }
    true
}

pub fn edit_vias(cmd: EditViasCmd) {
    // Exactly one target action must be chosen (the dialog's two radio branches);
    // neither is an error (must choose), per §6.
    if cmd.to_netclass == cmd.via_size_mm.is_some() {
        die("edit-vias: choose exactly one of --to-netclass or --via-size D");
    }

    let mut board = load(cmd.board_path);
    let project = crate::netclass::load_sibling_project(cmd.board_path);

    // Net filter → code (NetIndex resolves a NAME or numeric code).
    let net_code = cmd.net.map(|n| NetIndex::build(&board).resolve(n));

    // Layer filter → PcbLayerId (the via's top/start layer must equal it).
    let layer_filter = cmd.layer.map(|l| {
        Lset::name_to_layer(l)
            .filter(|ly| ly.is_copper())
            .unwrap_or_else(|| die(&format!("edit-vias: --layer '{l}' is not a copper layer")))
    });

    // The "undersized" minimum: the fab profile's annular_min if `--fab`, else the
    // board's own design-rule minimum — including a `.kicad_pro` rules value
    // (where `init --fab` / `rules --fab` persist it), exactly as DRC reads it.
    let annular_min = match cmd.fab {
        Some(name) => FabProfile::from_name(name).annular_min,
        None => {
            crate::fab_profiles::effective_board_settings(&board, project.as_ref()).vias_min_annular_width
        }
    };

    let action = if cmd.to_netclass {
        EditAction::ToNetclass
    } else {
        EditAction::Specified {
            diameter: mm_to_iu(cmd.via_size_mm.unwrap()),
            drill: cmd.via_drill_mm.map(mm_to_iu),
        }
    };
    let filter = EditFilter {
        net_code,
        layer: layer_filter,
        undersized: cmd.undersized,
        annular_min,
    };

    let (changed, by_size) = apply_edit(&mut board, project.as_ref(), &filter, &action);

    persist_and_report(&board, cmd, changed, &by_size);
}

/// The chosen size action (the dialog's two radio branches).
pub(crate) enum EditAction {
    /// "Set to net class values": each via takes its net-class via.
    ToNetclass,
    /// "Set to specified values": a fixed diameter; an omitted drill is kept.
    Specified { diameter: i32, drill: Option<i32> },
}

/// The resolved via filter (mirrors `visitItem`).
pub(crate) struct EditFilter {
    pub net_code: Option<i32>,
    pub layer: Option<PcbLayerId>,
    pub undersized: bool,
    /// The annular minimum that defines "undersized" (fab or board).
    pub annular_min: i32,
}

/// The pure filter+resize core (no I/O), shared by the command and its tests.
/// Returns `(changed, by_size)` where `by_size` maps each resulting via diameter
/// (IU) to the number of vias set to it.
pub(crate) fn apply_edit(
    board: &mut Board,
    project: Option<&Value>,
    filter: &EditFilter,
    action: &EditAction,
) -> (usize, BTreeMap<i64, usize>) {
    // Board-current drill, the fallback for vias that defer the drill to the net
    // class (used by the annular computation).
    let board_drill = {
        let d = board.design_settings.custom_via_size.drill;
        if d > 0 { d } else { mm_to_iu(0.3) }
    };

    // Pass 1 (immutable): pick the matching vias and compute each target size.
    // `--to-netclass` resolves per net code via the shared `resolve_via_size`
    // authority; the result is cached so a board with many same-net stitch vias
    // resolves the class only once. Done before the mutable pass to avoid
    // borrowing `board` mutably and immutably at the same time.
    let mut netclass_cache: BTreeMap<i32, (i32, i32)> = BTreeMap::new();
    let mut targets: Vec<(usize, i32, Option<i32>)> = Vec::new();
    for (i, t) in board.tracks.iter().enumerate() {
        let TrackItem::Via(via) = t else { continue };

        // --- filters (mirror `visitItem`) ---------------------------------
        if let Some(code) = filter.net_code {
            if via.track.connected.net_code != code {
                continue;
            }
        }
        if let Some(want) = filter.layer {
            // PCB_VIA::GetLayer() == Padstack().Drill().start (the via's top layer).
            if via.layer_pair().0 != Some(want) {
                continue;
            }
        }
        if filter.undersized && via_annular(via, board_drill) >= filter.annular_min {
            continue;
        }

        // --- target size (the two action branches) ------------------------
        let (new_diameter, new_drill): (i32, Option<i32>) = match action {
            EditAction::ToNetclass => {
                let code = via.track.connected.net_code;
                let (d, dr) = *netclass_cache
                    .entry(code)
                    .or_insert_with(|| resolve_via_size(board, project, code, None, None));
                (d, Some(dr))
            }
            // Specified size; an omitted --via-drill keeps the via's existing drill.
            EditAction::Specified { diameter, drill } => (*diameter, *drill),
        };
        targets.push((i, new_diameter, new_drill));
    }

    // Pass 2 (mutable): apply. Only vias whose width/drill actually changes count
    // (mirrors `SetTrackSegmentWidth`, which records an undo only on a real diff).
    let mut changed = 0usize;
    let mut by_size: BTreeMap<i64, usize> = BTreeMap::new();
    for (i, new_diameter, new_drill) in targets {
        let TrackItem::Via(via) = &mut board.tracks[i] else { continue };
        if set_via_size(via, new_diameter, new_drill) {
            changed += 1;
            *by_size.entry(new_diameter as i64).or_insert(0) += 1;
        }
    }
    (changed, by_size)
}

fn persist_and_report(
    board: &Board,
    cmd: EditViasCmd,
    changed: usize,
    by_size: &BTreeMap<i64, usize>,
) {
    let dest = cmd.out.unwrap_or(cmd.board_path);
    let in_place = cmd.out.is_none();
    if in_place {
        state_tag::seed_baseline(cmd.board_path);
    }
    write_board(board, dest);
    let minted = in_place
        .then(|| state_tag::mint(cmd.board_path, "edit-vias", &format!("{changed} via(s)")));

    // by_size: resulting diameter (mm) → count.
    let by_size_json: serde_json::Map<String, Value> = by_size
        .iter()
        .map(|(d, n)| (format!("{:.3}", iu_mm(*d as i32)), json!(n)))
        .collect();

    if cmd.as_json {
        let mut doc = json!({
            "changed": changed,
            "by_size": Value::Object(by_size_json),
            "out": dest,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("edit-vias: changed {changed} via(s) -> {dest}");
        for (d, n) in by_size {
            println!("  {:.3} mm x {n}", iu_mm(*d as i32));
        }
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_core::kiid::Kiid;
    use kicad_pcb::netinfo::NetinfoItem;

    fn jlc_annular_min() -> i32 {
        FabProfile::jlcpcb().annular_min // 0.13 mm
    }

    /// A through via on `net_code` with diameter/drill (IU) and top layer `top`.
    fn mk_via(net_code: i32, diameter: i32, drill: i32, top: PcbLayerId) -> TrackItem {
        let mut via = PcbVia::default();
        via.track.connected.net_code = net_code;
        via.track.item.uuid = Kiid::new();
        via.track.width = diameter;
        via.padstack.drill.start = Some(top);
        via.padstack.drill.end = Some(PcbLayerId::BCu);
        via.padstack.drill.size = Vector2I::new(drill, drill);
        via.padstack.copper_layer_mut(PcbLayerId::FCu).shape.size =
            Vector2I::new(diameter, diameter);
        TrackItem::Via(Box::new(via))
    }

    fn via_dims(t: &TrackItem) -> (i32, i32) {
        match t {
            TrackItem::Via(v) => (v.width(PcbLayerId::FCu), v.drill_value().unwrap()),
            _ => panic!("not a via"),
        }
    }

    /// `--undersized --via-size 0.6` fixes exactly the sub-fab (0.5/0.3) vias and
    /// touches NO already-legal via.
    #[test]
    fn undersized_fixes_only_offenders() {
        let mut board = Board::default();
        // Two 0.5/0.3 vias (annular 0.10 < 0.13) and one 0.6/0.3 (annular 0.15).
        board.tracks.push(mk_via(1, 500_000, 300_000, PcbLayerId::FCu));
        board.tracks.push(mk_via(1, 500_000, 300_000, PcbLayerId::FCu));
        board.tracks.push(mk_via(2, 600_000, 300_000, PcbLayerId::FCu));

        let filter = EditFilter {
            net_code: None,
            layer: None,
            undersized: true,
            annular_min: jlc_annular_min(),
        };
        let action = EditAction::Specified {
            diameter: 600_000,
            drill: Some(300_000),
        };
        let (changed, by_size) = apply_edit(&mut board, None, &filter, &action);

        assert_eq!(changed, 2, "only the two 0.5 mm offenders change");
        assert_eq!(by_size.get(&600_000), Some(&2));
        // Every via is now fab-legal (annular >= 0.13), and the already-0.6 one is
        // untouched (still 0.6/0.3).
        for t in &board.tracks {
            let (d, dr) = via_dims(t);
            assert!((d - dr) / 2 >= jlc_annular_min(), "via {d}/{dr} fab-legal");
        }
        assert_eq!(via_dims(&board.tracks[2]), (600_000, 300_000));
    }

    /// Re-running `--undersized` after the fix is a no-op (changed = 0): the safe,
    /// idempotent replacement for the blind `sed`.
    #[test]
    fn undersized_is_idempotent() {
        let mut board = Board::default();
        board.tracks.push(mk_via(1, 500_000, 300_000, PcbLayerId::FCu));
        let filter = EditFilter {
            net_code: None,
            layer: None,
            undersized: true,
            annular_min: jlc_annular_min(),
        };
        let action = EditAction::Specified { diameter: 600_000, drill: Some(300_000) };
        let (c1, _) = apply_edit(&mut board, None, &filter, &action);
        assert_eq!(c1, 1);
        let (c2, _) = apply_edit(&mut board, None, &filter, &action);
        assert_eq!(c2, 0, "no offenders left → no change");
    }

    /// `--net` scopes the edit: only the named net's vias change.
    #[test]
    fn net_filter_scopes_the_edit() {
        let mut board = Board::default();
        board.tracks.push(mk_via(1, 500_000, 300_000, PcbLayerId::FCu)); // GND
        board.tracks.push(mk_via(2, 500_000, 300_000, PcbLayerId::FCu)); // VCC

        let filter = EditFilter {
            net_code: Some(1),
            layer: None,
            undersized: false,
            annular_min: jlc_annular_min(),
        };
        let action = EditAction::Specified { diameter: 600_000, drill: Some(300_000) };
        let (changed, _) = apply_edit(&mut board, None, &filter, &action);

        assert_eq!(changed, 1);
        assert_eq!(via_dims(&board.tracks[0]), (600_000, 300_000), "net 1 resized");
        assert_eq!(via_dims(&board.tracks[1]), (500_000, 300_000), "net 2 untouched");
    }

    /// `--layer` filters by the via's TOP layer (`PCB_VIA::GetLayer()`).
    #[test]
    fn layer_filter_matches_top_layer() {
        let mut board = Board::default();
        board.tracks.push(mk_via(1, 500_000, 300_000, PcbLayerId::FCu));
        board.tracks.push(mk_via(1, 500_000, 300_000, PcbLayerId::FCu));

        // F.Cu matches both through vias (top = F.Cu).
        let mut b1 = board.clone();
        let (c_f, _) = apply_edit(
            &mut b1,
            None,
            &EditFilter { net_code: None, layer: Some(PcbLayerId::FCu), undersized: false, annular_min: jlc_annular_min() },
            &EditAction::Specified { diameter: 600_000, drill: Some(300_000) },
        );
        assert_eq!(c_f, 2);

        // B.Cu matches none (a through via's top layer is F.Cu, not B.Cu).
        let (c_b, _) = apply_edit(
            &mut board,
            None,
            &EditFilter { net_code: None, layer: Some(PcbLayerId::BCu), undersized: false, annular_min: jlc_annular_min() },
            &EditAction::Specified { diameter: 600_000, drill: Some(300_000) },
        );
        assert_eq!(c_b, 0);
    }

    /// `--to-netclass` sets each via to its net-class via size — read from the
    /// sibling project's Default class (the durable fab seed), the same authority
    /// `route` uses.
    #[test]
    fn to_netclass_matches_class_size() {
        let dir = std::env::temp_dir().join(format!("pcbr_editvia_nc_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let board_path = dir.join("b.kicad_pcb");
        std::fs::write(&board_path, "(kicad_pcb)").unwrap();
        // Seed the sibling .kicad_pro Default class via 0.6/0.3 (what init --fab does).
        crate::netclass::seed_default_class_via(board_path.to_str().unwrap(), 0.6, 0.3);
        let project = crate::netclass::load_sibling_project(board_path.to_str().unwrap());
        assert!(project.is_some());

        let mut board = Board::default();
        board.net_info.append_net(NetinfoItem::new("GND", 1));
        board.tracks.push(mk_via(1, 500_000, 300_000, PcbLayerId::FCu));

        let (changed, by_size) = apply_edit(
            &mut board,
            project.as_ref(),
            &EditFilter { net_code: None, layer: None, undersized: false, annular_min: jlc_annular_min() },
            &EditAction::ToNetclass,
        );
        assert_eq!(changed, 1);
        assert_eq!(by_size.get(&600_000), Some(&1));
        assert_eq!(via_dims(&board.tracks[0]), (600_000, 300_000), "via takes the class via");

        std::fs::remove_dir_all(&dir).ok();
    }
}
