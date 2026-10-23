//! `ZoneRuleResolver::new` — the filler's zone-connection rule resolution
//! borrowed from a shared board — answers exactly what a `ZoneFiller` that has
//! not run `fill` answers (on its own copy of the board). This is what lets the
//! `pcbr` starved-thermal input builder drop the whole-board clone it used to
//! stand a filler up on.
//!
//! Corpus boards: `qa/data/pcbnew/test_starved_thermal` and
//! `issue19090/issue19090` (the `qa_pcbnew` `DRCStarvedThermal` set), each with
//! its sibling `.kicad_pro`.

use kicad_drc::board_adapter::prepare_drc;
use kicad_pcb::lset::Lset;
use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::{ZoneFiller, ZoneRuleResolver};

const QA_PCB: &str = "/root/workspace/kicad/qa/data/pcbnew";

/// Compare every (zone, copper layer, pad) answer; returns how many were
/// compared, or `None` when the corpus is absent.
fn compare(rel: &str) -> Option<usize> {
    let Ok(bytes) = std::fs::read(format!("{QA_PCB}/{rel}.kicad_pcb")) else {
        eprintln!("C++ tree not available; skipping");
        return None;
    };
    let board = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&bytes, rel)
        .unwrap_or_else(|e| panic!("parse {rel}: {e:?}"));
    let project: Option<serde_json::Value> =
        std::fs::read_to_string(format!("{QA_PCB}/{rel}.kicad_pro"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
    let prepared = prepare_drc(&board, project.as_ref(), None, true)
        .unwrap_or_else(|e| panic!("prepare {rel}: {e:?}"));

    let mut copy = board.clone();
    let filler = ZoneFiller::new(
        &mut copy,
        &prepared.engine,
        prepared.snapshot.clone(),
        FillOptions { iterative_refill: false },
    );
    let rules = ZoneRuleResolver::new(&board, &prepared.engine, &prepared.snapshot);

    let mut compared = 0;
    for (zi, zone) in board.zones.iter().enumerate() {
        let zone_uuid = zone.item.uuid.as_string();
        assert_eq!(
            format!("{:?}", rules.drc_item_for_uuid(&zone_uuid)),
            format!("{:?}", filler.drc_item_for_uuid(&zone_uuid)),
            "{rel}: zone {zi} DrcItem"
        );
        for layer in (zone.layer_set & Lset::all_cu()).iter() {
            for (f, fp) in board.footprints.iter().enumerate() {
                for (p, pad) in fp.pads.iter().enumerate() {
                    let at = format!("{rel}: zone {zi} {layer:?} pad {}.{}", fp.reference(), pad.number);
                    assert_eq!(
                        rules.pad_flashes_layer(f, p, layer),
                        filler.pad_flashes_layer(f, p, layer),
                        "{at}: FlashLayer"
                    );
                    assert_eq!(
                        rules.eval_zone_connection_for(zi, f, p, layer),
                        filler.eval_zone_connection_for(zi, f, p, layer),
                        "{at}: EvalZoneConnection"
                    );
                    assert_eq!(
                        rules.eval_thermal_relief_gap_for(zi, f, p, layer),
                        filler.eval_thermal_relief_gap_for(zi, f, p, layer),
                        "{at}: THERMAL_RELIEF_GAP"
                    );
                    let pad_uuid = pad.item.uuid.as_string();
                    assert_eq!(
                        format!("{:?}", rules.drc_item_for_uuid(&pad_uuid)),
                        format!("{:?}", filler.drc_item_for_uuid(&pad_uuid)),
                        "{at}: DrcItem"
                    );
                    compared += 1;
                }
            }
        }
    }
    Some(compared)
}

#[test]
fn resolver_matches_unfilled_filler_on_starved_thermal_boards() {
    let mut total = 0;
    for rel in ["test_starved_thermal", "issue19090/issue19090"] {
        let Some(n) = compare(rel) else { return };
        eprintln!("{rel}: {n} (zone, layer, pad) answers identical");
        total += n;
    }
    assert!(total > 0, "the boards must have zones and pads to compare");
}
