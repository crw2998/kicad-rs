//! `set-zone-connect` — set a pad's LOCAL zone-connection (thermal) override.
//!
//! Faithful port of KiCad's per-pad `ZONE_CONNECTION` property
//! (`PAD::SetLocalZoneConnection`, `pcbnew/pad.h:633`; enum `pcbnew/zones.h:46`),
//! surfaced in the GUI as Pad Properties → "Connection to copper zones" and
//! batch-copied by "Push Pad Properties". The value is serialized on the pad as
//! `(zone_connect N)` with KiCad's exact ordinal mapping:
//!
//! | token         | enum         | N  |
//! |---------------|--------------|----|
//! | `inherited`   | INHERITED    | -1 |
//! | `none`        | NONE         | 0  |
//! | `thermal`     | THERMAL      | 1  |
//! | `solid`       | FULL         | 2  |
//! | `tht-thermal` | THT_THERMAL  | 3  |
//!
//! `inherited` REMOVES the local override (stores the INHERITED sentinel, which
//! the serializer omits — exactly like a pad that was never overridden), so the
//! pad falls back to the footprint / zone default.
//!
//! This command only WRITES the pad's local value; pcbr's DRC already resolves
//! the EFFECTIVE mode (`zone.rs` `eval_zone_connection_for`). The fill is not
//! re-poured here — a `fill` afterwards is required to realise the change.

use kicad_pcb::board::Board;
use kicad_pcb::padstack::ALL_LAYERS;
use kicad_pcb::zones::ZoneConnection;

use serde_json::json;

use crate::load::{die, load, split_ref_pin};
use crate::route::write_board;
use crate::state_tag;

/// Map the `--mode` CLI token → KiCad `ZONE_CONNECTION` (`zones.h:46`).
fn parse_mode(token: &str) -> ZoneConnection {
    match token {
        "inherited" => ZoneConnection::Inherited,
        "none" => ZoneConnection::None,
        "thermal" => ZoneConnection::Thermal,
        "solid" => ZoneConnection::Full,
        "tht-thermal" => ZoneConnection::ThtThermal,
        other => die(&format!(
            "set-zone-connect: --mode {other} unknown \
             (use inherited|none|thermal|solid|tht-thermal)"
        )),
    }
}

/// The CLI token for a resolved `ZONE_CONNECTION` (inverse of [`parse_mode`]),
/// for old→new reporting.
fn mode_token(z: ZoneConnection) -> &'static str {
    match z {
        ZoneConnection::Inherited => "inherited",
        ZoneConnection::None => "none",
        ZoneConnection::Thermal => "thermal",
        ZoneConnection::Full => "solid",
        ZoneConnection::ThtThermal => "tht-thermal",
    }
}

/// A pad's CURRENT local zone-connection (the INHERITED sentinel when unset),
/// mirroring `PAD::GetLocalZoneConnection()` (`value_or(INHERITED)`).
fn current_mode(board: &Board, f: usize, p: usize) -> ZoneConnection {
    board.footprints[f].pads[p]
        .padstack
        .copper_layer(ALL_LAYERS)
        .zone_connection
        .unwrap_or(ZoneConnection::Inherited)
}

/// Minimal `*`-glob match (zero-or-more chars); no `?`. A pattern with no `*` is
/// an exact match, so `U4.2` selects only pad `2` while `U4.*` selects them all.
pub(crate) fn glob_match(pat: &str, text: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some(b'*') => go(&p[1..], t) || (!t.is_empty() && go(p, &t[1..])),
            Some(&c) => !t.is_empty() && c == t[0] && go(&p[1..], &t[1..]),
        }
    }
    go(pat.as_bytes(), text.as_bytes())
}

/// Resolve `--ref` (`FP.pad` single, `FP.*` / bare `FP` glob) → `(f, p)` pad
/// indices, optionally net-filtered. The `FP` and `pad` halves each `*`-glob, so
/// `U4.2`, `U4.*`, `U4`, and `*.1` all work — the "Push Pad Properties" batch
/// form. Reuses `split_ref_pin`'s last-`.` split (consistent with `locate`).
fn resolve_pads(board: &Board, ref_spec: &str, net_filter: Option<i32>) -> Vec<(usize, usize)> {
    // No `.` → a whole-footprint selector (every pad), matching `locate --ref U4`.
    let (fp_pat, pad_pat) = split_ref_pin(ref_spec).unwrap_or((ref_spec, "*"));
    let mut out = Vec::new();
    for (f, fp) in board.footprints.iter().enumerate() {
        if !glob_match(fp_pat, fp.reference()) {
            continue;
        }
        for (p, pad) in fp.pads.iter().enumerate() {
            if !glob_match(pad_pat, &pad.number) {
                continue;
            }
            if let Some(nc) = net_filter {
                if pad.connected.net_code != nc {
                    continue;
                }
            }
            out.push((f, p));
        }
    }
    out
}

/// Why one `--ref` term matched nothing, phrased for the user: which footprint
/// pattern and pad pattern were tried, and what the board actually has there.
fn explain_no_match(board: &Board, term: &str, net_spec: Option<&str>) -> String {
    let (fp_pat, pad_pat) = split_ref_pin(term).unwrap_or((term, "*"));
    let fps: Vec<&kicad_pcb::footprint::Footprint> = board
        .footprints
        .iter()
        .filter(|fp| glob_match(fp_pat, fp.reference()))
        .collect();
    if fps.is_empty() {
        return format!("'{term}': no footprint reference matches '{fp_pat}'");
    }
    let names: Vec<String> = fps.iter().take(4).map(|fp| fp.reference().to_string()).collect();
    let pad_hit = fps
        .iter()
        .any(|fp| fp.pads.iter().any(|pd| glob_match(pad_pat, &pd.number)));
    if !pad_hit {
        let mut nums: Vec<String> = Vec::new();
        for pd in &fps[0].pads {
            if !pd.number.is_empty() && !nums.contains(&pd.number) {
                nums.push(pd.number.clone());
            }
        }
        return format!(
            "'{term}': footprint {} has no pad '{pad_pat}' (its pads: {})",
            names.join(","),
            nums.join(",")
        );
    }
    format!(
        "'{term}': footprint {} pad '{pad_pat}' exists but none is on net {}",
        names.join(","),
        net_spec.unwrap_or("?")
    )
}

/// Resolve a `--ref` value that may be a COMMA LIST of selectors (`C13.2,C12.2`,
/// `U4.*,J1.A1`), the same list form `text --ref` accepts [R3-18]. Each term is
/// resolved by [`resolve_pads`]; the union is returned in first-seen order with
/// duplicates dropped. A term that matches nothing is an error naming THAT term
/// and what was tried — never a silent partial batch.
fn resolve_ref_list(
    board: &Board,
    ref_spec: &str,
    net_filter: Option<i32>,
    net_spec: Option<&str>,
) -> Vec<(usize, usize)> {
    let terms: Vec<&str> = ref_spec.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    if terms.is_empty() {
        die("set-zone-connect: --ref is empty (use FP.pad, FP.*, FP, *.N or a comma list A.1,B.2)");
    }
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut misses: Vec<String> = Vec::new();
    for t in &terms {
        let hits = resolve_pads(board, t, net_filter);
        if hits.is_empty() {
            misses.push(explain_no_match(board, t, net_spec));
        }
        for h in hits {
            if !out.contains(&h) {
                out.push(h);
            }
        }
    }
    if !misses.is_empty() {
        let scope = net_spec.map(|n| format!(" on net {n}")).unwrap_or_default();
        die(&format!(
            "set-zone-connect: --ref {ref_spec} matched no pads{scope} for {} of {} term(s): {}. \
             --ref takes FP.pad (C13.2), FP.* / FP (every pad), *.N, or a comma list of those; \
             nothing was changed",
            misses.len(),
            terms.len(),
            misses.join("; ")
        ));
    }
    out
}

/// One pad's before/after for the report.
struct PadChange {
    refdes: String,
    pin: String,
    net: i32,
    x: f64,
    y: f64,
    old: ZoneConnection,
    new: ZoneConnection,
}

impl PadChange {
    fn changed(&self) -> bool {
        self.old != self.new
    }
}

/// Arguments of `set-zone-connect`.
pub struct SetZoneConnect<'a> {
    pub board_path: &'a str,
    pub ref_spec: &'a str,
    pub mode: &'a str,
    pub net_spec: Option<&'a str>,
    pub out: Option<&'a str>,
    pub dry_run: bool,
    pub as_json: bool,
}

/// `set-zone-connect --board B --ref <FP.pad[,FP.pad..]> --mode M [--net N]
/// [--dry-run] [--out F] [--json]`.
///
/// Reports exactly which pads CHANGED (old -> new) and how many were already at
/// the target [R3-31, R3-38]; `--dry-run` computes the same report without
/// writing the board, so a batch `--ref "*" --mode inherited` shows which
/// deliberate overrides it would revert before it does.
pub fn set_zone_connect(cmd: SetZoneConnect) {
    let SetZoneConnect { board_path, ref_spec, mode, net_spec, out, dry_run, as_json } = cmd;
    let mut board = load(board_path);
    let target = parse_mode(mode);

    // Resolve the optional `--net` scope to a code (name or numeric).
    let net_code = net_spec.map(|n| crate::netindex::NetIndex::build(&board).resolve(n));

    let pads = resolve_ref_list(&board, ref_spec, net_code, net_spec);

    // Apply, recording the old→new mode per pad.
    let mut changes: Vec<PadChange> = Vec::new();
    for &(f, p) in &pads {
        let old = current_mode(&board, f, p);
        let pos = crate::load::pad_pos(&board, f, p);
        changes.push(PadChange {
            refdes: board.footprints[f].reference().to_string(),
            pin: board.footprints[f].pads[p].number.clone(),
            net: board.footprints[f].pads[p].connected.net_code,
            x: crate::load::iu_mm(pos.x),
            y: crate::load::iu_mm(pos.y),
            old,
            new: target,
        });
        // Store the local override. `inherited` keeps the INHERITED sentinel,
        // which the serializer omits — i.e. it removes the `(zone_connect …)`
        // token, falling back to the footprint/zone default (KiCad-faithful).
        board.footprints[f].pads[p]
            .padstack
            .copper_layer_mut(ALL_LAYERS)
            .zone_connection = Some(target);
    }
    let changed = changes.iter().filter(|c| c.changed()).count();
    let unchanged = changes.len() - changed;

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    let mut minted = None;
    if !dry_run {
        if in_place {
            state_tag::seed_baseline(board_path);
        }
        write_board(&board, dest);
        minted = in_place.then(|| {
            state_tag::mint(
                board_path,
                "set-zone-connect",
                &format!("ref={ref_spec} mode={mode} pads={} changed={changed}", pads.len()),
            )
        });
    }

    if as_json {
        let mut doc = json!({
            "ref": ref_spec,
            "mode": mode_token(target),
            "net": net_spec,
            "dry_run": dry_run,
            "count": changes.len(),
            "changed": changed,
            "unchanged": unchanged,
            "pads": changes
                .iter()
                .map(|c| {
                    json!({
                        "ref": format!("{}.{}", c.refdes, c.pin),
                        "net_code": c.net,
                        "x": (c.x * 1000.0).round() / 1000.0,
                        "y": (c.y * 1000.0).round() / 1000.0,
                        "old": mode_token(c.old),
                        "new": mode_token(c.new),
                        "changed": c.changed(),
                    })
                })
                .collect::<Vec<_>>(),
            "fill_required": !dry_run && changed > 0,
            "out": if dry_run { None } else { Some(dest) },
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let verb = if dry_run { "would change" } else { "changed" };
        println!(
            "set-zone-connect{}: {} pad(s) matched; {verb} {changed} -> {} (zone_connect {}), {unchanged} already {}",
            if dry_run { " --dry-run" } else { "" },
            changes.len(),
            mode_token(target),
            target as i32,
            mode_token(target),
        );
        for c in changes.iter().filter(|c| c.changed()) {
            println!("  {}.{}: {} -> {}", c.refdes, c.pin, mode_token(c.old), mode_token(c.new));
        }
        // A batch revert/overwrite that clobbers deliberate non-default overrides
        // is the R3-38 trap: name them explicitly.
        let overridden: Vec<String> = changes
            .iter()
            .filter(|c| c.changed() && c.old != ZoneConnection::Inherited)
            .map(|c| format!("{}.{}={}", c.refdes, c.pin, mode_token(c.old)))
            .collect();
        if !overridden.is_empty() {
            println!(
                "  note: {} pad(s) had a deliberate (non-inherited) override that {}: {}",
                overridden.len(),
                if dry_run { "this run would replace" } else { "this run replaced" },
                overridden.join(", ")
            );
        }
        if target == ZoneConnection::Full && changed > 0 {
            println!(
                "  note: `solid` floods the pad with copper (no thermal relief) — \
                 harder to hand-solder/rework."
            );
        }
        if dry_run {
            println!("  dry run: board NOT written; rerun without --dry-run to apply.");
        } else {
            println!("  run `pcbr fill` to re-pour zones and realise the change. wrote {dest}");
        }
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_ordinals_match_kicad() {
        // zones.h:46 — INHERITED=-1, NONE=0, THERMAL=1, FULL=2, THT_THERMAL=3.
        assert_eq!(parse_mode("inherited") as i32, -1);
        assert_eq!(parse_mode("none") as i32, 0);
        assert_eq!(parse_mode("thermal") as i32, 1);
        assert_eq!(parse_mode("solid") as i32, 2);
        assert_eq!(parse_mode("tht-thermal") as i32, 3);
    }

    #[test]
    fn token_round_trips() {
        for t in ["inherited", "none", "thermal", "solid", "tht-thermal"] {
            assert_eq!(mode_token(parse_mode(t)), t);
        }
    }

    #[test]
    fn glob_matches() {
        assert!(glob_match("*", ""));
        assert!(glob_match("*", "2"));
        assert!(glob_match("2", "2"));
        assert!(!glob_match("2", "20")); // exact, no wildcard
        assert!(!glob_match("2", "")); // empty pad number not matched by a literal
        assert!(glob_match("U4", "U4"));
        assert!(!glob_match("U4", "U40"));
        assert!(glob_match("U*", "U40"));
        assert!(glob_match("*.1", "*.1")); // literal middle still ok via the FP/pad split caller
    }
}
