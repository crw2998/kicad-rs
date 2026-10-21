//! Regression for `pcbr fill` aborting with an index panic in
//! `ShapePolySet::split_collinear_outlines` (powerbank power board, routing
//! attempt C, finding 1).
//!
//! A higher-priority zone of another net whose STORED fill is a zero-area
//! sliver (three near-collinear points) is knocked out of a lower-priority
//! plane through `inflate_with_linked_holes`, whose `unfracture` reduced the
//! sliver to a polygon with no outline. Refilling only the plane (what
//! `pcbr fill --region` does) must succeed and leave a real fill.

use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::ZoneFiller;

const BOARD: &[u8] = include_bytes!("data/sliver_knockout.kicad_pcb");

#[test]
fn plane_fill_survives_zero_area_knockout() {
    let mut board =
        kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(BOARD, "sliver_knockout")
            .expect("parse fixture");
    assert_eq!(board.zones.len(), 2);
    let plane = board
        .zones
        .iter()
        .position(|z| z.zone_name == "plane GND")
        .expect("plane zone");

    let prepared = kicad_drc::board_adapter::prepare_drc(&board, None, None, true)
        .expect("prepare_drc");
    let snapshot = prepared.snapshot.clone();
    let mut filler = ZoneFiller::new(&mut board, &prepared.engine, snapshot, FillOptions::default());
    filler.fill(&[plane], false);

    let fill = board.zones[plane]
        .filled_polys_list
        .values()
        .next()
        .expect("plane has a fill layer");
    assert!(fill.outline_count() > 0, "plane fill is empty");
}
