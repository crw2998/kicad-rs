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

/// `set-zone-connect --board B --ref <FP.pad> --mode M [--net N] [--out F] [--json]`.
pub fn set_zone_connect(
    board_path: &str,
    ref_spec: &str,
    mode: &str,
    net_spec: Option<&str>,
    out: Option<&str>,
    as_json: bool,
) {
    let mut board = load(board_path);
    let target = parse_mode(mode);

    // Resolve the optional `--net` scope to a code (name or numeric).
    let net_code = net_spec.map(|n| crate::netindex::NetIndex::build(&board).resolve(n));

    let pads = resolve_pads(&board, ref_spec, net_code);
    if pads.is_empty() {
        let scope = net_spec
            .map(|n| format!(" on net {n}"))
            .unwrap_or_default();
        die(&format!(
            "set-zone-connect: --ref {ref_spec} matched no pads{scope}"
        ));
    }

    // Apply, recording the old→new mode per pad.
    let mut changes = Vec::new();
    for &(f, p) in &pads {
        let old = current_mode(&board, f, p);
        let refdes = board.footprints[f].reference().to_string();
        let pin = board.footprints[f].pads[p].number.clone();
        let net = board.footprints[f].pads[p].connected.net_code;
        // Store the local override. `inherited` keeps the INHERITED sentinel,
        // which the serializer omits — i.e. it removes the `(zone_connect …)`
        // token, falling back to the footprint/zone default (KiCad-faithful).
        board.footprints[f].pads[p]
            .padstack
            .copper_layer_mut(ALL_LAYERS)
            .zone_connection = Some(target);
        changes.push((refdes, pin, net, old, target));
    }

    let dest = out.unwrap_or(board_path);
    let in_place = out.is_none();
    if in_place {
        state_tag::seed_baseline(board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| {
        state_tag::mint(
            board_path,
            "set-zone-connect",
            &format!("ref={ref_spec} mode={mode} pads={}", pads.len()),
        )
    });

    if as_json {
        let mut doc = json!({
            "ref": ref_spec,
            "mode": mode_token(target),
            "net": net_spec,
            "count": changes.len(),
            "pads": changes
                .iter()
                .map(|(refdes, pin, net, old, new)| {
                    json!({
                        "ref": format!("{refdes}.{pin}"),
                        "net_code": net,
                        "old": mode_token(*old),
                        "new": mode_token(*new),
                    })
                })
                .collect::<Vec<_>>(),
            "fill_required": true,
            "out": dest,
        });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!(
            "set-zone-connect: {} pad(s) -> {} (zone_connect {})",
            changes.len(),
            mode_token(target),
            target as i32
        );
        for (refdes, pin, _net, old, new) in &changes {
            println!("  {refdes}.{pin}: {} -> {}", mode_token(*old), mode_token(*new));
        }
        if target == ZoneConnection::Full {
            println!(
                "  note: `solid` floods the pad with copper (no thermal relief) — \
                 harder to hand-solder/rework."
            );
        }
        println!("  run `pcbr fill` to re-pour zones and realise the change. wrote {dest}");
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
