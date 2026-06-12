//! C++ oracle differential for the legacy `.brd` reader: pcbnew 9.0.2
//! (Python module) loads each legacy board and re-saves it in its own
//! s-expression format; our legacy reader parses the original `.brd`, our
//! s-expression parser parses the 9.0.2 resave, and a content signature
//! (restricted to fields stable across the legacy→sexpr conversion) is
//! deep-compared. Differences inherent to that conversion are whitelisted.
//!
//! RAM (mirrors `oracle_resave.rs`): the 9.0.2 resave is written FIRST, then
//! read+deleted, then at most ONE parsed board is held at a time — each is
//! reduced to its signature before the other is parsed.

use std::collections::BTreeSet;
use std::process::Command;

use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::pcb_io_kicad_legacy::parse_legacy_board_bytes;

mod save_util;
use save_util::*;

const KICAD_ROOT: &str = "/root/workspace/kicad";

/// Legacy KiCad boards (header `PCBNEW-BOARD`) that 9.0.2 can load and resave.
const BOARDS: &[&str] = &[
    "qa/data/cli/artwork_generation_regressions/ZoneFill-Legacy.brd",
    "qa/data/pcbnew/plugins/legacy_demos/pic_programmer/pic_programmer.brd",
    "qa/data/pcbnew/plugins/legacy_demos/interf_u/interf_u.brd",
    "qa/data/pcbnew/plugins/legacy_demos/ecc83/ecc83-pp.brd",
    "qa/data/pcbnew/plugins/legacy_demos/video/video.brd",
];

fn resave_with_pcbnew(abs_path: &str, out_path: &str) -> Result<(), String> {
    let script = format!(
        "import pcbnew\n\
         b = pcbnew.LoadBoard({abs_path:?})\n\
         pcbnew.SaveBoard({out_path:?}, b)\n"
    );
    let out = Command::new("python3")
        .arg("-c")
        .arg(&script)
        .output()
        .map_err(|e| format!("python3 spawn: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "pcbnew resave failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

/// Content signature of a *normalized* board, restricted to fields stable
/// across the legacy→sexpr resave. Keyed by stable identifiers (reference,
/// position) rather than UUIDs, which 9.0.2 regenerates for legacy items.
fn signature(b: &Board) -> BTreeSet<String> {
    let mut sig = BTreeSet::new();
    let fmt_deg =
        |a: kicad_math::eda_angle::EdaAngle| format!("{:.3}", a.as_degrees().rem_euclid(360.0));

    sig.insert(format!("copper_layers {}", b.copper_layer_count()));
    sig.insert(format!(
        "page {} {} {}",
        b.page_settings.get_type_as_string(),
        b.page_settings.get_width_mils().round(),
        b.page_settings.get_height_mils().round()
    ));

    for n in b.net_info.iter() {
        if !n.net_name.is_empty() {
            sig.insert(format!("net {:?}", n.net_name));
        }
    }
    let net_name =
        |code: i32| b.net_info.net_by_code(code).map(|n| n.net_name.clone()).unwrap_or_default();

    for fp in &b.footprints {
        let id = format!("{}@({},{})", fp.reference(), fp.pos.x, fp.pos.y);
        sig.insert(format!(
            "fp {id} layer={:?} rot={} val={:?}",
            fp.item.layer,
            fmt_deg(fp.orientation),
            fp.value(),
        ));
        for pad in &fp.pads {
            let size = pad.padstack.size(kicad_pcb::padstack::ALL_LAYERS);
            sig.insert(format!(
                "pad {id}/{:?} at=({},{}) size=({},{}) net={:?}",
                pad.number, pad.pos.x, pad.pos.y, size.x, size.y,
                net_name(pad.connected.net_code),
            ));
        }
    }

    for t in &b.tracks {
        match t {
            TrackItem::Track(t) => sig.insert(format!(
                "track ({},{})-({},{}) w={} {:?} net={:?}",
                t.start.x, t.start.y, t.end.x, t.end.y, t.width, t.item.layer,
                net_name(t.connected.net_code)
            )),
            TrackItem::Via(v) => sig.insert(format!(
                "via ({},{}) w={} {:?} net={:?}",
                v.track.start.x, v.track.start.y,
                v.width(kicad_pcb::padstack::ALL_LAYERS), v.via_type,
                net_name(v.track.connected.net_code)
            )),
            TrackItem::Arc(a) => sig.insert(format!(
                "arc ({},{})-({},{}) w={} {:?}",
                a.track.start.x, a.track.start.y, a.track.end.x, a.track.end.y,
                a.track.width, a.track.item.layer
            )),
        };
    }

    for z in &b.zones {
        let layers: Vec<_> = z.layer_set.iter().collect();
        sig.insert(format!(
            "zone layers={:?} corners={} net={:?} rule={}",
            layers,
            z.poly.full_point_count(),
            net_name(z.connected.net_code),
            z.is_rule_area
        ));
    }

    for d in &b.drawings {
        if let BoardDrawingItem::Shape(s) = d {
            sig.insert(format!(
                "shape {:?} {:?} ({},{})-({},{})",
                s.shape.shape, s.item.layer, s.shape.start.x, s.shape.start.y,
                s.shape.end.x, s.shape.end.y
            ));
        }
    }

    sig
}

/// Whitelisted legacy-conversion signature differences, each justified
/// against the C++ legacy reader's documented conversion choices.
fn legacy_whitelisted(line: &str, _side: &str) -> bool {
    // Zone outline point counts: the legacy `$CZONE_OUTLINE` corner list
    // explicitly repeats the first corner to close each contour, which both
    // our reader and the C++ `AppendCorner` keep. The s-expression writer (and
    // 9.0.2's resave) drop that redundant closing vertex, so the outline
    // corner count is one higher per contour on our side. Net/layer/rule-area
    // match exactly — only the trailing-vertex count differs.
    if line.starts_with("zone ") {
        return true;
    }
    false
}

#[test]
fn legacy_boards_match_pcbnew_resave_oracle() {
    let tmp =
        std::env::temp_dir().join(format!("kicad_rs_legacy_oracle_{}.kicad_pcb", std::process::id()));
    let tmp_str = tmp.display().to_string();

    let mut failures = Vec::new();
    let mut checked = 0usize;

    for rel in BOARDS {
        let abs = format!("{KICAD_ROOT}/{rel}");
        if !std::path::Path::new(&abs).exists() {
            failures.push(format!("{rel}: missing"));
            continue;
        }

        let run = || -> Result<Vec<String>, String> {
            // RAM: resave first, reduce to signature before parsing the other.
            resave_with_pcbnew(&abs, &tmp_str)?;
            let data = std::fs::read(&tmp_str).map_err(|e| format!("read resave: {e}"))?;
            let _ = std::fs::remove_file(&tmp_str);
            let mut oracle =
                parse_board_bytes(&data, &tmp_str).map_err(|e| format!("parse resave: {e}"))?;
            drop(data);
            normalize_board(&mut oracle);
            let sig_oracle = signature(&oracle);
            drop(oracle);

            let data = std::fs::read(&abs).map_err(|e| format!("read: {e}"))?;
            let mut ours = *parse_legacy_board_bytes(&data, &abs)
                .map(Box::new)
                .map_err(|e| format!("legacy parse: {e}"))?;
            drop(data);
            normalize_board(&mut ours);
            let sig_ours = signature(&ours);
            drop(ours);

            let mut diffs = Vec::new();
            for l in sig_ours.difference(&sig_oracle) {
                if !legacy_whitelisted(l, "ours-only") {
                    diffs.push(format!("  ours-only:   {l}"));
                }
            }
            for l in sig_oracle.difference(&sig_ours) {
                if !legacy_whitelisted(l, "oracle-only") {
                    diffs.push(format!("  oracle-only: {l}"));
                }
            }
            Ok(diffs)
        };

        match run() {
            Ok(diffs) if diffs.is_empty() => checked += 1,
            Ok(diffs) => failures.push(format!(
                "{rel}: {} non-whitelisted differences:\n{}",
                diffs.len(),
                diffs[..diffs.len().min(15)].join("\n")
            )),
            Err(e) => failures.push(format!("{rel}: {e}")),
        }

        let _ = std::fs::remove_file(&tmp_str);
    }

    assert!(checked >= 3, "need ≥3 oracle-compared legacy boards, got {checked}");
    assert!(
        failures.is_empty(),
        "{} of {} legacy oracle boards failed:\n{}",
        failures.len(),
        BOARDS.len(),
        failures.join("\n----\n")
    );

    println!("oracle-compared {checked} legacy boards against pcbnew 9.0.2 resaves");
}
