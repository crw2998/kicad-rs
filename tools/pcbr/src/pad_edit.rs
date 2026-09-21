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

use crate::load::{die, iu_mm, load, pad_pos, split_pad_selector, split_ref_pin, PadSelect};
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

/// Split one `--ref` term into `(footprint glob, pad-number glob, selector)`.
///
/// R4-T4.4 — ONE pad-reference grammar. `route --from/--to`, `locate`,
/// `ratsnest` and `islands` all PRINT `J1.S1#1` (the `#N` disambiguator for a
/// footprint with several pads sharing a number) and all ACCEPT it, because they
/// go through `load::find_pad` → `split_pad_selector`. `set-zone-connect` did
/// its own `split_ref_pin` + glob and never stripped the selector, so the very
/// token the other commands had just printed came back "no pad 'S1#1'". The
/// selector is now split off here and applied below, so a pad reference means
/// the same thing in every command.
fn split_term(term: &str) -> (&str, &str, PadSelect) {
    // No `.` → a whole-footprint selector (every pad), matching `locate --ref U4`.
    let (fp_pat, pin_tok) = split_ref_pin(term).unwrap_or((term, "*"));
    let (pad_pat, select) = split_pad_selector(pin_tok);
    (fp_pat, pad_pat, select)
}

/// Resolve `--ref` (`FP.pad` single, `FP.*` / bare `FP` glob, `FP.pad#N` /
/// `FP.pad@x,y`) → `(f, p)` pad indices, optionally net-filtered. The `FP` and
/// `pad` halves each `*`-glob, so `U4.2`, `U4.*`, `U4`, and `*.1` all work — the
/// "Push Pad Properties" batch form.
///
/// A `#N` / `@x,y` selector narrows the glob's hits WITHIN each matched
/// footprint, exactly as `load::find_pad` does: `#N` is the N-th such pad in
/// board order (1-based, the number `locate` prints), `@x,y` the one nearest
/// that mm coordinate. With no selector every hit is kept — the batch form is
/// unchanged. The selector is applied BEFORE the net filter, because `#N`
/// numbers pads, not nets (the same order every other command prints).
fn resolve_pads(board: &Board, ref_spec: &str, net_filter: Option<i32>) -> Vec<(usize, usize)> {
    let (fp_pat, pad_pat, select) = split_term(ref_spec);
    let mut out = Vec::new();
    for (f, fp) in board.footprints.iter().enumerate() {
        if !glob_match(fp_pat, fp.reference()) {
            continue;
        }
        let cands: Vec<usize> = fp
            .pads
            .iter()
            .enumerate()
            .filter(|(_, pad)| glob_match(pad_pat, &pad.number))
            .map(|(p, _)| p)
            .collect();
        let picked: Vec<usize> = match select {
            PadSelect::First => cands,
            PadSelect::Index(n) => cands.get(n - 1).copied().into_iter().collect(),
            PadSelect::Near(x, y) => cands
                .iter()
                .min_by(|&&a, &&b| {
                    let d = |p: usize| {
                        let q = pad_pos(board, f, p);
                        (iu_mm(q.x) - x).hypot(iu_mm(q.y) - y)
                    };
                    d(a).total_cmp(&d(b))
                })
                .copied()
                .into_iter()
                .collect(),
        };
        for p in picked {
            if let Some(nc) = net_filter {
                if fp.pads[p].connected.net_code != nc {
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
    let (fp_pat, pad_pat, select) = split_term(term);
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
    // R4-T4.4 — the number matched but the `#N` index is past the end: say how
    // many there actually are, so the fix is the next line rather than a guess.
    if pad_hit {
        if let PadSelect::Index(n) = select {
            let most = fps
                .iter()
                .map(|fp| fp.pads.iter().filter(|pd| glob_match(pad_pat, &pd.number)).count())
                .max()
                .unwrap_or(0);
            if n > most {
                return format!(
                    "'{term}': footprint {} has only {most} pad(s) numbered '{pad_pat}', so \
                     '#{n}' names none (valid: #1..#{most})",
                    names.join(",")
                );
            }
        }
    }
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

/// Split a `--ref` COMMA LIST into terms without cutting an `@x,y` selector in
/// half. `C13.2,C12.2` → two terms; `J1.S1@3.150,21.820,C1.1` → `J1.S1@3.150,21.820`
/// and `C1.1`. A comma is a term separator unless it is the ONE comma inside a
/// trailing `@x,y` (the grammar `route`/`locate` print).
fn split_ref_terms(spec: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let raw: Vec<&str> = spec.split(',').map(str::trim).collect();
    let mut i = 0usize;
    while i < raw.len() {
        let t = raw[i];
        // `…@x` with the `,y` in the next piece: glue the two back together.
        let joinable = t
            .rsplit_once('@')
            .is_some_and(|(_, at)| !at.is_empty() && at.parse::<f64>().is_ok());
        if joinable && i + 1 < raw.len() && raw[i + 1].parse::<f64>().is_ok() {
            // Rebuild the slice spanning both pieces (they are contiguous in
            // `spec`, separated by the comma we split on).
            let start = t.as_ptr() as usize - spec.as_ptr() as usize;
            let next = raw[i + 1];
            let end = next.as_ptr() as usize - spec.as_ptr() as usize + next.len();
            out.push(&spec[start..end]);
            i += 2;
            continue;
        }
        if !t.is_empty() {
            out.push(t);
        }
        i += 1;
    }
    out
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
    let terms: Vec<&str> = split_ref_terms(ref_spec);
    if terms.is_empty() {
        die("set-zone-connect: --ref is empty (use FP.pad, FP.pad#N, FP.pad@x,y, FP.*, FP, *.N \
             or a comma list A.1,B.2)");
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
             --ref takes FP.pad (C13.2), FP.pad#N / FP.pad@x,y (the disambiguators `locate`, \
             `route`, `ratsnest` and `islands` print for a repeated pad number), FP.* / FP \
             (every pad), *.N, or a comma list of those; nothing was changed",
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
