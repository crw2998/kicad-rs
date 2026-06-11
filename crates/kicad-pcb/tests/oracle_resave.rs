//! C++ oracle differential for the writer: pcbnew 9.0.2 (Python module)
//! re-saves corpus boards in its own format (20241229); our parser reads
//! the resave and the resulting model is deep-compared — on fields that are
//! stable across the 20241229 → 20260603 format gap — against our parse of
//! the original file.
//!
//! Both models go through the same `normalize_board` used by the
//! round-trip keystone (net-code canonicalization, writer save order,
//! legacy-only field resets), then a content signature is extracted and
//! compared. Version-gap differences are whitelisted in `gap_whitelisted`
//! with one-line justifications (mirrored in COVERAGE.md).
//!
//! DISK: each temporary resave is deleted before the next board is
//! processed.

use std::collections::BTreeSet;
use std::process::Command;

use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::FootprintGraphicItem;

mod save_util;
use save_util::*;

const KICAD_ROOT: &str = "/root/workspace/kicad";

/// ≥25 diverse boards readable by pcbnew 9.0.2 (file version ≤ 20241229),
/// including the 9 boards of `tests/data/oracle_pcbnew_9_0_2.json`.
const BOARDS: &[&str] = &[
    // -- the 9 oracle_pcbnew_9_0_2.json boards ---------------------------
    "qa/data/cli/artwork_generation_regressions/ZoneFill-4.0.7.kicad_pcb",
    "qa/data/pcbnew/issue4257.kicad_pcb",
    "qa/data/pcbnew/issue8003.kicad_pcb",
    "qa/data/pcbnew/issue12109.kicad_pcb",
    "qa/data/pcbnew/issue3812.kicad_pcb",
    "qa/data/pcbnew/issue18142.kicad_pcb",
    "demos/complex_hierarchy/complex_hierarchy.kicad_pcb",
    "demos/kit-dev-coldfire-xilinx_5213/kit-dev-coldfire-xilinx_5213.kicad_pcb",
    "demos/video/video.kicad_pcb",
    // -- additional coverage ---------------------------------------------
    "demos/ecc83/ecc83-pp.kicad_pcb",
    "demos/interf_u/interf_u.kicad_pcb",
    "demos/microwave/microwave.kicad_pcb",
    "demos/multichannel/multichannel_mixer.kicad_pcb",
    "demos/openair-max/One-Air-Max.kicad_pcb",
    "demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb",
    "demos/tiny_tapeout/tinytapeout-demo.kicad_pcb",
    "demos/vme-wren/vme-wren.kicad_pcb",
    "qa/data/pcbnew/padstacks.kicad_pcb",
    "qa/data/pcbnew/issue8629/issue8629.kicad_pcb",
    "qa/data/pcbnew/complex_hierarchy.kicad_pcb",
    "qa/data/pcbnew/issue12609.kicad_pcb",
    "qa/data/pcbnew/issue14334.kicad_pcb",
    "qa/data/pcbnew/soldermask_track_to_pad.kicad_pcb",
    "qa/data/pcbnew/component_classes_drc.kicad_pcb",
    "qa/data/pcbnew/stonehenge.kicad_pcb",
    "qa/data/pcbnew/prettifier/group_and_image_formatted.kicad_pcb",
    "qa/data/eeschema/netlists/legacy_power/legacy_power.kicad_pcb",
    "qa/data/pcbnew/issue5313.kicad_pcb",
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

/// Extract a canonical line-set signature from a *normalized* board,
/// restricted to fields stable across the format gap.
fn signature(b: &Board) -> BTreeSet<String> {
    let mut sig = BTreeSet::new();
    // Compared modulo 360: the orientation normalization convention moved
    // between 9.0 (-180, 180] and master [0, 360).
    let fmt_deg = |a: kicad_math::eda_angle::EdaAngle| {
        format!("{:.4}", a.as_degrees().rem_euclid(360.0))
    };

    sig.insert(format!(
        "page {} {} {}",
        b.page_settings.get_type_as_string(),
        b.page_settings.get_width_mils(),
        b.page_settings.get_height_mils()
    ));
    sig.insert(format!("title {:?}", b.title_block.title));
    sig.insert(format!("copper_layers {}", b.copper_layer_count()));
    sig.insert(format!("thickness {}", b.design_settings.board_thickness));

    for n in b.net_info.iter() {
        if !n.net_name.is_empty() {
            sig.insert(format!("net {:?}", n.net_name));
        }
    }
    let net_name = |code: i32| -> String {
        b.net_info.net_by_code(code).map(|n| n.net_name.clone()).unwrap_or_default()
    };

    for fp in &b.footprints {
        // NOTE: keyed by reference, not uuid — legacy boards carry
        // duplicate `(tstamp 3)` ids that 9.0.2 regenerates randomly on
        // load while we keep the deterministic legacy conversion.
        let id = fp.reference().to_string();
        sig.insert(format!(
            "fp {id} {} layer={:?} at=({},{}) rot={} ref={:?} val={:?}",
            fp.fpid.format(),
            fp.item.layer,
            fp.pos.x,
            fp.pos.y,
            fmt_deg(fp.orientation),
            fp.reference(),
            fp.value(),
        ));

        for pad in &fp.pads {
            let size = pad.padstack.size(kicad_pcb::padstack::ALL_LAYERS);
            sig.insert(format!(
                "pad {id}/{:?} at=({},{}) size=({},{}) drill=({},{}) net={:?}",
                pad.number,
                pad.pos.x,
                pad.pos.y,
                size.x,
                size.y,
                pad.padstack.drill.size.x,
                pad.padstack.drill.size.y,
                net_name(pad.connected.net_code),
            ));
        }

        for d in &fp.drawings {
            if let FootprintGraphicItem::Shape(s) = d {
                sig.insert(format!(
                    "fpshape {id} {:?} {:?} ({},{})-({},{}) w={}",
                    s.shape.shape,
                    s.item.layer,
                    s.shape.start.x,
                    s.shape.start.y,
                    s.shape.end.x,
                    s.shape.end.y,
                    s.shape.stroke.width
                ));
            }
        }
    }

    for t in &b.tracks {
        match t {
            TrackItem::Track(t) => {
                sig.insert(format!(
                    "track ({},{})-({},{}) w={} {:?} net={:?}",
                    t.start.x,
                    t.start.y,
                    t.end.x,
                    t.end.y,
                    t.width,
                    t.item.layer,
                    net_name(t.connected.net_code)
                ));
            }
            TrackItem::Arc(a) => {
                sig.insert(format!(
                    "arc ({},{})-({},{}) mid=({},{}) w={} {:?} net={:?}",
                    a.track.start.x,
                    a.track.start.y,
                    a.track.end.x,
                    a.track.end.y,
                    a.mid.x,
                    a.mid.y,
                    a.track.width,
                    a.track.item.layer,
                    net_name(a.track.connected.net_code)
                ));
            }
            TrackItem::Via(v) => {
                sig.insert(format!(
                    "via ({},{}) w={} drill={} {:?} net={:?}",
                    v.track.start.x,
                    v.track.start.y,
                    v.width(kicad_pcb::padstack::ALL_LAYERS),
                    v.padstack.drill.size.x,
                    v.via_type,
                    net_name(v.track.connected.net_code)
                ));
            }
        }
    }

    for z in &b.zones {
        sig.insert(format!(
            "zone corners={} min_thickness={} priority={} rule_area={} net={:?}",
            z.poly.full_point_count(),
            z.zone_min_thickness,
            z.priority,
            z.is_rule_area,
            net_name(z.connected.net_code)
        ));
    }

    for d in &b.drawings {
        match d {
            BoardDrawingItem::Shape(s) => {
                sig.insert(format!(
                    "shape {:?} {:?} ({},{})-({},{}) w={}",
                    s.shape.shape,
                    s.item.layer,
                    s.shape.start.x,
                    s.shape.start.y,
                    s.shape.end.x,
                    s.shape.end.y,
                    s.shape.stroke.width
                ));
            }
            BoardDrawingItem::Text(t) => {
                sig.insert(format!(
                    "text {:?} {:?} at=({},{})",
                    t.text.text, t.item.layer, t.text.pos.x, t.text.pos.y
                ));
            }
            _ => {}
        }
    }

    for g in &b.groups {
        sig.insert(format!("group {:?} members={}", g.name, g.members.len()));
    }

    sig
}

/// Whitelisted version-gap signature differences. `side` is "ours-only"
/// (present after parsing the original, absent from the 9.0.2 resave) or
/// "oracle-only". Each arm carries its one-line justification.
fn gap_whitelisted(line: &str, side: &str) -> bool {
    let _ = side;
    let _ = line;
    false
}

#[test]
fn boards_match_pcbnew_resave_oracle() {
    assert!(BOARDS.len() >= 25, "need at least 25 oracle boards");

    let tmp = std::env::temp_dir().join(format!("kicad_rs_oracle_{}.kicad_pcb", std::process::id()));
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
            // RAM: python pcbnew (~900 MB on big boards) must not coexist with a
            // parsed Rust board (vme-wren OOMed the container) — resave first,
            // then hold at most ONE parsed board at a time, reducing each to its
            // signature before parsing the other.
            resave_with_pcbnew(&abs, &tmp_str)?;

            let data = std::fs::read(&tmp_str).map_err(|e| format!("read resave: {e}"))?;
            let _ = std::fs::remove_file(&tmp_str); // DISK: free before parsing
            let mut oracle =
                parse_board_bytes(&data, &tmp_str).map_err(|e| format!("parse resave: {e}"))?;
            drop(data);
            normalize_board(&mut oracle);
            let sig_oracle = signature(&oracle);
            drop(oracle);

            let data = std::fs::read(&abs).map_err(|e| format!("read: {e}"))?;
            let mut ours = parse_board_bytes(&data, &abs)?;
            drop(data);
            normalize_board(&mut ours);
            let sig_ours = signature(&ours);
            drop(ours);

            let mut diffs = Vec::new();
            for l in sig_ours.difference(&sig_oracle) {
                if !gap_whitelisted(l, "ours-only") {
                    diffs.push(format!("  ours-only:   {l}"));
                }
            }
            for l in sig_oracle.difference(&sig_ours) {
                if !gap_whitelisted(l, "oracle-only") {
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
                diffs[..diffs.len().min(12)].join("\n")
            )),
            Err(e) => failures.push(format!("{rel}: {e}")),
        }

        let _ = std::fs::remove_file(&tmp_str);
    }

    assert!(
        failures.is_empty(),
        "{} of {} oracle boards failed:\n{}",
        failures.len(),
        BOARDS.len(),
        failures.join("\n----\n")
    );

    println!("oracle-compared {checked} boards against pcbnew 9.0.2 resaves");
}
